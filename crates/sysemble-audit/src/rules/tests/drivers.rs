//! Drivers that hardly any system needs.

use super::*;

const RULE: &str = "unneeded-drivers-kept-out";
const PLACE: &str = "/lib/modules/6.12.1";

/// By which names the kernel asks for a driver, as `depmod` writes them down.
/// Another driver may have the name and need the first.
const NAMES: &[(&str, &[(&str, &str)])] = &[
    ("cramfs", &[("fs-cramfs", "cramfs")]),
    (
        "dccp",
        &[
            ("net-pf-2-proto-0-type-6", "dccp_ipv4"),
            ("net-pf-2-proto-33-type-6", "dccp_ipv4"),
        ],
    ),
    ("bluetooth", &[("net-pf-31", "bluetooth")]),
    (
        "firewire-core",
        &[("pci:v*d*sv*sd*bc0Csc00i10*", "firewire_ohci")],
    ),
    ("jffs2", &[("fs-jffs2", "jffs2")]),
    ("rds", &[("net-pf-21", "rds")]),
    ("can", &[("net-pf-29", "can")]),
    ("udf", &[("fs-udf", "udf"), ("iso9660", "udf")]),
    (
        "usb-storage",
        &[
            ("usb:v*p*d*dc*dsc*dp*ic08isc06ip50in*", "usb_storage"),
            ("usb:v0411p001Cd0113dc*dsc*dp*ic*isc*ip*in*", "usb_storage"),
        ],
    ),
];

/// A system whose modules are those, with the lists that `depmod` writes.
fn with_modules(names: &[&str]) -> Little {
    let little = good();
    little
        .file("/usr/bin/kmod", 0o755, linked().bytes())
        .link("/usr/sbin/modprobe", "../bin/kmod")
        .file(&format!("{PLACE}/kernel/used.ko.xz"), 0o644, "x")
        .file(
            &format!("{PLACE}/modules.builtin"),
            0o644,
            "kernel/fs/ext4/ext4.ko\n",
        );
    let mut aliases = "# Aliases extracted from modules themselves.\n".to_string();
    let mut needs = "kernel/used.ko.xz:\n".to_string();
    for name in names {
        let driver = format!("kernel/{name}.ko.xz");
        little.file(&format!("{PLACE}/{driver}"), 0o644, "x");
        needs += &format!("{driver}:\n");
        if *name == "can" {
            // One that carries something.
            little.file(&format!("{PLACE}/kernel/can-raw.ko.xz"), 0o644, "x");
        }
        let known = NAMES.iter().find(|(one, _)| one == name);
        let known = known.map_or(&[][..], |(_, names)| names);
        for (alias, leads_to) in known {
            aliases += &format!("alias {alias} {leads_to}\n");
            if *leads_to != name.replace('-', "_") {
                let other = format!("kernel/{leads_to}.ko.xz");
                little.file(&format!("{PLACE}/{other}"), 0o644, "x");
                needs += &format!("{other}: {driver}\n");
            }
        }
    }
    little
        .file(&format!("{PLACE}/modules.alias"), 0o644, aliases)
        .file(&format!("{PLACE}/modules.dep"), 0o644, needs);
    little
}

fn told(little: &Little, says: &str) {
    little.file("/etc/modprobe.d/x.conf", 0o644, says);
}

fn answer(little: &Little) -> RuleResult {
    let rules = little.look(Some(&declared()));
    of(&rules, RULE).clone()
}

#[test]
fn a_driver_nobody_needs_is_not_loaded_on_demand() {
    // No kernel and no modules, no drivers.
    assert_eq!(with(&good(), RULE), ["not_applicable"]);
    assert_eq!(with(&with_modules(&[]), RULE), ["pass"]);
    let little = with_modules(&["dccp", "cramfs", "usb-storage", "rds"]);
    assert_eq!(
        with(&little, RULE),
        ["dccp", "rds", "cramfs", "usb-storage"]
    );
    told(
        &little,
        "# dccp\nblacklist usb_storage # any spelling\ninstall cramfs /bin/true\n\
         alias net-pf-21 off\noptions dccp x=1\ninstall dccp \\\n  /bin/false\n",
    );
    let answer = answer(&little);
    assert_eq!((answer.outcome, answer.held.len()), (Outcome::Pass, 16));
}

#[test]
fn of_lists_of_one_name_the_first_counts_for_drivers_too() {
    let little = with_modules(&["can"]);
    little.file("/usr/lib/modprobe.d/a.conf", 0o644, "blacklist can\n");
    assert_eq!(with(&little, RULE), ["pass"]);
    little.link("/etc/modprobe.d/a.conf", "/dev/null");
    assert_eq!(with(&little, RULE), ["can"]);
    // What something else than `false` does nobody knows.
    little.file(
        "/etc/modprobe.d/b.conf",
        0o644,
        "install can /usr/bin/tool can\n",
    );
    let answer = answer(&little);
    assert_eq!(answer.outcome, Outcome::NotAnswered);
    assert!(answer.note.unwrap().contains("/usr/bin/tool"));
}

