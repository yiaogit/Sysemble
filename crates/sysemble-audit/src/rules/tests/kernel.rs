use super::*;
use crate::facts::kernel::make;
use std::collections::BTreeSet;

const MODULES: &str = "kernel-has-its-modules";
const SETTINGS: &str = "kernel-settings";
const DRIVERS: &str = "unneeded-drivers-kept-out";

#[test]
fn a_kernel_and_its_modules_are_of_one_version() {
    let little = good();
    little.file("/lib/modules/6.12.1/kernel/a.ko.xz", 0o644, "");
    assert_eq!(with(&little, MODULES), ["not_applicable"]);
    little.file("/boot/vmlinuz", 0o644, make("6.12.1"));
    assert_eq!(with(&little, MODULES), ["pass"]);
    little.file("/boot/vmlinuz", 0o644, make("6.12.2"));
    assert_eq!(with(&little, MODULES), ["/boot/vmlinuz"]);
    assert!(why(&little, MODULES).contains("`6.12.1`"));
    // One that keeps its version to itself.
    little.file("/boot/vmlinuz", 0o644, vec![1; 70 * 1024]);
    assert_eq!(with(&little, MODULES), ["not_answered"]);
    little.file("/boot/vmlinuz", 0o644, make("6.12.1")).file(
        "/lib/modules/6.12.1/kernel/b.ko",
        0o644,
        "\0vermagic=6.12.0 SMP\0",
    );
    assert_eq!(with(&little, MODULES), ["/lib/modules/6.12.1"]);
}

/// A kernel that is packed in a way that is not read here may have both inside.
/// Nobody may say that the disk does not have them.
#[test]
fn what_is_not_unpacked_here_is_not_said_to_be_missing() {
    use crate::facts::kernel::{behind_a_head, in_front_of};
    let little = good();
    let note = |rule: &str| of(&little.look(None), rule).note.clone().unwrap();
    let packed = |begins: &[u8]| [begins, &[7; 70 * 1024]].concat();
    let for_x86 = |begins: &[u8]| in_front_of(make("6.12.1"), &packed(begins));
    for (how, bytes) in [
        ("xz", behind_a_head("xzkern", &packed(b""))),
        ("lz4", behind_a_head("lz4", &packed(b""))),
        ("lzma", for_x86(b"\x5d\0\0")),
        ("lzo", for_x86(b"\x89LZO")),
        ("bzip2", packed(b"BZh9")),
    ] {
        little.file("/boot/vmlinuz", 0o644, bytes);
        assert_eq!(with(&little, SETTINGS), ["not_answered"]);
        let says = format!(
            "How `/boot/vmlinuz` was configured is not known, for what is packed with {how} is not \
             read here; keep that as `/boot/config-<version>`."
        );
        assert!(note(SETTINGS).ends_with(&says), "{}", note(SETTINGS));
        let says = format!("what is packed with {how} is not read here, and there is no");
        assert!(note(DRIVERS).contains(&says), "{}", note(DRIVERS));
    }
    // The last one does not say in front which version it is, as those for x86 do.
    let module = "/lib/modules/6.12.1/kernel/a.ko";
    little.file(module, 0o644, "\0vermagic=6.12.1 \0");
    assert_eq!(with(&little, MODULES), ["not_answered"]);
    assert_eq!(
        note(MODULES),
        "`/boot/vmlinuz` is packed with bzip2, and which version it is cannot be read here, so \
         whether the modules for `6.12.1` are its own is not known; put it into its name, as \
         `vmlinuz-<version>`."
    );
    // Nothing is inside: then it is still missing.
    little.file("/boot/vmlinuz", 0o644, make("6.12.1"));
    assert!(note(SETTINGS).contains("was not found on the disk"));
    little.remove("/lib/modules");
    assert!(note(DRIVERS).contains("is not on the disk: there is neither its configuration"));
}

/// The kernel for the case that nothing else starts is made once, and its
/// modules are in its own memory disk.
#[test]
fn a_rescue_kernel_keeps_its_modules_elsewhere() {
    let little = good();
    little
        .file("/lib/modules/6.12.9/kernel/a.ko.xz", 0o644, "")
        .file("/boot/vmlinuz-6.12.9", 0o644, make("6.12.9"))
        .file("/boot/vmlinuz-0-rescue-0123", 0o644, make("6.12.1"));
    assert_eq!(with(&little, MODULES), ["/boot/vmlinuz-0-rescue-0123"]);
    little.file("/boot/initramfs-0-rescue-0123.img", 0o600, "x");
    assert_eq!(with(&little, MODULES), ["pass"]);
    let note = |little: &Little| {
        of(&little.look(None), MODULES)
            .note
            .clone()
            .unwrap_or_default()
    };
    assert!(note(&little).contains("`/boot/vmlinuz-0-rescue-0123`"));
    // What only tests the memory begins like a kernel, and is none.
    let mut test = vec![0; 70 * 1024];
    test[0x202..0x206].copy_from_slice(b"HdrS");
    test[0x206..0x208].copy_from_slice(&[0x0c, 2]);
    little.file("/boot/memtest86+x64.bin", 0o644, test);
    assert_eq!(with(&little, MODULES), ["pass"]);
    assert!(note(&little).contains("`/boot/memtest86+x64.bin` like a kernel, and it is none"));
}

/// With check sums on both sides the kernel does not ask for the version.
#[test]
fn a_module_with_check_sums_can_be_taken_all_the_same() {
    let little = good();
    little
        .file("/boot/vmlinuz-6.12.1", 0o644, make("6.12.1"))
        .file(
            "/lib/modules/6.12.1/kernel/b.ko",
            0o644,
            "\0vermagic=6.12.0 SMP\0",
        );
    assert!(!why(&little, MODULES).contains("check sums"));
    little.file("/boot/config-6.12.1", 0o644, "CONFIG_MODVERSIONS=y\n");
    assert!(why(&little, MODULES).ends_with("where the check sums fit."));
}

