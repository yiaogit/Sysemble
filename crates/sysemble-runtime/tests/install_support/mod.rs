//! What the tests of installations, local images and growing disks share
//! (design 0031): a runtime over the scripted helper in which a GB of a disk
//! is one MiB, and a directory for the files of the user's own.

#![allow(dead_code)]

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::{FileExt, MetadataExt};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use sysemble_api::i18n::has_chinese;
use sysemble_api::Lang;
use sysemble_runtime::supervisor::{Supervisor, SupervisorConfig};
use sysemble_runtime::target::FakeTarget;
use sysemble_runtime::{InProcessIdentity, Runtime, RuntimeHandle};

use super::support::*;

/// What a GB of a disk is in these tests.
pub const GB: u64 = 1024 * 1024;
pub const LONG: Duration = Duration::from_secs(30);
/// What the installer discs hold.
pub const DISC: &[u8] = &[3u8; 4096];

pub fn sha256(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

pub struct Bench {
    pub runtime: RuntimeHandle,
    pub fixture: Fixture,
    pub helpers: ScriptedHelper,
    pub client: Client,
    /// The user's own files: outside the runtime's directory.
    pub outside: TempHome,
}

type Change<'a> = dyn Fn(&mut SupervisorConfig) + 'a;

impl Bench {
    pub fn new(tag: &str) -> Self {
        Self::with(tag, &|_| {})
    }

    pub fn with(tag: &str, change: &Change<'_>) -> Self {
        let fixture = Fixture::new(tag);
        Self::on(fixture, TempHome::new("own"), change, false)
    }

    /// A runtime on `fixture`; with `recover` one that starts again there.
    pub fn on(fixture: Fixture, outside: TempHome, change: &Change<'_>, recover: bool) -> Self {
        let helpers = ScriptedHelper::install(fixture.home.path());
        let mut config = fixture
            .config()
            .with_helper(helpers.program())
            .with_target_driver(Arc::new(FakeTarget::new()));
        config.display_without_desktop = true;
        config.disk_gb = GB;
        // What `taking_memory` asks for is more than this.
        config.limits.max_memory_mb = 12_000;
        change(&mut config);
        let runtime = fixture.start_with(config, !recover, recover, None);
        assert!(wait_until(LONG, || runtime.runtime().ready()));
        let client = Client::new(runtime.socket_path());
        Self {
            runtime,
            fixture,
            helpers,
            client,
            outside,
        }
    }

    /// The runtime ends, `meanwhile` happens to its home, and another one
    /// starts there and recovers.
    pub fn restarted(self, meanwhile: impl FnOnce(&Path)) -> Self {
        self.restarted_with(meanwhile, &|_| {})
    }

    pub fn restarted_with(self, meanwhile: impl FnOnce(&Path), change: &Change<'_>) -> Self {
        let Self {
            runtime,
            fixture,
            outside,
            ..
        } = self;
        drop(runtime);
        meanwhile(fixture.home.path());
        Self::on(fixture, outside, change, true)
    }

    pub fn home(&self) -> &Path {
        self.fixture.home.path()
    }

    /// Where the machine of installation `name` keeps its files.
    pub fn peer(&self, name: &str) -> PathBuf {
        self.home().join("installs").join(name).join("peer")
    }

    pub fn supervisor(&self) -> &Arc<Supervisor> {
        self.runtime.runtime().supervisor().unwrap()
    }

    /// A file of the user's own; its path with no link in it, as the
    /// runtime writes it down.
    pub fn own(&self, name: &str, bytes: &[u8]) -> String {
        let path = self.outside.path().join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, bytes).unwrap();
        fs::canonicalize(path).unwrap().display().to_string()
    }

    /// The installer disc `deb.iso`.
    pub fn disc(&self) -> String {
        self.own("discs/deb.iso", DISC)
    }

    /// A method as the app calls it.
    pub fn ask(&self, method: &str, params: Value) -> Result<Value, Value> {
        as_the_user(self.runtime.runtime(), method, params, Lang::En)
    }

    pub fn done(&self, method: &str, params: Value) -> Value {
        self.ask(method, params.clone())
            .unwrap_or_else(|error| panic!("{method} {params}: {error}"))
    }

    /// A refusal with this code, which the method says it can give, each
    /// language told in its own. The Chinese one.
    pub fn refused(&self, method: &str, params: Value, code: &str) -> Value {
        let declared = sysemble_api::find(method).unwrap().possible_errors();
        assert!(
            declared.iter().any(|one| json!(one) == code),
            "{method} does not say that it can answer {code}"
        );
        let mut last = Value::Null;
        for lang in [Lang::En, Lang::Zh] {
            last = match as_the_user(self.runtime.runtime(), method, params.clone(), lang) {
                Ok(answer) => panic!("{method} {params} was not refused: {answer}"),
                Err(error) => error,
            };
            assert_eq!(last["code"], code, "{method} {params}: {last}");
            for field in ["message", "next"] {
                if let Some(text) = last[field].as_str() {
                    assert!(lang == Lang::Zh || !has_chinese(text), "{last}");
                }
            }
        }
        last
    }

    /// Install `name` from `deb.iso` on a disk of 4 GB, with 512 MiB.
    pub fn start(&self, name: &str) -> Value {
        self.done("install.start", self.starting(name))
    }

    pub fn starting(&self, name: &str) -> Value {
        json!({"name": name, "iso": self.disc(), "disk_gb": 4, "memory_mb": 512})
    }

    pub fn status(&self, name: &str) -> Value {
        self.done("install.list", json!({"name": name}))["installs"][0].clone()
    }

    pub fn installs(&self) -> Vec<String> {
        names_of(&self.done("install.list", json!({}))["installs"], "name")
    }

    pub fn images(&self) -> Vec<String> {
        names_of(&self.done("image.list", json!({}))["images"], "name")
    }

    /// The guest writes to the main disk of installation `name`.
    pub fn guest_writes(&self, name: &str, bytes: &[u8]) {
        write_at(&self.peer(name).join("disk.img"), bytes, 512);
    }

    /// A local image `name`: installed, written to, and finished. What it
    /// is, and the bytes of its disk.
    pub fn image(&self, name: &str) -> (Value, Vec<u8>) {
        self.start(name);
        self.guest_writes(name, format!("the system {name}").as_bytes());
        fs::write(
            self.peer(name).join("efi-vars.fd"),
            format!("variables of {name}"),
        )
        .unwrap();
        let image = self.done("install.finish", json!({"name": name}));
        let disk = fs::read(self.home().join("local-images").join(name).join("disk.img")).unwrap();
        (image, disk)
    }

    /// The words installation `name`'s helper was started with.
    pub fn helper_words(&self, name: &str) -> Vec<String> {
        words_of(&self.peer(name))
    }

    /// Ask on the socket, whatever the request says of who asks.
    pub fn on_the_socket(&self, method: &str, params: Value, actor: &str) -> Result<Value, Value> {
        let mut stream = UnixStream::connect(&self.client.socket).unwrap();
        stream.set_read_timeout(Some(LONG)).unwrap();
        let request = json!({
            "v": 11, "id": "r", "method": method, "params": params,
            "client": {"cli": "test", "session": "s-agent", "agent": "test", "cwd": "/tmp", "actor": actor}
        });
        stream.write_all(format!("{request}\n").as_bytes()).unwrap();
        for line in BufReader::new(stream).lines() {
            let frame: Value = serde_json::from_str(&line.unwrap()).unwrap();
            if let Some(error) = frame.get("error") {
                return Err(error.clone());
            }
            if let Some(result) = frame.get("result") {
                return Ok(result.clone());
            }
        }
        panic!("no answer to {method}");
    }

    /// The rows of the history that `method` has, oldest first.
    pub fn history(&self, method: &str) -> Vec<Value> {
        let ledger = self.supervisor().windows();
        assert!(ledger.wait_record(ledger.last_record(), LONG));
        let mut rows = oplog(self.home());
        rows.retain(|row| row["method"] == method);
        rows
    }

    /// Who takes memory now.
    pub fn taking(&self) -> String {
        taking_memory(&self.client, &self.fixture.repo)
    }

    pub fn up(&self, name: &str, extra: Value) {
        let job = self.client.up(name, &self.fixture.repo, extra);
        assert_eq!(job["result"]["state"], "succeeded", "{job}");
    }

    pub fn call(&self, method: &str, params: Value) -> Result<Value, Value> {
        let frame = self.client.call(method, params);
        match frame.get("error") {
            Some(error) => Err(error.clone()),
            None => Ok(result(&frame).clone()),
        }
    }

    /// Write a file of the workspaces' shared directory.
    pub fn share(&self, name: &str, bytes: impl AsRef<[u8]>) {
        let path = self.fixture.repo.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }

    pub fn until(&self, what: &str, done: impl FnMut() -> bool) {
        assert!(
            wait_until(LONG, done),
            "{what}: {:#?}",
            self.helpers.timeline()
        );
    }

    /// The scripted helper of `machine` is told something by a file of that
    /// name (see the fixture).
    pub fn script(&self, machine: &str, file: &str, text: &str) {
        script(self.home(), machine, file, text);
    }
}

