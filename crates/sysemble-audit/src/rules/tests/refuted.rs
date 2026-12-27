//! What the first review of the method refuted
//! (docs/method/reviews/2026-12-26-first.md), each of its counterexamples with
//! what the rules say now. The numbers are the review's.
//!
//! Three are elsewhere: 11, another name for the same system, is tried by
//! `tools/generality/same-answers.sh`; 16, a journal that was not written back,
//! is the reader's; 10 and 15 are the exam's (`exam/tests.rs`).

use super::*;
use crate::elf::{Class, AARCH64, RISCV};
use crate::facts::access;
use crate::report::Finding;

const SECRETS: &str = "no-secrets-on-disk";
const PRIVILEGED: &str = "privileged-programs-accounted-for";
const PROTECTED: &str = "account-files-protected";
const REMOTE: &str = "no-remote-shell-at-boot";

/// Put together so that nothing takes this file for a key.
fn key() -> String {
    format!(
        "-----BEGIN {} KEY-----\nMC4CAQAwBQYDK2VwBCIEIEFsbExldHRlcnNBcmVNYWRlVXBIZXJlRm9yQVRlc3Qh\n-----END\n",
        "PRIVATE"
    )
}

fn note(little: &Little, system: Option<&SystemDeclaration>, id: &str) -> String {
    of(&little.look(system), id)
        .note
        .clone()
        .unwrap_or_default()
}

fn found(little: &Little, id: &str) -> Vec<Finding> {
    of(&little.look(Some(&declared())), id).findings.clone()
}

/// This program is there, and the script of the start starts it.
pub(super) fn start(little: &Little, program: &str) {
    const SCRIPT: &str = "/etc/init.d/rcS";
    let script = std::fs::read_to_string(little.path(SCRIPT)).unwrap();
    little
        .file(&format!("/usr/sbin/{program}"), 0o755, linked().bytes())
        .file(SCRIPT, 0o755, format!("{script}\n/usr/sbin/{program}\n"));
}

/// The library for a source of accounts can be there without the program that it
/// asks: packages bring it along by itself.
#[test]
fn nobody_has_an_account_from_a_program_that_does_not_run() {
    const RULE: &str = "one-root-account";
    let little = good();
    little
        .file("/etc/nsswitch.conf", 0o644, "passwd: files sss\n")
        .file("/usr/lib64/libnss_sss.so.2", 0o755, "x")
        .dir("/etc/sssd", 0o711);
    let fares = |little: &Little| {
        let limits = little.limits().join("\n");
        (with(little, RULE), limits)
    };
    let (outcome, limits) = fares(&little);
    assert_eq!(outcome, ["pass"]);
    assert!(
        limits.contains("asks `sssd`, which is not on this disk"),
        "{limits}"
    );
    // It is there, and what would start it does not.
    little.file("/usr/sbin/sssd", 0o755, linked().bytes());
    let (outcome, limits) = fares(&little);
    assert_eq!(outcome, ["pass"]);
    assert!(
        limits.contains("nothing was found that starts that"),
        "{limits}"
    );
    start(&little, "sssd");
    assert_eq!(fares(&little).0, ["not_answered"]);
}

/// The same with a unit that has a condition, as Red Hat's systems have it: it
/// starts where somebody has written its settings.
#[test]
fn a_program_with_accounts_that_waits_for_its_settings_has_none() {
    const RULE: &str = "one-root-account";
    let little = super::startup::with_systemd();
    let unit = "/usr/lib/systemd/system/sssd.service";
    little
        .file("/etc/nsswitch.conf", 0o644, "passwd: sss files\n")
        .file("/usr/lib64/libnss_sss.so.2", 0o755, "x")
        .file("/usr/sbin/sssd", 0o755, linked().bytes())
        .dir("/etc/sssd/conf.d", 0o711)
        .file(
            unit,
            0o644,
            "[Unit]\nConditionPathExists=|/etc/sssd/sssd.conf\n\
             ConditionDirectoryNotEmpty=|/etc/sssd/conf.d/\n\
             [Service]\nExecStart=/usr/sbin/sssd -i ${DEBUG_LOGGER}\nType=notify\n",
        )
        .link(
            "/etc/systemd/system/multi-user.target.wants/sssd.service",
            unit,
        );
    assert_eq!(with(&little, RULE), ["pass"]);
    little.file("/etc/sssd/sssd.conf", 0o600, "[sssd]\ndomains = x\n");
    assert_eq!(with(&little, RULE), ["not_answered"]);
}

/// It has parts for other things, and one of them keeps tickets: that one has no
/// accounts.
#[test]
fn a_part_of_it_that_does_something_else_has_no_accounts() {
    const RULE: &str = "one-root-account";
    let little = good();
    little
        .file("/etc/nsswitch.conf", 0o644, "passwd: files winbind sss\n")
        .file("/usr/lib64/libnss_sss.so.2", 0o755, "x")
        .file("/usr/lib64/libnss_winbind.so.2", 0o755, "x")
        .file("/usr/sbin/sssd", 0o755, linked().bytes())
        .file("/usr/sbin/winbindd", 0o755, linked().bytes());
    start(&little, "sssd_kcm");
    start(&little, "winbindd_helper");
    assert_eq!(with(&little, RULE), ["pass"]);
    // The part that has them can be started by itself.
    start(&little, "sssd_nss");
    assert_eq!(with(&little, RULE), ["not_answered"]);
}