#[test]
fn a_kernel_without_modules_may_need_none() {
    let little = good();
    little.file("/boot/vmlinuz", 0o644, make("6.12.1"));
    assert_eq!(with(&little, MODULES), ["pass"]);
    little.file(
        "/boot/config-6.12.1",
        0o644,
        "CONFIG_MODULES=y\nCONFIG_EXT4_FS=m\n",
    );
    assert_eq!(with(&little, MODULES), ["/boot/vmlinuz"]);
}

#[test]
fn a_kernel_is_held_against_every_row() {
    let little = good();
    little.file("/boot/vmlinuz", 0o644, make("6.12.1")).file(
        "/sbin/modprobe",
        0o755,
        linked().bytes(),
    );
    // Nobody kept how it was made.
    assert_eq!(with(&little, SETTINGS), ["not_answered"]);
    let rules = little.look(None);
    assert!(of(&rules, SETTINGS).unanswered.len() > 60);
    let (wrong, mut rows) = crate::exam::all_wrong(crate::elf::X86_64, false);
    for row in crate::exam::OF_SIGNATURES {
        assert!(rows.remove(row));
    }
    little.file("/boot/config-6.12.1", 0o644, &wrong);
    let found = with(&little, SETTINGS);
    assert_eq!(found.len(), rows.len());
    assert_eq!(
        found.into_iter().collect::<std::collections::BTreeSet<_>>(),
        rows
    );
    // One left behind by another kernel says nothing.
    little.remove("/boot/config-6.12.1");
    little.file("/boot/config-5.1.0", 0o644, &wrong);
    assert_eq!(with(&little, SETTINGS), ["not_answered"]);
}

/// One setting of a kernel can make void what another one lets in: nobody has
/// anything of it then, and what is said about it would not come to pass.
#[test]
fn what_another_setting_keeps_back_is_no_defect() {
    const PTYS: &str = "CONFIG_LEGACY_PTYS";
    const FILES: &str = "CONFIG_DEBUG_FS";
    const CALLS: &str = "CONFIG_IA32_EMULATION";
    const PROGRAMS: &str = "CONFIG_BPF_UNPRIV_DEFAULT_OFF";
    const PAGE: &str = "CONFIG_LEGACY_VSYSCALL_NONE";
    for (row, lines, but) in [
        (
            PTYS,
            &["CONFIG_LEGACY_PTYS=y"][..],
            "CONFIG_LEGACY_PTY_COUNT=0",
        ),
        (
            FILES,
            &["CONFIG_DEBUG_FS=y"],
            "CONFIG_DEBUG_FS_ALLOW_NONE=y",
        ),
        (
            FILES,
            &["CONFIG_DEBUG_FS=y"],
            "CONFIG_DEBUG_FS_DISALLOW_MOUNT=y",
        ),
        (
            CALLS,
            &["CONFIG_IA32_EMULATION=y"],
            "CONFIG_IA32_EMULATION_DEFAULT_DISABLED=y",
        ),
        (
            PROGRAMS,
            &["# CONFIG_BPF_UNPRIV_DEFAULT_OFF is not set"],
            "# CONFIG_BPF_SYSCALL is not set",
        ),
    ] {
        assert_eq!(with(&built_with(lines), SETTINGS), [row]);
        let lines: Vec<&str> = lines.iter().copied().chain([but]).collect();
        assert_eq!(with(&built_with(&lines), SETTINGS), ["pass"], "{but}");
    }
    // The page at a fixed address is there only as long as it is made at all.
    let page = "# CONFIG_LEGACY_VSYSCALL_NONE is not set";
    assert_eq!(with(&built_with(&[page]), SETTINGS), ["pass"]);
    let made = built_with(&[page, "CONFIG_X86_VSYSCALL_EMULATION=y"]);
    assert_eq!(
        with(&made, SETTINGS),
        [PAGE, "CONFIG_X86_VSYSCALL_EMULATION"]
    );
}

/// A kernel that is locked down forbids some of it by itself.
#[test]
fn what_a_kernel_forbids_when_it_is_locked_down_is_no_defect() {
    let open = [
        "CONFIG_KEXEC=y",
        "CONFIG_HIBERNATION=y",
        "CONFIG_PROC_KCORE=y",
        "# CONFIG_MODULE_SIG_FORCE is not set",
        "# CONFIG_STRICT_DEVMEM is not set",
    ];
    const FIRST: [&str; 4] = [
        "CONFIG_HIBERNATION",
        "CONFIG_KEXEC",
        "CONFIG_MODULE_SIG_FORCE",
        "CONFIG_STRICT_DEVMEM",
    ];
    const KCORE: &str = "CONFIG_PROC_KCORE";
    let and = |more: &[&str]| built_with(&open.iter().chain(more).copied().collect::<Vec<_>>());
    let found = |little: &Little| -> BTreeSet<String> {
        with(little, SETTINGS)
            .into_iter()
            .filter(|row| row != "pass")
            .collect()
    };
    let all: BTreeSet<String> = FIRST
        .iter()
        .chain([&KCORE])
        .map(|row| row.to_string())
        .collect();
    let kcore: BTreeSet<String> = [KCORE.to_string()].into();
    assert_eq!(found(&and(&[])), all);
    let some = "CONFIG_LOCK_DOWN_KERNEL_FORCE_INTEGRITY=y";
    assert_eq!(found(&and(&[some])), kcore);
    let most = "CONFIG_LOCK_DOWN_KERNEL_FORCE_CONFIDENTIALITY=y";
    assert_eq!(found(&and(&[most])), BTreeSet::new());
    // Nobody asks the module for it.
    let deaf = and(&[some, "CONFIG_LSM=\"yama,landlock\""]);
    let missing = "CONFIG_SECURITY_LOCKDOWN_LSM".to_string();
    assert_eq!(found(&deaf), all.iter().cloned().chain([missing]).collect());
    // The loader says so.
    let line = |word: &str| {
        let little = and(&[]);
        let entry = format!("title x\nlinux /vmlinuz\noptions root=/dev/vda2 {word}\n");
        little.file("/boot/loader/entries/x.conf", 0o644, entry);
        little
    };
    assert_eq!(found(&line("lockdown=integrity")), kcore);
    assert_eq!(found(&line("lockdown=confidentiality")), BTreeSet::new());
    assert_eq!(found(&line("lockdown=none")), all);
    // With Secure Boot only the machine knows.
    let says = "Only where a machine starts it with Secure Boot, which asks for signed boot \
                programs, does this kernel forbid it.";
    let why = |little: &Little, row: &str| {
        let rules = little.look(None);
        let findings = of(&rules, SETTINGS).findings.iter();
        findings
            .clone()
            .find(|one| one.what == row)
            .unwrap()
            .why
            .clone()
    };
    let secure = and(&["CONFIG_LOCK_DOWN_IN_EFI_SECURE_BOOT=y"]);
    assert_eq!(found(&secure), all);
    for row in FIRST {
        assert!(why(&secure, row).ends_with(says), "{row}");
        assert!(!why(&and(&[]), row).contains(says), "{row}");
    }
    assert!(!why(&secure, KCORE).contains(says));
}

