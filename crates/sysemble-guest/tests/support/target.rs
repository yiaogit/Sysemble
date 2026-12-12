//! Harness for the `target` subcommand tests. Linux only.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use super::{bin, Run, TempDir};

pub const INSTANCE: &str = "5f0c2a9e7b1d4c3a8e6f0a1b2c3d4e5f";

pub struct Target {
    pub dir: TempDir,
    pub state_dir: PathBuf,
    pub instance: String,
    pub emulator_x86: PathBuf,
    pub emulator_arm: PathBuf,
    pub qemu_img: PathBuf,
    pub args_record: PathBuf,
    pub keys_record: PathBuf,
    pub serial_writes: PathBuf,
    pub firmware_root: PathBuf,
    pub env: Vec<(String, String)>,
}

impl Target {
    pub fn new(label: &str) -> Target {
        let dir = TempDir::new(label);
        let state_dir = dir.join("state");
        let args_record = dir.join("args.jsonl");
        let keys_record = dir.join("keys.jsonl");
        let serial_writes = dir.join("serial-writes");
        let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
        let emulator = wrapper(&dir, "fake-emulator", &fixture.join("fake-emulator.py"));
        let qemu_img = wrapper(&dir, "fake-qemu-img", &fixture.join("fake-qemu-img.py"));
        let firmware_root = dir.join("firmware");
        for path in [
            "usr/share/OVMF/OVMF_CODE_4M.fd",
            "usr/share/OVMF/OVMF_VARS_4M.fd",
            "usr/share/AAVMF/AAVMF_CODE.no-secboot.fd",
            "usr/share/AAVMF/AAVMF_VARS.fd",
        ] {
            let target = firmware_root.join(path);
            fs::create_dir_all(target.parent().unwrap()).unwrap();
            fs::write(target, b"fake firmware\n").unwrap();
        }
        let mut target = Target {
            dir,
            state_dir,
            instance: INSTANCE.to_string(),
            emulator_x86: emulator.clone(),
            emulator_arm: emulator,
            qemu_img,
            args_record,
            keys_record,
            serial_writes,
            firmware_root,
            env: Vec::new(),
        };
        let x86 = target.emulator_x86.clone();
        let arm = target.emulator_arm.clone();
        let qemu_img = target.qemu_img.clone();
        let firmware = target.firmware_root.clone();
        let args = target.args_record.clone();
        let keys = target.keys_record.clone();
        let writes = target.serial_writes.clone();
        target.set_env("SYSEMBLE_TARGET_QEMU_X86_64", &x86);
        target.set_env("SYSEMBLE_TARGET_QEMU_AARCH64", &arm);
        target.set_env("SYSEMBLE_TARGET_QEMU_IMG", &qemu_img);
        target.set_env("SYSEMBLE_TARGET_FIRMWARE_ROOT", &firmware);
        target.set_env("FAKE_TARGET_ARGS", &args);
        target.set_env("FAKE_TARGET_KEYS", &keys);
        target.set_env("FAKE_TARGET_SERIAL_WRITES", &writes);
        target.set_env("SYSEMBLE_TARGET_UP_TIMEOUT_MS", "5000");
        target
    }

    pub fn set_env(&mut self, key: &str, value: impl AsRef<std::ffi::OsStr>) {
        self.env.push((
            key.to_string(),
            value.as_ref().to_string_lossy().into_owned(),
        ));
    }

    pub fn set_mode(&mut self, mode: &str) {
        self.set_env("FAKE_TARGET_MODE", mode);
    }

