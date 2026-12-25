//! The real tool and the real host side, joined.
//!
//! Every other test of the tool reads its answers with the test's own
//! expectations, and every test of the host side feeds it answers the test
//! wrote. Neither notices when the two disagree about a field. Here the host
//! side's driver runs the tool that was just built — only the emulator is a
//! stand-in — and each answer must pass the host's strict reading.
//!
//! Linux only, like everything the tool does with a target.
#![cfg(target_os = "linux")]

mod support;

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use support::target::{sha_hex, Target};
use sysemble_runtime::exec::{CapturedOutput, ExecError};
use sysemble_runtime::target::driver::{
    DriverError, DriverErrorKind, ExecReport, ExitBy, Login, LoginSecret, StatusReport, StopReason,
    TargetDriver, Was,
};
use sysemble_runtime::target::exchange::Exchange;
use sysemble_runtime::target::launch::{
    Arch, Firmware, Instance, LaunchDisk, LaunchSpec, MainImage, Media, LAUNCH_VERSION_V1,
};
use sysemble_runtime::target::{GuestDriver, ToolRunner};

/// Each login note the tool was handed, with the permissions it had just
/// before the tool read it (`None`: it was not there).
type LoginModes = Arc<Mutex<Vec<(PathBuf, Option<u32>)>>>;

/// Runs the built tool on this machine, with the stand-in emulator.
struct Local {
    env: Vec<(String, String)>,
    seen: Arc<Mutex<Vec<Vec<String>>>>,
    login_modes: LoginModes,
}

impl ToolRunner for Local {
    fn run(&self, args: &[String], _timeout: Duration) -> Result<CapturedOutput, ExecError> {
        if let Some(index) = args.iter().position(|arg| arg == "--login") {
            if let Some(path) = args.get(index + 1) {
                let path = PathBuf::from(path);
                let mode = fs::metadata(&path)
                    .ok()
                    .map(|metadata| metadata.permissions().mode() & 0o777);
                self.login_modes.lock().unwrap().push((path, mode));
            }
        }
        self.seen.lock().unwrap().push(args.to_vec());
        let mut command = Command::new(support::bin());
        command.arg("target").args(args);
        for (key, value) in &self.env {
            command.env(key, value);
        }
        let output = command
            .output()
            .map_err(|error| ExecError::Failed(error.to_string()))?;
        Ok(CapturedOutput {
            exit_code: output.status.code().unwrap_or(-1),
            stdout: output.stdout,
        })
    }
}

struct Pair {
    target: Target,
    driver: GuestDriver,
    instance: Instance,
    seen: Arc<Mutex<Vec<Vec<String>>>>,
    login_modes: LoginModes,
}

impl Pair {
    fn new(label: &str, extra_env: &[(&str, &str)]) -> Pair {
        let mut target = Target::new(label);
        for (key, value) in extra_env {
            target.set_env(key, value);
        }
        let instance = Instance::generate();
        target.instance = instance.as_str().to_string();
        // The shared directory: the host's path and the tool's path are the
        // same here, because both run on this machine.
        target.dir.mkdir("ctl");
        let exchange_dir = target.dir.join("ctl/target");
        let exchange = Exchange::open(
            target.dir.path(),
            "ctl",
            "target",
            exchange_dir.to_str().unwrap(),
        )
        .expect("open the exchange directory");
        let seen = Arc::new(Mutex::new(Vec::new()));
        let login_modes = Arc::new(Mutex::new(Vec::new()));
        let runner = Local {
            env: target.env.clone(),
            seen: seen.clone(),
            login_modes: login_modes.clone(),
        };
        let driver = GuestDriver::new(Box::new(runner), exchange)
            .with_state_dir(target.state_dir.to_str().unwrap());
        Pair {
            target,
            driver,
            instance,
            seen,
            login_modes,
        }
    }

    fn launch(&self, display: bool, ssh: Option<u16>) -> LaunchSpec {
        let main = self.target.write("images/main.img", b"main image\n");
        let seed = self.target.write("images/seed.img", b"seed\n");
        LaunchSpec {
            version: LAUNCH_VERSION_V1,
            instance: self.instance.clone(),
            arch: Arch::X86_64,
            firmware: Firmware::Uefi,
            cpus: 2,
            memory_mb: 1024,
            display,
            main: MainImage {
                path: main.to_string_lossy().into_owned(),
                media: Media::Disk,
            },
            disks: vec![
                LaunchDisk {
                    blank_gb: Some(1),
                    path: None,
                    writable: false,
                },
                LaunchDisk {
                    blank_gb: None,
                    path: Some(seed.to_string_lossy().into_owned()),
                    writable: false,
                },
            ],
            ssh_guest_port: ssh,
            ssh_host_port: None,
            nics: None,
            clock_offset_ms: None,
            pointer: None,
        }
    }