/// The same of a kernel of another release, without the lines for `gone`.
fn built_as(version: &str, lines: &[&str], gone: &[&str]) -> Little {
    built_for(crate::elf::X86_64, version, lines, gone)
}

fn built_for(machine: u16, version: &str, lines: &[&str], gone: &[&str]) -> Little {
    fn option(line: &str) -> &str {
        let line = line.trim_start_matches("# ");
        line.split([' ', '=']).next().unwrap_or(line)
    }
    let is_said = |own: &&str| !lines.iter().any(|line| option(line) == option(own));
    let is_kept = |own: &&str| !gone.contains(&option(own));
    let built = crate::exam::protected(version, machine, false);
    let kept = built.lines().filter(is_said).filter(is_kept);
    let built: Vec<&str> = kept.chain(lines.iter().copied()).collect();
    let little = good();
    little
        .file(&format!("/boot/vmlinuz-{version}"), 0o644, make(version))
        .file(
            &format!("/boot/config-{version}"),
            0o644,
            built.join("\n") + "\n",
        );
    little
}

/// Settings get other names, and go: a kernel is asked by the name it has.
#[test]
fn a_setting_is_known_by_the_name_it_has_in_that_release() {
    const WX: &str = "CONFIG_DEBUG_WX";
    const CACHES: &str = "CONFIG_RANDOM_KMALLOC_CACHES";
    const RECORD: &str = "CONFIG_DEBUG_CREDENTIALS";
    // 7.2 and 7.4 gave these another one.
    for (version, row, name) in [
        ("7.2.1", CACHES, "CONFIG_KMALLOC_PARTITION_CACHES"),
        ("7.4.1", WX, "CONFIG_CHECK_WX"),
    ] {
        let on = built_as(version, &[&format!("{name}=y")], &[row]);
        assert_eq!(with(&on, SETTINGS), ["pass"], "{name}");
        let off = built_as(version, &[&format!("# {name} is not set")], &[row]);
        assert_eq!(with(&off, SETTINGS), [row], "{name}");
        assert!(
            why(&off, SETTINGS).contains(name),
            "{}",
            why(&off, SETTINGS)
        );
    }
    // 6.7 lost this one, and so did 6.6 with its eighth stable release.
    let off = format!("# {RECORD} is not set");
    assert_eq!(with(&built_as("6.6.7", &[&off], &[]), SETTINGS), [RECORD]);
    assert_eq!(with(&built_as("6.6.8", &[], &[RECORD]), SETTINGS), ["pass"]);
    assert_eq!(with(&built_as("6.8.1", &[&off], &[]), SETTINGS), ["pass"]);
    // Nobody knows the names of a release to come.
    let new = built_as("9.1.0", &[], &[WX]);
    assert_eq!(with(&new, SETTINGS), ["not_answered"]);
    let rules = new.look(None);
    let one = of(&rules, SETTINGS);
    assert_eq!(one.unanswered, [WX]);
    let note = one.note.as_deref().unwrap_or_default();
    assert!(
        note.contains("`9.1.0` is newer than the releases"),
        "{note}"
    );
    // What it names is asked for as in any other.
    let off = built_as("9.1.0", &["# CONFIG_DEBUG_WX is not set"], &[]);
    assert_eq!(with(&off, SETTINGS), [WX]);
}

/// The second call for another kernel looks at its signature only when told to.
#[test]
fn another_kernel_can_be_started_in_two_ways() {
    const KEXEC: &str = "CONFIG_KEXEC";
    let file = "CONFIG_KEXEC_FILE=y";
    assert_eq!(with(&built_with(&[file]), SETTINGS), [KEXEC]);
    let checks = "CONFIG_KEXEC_SIG=y";
    assert_eq!(with(&built_with(&[file, checks]), SETTINGS), [KEXEC]);
    for asks in ["CONFIG_KEXEC_SIG_FORCE=y", "CONFIG_KEXEC_VERIFY_SIG=y"] {
        assert_eq!(
            with(&built_with(&[file, asks]), SETTINGS),
            ["pass"],
            "{asks}"
        );
        let both = built_with(&[file, asks, "CONFIG_KEXEC=y"]);
        assert_eq!(with(&both, SETTINGS), [KEXEC], "{asks}");
    }
}