    pub fn write(&self, name: &str, bytes: &[u8]) -> PathBuf {
        self.dir.write(name, bytes)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn launch(
        &self,
        arch: &str,
        firmware: &str,
        display: bool,
        main: &Path,
        main_media: &str,
        disks: Value,
        ssh_port: Option<u16>,
    ) -> PathBuf {
        let mut value = json!({
            "version": 1,
            "instance": self.instance,
            "arch": arch,
            "firmware": firmware,
            "cpus": 2,
            "memory_mb": 2048,
            "display": display,
            "main": {"path": main.to_string_lossy(), "media": main_media},
            "disks": disks,
        });
        if let Some(port) = ssh_port {
            value["ssh_guest_port"] = json!(port);
        }
        let path = self.dir.join("launch.json");
        fs::write(&path, serde_json::to_vec_pretty(&value).unwrap()).unwrap();
        path
    }

    pub fn run(&self, args: &[&str]) -> Run {
        self.run_os(
            &args
                .iter()
                .map(|value| value.to_string())
                .collect::<Vec<_>>(),
        )
    }

    pub fn run_os(&self, args: &[String]) -> Run {
        let mut command = Command::new(bin());
        command.args(args);
        for (key, value) in &self.env {
            command.env(key, value);
        }
        let output = command.output().expect("run sysemble-guest target");
        Run {
            status: output.status,
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        }
    }

    pub fn args(&self, subcommand: &str, extra: &[&str]) -> Vec<String> {
        let mut result = vec![
            "target".to_string(),
            subcommand.to_string(),
            "--state-dir".to_string(),
            self.state_dir.to_string_lossy().into_owned(),
            "--instance".to_string(),
            self.instance.clone(),
        ];
        result.extend(extra.iter().map(|value| value.to_string()));
        result
    }

    pub fn up_new(&self, launch: &Path) -> Run {
        self.run_os(&self.args(
            "up",
            &["--launch", launch.to_str().expect("launch path UTF-8")],
        ))
    }

    pub fn up_resume(&self) -> Run {
        self.run_os(&self.args("up", &["--resume"]))
    }

    /// A new target whose emulator serves its remote display on a socket.
    pub fn up_new_with_display_socket(&self, launch: &Path) -> Run {
        self.run_os(&self.args(
            "up",
            &[
                "--launch",
                launch.to_str().expect("launch path UTF-8"),
                "--display-socket",
            ],
        ))
    }

    pub fn status(&self) -> Run {
        self.run_os(&self.args("status", &[]))
    }

    pub fn down(&self, keep: bool, reason: Option<&str>) -> Run {
        let mut extra = Vec::new();
        if keep {
            extra.push("--keep");
        }
        if let Some(reason) = reason {
            extra.extend(["--reason", reason]);
        }
        self.run_os(&self.args("down", &extra))
    }

    pub fn serial(&self, since: u64, max: Option<u64>, out: &Path) -> Run {
        let since = since.to_string();
        let mut extra = vec!["--since", &since, "--out", out.to_str().unwrap()];
        let max_text = max.map(|value| value.to_string());
        if let Some(max) = &max_text {
            extra.extend(["--max-bytes", max]);
        }
        self.run_os(&self.args("serial", &extra))
    }

    pub fn frame(&self, out: &Path) -> Run {
        self.run_os(&self.args("frame", &["--out", out.to_str().unwrap()]))
    }

    pub fn textbuf(&self, out: &Path) -> Run {
        self.run_os(&self.args("textbuf", &["--out", out.to_str().unwrap()]))
    }

    pub fn keys(&self, from: &Path, gap: Option<u64>, hold: Option<u64>) -> Run {
        let mut extra = vec!["--from", from.to_str().unwrap()];
        let gap_text = gap.map(|value| value.to_string());
        let hold_text = hold.map(|value| value.to_string());
        if let Some(value) = &gap_text {
            extra.extend(["--gap-ms", value]);
        }
        if let Some(value) = &hold_text {
            extra.extend(["--hold-ms", value]);
        }
        self.run_os(&self.args("keys", &extra))
    }

    pub fn pointer(&self, from: &Path) -> Run {
        self.run_os(&self.args(
            "pointer",
            &["--from", from.to_str().unwrap(), "--gap-ms", "1"],
        ))
    }

    pub fn serial_write(&self, from: &Path) -> Run {
        self.run_os(&self.args("serial-write", &["--from", from.to_str().unwrap()]))
    }

    pub fn last_args(&self) -> Vec<String> {
        let text = fs::read_to_string(&self.args_record).expect("emulator args record");
        let line = text.lines().last().expect("one emulator invocation");
        serde_json::from_str(line).expect("args JSON")
    }

    pub fn last_args_with_program(&self, program: &Path) -> Vec<String> {
        let mut args = vec![program.to_string_lossy().into_owned()];
        args.extend(self.last_args());
        args
    }

    pub fn last_state(&self) -> Value {
        serde_json::from_slice(&fs::read(self.state_dir.join("state.json")).unwrap()).unwrap()
    }

    pub fn wait_for<F: FnMut() -> bool>(&self, timeout: Duration, mut predicate: F) -> bool {
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            if predicate() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        predicate()
    }

    pub fn kill_leftovers(&self) {
        let Ok(bytes) = fs::read(self.state_dir.join("state.json")) else {
            return;
        };
        let Ok(state) = serde_json::from_slice::<Value>(&bytes) else {
            return;
        };
        for key in ["pid", "watcher_pid"] {
            if let Some(pid) = state.get(key).and_then(Value::as_i64) {
                if pid > 1 {
                    let _ = Command::new("kill")
                        .args(["-9", &pid.to_string()])
                        .stderr(Stdio::null())
                        .status();
                }
            }
        }
    }
}

impl Drop for Target {
    fn drop(&mut self) {
        self.kill_leftovers();
        std::thread::sleep(Duration::from_millis(80));
        self.kill_leftovers();
    }
}

fn wrapper(dir: &TempDir, name: &str, script: &Path) -> PathBuf {
    let path = dir.join(name);
    fs::write(
        &path,
        format!(
            "#!/bin/sh\nexec python3 {} \"$@\"\n",
            shell_quote(&script.to_string_lossy())
        ),
    )
    .unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    path
}

fn shell_quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

pub fn json(run: &Run) -> Value {
    serde_json::from_str(&run.stdout)
        .unwrap_or_else(|error| panic!("invalid JSON ({error}): {}", run.stdout))
}

pub fn error_code(run: &Run) -> String {
    json(run)["error"]["code"]
        .as_str()
        .unwrap_or_default()
        .to_string()
}

pub fn run_with_pipe(target: &Target, args: &[String]) -> (i32, Vec<u8>, bool) {
    let mut command = Command::new(bin());
    command.args(args);
    for (key, value) in &target.env {
        command.env(key, value);
    }
    let mut child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn up");
    let stdout = child.stdout.take().expect("stdout");
    let (sender, receiver) = std::sync::mpsc::channel();
    let reader = std::thread::spawn(move || {
        let mut reader = stdout;
        let mut bytes = Vec::new();
        use std::io::Read;
        let _ = reader.read_to_end(&mut bytes);
        let _ = sender.send(bytes);
    });
    let received = receiver.recv_timeout(Duration::from_secs(5));
    let finished = received.is_ok();
    let bytes = match received {
        Ok(bytes) => bytes,
        Err(_) => {
            let _ = child.kill();
            Vec::new()
        }
    };
    let status = child.wait().expect("wait");
    let _ = reader.join();
    (status.code().unwrap_or(-1), bytes, finished)
}

pub fn sha_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(bytes);
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}