    fn exchange_is_empty(&self) -> bool {
        std::fs::read_dir(self.target.dir.join("ctl/target"))
            .map(|mut entries| entries.next().is_none())
            .unwrap_or(false)
    }

    fn ssh_dir_is_empty(&self) -> bool {
        fs::read_dir(self.target.state_dir.join("ssh"))
            .map(|mut entries| entries.next().is_none())
            .unwrap_or(true)
    }

    fn assert_no_reach_leftovers(&self) {
        assert!(self.exchange_is_empty(), "an exchange file was left behind");
        assert!(self.ssh_dir_is_empty(), "a call directory was left behind");
    }

    fn assert_login_permissions(&self) {
        let modes = self.login_modes.lock().unwrap();
        assert!(!modes.is_empty(), "no login file was seen");
        for (path, mode) in modes.iter() {
            let mode =
                mode.unwrap_or_else(|| panic!("login file was not seen: {}", path.display()));
            assert_eq!(
                mode & 0o077,
                0,
                "login file {} was not owner-only: {mode:o}",
                path.display()
            );
        }
    }

    fn seen_args(&self) -> Vec<Vec<String>> {
        self.seen.lock().unwrap().clone()
    }
}

impl Drop for Pair {
    fn drop(&mut self) {
        self.target.kill_leftovers();
    }
}

fn present(report: StatusReport) -> sysemble_runtime::target::driver::PresentStatus {
    match report {
        StatusReport::Present(status) => status,
        StatusReport::Absent => panic!("the target is reported absent"),
    }
}

fn fake_ssh() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/fake-ssh.sh")
}

fn pair_with_fake_ssh(label: &str) -> Pair {
    let fake = fake_ssh();
    Pair::new(label, &[("SYSEMBLE_TARGET_SSH", fake.to_str().unwrap())])
}

fn start(pair: &Pair) {
    let up = pair
        .driver
        .up(&pair.launch(true, Some(22)))
        .expect("start the target");
    assert_eq!(up.ssh_port, Some(2222));
}

fn configure(pair: &Pair, lines: &[String]) {
    fs::write(
        pair.target.state_dir.join("fake-ssh.conf"),
        lines.join("\n") + "\n",
    )
    .unwrap();
    let _ = fs::remove_file(pair.target.state_dir.join("fake-ssh.log"));
}

fn password_login(secret: &str) -> Login {
    Login {
        user: "dev".to_string(),
        secret: LoginSecret::Password(secret.to_string()),
    }
}

fn output_file(pair: &Pair, name: &str, bytes: &[u8]) -> PathBuf {
    let path = pair.target.dir.join(name);
    fs::write(&path, bytes).unwrap();
    path
}

fn random_bytes(count: usize) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(count);
    let mut file = fs::File::open("/dev/urandom").expect("random source");
    let mut chunk = [0u8; 8192];
    while bytes.len() < count {
        let take = chunk.len().min(count - bytes.len());
        let read = std::io::Read::read(&mut file, &mut chunk[..take]).expect("random bytes");
        assert!(read > 0, "random source ended");
        bytes.extend_from_slice(&chunk[..read]);
    }
    bytes
}

fn error_kind<T>(result: Result<T, DriverError>, expected: DriverErrorKind) -> DriverError {
    match result {
        Ok(_) => panic!("expected {expected:?}, got success"),
        Err(error) => {
            assert_eq!(error.kind, expected, "{error:?}");
            error
        }
    }
}