/// A kernel in which every row of the table holds, but for these lines.
fn built_with(lines: &[&str]) -> Little {
    built_as("6.12.1", lines, &[])
}

/// Where a gap lies behind the stack the processor notices what the other check
/// would.
#[test]
fn a_stack_with_a_gap_behind_it_is_noticed_to_grow_over_its_end() {
    let (check, gap) = ("CONFIG_SCHED_STACK_END_CHECK", "CONFIG_VMAP_STACK");
    let off = |option: &str| format!("# {option} is not set");
    assert_eq!(with(&built_with(&[]), SETTINGS), ["pass"]);
    assert_eq!(with(&built_with(&[&off(check)]), SETTINGS), ["pass"]);
    let neither = built_with(&[&off(check), &off(gap)]);
    assert_eq!(with(&neither, SETTINGS), [gap, check]);
}

/// The smaller of two protections of the stack is one, too.
#[test]
fn a_kernel_with_half_a_protection_is_not_said_to_have_none() {
    const ROW: &str = "CONFIG_STACKPROTECTOR_STRONG";
    let off = format!("# {ROW} is not set");
    let whose = |more: &str| {
        let little = built_with(&[&off, more]);
        assert_eq!(with(&little, SETTINGS), [ROW]);
        why(&little, SETTINGS)
    };
    assert!(whose("CONFIG_STACKPROTECTOR=y").starts_with("Only functions that keep"));
    assert!(whose("# CONFIG_STACKPROTECTOR is not set").contains("nobody notices"));
}

/// A kernel that has stopped for good can have somebody else to start the
/// machine again: a watchdog that is kept, or a second kernel.
#[test]
fn a_machine_can_be_started_again_by_something_else_than_its_kernel() {
    const ROW: &str = "CONFIG_PANIC_TIMEOUT";
    let stands_still = || built_with(&["CONFIG_PANIC_TIMEOUT=0"]);
    assert_eq!(with(&stands_still(), SETTINGS), [ROW]);
    // systemd keeps the watchdog only where it is told to.
    let little = stands_still();
    little
        .remove("/sbin/init")
        .file("/usr/lib/systemd/systemd", 0o755, linked().bytes())
        .link("/sbin/init", "/usr/lib/systemd/systemd");
    let set = |place: &str, value: &str| {
        let says = format!("[Manager]\n#RuntimeWatchdogSec=1\nRuntimeWatchdogSec={value}\n");
        little.file(place, 0o644, says);
    };
    assert_eq!(with(&little, SETTINGS), [ROW]);
    set("/usr/lib/systemd/system.conf.d/40-x.conf", "1m");
    assert_eq!(with(&little, SETTINGS), ["pass"]);
    // The last one counts.
    set("/etc/systemd/system.conf.d/50-x.conf", "off");
    assert_eq!(with(&little, SETTINGS), [ROW]);
    for on in ["20s", "default"] {
        set("/etc/systemd/system.conf.d/50-x.conf", on);
        assert_eq!(with(&little, SETTINGS), ["pass"], "{on}");
    }
    // A program that does nothing else.
    let little = stands_still();
    little
        .file("/usr/sbin/watchdog", 0o755, linked().bytes())
        .file(
            "/etc/init.d/rcS",
            0o755,
            "#!/bin/sh\n/usr/sbin/watchdog /dev/watchdog\n",
        );
    assert_eq!(with(&little, SETTINGS), ["pass"]);
    // The second kernel needs room, and somebody who loads it.
    let little = stands_still();
    let told = |line: &str| {
        little.file(
            "/boot/cmdline.txt",
            0o644,
            format!("root=/dev/sda2 {line}\n"),
        );
    };
    told("crashkernel=256M");
    assert_eq!(with(&little, SETTINGS), [ROW]);
    little.file("/usr/bin/kdumpctl", 0o755, "#!/bin/sh\n").file(
        "/etc/init.d/rcS",
        0o755,
        "#!/bin/sh\n/usr/bin/kdumpctl start\n",
    );
    assert_eq!(with(&little, SETTINGS), ["pass"]);
    for no_room in ["quiet", "crashkernel=0"] {
        told(no_room);
        assert_eq!(with(&little, SETTINGS), [ROW], "{no_room}");
    }
    // Its settings can have it do something else at the end.
    told("crashkernel=256M");
    for (says, comes) in [
        ("path /var/crash\nfinal_action reboot\n", "pass"),
        ("final_action poweroff\n", ROW),
        ("default shell\n", ROW),
    ] {
        little.file("/etc/kdump.conf", 0o644, says);
        assert_eq!(with(&little, SETTINGS), [comes], "{says}");
    }
    little.remove("/etc/kdump.conf");
    little.file("/etc/default/kdump-tools", 0o644, "USE_KDUMP=0\n");
    assert_eq!(with(&little, SETTINGS), [ROW]);
}

/// The line of the kernel comes before the files of systemd.
#[test]
fn the_loader_can_have_systemd_keep_the_watchdog() {
    const ROW: &str = "CONFIG_PANIC_TIMEOUT";
    let little = || {
        let little = built_with(&["CONFIG_PANIC_TIMEOUT=0"]);
        little
            .remove("/sbin/init")
            .file("/usr/lib/systemd/systemd", 0o755, linked().bytes())
            .link("/sbin/init", "/usr/lib/systemd/systemd");
        little
    };
    let kept = told(little(), "systemd.watchdog_sec=30");
    assert_eq!(with(&kept, SETTINGS), ["pass"]);
    let set = little();
    set.file(
        "/etc/systemd/system.conf",
        0o644,
        "[Manager]\nRuntimeWatchdogSec=30\n",
    );
    assert_eq!(with(&set, SETTINGS), ["pass"]);
    let not_kept = told(set, "systemd.watchdog_sec=off");
    assert_eq!(with(&not_kept, SETTINGS), [ROW]);
}