#[test]
fn what_is_built_into_the_kernel_cannot_be_kept_out() {
    let little = with_modules(&[]);
    little.file(
        &format!("{PLACE}/modules.builtin"),
        0o644,
        "kernel/net/sctp/sctp.ko\nkernel/drivers/firewire/firewire-core.ko\n",
    );
    little.file("/etc/modprobe.d/x.conf", 0o644, "blacklist sctp\n");
    assert_eq!(with(&little, RULE), ["sctp", "firewire-core"]);
    // Only the configuration says it, and only of what it speaks of.
    let little = good();
    little
        .file("/boot/vmlinuz-6.12.1", 0o644, vec![1; 70 * 1024])
        .file(
            "/boot/config-6.12.1",
            0o644,
            "CONFIG_MODULES=y\nCONFIG_ATM=y\nCONFIG_CAN=m\n",
        );
    assert_eq!(with(&little, RULE), ["atm"]);
    little.remove("/boot/config-6.12.1");
    assert_eq!(with(&little, RULE), ["not_answered"]);
}

/// A flash chip holds such a file system, and then the system needs it.
#[test]
fn a_file_system_the_system_mounts_is_needed() {
    let little = with_modules(&["jffs2", "udf"]);
    assert_eq!(with(&little, RULE), ["jffs2", "udf"]);
    little.file("/etc/fstab", 0o644, "/dev/mtdblock3 /data jffs2 rw 0 0\n");
    assert_eq!(with(&little, RULE), ["udf"]);
    let answer = answer(&little);
    assert_eq!(answer.held.len(), 14);
    let says = "Left out, because the system mounts it: `jffs2`.";
    assert!(answer.note.unwrap_or_default().contains(says));
}

/// A script mounts something where only the running system knows. That can make
/// one of these drivers needed; it lets none in that is not there.
#[test]
fn a_mount_nobody_can_place_takes_no_answer_from_the_drivers() {
    let little = with_modules(&["udf"]);
    little.link("/bin/mount", "busybox").file(
        "/etc/init.d/rcS",
        0o755,
        "#!/bin/sh\nmount /dev/vdb1 \"$1\"\n",
    );
    let limits = little.limits().join("\n");
    assert!(limits.contains("only known once it runs"), "{limits}");
    let answer = answer(&little);
    let what: Vec<&str> = answer.findings.iter().map(|one| &one.what[..]).collect();
    assert_eq!(what, ["udf"]);
    assert!(answer.unanswered.is_empty(), "{:?}", answer.unanswered);
}

/// Some distributions take the names out of drivers that hardly anybody needs:
/// the driver is there, and no program makes the kernel load it.
#[test]
fn a_driver_no_name_leads_to_is_not_loaded_when_a_program_asks() {
    let little = with_modules(&["rds", "can"]);
    assert_eq!(with(&little, RULE), ["can", "rds"]);
    let first = &answer(&little).findings[0];
    assert!(first.why.contains("`net-pf-29`"), "{}", first.why);
    let list = format!("{PLACE}/modules.alias");
    little.file(&list, 0o644, "alias net-pf-29 can\nalias net-pf-210 rds\n");
    assert_eq!(with(&little, RULE), ["can"]);
    // What the system is told itself counts before the list.
    told(&little, "alias net-pf-21 rds\nalias net_pf_2? off\n");
    assert_eq!(with(&little, RULE), ["rds"]);
}

/// The part for CAN that is inside the kernel gives a program nothing without
/// one of the drivers that carry something.
#[test]
fn a_kind_of_network_on_which_nothing_can_be_carried_is_of_no_use() {
    let little = with_modules(&["can"]);
    assert_eq!(with(&little, RULE), ["can"]);
    little.remove(&format!("{PLACE}/kernel/can-raw.ko.xz"));
    assert_eq!(with(&little, RULE), ["pass"]);
    let list = format!("{PLACE}/modules.builtin");
    little.file(&list, 0o644, "kernel/net/can/can.ko\n");
    assert_eq!(with(&little, RULE), ["pass"]);
    little.file(
        &list,
        0o644,
        "kernel/net/can/can.ko\nkernel/net/can/can-isotp.ko\n",
    );
    assert_eq!(with(&little, RULE), ["can"]);
}

