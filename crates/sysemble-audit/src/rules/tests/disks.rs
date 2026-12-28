use super::*;
use crate::look::PartitionId;
use crate::report::Partition;

const FSTAB: &str = "fstab-points-at-this-disk";

fn partition(number: u32) -> Partition {
    Partition {
        number,
        bytes: 1,
        filesystem: None,
        label: None,
        mounted_at: None,
    }
}

fn fstab_of(little: &Little, line: &str) -> RuleResult {
    fstab_on(little, line, None)
}

/// With this on the second partition, whose names are known.
fn fstab_on(little: &Little, line: &str, filesystem: Option<&str>) -> RuleResult {
    little.file("/etc/fstab", 0o644, format!("# x\n{line}\n"));
    let ids = [PartitionId {
        number: 2,
        uuid: Some("ABCD-1234".to_string()),
        label: Some("data".to_string()),
        partuuid: Some("0a".to_string()),
        partlabel: Some("Data".to_string()),
    }];
    let second = Partition {
        filesystem: filesystem.map(str::to_string),
        ..partition(2)
    };
    let rules = little.look_with(None, &[partition(1), second], &ids);
    of(&rules, FSTAB).clone()
}

/// What is missing by it, or the outcome when nothing is.
fn fstab(little: &Little, line: &str) -> Vec<String> {
    let rule = fstab_of(little, line);
    match rule.outcome {
        Outcome::Fail => rule.findings.iter().map(|f| f.what.clone()).collect(),
        other => vec![other.as_str().to_string()],
    }
}

#[test]
fn what_is_mounted_at_boot_is_there() {
    let little = good();
    little.dir("/data", 0o755).file("/etc/inittab", 0o644, "");
    for line in [
        "UUID=ABCD-1234 /data vfat defaults 0 2",
        "LABEL=\"data\" /data ext4",
        "PARTUUID=0a /data ext4",
        "PARTLABEL=Data /data ext4",
        "/dev/disk/by-label/data /data ext4",
        "/dev/sda2 /data ext4",
        "/dev/mmcblk0p1 /data ext4",
        "UUID=gone /data ext4 nofail 0 2",
        "UUID=gone /data ext4 noauto 0 0",
        "tmpfs /data tmpfs size=1M",
        "/dev/sda2 none swap sw 0 0",
        "server:/x /data nfs defaults",
        "/dev/mapper/vg-data /data ext4 defaults",
    ] {
        let found = fstab(&little, line);
        assert!(
            ["pass", "not_applicable"].contains(&found[0].as_str()),
            "{line}: {found:?}"
        );
    }
    for (line, what) in [
        ("UUID=gone /data ext4", "/data"),
        // It is a text for whoever compares it.
        ("UUID=abcd-1234 /data vfat", "/data"),
        ("PARTUUID=0A /data ext4", "/data"),
        ("LABEL=gone /data ext4", "/data"),
        ("/dev/vda7 /data ext4", "/data"),
        ("/dev/sdb1 /data ext4", "/data"),
        ("UUID=gone none swap sw", "UUID=gone"),
        ("/swapfile none swap sw", "/swapfile"),
        ("LABEL=data /gone ext4", "/gone"),
        ("tmpfs /gone tmpfs defaults", "/gone"),
    ] {
        assert_eq!(fstab(&little, line), [what], "{line}");
    }
}

/// The disk of the system has the name that its root is taken from, whichever
/// that is.
#[test]
fn this_disk_is_the_one_the_root_is_on() {
    let entry = |root: &str| {
        let little = good();
        little
            .dir("/data", 0o755)
            .file("/etc/inittab", 0o644, "")
            .file(
                "/boot/extlinux/extlinux.conf",
                0o644,
                format!("default a\nlabel a\n  linux /vmlinuz\n  append root={root} ro\n"),
            );
        little
    };
    let data = |root: &str, line: &str| {
        let rule = fstab_of(&entry(root), &format!("{line} /data ext4"));
        rule.findings
            .into_iter()
            .map(|one| one.why)
            .collect::<Vec<_>>()
    };
    let nothing: [&str; 0] = [];
    for root in [
        "/dev/mmcblk2p2",
        "/dev/sdb2",
        "/dev/nvme1n1p2",
        "/dev/xvda2",
    ] {
        assert_eq!(data(root, "UUID=ABCD-1234"), nothing, "{root}");
        let first = root.trim_end_matches('2');
        assert_eq!(data(root, &format!("{first}1")), nothing, "{root}");
        let gone = data(root, &format!("{first}7"));
        assert!(gone[0].contains("This disk has no partition 7"), "{gone:?}");
        let other = data(root, "/dev/sdc1");
        assert!(
            other[0].contains("`/dev/sdc1` is on another disk"),
            "{other:?}"
        );
    }
    // By the number of the root nobody knows how the disk is called.
    let by_number = "UUID=ABCD-1234";
    assert_eq!(data(by_number, "/dev/sda1"), nothing);
    assert_eq!(data(by_number, "/dev/mmcblk2p1"), nothing);
    let second = data(by_number, "/dev/sdb1");
    assert!(
        second[0].contains("is on this disk only when the kernel finds another disk before it"),
        "{second:?}"
    );
    // The part of an eMMC that the board starts from is in no table.
    assert_eq!(data("/dev/mmcblk0p2", "/dev/mmcblk0boot0"), nothing);
}

