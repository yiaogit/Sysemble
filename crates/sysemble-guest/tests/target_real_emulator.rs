//! The real tool, the real host side, and a real emulator.
//!
//! Everything else in this crate's tests runs against a stand-in emulator.
//! These run the emulator itself, with real firmware and the real image
//! tool. Nothing is downloaded and no guest system is needed: under UEFI the
//! disk is blank and the firmware stays in charge; under legacy firmware the
//! disk starts with a boot sector written out below, which repeats what it
//! receives — enough to see a picture, a text screen, keys and serial input
//! arriving whole, and a stop and a second start.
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

use serde_json::{json, Value};

use support::TempDir;
use sysemble_runtime::exec::{CapturedOutput, ExecError};
use sysemble_runtime::target::driver::{
    DriverErrorKind, ExitBy, StatusReport, StopReason, TargetDriver, Was,
};
use sysemble_runtime::target::exchange::Exchange;
use sysemble_runtime::target::launch::{
    Arch, Firmware, Instance, LaunchDisk, LaunchSpec, MainImage, Media, LAUNCH_VERSION_V1,
};
use sysemble_runtime::target::{GuestDriver, ToolRunner};

/// Emulating another processor in software on a shared machine is slow.
const FIRMWARE_PROMPT: Duration = Duration::from_secs(300);
const AFTER_INPUT: Duration = Duration::from_secs(60);

/// A boot sector for legacy firmware (16-bit real mode, loaded at 0x7c00).
/// It sets the serial port to 115200 8N1 without a queue, switches the
/// screen to 80×25 text, prints `SYSEMBLE-BOOT-SECTOR` and a line end on
/// both, and from then on repeats on both every byte that arrives on the
/// serial port and every character typed on the keyboard.
///
/// Assembled once with `nasm -f bin` from this source and kept as bytes, so
/// that running the tests needs no assembler:
///
/// ```text
/// bits 16
/// org 0x7c00
///     cli
///     xor ax, ax
///     mov ds, ax
///     mov es, ax
///     mov ss, ax
///     mov sp, 0x7c00
///     sti
///     mov dx, 0x3f9           ; no interrupts from the serial port
///     xor al, al
///     out dx, al
///     mov dx, 0x3fb           ; divisor latch
///     mov al, 0x80
///     out dx, al
///     mov dx, 0x3f8           ; 115200
///     mov al, 1
///     out dx, al
///     mov dx, 0x3f9
///     xor al, al
///     out dx, al
///     mov dx, 0x3fb           ; 8 bits, no parity, one stop bit
///     mov al, 3
///     out dx, al
///     mov dx, 0x3fa           ; no queue: one byte at a time
///     xor al, al
///     out dx, al
///     mov dx, 0x3fc
///     mov al, 3
///     out dx, al
///     mov ax, 0x0003          ; 80x25 text, cleared
///     int 0x10
///     mov si, banner
/// print:
///     lodsb
///     test al, al
///     jz main
///     call both
///     jmp print
/// main:
///     mov cx, 0x4000          ; look at the serial port many times before
/// poll:                       ; asking the firmware for a key: that call
///     mov dx, 0x3fd           ; rests until the next timer tick
///     in al, dx
///     test al, 1
///     jnz serial
///     loop poll
///     jmp keyboard
/// serial:
///     mov dx, 0x3f8
///     in al, dx
///     call both
///     jmp main
/// keyboard:
///     mov ah, 1               ; a key?
///     int 0x16
///     jz main
///     xor ah, ah
///     int 0x16
///     test al, al
///     jz main
///     call both
///     jmp main
/// both:                       ; al to the serial port and to the screen
///     push ax
///     mov ah, al
/// wait_room:
///     mov dx, 0x3fd
///     in al, dx
///     test al, 0x20
///     jz wait_room
///     mov dx, 0x3f8
///     mov al, ah
///     out dx, al
///     pop ax
///     mov ah, 0x0e
///     mov bx, 0x0007
///     int 0x10
///     ret
/// banner: db "SYSEMBLE-BOOT-SECTOR", 13, 10, 0
/// times 510-($-$$) db 0
/// dw 0xaa55
/// ```
const BOOT_SECTOR_CODE: &str = "\
fa31c08ed88ec08ed0bc007cfbbaf90330c0eebafb03b080eebaf803b001eeba\
f90330c0eebafb03b003eebafa0330c0eebafc03b003eeb80300cd10be8e7cac\
84c07405e82d00ebf6b90040bafd03eca8017504e2f6eb09baf803ece81500eb\
e8b401cd1674e230e4cd1684c074dae80200ebd55088c4bafd03eca82074f8ba\
f80388e0ee58b40ebb0700cd10c3535953454d424c452d424f4f542d53454354\
4f520d0a00";
const BOOT_BANNER: &[u8] = b"SYSEMBLE-BOOT-SECTOR\r\n";

