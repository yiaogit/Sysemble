//! The boot-stage rules against recordings of real boots (design 0010 §9).
//!
//! `tests/fixtures/boot/` holds what five real boots printed on the serial
//! port and showed on the screen, taken in a real workspace: a cloud image
//! under legacy firmware, under UEFI, and on arm64, and an empty disk under
//! both firmwares. Every rule in `engine/rules/boot/` was written against
//! these; here each recording is gone through from its first line to its
//! last, and the stages that come out — and the rule each rests on — are
//! held to exactly what a person reading the recording finds.

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;
use sysemble_api::{Stage, StageReached, TextSource};
use sysemble_runtime::stages::{built_in, Families, Progress};
use sysemble_runtime::target::launch::in_workspace;
use sysemble_runtime::target::service::Target;
use sysemble_runtime::target::store::TargetStore;
use sysemble_runtime::target::text::serial_text;
use sysemble_runtime::target::FakeTarget;

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/boot")
        .join(name)
}

fn serial_of(boot: &str) -> Vec<u8> {
    fs::read(fixture(&format!("{boot}.serial.log"))).unwrap()
}

/// The looks at the screen of one boot, in order: where the lines came
/// from, and the lines.
fn screens_of(boot: &str) -> Vec<(TextSource, Vec<String>)> {
    let text = fs::read_to_string(fixture(&format!("{boot}.screens.json"))).unwrap();
    let looks: Value = serde_json::from_str(&text).unwrap();
    looks
        .as_array()
        .unwrap()
        .iter()
        .map(|look| {
            let source = match look["source"].as_str().unwrap() {
                "textbuf" => TextSource::Textbuf,
                "ocr" => TextSource::Ocr,
                other => panic!("{other}"),
            };
            let lines = look["lines"]
                .as_array()
                .unwrap()
                .iter()
                .map(|line| line.as_str().unwrap().to_string())
                .collect();
            (source, lines)
        })
        .collect()
}

#[derive(Default)]
struct Boot {
    stages: Vec<StageReached>,
    families: Families,
}

impl Boot {
    fn progress(&mut self) -> Progress<'_> {
        Progress {
            stages: &mut self.stages,
            families: &mut self.families,
        }
    }

    fn hears(&mut self, serial: &[u8]) {
        let rules = built_in().unwrap();
        self.progress()
            .lines(rules, TextSource::Serial, &serial_text(serial), "now");
    }

    fn sees(&mut self, looks: &[(TextSource, Vec<String>)]) {
        let rules = built_in().unwrap();
        for (source, lines) in looks {
            for line in lines {
                self.progress().line(rules, *source, line, "now");
            }
        }
    }

    fn told(&self) -> Vec<(Stage, TextSource, &str)> {
        told(&self.stages)
    }
}

fn told(stages: &[StageReached]) -> Vec<(Stage, TextSource, &str)> {
    stages
        .iter()
        .map(|reached| (reached.stage, reached.source, reached.rule.as_str()))
        .collect()
}

fn line_of(stages: &[StageReached], stage: Stage) -> &str {
    &stages
        .iter()
        .find(|reached| reached.stage == stage)
        .unwrap()
        .line
}

use Stage::{Bootloader, Firmware, Init, Initrd, Kernel, Login};
use TextSource::{Ocr, Serial, Textbuf};

// -- what the serial port says ---------------------------------------------------

#[test]
fn a_cloud_image_under_uefi_is_followed_on_the_serial_port_through_all_six_stages() {
    let mut boot = Boot::default();
    boot.hears(&serial_of("x86-uefi"));
    assert_eq!(
        boot.told(),
        [
            (Firmware, Serial, "firmware-uefi-boot-manager"),
            (Bootloader, Serial, "grub-welcome"),
            (Kernel, Serial, "kernel-banner"),
            (Initrd, Serial, "initrd-run-init"),
            (Init, Serial, "systemd-pid-one"),
            (Login, Serial, "login-prompt"),
        ]
    );
    assert!(line_of(&boot.stages, Firmware).starts_with("BdsDxe: loading Boot0001"));
    assert!(line_of(&boot.stages, Kernel).contains("Linux version 6.1.0-57-cloud-amd64"));
    assert_eq!(line_of(&boot.stages, Login), "m2b-test login:");
    assert_eq!(
        boot.families,
        Families {
            bootloader: Some(sysemble_runtime::stages::Bootloader::Grub),
            init: Some(sysemble_runtime::stages::Init::Systemd),
            serial_reached: Some(Login),
        }
    );
}

