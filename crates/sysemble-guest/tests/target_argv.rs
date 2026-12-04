//! Exact emulator command lines for the launch shapes in 0008 section 4.2.
#![cfg(target_os = "linux")]

mod support;

use serde_json::json;
use support::target::{json as json_run, Target};

fn expect_ok(target: &Target, launch: &std::path::Path) {
    let run = target.up_new(launch);
    assert_eq!(run.code(), 0, "stdout={} stderr={}", run.stdout, run.stderr);
    let _ = json_run(&run);
}

#[test]
fn x86_bios_disk_display_true() {
    let target = Target::new("target-argv-bios");
    let disk = target.write("disk.img", b"raw\n");
    let launch = target.launch("x86_64", "bios", true, &disk, "disk", json!([]), None);
    expect_ok(&target, &launch);
    let state = target.state_dir.to_string_lossy();
    let expected = vec![
        target.emulator_x86.to_string_lossy().into_owned(),
        "-machine".into(),
        "pc".into(),
        "-accel".into(),
        "tcg,thread=multi".into(),
        "-m".into(),
        "2048".into(),
        "-smp".into(),
        "2".into(),
        "-netdev".into(),
        "user,id=net0".into(),
        "-device".into(),
        "virtio-net-pci,netdev=net0".into(),
        "-display".into(),
        "none".into(),
        "-vga".into(),
        "std".into(),
        "-chardev".into(),
        format!("file,id=ser,path={state}/serial/boot-1.log,input-path={state}/serial.in"),
        "-serial".into(),
        "chardev:ser".into(),
        "-drive".into(),
        format!("file={state}/overlay.qcow2,if=none,id=main,format=qcow2"),
        "-device".into(),
        "virtio-blk-pci,drive=main,bootindex=0".into(),
        "-qmp".into(),
        format!("unix:{state}/qmp.sock,server=on,wait=off"),
        "-monitor".into(),
        "none".into(),
        "-S".into(),
    ];
    assert_eq!(
        target.last_args_with_program(&target.emulator_x86),
        expected
    );
    assert_eq!(target.down(false, None).code(), 0);
}

#[test]
fn a_comma_in_a_path_cannot_add_an_option() {
    let target = Target::new("target-argv-comma");
    let disk = target.write("disk.img", b"raw\n");
    // The emulator ends an option value at a comma; a comma that is part of
    // a path has to be doubled, or the rest of the name becomes an option.
    let seed = target.write("seed.img,readonly=off", b"seed raw\n");
    let launch = target.launch(
        "x86_64",
        "bios",
        true,
        &disk,
        "disk",
        json!([{"path": seed.to_string_lossy()}]),
        None,
    );
    expect_ok(&target, &launch);
    let args = target.last_args_with_program(&target.emulator_x86);
    let escaped = seed.to_string_lossy().replace(',', ",,");
    let drive = format!("file={escaped},if=none,id=disk1,format=raw,readonly=on");
    assert!(args.contains(&drive), "{args:?}");
    assert!(
        !args.iter().any(|arg| arg.contains("seed.img,readonly=off")),
        "{args:?}"
    );
    assert_eq!(target.down(false, None).code(), 0);
}

/// The options of one argument as the emulator separates them: at single
/// commas, a doubled comma being part of a value.
fn options(arg: &str) -> impl Iterator<Item = String> + '_ {
    arg.replace(",,", "\0")
        .split(',')
        .map(|part| part.replace('\0', ","))
        .collect::<Vec<_>>()
        .into_iter()
}