/// Where the C library is told whom to ask there can be a file of its maker's,
/// and a library says itself where the files of its source are.
#[test]
fn sources_of_accounts_stand_in_a_second_place() {
    const RULE: &str = "one-root-account";
    const OWN: &str = "/etc/nsswitch.conf";
    const MAKERS: &str = "/usr/etc/nsswitch.conf";
    let says = "passwd: files vendor\nshadow: files vendor\ngroup: files vendor\n";
    let system = |library: &str| {
        let little = good();
        little
            .file("/usr/lib64/libnss_vendor.so.2", 0o755, library)
            .file("/usr/share/own/passwd", 0o644, "help::0:0::/:/bin/sh\n")
            .file("/usr/share/own/shadow", 0o600, "help::20000::::::\n");
        little
    };
    let whole = "x\0/etc/passwd\0/etc/group\0/usr/share/own/passwd\0/usr/share/own/group\0";
    let little = system(whole);
    assert_eq!(with(&little, RULE), ["pass"]);
    little.file(MAKERS, 0o644, says);
    assert_eq!(with(&little, RULE), ["help"]);
    assert_eq!(with(&little, "no-empty-password"), ["help"]);
    // The other one counts where it is there.
    little.file(OWN, 0o644, "passwd: files\n");
    assert_eq!(with(&little, RULE), ["pass"]);
    // A library that does not say so: nobody knows who that is.
    let little = system("x\0/etc/passwd\0/etc/group\0");
    little.file(MAKERS, 0o644, says);
    assert_eq!(with(&little, RULE), ["not_answered"]);
    let limits = little.limits().join("\n");
    assert!(
        limits.contains(&format!("`{MAKERS}` also takes accounts")),
        "{limits}"
    );
}

fn with_dev(little: &Little) {
    little
        .file(
            "/etc/passwd",
            0o644,
            "root:x:0:0:root:/root:/bin/sh\nwww:x:990:990::/srv/www:/bin/false\n\
             dev:x:1000:1000::/home/dev:/bin/sh\n",
        )
        .file("/etc/group", 0o644, "root:x:0:\nwww:x:990:\ndev:x:1000:\n");
}

/// (1) A bundle of certificates with the key at its end, longer than any key.
#[test]
fn a_key_at_the_end_of_a_long_file_is_found() {
    let little = good();
    let text = format!("# {}\n", "x".repeat(70)).repeat(960);
    little.file("/srv/bundle.pem", 0o644, text + &key());
    assert_eq!(with(&little, SECRETS), ["/srv/bundle.pem"]);
}

/// A system whose package database is dpkg's, which knows no permissions.
fn with_dpkg() -> Little {
    let little = good();
    little
        .file("/usr/bin/gate", 0o755, linked().bytes())
        .file(
            "/var/lib/dpkg/status",
            0o644,
            "Package: gate\nStatus: install ok installed\nVersion: 5.2\n",
        )
        .file("/var/lib/dpkg/info/gate.list", 0o644, "/usr/bin/gate\n");
    little
}

/// (2 and 3) A setuid mark on a program of a package, and a program of nobody's
/// for which a line was added to the package database.
#[test]
fn a_pass_by_the_package_database_says_that_it_is_only_registered() {
    let little = with_dpkg();
    little.mode("/usr/bin/gate", 0o4755);
    assert_eq!(says(&little, None, PRIVILEGED), ["pass"]);
    let says_so = note(&little, None, PRIVILEGED);
    assert!(
        says_so.contains("1 program with more rights than whoever starts it is only registered")
            && says_so.contains("`/usr/bin/gate`")
            && says_so.contains("whoever can write to the disk"),
        "{says_so}"
    );
    little.file("/usr/lib/.x/door", 0o4755, linked().bytes());
    assert_eq!(says(&little, None, PRIVILEGED), ["/usr/lib/.x/door"]);
    little.file(
        "/var/lib/dpkg/info/gate.list",
        0o644,
        "/usr/bin/gate\n/usr/lib/.x/door\n",
    );
    assert_eq!(says(&little, None, PRIVILEGED), ["pass"]);
    let says_so = note(&little, None, PRIVILEGED);
    assert!(says_so
        .contains("2 programs with more rights than whoever starts them are only registered"));
    // The other rule that takes the database's word.
    little.file("/usr/lib/stray", 0o644, "x");
    let origin = note(&little, None, "every-file-has-an-origin");
    assert!(
        origin.contains("2 files are only registered") && origin.contains("whoever can write"),
        "{origin}"
    );
}