#[test]
fn under_legacy_firmware_the_serial_port_begins_with_the_bootloader() {
    // Legacy firmware says nothing on the serial port: no firmware stage
    // from there. The bootloader's first words are its starting an entry.
    let mut boot = Boot::default();
    boot.hears(&serial_of("x86-bios"));
    assert_eq!(
        boot.told(),
        [
            (Bootloader, Serial, "grub-booting-entry"),
            (Kernel, Serial, "kernel-banner"),
            (Initrd, Serial, "initrd-run-init"),
            (Init, Serial, "systemd-pid-one"),
            (Login, Serial, "login-prompt"),
        ]
    );
    assert_eq!(
        line_of(&boot.stages, Bootloader),
        "  Booting `Debian GNU/Linux'"
    );
}

#[test]
fn on_arm64_the_kernels_own_booting_line_is_not_taken_for_a_bootloader() {
    let serial = serial_of("arm-uefi");
    let text = serial_text(&serial);
    // The line that would fool a rule looking for "Booting" is there, and
    // comes before the kernel's banner.
    let booting = text.find("Booting Linux on physical CPU").unwrap();
    assert!(booting < text.find("Linux version ").unwrap());
    let mut boot = Boot::default();
    boot.hears(&serial);
    assert_eq!(
        boot.told(),
        [
            (Firmware, Serial, "firmware-uefi-boot-manager"),
            (Bootloader, Serial, "grub-welcome"),
            (Kernel, Serial, "kernel-banner"),
            (Initrd, Serial, "initrd-run-init"),
            (Init, Serial, "systemd-pid-one"),
            (Login, Serial, "login-prompt"),
        ]
    );
    // Here a message was printed right behind the prompt, on its line.
    let prompt = line_of(&boot.stages, Login);
    assert!(prompt.starts_with("m2b-test login: ["), "{prompt}");
    assert!(prompt.contains("cloud-init"), "{prompt}");
}

#[test]
fn an_empty_disk_under_uefi_gets_as_far_as_the_firmware_and_no_further() {
    let mut boot = Boot::default();
    boot.hears(&serial_of("empty-uefi"));
    assert_eq!(
        boot.told(),
        [(Firmware, Serial, "firmware-uefi-boot-manager")]
    );
    assert!(line_of(&boot.stages, Firmware).starts_with("BdsDxe: failed to load Boot0001"));
    assert_eq!(
        boot.families,
        Families {
            serial_reached: Some(Firmware),
            ..Families::default()
        }
    );
}

// -- what the screen shows ---------------------------------------------------------

#[test]
fn a_text_screen_tells_the_stages_exactly_as_far_as_somebody_looked() {
    // Looked at about every two seconds. The first look caught the firmware
    // banner and the bootloader's first line on one screen.
    let mut boot = Boot::default();
    boot.sees(&screens_of("x86-bios"));
    assert_eq!(
        boot.told(),
        [
            (Firmware, Textbuf, "firmware-bios-banner"),
            (Bootloader, Textbuf, "grub-loading-screen"),
            (Kernel, Textbuf, "kernel-log-line-screen"),
            (Init, Textbuf, "systemd-pid-one-screen"),
            (Login, Textbuf, "login-prompt-screen"),
        ]
    );
    assert_eq!(line_of(&boot.stages, Login), "m2b-test login:");
}

#[test]
fn an_empty_disk_under_legacy_firmware_shows_firmware_and_never_a_bootloader() {
    let looks = screens_of("empty-bios");
    // The firmware does say "Booting from Hard Disk..." — its own words,
    // not a bootloader's.
    assert!(looks
        .iter()
        .any(|(_, lines)| lines.iter().any(|line| line == "Booting from Hard Disk...")));
    let mut boot = Boot::default();
    boot.sees(&looks);
    assert_eq!(boot.told(), [(Firmware, Textbuf, "firmware-bios-banner")]);
    // Had the first look come a second later, the banner would have been
    // gone; the boot order it goes through says the same.
    let mut later = Boot::default();
    later.sees(&looks[1..]);
    assert_eq!(
        later.told(),
        [(Firmware, Textbuf, "firmware-bios-boot-order")]
    );
}

#[test]
fn a_graphical_screen_tells_what_recognition_could_read_and_only_approximately() {
    // UEFI, x86: the firmware and the bootloader went by between looks; the
    // kernel log is on the screen but read without its brackets. What was
    // read: systemd's lines, then the prompt.
    let mut x86 = Boot::default();
    x86.sees(&screens_of("x86-uefi"));
    assert_eq!(
        x86.told(),
        [
            (Init, Ocr, "systemd-pid-one-screen"),
            (Login, Ocr, "login-prompt-screen"),
        ]
    );
    // arm64: the firmware's splash screen, then nothing readable until the
    // prompt.
    let mut arm = Boot::default();
    arm.sees(&screens_of("arm-uefi"));
    assert_eq!(
        arm.told(),
        [
            (Firmware, Ocr, "firmware-uefi-splash"),
            (Login, Ocr, "login-prompt-screen"),
        ]
    );
    // The cursor behind the prompt is sometimes read as a character.
    let prompts: Vec<String> = screens_of("arm-uefi")
        .into_iter()
        .flat_map(|(_, lines)| lines)
        .filter(|line| line.contains("login:"))
        .collect();
    assert!(prompts.iter().any(|line| line == "m2b-test login:"));
    assert!(prompts.iter().any(|line| line == "m2b-test login: -"));
    // An empty disk under UEFI ends in the firmware's shell.
    let mut empty = Boot::default();
    empty.sees(&screens_of("empty-uefi"));
    assert_eq!(empty.told(), [(Firmware, Ocr, "firmware-uefi-shell")]);
}

