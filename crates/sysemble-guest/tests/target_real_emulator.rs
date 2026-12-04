//! The real tool, the real host side, and a real emulator.
//!
//! Everything else in this crate's tests runs against a stand-in emulator.
//! These run the emulator itself, with real firmware and the real image
//! tool, on a blank disk — far enough to see a firmware prompt, a picture,
//! keys and serial input arriving, and a stop and a second start. No guest
//! system is needed and nothing is downloaded.
//!
//! Ignored unless asked for, because they need `qemu-system-x86_64`,
//! `qemu-system-aarch64`, `qemu-img` and the firmware files of design 0008
//! §4.2 on the machine that runs them:
//!
//! ```text
//! cargo test -p sysemble-guest --test target_real_emulator -- --ignored
//! ```
//!
//! Linux only, like everything the tool does with a target.
#![cfg(target_os = "linux")]

mod support;

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use support::TempDir;
use sysemble_runtime::exec::{CapturedOutput, ExecError};
use sysemble_runtime::target::driver::{
    DriverErrorKind, ExitBy, StatusReport, StopReason, TargetDriver, Was,
};
use sysemble_runtime::target::exchange::Exchange;
use sysemble_runtime::target::launch::{
    Arch, Firmware, Instance, LaunchDisk, LaunchSpec, MainImage, Media, LAUNCH_VERSION,
};
use sysemble_runtime::target::{GuestDriver, ToolRunner};

/// Emulating another processor in software on a shared machine is slow.
const FIRMWARE_PROMPT: Duration = Duration::from_secs(300);
const AFTER_INPUT: Duration = Duration::from_secs(60);

/// Runs the built tool on this machine, with nothing replaced.
struct Local;

impl ToolRunner for Local {
    fn run(&self, args: &[String], _timeout: Duration) -> Result<CapturedOutput, ExecError> {
        let output = Command::new(support::bin())
            .arg("target")
            .args(args)
            .output()
            .map_err(|error| ExecError::Failed(error.to_string()))?;
        Ok(CapturedOutput {
            exit_code: output.status.code().unwrap_or(-1),
            stdout: output.stdout,
        })
    }
}

struct Bench {
    dir: TempDir,
    state_dir: PathBuf,
    driver: GuestDriver,
    instance: Instance,
}

impl Bench {
    fn new(label: &str) -> Bench {
        let dir = TempDir::new(label);
        dir.mkdir("ctl");
        let exchange_dir = dir.join("ctl/target");
        let exchange = Exchange::open(dir.path(), "ctl", "target", exchange_dir.to_str().unwrap())
            .expect("open the exchange directory");
        let state_dir = dir.join("state");
        let driver =
            GuestDriver::new(Box::new(Local), exchange).with_state_dir(state_dir.to_str().unwrap());
        Bench {
            dir,
            state_dir,
            driver,
            instance: Instance::generate(),
        }
    }

    /// A blank disk: nothing to start from, so the firmware stays in charge.
    fn blank(&self, name: &str) -> PathBuf {
        let path = self.dir.join(name);
        let file = std::fs::File::create(&path).unwrap();
        file.set_len(64 * 1024 * 1024).unwrap();
        path
    }

    fn launch(&self, arch: Arch, firmware: Firmware, main: &Path) -> LaunchSpec {
        LaunchSpec {
            version: LAUNCH_VERSION,
            instance: self.instance.clone(),
            arch,
            firmware,
            cpus: 2,
            memory_mb: 512,
            display: true,
            main: MainImage {
                path: main.to_string_lossy().into_owned(),
                media: Media::Disk,
            },
            disks: vec![LaunchDisk {
                blank_gb: Some(1),
                path: None,
            }],
            ssh_guest_port: None,
        }
    }

    fn serial(&self) -> Vec<u8> {
        self.driver
            .serial(&self.instance, 0, 16 * 1024 * 1024)
            .expect("serial")
            .bytes
    }

    /// Wait until the serial log holds `needle` at least `times` times.
    fn wait_serial(&self, needle: &[u8], times: usize, limit: Duration) {
        let deadline = Instant::now() + limit;
        loop {
            let log = self.serial();
            if count(&log, needle) >= times {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "`{}` did not appear {times} time(s) on the serial port within {limit:?}; the last of it: {:?}",
                String::from_utf8_lossy(needle),
                String::from_utf8_lossy(&log[log.len().saturating_sub(300)..])
            );
            std::thread::sleep(Duration::from_millis(500));
        }
    }

    fn running(&self) -> bool {
        matches!(
            self.driver.status(&self.instance),
            Ok(StatusReport::Present(status)) if status.running
        )
    }
}

impl Drop for Bench {
    fn drop(&mut self) {
        // Whatever the test left, do not leave an emulator behind.
        let _ = self.driver.down(&self.instance, false, StopReason::Down);
    }
}

