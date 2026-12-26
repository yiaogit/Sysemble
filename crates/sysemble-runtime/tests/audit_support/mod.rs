//! What the tests of a look at a system's disk share: a runtime whose
//! machines are stand-ins, the reader among them, and a look at what a
//! verdict left.
#![allow(dead_code)]

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use super::support::*;
use super::val_support;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use sysemble_runtime::supervisor::SupervisorConfig;
use sysemble_runtime::target::peer::fake::FakePeerHost;
use sysemble_runtime::target::peer::reader::fake::{FakeReaderHost, Trouble};
use sysemble_runtime::target::peer::reader::{self, image};
use sysemble_runtime::target::FakeTarget;

/// The disk that was handed in: what it holds is nothing to the stand-ins.
pub const DISK: &[u8] = &[7u8; 8192];
pub const SERIAL: &[u8] = b"[    0.000000] Linux version 6.1.0\nhost login: \n";
pub const PEER: &str = "apiVersion: sysemble.dev/target/v1\nimage: out/disk.img\narch: aarch64\nbackend: peer\nmemory_mb: 512\nnetwork: none\n";
pub const EMULATED: &str = "apiVersion: sysemble.dev/target/v1\nimage: out/disk.img\narch: x86_64\nmemory_mb: 256\naccess:\n  ssh:\n    user: root\n    password: test-only-password\n";
pub const SYSTEM: &str = "apiVersion: sysemble.dev/system/v1\nname: Fieldbox\nversion: \"0.3\"\naccounts:\n  root: {uid: 0, login: none}\nports: [8080]\n";

/// Both kinds of target, each with steps that start it and look at it.
pub const TARGETS: [(&str, &str); 2] = [
    (
        "peer.yaml",
        "  - boot: {}\n  - assert: {serial: \"host login:\"}\n",
    ),
    (
        "emulated.yaml",
        "  - boot: {}\n  - assert: {exec: \"cat /etc/version\", expect_stdout: \"0.3\"}\n",
    ),
];