/// What can still come, or is taken for the same, is not missing.
#[test]
fn what_comes_at_the_first_start_is_not_missing() {
    let little = good();
    little.dir("/data", 0o755).file("/etc/inittab", 0o644, "");
    assert_eq!(fstab(&little, "PARTLABEL=state /data ext4"), ["/data"]);
    little
        .file("/usr/bin/systemd-repart", 0o755, linked().bytes())
        .file(
            "/usr/lib/repart.d/50-state.conf",
            0o644,
            "[Partition]\nType=var\n",
        );
    let rule = fstab_of(&little, "PARTLABEL=state /data ext4");
    assert_eq!(rule.outcome, Outcome::Pass);
    assert!(rule.note.unwrap().contains("left out: `PARTLABEL=state`"));
    // BusyBox makes no difference between small letters and capitals.
    let little = good();
    little
        .dir("/data", 0o755)
        .file("/etc/inittab", 0o644, "")
        .link("/bin/mount", "busybox");
    assert_eq!(fstab(&little, "UUID=abcd-1234 /data vfat"), ["pass"]);
    // OpenWrt mounts what is there, and does without the rest.
    little.file(
        "/etc/config/fstab",
        0o644,
        "config mount\n\toption target '/mnt/usb'\n\toption uuid 'gone'\n\toption enabled '1'\n",
    );
    assert_eq!(fstab(&little, ""), ["pass"]);
}

/// The boot loader's root and the table of encrypted disks are taken from a disk
/// at boot like what is mounted.
#[test]
fn what_the_loader_and_encrypted_disks_need_is_there() {
    let with_menu = |words: &str| {
        let little = good();
        let menu = format!("DEFAULT a\nLABEL a\n  LINUX /vmlinuz\n  APPEND {words}\n");
        little
            .file("/boot/extlinux/extlinux.conf", 0o644, menu)
            .file("/etc/inittab", 0o644, "");
        little
    };
    for (words, wanted) in [
        ("root=UUID=ABCD-1234 ro", "pass"),
        // The kernel makes no difference between small letters and capitals here.
        ("root=PARTUUID=0A ro", "pass"),
        ("root=UUID=abcd-1234 ro", "root=UUID=abcd-1234"),
        ("root=/dev/vda2 ro", "pass"),
        ("root=fstab ro", "pass"),
        ("root=/dev/mapper/vg-root", "pass"),
        ("root=UUID=1111-2222 ro", "root=UUID=1111-2222"),
        ("root=PARTUUID=ff quiet", "root=PARTUUID=ff"),
        ("root=/dev/vda7", "root=/dev/vda7"),
    ] {
        assert_eq!(fstab(&with_menu(words), ""), [wanted], "{words}");
    }
    // An entry that somebody has to choose may be about another disk.
    let little = with_menu("root=UUID=ABCD-1234");
    let menu = "DEFAULT a\nLABEL a\n  LINUX /k\n  APPEND root=UUID=ABCD-1234\n\
                LABEL b\n  LINUX /k\n  APPEND root=UUID=1111-2222\n";
    little.file("/boot/extlinux/extlinux.conf", 0o644, menu);
    assert_eq!(fstab(&little, ""), ["pass"]);

    const HERS: &str = "data of /etc/crypttab";
    for (line, wanted) in [
        ("data UUID=ABCD-1234 none luks", "pass"),
        ("data UUID=abcd-1234 none luks", HERS),
        ("data UUID=1111-2222 none luks,nofail", "pass"),
        ("# data UUID=1111-2222 none luks", "pass"),
        ("swap /dev/vda2 /dev/urandom swap", "pass"),
        ("data UUID=ABCD-1234 /key:LABEL=x luks", "pass"),
        ("data UUID=1111-2222 none luks", HERS),
        ("data UUID=ABCD-1234 /etc/keys/gone luks", HERS),
        ("data /dev/sda9", HERS),
    ] {
        let little = with_menu("root=/dev/vda2");
        little.file("/etc/crypttab", 0o600, format!("{line}\n"));
        // Nobody reads it here.
        assert_eq!(fstab(&little, ""), ["pass"], "{line}");
        little.file("/etc/init.d/cryptdisks", 0o755, "#!/bin/sh\n");
        assert_eq!(fstab(&little, ""), [wanted], "{line}");
    }
}

const GENERATORS: &str = "/usr/lib/systemd/system-generators";

/// A system that systemd starts, with its programs that read the tables.
fn by_systemd() -> Little {
    let little = super::startup::with_systemd();
    for table in ["fstab", "cryptsetup", "veritysetup", "integritysetup"] {
        let path = format!("{GENERATORS}/systemd-{table}-generator");
        little.file(&path, 0o755, linked().bytes());
    }
    little
}

fn wanted_by_the_start(little: &Little, unit: &str, says: &str) {
    let path = format!("/etc/systemd/system/{unit}");
    let link = format!("/etc/systemd/system/multi-user.target.wants/{unit}");
    little.file(&path, 0o644, says).link(&link, &path);
}

#[test]
fn a_unit_for_swap_space_needs_what_it_names() {
    for (unit, says, wanted) in [
        ("swapfile.swap", "What=/swapfile", "/swapfile"),
        ("dev-sda9.swap", "What=/dev/sda9", "/dev/sda9"),
        (
            "dev-disk-by\\x2duuid-gone.swap",
            "What=/dev/disk/by-uuid/gone",
            "/dev/disk/by-uuid/gone",
        ),
        ("dev-vda2.swap", "What=/dev/vda2", "pass"),
        ("swapfile.swap", "What=/swapfile\nOptions=nofail", "pass"),
        // systemd takes none whose name is another one.
        ("other.swap", "What=/swapfile", "pass"),
        ("swapfile.swap", "", "pass"),
    ] {
        let little = by_systemd();
        little.file(
            &format!("/usr/lib/systemd/system/{unit}"),
            0o644,
            format!("[Swap]\n{says}\n"),
        );
        // Nothing asks for it.
        assert_eq!(fstab(&little, ""), ["pass"], "{unit} {says}");
        wanted_by_the_start(&little, unit, &format!("[Swap]\n{says}\n"));
        assert_eq!(fstab(&little, ""), [wanted], "{unit} {says}");
    }
}

