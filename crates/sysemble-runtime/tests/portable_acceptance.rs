//! Images and checkpoints as files, replays, and the offline setting,
//! through the socket (design 0034). The machines are the stand-ins of
//! `verify_run_acceptance.rs` and `peer_verdict_acceptance.rs`; two homes
//! are two machines.

mod support;
mod val_support;

use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use support::*;
use sysemble_runtime::target::peer::checker::fake::{FakeCheckerHost, Ran};
use sysemble_runtime::target::peer::checker::image as checker;
use sysemble_runtime::target::peer::fake::FakePeerHost;
use sysemble_runtime::target::FakeTarget;
use val_support::ValExecutor;

const TARGET: &str = "apiVersion: sysemble.dev/target/v1\nimage: out/disk.img\narch: x86_64\nmemory_mb: 256\naccess:\n  ssh:\n    user: root\n    password: test-only-password\n";
const CHECK: &str = "apiVersion: sysemble.dev/check/v1\ntarget: target.yaml\nsteps:\n  - boot: {}\n  - copy: {to: /tmp/tool.sh, src: tools/tool.sh}\n  - assert: {exec: \"cat /etc/version\", expect_stdout: \"1.0\"}\n";
const PEER_TARGET: &str = "apiVersion: sysemble.dev/target/v1\nimage: out/disk.img\narch: aarch64\nbackend: peer\nmemory_mb: 512\nnetwork: none\n";
const PEER_CHECK: &str = "apiVersion: sysemble.dev/check/v1\ntarget: target.yaml\nsteps:\n  - boot: {}\n  - assert: {serial: \"host login:\"}\n";
const TOOL: &[u8] = b"#!/bin/sh\n";
const IMAGE: &[u8] = &[7u8; 8192];

fn sha(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// One machine: a runtime in a home of its own.
struct Host {
    _runtime: sysemble_runtime::RuntimeHandle,
    fixture: Fixture,
    driver: Arc<FakeTarget>,
    peers: FakePeerHost,
    client: Client,
    outside: TempHome,
}

impl Host {
    fn new(tag: &str) -> Self {
        Self::with(tag, |_| {})
    }

    fn with(tag: &str, prepare: impl FnOnce(&Fixture)) -> Self {
        Self::beside(tag, prepare, None)
    }

    /// With a stand-in that also starts checker machines.
    fn beside(
        tag: &str,
        prepare: impl FnOnce(&Fixture),
        checkers: Option<&dyn Fn(FakePeerHost) -> FakeCheckerHost>,
    ) -> Self {
        let fixture = Fixture::new(tag);
        prepare(&fixture);
        val_support::write_runtime_key(fixture.home.path());
        let driver = Arc::new(FakeTarget::new());
        driver.set_command("cat /etc/version", b"1.0\n", b"", 0, Duration::ZERO);
        driver.set_work_file("/work/out/disk.img", IMAGE);
        driver.set_work_file("/work/tools/tool.sh", TOOL);
        let peers = FakePeerHost::new();
        peers.with(|state| state.serial_on_start = b"host login: \n".to_vec());
        let mut config = fixture
            .config()
            .with_target_driver(driver.clone())
            .with_peer_host(Arc::new(peers.clone()));
        config.executor = ValExecutor::new("");
        if let Some(checkers) = checkers {
            config = config.with_peer_host(Arc::new(checkers(peers.clone())));
        }
        let runtime = fixture.start_with(config, true, false, None);
        let client = Client::new(runtime.socket_path());
        Self {
            _runtime: runtime,
            fixture,
            driver,
            peers,
            client,
            outside: TempHome::new("outside"),
        }
    }

    fn home(&self) -> &Path {
        self.fixture.home.path()
    }

    fn path(&self, name: &str) -> PathBuf {
        self.home().join(name)
    }

    /// A call that starts a job, and the job's record at its end.
    fn job(&self, method: &str, params: Value) -> Value {
        let started = self.client.call(method, params);
        let job = result(&started)["job"]
            .as_str()
            .unwrap_or_else(|| panic!("no job in {started}"))
            .to_string();
        result(&self.client.wait_job(&job, 60)).clone()
    }

    /// The same, and it must have gone well; what it came to.
    fn done(&self, method: &str, params: Value) -> Value {
        let job = self.job(method, params);
        assert_eq!(job["state"], "succeeded", "{job}");
        job["result"].clone()
    }

    /// A workspace `dev` with a check and its files, and one verdict of it.
    fn judged(&self, target: &str, check: &str) -> Value {
        let waited = self.client.up("dev", &self.fixture.repo, json!({}));
        assert_eq!(waited["result"]["state"], "succeeded", "{waited}");
        for (path, bytes) in [
            ("out/disk.img", IMAGE),
            ("tools/tool.sh", TOOL),
            ("target.yaml", target.as_bytes()),
            ("check.yaml", check.as_bytes()),
        ] {
            let place = self.fixture.repo.join(path);
            fs::create_dir_all(place.parent().unwrap()).unwrap();
            fs::write(place, bytes).unwrap();
        }
        self.done("verify.run", json!({"env": "dev", "file": "check.yaml"}))
    }

    /// Export the checkpoint evidence `e1` came from; the file.
    fn state_file(&self) -> PathBuf {
        let got = self.client.call("evidence.get", json!({"id": "e1"}));
        let checkpoint = result(&got)["manifest"]["origin"]["checkpoint"].clone();
        let out = self.path("state.tar");
        self.done(
            "checkpoint.export",
            json!({"env": "dev", "checkpoint": checkpoint, "out": out}),
        );
        out
    }

    fn take_state(&self, file: &Path) -> String {
        let taken = self.done("checkpoint.import", json!({"file": file}));
        taken["state"]["id"].as_str().unwrap().to_string()
    }

    fn names(&self, dir: &str) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(self.path(dir))
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    fn doctor(&self) -> Value {
        let said = self.client.call("doctor", json!({}));
        result(&said)["checks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|check| check["name"] == "runtime-offline")
            .unwrap()
            .clone()
    }
}

/// List the files of a bundle that was changed anew, as design 0032 §2 says:
/// what someone who tampers with it would do.
fn list_bundle(dir: &Path) {
    let mut files = BTreeMap::new();
    fn walk(root: &Path, dir: &Path, files: &mut BTreeMap<String, String>) {
        for entry in fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(root, &path, files);
            } else {
                let name = path.strip_prefix(root).unwrap().display().to_string();
                files.insert(name, sha(&fs::read(&path).unwrap()));
            }
        }
    }
    let _ = fs::remove_file(dir.join("MANIFEST.sha256"));
    walk(dir, dir, &mut files);
    let text: String = files
        .iter()
        .map(|(path, digest)| format!("{digest}  {path}\n"))
        .collect();
    fs::write(dir.join("MANIFEST.sha256"), text).unwrap();
}

