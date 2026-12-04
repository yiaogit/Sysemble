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

use std::process::Command;
use std::sync::Mutex;
use std::time::Duration;

use support::target::Target;
use sysemble_runtime::exec::{CapturedOutput, ExecError};
use sysemble_runtime::target::driver::{
    DriverErrorKind, ExitBy, StatusReport, StopReason, TargetDriver, Was,
};
use sysemble_runtime::target::exchange::Exchange;
use sysemble_runtime::target::launch::{
    Arch, Firmware, Instance, LaunchDisk, LaunchSpec, MainImage, Media, LAUNCH_VERSION,
};
use sysemble_runtime::target::{GuestDriver, ToolRunner};

/// Runs the built tool on this machine, with the stand-in emulator.
struct Local {
    env: Vec<(String, String)>,
    seen: Mutex<Vec<Vec<String>>>,
}

impl ToolRunner for Local {
    fn run(&self, args: &[String], _timeout: Duration) -> Result<CapturedOutput, ExecError> {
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
        let runner = Local {
            env: target.env.clone(),
            seen: Mutex::new(Vec::new()),
        };
        let driver = GuestDriver::new(Box::new(runner), exchange)
            .with_state_dir(target.state_dir.to_str().unwrap());
        Pair {
            target,
            driver,
            instance,
        }
    }

    fn launch(&self, display: bool, ssh: Option<u16>) -> LaunchSpec {
        let main = self.target.write("images/main.img", b"main image\n");
        let seed = self.target.write("images/seed.img", b"seed\n");
        LaunchSpec {
            version: LAUNCH_VERSION,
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
                },
                LaunchDisk {
                    blank_gb: None,
                    path: Some(seed.to_string_lossy().into_owned()),
                },
            ],
            ssh_guest_port: ssh,
        }
    }

    fn exchange_is_empty(&self) -> bool {
        std::fs::read_dir(self.target.dir.join("ctl/target"))
            .map(|mut entries| entries.next().is_none())
            .unwrap_or(false)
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