/// A line of the fstab is a unit too, and somebody can have switched it off.
#[test]
fn swap_space_that_is_switched_off_is_not_needed() {
    let little = by_systemd();
    assert_eq!(fstab(&little, "/swapfile none swap sw"), ["/swapfile"]);
    little.link("/etc/systemd/system/swapfile.swap", "/dev/null");
    assert_eq!(fstab(&little, "/swapfile none swap sw"), ["pass"]);
    // By its name on the kernel's line; that is about the fstab alone.
    let little = by_systemd();
    wanted_by_the_start(&little, "a.swap", "[Swap]\nWhat=/a\n");
    for (words, wanted) in [
        ("quiet", vec!["/b", "/a"]),
        ("systemd.swap=1", vec!["/b", "/a"]),
        ("systemd.swap=no", vec!["/a"]),
        ("systemd.swap=0", vec!["/a"]),
    ] {
        let menu = format!("LABEL a\n  LINUX /k\n  APPEND root=/dev/vda2 {words}\n");
        little.file("/boot/extlinux/extlinux.conf", 0o644, menu);
        assert_eq!(fstab(&little, "/b none swap sw"), wanted, "{words}");
    }
    // The same space in two places is one.
    little.remove("/boot/extlinux/extlinux.conf");
    wanted_by_the_start(&little, "b.swap", "[Swap]\nWhat=/b\n");
    assert_eq!(fstab(&little, "/b none swap sw"), ["/b", "/a"]);
}

/// What a service makes before is not on the disk yet, and no defect.
#[test]
fn what_a_service_makes_first_cannot_be_told() {
    let little = by_systemd();
    let needs =
        |unit: &str| format!("[Unit]\nRequires={unit}\nAfter={unit}\n[Swap]\nWhat=/var/x\n");
    wanted_by_the_start(&little, "var-x.swap", &needs("make-swap.service"));
    let rule = fstab_of(&little, "");
    assert_eq!(rule.outcome, Outcome::Pass);
    assert!(rule.note.unwrap().contains("/var/x"));
    // Looking a file system over makes none.
    let look = needs("systemd-fsck@dev-vda2.service");
    wanted_by_the_start(&little, "var-x.swap", &look);
    assert_eq!(fstab(&little, ""), ["/var/x"]);
    // The same for a mount, and as the fstab writes it.
    let little = by_systemd();
    let unit = "[Unit]\nBindsTo=make-image.service\n[Mount]\nWhat=/x.img\nWhere=/data\n";
    wanted_by_the_start(&little, "data.mount", unit);
    assert_eq!(fstab(&little, ""), ["pass"]);
    let little = by_systemd();
    let line = "/x.img /data ext4 loop";
    assert_eq!(fstab(&little, line), ["/data"]);
    let line = format!("{line},x-systemd.requires=make-image.service");
    assert_eq!(fstab(&little, &line), ["pass"]);
}

/// A unit that asks for a file which is not there is passed over without a
/// word: nothing is mounted by it.
#[test]
fn a_mount_waits_for_what_its_unit_asks_for() {
    for (asks, wanted) in [
        ("", "/data"),
        ("ConditionPathExists=/x.img", "pass"),
        ("ConditionPathExists=!/x.img", "/data"),
        ("ConditionPathExists=/etc/passwd", "/data"),
        ("ConditionFileNotEmpty=/etc/passwd", "/data"),
        ("ConditionPathIsDirectory=/etc/passwd", "pass"),
        ("ConditionDirectoryNotEmpty=/nowhere", "pass"),
        ("AssertPathExistsGlob=/etc/passw*", "/data"),
        ("AssertPathExistsGlob=/x*", "pass"),
        // One of these is enough, and another one can be it.
        (
            "ConditionPathExists=|/x.img\nConditionPathExists=|/etc/passwd",
            "/data",
        ),
        (
            "ConditionPathExists=|/x.img\nConditionPathExists=|/y",
            "pass",
        ),
        (
            "ConditionPathExists=|/x.img\nConditionVirtualization=|vm",
            "/data",
        ),
        // What will be there by then nobody knows.
        ("ConditionPathExists=/run/x", "/data"),
        ("ConditionACPower=true", "/data"),
    ] {
        let little = by_systemd();
        let unit = format!("[Unit]\n{asks}\n[Mount]\nWhat=/x.img\nWhere=/data\nOptions=loop\n");
        wanted_by_the_start(&little, "data.mount", &unit);
        little.dir("/data", 0o755);
        assert_eq!(fstab(&little, ""), [wanted], "{asks}");
    }
}