#[test]
fn every_answer_of_a_whole_life_passes_the_hosts_reading() {
    let pair = Pair::new(
        "pair-life",
        &[("FAKE_TARGET_SERIAL_TEXT", "first line\nlogin: ")],
    );
    let instance = &pair.instance;

    // Nothing yet.
    assert_eq!(pair.driver.status(instance).unwrap(), StatusReport::Absent);

    // Start.
    let up = pair.driver.up(&pair.launch(true, Some(22))).expect("up");
    assert_eq!(up.boot, 1);
    assert!(up.pid > 1);
    assert_eq!(up.ssh_port, Some(2222));
    assert!(!up.emulator.argv.is_empty());
    assert!(pair.exchange_is_empty(), "the launch file was left behind");

    // Running.
    let status = present(pair.driver.status(instance).expect("status"));
    assert!(status.running);
    assert_eq!(status.boot, 1);
    assert_eq!(status.pid, Some(up.pid));
    assert_eq!(status.started_at, up.started_at);
    assert_eq!(status.exit, None);
    assert_eq!(status.ssh_port, Some(2222));

    // A second start is refused, in the tool's own word for it.
    let again = pair.driver.up(&pair.launch(true, Some(22))).unwrap_err();
    assert_eq!(again.kind, DriverErrorKind::Running, "{again:?}");
    let again = pair.driver.resume(instance).unwrap_err();
    assert_eq!(again.kind, DriverErrorKind::Running, "{again:?}");

    // Serial: whole, in pieces, and past the end.
    let wanted = b"first line\nlogin: ";
    assert!(pair.target.wait_for(Duration::from_secs(5), || {
        pair.driver
            .serial(instance, 0, 1 << 20)
            .map(|chunk| chunk.size >= wanted.len() as u64)
            .unwrap_or(false)
    }));
    let whole = pair.driver.serial(instance, 0, 1 << 20).expect("serial");
    assert_eq!(whole.boot, 1);
    assert_eq!(whole.since, 0);
    assert_eq!(whole.bytes, wanted);
    assert_eq!(whole.next, whole.size);
    let head = pair.driver.serial(instance, 0, 5).expect("serial head");
    assert_eq!(head.bytes, &wanted[..5]);
    assert_eq!(head.next, 5);
    assert_eq!(head.size, whole.size);
    let rest = pair
        .driver
        .serial(instance, 5, 1 << 20)
        .expect("serial rest");
    assert_eq!(rest.bytes, &wanted[5..]);
    let past = pair
        .driver
        .serial(instance, whole.size + 100, 1 << 20)
        .expect("serial past the end");
    assert!(past.bytes.is_empty());
    assert_eq!(past.size, whole.size);
    assert!(pair.exchange_is_empty(), "a serial file was left behind");

    // Screen, text buffer, keys, serial input.
    let frame = pair.driver.frame(instance).expect("frame");
    assert!(frame.width > 0 && frame.height > 0);
    assert!(frame.png.starts_with(b"\x89PNG\r\n\x1a\n"));
    let text = pair.driver.textbuf(instance).expect("textbuf");
    assert_eq!((text.cols, text.rows), (80, 25));
    assert_eq!(text.cells.len(), 4000);
    let keys = vec![
        vec!["a".to_string()],
        vec!["shift".to_string(), "b".to_string()],
        vec!["ret".to_string()],
    ];
    assert_eq!(pair.driver.keys(instance, &keys).expect("keys"), 3);
    assert_eq!(
        pair.driver
            .serial_write(instance, b"root\n")
            .expect("serial-write"),
        5
    );
    assert!(pair.exchange_is_empty(), "an exchange file was left behind");

    // Stop and keep.
    let down = pair
        .driver
        .down(instance, true, StopReason::Down)
        .expect("down --keep");
    assert!(!down.now_absent);
    assert_eq!(down.was, Was::Running);
    let exit = down.exit.expect("how it ended");
    assert_eq!(exit.by, ExitBy::Down);

    // Stopped: status and serial still answer; what needs a running one says so.
    let status = present(pair.driver.status(instance).expect("status stopped"));
    assert!(!status.running);
    assert!(status.stopped_at.is_some());
    assert_eq!(status.exit.expect("exit").by, ExitBy::Down);
    // (The stand-in emulator echoes what was written to its serial port.)
    let kept = pair.driver.serial(instance, 0, 1 << 20).unwrap();
    assert!(kept.bytes.starts_with(wanted));
    assert_eq!(kept.size, kept.bytes.len() as u64);
    for kind in [
        pair.driver.frame(instance).unwrap_err().kind,
        pair.driver.textbuf(instance).unwrap_err().kind,
        pair.driver.keys(instance, &keys).unwrap_err().kind,
        pair.driver.serial_write(instance, b"x").unwrap_err().kind,
    ] {
        assert_eq!(kind, DriverErrorKind::NotRunning);
    }
    let down = pair
        .driver
        .down(instance, true, StopReason::Down)
        .expect("down --keep twice");
    assert_eq!(down.was, Was::Stopped);
    assert!(!down.now_absent);

    // Start again.
    let up = pair.driver.resume(instance).expect("resume");
    assert_eq!(up.boot, 2);
    assert_eq!(up.ssh_port, Some(2222));
    let status = present(pair.driver.status(instance).expect("status"));
    assert!(status.running);
    assert_eq!(status.boot, 2);
    assert_eq!(pair.driver.serial(instance, 0, 16).unwrap().boot, 2);

    // Power cut, then gone.
    let down = pair
        .driver
        .down(instance, true, StopReason::Cut)
        .expect("cut");
    assert_eq!(down.exit.expect("exit").by, ExitBy::Cut);
    let down = pair
        .driver
        .down(instance, false, StopReason::Down)
        .expect("down");
    assert!(down.now_absent);
    assert_eq!(down.was, Was::Stopped);
    assert_eq!(pair.driver.status(instance).unwrap(), StatusReport::Absent);
    assert_eq!(
        pair.driver.resume(instance).unwrap_err().kind,
        DriverErrorKind::NotFound
    );
    assert_eq!(
        pair.driver.serial(instance, 0, 16).unwrap_err().kind,
        DriverErrorKind::NotFound
    );
    let down = pair
        .driver
        .down(instance, false, StopReason::Down)
        .expect("down with nothing there");
    assert!(down.now_absent);
    assert_eq!(down.was, Was::Absent);
    assert!(!pair.target.state_dir.exists());
}