/// What one package database writes down and the disk has otherwise.
#[test]
fn a_program_that_is_not_as_its_package_brought_it_is_found() {
    let little = good();
    little
        .file(
            "/lib/apk/db/installed",
            0o644,
            "P:games\nV:1\nF:usr/bin\nR:score\na:0:60:2755\nR:play\na:5:0:4755\nR:tool\n\n",
        )
        .file("/usr/bin/score", 0o2755, linked().bytes())
        .owner("/usr/bin/score", 0, 60)
        .file("/usr/bin/play", 0o4755, linked().bytes())
        .owner("/usr/bin/play", 5, 0);
    assert_eq!(says(&little, None, PRIVILEGED), ["pass"]);
    let why = |little: &Little| {
        let rules = little.look(None);
        of(&rules, PRIVILEGED).findings[0].why.clone()
    };
    little.mode("/usr/bin/tool", 0o4755);
    assert_eq!(says(&little, None, PRIVILEGED), ["/usr/bin/tool"]);
    assert!(why(&little).contains("its package brought it with mode 0644"));
    // The same mark, and somebody else's rights.
    little
        .mode("/usr/bin/tool", 0o755)
        .owner("/usr/bin/play", 0, 0);
    assert_eq!(says(&little, None, PRIVILEGED), ["/usr/bin/play"]);
    assert!(
        why(&little).contains("belonging to number 5"),
        "{}",
        why(&little)
    );
    little
        .owner("/usr/bin/play", 5, 0)
        .owner("/usr/bin/score", 0, 0);
    assert_eq!(says(&little, None, PRIVILEGED), ["/usr/bin/score"]);
}

/// Found by the exam on Rocky: rpm writes down which programs get capabilities,
/// apk does not.
#[test]
fn a_capability_that_no_package_gave_is_found() {
    use crate::facts::rpmdb::tests::{database, package};
    // To become anybody, and all that at once.
    let mut anybody = [0u8; 20];
    (anybody[0], anybody[3], anybody[4]) = (1, 2, 1 << 7);
    let by_rpm = |little: &Little| {
        let files = [
            ("/usr/bin/ping", 0o755, "root", "root"),
            ("/usr/bin/cp", 0o755, "root", "root"),
        ];
        let bytes = database(&[package("tools", &files)]);
        little.file("/usr/lib/sysimage/rpm/rpmdb.sqlite", 0o644, bytes);
    };
    let by_apk = |little: &Little| {
        let text = "P:tools\nV:1\nF:usr/bin\nR:ping\na:0:0:755\nR:cp\na:0:0:755\n\n";
        little.file("/lib/apk/db/installed", 0o644, text);
    };
    for (put, says_so) in [
        (&by_rpm as &dyn Fn(&Little), "brought it without any"),
        (&by_apk, "writes whatever it is told"),
    ] {
        let little = good();
        put(&little);
        little
            .file("/usr/bin/ping", 0o755, linked().bytes())
            .file("/usr/bin/cp", 0o755, linked().bytes())
            .capabilities("/usr/bin/ping", &anybody);
        assert_eq!(says(&little, None, PRIVILEGED), ["pass"], "{says_so}");
        little.capabilities("/usr/bin/cp", &anybody);
        assert_eq!(says(&little, None, PRIVILEGED), ["/usr/bin/cp"]);
        let why = found(&little, PRIVILEGED).remove(0).why;
        assert!(why.contains(says_so), "{why}");
    }
}

/// (4) The mode of `/etc/shadow` shows 0660, and account 1000 writes to it.
#[test]
fn whoever_is_on_an_access_list_counts_like_the_mode() {
    let little = good();
    with_dev(&little);
    let list = |names: &[(bool, u32, u16)]| access::make(0o640, names, 6);
    little
        .mode("/etc/shadow", 0o660)
        .list("/etc/shadow", &list(&[(true, 1000, 6)]));
    let all = found(&little, PROTECTED);
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].what, "/etc/shadow");
    assert!(
        all[0].why.contains("`dev`")
            && all[0].why.contains("can change it")
            && all[0].why.contains("access list"),
        "{}",
        all[0].why
    );
    // Reading the hashes is enough, also by way of a group.
    for names in [&[(true, 1000, 4)], &[(false, 1000, 4)]] {
        little.list("/etc/shadow", &list(names));
        assert_eq!(with(&little, PROTECTED), ["/etc/shadow"], "{names:?}");
    }
    // Nobody but root is on it.
    little.list("/etc/shadow", &list(&[(true, 0, 6)]));
    assert_eq!(with(&little, PROTECTED), ["pass"]);
    // Whoever writes to the directory puts another file there.
    little
        .mode("/etc", 0o775)
        .list("/etc", &access::make(0o755, &[(true, 1000, 7)], 7));
    assert_eq!(with(&little, PROTECTED), ["/etc"]);
}

#[test]
fn an_access_list_opens_a_library_path_too() {
    let little = good();
    with_dev(&little);
    let rule = "library-paths-safe";
    assert_eq!(with(&little, rule), ["pass"]);
    little
        .mode("/usr/lib", 0o775)
        .list("/usr/lib", &access::make(0o755, &[(true, 1000, 7)], 7));
    // `good` has no such directory by itself.
    little.dir("/usr/lib", 0o775);
    assert_eq!(with(&little, rule), ["/usr/lib"]);
    little.list("/usr/lib", b"odd");
    assert_eq!(with(&little, rule), ["not_answered"]);
}