fn count(haystack: &[u8], needle: &[u8]) -> usize {
    haystack
        .windows(needle.len())
        .filter(|window| *window == needle)
        .count()
}

fn key(name: &str) -> Vec<String> {
    vec![name.to_string()]
}

/// `ver` and Enter: the firmware's command line answers with its banner.
fn ver() -> Vec<Vec<String>> {
    vec![key("v"), key("e"), key("r"), key("ret")]
}

const BANNER: &[u8] = b"UEFI Interactive Shell";
const PROMPT: &[u8] = b"Shell> ";

#[test]
#[ignore = "needs a real emulator and firmware; run with --ignored"]
fn x86_64_firmware_from_the_first_start_to_removal() {
    let bench = Bench::new("real-x86-uefi");
    let instance = &bench.instance;
    let main = bench.blank("main.img");
    let before = std::fs::read(&main).unwrap();

    let up = bench
        .driver
        .up(&bench.launch(Arch::X86_64, Firmware::Uefi, &main))
        .expect("up");
    assert_eq!(up.boot, 1);
    assert!(bench.running());
    // The firmware finds nothing to start and ends at its command line.
    bench.wait_serial(PROMPT, 1, FIRMWARE_PROMPT);
    assert_eq!(count(&bench.serial(), BANNER), 1);

    // A picture, straight from the emulator as PNG.
    let frame = bench.driver.frame(instance).expect("frame");
    assert!(
        frame.width >= 640 && frame.height >= 400,
        "{}x{}",
        frame.width,
        frame.height
    );
    // The text buffer is handed back whatever is in it; under this firmware
    // the screen is a picture, so it is not the screen's text.
    let text = bench.driver.textbuf(instance).expect("textbuf");
    assert_eq!(text.cells.len(), 4000);

    // Keys reach the firmware: it runs what was typed.
    assert_eq!(bench.driver.keys(instance, &ver()).expect("keys"), 4);
    bench.wait_serial(BANNER, 2, AFTER_INPUT);

    // Serial input reaches it whole, although it takes it a byte at a time.
    let line = b"echo sysemble-serial-input-arrived\r";
    assert_eq!(
        bench.driver.serial_write(instance, line).expect("write"),
        line.len() as u64
    );
    bench.wait_serial(b"sysemble-serial-input-arrived\r\n", 1, AFTER_INPUT);
    let second = bench.driver.frame(instance).expect("second frame");
    assert_ne!(second.sha256, frame.sha256, "the screen did not change");

    // Stop and keep, start again on the same disks, remove.
    let down = bench
        .driver
        .down(instance, true, StopReason::Down)
        .expect("down --keep");
    assert_eq!(down.was, Was::Running);
    assert_eq!(down.exit.expect("exit").by, ExitBy::Down);
    assert!(!bench.running());
    assert_eq!(
        bench.driver.frame(instance).unwrap_err().kind,
        DriverErrorKind::NotRunning
    );
    assert_eq!(bench.driver.resume(instance).expect("resume").boot, 2);
    bench.wait_serial(PROMPT, 1, FIRMWARE_PROMPT);
    let down = bench
        .driver
        .down(instance, false, StopReason::Cut)
        .expect("down");
    assert!(down.now_absent);
    assert!(!bench.state_dir.exists());
    // The image the target started from was never written.
    assert!(std::fs::read(&main).unwrap() == before);
}

#[test]
#[ignore = "needs a real emulator and firmware; run with --ignored"]
fn x86_64_legacy_firmware_shows_its_text_in_the_text_buffer() {
    let bench = Bench::new("real-x86-bios");
    let instance = &bench.instance;
    let main = bench.blank("main.img");
    bench
        .driver
        .up(&bench.launch(Arch::X86_64, Firmware::Bios, &main))
        .expect("up");
    // The firmware writes to the screen in text mode, not to the serial port.
    let deadline = Instant::now() + FIRMWARE_PROMPT;
    let screen = loop {
        let text = bench.driver.textbuf(instance).expect("textbuf");
        assert_eq!((text.cols, text.rows), (80, 25));
        let screen: String = text
            .cells
            .chunks(2)
            .map(|cell| char::from(cell[0]))
            .collect();
        if screen.contains("Booting from") {
            break screen;
        }
        assert!(
            Instant::now() < deadline,
            "the firmware's text did not appear: {:?}",
            screen.trim()
        );
        std::thread::sleep(Duration::from_millis(500));
    };
    assert!(screen.is_ascii(), "{screen:?}");
    let frame = bench.driver.frame(instance).expect("frame");
    assert!(frame.width > 0 && frame.height > 0);
    assert!(
        bench
            .driver
            .down(instance, false, StopReason::Down)
            .expect("down")
            .now_absent
    );
}