/// Debian's program for the second kernel has the first one stop after a
/// mistake of its own, too.
#[test]
fn a_second_kernel_can_have_the_first_one_stop_at_a_mistake() {
    const ROW: &str = "CONFIG_PANIC_ON_OOPS";
    let little = built_with(&["# CONFIG_PANIC_ON_OOPS is not set"]);
    little
        .file("/usr/sbin/kdump-config", 0o755, "#!/bin/sh\n")
        .file(
            "/etc/init.d/rcS",
            0o755,
            "#!/bin/sh\n/usr/sbin/kdump-config load\n",
        );
    let little = told(little, "crashkernel=256M");
    assert_eq!(with(&little, SETTINGS), [ROW]);
    for (says, comes) in [
        ("USE_KDUMP=1\n", "pass"),
        (
            "USE_KDUMP=1\nKDUMP_SYSCTL=\"kernel.panic_on_oops=1\"\n",
            "pass",
        ),
        (
            "USE_KDUMP=1\nKDUMP_SYSCTL=\"kernel.panic_on_warn=1\"\n",
            ROW,
        ),
        ("USE_KDUMP=0\n", ROW),
    ] {
        little.file("/etc/default/kdump-tools", 0o644, says);
        assert_eq!(with(&little, SETTINGS), [comes], "{says}");
        // Whatever a file sets it to: the program comes later.
        little.file("/etc/sysctl.conf", 0o644, "kernel.panic_on_oops = 0\n");
        let rules = little.look(None);
        let mut rows = of(&rules, "kernel-runtime-settings").findings.iter();
        let is_there = rows.any(|one| one.row.as_deref() == Some("after-a-mistake"));
        assert_eq!(is_there, comes == ROW, "{says}");
        little.remove("/etc/sysctl.conf");
    }
}

/// Drivers for terminals are loaded only when there are any.
#[test]
fn a_kernel_without_drivers_for_terminals_loads_none() {
    const ROW: &str = "CONFIG_LDISC_AUTOLOAD";
    let little = built_with(&["CONFIG_LDISC_AUTOLOAD=y"]);
    // Nor does one that has nobody to load them.
    assert_eq!(with(&little, SETTINGS), ["pass"]);
    little
        .file("/usr/bin/kmod", 0o755, linked().bytes())
        .link("/usr/sbin/modprobe", "../bin/kmod");
    assert_eq!(with(&little, SETTINGS), [ROW]);
    let place = "/lib/modules/6.12.1";
    little
        .file(&format!("{place}/kernel/n_gsm.ko"), 0o644, "x")
        .file(&format!("{place}/modules.dep"), 0o644, "kernel/n_gsm.ko:\n");
    // Without a list nobody knows what they are for.
    assert_eq!(with(&little, SETTINGS), [ROW]);
    let list = format!("{place}/modules.alias");
    little.file(&list, 0o644, "alias tty-ldisc-21 n_gsm\n");
    assert_eq!(with(&little, SETTINGS), [ROW]);
    let says = why(&little, SETTINGS);
    assert!(says.ends_with("There is `n_gsm`."), "{says}");
    little.file("/etc/modprobe.d/x.conf", 0o644, "blacklist n_gsm\n");
    assert_eq!(with(&little, SETTINGS), ["pass"]);
    little.remove("/etc/modprobe.d/x.conf");
    little.file(&list, 0o644, "alias net-pf-29 n_gsm\n");
    assert_eq!(with(&little, SETTINGS), ["pass"]);
}

/// The loader tells it this.
fn told(little: Little, line: &str) -> Little {
    let entry = format!("title x\nlinux /vmlinuz\noptions root=/dev/vda2 {line}\n");
    little.file("/boot/loader/entries/x.conf", 0o644, entry);
    little
}

/// A word is only that where nothing was built in that listens to it.
#[test]
fn a_word_counts_only_where_the_kernel_listens_to_it() {
    let off = |options: &[&str]| -> Vec<String> {
        let lines = options.iter();
        lines.map(|one| format!("# {one} is not set")).collect()
    };
    let with = |version: &str, lines: &[String], line: &str| {
        let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
        with(&told(built_as(version, &lines, &[]), line), SETTINGS)
    };
    let own = |lines: &[&str]| -> Vec<String> { lines.iter().map(|one| one.to_string()).collect() };
    const COPIES: &str = "CONFIG_HARDENED_USERCOPY";
    const PLACES: &str = "CONFIG_RANDOMIZE_KSTACK_OFFSET_DEFAULT";
    const CALLS: &str = "CONFIG_IA32_EMULATION";
    const SIGNED: &str = "CONFIG_MODULE_SIG";
    const YAMA: &str = "CONFIG_SECURITY_YAMA";
    let now = "6.12.1";
    // It would switch on what is not there.
    let found = with(now, &off(&[COPIES]), "hardened_usercopy=on");
    assert_eq!(found, [COPIES]);
    assert_eq!(
        with(now, &off(&[PLACES]), "randomize_kstack_offset=on"),
        ["pass"]
    );
    let neither = off(&[PLACES, "CONFIG_RANDOMIZE_KSTACK_OFFSET"]);
    assert_eq!(with(now, &neither, "randomize_kstack_offset=on"), [PLACES]);
    assert_eq!(
        with(now, &off(&[YAMA]), "lsm=yama,landlock,lockdown"),
        [YAMA]
    );
    let unsigned = off(&[SIGNED, "CONFIG_MODULE_SIG_FORCE", "CONFIG_MODULE_SIG_ALL"]);
    assert_eq!(with(now, &unsigned, "module.sig_enforce=1"), [SIGNED]);
    // It would switch on again what is not there either.
    for (option, line) in [
        ("CONFIG_X86_VSYSCALL_EMULATION", "vsyscall=emulate"),
        (CALLS, "ia32_emulation=1"),
        ("CONFIG_DEBUG_FS", "debugfs=on"),
    ] {
        assert_eq!(with(now, &off(&[option]), line), ["pass"], "{line}");
    }
    // Older kernels do not know the word, unless somebody brought it to them.
    let calls = own(&["CONFIG_IA32_EMULATION=y"]);
    assert_eq!(with(now, &calls, "ia32_emulation=0"), ["pass"]);
    assert_eq!(with("6.1.1", &calls, "ia32_emulation=0"), ["not_answered"]);
    // One that is asked before all others is on no list.
    let first = own(&["CONFIG_SECURITY_LOCKDOWN_LSM_EARLY=y"]);
    assert_eq!(with(now, &first, "lsm=yama,landlock"), ["pass"]);
    let missing = with(now, &[], "lsm=yama,landlock");
    assert_eq!(missing, ["CONFIG_SECURITY_LOCKDOWN_LSM"]);
    // Where nobody kept how it was built, nobody knows whether it listens.
    let unknown = good();
    unknown.file("/boot/vmlinuz", 0o644, make("6.12.1"));
    let unknown = told(unknown, "hardened_usercopy=on lsm=yama nokaslr");
    let rules = unknown.look(None);
    let one = of(&rules, SETTINGS);
    for row in [COPIES, YAMA] {
        assert!(one.unanswered.iter().any(|open| open == row), "{row}");
    }
    let found: Vec<&str> = one.findings.iter().map(|one| &one.what[..]).collect();
    assert_eq!(found, ["CONFIG_RANDOMIZE_BASE", "CONFIG_RANDOMIZE_MEMORY"]);
    // Built without any, and the loader asks for some.
    let none = own(&["CONFIG_LEGACY_PTYS=y", "CONFIG_LEGACY_PTY_COUNT=0"]);
    assert_eq!(with(now, &none, "quiet"), ["pass"]);
    let some = with(now, &none, "pty.legacy_count=16");
    assert_eq!(some, ["CONFIG_LEGACY_PTYS"]);
}

