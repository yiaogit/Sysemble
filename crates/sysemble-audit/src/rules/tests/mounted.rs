//! What may be used where the system mounts something.

use super::*;

const RULE: &str = "mounts-restricted";

#[test]
fn what_the_system_mounts_forbids_what_nobody_needs_there() {
    let little = good();
    // Nothing is mounted at any of these places.
    assert_eq!(with(&little, RULE), ["not_applicable"]);
    let fstab = |lines: &str| {
        little.file("/etc/fstab", 0o644, lines);
        let rules = little.look(Some(&declared()));
        of(&rules, RULE).clone()
    };
    let one = fstab("tmpfs /tmp tmpfs nosuid,nodev,noexec 0 0\n/dev/sda3 /srv ext4 nosuid 0 2\n");
    assert_eq!(
        (one.outcome, &one.held[..]),
        (Outcome::Pass, &["srv".into(), "tmp".into()][..])
    );
    let one = fstab("tmpfs /tmp tmpfs nosuid 0 0\n/dev/sda3 /home ext4 defaults 0 2\n");
    let whats: Vec<&str> = one.findings.iter().map(|one| &one.what[..]).collect();
    assert_eq!(whats, ["/home", "/tmp"]);
    assert!(
        one.findings[0].why.contains("without `nodev` and `nosuid`"),
        "{one:?}"
    );
    assert!(
        one.findings[1].why.contains("without `nodev` and `noexec`"),
        "{one:?}"
    );
    // The last word counts, and `/var` is no place for programs only on paper:
    // packages start some from there.
    let one = fstab("/dev/sda4 /var ext4 nosuid,nodev,suid 0 2\n");
    assert!(one.findings[0].why.contains("without `nosuid`."), "{one:?}");
    // FAT keeps no marks and no device files.
    let one = fstab("/dev/sda1 /boot vfat umask=0077 0 1\n/dev/sda2 /boot/efi vfat defaults 0 1\n");
    assert_eq!(one.held, ["boot-efi"], "{one:?}");
    assert!(one.findings[0].why.contains("without `noexec`."), "{one:?}");
    // Nothing comes to what is in one that is made once.
    let one = fstab("/opt.img /opt squashfs loop 0 0\n/dev/sda3 /srv erofs ro 0 0\n");
    assert_eq!(one.outcome, Outcome::NotApplicable, "{one:?}");
    // Another way of saying the same place, and what is mounted over it.
    little
        .dir("/data/tmp", 0o1777)
        .link("/var/tmp", "/data/tmp");
    assert_eq!(
        fstab("tmpfs /data/tmp tmpfs defaults 0 0\n").findings[0].what,
        "/var/tmp"
    );
    let one = fstab("/dev/sda5 /tmp ext4 defaults 0 2\ntmpfs /tmp tmpfs nosuid,nodev,noexec 0 0\n");
    assert_eq!(one.outcome, Outcome::Pass, "{one:?}");
}

/// So does OpenRC with what belongs below `/dev`: the line of the fstab decides,
/// and only without one the script's own words.
#[test]
fn a_script_that_asks_the_fstab_first_mounts_what_stands_there() {
    let little = good();
    little
        .file(
            "/etc/init.d/rcS",
            0o755,
            "#!/bin/sh\nif ! fstabinfo --mount /dev/shm; then\n\
             mount -n -t tmpfs -o noexec,nosuid,nodev shm /dev/shm\nfi\n",
        )
        .tools();
    let fstab = |lines: &str| {
        little.file("/etc/fstab", 0o644, lines);
        let rules = little.look(Some(&declared()));
        of(&rules, RULE).clone()
    };
    assert_eq!(fstab("").outcome, Outcome::Pass);
    assert_eq!(
        fstab("own /dev/shm tmpfs nosuid,nodev,noexec 0 0\n").outcome,
        Outcome::Pass
    );
    for options in ["defaults", "noauto", "noauto,nosuid,nodev"] {
        let one = fstab(&format!("own /dev/shm tmpfs {options} 0 0\n"));
        let whats: Vec<&str> = one.findings.iter().map(|one| &one.what[..]).collect();
        assert_eq!(whats, ["/dev/shm"], "{options}: {one:?}");
        assert!(one.findings[0].why.contains("/etc/fstab"), "{one:?}");
    }
}

