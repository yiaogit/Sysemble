//! Shared fixtures for the desktop integration tests.
//!
//! The runtime is a real `sysemble-runtime` instance on a temporary home,
//! using the same fake helper and local executor as `sysemble-testhost`. No
//! virtual machine is ever started.

#![allow(dead_code)]

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use sysemble_desktop_lib::host::components::ComponentOverrides;
use sysemble_desktop_lib::host::options::HostOptions;
use sysemble_desktop_lib::host::{DesktopApp, StartOutcome};

static COUNTER: AtomicU64 = AtomicU64::new(0);
static REQUEST: AtomicU64 = AtomicU64::new(0);

pub struct TempDir(PathBuf);

impl TempDir {
    pub fn new(tag: &str) -> Self {
        let id = COUNTER.fetch_add(1, Ordering::SeqCst);
        let path = PathBuf::from("/tmp").join(format!(
            "sysemble-desktop-{}-{id}-{tag}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create temp dir");
        Self(path)
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        remove_tree(&self.0);
    }
}

/// Make every directory in `root` owner-writable without following symlinks,
/// then remove the tree. If it still cannot be removed, say which directory
/// and what the error was; a test's cleanup does not panic.
pub fn remove_tree(root: &Path) {
    fn open_dirs(dir: &Path) -> std::io::Result<()> {
        let metadata = fs::symlink_metadata(dir)?;
        if !metadata.file_type().is_dir() {
            return Ok(());
        }
        let mode = metadata.permissions().mode();
        if mode & 0o700 != 0o700 {
            fs::set_permissions(dir, fs::Permissions::from_mode(mode | 0o700))?;
        }
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            if entry.file_type()?.is_dir() {
                open_dirs(&entry.path())?;
            }
        }
        Ok(())
    }
    let _ = open_dirs(root);
    if let Err(error) = fs::remove_dir_all(root) {
        if error.kind() != std::io::ErrorKind::NotFound {
            eprintln!(
                "could not remove the temporary directory {}: {error}",
                root.display()
            );
        }
    }
}

pub struct Fixture {
    pub home: TempDir,
    pub repo: PathBuf,
    pub image_root: PathBuf,
    pub helper: PathBuf,
    pub guest_tool: PathBuf,
}

impl Fixture {
    pub fn new(tag: &str) -> Self {
        let home = TempDir::new(tag);
        let repo = home.path().join("repo");
        fs::create_dir_all(&repo).unwrap();
        let image_root = home.path().join("images");
        image(&image_root);
        let helper = helper(home.path());
        let guest_tool = home.path().join("sysemble-guest");
        fs::write(&guest_tool, "#!/bin/sh\nprintf 'frozen\\n'\n").unwrap();
        fs::set_permissions(&guest_tool, fs::Permissions::from_mode(0o755)).unwrap();
        Self {
            home,
            repo,
            image_root,
            helper,
            guest_tool,
        }
    }

    pub fn home(&self) -> &Path {
        self.home.path()
    }

    pub fn options(&self) -> HostOptions {
        HostOptions::for_home(self.home())
            .with_test_runtime()
            .with_user_home(self.home())
            .with_overrides(ComponentOverrides {
                helper: Some(self.helper.clone()),
                image_root: Some(self.image_root.clone()),
                default_image: None,
                guest_tool: Some(self.guest_tool.clone()),
            })
    }

    pub fn start_outcome(&self) -> StartOutcome {
        DesktopApp::start(self.options()).expect("start the desktop host")
    }

    pub fn start(&self) -> DesktopApp {
        match self.start_outcome() {
            StartOutcome::Running(app) => *app,
            StartOutcome::SecondInstance { .. } => panic!("another runtime already owns the home"),
        }
    }

    pub fn socket(&self) -> PathBuf {
        self.home().join("run/api.sock")
    }
}

/// The runtime tests' helper whose behaviour a test scripts, with a window
/// (`scripted-helper.py` says what a script can hold).
pub struct ScriptedHelper {
    dir: PathBuf,
}

impl ScriptedHelper {
    pub fn install(home: &Path) -> Self {
        let source = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../crates/sysemble-runtime/tests/fixtures/scripted-helper.py");
        let dir = home.join("stand-in");
        fs::create_dir_all(&dir).unwrap();
        let helper = Self { dir };
        fs::copy(&source, helper.program()).expect("copy the scripted helper");
        fs::set_permissions(helper.program(), fs::Permissions::from_mode(0o755)).unwrap();
        helper
    }

    pub fn program(&self) -> PathBuf {
        self.dir.join("scripted-helper.py")
    }