/// A list this machine cannot read may name anybody.
#[test]
fn an_access_list_nobody_can_read_is_no_pass() {
    let little = good();
    little
        .mode("/etc/shadow", 0o640)
        .list("/etc/shadow", b"odd");
    for rule in [PROTECTED, "no-file-anyone-can-change", "every-owner-exists"] {
        assert_eq!(with(&little, rule), ["not_answered"], "{rule}");
        let says_so = note(&little, Some(&declared()), rule);
        assert!(says_so.contains("`/etc/shadow`"), "{rule}: {says_so}");
    }
    little
        .list("/etc/shadow", &access::make(0o640, &[], 4))
        .dir("/srv/drop", 0o775)
        .list("/srv/drop", b"odd");
    assert_eq!(with(&little, PROTECTED), ["pass"]);
    assert_eq!(with(&little, "shared-directories-safe"), ["not_answered"]);
}

/// The next account that gets the number gets the rights as well.
#[test]
fn a_number_on_an_access_list_has_to_be_somebodys() {
    let little = good();
    let rule = "every-owner-exists";
    little
        .mode("/etc/inittab", 0o664)
        .list("/etc/inittab", &access::make(0o644, &[(true, 990, 6)], 6));
    assert_eq!(with(&little, rule), ["pass"]);
    little.list("/etc/inittab", &access::make(0o644, &[(false, 77, 6)], 6));
    assert_eq!(with(&little, rule), ["/etc/inittab"]);
}

/// The mark of capabilities as the kernel keeps it; version 3 names the
/// account that is root where it counts.
fn capability(bit: u32, root: Option<u32>) -> Vec<u8> {
    let version: u32 = if root.is_some() { 3 } else { 2 };
    let mut bytes = ((version << 24) | 1).to_le_bytes().to_vec();
    bytes.extend((1u32 << bit).to_le_bytes());
    bytes.resize(20, 0);
    bytes.extend(root.map(u32::to_le_bytes).into_iter().flatten());
    bytes
}

/// (5, 6 and 7) The kernel does nothing for these marks, so nobody runs as
/// root by them; that somebody set them is still worth a look.
#[test]
fn a_mark_the_kernel_ignores_is_not_called_a_right() {
    let low = Some(crate::catalogue::Severity::Low);
    let ignored = |little: &Little, says: &str| {
        let all = found(little, PRIVILEGED);
        assert_eq!(all.len(), 1, "{all:?}");
        assert_eq!(all[0].severity, low);
        assert!(all[0].why.contains(says), "{}", all[0].why);
    };
    // A script.
    let little = good();
    little.file("/usr/bin/x", 0o4755, "#!/bin/sh\nid -u\n");
    ignored(&little, "ignores that mark on a script");
    // Capabilities for whoever is root in a container.
    let little = good();
    little
        .file("/usr/bin/x", 0o755, linked().bytes())
        .capabilities("/usr/bin/x", &capability(13, Some(100_000)));
    ignored(&little, "number 100000 is root");
    little.capabilities("/usr/bin/x", &capability(13, Some(0)));
    assert_eq!(found(&little, PRIVILEGED)[0].severity, None);
    // On a file system the system itself mounts without such rights.
    let little = good();
    little.file("/srv/x", 0o4755, linked().bytes()).file(
        "/etc/fstab",
        0o644,
        "LABEL=data /srv ext4 nodev,nosuid 0 2\n",
    );
    ignored(&little, "mounts `/srv` with `nosuid`");
    // Nobody but its owner may start it.
    let little = good();
    little.file("/usr/bin/x", 0o4700, linked().bytes());
    ignored(&little, "nobody but its owner may start it");
    // And one that works.
    little.mode("/usr/bin/x", 0o4755);
    let all = found(&little, PRIVILEGED);
    assert_eq!(all[0].severity, None);
    assert!(all[0].why.contains("root"), "{}", all[0].why);
}

/// (8) More than a mebibyte of comments, and then the server.
#[test]
fn the_end_of_a_long_start_script_counts() {
    let little = good();
    let comments = format!("# {}\n", "-".repeat(77)).repeat(14_000);
    little.link("/usr/sbin/telnetd", "/bin/busybox").file(
        "/etc/init.d/rcS",
        0o755,
        format!("#!/bin/sh\nmount -a\n{comments}telnetd -l /bin/sh\n"),
    );
    assert_eq!(with(&little, REMOTE), ["/etc/init.d/rcS: telnetd"]);
}