/// A directory that is shown in another place as well keeps what is refused
/// where it lies: old advice makes one of `/tmp` and `/var/tmp` that way.
#[test]
fn a_directory_shown_in_another_place_keeps_what_is_refused_where_it_lies() {
    let little = good();
    little
        .dir("/var/tmp", 0o1777)
        .dir("/home", 0o755)
        .dir("/data/home", 0o755);
    let fares = |lines: &str, row: &str| {
        little.file("/etc/fstab", 0o644, lines);
        let rules = little.look(Some(&declared()));
        let found = of(&rules, RULE);
        let own = |all: &[String]| all.iter().any(|one| one == row);
        let mut findings = found.findings.iter();
        let finding = findings.find(|one| one.row.as_deref() == Some(row));
        match finding {
            Some(one) => one.why.clone(),
            None if own(&found.held) => "held".to_string(),
            None if own(&found.unanswered) => found.note.clone().unwrap(),
            None => "not there".to_string(),
        }
    };
    let tmp = "tmpfs /tmp tmpfs nodev,nosuid,noexec 0 0\n";
    let bind = |options: &str| format!("{tmp}/tmp /var/tmp none {options} 0 0\n");
    for held in ["bind", "rbind", "defaults,bind", "rw,bind,nofail"] {
        assert_eq!(fares(&bind(held), "var-tmp"), "held", "{held}");
    }
    assert_eq!(fares(&bind("bind,nodev,nosuid,noexec"), "var-tmp"), "held");
    // One of its own: older programs take the others back.
    let says = fares(&bind("bind,nosuid"), "var-tmp");
    assert!(
        says.starts_with(
            "`/etc/fstab` shows `/tmp` at `/var/tmp` with options of its own, and whether `nodev` \
             and `noexec` still counts"
        ),
        "{says}"
    );
    // Where it lies something is missing, or nothing says anything.
    let less = bind("bind").replace(",noexec", "");
    let says = fares(&less, "var-tmp");
    assert!(says.contains("without `noexec`. Everybody"), "{says}");
    let says = fares("/tmp /var/tmp none bind 0 0\n", "var-tmp");
    assert!(
        says.contains("without `nodev` and `nosuid` and `noexec`"),
        "{says}"
    );
    let data = "/dev/sdb1 /data ext4 nodev,nosuid 0 2\n/data/home /home none bind 0 0\n";
    assert_eq!(fares(data, "home"), "held");
    let open = data.replace("nodev,nosuid", "defaults");
    assert!(fares(&open, "home").contains("without `nodev` and `nosuid`"));
    // One that leads back to itself.
    let round = "/home /data/home none bind 0 0\n/data/home /home none bind 0 0\n";
    assert!(fares(round, "home").contains("without `nodev` and `nosuid`"));
}

/// What lies in memory gets its rights by the options, and there it need not be
/// for everybody.
#[test]
fn not_every_such_place_is_for_everybody() {
    let little = good();
    let why = |line: &str| {
        little.file("/etc/fstab", 0o644, format!("{line} 0 0\n"));
        super::why(&little, RULE)
    };
    const ALL: &str = "Everybody can write there";
    for (line, is_open) in [
        ("tmpfs /tmp tmpfs nosuid", true),
        ("tmpfs /tmp tmpfs mode=1777", true),
        ("tmpfs /tmp tmpfs mode=0700", false),
        ("shm /dev/shm tmpfs mode=0755,nodev", false),
        ("tmpfs /tmp tmpfs mode=0700,mode=1777", true),
        ("ramfs /tmp ramfs nosuid", false),
        ("/dev/sda3 /tmp ext4 nosuid", true),
    ] {
        let why = why(line);
        assert_eq!(why.contains(ALL), is_open, "{line}: {why}");
        assert_ne!(why.contains("Not everybody can write there"), is_open);
    }
}

/// The firmware reads nothing but FAT, whatever the list calls it.
#[test]
fn the_partition_of_the_firmware_is_fat_by_any_name() {
    let little = good();
    let fstab = |kind: &str| {
        let line = format!("LABEL=EFI /boot/efi {kind} defaults 0 1\n");
        little.file("/etc/fstab", 0o644, line);
        with(&little, RULE)
    };
    assert_eq!(fstab("auto"), ["pass"]);
    assert_eq!(fstab("vfat"), ["pass"]);
    assert_eq!(fstab("ext4"), ["/boot/efi"]);
}