/// `blacklist` keeps out what a name leads to, and nothing that another driver
/// needs.
#[test]
fn a_driver_another_one_needs_comes_in_with_it() {
    let little = with_modules(&["dccp"]);
    told(&little, "blacklist dccp\n");
    let found = answer(&little);
    assert_eq!(found.findings.len(), 1);
    let why = &found.findings[0].why;
    assert!(why.contains("`dccp_ipv4`"), "{why}");
    assert!(why.contains("`blacklist dccp`"), "{why}");
    for enough in [
        "blacklist dccp\nblacklist dccp-ipv4\n",
        "install dccp /bin/false\n",
        "install dccp_ipv4 /bin/true\n",
        "alias net-pf-2-proto-0-type-6 off\nalias net-pf-2-proto-33-type-6 off\n",
        "alias net-pf-2-proto-* off\n",
    ] {
        told(&little, enough);
        assert_eq!(with(&little, RULE), ["pass"], "{enough}");
    }
    told(&little, "alias net-pf-2-proto-33-type-6 off\n");
    assert_eq!(with(&little, RULE), ["dccp"]);
    // Disks that speak a newer language bring the older driver in.
    let little = with_modules(&["usb-storage"]);
    told(&little, "blacklist usb-storage\n");
    assert_eq!(with(&little, RULE), ["pass"]);
    let driver = "kernel/usb-storage.ko.xz";
    little
        .file(&format!("{PLACE}/kernel/uas.ko.xz"), 0o644, "x")
        .file(
            &format!("{PLACE}/modules.dep"),
            0o644,
            format!("kernel/uas.ko.xz: {driver}\n{driver}:\n"),
        )
        .file(
            &format!("{PLACE}/modules.alias"),
            0o644,
            "alias usb:v*p*d*dc*dsc*dp*ic08isc06ip50in* usb_storage\n\
             alias usb:v*p*d*dc*dsc*dp*ic08isc06ip62in* uas\n",
        );
    let found = answer(&little);
    let why = &found.findings[0].why;
    assert!(why.contains("`uas`"), "{why}");
    told(&little, "blacklist usb-storage\nblacklist uas\n");
    assert_eq!(with(&little, RULE), ["pass"]);
}

/// `softdep a pre: b post: c`: whoever loads the first one loads the others.
#[test]
fn a_driver_that_is_loaded_together_with_another_one_comes_in_with_it() {
    let bare = |says: &str| {
        let little = with_modules(&["rds"]);
        let needs = "kernel/rds.ko.xz:\nkernel/loop.ko.xz:\nkernel/more.ko.xz: kernel/loop.ko.xz\n";
        little
            .file(&format!("{PLACE}/modules.alias"), 0o644, "# none\n")
            .file(&format!("{PLACE}/kernel/loop.ko.xz"), 0o644, "x")
            .file(&format!("{PLACE}/kernel/more.ko.xz"), 0o644, "x")
            .file(&format!("{PLACE}/modules.dep"), 0o644, needs)
            .file("/etc/modules", 0o644, "loop\n");
        told(&little, says);
        little
    };
    for (says, wanted) in [
        ("softdep loop pre: rds\n", "rds"),
        ("softdep loop pre: more post: a rds b\n", "rds"),
        ("softdep lo?p post: rds\n", "rds"),
        // Nothing else of these lines loads anything.
        ("softdep loop rds\n", "pass"),
        ("softdep rds post: loop\n", "pass"),
        ("weakdep loop rds\n", "pass"),
        // Of several about one driver the first counts.
        ("softdep loop pre: more\nsoftdep loop pre: rds\n", "pass"),
        // `blacklist` keeps out what nobody names.
        ("softdep loop pre: rds\nblacklist rds\n", "rds"),
        ("softdep loop pre: rds\nblacklist loop\n", "pass"),
        ("softdep loop pre: rds\ninstall rds /bin/false\n", "pass"),
    ] {
        assert_eq!(with(&bare(says), RULE), [wanted], "{says}");
    }
    let found = why(&bare("softdep loop pre: rds\n"), RULE);
    assert!(found.contains("`loop`, which brings it along"), "{found}");
    // What needs the one that is loaded with it brings both, and the kernel's
    // own list counts like the others, by its name.
    let little = bare("");
    let list = format!("{PLACE}/modules.softdep");
    little
        .file("/etc/modules", 0o644, "more\n")
        .file(&list, 0o644, "# x\nsoftdep loop pre: rds\n");
    assert!(why(&little, RULE).contains("`more`"));
    little.file("/etc/modprobe.d/a.conf", 0o644, "softdep loop pre: other\n");
    assert_eq!(with(&little, RULE), ["pass"]);
    // Small programs do not know the line.
    let little = bare("softdep loop pre: rds\n");
    little
        .remove("/usr/sbin/modprobe")
        .remove("/usr/bin/kmod")
        .link("/usr/sbin/modprobe", "/bin/busybox");
    assert_eq!(with(&little, RULE), ["pass"]);
}