/// The bundle `evidence.export` writes, outside the runtime's home.
fn bundle(host: &Host, id: &str) -> PathBuf {
    let dir = host.outside.path().join(format!("bundle-{id}"));
    let made = host
        .client
        .call("evidence.export", json!({"id": id, "out": dir}));
    assert!(made.get("error").is_none(), "{made}");
    dir
}

fn change_verdict(dir: &Path, change: impl FnOnce(&mut Value)) {
    let path = dir.join("verdict.json");
    let mut verdict: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    change(&mut verdict);
    fs::write(&path, serde_json::to_vec(&verdict).unwrap()).unwrap();
    list_bundle(dir);
}

/// The directory with what an archive leaves out: here the definition with
/// its password.
fn withheld(host: &Host) -> PathBuf {
    let dir = host.path("withheld");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("target.yaml"), TARGET).unwrap();
    dir
}

fn flip(file: &Path, at: u64) {
    use std::os::unix::fs::FileExt;
    let open = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(file)
        .unwrap();
    let mut byte = [0u8];
    open.read_exact_at(&mut byte, at).unwrap();
    open.write_all_at(&[byte[0] ^ 1], at).unwrap();
}

/// Where `needle` is in the file.
fn find(file: &Path, needle: &[u8]) -> u64 {
    let bytes = fs::read(file).unwrap();
    bytes
        .windows(needle.len())
        .position(|window| window == needle)
        .unwrap() as u64
}

// ---------------------------------------------------------------- images

const DISK_BYTES: u64 = 64 * 1024 * 1024;

/// Make the fixture's image one whose own manifest tells the truth, with a
/// mostly empty disk.
fn true_image(fixture: &Fixture) {
    let dir = fixture.image_root.join("0.5.0");
    let mut disk = fs::File::create(dir.join("disk.img")).unwrap();
    disk.write_all(b"the boot sector of a disk").unwrap();
    disk.set_len(DISK_BYTES).unwrap();
    let digest = sha(&fs::read(dir.join("disk.img")).unwrap());
    let manifest = json!({
        "schema": 1, "name": "sysemble-vm", "version": "0.5.0", "ref": "sysemble-vm:0.5.0", "arch": "arm64",
        "kernel": {"path": "vmlinuz", "sha256": sha(b"kernel")},
        "initrd": {"path": "initrd.img", "sha256": sha(b"initrd")},
        "disk": {"path": "disk.img", "sha256": digest, "size_bytes": DISK_BYTES},
        "dev": {"modes": ["env"], "ssh": {"port": 22, "user": "dev"}},
    });
    fs::write(dir.join("sysemble-vm.json"), manifest.to_string()).unwrap();
}

fn without_image(fixture: &Fixture) {
    fs::remove_dir_all(fixture.image_root.join("0.5.0")).unwrap();
}

#[test]
fn an_image_travels_in_one_small_file_and_works_on_the_other_machine() {
    let from = Host::with("image-from", true_image);
    let to = Host::with("image-to", without_image);
    let file = from.path("image.tar");
    let made = from.done(
        "image.export",
        json!({"image": "sysemble-vm:0.5.0", "out": file}),
    );
    assert_eq!(made["file"], file.display().to_string());
    assert_eq!(made["bytes"], fs::metadata(&file).unwrap().len());
    assert!(made["bytes"].as_u64().unwrap() < 200_000, "{made}");

    // Never over a file that is there, and that file stays.
    let again = from.client.call(
        "image.export",
        json!({"image": "sysemble-vm:0.5.0", "out": file}),
    );
    assert_eq!(error_code(&again), "SYSEMBLE_INVALID_ARGUMENT", "{again}");
    assert_eq!(made["bytes"], fs::metadata(&file).unwrap().len());

    let missing = to.client.call(
        "env.up",
        json!({"name": "dev", "repo": to.fixture.repo, "network": "off"}),
    );
    assert_eq!(
        error_code(&missing),
        "SYSEMBLE_HOST_UNSUPPORTED",
        "{missing}"
    );
    let taken = to.done("image.import", json!({"file": file}));
    assert_eq!(taken["already_there"], false, "{taken}");
    let place = to.path("images/sysemble-vm-0.5.0");
    assert_eq!(taken["dir"], place.display().to_string());
    for name in ["sysemble-vm.json", "vmlinuz", "initrd.img", "disk.img"] {
        assert!(
            fs::read(place.join(name)).unwrap()
                == fs::read(from.fixture.image_root.join("0.5.0").join(name)).unwrap(),
            "{name}"
        );
    }
    let disk = fs::metadata(place.join("disk.img")).unwrap();
    assert!(
        disk.blocks() * 512 < 1024 * 1024,
        "{} blocks",
        disk.blocks()
    );
    let up = to.client.up("dev", &to.fixture.repo, json!({}));
    assert_eq!(up["result"]["state"], "succeeded", "{up}");

    // The same again changes nothing.
    let taken = to.done("image.import", json!({"file": file}));
    assert_eq!(taken["already_there"], true, "{taken}");
    assert_eq!(to.names("images"), ["sysemble-vm-0.5.0"]);

    // Another image of that name is not written over.
    fs::write(place.join("sysemble-vm.json"), "{}").unwrap();
    let refused = to.job("image.import", json!({"file": file}));
    assert_eq!(refused["error"]["code"], "SYSEMBLE_PROTECTED", "{refused}");
    assert_eq!(fs::read(place.join("sysemble-vm.json")).unwrap(), b"{}");
    assert_eq!(to.names("images"), ["sysemble-vm-0.5.0"]);
}