/// The tables of disks that are kept by hashes and by checksums, which nobody
/// but systemd reads.
#[test]
fn disks_kept_by_hashes_and_checksums_are_there() {
    const HASHES: &str = "x of /etc/veritytab";
    const SUMS: &str = "x of /etc/integritytab";
    for (table, line, wanted) in [
        ("veritytab", "x UUID=ABCD-1234 PARTUUID=0a 1f", "pass"),
        ("veritytab", "x UUID=gone PARTUUID=0a 1f", HASHES),
        ("veritytab", "x UUID=abcd-1234 PARTUUID=ff 1f", HASHES),
        ("veritytab", "x /dev/sda8 /dev/sda9 1f", HASHES),
        ("veritytab", "x UUID=gone PARTUUID=0a 1f nofail", "pass"),
        (
            "veritytab",
            "x UUID=gone PARTUUID=0a 1f _netdev,noauto",
            "pass",
        ),
        ("veritytab", "# x UUID=gone PARTUUID=0a 1f", "pass"),
        // Without the hash of its root it is no line.
        ("veritytab", "x UUID=gone PARTUUID=0a", "pass"),
        // The number of what holds the hashes is not read.
        ("veritytab", "x UUID=ABCD-1234 UUID=gone 1f", "pass"),
        (
            "veritytab",
            "x /dev/vda2 /dev/vda2 1f hash-offset=1M,fec-device=/dev/sda9",
            HASHES,
        ),
        ("integritytab", "x /dev/vda2 - allow-discards", "pass"),
        ("integritytab", "x UUID=gone", SUMS),
        ("integritytab", "x PARTLABEL=gone - -", SUMS),
        ("integritytab", "x /dev/vda2 /etc/gone.key", SUMS),
        ("integritytab", "x /dev/vda2 - data-device=/dev/sda9", SUMS),
        ("integritytab", "x", "pass"),
    ] {
        let little = by_systemd();
        little.file(&format!("/etc/{table}"), 0o600, format!("{line}\n"));
        assert_eq!(fstab(&little, ""), [wanted], "{table}: {line}");
        if wanted == "pass" {
            continue;
        }
        // One finding for a line, however much of it is missing.
        assert_eq!(fstab_of(&little, "").findings.len(), 1, "{line}");
        // Without its program nobody reads the table, nor when that is masked,
        // and whoever wrote the line is told.
        let program = table.replace("tab", "setup");
        let program = format!("systemd-{program}-generator");
        little.link(
            &format!("/etc/systemd/system-generators/{program}"),
            "/dev/null",
        );
        assert_eq!(fstab(&little, ""), ["pass"], "{table}: {line}");
        little.remove(&format!("/etc/systemd/system-generators/{program}"));
        little.remove(&format!("{GENERATORS}/{program}"));
        let rule = fstab_of(&little, "");
        assert_eq!(rule.outcome, Outcome::Pass, "{table}: {line}");
        let says = format!("Nothing that is known here opens at boot: `x of /etc/{table}`.");
        assert!(
            rule.note.as_deref().unwrap_or_default().contains(&says),
            "{rule:?}"
        );
        // Where none of these programs is found, nothing is known about them.
        for left in ["fstab", "cryptsetup", "veritysetup", "integritysetup"] {
            let path = format!("{GENERATORS}/systemd-{left}-generator");
            if path != format!("{GENERATORS}/{program}") {
                little.remove(&path);
            }
        }
        assert_eq!(fstab(&little, ""), [wanted], "{table}: {line}");
        little
            .remove("/sbin/init")
            .link("/sbin/init", "/bin/busybox");
        assert_eq!(fstab(&little, ""), ["pass"], "{table}: {line}");
    }
}

fn told(little: &Little, words: &str) {
    let menu = format!("LABEL a\n  LINUX /k\n  APPEND root=/dev/vda2 {words}\n");
    little.file("/boot/extlinux/extlinux.conf", 0o644, menu);
}

/// What the entry that is started has the start take from a disk besides its
/// root: `systemd-hibernate-resume-generator(8)`, `systemd-fstab-generator(8)`,
/// `systemd-cryptsetup-generator(8)`, `dracut.cmdline(7)`.
#[test]
fn the_kernels_line_names_more_disks() {
    for (words, wanted) in [
        ("resume=UUID=ABCD-1234", "pass"),
        ("resume=UUID=gone", "resume=UUID=gone"),
        ("resume=/dev/vda9", "resume=/dev/vda9"),
        ("resume=UUID=gone noresume", "pass"),
        ("resume=UUID=gone resume=/dev/vda2", "pass"),
        ("resume=none", "pass"),
        ("resume=/dev/mapper/vg-swap", "pass"),
        ("-- resume=UUID=gone", "pass"),
        ("systemd.swap-extra=/dev/vda2", "pass"),
        ("systemd.swap-extra=UUID=gone", "UUID=gone"),
        ("systemd.swap_extra=/dev/sda9:pri=1", "/dev/sda9"),
        ("systemd.swap-extra=/dev/sda9:pri=1,nofail", "pass"),
        // That one is about the fstab.
        ("systemd.swap-extra=UUID=gone systemd.swap=no", "UUID=gone"),
        ("luks.uuid=abcd-1234", "pass"),
        ("luks.uuid=luks-ABCD-1234", "pass"),
        ("luks.uuid=99", "luks.uuid=99"),
        ("luks.name=99=data", "luks.name=99=data"),
        ("luks.name=data", "pass"),
        // The beginning of its number is enough for dracut.
        ("rd.luks.uuid=abcd", "pass"),
        ("rd.luks.uuid=luks-99", "rd.luks.uuid=luks-99"),
        ("rd.luks.name=99=root", "rd.luks.name=99=root"),
        ("rd.luks.uuid=99 rd.luks.name=99=root", "rd.luks.uuid=99"),
        ("luks.uuid=99 luks=no", "pass"),
        ("rd.luks.uuid=99 luks=no", "pass"),
        ("rd.luks.uuid=99 rd.luks=0", "pass"),
        ("luks.uuid=99 rd.luks=0", "luks.uuid=99"),
        ("luks.uuid=99 luks.crypttab=no", "luks.uuid=99"),
        ("luks.uuid=99 luks.options=99=discard,nofail", "pass"),
        ("luks.uuid=99 luks.options=88=nofail", "luks.uuid=99"),
        ("luks.uuid=99 luks.options=noauto", "pass"),
        // What it is unlocked with lies elsewhere, and this is the disk.
        ("luks.uuid=99 luks.data=99=/dev/vda2", "pass"),
        ("luks.uuid=99 luks.data=99=/dev/sda9", "luks.uuid=99"),
    ] {
        let little = by_systemd();
        told(&little, words);
        assert_eq!(fstab(&little, ""), [wanted], "{words}");
    }
}