    /// `kind`: `rules`, how helper `name` answers a command, or `events`,
    /// what it does without one.
    pub fn script(&self, name: &str, kind: &str, what: &Value) {
        let dir = self.dir.join("helpers").join(name).join(kind);
        fs::create_dir_all(&dir).unwrap();
        let number = COUNTER.fetch_add(1, Ordering::SeqCst);
        let temporary = dir.join(format!("{number:04}.new"));
        fs::write(&temporary, what.to_string()).unwrap();
        fs::rename(&temporary, dir.join(format!("{number:04}.json"))).unwrap();
    }

    /// The names of the helpers that have received a `window` command.
    pub fn window_commands_by(&self) -> std::collections::BTreeSet<String> {
        fs::read_to_string(self.dir.join("timeline.jsonl"))
            .unwrap_or_default()
            .lines()
            .map(|line| serde_json::from_str::<Value>(line).unwrap())
            .filter(|line| line["got"]["cmd"] == "window")
            .map(|line| line["who"].as_str().unwrap().to_string())
            .collect()
    }

    /// The `window` commands helper `name` has received, oldest first.
    pub fn window_commands(&self, name: &str) -> Vec<Value> {
        fs::read_to_string(self.dir.join("timeline.jsonl"))
            .unwrap_or_default()
            .lines()
            .map(|line| serde_json::from_str::<Value>(line).unwrap())
            .filter(|line| line["who"] == name && line["got"]["cmd"] == "window")
            .map(|line| line["got"].clone())
            .collect()
    }
}

fn helper(home: &Path) -> PathBuf {
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../crates/sysemble-runtime/tests/fixtures/fake-helper.sh");
    let target = home.join("fake-helper.sh");
    fs::copy(&source, &target).expect("copy the fake helper");
    fs::set_permissions(&target, fs::Permissions::from_mode(0o755)).unwrap();
    target
}

/// What an image for this host says its architecture is: the runtime starts
/// no workspace from one for the other.
const IMAGE_ARCH: &str = if cfg!(target_arch = "x86_64") {
    "amd64"
} else {
    "arm64"
};

pub fn image(root: &Path) {
    let dir = root.join("sysemble-vm-0.4.0");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("vmlinuz"), b"kernel").unwrap();
    fs::write(dir.join("initrd.img"), b"initrd").unwrap();
    fs::write(dir.join("disk.img"), b"disk").unwrap();
    fs::write(
        dir.join("sysemble-vm.json"),
        r#"{"schema":1,"name":"sysemble-vm","version":"0.4.0","ref":"sysemble-vm:0.4.0","arch":"ARCH","disk":{"path":"disk.img","sha256":"abc","size_bytes":4},"dev":{"modes":["env"],"ssh":{"port":22,"user":"dev"}}}"#
            .replace("ARCH", IMAGE_ARCH),
    )
    .unwrap();
}

/// Write a small synthetic installer bundle (same shape as `bundle.json`).
pub fn synthetic_bundle(dir: &Path, version: &str) -> PathBuf {
    fs::create_dir_all(dir).unwrap();
    let mut disk = vec![0u8; 5 * 1024 * 1024];
    for (index, byte) in disk.iter_mut().enumerate() {
        if (1024 * 1024..2 * 1024 * 1024).contains(&index) {
            *byte = ((index * 31 + 7) % 251) as u8;
        }
    }
    let sha = |bytes: &[u8]| {
        let mut hasher = Sha256::new();
        hasher.update(bytes);
        hasher
            .finalize()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>()
    };
    let vmlinuz = b"fake kernel\n";
    let initrd = b"fake initrd\n";
    let engine = b"fake engine archive\n";
    let disk_zst = zstd::stream::encode_all(&disk[..], 3).unwrap();
    fs::write(dir.join("vmlinuz"), vmlinuz).unwrap();
    fs::write(dir.join("initrd.img"), initrd).unwrap();
    fs::write(dir.join("engine-image.tar"), engine).unwrap();
    fs::write(dir.join("disk.img.zst"), &disk_zst).unwrap();
    let manifest = json!({
        "schema": 1,
        "name": "sysemble-vm",
        "version": version,
        "ref": format!("sysemble-vm:{version}"),
        "arch": IMAGE_ARCH,
        "kernel": { "path": "vmlinuz", "sha256": sha(vmlinuz) },
        "initrd": { "path": "initrd.img", "sha256": sha(initrd) },
        "disk": { "path": "disk.img", "sha256": sha(&disk), "size_bytes": disk.len() },
        "dev": { "modes": ["env"], "ssh": { "port": 22, "user": "dev" } }
    });
    fs::write(
        dir.join("sysemble-vm.json"),
        serde_json::to_vec_pretty(&manifest).unwrap(),
    )
    .unwrap();
    let files = [
        (
            "sysemble-vm.json",
            fs::read(dir.join("sysemble-vm.json")).unwrap(),
        ),
        ("disk.img.zst", disk_zst),
        ("vmlinuz", vmlinuz.to_vec()),
        ("initrd.img", initrd.to_vec()),
        ("engine-image.tar", engine.to_vec()),
    ];
    let mut map = serde_json::Map::new();
    for (name, bytes) in files {
        map.insert(
            name.to_string(),
            json!({"sha256": sha(&bytes), "size_bytes": bytes.len()}),
        );
    }
    let bundle = json!({
        "schema": 1,
        "vm_version": version,
        "image_name": "sysemble-vm",
        "image_ref": format!("sysemble-vm:{version}"),
        "app_min_version": "0.0.1",
        "installed": { "disk_size_bytes": disk.len(), "disk_sha256": sha(&disk) },
        "files": Value::Object(map)
    });
    fs::write(
        dir.join("bundle.json"),
        serde_json::to_vec_pretty(&bundle).unwrap(),
    )
    .unwrap();
    dir.to_path_buf()
}