#[test]
fn a_target_without_a_screen_or_a_forwarded_port_reads_the_same_way() {
    let pair = Pair::new("pair-headless", &[]);
    let instance = &pair.instance;
    let up = pair.driver.up(&pair.launch(false, None)).expect("up");
    assert_eq!(up.ssh_port, None);
    let status = present(pair.driver.status(instance).expect("status"));
    assert_eq!(status.ssh_port, None);
    // The host never asks these of a target without a screen; the tool's
    // answer, should it be asked, is that the request makes no sense here.
    for kind in [
        pair.driver.frame(instance).unwrap_err().kind,
        pair.driver.textbuf(instance).unwrap_err().kind,
        pair.driver
            .keys(instance, &[vec!["a".to_string()]])
            .unwrap_err()
            .kind,
    ] {
        assert_eq!(kind, DriverErrorKind::Invalid);
    }
    assert_eq!(pair.driver.serial_write(instance, b"x").expect("write"), 1);
    pair.driver
        .down(instance, false, StopReason::Down)
        .expect("down");
}

#[test]
fn an_emulator_that_ends_by_itself_is_read_as_such() {
    let pair = Pair::new(
        "pair-self-exit",
        &[
            ("FAKE_TARGET_MODE", "self-exit"),
            ("FAKE_TARGET_SELF_EXIT_MS", "300"),
            ("FAKE_TARGET_SELF_EXIT_CODE", "3"),
        ],
    );
    let instance = &pair.instance;
    pair.driver.up(&pair.launch(true, None)).expect("up");
    assert!(pair.target.wait_for(Duration::from_secs(10), || {
        matches!(
            pair.driver.status(instance),
            Ok(StatusReport::Present(status)) if !status.running
        )
    }));
    let status = present(pair.driver.status(instance).unwrap());
    let exit = status.exit.expect("exit");
    assert_eq!(exit.by, ExitBy::Itself);
    assert_eq!(exit.code, Some(3));
    let down = pair
        .driver
        .down(instance, false, StopReason::Down)
        .expect("down");
    assert_eq!(down.was, Was::Stopped);
    assert!(down.now_absent);
}

#[test]
fn an_end_nobody_recorded_is_read_as_such_and_the_target_can_still_be_kept() {
    let pair = Pair::new("pair-unrecorded", &[]);
    let instance = &pair.instance;
    pair.driver.up(&pair.launch(true, None)).expect("up");
    // Whoever would record the end goes first; the kernel then ends the
    // emulator at once (design 0008 §4.2), so nobody is left to say how.
    // (Ending the emulator by hand as well would race with that.)
    let state = pair.target.last_state();
    let watcher = state["watcher_pid"].as_i64().expect("watcher_pid");
    assert!(watcher > 1);
    let killed = Command::new("kill")
        .args(["-KILL", &watcher.to_string()])
        .status()
        .unwrap();
    assert!(killed.success());
    assert!(pair.target.wait_for(Duration::from_secs(10), || {
        matches!(
            pair.driver.status(instance),
            Ok(StatusReport::Present(status)) if !status.running
        )
    }));
    let status = present(pair.driver.status(instance).unwrap());
    let exit = status.exit.expect("exit");
    assert_eq!(
        (exit.by, exit.code, exit.signal),
        (ExitBy::Unknown, None, None)
    );
    assert_eq!(status.stopped_at, None);

    // `down --keep` has no exit to report here; the host must take that.
    let down = pair
        .driver
        .down(instance, true, StopReason::Down)
        .expect("down --keep of a target whose end nobody recorded");
    assert_eq!(
        (down.was, down.now_absent, down.exit),
        (Was::Stopped, false, None)
    );

    // It starts again, and goes away, like any other.
    assert_eq!(pair.driver.resume(instance).expect("resume").boot, 2);
    let down = pair
        .driver
        .down(instance, false, StopReason::Down)
        .expect("down");
    assert!(down.now_absent);
}