/// GRUB looks for the partition with its files and for that with the kernel.
#[test]
fn what_grub_looks_for_is_there() {
    const GRUB: &str = "/boot/grub/grub.cfg";
    let entry = |inside: &str| {
        format!("menuentry 'A' {{\n {inside}\n linux /k root=/dev/vda2 }}\nmenuentry 'B' {{\n search -u gone\n linux /k root=/dev/vda2 }}\n")
    };
    for (text, wanted) in [
        (
            "search --no-floppy --fs-uuid --set=root gone\n",
            "UUID=gone",
        ),
        // GRUB makes no difference between small letters and capitals.
        (
            "search --no-floppy --fs-uuid --set=root abcd-1234\n",
            "pass",
        ),
        (
            "search.fs_uuid gone root hd0,gpt2\nset prefix=($root)/grub\n",
            "UUID=gone",
        ),
        ("search -l other -s root\n", "LABEL=other"),
        ("search -s -l other\n", "LABEL=other"),
        ("search --label --set=root data\n", "pass"),
        ("search --file --set=root /x\n", "pass"),
        ("search --fs-uuid --set=root $unset\n", "pass"),
        (
            "if [ x$feature_a = xy ]; then true; else search -u gone; fi\n",
            "pass",
        ),
        (
            "if [ \"$grub_platform\" = efi ]; then search -u gone; fi\n",
            "pass",
        ),
        (
            &entry("search --fs-uuid --hint-bios=hd0,gpt1 gone"),
            "UUID=gone",
        ),
        // That of the second entry only counts when somebody chooses it.
        (&entry("true"), "pass"),
    ] {
        let little = good();
        little
            .file(GRUB, 0o644, text)
            .file("/etc/inittab", 0o644, "");
        let wanted = match wanted {
            "pass" => wanted.to_string(),
            name => format!("{name} of {GRUB}"),
        };
        assert_eq!(fstab(&little, ""), [wanted], "{text}");
    }
}

/// With two boot loaders on the disk nobody knows which of them is started, and
/// so whether what only one of them looks for is needed.
#[test]
fn what_only_one_of_two_loaders_looks_for_may_not_be_needed() {
    const GRUB: &str = "/boot/grub/grub.cfg";
    let of = |menu: &str, beside: Option<&str>| {
        let little = good();
        little
            .file(GRUB, 0o644, menu)
            .file("/etc/inittab", 0o644, "");
        if let Some(words) = beside {
            told(&little, words);
        }
        fstab_of(&little, "")
    };
    let menu = "menuentry 'A' {\n search -u gone\n linux /k root=/dev/vda2 ro\n}\n";
    let alone = of(menu, None);
    assert_eq!(alone.outcome, Outcome::Fail, "{alone:?}");
    // Whether the other one says the same to the kernel or not.
    for words in ["ro", "ro quiet"] {
        let rule = of(menu, Some(words));
        assert_eq!(rule.outcome, Outcome::NotAnswered, "{words}: {rule:?}");
        let note = rule.note.clone().unwrap_or_default();
        let says = "`UUID=gone`, which `/boot/grub/grub.cfg` looks for before it starts a kernel, \
                    is not on this disk, and whether the system starts that way is not known";
        assert!(note.contains(says), "{words}: {note}");
        // One that is there asks nothing.
        let there = menu.replace("gone", "abcd-1234");
        let rule = of(&there, Some(words));
        assert_eq!(rule.outcome, Outcome::Pass, "{words}: {rule:?}");
        // Before any entry it is looked for whatever is chosen.
        let before = format!("search -u gone\n{there}");
        let rule = of(&before, Some(words));
        assert_eq!(rule.outcome, Outcome::Fail, "{words}: {rule:?}");
    }
    // Which entry comes is not known, and all that may come look for it.
    let both = "menuentry 'A' --id a {\n search -u gone\n linux /k root=/dev/vda2 ro\n}\n\
                menuentry 'B' --id b {\n search -u gone\n linux /k root=/dev/vda2 quiet\n}\n";
    let rule = of(
        &format!("if [ \"$x\" = 1 ]; then set default=1; fi\n{both}"),
        None,
    );
    assert_eq!(rule.outcome, Outcome::Fail, "{rule:?}");
}

/// Who reads these words is on the disk as well.
#[test]
fn a_word_that_nobody_reads_needs_no_disk() {
    let generator = format!("{GENERATORS}/systemd-cryptsetup-generator");
    let small = || {
        let little = good();
        little.file("/etc/inittab", 0o644, "");
        little
    };
    for (word, by_dracut, by_debian) in [
        ("luks.uuid=99", true, true),
        ("rd.luks.uuid=99", true, false),
    ] {
        let found = |little: &Little| {
            told(little, word);
            fstab(little, "") == [word]
        };
        let little = by_systemd();
        assert!(found(&little), "{word}");
        little.file("/usr/sbin/mkinitramfs", 0o755, "#!/bin/sh\n");
        assert_eq!(found(&little), by_debian, "{word}");
        little.file("/usr/bin/dracut", 0o755, "#!/bin/sh\n");
        assert_eq!(found(&little), by_dracut, "{word}");
        // Without systemd's program its own words are left to nobody.
        little.remove(&generator);
        assert_eq!(found(&little), word.starts_with("rd."), "{word}");
        let little = small();
        assert!(!found(&little), "{word}");
        little.file("/usr/bin/dracut", 0o755, "#!/bin/sh\n");
        assert_eq!(found(&little), word.starts_with("rd."), "{word}");
    }
}

/// How long the start waits for the place to wake up from depends on who waits.
#[test]
fn a_place_to_wake_up_from_is_waited_for() {
    let little = by_systemd();
    let says = |memory: &str| {
        let menu =
            format!("LABEL a\n  LINUX /k\n{memory}  APPEND root=/dev/vda2 resume=UUID=gone\n");
        little.file("/boot/extlinux/extlinux.conf", 0o644, menu);
        fstab_of(&little, "").findings[0].why.clone()
    };
    const MEMORY: &str = "  INITRD /initrd\n";
    assert!(!says("").contains("waits"));
    assert!(says(MEMORY).contains("without end"), "{}", says(MEMORY));
    little.file("/usr/sbin/mkinitramfs", 0o755, "#!/bin/sh\n");
    let why = says(MEMORY);
    assert!(
        why.contains("goes on") && !why.contains("without end"),
        "{why}"
    );
    assert!(why.contains("`/boot/extlinux/extlinux.conf`"), "{why}");
}