#[test]
fn an_image_for_the_other_processor_is_neither_imported_nor_started() {
    let from = Host::with("image-arm", true_image);
    let file = from.path("image.tar");
    from.done(
        "image.export",
        json!({"image": "sysemble-vm:0.5.0", "out": file}),
    );
    let to = Host::with("image-amd", |fixture| {
        without_image(fixture);
        *fixture.arch.lock().unwrap() = sysemble_api::Arch::X86_64;
    });
    let refused = to.client.call("image.import", json!({"file": file}));
    assert_eq!(
        error_code(&refused),
        "SYSEMBLE_HOST_UNSUPPORTED",
        "{refused}"
    );
    let said = "it is an image for aarch64 hosts, and this one is x86_64";
    assert!(error_message(&refused).contains(said), "{refused}");
    assert_eq!(to.names("images"), Vec::<String>::new());

    // Nor when somebody has put it there by hand, or brought a whole home.
    let to = Host::with("image-by-hand", |fixture| {
        *fixture.arch.lock().unwrap() = sysemble_api::Arch::X86_64;
    });
    let refused = to
        .client
        .call("env.up", json!({"name": "dev", "repo": to.fixture.repo}));
    assert_eq!(
        error_code(&refused),
        "SYSEMBLE_HOST_UNSUPPORTED",
        "{refused}"
    );
    assert!(error_message(&refused).contains(said), "{refused}");
    assert_eq!(to.names("workspaces"), Vec::<String>::new());
}

#[test]
fn a_damaged_image_never_appears() {
    let from = Host::with("image-hurt-from", true_image);
    let to = Host::with("image-hurt-to", without_image);
    let file = from.path("image.tar");
    from.done(
        "image.export",
        json!({"image": "sysemble-vm:0.5.0", "out": file}),
    );
    let whole = fs::read(&file).unwrap();
    let hurt = to.path("hurt.tar");
    let refused = |bytes: &[u8]| {
        fs::write(&hurt, bytes).unwrap();
        let said = to.client.call("image.import", json!({"file": hurt}));
        let code = match said["result"]["job"].as_str() {
            Some(job) => to.client.wait_job(job, 60)["result"]["error"]["code"].clone(),
            None => said["error"]["code"].clone(),
        };
        assert_eq!(code, "SYSEMBLE_INTEGRITY", "{said}");
        assert!(to.names("images").is_empty(), "{:?}", to.names("images"));
    };

    // A flipped byte in the disk; a file cut short in several places.
    let at = find(&file, b"the boot sector") as usize;
    let mut bytes = whole.clone();
    bytes[at] ^= 1;
    refused(&bytes);
    for length in [0, 100, 700, at + 10, whole.len() - 1100] {
        refused(&whole[..length]);
    }
    // A wrong digest in the manifest, of the same length.
    let said = sha(b"kernel");
    let mut bytes = whole.clone();
    let first = find(&file, said.as_bytes()) as usize;
    bytes[first..first + 64].copy_from_slice(sha(b"another").as_bytes());
    refused(&bytes);
    // Members that lead out: the names in the manifest and the headers.
    let evil: Vec<u8> = {
        let mut bytes = whole.clone();
        let mut from = 0;
        while let Some(at) = bytes[from..].windows(7).position(|part| part == b"vmlinuz") {
            bytes[from + at..from + at + 7].copy_from_slice(b"../linu");
            from += at + 7;
        }
        bytes
    };
    refused(&evil);
    assert!(!to.path("linu").exists() && !to.path("images/linu").exists());

    // Not such a file at all, and one that is not there.
    fs::write(&hurt, vec![b'x'; 4096]).unwrap();
    let said = to.client.call("image.import", json!({"file": hurt}));
    assert_eq!(error_code(&said), "SYSEMBLE_INTEGRITY", "{said}");
    let said = to
        .client
        .call("image.import", json!({"file": to.path("no")}));
    assert_eq!(error_code(&said), "SYSEMBLE_NOT_FOUND", "{said}");
}

#[test]
fn an_image_that_is_not_what_its_manifest_says_is_not_exported() {
    // The fixture's own image says `abc` of its disk.
    let host = Host::new("image-false");
    let out = host.path("image.tar");
    let job = host.job(
        "image.export",
        json!({"image": "sysemble-vm:0.5.0", "out": out}),
    );
    assert_eq!(job["error"]["code"], "SYSEMBLE_INTEGRITY", "{job}");
    assert!(!out.exists(), "the half-made file is still there");
}

#[test]
fn a_raw_disk_travels_as_an_image_with_the_name_it_is_given() {
    let from = Host::new("disk-from");
    let to = Host::new("disk-to");
    let raw = from.path("debian.raw");
    fs::write(&raw, IMAGE).unwrap();
    let file = from.path("debian.tar");
    let unnamed = from
        .client
        .call("image.export", json!({"image": raw, "out": file}));
    assert_eq!(
        error_code(&unnamed),
        "SYSEMBLE_INVALID_ARGUMENT",
        "{unnamed}"
    );
    assert!(!file.exists());
    from.done(
        "image.export",
        json!({"image": raw, "out": file, "name": "debian:13.0.0"}),
    );
    let taken = to.done("image.import", json!({"file": file}));
    assert_eq!(taken["kind"], "disk", "{taken}");
    let dir = PathBuf::from(taken["dir"].as_str().unwrap());
    assert_eq!(fs::read(dir.join("disk.img")).unwrap(), IMAGE);
    let about: Value =
        serde_json::from_slice(&fs::read(dir.join("sysemble-disk.json")).unwrap()).unwrap();
    assert_eq!(about["reference"], "debian:13.0.0");
    assert_eq!(about["arch"], "aarch64");
    assert_eq!(about["disk"]["sha256"], sha(IMAGE));
    // From there it goes on by its name.
    let on = to.path("on.tar");
    to.done("image.export", json!({"image": "debian:13.0.0", "out": on}));
    assert!(to.doctor()["detail"]
        .as_str()
        .unwrap()
        .contains("debian:13.0.0 (disk)"));
}