#[test]
fn an_emulator_that_does_not_start_is_read_as_a_failed_start_with_its_last_lines() {
    let pair = Pair::new("pair-no-start", &[("FAKE_TARGET_MODE", "exit-immediately")]);
    let error = pair.driver.up(&pair.launch(true, None)).unwrap_err();
    assert_eq!(error.kind, DriverErrorKind::StartFailed, "{error:?}");
    assert!(!error.stderr_tail.is_empty(), "{error:?}");
    assert_eq!(
        pair.driver.status(&pair.instance).unwrap(),
        StatusReport::Absent
    );
    assert!(pair.exchange_is_empty());
}

#[test]
fn a_missing_image_and_a_wrong_instance_are_read_as_what_they_are() {
    let pair = Pair::new("pair-refusals", &[]);
    let mut launch = pair.launch(true, None);
    launch.main.path = pair
        .target
        .dir
        .join("images/absent.img")
        .to_string_lossy()
        .into_owned();
    assert_eq!(
        pair.driver.up(&launch).unwrap_err().kind,
        DriverErrorKind::NotFound
    );

    pair.driver.up(&pair.launch(true, None)).expect("up");
    let other = Instance::generate();
    assert_eq!(pair.driver.status(&other).unwrap(), StatusReport::Absent);
    for kind in [
        pair.driver.resume(&other).unwrap_err().kind,
        pair.driver.serial(&other, 0, 16).unwrap_err().kind,
        pair.driver.frame(&other).unwrap_err().kind,
        pair.driver
            .keys(&other, &[vec!["a".to_string()]])
            .unwrap_err()
            .kind,
    ] {
        assert_eq!(kind, DriverErrorKind::NotFound);
    }
    // The first one is untouched by all that.
    assert!(present(pair.driver.status(&pair.instance).unwrap()).running);
    pair.driver
        .down(&pair.instance, false, StopReason::Down)
        .expect("down");
}

#[test]
fn exec_answer_survives_the_hosts_reading() {
    let pair = pair_with_fake_ssh("pair-reach-exec");
    start(&pair);
    let stdout = output_file(&pair, "fake-exec.out", b"hello");
    let stderr = output_file(&pair, "fake-exec.err", b"oops");
    configure(
        &pair,
        &[
            "exit_code=3".to_string(),
            format!("stdout_file={}", stdout.display()),
            format!("stderr_file={}", stderr.display()),
        ],
    );
    let login = password_login("pair-exec-secret");
    let report: ExecReport = pair
        .driver
        .exec(
            &pair.instance,
            &login,
            "ignored by the stand-in",
            Duration::from_secs(10),
        )
        .expect("exec");
    assert_eq!(report.exit_code, 3);
    assert_eq!(report.stdout, b"hello");
    assert_eq!(report.stderr, b"oops");
    assert_eq!(report.stdout_bytes, 5);
    assert_eq!(report.stderr_bytes, 4);
    assert_eq!(report.stdout_sha256, sha_hex(b"hello"));
    assert_eq!(report.stderr_sha256, sha_hex(b"oops"));
    assert_eq!(report.stdout_dropped, 0);
    assert_eq!(report.stderr_dropped, 0);
    pair.assert_login_permissions();
    pair.assert_no_reach_leftovers();
}

#[test]
fn exec_output_over_64k_is_the_tail_with_the_right_dropped_count() {
    let pair = pair_with_fake_ssh("pair-reach-large");
    start(&pair);
    let output = output_file(&pair, "fake-large.out", &vec![b'z'; 200_000]);
    configure(
        &pair,
        &[
            "exit_code=0".to_string(),
            format!("stdout_file={}", output.display()),
        ],
    );
    let login = password_login("pair-large-secret");
    let report = pair
        .driver
        .exec(&pair.instance, &login, "ignored", Duration::from_secs(10))
        .expect("exec");
    assert_eq!(report.exit_code, 0);
    assert_eq!(report.stdout.len(), 65_536);
    assert_eq!(report.stdout_bytes, 65_536);
    assert_eq!(report.stdout_dropped, 134_464);
    assert!(report.stdout.iter().all(|byte| *byte == b'z'));
    assert_eq!(report.stderr_bytes, 0);
    assert_eq!(report.stderr_dropped, 0);
    pair.assert_login_permissions();
    pair.assert_no_reach_leftovers();
}