/// Once the kernel's line has a list of encrypted disks, systemd opens no other.
#[test]
fn a_list_of_encrypted_disks_counts_for_the_table_too() {
    let little = by_systemd();
    let table = "a UUID=99 none luks\nb UUID=88 none luks\nluks-77 /dev/sda9 none luks\n";
    little.file("/etc/crypttab", 0o600, table);
    let all = ["a", "b", "luks-77"].map(|name| format!("{name} of /etc/crypttab"));
    told(&little, "quiet");
    assert_eq!(fstab(&little, ""), all);
    told(&little, "luks.uuid=ABCD-1234");
    let rule = fstab_of(&little, "");
    assert_eq!(rule.outcome, Outcome::Pass);
    let note = rule.note.unwrap_or_default();
    assert!(
        note.contains("Nothing that is known here opens at boot: `a of /etc/crypttab`"),
        "{note}"
    );
    // One on the list is found where its line is, and one by its name.
    told(&little, "luks.uuid=88 luks.name=77=x");
    let mut found = fstab(&little, "");
    found.sort();
    let wanted = [
        "b of /etc/crypttab",
        "luks-77 of /etc/crypttab",
        "luks.name=77=x",
        "luks.uuid=88",
    ];
    assert_eq!(found, wanted);
    // A list for the initial memory disk is none for the system.
    told(&little, "rd.luks.uuid=ABCD-1234");
    assert_eq!(fstab(&little, ""), all);
}

/// Of several entries that may be the one, only what all of them lack is sure.
#[test]
fn a_word_of_one_entry_of_several_is_only_a_doubt() {
    for (one, other, wanted) in [
        ("resume=UUID=gone", "quiet", "not_answered"),
        ("resume=UUID=gone", "resume=/dev/vda2", "not_answered"),
        (
            "resume=UUID=gone",
            "single resume=UUID=gone",
            "resume=UUID=gone",
        ),
        // Each lacks something, but not the same.
        ("resume=UUID=gone", "root=UUID=gone", "not_answered"),
    ] {
        let little = with_either(
            &format!("root=/dev/vda2 {one}"),
            &format!("root=/dev/vda2 {other}"),
        );
        assert_eq!(fstab(&little, ""), [wanted], "{one}, {other}");
        if wanted == "not_answered" {
            let note = fstab_of(&little, "").note.unwrap_or_default();
            assert!(
                note.contains("`resume=UUID=gone` of `/boot/grub/grub.cfg`"),
                "{note}"
            );
        }
    }
}

/// What is in an encrypted partition, a volume group or an array has names of
/// its own, and nobody has read them.
#[test]
fn a_name_that_may_be_in_something_else_is_not_missing() {
    const INNER: &str = "UUID=inner /data ext4";
    let little = || {
        let little = good();
        little
            .dir("/data", 0o755)
            .file("/etc/inittab", 0o644, "")
            .file("/etc/init.d/cryptdisks", 0o755, "#!/bin/sh\n");
        little
    };
    let outcome = |little: &Little, line: &str, filesystem: Option<&str>| {
        let rule = fstab_on(little, line, filesystem);
        let note = rule.note.unwrap_or_default();
        let is_named = note.contains(line.split(' ').next().unwrap());
        assert_eq!(rule.outcome == Outcome::Pass, is_named, "{line}: {note}");
        rule.outcome
    };
    assert_eq!(outcome(&little(), INNER, None), Outcome::Fail);
    for (table, wanted) in [
        ("x UUID=ABCD-1234 none luks", Outcome::Pass),
        ("x /dev/vda2 /etc/passwd luks", Outcome::Pass),
        ("x UUID=ABCD-1234 none luks,nofail", Outcome::Pass),
        // Nothing in these has a name that stays.
        ("x /dev/vda2 /dev/urandom luks", Outcome::Fail),
        ("x /dev/vda2 none swap", Outcome::Fail),
    ] {
        let little = little();
        little.file("/etc/crypttab", 0o600, format!("{table}\n"));
        assert_eq!(outcome(&little, INNER, None), wanted, "{table}");
        // The name of a partition is in the table of them.
        let line = "PARTUUID=ff /data ext4";
        assert_eq!(outcome(&little, line, None), Outcome::Fail, "{table}");
        // A file system is nothing closed, nor is what is the root itself.
        assert_eq!(
            outcome(&little, INNER, Some("ext4")),
            Outcome::Fail,
            "{table}"
        );
        told(&little, "quiet");
        assert_eq!(outcome(&little, INNER, None), Outcome::Fail, "{table}");
    }
    for (path, says, wanted) in [
        ("/etc/lvm/backup/vg0", "vg0 {\n", Outcome::Pass),
        (
            "/etc/mdadm/mdadm.conf",
            "HOMEHOST <system>\n",
            Outcome::Fail,
        ),
        (
            "/etc/mdadm/mdadm.conf",
            "ARRAY /dev/md0 UUID=1:2\n",
            Outcome::Pass,
        ),
        (
            "/etc/mdadm.conf",
            "ARRAY /dev/md0 UUID=1:2\n",
            Outcome::Pass,
        ),
    ] {
        let little = little();
        little.file(path, 0o644, says);
        assert_eq!(outcome(&little, INNER, None), wanted, "{path}: {says}");
    }
}