/// A rule of udev can load a driver when any device comes.
#[test]
fn a_driver_that_a_rule_about_devices_asks_for_is_loaded() {
    const PLACE_OF_RULES: &str = "/etc/udev/rules.d/90-x.rules";
    let bare = |rule: &str| {
        let little = with_modules(&["rds"]);
        little
            .file(&format!("{PLACE}/modules.alias"), 0o644, "# none\n")
            .file("/usr/bin/udevadm", 0o755, linked().bytes())
            .file(
                PLACE_OF_RULES,
                0o644,
                format!("# x\nACTION==\"add\", {rule}\n"),
            );
        little
    };
    for (rule, wanted) in [
        ("RUN{builtin}+=\"kmod load rds\"", "rds"),
        ("RUN{builtin}=\"kmod load loop rds\"", "rds"),
        (
            "SUBSYSTEM==\"usb\", \\\n  RUN{builtin} += \"kmod load rds\"",
            "rds",
        ),
        ("RUN{builtin}+=\"kmod load\"", "pass"),
        ("RUN{builtin}+=\"kmod load $env{MODALIAS}\"", "pass"),
        ("RUN{builtin}+=\"net_id rds\"", "pass"),
    ] {
        assert_eq!(with(&bare(rule), RULE), [wanted], "{rule}");
    }
    let rule = "RUN{builtin}+=\"kmod load rds\"";
    assert!(why(&bare(rule), RULE).contains(PLACE_OF_RULES));
    // It leaves alone what is to be left alone, and nobody else reads the rule.
    let little = bare(rule);
    told(&little, "blacklist rds\n");
    assert_eq!(with(&little, RULE), ["pass"]);
    let little = bare(rule);
    little.remove("/usr/bin/udevadm");
    assert_eq!(with(&little, RULE), ["pass"]);
    // `modprobe` takes it by its name.
    let little = bare("RUN+=\"/usr/sbin/modprobe rds\"");
    little.file("/usr/lib/systemd/systemd-udevd", 0o755, linked().bytes());
    little.file(
        "/etc/init.d/rcS",
        0o755,
        "#!/bin/sh\n/usr/lib/systemd/systemd-udevd -d\n",
    );
    told(&little, "blacklist rds\n");
    assert_eq!(with(&little, RULE), ["rds"]);
}

/// Small systems have no lists: whoever loads a driver there reads it out of
/// the drivers themselves.
#[test]
fn without_a_list_the_drivers_say_what_they_are_asked_for_by() {
    let little = with_modules(&["used"]);
    little.remove(&format!("{PLACE}/modules.alias"));
    little.remove(&format!("{PLACE}/modules.dep"));
    let put = |name: &str, says: &str| {
        let module = format!("{PLACE}/kernel/{name}.ko");
        little.file(&module, 0o644, format!("\x7fELF..\0{says}\0..."));
    };
    put("rds", "license=GPL\0depends=\0name=rds");
    put("dccp", "description=DCCP\0name=dccp");
    assert_eq!(with(&little, RULE), ["pass"]);
    put("rds", "alias=net-pf-21\0name=rds");
    put(
        "dccp_ipv4",
        "alias=net-pf-2-proto-33-type-6\0depends=dccp\0",
    );
    assert_eq!(with(&little, RULE), ["dccp", "rds"]);
    // Nobody unpacks them here.
    little.remove(&format!("{PLACE}/kernel/rds.ko"));
    little.file(&format!("{PLACE}/kernel/rds.ko.xz"), 0o644, "x");
    told(&little, "install dccp /bin/false\n");
    let found = answer(&little);
    assert_eq!(found.outcome, Outcome::NotAnswered);
    assert_eq!(found.unanswered, ["rds"]);
    let note = found.note.unwrap();
    assert!(note.contains("modules.alias"), "{note}");
    // Refused by its own name it stays out, whatever it is asked for by.
    told(&little, "install dccp /bin/false\ninstall rds /bin/false\n");
    assert_eq!(with(&little, RULE), ["pass"]);
}

/// The kernel starts a program when somebody asks it for a driver. Without that
/// one it has none loaded; what is plugged in others see to.
#[test]
fn a_kernel_that_can_start_nothing_loads_nothing_when_a_program_asks() {
    let all = ["can", "udf", "bluetooth", "usb-storage"];
    let found = ["can", "bluetooth", "udf", "usb-storage"];
    let little = with_modules(&all);
    assert_eq!(with(&little, RULE), found);
    let set = |says: &str| little.file("/etc/sysctl.d/x.conf", 0o644, says);
    set("kernel.modprobe = /usr/sbin/modprobe\n");
    assert_eq!(with(&little, RULE), found);
    for nothing in ["/bin/false", "", "/sbin/not-there"] {
        set(&format!("kernel.modprobe = {nothing}\n"));
        assert_eq!(with(&little, RULE), ["usb-storage"], "{nothing}");
    }
    // What another program does nobody knows.
    set("kernel.modprobe = /usr/bin/tool\n");
    let rule = answer(&little);
    assert_eq!(rule.unanswered, ["can", "bluetooth", "udf"]);
    assert_eq!(rule.findings.len(), 1);
    // From then on the kernel takes no driver from anybody. What was plugged in
    // before the system started may have got its own.
    set("kernel.modules_disabled = 1\n");
    let rule = answer(&little);
    assert_eq!(rule.unanswered, ["usb-storage"]);
    assert!(rule.findings.is_empty(), "{:?}", rule.findings);
    let note = rule.note.unwrap();
    assert!(
        note.contains("whether `usb_storage` was loaded before"),
        "{note}"
    );
    told(&little, "blacklist usb-storage\n");
    assert_eq!(with(&little, RULE), ["pass"]);
    told(&little, "");
    little.remove("/etc/sysctl.d/x.conf");
    little.remove("/usr/sbin/modprobe");
    assert_eq!(with(&little, RULE), ["usb-storage"]);
}