/// Left out, a raw disk's architecture is the host's; said, it is what is said.
#[test]
fn a_raw_disk_is_for_the_hosts_processor_unless_it_is_said() {
    use sysemble_api::Arch::{Aarch64, X86_64};
    for (here, other) in [(Aarch64, X86_64), (X86_64, Aarch64)] {
        let host = Host::with(&format!("disk-on-{}", here.as_str()), |fixture| {
            *fixture.arch.lock().unwrap() = here;
        });
        let raw = host.path("debian.raw");
        fs::write(&raw, IMAGE).unwrap();
        let travelled = |name: &str, said: Option<&str>| {
            let file = host.path(&format!("{name}.tar"));
            let mut params = json!({"image": raw, "out": file, "name": format!("{name}:13.0.0")});
            if let Some(said) = said {
                params["arch"] = json!(said);
            }
            host.done("image.export", params);
            let taken = host.done("image.import", json!({"file": file}));
            let about = Path::new(taken["dir"].as_str().unwrap()).join("sysemble-disk.json");
            let about: Value = serde_json::from_slice(&fs::read(about).unwrap()).unwrap();
            about["arch"].as_str().unwrap().to_string()
        };
        assert_eq!(travelled("own", None), here.as_str());
        assert_eq!(travelled("other", Some(other.as_str())), other.as_str());
    }
}

// ----------------------------------------------------------- checkpoints

#[test]
fn a_checkpoint_travels_as_a_state_that_is_no_workspace() {
    let from = Host::new("state-from");
    from.judged(TARGET, CHECK);
    let file = from.state_file();
    assert_eq!(
        fs::metadata(&file).unwrap().permissions().mode() & 0o777,
        0o600
    );
    let bytes = fs::read(&file).unwrap();
    assert!(!String::from_utf8_lossy(&bytes).contains("test-only-password"));
    let rows = oplog(from.home());
    let row = rows
        .iter()
        .find(|row| row["method"] == "checkpoint.export")
        .unwrap();
    assert_eq!(row["target"], "dev");
    assert!(row["summary"]
        .as_str()
        .unwrap()
        .starts_with("export: dev:c1 to "));

    let to = Host::new("state-to");
    let id = to.take_state(&file);
    let again = to.done("checkpoint.import", json!({"file": file}));
    assert_eq!(again["already_there"], true, "{again}");
    let listed = to.client.call("state.list", json!({}));
    let states = result(&listed)["states"].as_array().unwrap();
    assert_eq!(states.len(), 1, "{listed}");
    let state = &states[0];
    assert_eq!(state["id"], id.as_str());
    assert_eq!(state["workspace"], "dev");
    assert_eq!(state["checkpoint"], "c1");
    assert_eq!(state["base_image"], "sysemble-vm:0.5.0");
    assert_eq!(state["base_image_present"], true);
    assert_eq!(state["evidence"], json!(["e1"]));
    let disk = fs::read(from.path("workspaces/dev/checkpoints/c1/disk.img")).unwrap();
    assert_eq!(state["state_sha256"], sha(&disk));
    assert!(fs::read(to.path(&format!("replay-states/{id}/disk.img"))).unwrap() == disk);

    // No workspace of it anywhere.
    let envs = to.client.call("env.list", json!({"all": true}));
    assert_eq!(result(&envs)["envs"], json!([]), "{envs}");
    let up = to
        .client
        .call("env.up", json!({"name": "x", "from": format!("{id}:c1")}));
    assert!(up.get("error").is_some(), "{up}");

    let gone = to.client.call("state.rm", json!({"state": id}));
    assert_eq!(result(&gone)["state"], id.as_str());
    assert!(to.names("replay-states").is_empty());
    let gone = to.client.call("state.rm", json!({"state": id}));
    assert_eq!(error_code(&gone), "SYSEMBLE_NOT_FOUND", "{gone}");
}

#[test]
fn a_damaged_state_never_appears_and_what_a_cut_off_import_left_is_swept() {
    let from = Host::new("state-hurt-from");
    from.judged(TARGET, CHECK);
    let file = from.state_file();
    let whole = fs::read(&file).unwrap();
    let to = Host::with("state-hurt-to", |fixture| {
        let home = fixture.home.path();
        fs::create_dir_all(home.join("replay-states/.tmp-1-1/inputs")).unwrap();
        fs::create_dir_all(home.join("images/.tmp-sysemble-vm-0.6.0-import-1-1")).unwrap();
        // An installation of the app's is not this module's to remove.
        fs::create_dir_all(home.join("images/.tmp-sysemble-vm-0.7.0-1")).unwrap();
    });
    assert!(to.names("replay-states").is_empty());
    assert_eq!(to.names("images"), [".tmp-sysemble-vm-0.7.0-1", "0.5.0"]);

    let hurt = to.path("hurt.tar");
    fs::write(&hurt, &whole).unwrap();
    flip(&hurt, find(&hurt, IMAGE) + 5);
    let job = to.job("checkpoint.import", json!({"file": hurt}));
    assert_eq!(job["error"]["code"], "SYSEMBLE_INTEGRITY", "{job}");
    fs::write(&hurt, &whole[..whole.len() - 5000]).unwrap();
    let job = to.job("checkpoint.import", json!({"file": hurt}));
    assert_eq!(job["error"]["code"], "SYSEMBLE_INTEGRITY", "{job}");
    assert!(to.names("replay-states").is_empty());

    // The other kind of archive is told apart.
    let said = to.client.call("image.import", json!({"file": file}));
    assert_eq!(error_code(&said), "SYSEMBLE_INVALID_ARGUMENT", "{said}");
    assert!(said["error"]["next"]
        .as_str()
        .unwrap()
        .contains("checkpoint import"));
}

