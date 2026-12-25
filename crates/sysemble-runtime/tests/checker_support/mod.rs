//! What the tests of a verdict with a checker machine share: a runtime with
//! stand-in machines, and a look at what a verdict left.
#![allow(dead_code)]

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use super::support::*;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use sysemble_runtime::supervisor::SupervisorConfig;
use sysemble_runtime::target::peer::checker::fake::{FakeCheckerHost, Ran};
use sysemble_runtime::target::peer::checker::{self, image, Patience};
use sysemble_runtime::target::peer::fake::FakePeerHost;
use sysemble_runtime::target::FakeTarget;

pub const PASSWORD: &str = "only-for-this-verdict";
pub const SERIAL: &[u8] = b"[    0.000000] Linux version 6.1.0\nhost login: \n";
pub const TARGET: &str = "apiVersion: sysemble.dev/target/v1\nimage: out/disk.img\narch: aarch64\nbackend: peer\nmemory_mb: 512\naccess:\n  ssh:\n    user: root\n    password: only-for-this-verdict\n    port: 2200\n";

pub struct Bench {
    /// Runs as long as the bench does.
    _runtime: sysemble_runtime::RuntimeHandle,
    pub fixture: Fixture,
    pub host: FakeCheckerHost,
    pub client: Client,
}