#[test]
fn put_file_sha256_and_get_agree_with_the_bytes_on_disk() {
    let pair = pair_with_fake_ssh("pair-reach-copy");
    start(&pair);
    let source_bytes = random_bytes(1_048_576);
    let source = output_file(&pair, "copy-source.bin", &source_bytes);
    // Like the target's `cat`, the stand-in takes all of what it is sent.
    let arrived = pair.target.dir.join("copy-arrived.bin");
    configure(
        &pair,
        &[
            "exit_code=0".to_string(),
            format!("stdout_file={}", source.display()),
            format!("capture_stdin={}", arrived.display()),
        ],
    );
    let login = password_login("pair-copy-secret");
    let put = pair
        .driver
        .put(
            &pair.instance,
            &login,
            source.to_str().unwrap(),
            "/tmp/pair-target-file",
            Duration::from_secs(20),
        )
        .expect("put");
    assert_eq!(put.bytes, source_bytes.len() as u64);
    assert_eq!(put.sha256, sha_hex(&source_bytes));
    assert_eq!(fs::read(&arrived).unwrap(), source_bytes);
    pair.assert_no_reach_leftovers();

    let reported = pair
        .driver
        .file_sha256(
            &pair.instance,
            &login,
            "/tmp/pair-target-file",
            Duration::from_secs(20),
        )
        .expect("file_sha256");
    assert_eq!(reported.bytes, source_bytes.len() as u64);
    assert_eq!(reported.sha256, sha_hex(&source_bytes));
    pair.assert_no_reach_leftovers();

    let back = pair.target.dir.join("copy-back.bin");
    let got = pair
        .driver
        .get(
            &pair.instance,
            &login,
            "/tmp/pair-target-file",
            back.to_str().unwrap(),
            Duration::from_secs(20),
        )
        .expect("get");
    assert_eq!(got.bytes, source_bytes.len() as u64);
    assert_eq!(got.sha256, sha_hex(&source_bytes));
    assert_eq!(fs::read(&back).unwrap(), source_bytes);
    pair.assert_login_permissions();
    pair.assert_no_reach_leftovers();
}

#[test]
fn every_reach_call_leaves_no_login_note_or_call_directory() {
    let pair = pair_with_fake_ssh("pair-reach-leftovers");
    start(&pair);
    let payload = output_file(&pair, "leftover-payload.bin", b"payload");
    configure(
        &pair,
        &[
            "exit_code=0".to_string(),
            format!("stdout_file={}", payload.display()),
        ],
    );
    let login = password_login("pair-leftover-secret");
    pair.driver
        .exec(&pair.instance, &login, "ignored", Duration::from_secs(10))
        .expect("exec");
    pair.assert_no_reach_leftovers();

    let source = output_file(&pair, "leftover-source.bin", b"source");
    pair.driver
        .put(
            &pair.instance,
            &login,
            source.to_str().unwrap(),
            "/tmp/pair-leftover",
            Duration::from_secs(10),
        )
        .expect("put");
    pair.assert_no_reach_leftovers();

    pair.driver
        .file_sha256(
            &pair.instance,
            &login,
            "/tmp/pair-leftover",
            Duration::from_secs(10),
        )
        .expect("file_sha256");
    pair.assert_no_reach_leftovers();

    let back = pair.target.dir.join("leftover-back.bin");
    pair.driver
        .get(
            &pair.instance,
            &login,
            "/tmp/pair-leftover",
            back.to_str().unwrap(),
            Duration::from_secs(10),
        )
        .expect("get");
    pair.assert_login_permissions();
    pair.assert_no_reach_leftovers();
}

#[test]
fn the_login_note_is_owner_only_before_the_tool_reads_it() {
    let pair = pair_with_fake_ssh("pair-reach-login-mode");
    start(&pair);
    let output = output_file(&pair, "login-mode.out", b"ok");
    configure(
        &pair,
        &[
            "exit_code=0".to_string(),
            format!("stdout_file={}", output.display()),
        ],
    );
    let login = password_login("pair-login-mode-secret");
    pair.driver
        .exec(&pair.instance, &login, "ignored", Duration::from_secs(10))
        .expect("exec");
    let modes = pair.login_modes.lock().unwrap();
    assert_eq!(modes.len(), 1);
    for (path, mode) in modes.iter() {
        assert!(
            !path.exists(),
            "the login note was left at {}",
            path.display()
        );
        assert_eq!(
            mode.expect("the login note was seen") & 0o077,
            0,
            "the login note at {} was not owner-only",
            path.display()
        );
    }
    drop(modes);
    pair.assert_no_reach_leftovers();
}