#[test]
fn a_private_key_and_a_lost_input_stay_out_and_are_named() {
    let host = Host::new("state-key");
    fs::create_dir_all(host.fixture.repo.join("keys")).unwrap();
    fs::write(host.fixture.repo.join("keys/id"), "a private key\n").unwrap();
    host.driver
        .set_work_file("/work/keys/id", b"a private key\n");
    let target = TARGET.replace("password: test-only-password", "key: keys/id");
    host.judged(&target, CHECK);
    fs::remove_file(host.path(&format!("artifacts/sha256/{}", sha(TOOL)))).unwrap();
    let out = host.path("state.tar");
    let made = host.done(
        "checkpoint.export",
        json!({"env": "dev", "checkpoint": "c1", "out": out}),
    );
    assert_eq!(
        made["withheld"],
        json!([
            {"role": "key", "path": "keys/id", "sha256": sha(b"a private key\n"), "reason": "secret"},
            {"role": "copy_src", "path": "tools/tool.sh", "sha256": sha(TOOL), "reason": "missing"},
        ])
    );
    let bytes = fs::read(&out).unwrap();
    assert!(!String::from_utf8_lossy(&bytes).contains("a private key"));

    // An input that is no longer what it is called stops the export.
    let image = host.path(&format!("artifacts/sha256/{}", sha(IMAGE)));
    fs::set_permissions(&image, fs::Permissions::from_mode(0o600)).unwrap();
    fs::write(&image, b"other").unwrap();
    let out = host.path("other.tar");
    let job = host.job(
        "checkpoint.export",
        json!({"env": "dev", "checkpoint": "c1", "out": out}),
    );
    assert_eq!(job["error"]["code"], "SYSEMBLE_INTEGRITY", "{job}");
    assert!(!out.exists());
}

// ---------------------------------------------------------------- replays

#[test]
fn a_verdict_is_reproduced_on_another_machine_and_the_replay_is_on_record() {
    let from = Host::new("replay-from");
    from.judged(TARGET, CHECK);
    let (file, bundle) = (from.state_file(), bundle(&from, "e1"));
    let to = Host::new("replay-to");
    let state = to.take_state(&file);
    let params = json!({"bundle": bundle, "state": state, "withheld": withheld(&to)});
    let job = to.job("verify.replay", params);
    assert_eq!(job["state"], "succeeded", "{job}");
    assert_eq!(job["exit_code"], 0, "{job}");
    let replay = &job["result"];
    assert_eq!(replay["outcome"], "reproduced", "{replay}");
    assert_eq!(replay["first_difference"], Value::Null);
    assert_eq!(replay["original"]["evidence"], "e1");
    assert_eq!(replay["original"]["signature"]["signed"], false);
    assert_eq!(replay["state"]["tied_by"], "input_digests");
    assert_eq!(replay["environment_differences"], json!([]), "{replay}");

    // Evidence like any other, of no workspace, and tied to the bundle.
    let evidence = to.client.call("evidence.get", json!({"id": "e1"}));
    let manifest = &result(&evidence)["manifest"];
    assert_eq!(manifest["workspace"], format!("replay:{state}"));
    assert_eq!(manifest["origin"]["checkpoint"], Value::Null);
    assert_eq!(manifest["inputs"]["check_sha256"], sha(CHECK.as_bytes()));
    assert_eq!(manifest["inputs"]["target_sha256"], sha(TARGET.as_bytes()));
    assert!(manifest.get("baseline").is_none(), "{manifest}");
    let verified = to.client.call("evidence.verify", json!({}));
    assert_eq!(result(&verified)["checked"], json!(["e1"]));
    // It goes out as a bundle that holds, like any other.
    let report = sysemble_verify::check(&crate::bundle(&to, "e1"), None);
    assert!(report.holds(), "{report:?}");
    let record = fs::read(to.path("replays/e1.json")).unwrap();
    assert_eq!(serde_json::from_slice::<Value>(&record).unwrap(), *replay);
    let row = oplog(to.home())
        .into_iter()
        .find(|row| row["method"] == "verify.replay" && row["actor"] == "system")
        .unwrap();
    assert_eq!(row["params_sha256"], sha(&record));
    assert_eq!(row["target"], "e1");
    let listed = to.client.call("state.list", json!({}));
    assert_eq!(result(&listed)["replays"][0], *replay);
    assert!(to.names("runners").is_empty());
}

#[test]
fn another_outcome_is_reported_with_the_first_step_that_differs() {
    let from = Host::new("differs-from");
    from.judged(TARGET, CHECK);
    let (file, bundle) = (from.state_file(), bundle(&from, "e1"));
    let to = Host::new("differs-to");
    to.driver
        .set_command("cat /etc/version", b"2.0\n", b"", 0, Duration::ZERO);
    let state = to.take_state(&file);
    let params = json!({"bundle": bundle, "state": state, "withheld": withheld(&to)});
    let job = to.job("verify.replay", params);
    assert_eq!(job["exit_code"], 1, "{job}");
    let replay = &job["result"];
    assert_eq!(replay["outcome"], "differs", "{replay}");
    let difference = &replay["first_difference"];
    assert_eq!(difference["run"], 1);
    assert_eq!(difference["step"], 3);
    assert_eq!(difference["field"], "verdict");
    assert_eq!(difference["original"], "pass");
    assert_eq!(difference["replayed"], "fail");
    assert_eq!(difference["may_vary"], "command");
    assert_eq!(replay["evidence"], "e1");
}

#[test]
fn a_verdict_on_a_peer_machine_is_replayed_by_its_own_rules() {
    let from = Host::new("peer-from");
    from.judged(PEER_TARGET, PEER_CHECK);
    let (file, bundle) = (from.state_file(), bundle(&from, "e1"));
    let to = Host::new("peer-to");
    let state = to.take_state(&file);
    let replay = to.done("verify.replay", json!({"bundle": bundle, "state": state}));
    assert_eq!(replay["outcome"], "reproduced", "{replay}");
    let launched = to.peers.with(|state| state.launched.clone());
    assert_eq!(launched.len(), 1, "{launched:?}");
    assert!(!launched[0].network && launched[0].window.is_none());
    assert_eq!(launched[0].memory_mb, 512);

    // A machine that behaves otherwise.
    to.peers
        .with(|state| state.serial_on_start = b"kernel panic\n".to_vec());
    let job = to.job("verify.replay", json!({"bundle": bundle, "state": state}));
    assert_eq!(job["result"]["outcome"], "differs", "{job}");
    assert_eq!(job["result"]["first_difference"]["may_vary"], "time");
}