pub fn script(home: &Path, machine: &str, file: &str, text: &str) {
    let dir = home.join("stand-in/helpers").join(machine);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join(file), text).unwrap();
}

pub fn as_the_user(
    runtime: &Arc<Runtime>,
    method: &str,
    params: Value,
    lang: Lang,
) -> Result<Value, Value> {
    runtime
        .call_in_process_in(method, params, InProcessIdentity::User, Some(lang))
        .map_err(|error| serde_json::to_value(error.into_body()).unwrap())
}

/// The words the helper in the machine directory `dir` was started with.
pub fn words_of(dir: &Path) -> Vec<String> {
    fs::read_to_string(dir.join("helper-args.txt"))
        .unwrap()
        .split_whitespace()
        .map(str::to_string)
        .collect()
}

/// Those of them that are about disks beside the main one, options and
/// paths in turn.
pub fn storage_of(words: &[String]) -> Vec<&str> {
    let options = ["--disc", "--data-disk", "--usb-disk", "--usb-disk-ro"];
    words
        .windows(2)
        .filter(|pair| options.contains(&pair[0].as_str()))
        .flatten()
        .map(String::as_str)
        .collect()
}

pub fn names_of(list: &Value, field: &str) -> Vec<String> {
    list.as_array()
        .unwrap_or_else(|| panic!("no list: {list}"))
        .iter()
        .map(|one| one[field].as_str().unwrap().to_string())
        .collect()
}

pub fn write_at(path: &Path, bytes: &[u8], at: u64) {
    fs::OpenOptions::new()
        .write(true)
        .open(path)
        .unwrap()
        .write_all_at(bytes, at)
        .unwrap();
}

pub fn length(path: &Path) -> u64 {
    fs::metadata(path).unwrap().len()
}

/// The names in a directory, in order; none when there is no directory.
pub fn entries(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

/// Copy a directory with everything in it, modes included.
pub fn copy_tree(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    fs::set_permissions(to, fs::metadata(from).unwrap().permissions()).unwrap();
    for entry in fs::read_dir(from).unwrap().flatten() {
        let (from, to) = (entry.path(), to.join(entry.file_name()));
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&from, &to);
        } else {
            fs::copy(&from, &to).unwrap();
        }
    }
}

pub fn mode(path: &Path) -> u32 {
    fs::metadata(path).unwrap().mode() & 0o777
}

/// Nothing is left of installation `name`: no files, no memory taken.
pub fn assert_gone(bench: &Bench, name: &str) {
    assert!(!bench.home().join("installs").join(name).exists());
    assert!(!bench.installs().contains(&name.to_string()));
    assert_eq!(bench.taking(), "nothing");
}