/// The kernel's own line keeps drivers out as well.
#[test]
fn the_kernels_line_keeps_drivers_out() {
    let little = with_modules(&["can", "dccp"]);
    let line = |says: &str| {
        let entry = format!("title x\nlinux /vmlinuz\noptions root=/dev/sda1 {says}\n");
        little.file("/boot/loader/entries/a.conf", 0o644, entry);
    };
    line("quiet");
    assert_eq!(with(&little, RULE), ["can", "dccp"]);
    // This one the kernel reads: nobody can load them.
    line("module_blacklist=can,dccp");
    assert_eq!(with(&little, RULE), ["pass"]);
    // And this one `modprobe`, as if it stood in one of its files.
    line("modprobe.blacklist=can,dccp");
    assert_eq!(with(&little, RULE), ["dccp"]);
}

/// Before 3.9 the kernel asked for a file system by its bare name.
#[test]
fn old_kernels_ask_for_a_file_system_by_the_name_of_the_driver() {
    let place = "/lib/modules/3.4.11";
    let little = good();
    little
        .file("/usr/bin/kmod", 0o755, linked().bytes())
        .link("/usr/sbin/modprobe", "../bin/kmod")
        .file(&format!("{place}/kernel/udf.ko"), 0o644, "x")
        .file(&format!("{place}/modules.builtin"), 0o644, "")
        .file(&format!("{place}/modules.alias"), 0o644, "# none\n")
        .file(&format!("{place}/modules.dep"), 0o644, "kernel/udf.ko:\n");
    assert_eq!(with(&little, RULE), ["udf"]);
    // `blacklist` is only for what a name leads to.
    told(&little, "blacklist udf\n");
    assert_eq!(with(&little, RULE), ["udf"]);
    told(&little, "install udf /bin/true\n");
    assert_eq!(with(&little, RULE), ["pass"]);
}

/// Not all programs that load drivers read the same, and not the same files.
#[test]
fn what_keeps_a_driver_out_goes_by_the_program_that_loads_it() {
    let little = with_modules(&["can", "usb-storage"]);
    let both = ["can", "usb-storage"];
    let refused = "install can /bin/false\ninstall usb-storage /bin/false\n";
    told(&little, refused);
    assert_eq!(with(&little, RULE), ["pass"]);
    // Of two commands the first counts, and a name can have one as well.
    told(
        &little,
        "install can /usr/bin/tool\ninstall can /bin/false\n",
    );
    assert_eq!(answer(&little).unanswered, ["can"]);
    told(
        &little,
        "install net-pf-29 /bin/true\nblacklist usb-storage\n",
    );
    assert_eq!(with(&little, RULE), ["pass"]);

    // busybox passes over such a line, and reads only what is in `/etc`.
    told(&little, refused);
    little.link("/usr/sbin/modprobe", "/bin/busybox");
    assert_eq!(with(&little, RULE), both);
    let why = &answer(&little).findings[0].why;
    assert!(
        why.contains("`install`") && why.contains("`busybox`"),
        "{why}"
    );
    let left_alone = "blacklist can\nblacklist usb-storage\n";
    told(&little, left_alone);
    assert_eq!(with(&little, RULE), ["pass"]);
    told(&little, "");
    little.file("/usr/lib/modprobe.d/y.conf", 0o644, left_alone);
    assert_eq!(with(&little, RULE), both);
    // What is plugged in udev sees to where there is one, and reads all.
    little.file("/usr/bin/udevadm", 0o755, linked().bytes());
    assert_eq!(with(&little, RULE), ["can"]);

    // kmod does not read the oldest of the files any more, and the one of
    // OpenWrt reads another one.
    let little = with_modules(&["can"]);
    little.file("/etc/modprobe.conf", 0o644, left_alone);
    assert_eq!(with(&little, RULE), ["can"]);
    little.link("/usr/sbin/modprobe", "/bin/busybox");
    assert_eq!(with(&little, RULE), ["pass"]);
    little
        .file("/sbin/kmodloader", 0o755, linked().bytes())
        .link("/usr/sbin/modprobe", "/sbin/kmodloader");
    assert_eq!(with(&little, RULE), ["can"]);
    little.file("/etc/modules.conf", 0o644, left_alone);
    assert_eq!(with(&little, RULE), ["pass"]);
}