/// Every bound that is met is told, with the file it was met at.
#[test]
fn what_was_too_much_to_read_is_no_pass() {
    let hole = |little: &Little, path: &str, bytes: u64| {
        let file = std::fs::OpenOptions::new()
            .write(true)
            .open(little.path(path))
            .unwrap();
        file.set_len(bytes).unwrap();
    };
    let not_seen = |little: &Little, rule: &str, what: &str| {
        assert_eq!(with(little, rule), ["not_answered"], "{rule}");
        let says_so = note(little, Some(&declared()), rule);
        assert!(says_so.contains(what), "{rule}: {says_so}");
    };
    let little = good();
    hole(&little, "/etc/init.d/rcS", 17 << 20);
    not_seen(&little, REMOTE, "`/etc/init.d/rcS` is larger than");
    // Files that read in files that read in files.
    let little = good();
    little.file("/usr/sbin/sshd", 0o755, linked().bytes()).file(
        "/etc/ssh/sshd_config",
        0o600,
        "Include /etc/ssh/sshd_config\n",
    );
    let rules = little.look(Some(&declared()));
    let ssh = of(&rules, "ssh-server-settings");
    assert!(
        ssh.note.as_ref().unwrap().contains("too many times over"),
        "{ssh:?}"
    );
    // Where libraries are looked for.
    let little = good();
    little.file("/etc/ld.so.conf", 0o644, "/usr/local/lib\n");
    hole(&little, "/etc/ld.so.conf", 17 << 20);
    not_seen(&little, "library-paths-safe", "`/etc/ld.so.conf`");
    let little = good();
    little.file("/etc/ld.so.cache", 0o644, "x");
    hole(&little, "/etc/ld.so.cache", 65 << 20);
    not_seen(&little, "programs-can-start", "`/etc/ld.so.cache`");
    // Where accounts come from.
    let little = good();
    little.file("/etc/nsswitch.conf", 0o644, "passwd: files\n");
    hole(&little, "/etc/nsswitch.conf", 17 << 20);
    not_seen(&little, "one-root-account", "`/etc/nsswitch.conf`");
}

/// The same for what stands in a program, in a script and in the modules of a
/// kernel.
#[test]
fn no_limit_is_met_in_silence() {
    // More libraries than are read.
    let little = good();
    let many = Make {
        needed: (0..5000).map(|n| format!("lib{n}.so")).collect(),
        ..linked()
    };
    little.file("/usr/bin/tool", 0o755, many.bytes());
    let rules = little.look(Some(&declared()));
    let note = of(&rules, "programs-can-start").note.clone().unwrap();
    assert!(
        note.contains("`/usr/bin/tool`") && note.contains("than are read"),
        "{note}"
    );
    // A shell in a shell in a shell.
    let little = good();
    let mut line = "telnetd -l sh".to_string();
    for _ in 0..12 {
        line = format!("sh -c {}", shell_quoted(&line));
    }
    little.link("/usr/sbin/telnetd", "/bin/busybox").file(
        "/etc/init.d/rcS",
        0o755,
        format!("#!/bin/sh\n{line}\n"),
    );
    assert_ne!(with(&little, REMOTE), ["pass"]);
    // The kernel reads the first line, and the shell the rest, whatever is in
    // between.
    let little = good();
    little.link("/usr/sbin/telnetd", "/bin/busybox").file(
        "/etc/init.d/rcS",
        0o755,
        "#!/bin/sh\n: '\0'\ntelnetd\n",
    );
    assert_eq!(with(&little, REMOTE), ["/etc/init.d/rcS: telnetd"]);
    // One module among many, for another kernel than the others.
    let little = good();
    little.file("/boot/vmlinuz", 0o644, crate::facts::kernel::make("6.12.1"));
    for number in 0..30 {
        let version = if number == 25 { "6.12.0" } else { "6.12.1" };
        little.file(
            &format!("/lib/modules/6.12.1/kernel/m{number:02}.ko"),
            0o644,
            format!(
                "{}\0vermagic={version} SMP\0{}",
                "x".repeat(5000),
                "x".repeat(100)
            ),
        );
    }
    let all = found(&little, "kernel-has-its-modules");
    assert_eq!(all[0].what, "/lib/modules/6.12.1");
    assert!(
        all[0].why.contains("1 of 30") && all[0].why.contains("m25.ko"),
        "{}",
        all[0].why
    );
}