fn write_checker_image(dir: &Path, disk: &[u8]) {
    fs::create_dir_all(dir).unwrap();
    fs::write(dir.join("checker.img"), disk).unwrap();
    let manifest = json!({
        "schema": 1, "name": checker::IMAGE_NAME, "version": checker::IMAGE_VERSION,
        "protocol": sysemble_runtime::target::peer::checker::PROTOCOL, "arch": "arm64",
        "disk": {"path": "checker.img", "size_bytes": disk.len(), "sha256": sha(disk)},
    });
    fs::write(dir.join(checker::MANIFEST_FILE), manifest.to_string()).unwrap();
}

#[test]
fn a_verdict_with_a_checker_is_replayed_with_the_same_checkers_image() {
    let target = PEER_TARGET.replace(
        "network: none\n",
        "access:\n  ssh:\n    user: root\n    password: test-only-password\n",
    );
    let check = PEER_CHECK.to_string() + "  - assert: {exec: \"cat /etc/version\"}\n";
    let named = format!("images/sysemble-checker-{}", checker::IMAGE_VERSION);
    let answers = |exit_code: i32| {
        move |others: FakePeerHost| {
            let host = FakeCheckerHost::new(others);
            host.with(|state| {
                let ran = Ran {
                    exit_code,
                    stdout: b"1.0\n".to_vec(),
                    stderr: Vec::new(),
                };
                state.commands.insert("cat /etc/version".to_string(), ran);
            });
            host
        }
    };
    let from = Host::beside(
        "checker-from",
        |fixture| write_checker_image(&fixture.home.path().join(&named), &[6; 4096]),
        Some(&answers(0)),
    );
    let verdict = from.judged(&target, &check);
    assert_eq!(verdict["verdict"], "pass", "{verdict}");
    let (file, bundle) = (from.state_file(), bundle(&from, "e1"));
    let image = from.path("checker.tar");
    let reference = format!("sysemble-checker:{}", checker::IMAGE_VERSION);
    from.done("image.export", json!({"image": reference, "out": image}));

    // Without the image, offline: what is missing and how to bring it.
    let to = Host::beside("checker-to", |_| {}, Some(&answers(0)));
    let state = to.take_state(&file);
    let held = to.path("withheld");
    fs::create_dir(&held).unwrap();
    fs::write(held.join("target.yaml"), &target).unwrap();
    let params = json!({"bundle": bundle, "state": state, "withheld": held});
    set_offline(&to, true);
    let missing = to.client.call("verify.replay", params.clone());
    assert_eq!(
        error_code(&missing),
        "SYSEMBLE_HOST_UNSUPPORTED",
        "{missing}"
    );
    assert!(missing["error"]["next"]
        .as_str()
        .unwrap()
        .contains("sysemble image import"));
    let detail = to.doctor()["detail"].as_str().unwrap().to_string();
    assert!(detail.contains("checker's image"), "{detail}");

    let taken = to.done("image.import", json!({"file": image}));
    assert_eq!(taken["kind"], "checker", "{taken}");
    let detail = to.doctor()["detail"].as_str().unwrap().to_string();
    assert!(
        detail.contains(&reference) && !detail.contains("checker's image"),
        "{detail}"
    );
    let replay = to.done("verify.replay", params.clone());
    assert_eq!(replay["outcome"], "reproduced", "{replay}");

    // Another checker's image is not the machine the verdict ran in.
    write_checker_image(&to.path(&named), &[8; 4096]);
    let other = to.client.call("verify.replay", params.clone());
    assert_eq!(error_code(&other), "SYSEMBLE_HOST_UNSUPPORTED", "{other}");
    // And another answer from the target is a difference.
    let to = Host::beside(
        "checker-differs",
        |fixture| write_checker_image(&fixture.home.path().join(&named), &[6; 4096]),
        Some(&answers(4)),
    );
    let mut params = params;
    params["state"] = json!(to.take_state(&file));
    let job = to.job("verify.replay", params);
    assert_eq!(job["result"]["outcome"], "differs", "{job}");
    assert_eq!(job["result"]["first_difference"]["step"], 3, "{job}");
}

#[test]
fn what_does_not_belong_together_or_was_changed_is_not_run() {
    let from = Host::new("refuse-from");
    from.judged(TARGET, CHECK);
    let (file, bundle) = (from.state_file(), bundle(&from, "e1"));
    let to = Host::new("refuse-to");
    let state = to.take_state(&file);
    let good = json!({"bundle": bundle, "state": state, "withheld": withheld(&to)});
    let refused = |params: &Value, code: &str, words: &str| {
        let said = to.client.call("verify.replay", params.clone());
        let error = match said["result"]["job"].as_str() {
            Some(job) => to.client.wait_job(job, 60)["result"]["error"].clone(),
            None => said["error"].clone(),
        };
        assert_eq!(error["code"], code, "{error}");
        assert!(
            error["message"].as_str().unwrap().contains(words),
            "{error}"
        );
        assert!(to.names("replays").is_empty());
        assert!(!to.names("evidence").contains(&"e1".to_string()));
    };

    let mut without = good.clone();
    without.as_object_mut().unwrap().remove("withheld");
    refused(&without, "SYSEMBLE_NOT_FOUND", "password");
    fs::write(
        to.path("withheld/target.yaml"),
        TARGET.replace("test-only", "other"),
    )
    .unwrap();
    refused(&good, "SYSEMBLE_NOT_FOUND", "not the file");
    withheld(&to);

    // A file of the bundle that no step reads: found all the same.
    let stdout = bundle.join("evidence/steps/3/stdout");
    fs::write(&stdout, "9.9\n").unwrap();
    refused(&good, "SYSEMBLE_INTEGRITY", "steps/3/stdout");
    fs::write(&stdout, "1.0\n").unwrap();
    fs::write(bundle.join("extra"), "x").unwrap();
    refused(&good, "SYSEMBLE_INTEGRITY", "extra");
    fs::remove_file(bundle.join("extra")).unwrap();

    // Another check under the same verdict, with the manifest made to fit.
    let check = bundle.join("evidence/check.yaml");
    fs::write(&check, CHECK.replace("1.0", "2.0")).unwrap();
    list_bundle(&bundle);
    refused(&good, "SYSEMBLE_INTEGRITY", "check file");
    fs::write(&check, CHECK).unwrap();

    // A bundle that names another state, by digest or by its images.
    change_verdict(&bundle, |verdict| {
        verdict["machine"]["checkpoint_sha256"] = json!("0".repeat(64))
    });
    refused(&good, "SYSEMBLE_INTEGRITY", "digest");
    change_verdict(&bundle, |verdict| {
        verdict["machine"]
            .as_object_mut()
            .unwrap()
            .remove("checkpoint_sha256");
        verdict["machine"]["images"] = json!([]);
    });
    refused(&good, "SYSEMBLE_INTEGRITY", "does not name the image");
    change_verdict(&bundle, |verdict| {
        verdict["format"] = json!("sysemble.dev/evidence-bundle/v2")
    });
    refused(
        &good,
        "SYSEMBLE_INVALID_ARGUMENT",
        "only `sysemble.dev/evidence-bundle/v1`",
    );

    let mut other = good.clone();
    other["state"] = json!("rs-000000000000");
    refused(&other, "SYSEMBLE_NOT_FOUND", "no replay state");
}