/// A disk can have lists that no system writes.
#[test]
fn lists_without_an_end_are_read_in_part() {
    let little = with_modules(&["can"]);
    let (long, others) = ("x".repeat(1 << 20), "b.ko ".repeat(1 << 18));
    let needs = format!("kernel/{long}.ko: {others}\nkernel/can.ko.xz:\n");
    little.file(&format!("{PLACE}/modules.dep"), 0o644, needs);
    assert_eq!(with(&little, RULE), ["can"]);
    told(&little, &"alias net-pf-29 off\n".repeat(20_000));
    let found = answer(&little);
    assert_eq!(found.outcome, Outcome::NotAnswered);
    assert!(found.note.unwrap().contains("more in it than is read"));
    told(&little, "");
    for number in 0..120 {
        let module = format!("/lib/modules/7.{number}.0/kernel/x.ko");
        little.file(&module, 0o644, "x");
    }
    let note = answer(&little).note.unwrap();
    assert!(note.contains("more kernels than"), "{note}");
}

/// What the start itself loads is there before anybody asks.
#[test]
fn a_driver_that_every_start_loads_needs_nobody_to_ask_for_it() {
    let bare = || {
        let little = with_modules(&["rds"]);
        little.file(&format!("{PLACE}/modules.alias"), 0o644, "# none\n");
        little
    };
    let little = bare();
    assert_eq!(with(&little, RULE), ["pass"]);
    let script = "#!/bin/sh\nmodprobe -q rds x=1\n";
    let lists = [
        ("/etc/modules-load.d/net.conf", "# ours\nrds\n"),
        ("/usr/lib/modules-load.d/net.conf", "; ours\n rds\n"),
        ("/etc/modules", "loop\nrds\n"),
        ("/etc/modules.d/30-rds", "rds x=1\n"),
        ("/etc/init.d/rcS", script),
        ("/etc/init.d/rcS", "#!/bin/sh\nmodprobe -qa loop rds\n"),
        (
            "/etc/init.d/rcS",
            "#!/bin/sh\ninsmod /lib/modules/6.12.1/kernel/rds.ko\n",
        ),
    ];
    for (list, says) in lists {
        let little = bare();
        little.file(list, 0o755, says);
        let found = answer(&little).findings;
        assert_eq!(found.len(), 1, "{list}: {says}");
        assert!(
            found[0].why.contains(&format!("`{list}`")),
            "{}",
            found[0].why
        );
        // Nobody loads anything later on, and this one is there already.
        little.file("/etc/sysctl.d/x.conf", 0o644, "kernel.modules_disabled=1\n");
        assert_eq!(with(&little, RULE), ["rds"], "{list}: {says}");
    }
    let little = bare();
    little.file(
        "/etc/init.d/rcS",
        0o755,
        "#!/bin/sh\nmodprobe -r rds\nmodprobe loop rds\n",
    );
    assert_eq!(with(&little, RULE), ["pass"]);
    // What is to be left alone is, unless it is called by its name.
    let little = bare();
    told(&little, "blacklist rds\n");
    little.file("/etc/modules-load.d/net.conf", 0o644, "rds\n");
    assert_eq!(with(&little, RULE), ["pass"]);
    little.file("/etc/init.d/rcS", 0o755, "#!/bin/sh\nmodprobe -b rds\n");
    assert_eq!(with(&little, RULE), ["pass"]);
    little.file("/etc/init.d/rcS", 0o755, script);
    assert_eq!(with(&little, RULE), ["rds"]);
    told(&little, "install rds /bin/false\n");
    assert_eq!(with(&little, RULE), ["pass"]);
    // Another one that needs it brings it in.
    let little = with_modules(&["dccp"]);
    little
        .file(&format!("{PLACE}/modules.alias"), 0o644, "# none\n")
        .file("/etc/modules", 0o644, "dccp_ipv4\n");
    assert!(why(&little, RULE).contains("`dccp_ipv4`"));
    // The kernel's line has a word for it, too.
    let little = bare();
    let line = "root=/dev/sda2 modules_load=loop,rds\n";
    little.file("/boot/cmdline.txt", 0o644, line);
    assert_eq!(with(&little, RULE), ["rds"]);
    // Alpine's memory disk goes by another one, and by no `blacklist`.
    let little = bare();
    told(&little, "blacklist rds\n");
    let line = "root=/dev/sda2 modules=loop,rds\n";
    little.file("/boot/cmdline.txt", 0o644, line);
    assert_eq!(with(&little, RULE), ["pass"]);
    little.file("/sbin/mkinitfs", 0o755, "#!/bin/sh\n");
    assert_eq!(with(&little, RULE), ["rds"]);
    assert!(why(&little, RULE).contains("at every start, for `/boot/cmdline.txt` says so"));
}