fn boot_sector() -> Vec<u8> {
    let mut sector: Vec<u8> = (0..BOOT_SECTOR_CODE.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&BOOT_SECTOR_CODE[at..at + 2], 16).unwrap())
        .collect();
    // The bytes are kept next to the source they were assembled from; if
    // one is changed without the other, at least these stop holding.
    assert_eq!(sector.len(), 165);
    assert_eq!(&sector[0x8e..0x8e + BOOT_BANNER.len()], BOOT_BANNER);
    assert_eq!(&sector[0x3c..0x3f], [0xbe, 0x8e, 0x7c]); // mov si, banner
    sector.resize(510, 0);
    sector.extend([0x55, 0xaa]);
    sector
}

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

    /// A disk that starts with the boot sector above.
    fn echoing(&self, name: &str) -> PathBuf {
        use std::io::Write;
        let path = self.blank(name);
        let mut file = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
        file.write_all(&boot_sector()).unwrap();
        path
    }

    /// Wait until the firmware has found nothing to start and waits for
    /// input. Builds differ in where they end up: at their own command line,
    /// or at an offer to open the boot menu.
    fn wait_for_idle_firmware(&self) {
        let deadline = Instant::now() + FIRMWARE_PROMPT;
        loop {
            let log = self.serial();
            if FIRMWARE_IDLE.iter().any(|needle| count(&log, needle) > 0) {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "the firmware did not come to rest within {FIRMWARE_PROMPT:?}; the last of its output: {:?}",
                String::from_utf8_lossy(&log[log.len().saturating_sub(300)..])
            );
            std::thread::sleep(Duration::from_millis(500));
        }
    }

    /// Press Enter and wait until the firmware has answered on the serial
    /// port (a new prompt, or the boot menu being drawn).
    fn enter_is_answered(&self) {
        let before = self.serial().len();
        assert_eq!(
            self.driver
                .keys(&self.instance, &[key("ret")])
                .expect("keys"),
            1
        );
        let deadline = Instant::now() + AFTER_INPUT;
        while self.serial().len() == before {
            assert!(
                Instant::now() < deadline,
                "the firmware did not react to a key within {AFTER_INPUT:?}"
            );
            std::thread::sleep(Duration::from_millis(250));
        }
    }

    fn launch(&self, arch: Arch, firmware: Firmware, main: &Path) -> LaunchSpec {
        LaunchSpec {
            version: LAUNCH_VERSION_V1,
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
                writable: false,
            }],
            ssh_guest_port: None,
            ssh_host_port: None,
            nics: None,
            clock_offset_ms: None,
            pointer: None,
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