/// What follows from a word is not always what follows from the way it was
/// built.
#[test]
fn a_word_says_what_follows_from_it() {
    let little = told(built_with(&[]), "mitigations=off");
    let rules = little.look(None);
    let one = of(&rules, SETTINGS).findings.iter();
    let one = one.clone().find(|one| one.what == "CONFIG_CPU_MITIGATIONS");
    let why_not = one.unwrap().why.clone();
    assert!(why_not.contains("are switched off"), "{why_not}");
    let little = told(built_with(&[]), "iomem=relaxed");
    let says = why(&little, SETTINGS);
    assert!(says.contains("the registers of devices"), "{says}");
    // An ARM kernel whose place changes at every start does it all the same,
    // where the machine gives it a number to begin with.
    let arm = |line: &str| {
        let little = built_for(crate::elf::AARCH64, "6.12.1", &[], &[]);
        with(&told(little, line), SETTINGS)
    };
    assert_eq!(arm("quiet"), ["pass"]);
    assert_eq!(arm("mitigations=off"), ["not_answered"]);
    let (own, place) = ("CONFIG_UNMAP_KERNEL_AT_EL0", "CONFIG_RANDOMIZE_BASE");
    assert_eq!(arm("mitigations=off nokaslr"), [place, own]);
    assert_eq!(arm("kpti=off"), [own]);
}

/// The checks of the kernel's store of memory do some of it in another way, and
/// one word takes the others away.
#[test]
fn checks_of_the_store_of_memory_count() {
    const FREE: &str = "CONFIG_INIT_ON_FREE_DEFAULT_ON";
    const ALLOC: &str = "CONFIG_INIT_ON_ALLOC_DEFAULT_ON";
    const LISTS: &str = "CONFIG_SLAB_FREELIST_HARDENED";
    let with = |lines: &[&str], line: &str| with(&told(built_with(lines), line), SETTINGS);
    let (lists, merged) = (
        "# CONFIG_SLAB_FREELIST_HARDENED is not set",
        "CONFIG_SLAB_MERGE_DEFAULT=y",
    );
    assert_eq!(with(&[lists], "slub_debug=Z"), [LISTS]);
    assert_eq!(with(&[lists], "slub_debug=F,dentry"), [LISTS]);
    for line in ["slub_debug=FZ", "slub_debug", "slab_debug=f"] {
        assert_eq!(with(&[lists], line), ["pass"], "{line}");
    }
    // Before 6.9 it had only the first of the two names.
    let of = |version: &str, lines: &[&str], line: &str| {
        super::with(&told(built_as(version, lines, &[]), line), SETTINGS)
    };
    assert_eq!(of("6.6.1", &[lists], "slab_debug=F"), [LISTS]);
    assert_eq!(of("6.6.1", &[lists], "slub_debug=F"), ["pass"]);
    assert_eq!(with(&[lists, "CONFIG_SLUB_DEBUG_ON=y"], ""), ["pass"]);
    assert_eq!(
        with(&[merged], "slub_debug=F"),
        ["CONFIG_SLAB_MERGE_DEFAULT"]
    );
    assert_eq!(with(&[merged], "slub_debug=P"), ["pass"]);
    // Whole pages only, whatever else it is told.
    let poison = "CONFIG_PAGE_POISONING=y";
    let both = "page_poison=1 init_on_free=1";
    assert_eq!(with(&[], both), ["pass"]);
    assert_eq!(with(&[poison], both), [ALLOC, FREE]);
    // Before 5.11 the small ones were emptied all the same.
    assert_eq!(of("5.10.1", &[poison], both), ["pass"]);
    let all = "page_poison=1 slub_debug=P";
    let neither = [poison, "# CONFIG_INIT_ON_FREE_DEFAULT_ON is not set"];
    assert_eq!(with(&neither, all), ["pass"]);
    let says = why(
        &told(
            built_with(&[poison, "# CONFIG_INIT_ON_FREE_DEFAULT_ON is not set"]),
            "page_poison=0",
        ),
        SETTINGS,
    );
    assert!(!says.contains("page_poison"), "{says}");
}