#[test]
fn the_serial_log_fills_in_what_happened_before_somebody_looked_at_the_screen() {
    // The screen first — as when `target ui` is called on a machine that
    // has long been at its prompt, before anything fetched its serial
    // output — then the serial log: everything the log went through is
    // recorded, in order, and what recognition had only suggested is exact.
    let mut boot = Boot::default();
    boot.sees(&screens_of("x86-uefi"));
    assert_eq!(
        boot.told(),
        [
            (Init, Ocr, "systemd-pid-one-screen"),
            (Login, Ocr, "login-prompt-screen"),
        ]
    );
    boot.hears(&serial_of("x86-uefi"));
    let mut usual = Boot::default();
    usual.hears(&serial_of("x86-uefi"));
    assert_eq!(boot.told(), usual.told());
    assert_eq!(boot.told().len(), 6);
    // The other way round — the usual one — the screen adds nothing and
    // takes nothing back.
    let before = usual.stages.clone();
    usual.sees(&screens_of("x86-uefi"));
    assert_eq!(usual.stages, before);
    // Under legacy firmware the two complete each other: the firmware is
    // only ever on the screen, the initial RAM disk only on the serial port.
    let mut legacy = Boot::default();
    legacy.sees(&screens_of("x86-bios"));
    legacy.hears(&serial_of("x86-bios"));
    assert_eq!(
        legacy.told(),
        [
            (Firmware, Textbuf, "firmware-bios-banner"),
            (Bootloader, Textbuf, "grub-loading-screen"),
            (Kernel, Textbuf, "kernel-log-line-screen"),
            (Initrd, Serial, "initrd-run-init"),
            (Init, Textbuf, "systemd-pid-one-screen"),
            (Login, Textbuf, "login-prompt-screen"),
        ]
    );
}

// -- in pieces -----------------------------------------------------------------------

const DEFINITION: &str =
    "apiVersion: sysemble.dev/target/v1\nimage: out/disk.img\narch: x86_64\ndisplay: false\n";

/// A recording played to a target a piece at a time, its status asked after
/// every piece: the stages as the host tells them in the end.
fn played_in_pieces(tag: &str, serial: &[u8], piece: usize) -> Vec<StageReached> {
    let root = std::env::temp_dir().join(format!(
        "sysemble-boot-recordings-{tag}-{piece}-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&root);
    let driver = FakeTarget::new();
    let target = Target {
        name: "dev",
        store: TargetStore::new(&root.join("targets"), "dev"),
        driver: &driver,
    };
    target
        .up_new(DEFINITION.as_bytes(), 4096, &in_workspace)
        .unwrap();
    let mut stages = Vec::new();
    for bytes in serial.chunks(piece) {
        driver.print_serial(bytes);
        let now = target.status().unwrap().stages;
        // Stages only ever get more.
        assert!(now.len() >= stages.len());
        assert_eq!(told(&now[..stages.len()]), told(&stages));
        stages = now;
    }
    let _ = fs::remove_dir_all(&root);
    stages
}

#[test]
fn a_recording_played_in_pieces_of_any_size_tells_the_same_stages() {
    for boot in ["x86-uefi", "x86-bios", "arm-uefi", "empty-uefi"] {
        let serial = serial_of(boot);
        let mut whole = Boot::default();
        whole.hears(&serial);
        assert!(!whole.stages.is_empty());
        // Pieces that cut lines, and escape sequences, anywhere.
        for piece in [97, 1777, 4096, 100_000] {
            let stages = played_in_pieces(boot, &serial, piece);
            assert_eq!(told(&stages), whole.told(), "{boot} in pieces of {piece}");
            for (played, at_once) in stages.iter().zip(&whole.stages) {
                assert_eq!(played.line, at_once.line, "{boot} in pieces of {piece}");
            }
        }
    }
    // The shortest recording byte by byte.
    let serial = serial_of("empty-uefi");
    let stages = played_in_pieces("bytes", &serial, 1);
    assert_eq!(
        told(&stages),
        [(Firmware, Serial, "firmware-uefi-boot-manager")]
    );
    // The line was first seen eight characters long; it is kept whole.
    assert!(stages[0].line.ends_with("Not Found"), "{}", stages[0].line);
}