/// What a firmware that found nothing to start prints last: its command
/// line's prompt, or the offer to open its boot menu.
const FIRMWARE_IDLE: [&[u8]; 2] = [b"Shell> ", b"Boot Manager Menu"];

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
    bench.wait_for_idle_firmware();

    // The firmware's boot manager has spoken on the serial port, in the
    // words the boot-stage rule for firmware looks for
    // (`engine/rules/boot/firmware.yaml`, `firmware-uefi-boot-manager`).
    let said = bench.serial();
    assert!(
        count(&said, b"BdsDxe: ") > 0,
        "no line of the boot manager in: {:?}",
        String::from_utf8_lossy(&said)
    );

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

    // A key reaches the firmware: it answers, and the screen changes.
    bench.enter_is_answered();
    let deadline = Instant::now() + AFTER_INPUT;
    while bench.driver.frame(instance).expect("second frame").sha256 == frame.sha256 {
        assert!(Instant::now() < deadline, "the screen did not change");
        std::thread::sleep(Duration::from_millis(250));
    }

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
    bench.wait_for_idle_firmware();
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
fn x86_64_legacy_firmware_text_screen_keys_and_serial_input_to_the_byte() {
    let bench = Bench::new("real-x86-bios");
    let instance = &bench.instance;
    let main = bench.echoing("main.img");
    bench
        .driver
        .up(&bench.launch(Arch::X86_64, Firmware::Bios, &main))
        .expect("up");
    bench.wait_serial(BOOT_BANNER, 1, FIRMWARE_PROMPT);
    assert_eq!(bench.serial(), BOOT_BANNER);

    // The screen is in text mode and the text buffer is what is on it.
    let frame = bench.driver.frame(instance).expect("frame");
    assert_eq!((frame.width, frame.height), (720, 400));
    let text = bench.driver.textbuf(instance).expect("textbuf");
    assert_eq!((text.cols, text.rows), (80, 25));
    let row = |index: usize| -> String {
        text.cells[index * 160..(index + 1) * 160]
            .chunks(2)
            .map(|cell| char::from(cell[0]))
            .collect::<String>()
            .trim_end()
            .to_string()
    };
    assert_eq!(row(0), "SYSEMBLE-BOOT-SECTOR");
    assert_eq!(row(1), "");

    // Keys, with and without a modifier: exactly what was typed comes back.
    let typed = vec![
        key("h"),
        key("i"),
        vec!["shift".to_string(), "z".to_string()],
        key("1"),
        key("ret"),
    ];
    assert_eq!(bench.driver.keys(instance, &typed).expect("keys"), 5);
    let mut expected = BOOT_BANNER.to_vec();
    expected.extend(b"hiZ1\r");
    bench.wait_serial(b"hiZ1\r", 1, AFTER_INPUT);
    assert_eq!(bench.serial(), expected);

    // Serial input, more of it than the connection would hold if the echo
    // were not read back, into a port that takes one byte at a time: every
    // byte arrives, once, in order.
    let input: Vec<u8> = (0..3000u32)
        .map(|n| b"abcdefghijklmnopqrstuvwxyz0123456789"[(n % 36) as usize])
        .chain(*b"\r")
        .collect();
    assert_eq!(
        bench.driver.serial_write(instance, &input).expect("write"),
        input.len() as u64
    );
    expected.extend(&input);
    let deadline = Instant::now() + AFTER_INPUT;
    while bench.serial().len() < expected.len() {
        assert!(Instant::now() < deadline, "not all of the input came back");
        std::thread::sleep(Duration::from_millis(250));
    }
    let got = bench.serial();
    if got != expected {
        let at = got
            .iter()
            .zip(&expected)
            .position(|(a, b)| a != b)
            .unwrap_or(got.len().min(expected.len()));
        let around = |bytes: &[u8]| {
            String::from_utf8_lossy(&bytes[at.saturating_sub(20)..bytes.len().min(at + 20)])
                .into_owned()
        };
        panic!(
            "the input came back changed: {} bytes for {}, first difference at {at}: got {:?}, sent {:?}",
            got.len(),
            expected.len(),
            around(&got),
            around(&expected)
        );
    }
    assert_ne!(
        bench.driver.frame(instance).expect("second frame").sha256,
        frame.sha256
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
fn every_character_of_the_us_keyboard_arrives_as_itself() {
    use sysemble_runtime::target::driver::KEYS_PER_CALL;
    use sysemble_runtime::target::keys;

    // The boot sector repeats to the serial port what the firmware's
    // keyboard service hands it. So this checks the host's keyboard table
    // against a real keyboard controller and a real firmware: every
    // printable character, typed, must come back as that character.
    let bench = Bench::new("real-keyboard-table");
    let instance = &bench.instance;
    let main = bench.echoing("main.img");
    bench
        .driver
        .up(&bench.launch(Arch::X86_64, Firmware::Bios, &main))
        .expect("up");
    bench.wait_serial(BOOT_BANNER, 1, FIRMWARE_PROMPT);

    let text: String = (0x20_u8..=0x7e)
        .map(char::from)
        .chain(['\t', '\n'])
        .collect();
    let presses = keys::presses_for_text(&text).expect("typable");
    assert_eq!(presses.len(), 97);
    for batch in presses.chunks(KEYS_PER_CALL) {
        assert_eq!(
            bench.driver.keys(instance, batch).expect("keys"),
            batch.len() as u32
        );
    }
    // Enter arrives as a carriage return.
    let mut expected = BOOT_BANNER.to_vec();
    expected.extend(text.replace('\n', "\r").bytes());
    let deadline = Instant::now() + AFTER_INPUT;
    while bench.serial().len() < expected.len() {
        assert!(Instant::now() < deadline, "not every key came back");
        std::thread::sleep(Duration::from_millis(250));
    }
    assert_eq!(
        String::from_utf8_lossy(&bench.serial()),
        String::from_utf8_lossy(&expected)
    );

    // The keys that are not characters: the emulator knows every one of
    // them by the name the host uses. (An unknown name is refused, and
    // nothing of that batch is sent.)
    let rest: Vec<Vec<String>> = keys::every_key_code()
        .into_iter()
        .map(|code| vec![code.to_string()])
        .collect();
    for batch in rest.chunks(KEYS_PER_CALL) {
        assert_eq!(
            bench.driver.keys(instance, batch).expect("every key code"),
            batch.len() as u32
        );
    }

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
    bench.wait_for_idle_firmware();
    let frame = bench.driver.frame(instance).expect("frame");
    assert!(
        frame.width >= 640 && frame.height >= 400,
        "{}x{}",
        frame.width,
        frame.height
    );
    bench.enter_is_answered();
    let deadline = Instant::now() + AFTER_INPUT;
    while bench.driver.frame(instance).expect("second frame").sha256 == frame.sha256 {
        assert!(Instant::now() < deadline, "the screen did not change");
        std::thread::sleep(Duration::from_millis(250));
    }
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
            writable: false,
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

/// A hand-written `version: 2` launch specification, without `nics`, run
/// against the real emulator. This is the macOS-only parts' first real run;
/// it needs no root and no guest image.
#[test]
#[ignore = "needs a real emulator and qemu-img; run with --ignored"]
fn a_version_2_launch_has_balloon_block_nodes_rtc_and_live_fault_controls() {
    let bench = Bench::new("real-v2");
    let main = bench.blank("main.raw");
    let instance = bench.instance.to_string();
    let value = json!({
        "version": 2,
        "instance": instance,
        "arch": "x86_64",
        "firmware": "bios",
        "cpus": 2,
        "memory_mb": 512,
        "display": false,
        "main": {"path": main.to_string_lossy(), "media": "disk"},
        "disks": [],
        "clock_offset_ms": 60_000,
    });
    let launch = bench.dir.join("launch-v2.json");
    std::fs::write(&launch, serde_json::to_vec(&value).unwrap()).unwrap();
    let state_dir = bench.state_dir.to_string_lossy().into_owned();
    let run = |args: &[&str]| -> Value {
        let output = Command::new(support::bin())
            .arg("target")
            .args(args)
            .env(
                "SYSEMBLE_TARGET_FIRMWARE_ROOT",
                std::env::var("SYSEMBLE_TARGET_FIRMWARE_ROOT").unwrap_or_default(),
            )
            .output()
            .expect("run the tool");
        assert!(
            output.status.success(),
            "target {args:?}: {}",
            String::from_utf8_lossy(&output.stdout)
        );
        serde_json::from_slice(&output.stdout).expect("JSON answer")
    };
    let up = run(&[
        "up",
        "--state-dir",
        &state_dir,
        "--instance",
        &instance,
        "--launch",
        launch.to_str().unwrap(),
    ]);
    assert_eq!(up["state"], "running");
    let saved: Value =
        serde_json::from_slice(&std::fs::read(bench.state_dir.join("state.json")).unwrap())
            .unwrap();
    let argv = saved["emulator"]["argv"].as_array().unwrap();
    let argv: Vec<&str> = argv.iter().filter_map(Value::as_str).collect();
    assert!(argv.contains(&"virtio-balloon-pci,id=balloon0"));
    assert!(argv.iter().any(|arg| arg.starts_with("base=")), "{argv:?}");
    assert!(argv
        .iter()
        .any(|arg| arg.starts_with("driver=raw,node-name=d0")));
    let status = run(&["status", "--state-dir", &state_dir, "--instance", &instance]);
    assert_eq!(status["state"], "running");
    assert!(status["balloon_mb"].as_u64().unwrap_or(0) > 0);
    let on = run(&[
        "disk-error",
        "--state-dir",
        &state_dir,
        "--instance",
        &instance,
        "--disk",
        "0",
        "--on",
    ]);
    assert_eq!(on["on"], true);
    let off = run(&[
        "disk-error",
        "--state-dir",
        &state_dir,
        "--instance",
        &instance,
        "--disk",
        "0",
        "--off",
    ]);
    assert_eq!(off["on"], false);
    let balloon = run(&[
        "balloon",
        "--state-dir",
        &state_dir,
        "--instance",
        &instance,
        "--query",
    ]);
    assert!(balloon["actual_mb"].as_u64().unwrap() > 0);
    let down = run(&["down", "--state-dir", &state_dir, "--instance", &instance]);
    assert_eq!(down["state"], "absent");
}