#[test]
fn reach_failures_arrive_as_the_hosts_own_kinds() {
    let pair = pair_with_fake_ssh("pair-reach-failures");
    start(&pair);
    let login = password_login("pair-failures-secret");

    configure(&pair, &["master_fail=1".to_string()]);
    let error = error_kind(
        pair.driver
            .exec(&pair.instance, &login, "ignored", Duration::from_secs(10)),
        DriverErrorKind::Unreachable,
    );
    assert!(error.message.contains("fake ssh"), "{error:?}");
    pair.assert_no_reach_leftovers();

    let stderr_file = output_file(&pair, "fake-refused.err", b"cat: no such file\n");
    configure(
        &pair,
        &[
            "exit_code=1".to_string(),
            format!("stderr_file={}", stderr_file.display()),
        ],
    );
    let source = output_file(&pair, "refused-source.bin", b"source");
    error_kind(
        pair.driver.put(
            &pair.instance,
            &login,
            source.to_str().unwrap(),
            "/tmp/refused-target",
            Duration::from_secs(10),
        ),
        DriverErrorKind::Refused,
    );
    pair.assert_no_reach_leftovers();
    error_kind(
        pair.driver.get(
            &pair.instance,
            &login,
            "/tmp/refused-target",
            pair.target.dir.join("refused-back").to_str().unwrap(),
            Duration::from_secs(10),
        ),
        DriverErrorKind::Refused,
    );
    pair.assert_no_reach_leftovers();
    error_kind(
        pair.driver.file_sha256(
            &pair.instance,
            &login,
            "/tmp/refused-target",
            Duration::from_secs(10),
        ),
        DriverErrorKind::Refused,
    );
    pair.assert_no_reach_leftovers();

    configure(
        &pair,
        &["exit_code=0".to_string(), "sleep_ms=5".to_string()],
    );
    error_kind(
        pair.driver
            .exec(&pair.instance, &login, "ignored", Duration::from_secs(1)),
        DriverErrorKind::Timeout,
    );
    pair.assert_no_reach_leftovers();

    let missing_parent = pair.target.dir.join("no-such-parent/file");
    error_kind(
        pair.driver.get(
            &pair.instance,
            &login,
            "/tmp/source",
            missing_parent.to_str().unwrap(),
            Duration::from_secs(10),
        ),
        DriverErrorKind::NotFound,
    );
    pair.assert_no_reach_leftovers();

    let missing_source = pair.target.dir.join("no-such-source");
    error_kind(
        pair.driver.put(
            &pair.instance,
            &login,
            missing_source.to_str().unwrap(),
            "/tmp/target",
            Duration::from_secs(10),
        ),
        DriverErrorKind::NotFound,
    );
    pair.assert_no_reach_leftovers();

    let source_dir = pair.target.dir.join("source-directory");
    fs::create_dir(&source_dir).unwrap();
    error_kind(
        pair.driver.put(
            &pair.instance,
            &login,
            source_dir.to_str().unwrap(),
            "/tmp/target",
            Duration::from_secs(10),
        ),
        DriverErrorKind::Invalid,
    );
    pair.assert_no_reach_leftovers();

    pair.driver
        .down(&pair.instance, true, StopReason::Down)
        .expect("down --keep");
    error_kind(
        pair.driver
            .exec(&pair.instance, &login, "ignored", Duration::from_secs(10)),
        DriverErrorKind::NotRunning,
    );
    pair.assert_no_reach_leftovers();

    let other = Instance::generate();
    error_kind(
        pair.driver
            .exec(&other, &login, "ignored", Duration::from_secs(10)),
        DriverErrorKind::NotFound,
    );
    pair.assert_login_permissions();
    pair.assert_no_reach_leftovers();
}