/// A script that goes through a list loads what stands in that, and one that
/// asks somebody else loads what only the running system knows.
#[test]
fn a_driver_from_a_list_of_a_script_is_loaded_too() {
    let with_a_script = |script: &str| {
        let little = with_modules(&["rds"]);
        little
            .file(&format!("{PLACE}/modules.alias"), 0o644, "# none\n")
            .file("/etc/init.d/rcS", 0o755, format!("#!/bin/sh\n{script}\n"))
            .file(
                "/etc/ours/list",
                0o644,
                "# ours\nloop max_loop=9\nrds x=1\n",
            )
            .file("/etc/ours/names", 0o644, "loop\nrds\n")
            .tools();
        little
    };
    for script in [
        "while read name more; do modprobe \"$name\" $more; done < /etc/ours/list",
        "while read -r line; do modprobe $line; done </etc/ours/list",
        "grep -v '^#' /etc/ours/list | while read name more; do modprobe $name; done",
        "for name in $(cat /etc/ours/names); do modprobe -q $name; done",
        "cat /etc/ours/names | xargs modprobe -a",
        "modprobe -a $(cat /etc/ours/names)",
        "insmod /lib/modules/$(uname -r)/kernel/rds.ko",
        "bring() { modprobe $1; }\nbring rds",
    ] {
        assert_eq!(with(&with_a_script(script), RULE), ["rds"], "{script}");
    }
    for script in [
        "while read name more; do echo $name; done < /etc/ours/list",
        "bring() { modprobe rds; }\necho bring",
        "for name in $(cat /etc/ours/names); do modprobe -r $name; done",
    ] {
        assert_eq!(with(&with_a_script(script), RULE), ["pass"], "{script}");
    }
    for script in [
        "for name in $(own-tool); do modprobe $name; done",
        "own-tool | while read name; do modprobe $name; done",
        "modprobe $(cat /run/driver)",
    ] {
        let little = with_a_script(script);
        assert_eq!(with(&little, RULE), ["not_answered"], "{script}");
        let note = answer(&little).note.unwrap_or_default();
        let says = "loads a driver whose name is not known here: `modprobe $";
        assert!(note.contains(says), "{script}: {note}");
    }
    // That list is read by itself.
    let little = with_a_script("while read name; do modprobe $name; done < /etc/modules");
    little.file("/etc/modules", 0o644, "loop\n");
    assert_eq!(with(&little, RULE), ["pass"]);
}

/// The words the boot loader gives to the kernel.
fn line(little: &Little, says: &str) {
    let entry = format!("title x\nlinux /vmlinuz\noptions root=/dev/sda1 {says}\n");
    little.file("/boot/loader/entries/a.conf", 0o644, entry);
}

/// With one of these the kernel takes no driver from anybody, not even at the
/// start. What is a part of it stays.
#[test]
fn a_kernel_that_takes_no_modules_has_only_what_is_inside() {
    let little = with_modules(&["can", "usb-storage"]);
    little.file("/etc/modules", 0o644, "can\n");
    for (words, wanted) in [
        ("quiet", &["can", "usb-storage"][..]),
        ("nomodule", &["pass"]),
        ("nomodule=1", &["pass"]),
        ("sysctl.kernel.modules_disabled=1", &["pass"]),
        ("nomodule nomodule=n", &["can", "usb-storage"]),
        ("-- nomodule", &["can", "usb-storage"]),
    ] {
        line(&little, words);
        assert_eq!(with(&little, RULE), wanted, "{words}");
    }
    let list = format!("{PLACE}/modules.builtin");
    little.file(&list, 0o644, "kernel/net/sctp/sctp.ko\n");
    line(&little, "nomodule");
    assert_eq!(with(&little, RULE), ["sctp"]);
}

/// What is plugged in at FireWire gets at the memory by way of the driver for
/// disks, or where a setting lets everything.
#[test]
fn without_the_driver_for_disks_nothing_reads_the_memory_past_the_processor() {
    const REACHES: &str = "can read and write the memory";
    let little = with_modules(&["firewire-core"]);
    let reaches = |little: &Little| {
        let why = why(little, RULE);
        assert_ne!(why.contains(REACHES), why.contains("Few people use it"));
        why.contains(REACHES)
    };
    assert!(!reaches(&little));
    for (says, does) in [
        ("options firewire-ohci remote_dma=1\n", true),
        ("options firewire_ohci debug=1 remote_dma\n", true),
        ("options firewire-ohci remote_dma=0\n", false),
        ("options firewire-core remote_dma=1\n", false),
    ] {
        told(&little, says);
        assert_eq!(reaches(&little), does, "{says}");
    }
    told(&little, "");
    line(&little, "firewire-ohci.remote_dma=Y");
    assert!(reaches(&little));
    line(&little, "quiet");

    let (core, ohci, sbp2) = (
        "kernel/firewire-core.ko.xz",
        "kernel/firewire_ohci.ko.xz",
        "kernel/firewire-sbp2.ko.xz",
    );
    little
        .file(&format!("{PLACE}/{sbp2}"), 0o644, "x")
        .file(
            &format!("{PLACE}/modules.dep"),
            0o644,
            format!("{core}:\n{ohci}: {core}\n{sbp2}: {core}\n"),
        )
        .file(
            &format!("{PLACE}/modules.alias"),
            0o644,
            "alias pci:v*d*sv*sd*bc0Csc00i10* firewire_ohci\n\
             alias ieee1394:ven*mo*sp0000609Ever00010483* firewire_sbp2\n",
        );
    assert!(reaches(&little));
    told(&little, "blacklist firewire-sbp2\n");
    assert!(!reaches(&little));
    let list = format!("{PLACE}/modules.builtin");
    little.file(&list, 0o644, "kernel/a/firewire-core.ko\n");
    assert!(!reaches(&little));
    let both = "kernel/a/firewire-core.ko\nkernel/a/firewire-sbp2.ko\n";
    little.file(&list, 0o644, both);
    assert!(reaches(&little));
}