/// Debian's hook takes lines into the initial memory disk that is made: those
/// for the root, for `/usr`, for where it wakes up, and those that ask for it.
#[test]
fn the_initial_memory_disk_of_debian_opens_some_of_them() {
    let little = by_systemd();
    little.remove(&format!("{GENERATORS}/systemd-cryptsetup-generator"));
    let table = |line: &str| {
        little.file("/etc/crypttab", 0o600, format!("{line}\n"));
    };
    let hook = "/usr/share/initramfs-tools/hooks/cryptroot";
    const EARLY: &str = "x UUID=gone none luks,initramfs";
    const PLAIN: &str = "x UUID=gone none luks";
    for (line, root, wanted) in [
        (PLAIN, "/dev/vda2", "pass"),
        (EARLY, "/dev/vda2", "x of /etc/crypttab"),
        (
            "x UUID=gone none luks,initramfs,nofail",
            "/dev/vda2",
            "pass",
        ),
        (PLAIN, "/dev/mapper/x", "x of /etc/crypttab"),
        (
            PLAIN,
            "/dev/vda2 resume=/dev/mapper/x",
            "x of /etc/crypttab",
        ),
    ] {
        let menu = format!("LABEL a\n  LINUX /k\n  APPEND root={root}\n");
        little.file("/boot/extlinux/extlinux.conf", 0o644, menu);
        table(line);
        little.file(hook, 0o755, "#!/bin/sh\n");
        // Without its program nothing makes one.
        assert_eq!(fstab(&little, ""), ["pass"], "{line}, {root}");
        little.file("/usr/sbin/mkinitramfs", 0o755, "#!/bin/sh\n");
        assert_eq!(fstab(&little, ""), [wanted], "{line}, {root}");
        little.remove("/usr/sbin/mkinitramfs").remove(hook);
    }
}

/// What holds the hashes has a number that nobody here reads: that no partition
/// has it says nothing, also where the other one holds a file system.
#[test]
fn the_number_of_a_disk_with_hashes_is_not_known() {
    let little = by_systemd();
    little.file("/etc/veritytab", 0o600, "x UUID=ABCD-1234 UUID=gone 1f\n");
    let rule = fstab_on(&little, "", Some("ext4"));
    assert_eq!(rule.outcome, Outcome::Pass);
    assert!(rule.note.unwrap_or_default().contains("UUID=gone"));
    little.file("/etc/veritytab", 0o600, "x UUID=gone UUID=ABCD-1234 1f\n");
    let rule = fstab_on(&little, "", Some("ext4"));
    assert_eq!(rule.outcome, Outcome::Fail);
}

/// What a script puts together out of what a command says is no name yet: whether
/// this disk has it only the running system knows.
#[test]
fn a_source_that_a_script_puts_together_is_not_missing() {
    let mounts = |line: &str| {
        let little = good();
        let start = "/etc/init.d/rcS";
        let before = std::fs::read_to_string(little.path(start)).unwrap();
        little.file(start, 0o755, format!("{before}{line}\n"));
        little.dir("/srv/there", 0o755).tools();
        let rule = fstab_of(&little, "");
        let why = rule.findings.iter().map(|one| one.why.clone());
        why.collect::<Vec<_>>()
    };
    for line in [
        "mount UUID=$(blkid -o value -s UUID $mapped) /srv/there",
        "mount -U \"$(grub-probe --target=fs_uuid --device ${x%@*})\" /srv/there",
        "mount LABEL=`cut -d: -f2 /run/x` /srv/there",
        "for one in $(cat /run/all); do mount /dev/$one /srv/there; done",
    ] {
        assert_eq!(mounts(line), [""; 0], "{line}");
    }
    let gone = mounts("mount UUID=ffff-0000 /srv/there");
    assert!(gone[0].contains("has the UUID `ffff-0000`"), "{gone:?}");
}

/// What a script makes before it mounts something there, or from there, is not
/// missing; what nothing makes is.
#[test]
fn what_a_script_makes_before_it_mounts_is_not_missing() {
    let with = |script: &str| {
        let little = good();
        little
            .file("/etc/inittab", 0o644, "::sysinit:/etc/init.d/rcS\n")
            .file("/etc/init.d/rcS", 0o755, format!("#!/bin/sh\n{script}\n"))
            .file("/usr/bin/checkpath", 0o755, linked().bytes())
            .tools();
        fstab(&little, "")
    };
    for script in [
        // IPFire
        "in_memory() {\n local path=$1\n local new=\"${path}.tmpfs\"\n mkdir -p \"${new}\"\n \
         mount -t tmpfs none \"${new}\"\n}\nin_memory /var/log/x",
        "install -d /srv/x /srv/y\nmount -t tmpfs none /srv/x",
        "checkpath -d -m 0755 -o root:root /srv/x\nmount -t tmpfs none /srv/x",
        "mkdir -p /srv/x/y\nmount -t tmpfs none /srv/x",
        "cp -a /etc /srv/x; mount -t tmpfs none /srv/x",
        "mount --mkdir -t tmpfs none /srv/x",
        "mount -m -t tmpfs none /srv/x",
        "mkdir -p /var/x /srv/x; mount --bind /var/x /srv/x",
        // Nobody calls it.
        "more() { mount -t tmpfs none /srv/x; }\nmkdir /srv/y; mount -t tmpfs none /srv/y",
        // It looks first whether the disk is there, and nobody waits for that.
        "[ -b /dev/sdz1 ] && mount /dev/sdz1 /srv/x",
    ] {
        assert_eq!(with(script), ["pass"], "{script}");
    }
    for (script, wanted) in [
        ("mount -t tmpfs none /srv/x", "/srv/x"),
        ("mkdir -p /srv/y; mount -t tmpfs none /srv/x", "/srv/x"),
        // A place in which something may make anything is none that it makes.
        ("chown root /srv; mount -t tmpfs none /srv/x", "/srv/x"),
        ("mkdir -p /srv/x; mount --bind /var/x /srv/x", "/srv/x"),
        // It makes something, and nobody knows what.
        (
            "touch -- \"$1\"; mkdir -p \"$2/$3\"; mount -t tmpfs none /srv/x",
            "/srv/x",
        ),
    ] {
        assert_eq!(with(script), [wanted], "{script}");
    }
}