/// A kernel starts again at once, soon, late or never.
#[test]
fn how_long_a_stopped_kernel_stands_still_is_said() {
    const ROW: &str = "CONFIG_PANIC_TIMEOUT";
    let set = |value: &str| {
        let little = built_with(&["CONFIG_PANIC_TIMEOUT=0"]);
        let line = format!("kernel.panic = {value}\n");
        little.file("/etc/sysctl.d/x.conf", 0o644, line);
        little
    };
    for value in ["-1", "60"] {
        assert_eq!(with(&set(value), SETTINGS), ["pass"], "{value}");
    }
    let late = [
        set("900"),
        built_with(&["CONFIG_PANIC_TIMEOUT=900"]),
        told(built_with(&[]), "panic=900"),
    ];
    for little in &late {
        assert_eq!(with(little, SETTINGS), [ROW]);
        let says = why(little, SETTINGS);
        assert!(says.contains("longer than ten minutes"), "{says}");
    }
    let never = why(&set("0"), SETTINGS);
    assert!(never.contains("until somebody comes"), "{never}");
    // A file can take back what was built well.
    let little = built_with(&[]);
    assert_eq!(with(&little, SETTINGS), ["pass"]);
    little.file("/etc/sysctl.d/x.conf", 0o644, "kernel.panic = 0\n");
    assert_eq!(with(&little, SETTINGS), [ROW]);
    let says = why(&little, SETTINGS);
    assert!(says.starts_with("`/etc/sysctl.d/x.conf` sets"), "{says}");
}

/// What is a module can be missing, or kept out.
#[test]
fn a_module_that_nobody_can_load_is_not_there() {
    const ROW: &str = "CONFIG_BINFMT_MISC";
    let little = built_with(&["CONFIG_BINFMT_MISC=m"]);
    little
        .file("/usr/bin/kmod", 0o755, linked().bytes())
        .link("/usr/sbin/modprobe", "../bin/kmod");
    assert_eq!(with(&little, SETTINGS), [ROW]);
    let place = "/lib/modules/6.12.1";
    little
        .file(&format!("{place}/kernel/a.ko"), 0o644, "x")
        .file(&format!("{place}/modules.dep"), 0o644, "kernel/a.ko:\n");
    assert_eq!(with(&little, SETTINGS), ["pass"]);
    let own = "kernel/fs/binfmt_misc.ko";
    little
        .file(&format!("{place}/{own}"), 0o644, "x")
        .file(
            &format!("{place}/modules.dep"),
            0o644,
            format!("kernel/a.ko:\n{own}:\n"),
        )
        .file(
            &format!("{place}/modules.alias"),
            0o644,
            "alias fs-binfmt_misc binfmt_misc\n",
        );
    assert_eq!(with(&little, SETTINGS), [ROW]);
    little.file(
        "/etc/modprobe.d/x.conf",
        0o644,
        "install binfmt_misc /bin/false\n",
    );
    assert_eq!(with(&little, SETTINGS), ["pass"]);
}

/// Of what one setting is about nothing is said where that is not there, and
/// what else on the disk sees to it counts.
#[test]
fn one_cause_is_said_once() {
    for lines in [
        &[
            "# CONFIG_PRINTK is not set",
            "# CONFIG_SECURITY_DMESG_RESTRICT is not set",
        ][..],
        &[
            "# CONFIG_STRICT_KERNEL_RWX is not set",
            "CONFIG_XIP_KERNEL=y",
        ],
    ] {
        assert_eq!(with(&built_with(lines), SETTINGS), ["pass"], "{lines:?}");
    }
    let arm = |value: &str| {
        let small = "CONFIG_DEFAULT_MMAP_MIN_ADDR=4096";
        let little = built_for(crate::elf::AARCH64, "6.12.1", &[small], &[]);
        let line = format!("vm.mmap_min_addr = {value}\n");
        little.file("/etc/sysctl.d/x.conf", 0o644, line);
        with(&little, SETTINGS)
    };
    assert_eq!(arm("32768"), ["pass"]);
    assert_eq!(arm("16384"), ["CONFIG_DEFAULT_MMAP_MIN_ADDR"]);
    // Nothing is loaded any more once the system runs.
    let any = built_with(&["# CONFIG_MODULE_SIG is not set"]);
    assert_eq!(with(&any, SETTINGS), ["CONFIG_MODULE_SIG"]);
    any.file(
        "/etc/sysctl.d/x.conf",
        0o644,
        "kernel.modules_disabled = 1\n",
    );
    assert_eq!(with(&any, SETTINGS), ["pass"]);
}

/// The second call for another kernel asks the lockdown only where it looks at
/// signatures.
#[test]
fn a_kernel_that_is_locked_down_can_leave_a_way_open() {
    const KEXEC: &str = "CONFIG_KEXEC";
    let file = "CONFIG_KEXEC_FILE=y";
    let locked = |lines: &[&str]| {
        let lines: Vec<&str> = lines
            .iter()
            .copied()
            .chain(["CONFIG_LOCK_DOWN_KERNEL_FORCE_INTEGRITY=y"])
            .collect();
        built_with(&lines)
    };
    assert_eq!(with(&locked(&[file]), SETTINGS), [KEXEC]);
    assert_eq!(
        with(&locked(&[file, "CONFIG_KEXEC_SIG=y"]), SETTINGS),
        ["pass"]
    );
    let files = locked(&["CONFIG_DEBUG_FS=y"]);
    assert_eq!(with(&files, SETTINGS), ["CONFIG_DEBUG_FS"]);
    let says = why(&files, SETTINGS);
    assert!(says.contains("locked down from the start"), "{says}");
}