pub fn wait_until(timeout: Duration, mut check: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if check() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    check()
}

pub fn wait_ready(host: &DesktopApp) -> bool {
    wait_until(Duration::from_secs(30), || host.runtime_ready())
}

/// Start `env.up` and wait for the job and the ready state.
pub fn up(host: &DesktopApp, name: &str, repo: &Path) -> Value {
    let up = host
        .call(
            "env.up",
            json!({"name": name, "repo": repo.display().to_string()}),
        )
        .unwrap_or_else(|error| panic!("env.up failed: {error}"));
    let job = up["job"]
        .as_str()
        .expect("env.up returned a job")
        .to_string();
    let waited = host
        .call("job.wait", json!({"job": job, "timeout_s": 30}))
        .expect("job.wait");
    assert_eq!(
        waited["state"], "succeeded",
        "env.up job did not succeed: {waited}"
    );
    let ready = wait_until(Duration::from_secs(20), || {
        let Some(list) = host.call("env.list", json!({})).ok() else {
            return false;
        };
        list["envs"]
            .as_array()
            .and_then(|envs| envs.iter().find(|item| item["name"] == name))
            .is_some_and(|item| item["state"] == "ready")
    });
    assert!(ready, "workspace {name} did not become ready");
    host.call("env.status", json!({"env": name}))
        .expect("env.status")
}

pub fn down(host: &DesktopApp, name: &str) {
    let _ = host.call("env.down", json!({"env": name}));
}

/// One Unix-socket request, returning the final `result`/`error` frame.
pub fn socket_frame(socket: &Path, method: &str, params: Value, actor: &str) -> Value {
    let mut stream = UnixStream::connect(socket).expect("connect to the runtime socket");
    stream
        .set_read_timeout(Some(Duration::from_secs(20)))
        .unwrap();
    let id = REQUEST.fetch_add(1, Ordering::SeqCst);
    let request = json!({
        "v": 11,
        "id": format!("t{id}"),
        "method": method,
        "params": params,
        "client": {
            "cli": "desktop-test",
            "session": "s-test",
            "agent": "test-agent",
            "cwd": "/tmp",
            "actor": actor
        }
    });
    stream
        .write_all(serde_json::to_string(&request).unwrap().as_bytes())
        .unwrap();
    stream.write_all(b"\n").unwrap();
    stream.flush().unwrap();
    let mut reader = BufReader::new(stream);
    loop {
        let mut line = String::new();
        let read = reader.read_line(&mut line).expect("read reply");
        assert!(read > 0, "connection closed before a final frame");
        let frame: Value = serde_json::from_str(&line).expect("reply is JSON");
        if frame.get("result").is_some() || frame.get("error").is_some() {
            return frame;
        }
    }
}

pub fn socket_error_code(frame: &Value) -> &str {
    frame
        .get("error")
        .and_then(|error| error["code"].as_str())
        .unwrap_or("")
}

pub fn pid_alive(pid: i32) -> bool {
    unsafe { libc::kill(pid, 0) == 0 }
}

pub fn helper_pid(home: &Path, name: &str) -> Option<i32> {
    let text = fs::read_to_string(home.join("workspaces").join(name).join("state.json")).ok()?;
    let value: Value = serde_json::from_str(&text).ok()?;
    value["pid"].as_i64().map(|pid| pid as i32)
}

pub fn socket_exists(home: &Path) -> bool {
    home.join("run/api.sock").exists()
}

pub fn missing_component_kinds(snapshot: &Value) -> Vec<String> {
    snapshot["runtime"]["missing"]
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item["kind"].as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}