/// What is below a mount of its own can only be missed where that was looked at.
#[test]
fn a_file_below_another_mount_is_missing_when_that_is_seen() {
    let little = good();
    little
        .dir("/data", 0o755)
        .dir("/var", 0o755)
        .file("/etc/inittab", 0o644, "");
    let lines = "LABEL=data /var ext4\n/var/lib/x.img /data ext4 loop";
    assert_eq!(fstab(&little, lines), ["pass"]);
    assert!(fstab_of(&little, lines)
        .note
        .unwrap()
        .contains("/var/lib/x.img"));
    little.file("/var/lib/more", 0o644, "x");
    assert_eq!(fstab(&little, lines), ["/data"]);
}

/// The kernel's line switches the tables off.
#[test]
fn a_table_that_is_switched_off_is_not_read() {
    for (table, line, words) in [
        (
            "crypttab",
            "x UUID=gone none luks",
            &["luks=no", "luks.crypttab=0"][..],
        ),
        (
            "veritytab",
            "x UUID=gone PARTUUID=0a 1f",
            &["systemd.verity=off", "veritytab=false"],
        ),
    ] {
        let little = by_systemd();
        little.file(&format!("/etc/{table}"), 0o600, format!("{line}\n"));
        let with = |words: &str| {
            let menu = format!("LABEL a\n  LINUX /k\n  APPEND root=/dev/vda2 {words}\n");
            little.file("/boot/extlinux/extlinux.conf", 0o644, menu);
            fstab(&little, "")
        };
        assert_eq!(with("quiet"), [format!("x of /etc/{table}")]);
        for word in words {
            assert_eq!(with(word), ["pass"], "{word}");
        }
        // That one is for the initial memory disk.
        let word = format!("rd.{}", words[0]);
        assert_eq!(with(&word), [format!("x of /etc/{table}")], "{word}");
    }
}

/// A menu whose entry depends on the firmware, with these words for each.
fn with_either(one: &str, other: &str) -> Little {
    let little = good();
    let menu = format!(
        "if [ \"$grub_platform\" = efi ]; then set default=1; fi\n\
         menuentry 'One' {{ linux /k1 {one} }}\nmenuentry 'Other' {{ linux /k2 {other} }}\n"
    );
    little
        .file("/boot/grub/grub.cfg", 0o644, menu)
        .file("/etc/inittab", 0o644, "");
    little
}

/// Which entry is started is not always on the disk. What all of them lack is
/// missing then, and what some of them lack is passed over by no pass.
#[test]
fn of_entries_that_may_be_the_one_none_is_left_out_without_a_word() {
    const HERE: &str = "root=UUID=ABCD-1234";
    const GONE: &str = "root=UUID=1111-2222";
    const LOST: &str = "root=PARTUUID=ff";
    for (one, other, wanted) in [
        (HERE, "root=/dev/vda2 quiet", vec!["pass"]),
        (GONE, HERE, vec!["not_answered"]),
        (HERE, GONE, vec!["not_answered"]),
        (GONE, "root=fstab", vec!["not_answered"]),
        (GONE, "quiet", vec!["not_answered"]),
        (GONE, "root=UUID=1111-2222 quiet", vec![GONE]),
        (GONE, LOST, vec![GONE, LOST]),
    ] {
        let little = with_either(one, other);
        assert_eq!(fstab(&little, ""), wanted, "{one} {other}");
    }
    // The reason names the file and the root, also beside something that is
    // missing for sure.
    let little = with_either(HERE, GONE);
    for (line, outcome) in [
        ("", Outcome::NotAnswered),
        ("/x none swap sw", Outcome::Fail),
    ] {
        let rule = fstab_of(&little, line);
        let note = rule.note.unwrap_or_default();
        assert_eq!(rule.outcome, outcome, "{line}");
        assert!(
            note.contains("`/boot/grub/grub.cfg`") && note.contains(GONE),
            "{note}"
        );
    }
}

/// As Red Hat's relatives have it: the newest entry is started, and the second
/// one when the first went wrong too often.
#[test]
fn a_root_that_is_gone_is_found_where_starts_are_counted() {
    use crate::facts::kernel_line::tests::COUNTED;
    let little = good();
    let entry = |version: &str, root: &str| {
        format!("title {version}\nversion {version}\nlinux /k-{version}\noptions ro root={root}\n")
    };
    little
        .file("/boot/grub2/grub.cfg", 0o644, COUNTED)
        .file(
            "/boot/loader/entries/a-6.12.conf",
            0o644,
            entry("6.12", "UUID=1111-2222"),
        )
        .file(
            "/boot/loader/entries/a-0-rescue.conf",
            0o644,
            entry("0-rescue", "UUID=ABCD-1234"),
        );
    assert_eq!(fstab(&little, ""), ["root=UUID=1111-2222"]);
}

#[test]
fn without_the_partitions_nobody_can_say() {
    let little = good();
    little
        .dir("/data", 0o755)
        .file("/etc/fstab", 0o644, "UUID=x /data ext4 defaults 0 2\n");
    assert_eq!(with(&little, FSTAB), ["not_answered"]);
}

/// A script puts many things into `/dev`, and some of names that nobody knows here:
/// a disk, a part of one and what udev makes of them are none of these.
#[test]
fn no_script_makes_a_disk() {
    let with = |body: &str, source: &str| {
        let little = good();
        little.tools();
        little
            .file(
                "/etc/init.d/rcS",
                0o755,
                format!("#!/bin/sh\n{body}\nmount -a\n"),
            )
            .dir("/mnt/more", 0o755);
        fstab(&little, &format!("{source} /mnt/more ext4 defaults 0 2"))
    };
    for body in [
        "for i in $(cat /run/x); do touch /dev/$i; done",
        "cp -a /lib/udev/devices/$1/. /dev/",
        "mknod /dev/$x b 7 0",
    ] {
        for source in ["/dev/sdz1", "/dev/vda99", "/dev/disk/by-uuid/1234-5678"] {
            assert_eq!(with(body, source), ["/mnt/more"], "{body}: {source}");
        }
    }
    assert_eq!(with("ln -s vda1 /dev/own", "/dev/own"), ["pass"]);
}