#[test]
fn another_base_image_is_refused_with_the_import_hint() {
    let from = Host::new("base-from");
    from.judged(TARGET, CHECK);
    let (file, bundle) = (from.state_file(), bundle(&from, "e1"));
    let to = Host::with("base-to", true_image);
    let state = to.take_state(&file);
    let listed = to.client.call("state.list", json!({}));
    assert_eq!(result(&listed)["states"][0]["base_image_present"], false);
    let params = json!({"bundle": bundle, "state": state, "withheld": withheld(&to)});
    let said = to.client.call("verify.replay", params);
    assert_eq!(error_code(&said), "SYSEMBLE_HOST_UNSUPPORTED", "{said}");
    assert!(said["error"]["next"]
        .as_str()
        .unwrap()
        .contains("sysemble image import"));
}

#[test]
fn a_bundle_made_to_look_like_a_verdict_on_a_state_is_not_run() {
    let from = Host::new("own-from");
    from.judged(TARGET, CHECK);
    let (file, bundle) = (from.state_file(), bundle(&from, "e1"));
    fs::write(
        bundle.join("evidence/target.yaml"),
        "apiVersion: sysemble.dev/target/v1\nbackend: workspace\nimage: checkpoint\narch: aarch64\n",
    )
    .unwrap();
    list_bundle(&bundle);
    let to = Host::new("own-to");
    let params = json!({"bundle": bundle, "state": to.take_state(&file)});
    let job = to.job("verify.replay", params.clone());
    assert_eq!(job["error"]["code"], "SYSEMBLE_INTEGRITY", "{job}");
    assert!(to.names("evidence").is_empty(), "something ran");
    // Of another checkpoint: that is said first.
    change_verdict(&bundle, |verdict| {
        verdict["machine"]["checkpoint"] = json!("c9")
    });
    let said = to.client.call("verify.replay", params);
    assert_eq!(error_code(&said), "SYSEMBLE_INTEGRITY", "{said}");
}

#[test]
fn a_signature_is_checked_before_anything_runs() {
    let from = Host::new("signed-from");
    from.judged(PEER_TARGET, PEER_CHECK);
    let (file, bundle) = (from.state_file(), bundle(&from, "e1"));
    let keys = from.path("signing");
    fs::create_dir(&keys).unwrap();
    let keygen = |args: &[&str]| {
        let status = std::process::Command::new("ssh-keygen")
            .args(args)
            .current_dir(&keys)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .unwrap();
        assert!(status.success(), "{args:?}");
    };
    let signers = |key: &str| {
        let public = fs::read_to_string(keys.join(format!("{key}.pub"))).unwrap();
        let mut parts = public.split_whitespace();
        let (kind, text) = (parts.next().unwrap(), parts.next().unwrap());
        format!("lead@example.invalid namespaces=\"sysemble-evidence\" {kind} {text}\n")
    };
    for key in ["mine", "other"] {
        keygen(&["-q", "-t", "ed25519", "-N", "", "-C", "test", "-f", key]);
    }
    let manifest = bundle.join("MANIFEST.sha256");
    let sign = || {
        let _ = fs::remove_file(bundle.join("MANIFEST.sha256.sig"));
        keygen(&[
            "-Y",
            "sign",
            "-f",
            "mine",
            "-n",
            "sysemble-evidence",
            manifest.to_str().unwrap(),
        ]);
    };
    sign();
    fs::write(bundle.join("SIGNERS"), signers("mine")).unwrap();
    fs::write(keys.join("wrong"), signers("other")).unwrap();
    fs::write(keys.join("right"), signers("mine")).unwrap();

    let to = Host::new("signed-to");
    let state = to.take_state(&file);
    let params = json!({"bundle": bundle, "state": state});
    let replay = to.done("verify.replay", params.clone());
    let signature = &replay["original"]["signature"];
    assert_eq!(signature["signer"], "lead@example.invalid", "{replay}");
    assert_eq!(signature["signers"], "bundle");
    let mut given = params.clone();
    given["signers"] = json!(keys.join("right"));
    let replay = to.done("verify.replay", given.clone());
    assert_eq!(replay["original"]["signature"]["signers"], "given");
    given["signers"] = json!(keys.join("wrong"));
    let launched = || to.peers.with(|state| state.launched.len());
    let before = launched();
    let job = to.job("verify.replay", given.clone());
    assert_eq!(job["error"]["code"], "SYSEMBLE_INTEGRITY", "{job}");

    // The manifest made to fit a change, and the old signature left on it.
    fs::write(bundle.join("report.html"), "changed").unwrap();
    let old = fs::read(bundle.join("MANIFEST.sha256.sig")).unwrap();
    for name in ["MANIFEST.sha256.sig", "SIGNERS"] {
        fs::remove_file(bundle.join(name)).unwrap();
    }
    list_bundle(&bundle);
    fs::write(bundle.join("MANIFEST.sha256.sig"), old).unwrap();
    fs::write(bundle.join("SIGNERS"), signers("mine")).unwrap();
    let job = to.job("verify.replay", params.clone());
    assert_eq!(job["error"]["code"], "SYSEMBLE_INTEGRITY", "{job}");
    assert!(
        job["error"]["message"]
            .as_str()
            .unwrap()
            .contains("signature"),
        "{job}"
    );

    // Unsigned, where a list of signers was given.
    fs::remove_file(bundle.join("MANIFEST.sha256.sig")).unwrap();
    given["signers"] = json!(keys.join("right"));
    let job = to.job("verify.replay", given);
    assert_eq!(job["error"]["code"], "SYSEMBLE_INTEGRITY", "{job}");
    assert_eq!(launched(), before, "something ran");
}