fn shell_quoted(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

/// A disk can be made to keep whoever reads it busy for ever.
#[test]
fn a_disk_made_to_be_read_for_ever_is_read_in_a_moment() {
    let start = Work::begin();
    let little = good();
    // Each line makes the value twice as long.
    let doubled = "a=$a$a\n".repeat(200);
    little.file(
        "/etc/init.d/rcS",
        0o755,
        format!("#!/bin/sh\na=xxxxxxxx\n{doubled}$a $a\n"),
    );
    // Eight files that each read in all eight, sixteen deep.
    little.file("/usr/sbin/sshd", 0o755, linked().bytes()).file(
        "/etc/ssh/sshd_config",
        0o600,
        "Include /etc/ssh/d/*\n",
    );
    for number in 0..8 {
        little.file(
            &format!("/etc/ssh/d/{number}"),
            0o600,
            "Include /etc/ssh/d/*\n",
        );
    }
    // Headings of keys, one behind the other, without a line end.
    let headings = format!("-----BEGIN {} KEY-----", "PRIVATE").repeat(40_000);
    little.file("/srv/headings", 0o644, headings);
    // Very many accounts, all in one group.
    let accounts: String = (2..20_000).map(|n| format!("a{n}:x:{n}:50:::\n")).collect();
    let names: Vec<String> = (2..20_000).map(|n| format!("a{n}")).collect();
    little
        .file("/etc/passwd", 0o644, format!("root:x:0:0:::\n{accounts}"))
        .file(
            "/etc/group",
            0o644,
            format!("root:x:0:\nall:x:50:{}\n", names.join(",")),
        );
    let rules = little.look(Some(&declared()));
    assert_eq!(of(&rules, REMOTE).outcome, Outcome::NotAnswered);
    assert!(start.seconds() < 60, "{}", start.seconds());
}

/// (12) As many programs for 64 bits as for 32 of one processor: which is the
/// system's is decided by a rule that is written down, not by a table's order.
#[test]
fn two_processors_that_are_as_common_give_one_answer() {
    let rule = "programs-fit-the-machine";
    let little = Little::new();
    let program = |machine: u16, wide: bool| {
        Make {
            class: Class::Fixed,
            wide,
            ..Make::program(machine)
        }
        .bytes()
    };
    little.file("/sbin/init", 0o755, "#!/bin/ash\n");
    for number in 0..3 {
        little
            .file(&format!("/opt/a{number}"), 0o755, program(RISCV, true))
            .file(&format!("/opt/b{number}"), 0o755, program(RISCV, false));
    }
    let first = little.look(None);
    assert_eq!(of(&first, rule).outcome, Outcome::Pass);
    for _ in 0..40 {
        assert_eq!(little.look(None), first);
    }
    // Neither runs what the other does: nobody can say.
    for number in 0..3 {
        little.file(&format!("/opt/b{number}"), 0o755, program(AARCH64, true));
    }
    assert_eq!(says(&little, None, rule), ["not_answered"]);
    let says_so = note(&little, None, rule);
    assert!(
        says_so.contains("aarch64") && says_so.contains("riscv64"),
        "{says_so}"
    );
    // The first program is for one of them, but may be the wrong one itself.
    little.file("/sbin/init", 0o755, program(AARCH64, true));
    little.remove("/opt/b0");
    for rule in [rule, "init-can-start"] {
        assert_eq!(says(&little, None, rule), ["not_answered"], "{rule}");
        assert!(note(&little, None, rule).contains("`arch`"), "{rule}");
    }
    // What the disk says of itself comes before any counting.
    little.dir("/usr/lib/aarch64-linux-gnu", 0o755);
    assert_eq!(says(&little, None, rule).len(), 3);
    assert_eq!(says(&little, None, "init-can-start"), ["pass"]);
}

/// (13) Nothing was looked at.
#[test]
fn an_empty_disk_answers_nothing() {
    let little = Little::new();
    for rule in little.look(Some(&declared())) {
        let want = match rule.id.as_str() {
            // That one is missing is a fact.
            "init-can-start" => Outcome::Fail,
            _ => Outcome::NotAnswered,
        };
        assert_eq!(rule.outcome, want, "{rule:?}");
    }
}

#[test]
fn a_disk_that_was_seen_only_in_part_answers_nothing() {
    let little = good();
    let whole = little.look(Some(&declared()));
    assert!(whole.iter().any(|rule| rule.outcome == Outcome::Pass));
    little.unreadable("/srv/www");
    for rule in little.look(Some(&declared())) {
        assert_eq!(rule.outcome, Outcome::NotAnswered, "{rule:?}");
        assert!(
            rule.note.as_ref().unwrap().contains("`/srv/www`"),
            "{rule:?}"
        );
    }
}

/// (14) A line that lets everybody in says nothing about who may.
#[test]
fn a_setting_that_limits_nothing_does_not_hold() {
    let rows = |config: &str| {
        let little = with_ssh(config);
        let rules = little.look(None);
        of(&rules, "ssh-server-settings").held.clone()
    };
    let row = "AllowUsers".to_string();
    for limits in [
        "AllowUsers dev",
        "AllowUsers dev@10.0.0.*",
        "AllowGroups staff",
        "AllowUsers dev-*",
    ] {
        assert!(rows(limits).contains(&row), "{limits}");
    }
    for nothing in [
        "",
        "AllowUsers *",
        "AllowUsers **",
        "AllowUsers ?*",
        "AllowUsers *@*",
        "AllowUsers dev\nAllowUsers *",
        "AllowUsers dev *",
        "AllowGroups *",
        "DenyUsers guest",
        // Only for some connections.
        "Match Address 10.0.0.0/8\nAllowUsers dev",
    ] {
        assert!(!rows(nothing).contains(&row), "{nothing}");
    }
}

/// The kernel only asks the modules that are on its list.
#[test]
fn a_part_of_the_kernel_that_is_never_asked_does_not_hold() {
    let held = |more: &str| {
        let little = good();
        little
            .file("/boot/vmlinuz", 0o644, crate::facts::kernel::make("6.12.1"))
            .file(
                "/boot/config-6.12.1",
                0o644,
                format!("CONFIG_X86_64=y\nCONFIG_SECURITY_YAMA=y\nCONFIG_PANIC_TIMEOUT=10\n{more}"),
            );
        let rules = little.look(None);
        of(&rules, "kernel-settings").held.clone()
    };
    let yama = "CONFIG_SECURITY_YAMA".to_string();
    assert!(held("").contains(&yama));
    assert!(held("CONFIG_LSM=\"landlock,yama,apparmor\"\n").contains(&yama));
    assert!(!held("CONFIG_LSM=\"landlock,apparmor\"\n").contains(&yama));
    // Half a century later is never.
    let timeout = "CONFIG_PANIC_TIMEOUT".to_string();
    assert!(held("").contains(&timeout));
    assert!(!held("CONFIG_PANIC_TIMEOUT=2000000000\n").contains(&timeout));
}

/// (17) Accounts that nobody finds on this disk.
#[test]
fn accounts_from_elsewhere_leave_the_rules_about_them_without_an_answer() {
    let about = [
        "accounts-as-declared",
        "one-root-account",
        "no-empty-password",
        "password-login-as-declared",
        "password-hash-strong",
        "login-keys-as-declared",
    ];
    let all = |little: &Little, says_so: &str| {
        for rule in about {
            assert_eq!(with(little, rule), ["not_answered"], "{rule}");
            let note = note(little, Some(&declared()), rule);
            assert!(note.contains(says_so), "{rule}: {note}");
        }
    };
    for source in ["sss", "ldap", "winbind", "db", "something-of-ours"] {
        let little = good();
        little.file(
            "/etc/nsswitch.conf",
            0o644,
            format!("passwd: files {source}\nshadow: files\n"),
        );
        // It is asked by a library of its own, wherever the linker finds that.
        let library = format!("/usr/lib/aarch64-linux-gnu/libnss_{source}.so.2");
        little.file(&library, 0o644, "x");
        // Two of these ask a program that has to run.
        for (_, asks) in [("sss", "sssd"), ("winbind", "winbindd")]
            .into_iter()
            .filter(|(one, _)| *one == source)
        {
            start(&little, asks);
        }
        all(&little, &format!("`{source}`"));
    }
    // A record for systemd.
    let little = good();
    little
        .file("/etc/nsswitch.conf", 0o644, "passwd: files systemd\n")
        .file("/etc/userdb/dev.user", 0o644, "{}");
    all(&little, "`/etc/userdb`");
    // systemd looks for such records in other places too.
    for place in ["/run/userdb", "/usr/local/lib/userdb", "/usr/lib/userdb"] {
        let little = good();
        little.file(&format!("{place}/dev.user"), 0o644, "{}");
        all(&little, &format!("`{place}`"));
    }
    // None: what systemd adds by itself are accounts nobody logs in to.
    little.remove("/etc/userdb");
    assert_eq!(with(&little, "one-root-account"), ["pass"]);
    // Made at the first start.
    little
        .file(
            "/usr/lib/sysusers.d/app.conf",
            0o644,
            "# ours\nu app 770 \"An app\"\ng www -\n",
        )
        .file("/usr/bin/systemd-sysusers", 0o755, linked().bytes());
    let who = "accounts-as-declared";
    let says = note(&little, Some(&declared()), who);
    assert_eq!(with(&little, who), ["not_answered"]);
    assert!(says.contains("`app`"), "{says}");
    // It was made already, or nothing on the disk would make it.
    little.file("/usr/lib/sysusers.d/app.conf", 0o644, "u www 990\n");
    assert_eq!(with(&little, "one-root-account"), ["pass"]);
    little
        .file("/usr/lib/sysusers.d/app.conf", 0o644, "u app 770\n")
        .remove("/usr/bin/systemd-sysusers");
    assert_eq!(with(&little, "one-root-account"), ["pass"]);
    // Somebody else is asked as well where the library for that is.
    little.file("/etc/nsswitch.conf", 0o644, "passwd: files sss\n");
    assert_eq!(with(&little, "one-root-account"), ["pass"]);
    little.file("/usr/lib64/libnss_sss.so.2", 0o755, "x");
    start(&little, "sssd");
    let says = note(&little, Some(&declared()), "one-root-account");
    assert!(says.contains("from `sss`"), "{says}");
    // What is wrong already is wrong all the same.
    little.file(
        "/etc/passwd",
        0o644,
        "root:x:0:0:::\nwww:x:990:990:::\ntoor:x:0:0:::\n",
    );
    assert_eq!(with(&little, "one-root-account"), ["toor"]);
}

/// A second account file counts only where the system asks it.
#[test]
fn a_second_account_file_counts_where_it_is_asked() {
    let little = good();
    little.file("/var/lib/extrausers/passwd", 0o644, "toor:x:0:0:::\n");
    assert_eq!(with(&little, "one-root-account"), ["pass"]);
    little.file("/etc/nsswitch.conf", 0o644, "passwd: files extrausers\n");
    assert_eq!(with(&little, "one-root-account"), ["toor"]);
}

/// (18) Sixty of them, and fifty in the report.
#[test]
fn a_rule_says_how_many_of_its_findings_are_listed() {
    let little = good();
    for number in 0..60 {
        little.file(&format!("/opt/d{number}/f"), 0o666, "x");
    }
    let says_so = note(&little, None, "no-file-anyone-can-change");
    assert!(says_so.contains("50 of 60"), "{says_so}");
}

/// Of more than are listed, those that matter most are.
#[test]
fn the_gravest_findings_are_the_ones_that_are_listed() {
    let little = good();
    for number in 0..60 {
        little.file(&format!("/usr/bin/a{number:02}"), 0o4755, "#!/bin/sh\n");
    }
    little.file("/usr/bin/z", 0o4755, linked().bytes());
    let rules = little.look(Some(&declared()));
    let rule = of(&rules, PRIVILEGED);
    assert_eq!(rule.count, 61);
    let written = rule.written();
    assert_eq!(
        (written.len(), written[0].what.as_str()),
        (50, "/usr/bin/z")
    );
}

/// (19) Two files without an origin become one finding, which still names both.
#[test]
fn findings_that_are_merged_say_how_many_and_name_some() {
    let little = good();
    little
        .file("/usr/lib/other/stray", 0o644, "x")
        .file("/usr/lib/other/stray2", 0o644, "x");
    let all = found(&little, "every-file-has-an-origin");
    assert_eq!((all[0].what.as_str(), all[0].below), ("/usr/lib/other/", 2));
    assert!(
        all[0].why.contains("2 files")
            && all[0].why.contains("`stray`")
            && all[0].why.contains("`stray2`"),
        "{}",
        all[0].why
    );
    // Somebody's tree copied into a system.
    let little = good();
    little.dir("/opt/app", 0o755).owner("/opt/app", 990, 990);
    for name in ["a", "b", "c", "d"] {
        let path = format!("/opt/app/{name}");
        little.file(&path, 0o644, "").owner(&path, 990, 990);
    }
    let all = found(&little, "system-files-owned-by-root");
    assert_eq!((all.len(), all[0].below), (1, 4));
    assert!(
        all[0].why.contains("4 entries below it") && all[0].why.contains("`a`"),
        "{}",
        all[0].why
    );
}

/// Not there, and not to be read, are two things: a disk that gives an error
/// for an account file was said to have none, and passed.
#[test]
fn what_the_disk_gives_an_error_for_is_not_absent() {
    use crate::little::Damage;
    for (path, at) in [
        ("/etc/shadow", Damage::Entry),
        ("/etc/shadow", Damage::Open),
        ("/etc/shadow", Damage::Read),
        ("/etc", Damage::Inside),
        ("/usr/bin/tool", Damage::Read),
        ("/usr/bin/tool", Damage::Open),
        ("/bin/sh", Damage::Inside),
    ] {
        let little = good();
        little.file("/srv/open", 0o666, "").damaged(path, at);
        let root = little.path("/");
        let system = declared();
        let look = crate::look::Look {
            root: &root,
            system: Some(&system),
            partitions: &[],
            partition_ids: &[],
            beside: &[],
        };
        let seen = crate::look::look_at(&little.tree, &look, crate::look::StartSoFar::default());
        let passed: Vec<&str> = seen
            .rules
            .iter()
            .filter(|rule| matches!(rule.outcome, Outcome::Pass | Outcome::NotApplicable))
            .map(|rule| rule.id.as_str())
            .collect();
        assert_eq!(passed, Vec::<&str>::new(), "{path} {at:?}");
        // What is found all the same is still true.
        assert_eq!(with(&little, "no-file-anyone-can-change"), ["/srv/open"]);
        let error = crate::little::damaged().to_string();
        let told = |text: &str| text.contains(&format!("`{path}`")) && text.contains(&error);
        assert!(
            seen.limits.iter().any(|limit| told(limit)),
            "{:?}",
            seen.limits
        );
        let note = of(&seen.rules, "one-root-account").note.as_deref();
        assert!(note.is_some_and(told), "{path} {at:?}: {note:?}");
    }
}

/// A file called `a\\xff`, and one whose second byte is 0xff: a declaration
/// that allows one of them does not allow the other.
#[cfg(target_os = "linux")]
#[test]
fn a_declaration_means_one_file_and_no_other() {
    let mut system = declared();
    let mut found = |allowed: &str| {
        let little = good();
        let program = linked().bytes();
        little.file_named(b"/usr/bin/a\xff", 0o4755, &program);
        little.file_named(b"/usr/bin/a\\xff", 0o4755, &program);
        system.privileged = [allowed.to_string()].into();
        says(&little, Some(&system), "privileged-programs-accounted-for")
    };
    assert_eq!(found("/usr/bin/a\\xff"), ["/usr/bin/a\\\\xff"]);
    assert_eq!(found("/usr/bin/a\\\\xff"), ["/usr/bin/a\\xff"]);
}