pub fn sha256(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

pub fn write_checker_image(dir: &Path) {
    let disk = vec![6u8; 4096];
    fs::create_dir_all(dir).unwrap();
    fs::write(dir.join("checker.img"), &disk).unwrap();
    fs::write(
        dir.join(image::MANIFEST_FILE),
        json!({
            "schema": 1, "name": image::IMAGE_NAME, "version": image::IMAGE_VERSION,
            "protocol": checker::PROTOCOL, "arch": "arm64",
            "disk": {"path": "checker.img", "size_bytes": disk.len(), "sha256": sha256(&disk)},
        })
        .to_string(),
    )
    .unwrap();
}

pub fn check_of(steps: &str) -> String {
    format!("apiVersion: sysemble.dev/check/v1\ntarget: peer.yaml\nsteps:\n  - boot: {{}}\n{steps}")
}

impl Bench {
    pub fn new(tag: &str) -> Bench {
        Bench::with(tag, |_| {})
    }

    pub fn with(tag: &str, change: impl FnOnce(&mut SupervisorConfig)) -> Bench {
        let fixture = Fixture::new(tag);
        let others = FakePeerHost::new();
        others.with(|state| state.serial_on_start = SERIAL.to_vec());
        let host = FakeCheckerHost::new(others);
        let mut config = fixture
            .config()
            .with_peer_host(Arc::new(host.clone()))
            .with_target_driver(Arc::new(FakeTarget::new()));
        let images = fixture.home.path().join("checker-image");
        write_checker_image(&images);
        config.checker.image_dir = Some(images);
        config.checker.patience = Patience {
            hello: Duration::from_secs(20),
            silence: Duration::from_millis(100),
            tries: 3,
            ..Patience::default()
        };
        change(&mut config);
        let runtime = fixture.start_with(config, true, false, None);
        let client = Client::new(runtime.socket_path());
        let waited = client.up("dev", &fixture.repo, json!({}));
        assert_eq!(waited["result"]["state"], "succeeded", "{waited}");
        fs::create_dir_all(fixture.repo.join("out")).unwrap();
        fs::write(fixture.repo.join("out/disk.img"), [7u8; 8192]).unwrap();
        fs::write(fixture.repo.join("peer.yaml"), TARGET).unwrap();
        Bench {
            _runtime: runtime,
            fixture,
            host,
            client,
        }
    }

    pub fn home(&self) -> &Path {
        self.fixture.home.path()
    }

    pub fn write(&self, name: &str, text: &str) {
        fs::write(self.fixture.repo.join(name), text).unwrap();
    }

    pub fn start(&self, steps: &str) -> String {
        self.write("check.yaml", &check_of(steps));
        let started = self
            .client
            .call("verify.run", json!({"env": "dev", "file": "check.yaml"}));
        assert!(started.get("error").is_none(), "{started}");
        started["result"]["job"].as_str().unwrap().to_string()
    }

    /// Run a check to its end; its result, and that nothing is left of it.
    pub fn judge(&self, steps: &str) -> Judged {
        let job = self.start(steps);
        self.finished(&job)
    }

    pub fn finished(&self, job: &str) -> Judged {
        let waited = self.client.wait_job(job, 60);
        self.assert_torn_down();
        let result = waited["result"]["result"].clone();
        let id = result["evidence"].as_str().unwrap_or("").to_string();
        assert!(!id.is_empty(), "no evidence: {waited}");
        let verified = self.client.call("evidence.verify", json!({"id": id}));
        assert!(verified.get("error").is_none(), "{verified}");
        let got = self.client.call("evidence.get", json!({"id": id}));
        Judged {
            state: waited["result"]["state"].as_str().unwrap().to_string(),
            steps: result["runs"][0]["steps"].as_array().unwrap().clone(),
            manifest: got["result"]["manifest"].clone(),
            dir: self.home().join("evidence").join(&id),
            result,
        }
    }

    /// Who takes memory now, as a refusal for want of it says.
    pub fn occupants(&self) -> String {
        self.write(
            "budget-probe.yaml",
            &TARGET.replace("memory_mb: 512", "memory_mb: 100000"),
        );
        let frame = self.client.call(
            "target.up",
            json!({"env": "dev", "file": "budget-probe.yaml"}),
        );
        assert_eq!(error_code(&frame), "SYSEMBLE_BUDGET_EXCEEDED", "{frame}");
        let message = error_message(&frame);
        message
            .split_once("occupied by: ")
            .expect("a refusal with the occupants")
            .1
            .to_string()
    }

    pub fn assert_torn_down(&self) {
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
        assert!(!occupants.contains("checker:"), "{occupants}");
        assert!(!occupants.contains("verdict:"), "{occupants}");
    }

    pub fn command(&self, command: &str, exit_code: i32, stdout: &[u8]) {
        self.host.with(|state| {
            state.commands.insert(
                command.to_string(),
                Ran {
                    exit_code,
                    stdout: stdout.to_vec(),
                    stderr: b"to stderr\n".to_vec(),
                },
            )
        });
    }
}

pub struct Judged {
    pub state: String,
    pub result: Value,
    pub steps: Vec<Value>,
    pub manifest: Value,
    pub dir: PathBuf,
}

impl Judged {
    pub fn verdict(&self) -> &str {
        self.result["verdict"].as_str().unwrap()
    }

    pub fn files(&self) -> BTreeMap<String, Vec<u8>> {
        fn walk(top: &Path, dir: &Path, found: &mut BTreeMap<String, Vec<u8>>) {
            for entry in fs::read_dir(dir).unwrap().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    walk(top, &path, found);
                } else {
                    let name = path.strip_prefix(top).unwrap().to_string_lossy();
                    found.insert(name.into_owned(), fs::read(&path).unwrap());
                }
            }
        }
        let mut found = BTreeMap::new();
        walk(&self.dir, &self.dir, &mut found);
        found
    }

    pub fn json(&self, name: &str) -> Value {
        serde_json::from_slice(&fs::read(self.dir.join(name)).unwrap()).unwrap()
    }

    /// The step was the checker's own failure: no verdict on the target.
    pub fn assert_broke(&self, index: usize, words: &str) {
        let step = &self.steps[index];
        assert_eq!(self.verdict(), "inconclusive", "{}", self.result);
        assert_eq!(step["verdict"], "inconclusive", "{step}");
        assert_eq!(step["reason"], "tool_error", "{step}");
        let detail = step["detail"].as_str().unwrap();
        assert!(detail.starts_with("the checker machine "), "{detail}");
        assert!(detail.contains(words), "{detail}");
        assert!(
            self.manifest["limitations"].to_string().contains(words),
            "{}",
            self.manifest["limitations"]
        );
        let broken = self.json("checker/checker.json")["broken"].clone();
        assert!(broken.as_str().unwrap().contains(words), "{broken}");
    }
}

pub const EXEC: &str = "  - assert: {exec: \"id -un\", expect_stdout: \"root\"}\n";