pub fn sha256(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// An image of a reader, as its recipe leaves one. With `extra`, its
/// manifest says more.
pub fn write_reader_image(dir: &Path, fill: u8, extra: Value) {
    let disk = vec![fill; 4096];
    fs::create_dir_all(dir).unwrap();
    fs::write(dir.join("reader.img"), &disk).unwrap();
    let mut manifest = json!({
        "schema": 1, "name": image::IMAGE_NAME, "version": image::IMAGE_VERSION,
        "protocol": reader::PROTOCOL, "arch": "arm64",
        "disk": {"path": "reader.img", "size_bytes": disk.len(), "sha256": sha256(&disk)},
    });
    for (field, value) in extra.as_object().unwrap() {
        manifest[field] = value.clone();
    }
    fs::write(dir.join(image::MANIFEST_FILE), manifest.to_string()).unwrap();
}

/// What a recipe run with `--with-openscap` adds.
pub fn with_openscap() -> Value {
    json!({
        "filesystems": ["ext4", "squashfs"],
        "openscap": {"version": "1.4.2"},
        "content": [{"file": "ssg-linux-general-ds.xml", "version": "0.1.80"}],
    })
}

pub struct Bench {
    /// Runs as long as the bench does.
    pub runtime: sysemble_runtime::RuntimeHandle,
    pub fixture: Fixture,
    pub reader: FakeReaderHost,
    pub peers: FakePeerHost,
    pub emulated: Arc<FakeTarget>,
    pub client: Client,
}

impl Bench {
    pub fn new(tag: &str) -> Bench {
        Bench::with(tag, |_| {})
    }

    pub fn with(tag: &str, change: impl FnOnce(&mut SupervisorConfig)) -> Bench {
        let bench = Bench::on(Fixture::new(tag), false, change);
        let up = bench.client.up("dev", &bench.fixture.repo, json!({}));
        assert_eq!(up["result"]["state"], "succeeded", "{up}");
        fs::create_dir_all(bench.fixture.repo.join("out")).unwrap();
        bench.write("out/disk.img", DISK);
        bench.write("peer.yaml", PEER);
        bench.write("emulated.yaml", EMULATED);
        bench.write("system.yaml", SYSTEM);
        bench
    }

    /// A runtime on `fixture`; `again`: it has been on it before.
    pub fn on(fixture: Fixture, again: bool, change: impl FnOnce(&mut SupervisorConfig)) -> Bench {
        val_support::write_runtime_key(fixture.home.path());
        let peers = FakePeerHost::new();
        peers.with(|state| state.serial_on_start = SERIAL.to_vec());
        let reader = FakeReaderHost::new(Arc::new(peers.clone()));
        let emulated = Arc::new(FakeTarget::new());
        emulated.set_command("cat /etc/version", b"0.3\n", b"", 0, Duration::ZERO);
        emulated.set_work_file("/work/out/disk.img", DISK);
        let mut config = fixture
            .config()
            .with_peer_host(Arc::new(reader.clone()))
            .with_target_driver(emulated.clone());
        config.executor = val_support::ValExecutor::new("");
        // Below what `taking_memory` asks for.
        config.limits.max_memory_mb = 16_000;
        let images = fixture.home.path().join("reader-image");
        if !again {
            write_reader_image(&images, 6, with_openscap());
        }
        config.reader.image_dir = Some(images);
        change(&mut config);
        let runtime = fixture.start_with(config, !again, again, None);
        let client = Client::new(runtime.socket_path());
        Bench {
            runtime,
            fixture,
            reader,
            peers,
            emulated,
            client,
        }
    }

    pub fn home(&self) -> &Path {
        self.fixture.home.path()
    }

    /// Where this bench has the reader's image.
    pub fn image_dir(&self) -> PathBuf {
        self.home().join("reader-image")
    }

    pub fn write(&self, name: &str, bytes: impl AsRef<[u8]>) {
        fs::write(self.fixture.repo.join(name), bytes).unwrap();
    }

    /// A check of `steps` on the target in `target`, as `check.yaml`.
    pub fn check(&self, target: &str, steps: &str) {
        self.write(
            "check.yaml",
            format!("apiVersion: sysemble.dev/check/v1\ntarget: {target}\nsteps:\n{steps}"),
        );
    }

    /// `check.run` or `verify.run` on `check.yaml`; the job.
    pub fn start(&self, method: &str) -> String {
        let started = self
            .client
            .call(method, json!({"env": "dev", "file": "check.yaml"}));
        assert!(started.get("error").is_none(), "{started}");
        started["result"]["job"].as_str().unwrap().to_string()
    }

    /// The job at its end, and nothing left of what it made.
    pub fn ended(&self, job: &str) -> Value {
        let waited = self.client.wait_job(job, 60);
        self.nothing_left();
        result(&waited).clone()
    }

    /// Why `method` was not even begun with `check.yaml`.
    pub fn refused(&self, method: &str, code: &str) -> Value {
        let frame = self
            .client
            .call(method, json!({"env": "dev", "file": "check.yaml"}));
        assert_eq!(error_code(&frame), code, "{method}: {frame}");
        frame["error"].clone()
    }

    /// A self-test of `check.yaml`; its result.
    pub fn tested(&self) -> Value {
        self.ended(&self.start("check.run"))["result"].clone()
    }

    /// A verdict on `check.yaml`.
    pub fn judged(&self) -> Judged {
        let job = self.ended(&self.start("verify.run"));
        let result = job["result"].clone();
        let id = result["evidence"].as_str().unwrap_or("").to_string();
        assert!(!id.is_empty(), "no evidence: {job}");
        let verified = self.client.call("evidence.verify", json!({"id": id}));
        assert!(verified.get("error").is_none(), "{verified}");
        let got = self.client.call("evidence.get", json!({"id": id}));
        Judged {
            steps: result["runs"][0]["steps"].as_array().unwrap().clone(),
            manifest: got["result"]["manifest"].clone(),
            dir: self.home().join("evidence").join(&id),
            id,
            result,
        }
    }

    pub fn trouble(&self, trouble: Trouble) {
        self.reader.with(|state| state.trouble = trouble);
    }

    /// Who takes memory now.
    pub fn occupants(&self) -> String {
        taking_memory(&self.client, &self.fixture.repo)
    }

    /// Of the readers: no directory, no socket, no memory.
    pub fn nothing_left(&self) {
        let left: Vec<PathBuf> = fs::read_dir(self.home().join("runners"))
            .map(|entries| entries.flatten().map(|entry| entry.path()).collect())
            .unwrap_or_default();
        assert!(left.is_empty(), "{left:?}");
        let sockets: Vec<String> = fs::read_dir(self.home().join("run"))
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name.starts_with("peer-"))
            .collect();
        assert!(sockets.is_empty(), "{sockets:?}");
        let occupants = self.occupants();
        assert!(!occupants.contains("reader:"), "{occupants}");
        assert!(!occupants.contains("verdict:"), "{occupants}");
    }

    pub fn launched(&self) -> usize {
        self.reader.with(|state| state.launched.len())
    }

    /// Wait until a reader has been started.
    pub fn a_reader_runs(&self) {
        assert!(wait_until(Duration::from_secs(20), || self.launched() > 0));
    }
}

pub struct Judged {
    pub id: String,
    pub result: Value,
    pub steps: Vec<Value>,
    pub manifest: Value,
    pub dir: PathBuf,
}

impl Judged {
    pub fn bytes(&self, name: &str) -> Vec<u8> {
        fs::read(self.dir.join(name)).unwrap_or_else(|error| panic!("{name}: {error}"))
    }

    pub fn json(&self, name: &str) -> Value {
        serde_json::from_slice(&self.bytes(name)).unwrap()
    }

    /// The names of all files below `dir` of the evidence.
    pub fn names(&self, dir: &str) -> Vec<String> {
        fn walk(top: &Path, dir: &Path, found: &mut Vec<String>) {
            for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    walk(top, &path, found);
                } else {
                    let name = path.strip_prefix(top).unwrap().to_string_lossy();
                    found.push(name.into_owned());
                }
            }
        }
        let mut found = Vec::new();
        walk(&self.dir, &self.dir.join(dir), &mut found);
        found.sort();
        found
    }
}

/// Every rule of the report by its id.
pub fn rules_of(report: &Value) -> BTreeMap<String, Value> {
    report["rules"]
        .as_array()
        .unwrap()
        .iter()
        .map(|rule| (rule["id"].as_str().unwrap().to_string(), rule.clone()))
        .collect()
}