#[test]
fn a_password_never_appears_in_arguments_errors_or_debug_output() {
    let pair = pair_with_fake_ssh("pair-reach-password");
    start(&pair);
    let secret = "pair-password-0f6b1a94";
    let login = password_login(secret);
    let mut errors: Vec<DriverError> = Vec::new();

    configure(&pair, &["master_fail=1".to_string()]);
    errors.push(error_kind(
        pair.driver
            .exec(&pair.instance, &login, "ignored", Duration::from_secs(10)),
        DriverErrorKind::Unreachable,
    ));

    let stderr_file = output_file(&pair, "password-refused.err", b"cat: no\n");
    configure(
        &pair,
        &[
            "exit_code=1".to_string(),
            format!("stderr_file={}", stderr_file.display()),
        ],
    );
    errors.push(error_kind(
        pair.driver.file_sha256(
            &pair.instance,
            &login,
            "/tmp/password-file",
            Duration::from_secs(10),
        ),
        DriverErrorKind::Refused,
    ));

    configure(
        &pair,
        &["exit_code=0".to_string(), "sleep_ms=5".to_string()],
    );
    errors.push(error_kind(
        pair.driver
            .exec(&pair.instance, &login, "ignored", Duration::from_secs(1)),
        DriverErrorKind::Timeout,
    ));

    pair.driver
        .down(&pair.instance, true, StopReason::Down)
        .expect("down --keep");
    errors.push(error_kind(
        pair.driver
            .exec(&pair.instance, &login, "ignored", Duration::from_secs(10)),
        DriverErrorKind::NotRunning,
    ));
    errors.push(error_kind(
        pair.driver.exec(
            &Instance::generate(),
            &login,
            "ignored",
            Duration::from_secs(10),
        ),
        DriverErrorKind::NotFound,
    ));

    let source_dir = pair.target.dir.join("password-source-directory");
    fs::create_dir(&source_dir).unwrap();
    errors.push(error_kind(
        pair.driver.put(
            &pair.instance,
            &login,
            source_dir.to_str().unwrap(),
            "/tmp/target",
            Duration::from_secs(10),
        ),
        DriverErrorKind::Invalid,
    ));

    for record in pair.seen_args() {
        assert!(
            !record.iter().any(|argument| argument.contains(secret)),
            "the password appeared in arguments: {record:?}"
        );
    }
    for error in &errors {
        assert!(
            !error.message.contains(secret),
            "the password appeared in an error message: {error:?}"
        );
        assert!(
            !format!("{error:?}").contains(secret),
            "the password appeared in an error Debug: {error:?}"
        );
    }
    assert!(!format!("{login:?}").contains(secret));
    pair.assert_login_permissions();
    pair.assert_no_reach_leftovers();
}

/// The host reads the tool's "not found" on a copy as "the workspace's file
/// or directory is not there" whenever the target the call began with is
/// still known to it. That reading is right only as long as the tool looks at
/// the workspace's side before it looks at the target — so that a target that
/// has stopped meanwhile cannot turn "not found" into anything but the truth
/// about the file. This holds the tool to that order.
#[test]
fn the_workspace_side_of_a_copy_is_judged_before_the_target_is() {
    let pair = pair_with_fake_ssh("pair-reach-order");
    start(&pair);
    let login = password_login("pair-order-secret");
    let source = output_file(&pair, "order-source.bin", b"content");
    let missing_source = pair.target.dir.join("order-no-such-source");
    let missing_parent = pair.target.dir.join("order-no-such-dir").join("out.bin");
    let destination = pair.target.dir.join("order-out.bin");
    pair.driver
        .down(&pair.instance, true, StopReason::Down)
        .expect("down --keep");

    // Stopped, and the file is not there: the file is what is said.
    error_kind(
        pair.driver.put(
            &pair.instance,
            &login,
            missing_source.to_str().unwrap(),
            "/tmp/target",
            Duration::from_secs(10),
        ),
        DriverErrorKind::NotFound,
    );
    error_kind(
        pair.driver.get(
            &pair.instance,
            &login,
            "/tmp/source",
            missing_parent.to_str().unwrap(),
            Duration::from_secs(10),
        ),
        DriverErrorKind::NotFound,
    );
    // Stopped, and the file is there: then it is the target.
    error_kind(
        pair.driver.put(
            &pair.instance,
            &login,
            source.to_str().unwrap(),
            "/tmp/target",
            Duration::from_secs(10),
        ),
        DriverErrorKind::NotRunning,
    );
    error_kind(
        pair.driver.get(
            &pair.instance,
            &login,
            "/tmp/source",
            destination.to_str().unwrap(),
            Duration::from_secs(10),
        ),
        DriverErrorKind::NotRunning,
    );
    assert!(!destination.exists());
    pair.assert_no_reach_leftovers();
}

/// A large file to a place the target cannot write: its `cat` ends at once
/// and nothing takes what is being sent. The call must not wait for that.
#[test]
fn a_large_put_the_target_refuses_at_once_does_not_wait_on_the_sender() {
    let pair = pair_with_fake_ssh("pair-reach-refused-large");
    start(&pair);
    let source = output_file(&pair, "refused-source.bin", &random_bytes(4 * 1_048_576));
    let said = output_file(
        &pair,
        "refused-stderr.txt",
        b"sh: cannot create /no/dir/x\n",
    );
    configure(
        &pair,
        &[
            "exit_code=2".to_string(),
            format!("stderr_file={}", said.display()),
        ],
    );
    let login = password_login("pair-refused-secret");
    let started = std::time::Instant::now();
    let error = error_kind(
        pair.driver.put(
            &pair.instance,
            &login,
            source.to_str().unwrap(),
            "/no/dir/x",
            Duration::from_secs(30),
        ),
        DriverErrorKind::Refused,
    );
    assert!(error.message.contains("cannot create"), "{error:?}");
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "the refused put took {:?}",
        started.elapsed()
    );
    pair.assert_no_reach_leftovers();
}