#[test]
fn commas_in_the_state_directory_and_the_firmware_path_are_doubled_too() {
    let mut target = Target::new("target-argv-comma-dirs");
    // Every path the tool itself puts into an option: the overlay, the blank
    // disk, the firmware and its variables, the serial log, the control
    // socket.
    target.state_dir = target.dir.join("state,snapshot=on");
    let firmware = target.dir.join("fw,readonly=off");
    for path in [
        "usr/share/OVMF/OVMF_CODE_4M.fd",
        "usr/share/OVMF/OVMF_VARS_4M.fd",
    ] {
        let file = firmware.join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, b"fake firmware\n").unwrap();
    }
    target.firmware_root = firmware.clone();
    target.set_env("SYSEMBLE_TARGET_FIRMWARE_ROOT", &firmware);
    let disk = target.write("disk.img", b"raw\n");
    let launch = target.launch(
        "x86_64",
        "uefi",
        true,
        &disk,
        "disk",
        json!([{"blank_gb": 1}]),
        None,
    );
    expect_ok(&target, &launch);
    let args = target.last_args_with_program(&target.emulator_x86);
    let state = target.state_dir.to_string_lossy().into_owned();
    let firmware = firmware.to_string_lossy().into_owned();
    let mut with_state = 0;
    let mut with_firmware = 0;
    for arg in &args[1..] {
        // An argument that is a path and nothing else needs no doubling.
        if !arg.contains('=') {
            continue;
        }
        if arg.contains("state,") {
            with_state += 1;
            assert!(arg.contains(&state.replace(',', ",,")), "{arg}");
            assert!(
                options(arg).all(|part| !part.starts_with("snapshot=")),
                "{arg}"
            );
        }
        if arg.contains("fw,") {
            with_firmware += 1;
            assert!(arg.contains(&firmware.replace(',', ",,")), "{arg}");
            assert!(options(arg).all(|part| part != "readonly=off"), "{arg}");
        }
    }
    // Overlay, blank disk, firmware variables, serial log and input (one
    // argument), control socket.
    assert!(with_state >= 5, "{with_state}: {args:?}");
    assert!(with_firmware >= 1, "{with_firmware}: {args:?}");
    assert_eq!(target.down(false, None).code(), 0);
}

#[test]
fn x86_uefi_display_false_ssh_and_extra_disks() {
    let target = Target::new("target-argv-uefi");
    let disk = target.write("disk.img", b"raw\n");
    let seed = target.write("seed.iso", b"seed raw\n");
    let launch = target.launch(
        "x86_64",
        "uefi",
        false,
        &disk,
        "disk",
        json!([{"blank_gb": 2}, {"path": seed.to_string_lossy()}]),
        Some(22),
    );
    expect_ok(&target, &launch);
    let state = target.state_dir.to_string_lossy();
    let firmware = target.firmware_root.to_string_lossy();
    let expected = vec![
        target.emulator_x86.to_string_lossy().into_owned(),
        "-machine".into(), "q35".into(),
        "-accel".into(), "tcg,thread=multi".into(),
        "-m".into(), "2048".into(),
        "-smp".into(), "2".into(),
        "-netdev".into(), "user,id=net0,hostfwd=tcp:127.0.0.1:2222-:22".into(),
        "-device".into(), "virtio-net-pci,netdev=net0".into(),
        "-display".into(), "none".into(),
        "-vga".into(), "none".into(),
        "-chardev".into(), format!("file,id=ser,path={state}/serial/boot-1.log,input-path={state}/serial.in"),
        "-serial".into(), "chardev:ser".into(),
        "-drive".into(), format!("file={state}/overlay.qcow2,if=none,id=main,format=qcow2"),
        "-device".into(), "virtio-blk-pci,drive=main,bootindex=0".into(),
        "-drive".into(), format!("file={state}/disk-1.qcow2,if=none,id=disk1,format=qcow2"),
        "-device".into(), "virtio-blk-pci,drive=disk1".into(),
        "-drive".into(), format!("file={},if=none,id=disk2,format=raw,readonly=on", seed.display()),
        "-device".into(), "virtio-blk-pci,drive=disk2".into(),
        "-drive".into(), format!("if=pflash,format=raw,unit=0,readonly=on,file={firmware}/usr/share/OVMF/OVMF_CODE_4M.fd"),
        "-drive".into(), format!("if=pflash,format=raw,unit=1,file={state}/vars.fd"),
        "-qmp".into(), format!("unix:{state}/qmp.sock,server=on,wait=off"),
        "-monitor".into(), "none".into(),
        "-S".into(),
    ];
    assert_eq!(
        target.last_args_with_program(&target.emulator_x86),
        expected
    );
    let up = json_run(&target.status());
    assert_eq!(up["ssh_port"], 2222);
    assert_eq!(target.down(false, None).code(), 0);
}