/// A kernel that is compressed as a whole, as they are for many processors.
fn silent() -> Vec<u8> {
    vec![1; 70 * 1024]
}

#[test]
fn a_kernel_among_its_modules_is_of_their_version() {
    let little = good();
    let place = "/usr/lib/modules/6.12.1-300.fc45.aarch64";
    little
        .file(&format!("{place}/vmlinuz"), 0o644, silent())
        .file(&format!("{place}/kernel/a.ko.xz"), 0o644, "x")
        .file(&format!("{place}/config"), 0o644, "CONFIG_MODULES=y\n");
    assert_eq!(with(&little, MODULES), ["pass"]);
    let settings = little.look(Some(&declared()));
    let settings = of(&settings, "kernel-settings");
    assert_eq!(settings.outcome, Outcome::Fail);
    assert!(!settings
        .note
        .as_deref()
        .unwrap_or_default()
        .contains("was configured"));
    // Of a configuration that is not there it is said which one is missing.
    little.remove(&format!("{place}/config"));
    assert_eq!(with(&little, "kernel-settings"), ["not_answered"]);
}

/// The only kernel and the only modules: for its configuration that is enough
/// to go by. Whether the two belong together is what nobody sees then.
#[test]
fn the_only_kernel_goes_with_the_only_modules_for_its_configuration() {
    let little = good();
    little
        .file("/boot/vmlinuz-virt", 0o644, silent())
        .file("/lib/modules/6.12.1-0-virt/kernel/a.ko.gz", 0o644, "x")
        .file("/boot/config-6.12.1-0-virt", 0o644, "CONFIG_MODULES=y\n");
    let rules = little.look(Some(&declared()));
    assert_eq!(of(&rules, "kernel-settings").outcome, Outcome::Fail);
    let note = of(&rules, "kernel-settings").note.as_deref();
    assert!(!note.unwrap_or_default().contains("was configured"));
    let modules = of(&rules, MODULES);
    assert_eq!(modules.outcome, Outcome::NotAnswered);
    assert!(modules.note.as_deref().unwrap().contains("6.12.1-0-virt"));
    // Of two nobody knows which.
    little.file("/lib/modules/6.12.2-0-virt/kernel/a.ko.gz", 0o644, "x");
    let rules = little.look(Some(&declared()));
    let settings = of(&rules, "kernel-settings");
    assert!(settings.note.as_deref().unwrap().contains("vmlinuz-virt"));
}

/// The loader reads a partition the system never mounts, and the kernel is there.
#[test]
fn a_kernel_beside_the_system_is_read_with_its_name_in_front() {
    use crate::facts::kernel::Kernels;
    let beside = Little::new();
    beside
        .file("/vmlinuz-6.12.1", 0o644, make("6.12.1"))
        .file("/kernel.img", 0o644, silent())
        .file("/config-6.12.1", 0o644, "CONFIG_MODULES=y\n");
    let system = Little::new();
    system.file("/lib/modules/6.12.1/kernel/a.ko", 0o644, "x");
    let there = Kernels::beside(&beside.tree, "partition 1: ", &[]);
    let both = Kernels::read(&system.tree).and(there);
    let paths: Vec<_> = both
        .kernels
        .iter()
        .map(|one| String::from_utf8_lossy(&one.path))
        .collect();
    assert_eq!(
        paths,
        ["partition 1: /kernel.img", "partition 1: /vmlinuz-6.12.1"]
    );
    assert_eq!(both.kernels[1].version.as_deref(), Some("6.12.1"));
    assert_eq!((both.modules.len(), both.in_use().len()), (1, 1));
}

/// A file that is called like a kernel and has nothing in it is no sign that the
/// system has none: nobody can say then what its kernel is.
#[test]
fn an_empty_kernel_leaves_no_answer() {
    let little = good();
    let of_the_kernel = [
        "kernel-has-its-modules",
        "kernel-settings",
        "kernel-runtime-settings",
    ];
    little.file("/boot/vmlinuz-6.12.1", 0o644, "");
    let rules = little.look(None);
    for id in of_the_kernel {
        let rule = of(&rules, id);
        assert_eq!(rule.outcome, Outcome::NotAnswered, "{id}: {rule:?}");
        let note = rule.note.clone().unwrap_or_default();
        assert!(
            note.contains("`/boot/vmlinuz-6.12.1` is called like a kernel, and is empty"),
            "{id}: {note}"
        );
    }
}

/// How a kernel was built is not all: what a file takes back at every start the
/// rule about the running kernel has, and this one says so.
#[test]
fn what_a_file_takes_back_is_said_beside_what_holds() {
    const ROW: &str = "CONFIG_SECURITY_DMESG_RESTRICT";
    let note = |little: &Little| {
        let rules = little.look(None);
        let rule = of(&rules, SETTINGS);
        assert!(rule.held.iter().any(|row| row == ROW), "{rule:?}");
        rule.note.clone().unwrap_or_default()
    };
    let little = built_with(&[]);
    assert!(!note(&little).contains("takes that back"));
    little.file(
        "/usr/lib/sysctl.d/50-x.conf",
        0o644,
        "kernel.dmesg_restrict = 0\n",
    );
    let says = "a file takes that back at every start: `/usr/lib/sysctl.d/50-x.conf` sets \
                `kernel.dmesg_restrict` to `0` (`CONFIG_SECURITY_DMESG_RESTRICT`). The rule \
                `kernel-runtime-settings` has that.";
    let all = note(&little);
    assert!(all.contains(says), "{all}");
    little.file(
        "/usr/lib/sysctl.d/50-x.conf",
        0o644,
        "kernel.dmesg_restrict = 1\n",
    );
    assert!(!note(&little).contains("takes that back"));
}