#[test]
#[ignore = "needs a real emulator and firmware; run with --ignored"]
fn aarch64_firmware_has_a_screen_and_a_keyboard() {
    let bench = Bench::new("real-aarch64");
    let instance = &bench.instance;
    let main = bench.blank("main.img");
    bench
        .driver
        .up(&bench.launch(Arch::Aarch64, Firmware::Uefi, &main))
        .expect("up");
    bench.wait_serial(PROMPT, 1, FIRMWARE_PROMPT);
    let frame = bench.driver.frame(instance).expect("frame");
    assert!(
        frame.width >= 640 && frame.height >= 400,
        "{}x{}",
        frame.width,
        frame.height
    );
    assert_eq!(bench.driver.keys(instance, &ver()).expect("keys"), 4);
    bench.wait_serial(BANNER, 2, AFTER_INPUT);
    assert_ne!(
        bench.driver.frame(instance).expect("second frame").sha256,
        frame.sha256,
        "the screen did not change"
    );
    // No text buffer on this architecture.
    assert_eq!(
        bench.driver.textbuf(instance).unwrap_err().kind,
        DriverErrorKind::Unsupported
    );
    assert!(
        bench
            .driver
            .down(instance, false, StopReason::Down)
            .expect("down")
            .now_absent
    );
}

#[test]
#[ignore = "needs a real emulator and firmware; run with --ignored"]
fn a_forwarded_port_that_is_taken_is_a_failed_start_in_the_emulators_words() {
    // Taken by this test; if something else holds it already, all the same.
    let _holder = std::net::TcpListener::bind(("127.0.0.1", 2222));
    let bench = Bench::new("real-port-taken");
    let main = bench.blank("main.img");
    let mut launch = bench.launch(Arch::X86_64, Firmware::Uefi, &main);
    launch.ssh_guest_port = Some(22);
    let started = Instant::now();
    let error = bench.driver.up(&launch).unwrap_err();
    assert_eq!(error.kind, DriverErrorKind::StartFailed, "{error:?}");
    assert!(
        error.stderr_tail.iter().any(|line| line.contains("2222")),
        "{error:?}"
    );
    assert!(started.elapsed() < Duration::from_secs(25));
    assert_eq!(
        bench.driver.status(&bench.instance).unwrap(),
        StatusReport::Absent
    );
    assert!(!bench.state_dir.exists());
}

#[test]
#[ignore = "needs the real image tool; run with --ignored"]
fn images_that_point_outside_themselves_are_refused_as_the_real_tool_reports_them() {
    let bench = Bench::new("real-references");
    let dir = bench.dir.path();
    let qemu_img = |args: &[&str]| {
        let output = Command::new("qemu-img")
            .args(args)
            .current_dir(dir)
            .output()
            .expect("run qemu-img");
        assert!(
            output.status.success(),
            "qemu-img {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    };
    let base = bench.blank("base.raw");
    let data = dir.join("data.raw");
    qemu_img(&[
        "create",
        "-q",
        "-f",
        "qcow2",
        "-b",
        base.to_str().unwrap(),
        "-F",
        "raw",
        "backed.qcow2",
    ]);
    qemu_img(&[
        "create",
        "-q",
        "-f",
        "qcow2",
        "-o",
        &format!("data_file={}", data.display()),
        "split.qcow2",
        "16M",
    ]);
    qemu_img(&[
        "create",
        "-q",
        "-f",
        "qcow2",
        "--object",
        "secret,id=s0,data=test-only",
        "-o",
        "encrypt.format=luks,encrypt.key-secret=s0",
        "locked.qcow2",
        "16M",
    ]);
    qemu_img(&["create", "-q", "-f", "qcow2", "plain.qcow2", "16M"]);

    let plain = dir.join("plain.qcow2");
    for name in ["backed.qcow2", "split.qcow2", "locked.qcow2"] {
        let image = dir.join(name);
        // As the main image, and as an extra disk next to a good one.
        let mut as_main = bench.launch(Arch::X86_64, Firmware::Bios, &image);
        as_main.disks.clear();
        let mut as_extra = bench.launch(Arch::X86_64, Firmware::Bios, &plain);
        as_extra.disks = vec![LaunchDisk {
            blank_gb: None,
            path: Some(image.to_string_lossy().into_owned()),
        }];
        for (role, launch) in [("main", as_main), ("extra", as_extra)] {
            let error = bench.driver.up(&launch).unwrap_err();
            assert_eq!(
                error.kind,
                DriverErrorKind::Invalid,
                "{name} as {role}: {error:?}"
            );
            assert!(!bench.state_dir.exists(), "{name} as {role} left a state");
        }
    }
    // The good one alone is accepted.
    let mut good = bench.launch(Arch::X86_64, Firmware::Bios, &plain);
    good.disks.clear();
    bench.driver.up(&good).expect("a plain image");
    assert!(
        bench
            .driver
            .down(&bench.instance, false, StopReason::Down)
            .expect("down")
            .now_absent
    );
}