// ---------------------------------------------------------------- offline

fn set_offline(host: &Host, offline: bool) {
    let text = json!({"language": "en", "offline": offline}).to_string();
    fs::write(host.path("settings.json"), text).unwrap();
}

#[test]
fn offline_a_workspace_gets_no_network_and_asking_for_one_is_refused() {
    let host = Host::new("offline-up");
    let repo = host.fixture.repo.clone();
    set_offline(&host, true);
    let up = |params: Value| {
        let mut all = json!({"name": "dev", "repo": repo});
        for (key, value) in params.as_object().unwrap() {
            all[key] = value.clone();
        }
        host.client.call("env.up", all)
    };
    let refused = up(json!({"network": "on"}));
    assert_eq!(
        error_code(&refused),
        "SYSEMBLE_HOST_UNSUPPORTED",
        "{refused}"
    );
    assert_eq!(refused["error"]["details"]["offline"], true);
    assert!(refused["error"]["next"]
        .as_str()
        .unwrap()
        .contains("--network off"));
    assert!(!host.path("workspaces/dev").exists());

    let started = up(json!({}));
    let job = result(&started)["job"].as_str().unwrap();
    assert_eq!(
        host.client.wait_job(job, 60)["result"]["state"],
        "succeeded"
    );
    let status = host.client.call("env.status", json!({"env": "dev"}));
    assert_eq!(result(&status)["channels"]["network"], "off", "{status}");
    assert!(status.to_string().contains("offline"), "{status}");

    let doctor = host.doctor();
    let detail = doctor["detail"].as_str().unwrap();
    assert_eq!(doctor["ok"], true, "{doctor}");
    assert!(
        detail.contains("0 way(s) to the outside opened, 1 refused"),
        "{detail}"
    );
    assert!(detail.contains("sysemble-vm:0.5.0"), "{detail}");
}

#[test]
fn offline_a_workspace_with_a_network_is_not_started_again_and_nothing_is_touched() {
    let host = Host::new("offline-again");
    let waited = host.client.up("dev", &host.fixture.repo, json!({}));
    assert_eq!(waited["result"]["state"], "succeeded", "{waited}");
    let made = host.client.call("env.checkpoint", json!({"env": "dev"}));
    assert_eq!(result(&made)["checkpoint"], "c1");
    set_offline(&host, true);
    // It runs with its network on: that is not readiness.
    let doctor = host.doctor();
    assert_eq!(doctor["ok"], false, "{doctor}");
    assert!(doctor["detail"]
        .as_str()
        .unwrap()
        .contains("network on: dev"));
    for (method, params) in [
        ("env.restore", json!({"env": "dev", "checkpoint": "c1"})),
        ("env.reset", json!({"env": "dev"})),
    ] {
        let refused = host.client.call(method, params);
        assert_eq!(
            error_code(&refused),
            "SYSEMBLE_HOST_UNSUPPORTED",
            "{refused}"
        );
        let status = host.client.call("env.status", json!({"env": "dev"}));
        assert_eq!(result(&status)["state"], "ready", "{method}: {status}");
    }
    // The way out the refusal names.
    host.client.call("env.down", json!({"env": "dev"}));
    let waited = host
        .client
        .up("dev", &host.fixture.repo, json!({"network": "off"}));
    assert_eq!(waited["result"]["state"], "succeeded", "{waited}");
    // From a node of a workspace that had one: without.
    let waited = host
        .client
        .call("env.up", json!({"name": "two", "from": "dev:c1"}));
    let job = result(&waited)["job"].as_str().unwrap();
    assert_eq!(
        host.client.wait_job(job, 60)["result"]["state"],
        "succeeded"
    );
    let status = host.client.call("env.status", json!({"env": "two"}));
    assert_eq!(result(&status)["channels"]["network"], "off", "{status}");
}

#[test]
fn offline_a_missing_image_is_refused_with_how_to_bring_it() {
    let host = Host::with("offline-image", without_image);
    set_offline(&host, true);
    let refused = host
        .client
        .call("env.up", json!({"name": "dev", "repo": host.fixture.repo}));
    assert_eq!(
        error_code(&refused),
        "SYSEMBLE_HOST_UNSUPPORTED",
        "{refused}"
    );
    assert!(refused["error"]["next"]
        .as_str()
        .unwrap()
        .contains("sysemble image import"));
    let doctor = host.doctor();
    assert_eq!(doctor["ok"], false, "{doctor}");
    assert!(doctor["detail"].as_str().unwrap().contains("is missing"));
    // Asked for by name, the same.
    let refused = host.client.call(
        "image.export",
        json!({"image": "sysemble-vm:9.9.9", "out": host.path("x.tar")}),
    );
    assert!(refused["error"]["next"]
        .as_str()
        .unwrap()
        .contains("sysemble image import"));
    assert!(!host.path("x.tar").exists());
}

#[test]
fn offline_verdicts_exports_and_replays_go_on() {
    let host = Host::new("offline-work");
    set_offline(&host, true);
    host.judged(PEER_TARGET, PEER_CHECK);
    let state = host.take_state(&host.state_file());
    let replay = host.done(
        "verify.replay",
        json!({"bundle": bundle(&host, "e1"), "state": state}),
    );
    assert_eq!(replay["outcome"], "reproduced", "{replay}");
    let detail = host.doctor()["detail"].as_str().unwrap().to_string();
    assert!(
        detail.contains("0 way(s) to the outside opened, 0 refused"),
        "{detail}"
    );
}