/// Where something has to let a device before it can be used, a stick that is
/// plugged in is of no use by itself.
#[test]
fn a_disk_on_usb_that_waits_for_leave_is_no_answer() {
    let fared = |little: &Little| {
        let rule = answer(little);
        match (rule.findings.is_empty(), &rule.unanswered[..]) {
            (true, [one]) if one == "usb-storage" => "unanswered",
            (false, []) => "fails",
            _ => panic!("{rule:?}"),
        }
    };
    let little = with_modules(&["usb-storage"]);
    for (words, comes) in [
        ("quiet", "fails"),
        ("usbcore.authorized_default=0", "unanswered"),
        ("usbcore.authorized_default=2", "unanswered"),
        ("usbcore.authorized_default=1", "fails"),
    ] {
        line(&little, words);
        assert_eq!(fared(&little), comes, "{words}");
    }
    // The kernel can be built that way, and a word on its line comes later.
    let built = |mode: &str| {
        let says = format!("CONFIG_MODULES=y\nCONFIG_USB_DEFAULT_AUTHORIZATION_MODE={mode}\n");
        little.file("/lib/modules/6.12.1/config", 0o644, says);
    };
    built("0");
    assert_eq!(fared(&little), "fails");
    line(&little, "quiet");
    assert_eq!(fared(&little), "unanswered");
    built("1");
    assert_eq!(fared(&little), "fails");

    let little = with_modules(&["usb-storage"]);
    little
        .file("/usr/sbin/usbguard-daemon", 0o755, linked().bytes())
        .file("/etc/usbguard/rules.conf", 0o600, "allow id 1d6b:0002\n");
    assert_eq!(fared(&little), "fails");
    let script = "#!/bin/sh\n/usr/sbin/usbguard-daemon -f\n";
    little.file("/etc/init.d/rcS", 0o755, script);
    assert_eq!(fared(&little), "unanswered");
    let note = answer(&little).note.unwrap();
    assert!(note.contains("`usbguard-daemon`"), "{note}");
    little.file("/etc/usbguard/rules.conf", 0o600, "allow\n");
    assert_eq!(fared(&little), "fails");
    // Kept out it is, whoever says what may be used.
    little.file("/etc/usbguard/rules.conf", 0o600, "");
    told(&little, "blacklist usb-storage\n");
    assert_eq!(with(&little, RULE), ["pass"]);
}

/// The root need not stand in the fstab: the kernel's line says of which kind it
/// is, and OpenWrt lays its own changes over one in flash memory.
#[test]
fn a_file_system_of_the_root_is_needed_as_well() {
    let little = with_modules(&["cramfs", "jffs2"]);
    line(&little, "rootfstype=cramfs");
    assert_eq!(with(&little, RULE), ["jffs2"]);
    line(&little, "rootfstype=squashfs,jffs2");
    assert_eq!(with(&little, RULE), ["cramfs"]);

    let little = with_modules(&["jffs2"]);
    little
        .file("/sbin/procd", 0o755, linked().bytes())
        .link("/sbin/init", "procd");
    assert_eq!(with(&little, RULE), ["jffs2"]);
    little.file("/sbin/mount_root", 0o755, linked().bytes());
    let one = answer(&little);
    assert_eq!(one.unanswered, ["jffs2"]);
    assert!(one.note.unwrap().contains("`/sbin/mount_root`"));
    // What lies on a partition of a disk is not in flash memory.
    let partition = crate::report::Partition {
        number: 1,
        bytes: 1 << 30,
        filesystem: Some("squashfs".to_string()),
        label: None,
        mounted_at: Some("/".to_string()),
    };
    let rules = little.look_with(None, &[partition], &[]);
    let rows = of(&rules, RULE).findings.iter();
    let rows: Vec<&str> = rows.filter_map(|one| one.row.as_deref()).collect();
    assert_eq!(rows, ["jffs2"]);
}