#[test]
fn x86_cdrom_and_same_launch_has_same_arguments() {
    let target = Target::new("target-argv-cdrom");
    let iso = target.write("install.iso", b"not a real iso\n");
    let launch = target.launch("x86_64", "bios", true, &iso, "cdrom", json!([]), None);
    expect_ok(&target, &launch);
    let state = target.state_dir.to_string_lossy();
    let expected = vec![
        target.emulator_x86.to_string_lossy().into_owned(),
        "-machine".into(),
        "pc".into(),
        "-accel".into(),
        "tcg,thread=multi".into(),
        "-m".into(),
        "2048".into(),
        "-smp".into(),
        "2".into(),
        "-netdev".into(),
        "user,id=net0".into(),
        "-device".into(),
        "virtio-net-pci,netdev=net0".into(),
        "-display".into(),
        "none".into(),
        "-vga".into(),
        "std".into(),
        "-chardev".into(),
        format!("file,id=ser,path={state}/serial/boot-1.log,input-path={state}/serial.in"),
        "-serial".into(),
        "chardev:ser".into(),
        "-drive".into(),
        format!(
            "file={},if=none,id=main,media=cdrom,readonly=on,format=raw",
            iso.display()
        ),
        "-device".into(),
        "ide-cd,drive=main,bootindex=0".into(),
        "-qmp".into(),
        format!("unix:{state}/qmp.sock,server=on,wait=off"),
        "-monitor".into(),
        "none".into(),
        "-S".into(),
    ];
    assert_eq!(
        target.last_args_with_program(&target.emulator_x86),
        expected
    );
    let first = target.last_args_with_program(&target.emulator_x86);
    assert_eq!(target.down(false, None).code(), 0);
    expect_ok(&target, &launch);
    let again = target.last_args_with_program(&target.emulator_x86);
    assert_eq!(first, again);
    assert_eq!(target.down(false, None).code(), 0);
}

#[test]
fn aarch64_uefi_display_true() {
    let target = Target::new("target-argv-arm");
    let disk = target.write("disk.img", b"raw\n");
    let launch = target.launch("aarch64", "uefi", true, &disk, "disk", json!([]), None);
    expect_ok(&target, &launch);
    let state = target.state_dir.to_string_lossy();
    let firmware = target.firmware_root.to_string_lossy();
    let expected = vec![
        target.emulator_arm.to_string_lossy().into_owned(),
        "-machine".into(), "virt".into(),
        "-cpu".into(), "cortex-a72".into(),
        "-accel".into(), "tcg,thread=multi".into(),
        "-m".into(), "2048".into(),
        "-smp".into(), "2".into(),
        "-netdev".into(), "user,id=net0".into(),
        "-device".into(), "virtio-net-pci,netdev=net0".into(),
        "-display".into(), "none".into(),
        "-device".into(), "ramfb".into(),
        "-device".into(), "qemu-xhci".into(),
        "-device".into(), "usb-kbd".into(),
        "-device".into(), "virtio-keyboard-pci".into(),
        "-chardev".into(), format!("file,id=ser,path={state}/serial/boot-1.log,input-path={state}/serial.in"),
        "-serial".into(), "chardev:ser".into(),
        "-drive".into(), format!("file={state}/overlay.qcow2,if=none,id=main,format=qcow2"),
        "-device".into(), "virtio-blk-pci,drive=main,bootindex=0".into(),
        "-drive".into(), format!("if=pflash,format=raw,unit=0,readonly=on,file={firmware}/usr/share/AAVMF/AAVMF_CODE.no-secboot.fd"),
        "-drive".into(), format!("if=pflash,format=raw,unit=1,file={state}/vars.fd"),
        "-qmp".into(), format!("unix:{state}/qmp.sock,server=on,wait=off"),
        "-monitor".into(), "none".into(),
        "-S".into(),
    ];
    assert_eq!(
        target.last_args_with_program(&target.emulator_arm),
        expected
    );
    assert_eq!(target.down(false, None).code(), 0);
}

#[test]
fn argv_uses_the_fake_program_path_not_a_bare_name() {
    let target = Target::new("target-argv-path");
    let disk = target.write("disk.img", b"raw\n");
    let launch = target.launch("x86_64", "bios", true, &disk, "disk", json!([]), None);
    expect_ok(&target, &launch);
    let args = target.last_args_with_program(&target.emulator_x86);
    assert_eq!(args[0], target.emulator_x86.to_string_lossy());
    assert_eq!(args.iter().filter(|arg| *arg == "-S").count(), 1);
    assert_eq!(target.down(false, None).code(), 0);
}
