use super::files::allowed;
use super::*;
use crate::facts::kernel::make;

const STRONG: &str = "$6$saltsalt$hash";
const KEY: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIEFsbExldHRlcnNBcmVNYWRlVXA me\n";

fn passwd(little: &Little, lines: &str) {
    little.file(
        "/etc/passwd",
        0o644,
        format!("root:x:0:0:root:/root:/bin/sh\nwww:x:990:990::/srv/www:/bin/false\n{lines}"),
    );
}

fn shadow(little: &Little, lines: &str) {
    little.file("/etc/shadow", 0o600, lines);
}

fn declared_with(accounts: serde_json::Value) -> SystemDeclaration {
    let mut system = declared();
    system.accounts = serde_json::from_value(accounts).unwrap();
    system
}

#[test]
fn an_account_nobody_declared_is_found() {
    let little = good();
    let rule = "accounts-as-declared";
    assert_eq!(with(&little, rule), ["pass"]);
    passwd(&little, "dev:x:1000:1000:::\nwww:x:991:990:::\n");
    assert_eq!(with(&little, rule), ["dev", "www"]);
    passwd(&little, "+::::::\n");
    assert_eq!(with(&little, rule), ["+"]);
    // Declared, and gone: that is no account too many.
    little.file("/etc/passwd", 0o644, "root:x:0:0:::\n");
    let rules = little.look(Some(&declared()));
    assert_eq!(of(&rules, rule).outcome, Outcome::Pass);
    assert!(of(&rules, rule).note.as_ref().unwrap().contains("`www`"));
}

#[test]
fn a_second_root_is_found_however_it_is_written() {
    let little = good();
    let rule = "one-root-account";
    assert_eq!(with(&little, rule), ["pass"]);
    passwd(
        &little,
        "svc:x:0:0:::\ntoor:x:00:0:::\nodd:x::0:::\nbig:x:4294967296:0:::\n",
    );
    assert_eq!(with(&little, rule), ["svc", "toor", "odd", "big"]);
}

/// `newuidmap` gives whoever starts it the numbers of his range: with 0 in it
/// he is root. A mistake of `useradd` once wrote such lines by itself, with a
/// count of 0, and the programs of that time took that for every number.
#[test]
fn a_range_with_zero_in_it_makes_another_root() {
    let rule = "one-root-account";
    let program = || linked().bytes();
    let with_range = |file: &str, line: &str| {
        let little = good();
        little
            .file(file, 0o644, format!("root:100000:65536\n{line}\n"))
            .file("/usr/bin/newuidmap", 0o4755, program())
            .file("/usr/bin/newgidmap", 0o4755, program());
        little
    };
    for (line, who) in [
        ("www:0:65536", "www"),
        ("990:0:1", "www"),
        ("www:0x0:010", "www"),
        ("www:00:1:more", "www"),
        ("www:0:0", "www"),
        // Nobody is called so yet.
        ("later:0:65536", "later"),
        ("1500:0:65536", "number 1500"),
    ] {
        let little = with_range("/etc/subuid", line);
        assert_eq!(with(&little, rule), [who], "{line}");
        let says = why(&little, rule);
        assert!(says.contains("it is root whenever it wants"), "{says}");
        assert_eq!(says.contains("4.20"), line == "www:0:0", "{says}");
        assert_eq!(says.contains("yet"), who != "www", "{says}");
    }
    let little = with_range("/etc/subgid", "www:0:65536");
    assert_eq!(with(&little, rule), ["www"]);
    assert!(why(&little, rule).contains("in that group"));
    for line in [
        "www:100000:65536",
        "www:1:65535",
        "www:5:0",
        // What is root's already.
        "root:0:65536",
        "0:0:65536",
        // No line that these programs take.
        "www:0:",
        "www::1",
        "www:0",
        ":0:1",
        "www:0:many",
        " www",
    ] {
        for file in ["/etc/subuid", "/etc/subgid"] {
            assert_eq!(with(&with_range(file, line), rule), ["pass"], "{line}");
        }
    }
}

/// Without a program that hands the numbers out, and that has the right to,
/// nothing goes by such a line.
#[test]
fn a_range_counts_only_where_a_program_hands_it_out() {
    let rule = "one-root-account";
    let little = good();
    little.file("/etc/subuid", 0o644, "www:0:65536\n");
    let passes = |little: &Little| {
        assert_eq!(with(little, rule), ["pass"]);
        let rules = little.look(Some(&declared()));
        let note = of(&rules, rule).note.clone().unwrap_or_default();
        assert!(
            note.contains("`newuidmap`") && note.contains("`www`"),
            "{note}"
        );
    };
    passes(&little);
    little.file("/usr/bin/newuidmap", 0o755, linked().bytes());
    passes(&little);
    // Since 5.12 the kernel wants one more right for the number 0.
    let given = |bits: &[u32]| {
        let little = little.copy();
        little.capabilities("/usr/bin/newuidmap", &allowed(bits));
        little
    };
    const SETUID: u32 = 7;
    const SETFCAP: u32 = 31;
    assert_eq!(with(&given(&[SETUID, SETFCAP]), rule), ["www"]);
    assert!(why(&given(&[SETUID]), rule).contains("unless the kernel is 5.12 or newer"));
    let with_kernel = |release: &str| {
        let little = given(&[SETUID]);
        little.file("/boot/vmlinuz", 0o644, make(release));
        little
    };
    assert_eq!(with(&with_kernel("4.18.0"), rule), ["www"]);
    assert!(!why(&with_kernel("4.18.0"), rule).contains("unless"));
    passes(&with_kernel("6.12.1"));
    // What keeps everybody from making the namespace it takes.
    let little = little.copy();
    little.mode("/usr/bin/newuidmap", 0o4755).file(
        "/etc/sysctl.d/x.conf",
        0o644,
        "user.max_user_namespaces = 0\n",
    );
    let says = why(&little, rule);
    assert!(
        says.contains("All that keeps it from that is `user.max_user_namespaces = 0` in"),
        "{says}"
    );
}

/// The ranges can be asked from somewhere else.
#[test]
fn ranges_of_a_directory_service_leave_no_answer() {
    let rule = "one-root-account";
    let little = good();
    little
        .file("/etc/subuid", 0o644, "www:0:65536\n")
        .file("/usr/bin/newuidmap", 0o4755, linked().bytes())
        .file("/etc/nsswitch.conf", 0o644, "passwd: files\nsubid: sss\n");
    // Without its library the programs go by the files.
    assert_eq!(with(&little, rule), ["www"]);
    little.file(
        "/usr/lib/libsubid_sss.so",
        0o755,
        library("libsubid_sss.so").bytes(),
    );
    assert_eq!(with(&little, rule), ["not_answered"]);
    little.file("/etc/nsswitch.conf", 0o644, "subid: files\n");
    assert_eq!(with(&little, rule), ["www"]);
}

#[test]
fn an_empty_password_is_found_in_both_files() {
    let little = good();
    let rule = "no-empty-password";
    assert_eq!(with(&little, rule), ["pass"]);
    passwd(&little, "a:x:1:1:::\nb::2:2:::\nc:x:3:3:::\n");
    shadow(&little, "root:!:::::::\na::::::::\ngone::::::::\n");
    assert_eq!(with(&little, rule), ["a", "b"]);
    little.link("/etc/shadow", "/run/shadow");
    assert_eq!(with(&little, "password-login-as-declared"), ["b"]);
    passwd(&little, "");
    assert_eq!(with(&little, rule), ["not_answered"]);
}

#[test]
fn a_password_that_works_has_to_be_declared() {
    let little = good();
    let rule = "password-login-as-declared";
    assert_eq!(with(&little, rule), ["pass"]);
    shadow(
        &little,
        &format!("root:{STRONG}:::::::\nwww:!{STRONG}:::::::\n"),
    );
    assert_eq!(with(&little, rule), ["root"]);
    assert!(why(&little, rule).contains("gives it no login"));
    let key = declared_with(json!({"root": {"uid": 0, "login": "key"}, "www": {"uid": 990}}));
    assert_eq!(says(&little, Some(&key), rule), ["root"]);
    let word = declared_with(json!({"root": {"uid": 0, "login": "password"}, "www": {"uid": 990}}));
    assert_eq!(says(&little, Some(&word), rule), ["pass"]);
}

#[test]
fn a_quick_hash_is_found_also_behind_a_lock() {
    let little = good();
    let rule = "password-hash-strong";
    shadow(&little, &format!("root:{STRONG}:::::::\n"));
    assert_eq!(with(&little, rule), ["pass"]);
    shadow(
        &little,
        "root:!$1$salt$hash:::::::\nwww:ab0123456789.:::::::\n",
    );
    little.file("/etc/gshadow", 0o600, "www:$1$salt$hash::\n");
    assert_eq!(with(&little, rule), ["root", "www", "group www"]);
}

/// Who asked for less work than `crypt` does by itself has hashes that are
/// tried out quickly.
#[test]
fn a_hash_with_little_work_is_quick() {
    let rule = "password-hash-strong";
    const REST: &str = "abcdefghijklmnopqrstuuN9qo8uLOickgx2ZMRZoMyeIjZAgcfl7";
    let kept = |field: &str| {
        let little = good();
        shadow(&little, &format!("root:{field}:::::::\n"));
        little
    };
    for quick in [
        format!("$2b$04${REST}"),
        format!("$2a$04${REST}"),
        "$6$rounds=1000$salt$hash".to_string(),
        "$5$rounds=4999$salt$hash".to_string(),
        "$sm3$rounds=1000$salt$hash".to_string(),
    ] {
        assert_eq!(with(&kept(&quick), rule), ["root"], "{quick}");
        assert!(why(&kept(&quick), rule).contains("only"), "{quick}");
    }
    for slow in [
        format!("$2b$05${REST}"),
        format!("$2y$12${REST}"),
        "$6$rounds=5000$salt$hash".to_string(),
        "$sm3$salt$hash".to_string(),
        "$sm3y$j9T$salt$hash".to_string(),
        "$y$j75$salt$hash".to_string(),
    ] {
        assert_eq!(with(&kept(&slow), rule), ["pass"], "{slow}");
    }
}

/// Somebody wrote the password itself where its hash belongs: it opens nothing,
/// and whoever reads the file has it. The report does not repeat it.
#[test]
fn a_password_that_is_no_hash_is_found_and_not_shown() {
    let rule = "password-hash-strong";
    for word in [
        "hunter2",
        "$xyzzy$1",
        "$xyzzy$1$2",
        "_low",
        "two words",
        "$6$",
        "toor",
    ] {
        let little = good();
        shadow(&little, &format!("root:{word}:::::::\nwww:!:::::::\n"));
        assert_eq!(with(&little, rule), ["root"], "{word}");
        let says = why(&little, rule);
        assert!(says.contains("not a hash of any known kind"), "{says}");
        let rules = little.look(Some(&declared()));
        let all = serde_json::to_string(&rules).unwrap();
        let part = word.trim_matches('$').split('$').next().unwrap();
        assert!(part == "6" || !all.contains(part), "{word}: {all}");
        // It opens nothing.
        assert_eq!(with(&little, "password-login-as-declared"), ["pass"]);
    }
    // Where everybody reads it, and for a group.
    let little = good();
    passwd(&little, "old:hunter2:5:5:::\n");
    little.file("/etc/gshadow", 0o600, "www:hunter2::\n");
    assert_eq!(with(&little, rule), ["old", "group www"]);
    // Words for "no password", and what tools write behind a mark.
    for word in [
        "x",
        "*",
        "!",
        "!!",
        "!*",
        "*LK*",
        "NP",
        "!locked",
        "!unprovisioned",
        "",
    ] {
        let little = good();
        shadow(&little, &format!("root:{word}:::::::\nwww:!:::::::\n"));
        assert_eq!(with(&little, rule), ["pass"], "{word}");
    }
}

/// A hash can be that of the empty password. Nobody tries that here, and the
/// answer says so.
#[test]
fn a_hash_of_nothing_is_not_known_for_one() {
    let rule = "no-empty-password";
    let note = |little: &Little| {
        let rules = little.look(None);
        assert_eq!(of(&rules, rule).outcome, Outcome::Pass);
        of(&rules, rule).note.clone().unwrap_or_default()
    };
    let little = good();
    assert_eq!(note(&little), "");
    shadow(&little, &format!("root:{STRONG}:::::::\nwww:!:::::::\n"));
    assert!(note(&little).contains("was not tried"), "{}", note(&little));
}

#[test]
fn account_files_are_roots_alone() {
    let little = good();
    let rule = "account-files-protected";
    assert_eq!(with(&little, rule), ["pass"]);
    // As Debian has it: the group is there so that two programs can read it.
    let groups = "root:x:0:\nshadow:x:42:\nwww:x:990:\nadm:x:4:www\n";
    little
        .file("/etc/group", 0o644, groups)
        .mode("/etc/shadow", 0o640)
        .owner("/etc/shadow", 0, 42);
    assert_eq!(with(&little, rule), ["pass"]);
    little.owner("/etc/shadow", 0, 4);
    assert!(why(&little, rule).contains("The group `adm` can read"));
    little.owner("/etc/shadow", 0, 42);
    little.file(
        "/etc/group",
        0o644,
        groups.replace("shadow:x:42:", "shadow:x:42:www"),
    );
    assert!(why(&little, rule).contains("`www` can read"));
    little.file("/etc/group", 0o644, groups);
    little.mode("/etc/shadow", 0o644);
    assert!(why(&little, rule).contains("Everybody can read"));
    little.mode("/etc/shadow", 0o600);
    little.owner("/etc/passwd", 990, 0);
    assert!(why(&little, rule).contains("belongs to `www`"));
    little.owner("/etc/passwd", 0, 0).mode("/etc/passwd", 0o666);
    assert_eq!(with(&little, rule), ["/etc/passwd"]);
    // Writable for a group nobody but root is in.
    little.mode("/etc/passwd", 0o664);
    assert_eq!(with(&little, rule), ["pass"]);
    // A hash where everybody reads.
    passwd(&little, &format!("old:{STRONG}:5:5:::\n"));
    assert!(why(&little, rule).contains("password hashes"));
    passwd(&little, "");
    little.owner("/etc", 990, 0);
    assert_eq!(with(&little, rule), ["/etc"]);
    little.owner("/etc", 0, 0);
    little.file("/etc/shadow-", 0o644, "");
    assert_eq!(with(&little, rule), ["/etc/shadow-"]);
    little.mode("/etc/shadow-", 0o600);
    // Which numbers somebody may use is said in one as well: he adds a 0.
    for path in ["/etc/subuid", "/etc/subgid", "/etc/subuid-"] {
        let little = little.copy();
        little.file(path, 0o644, "www:100000:65536\n");
        assert_eq!(with(&little, rule), ["pass"]);
        little.mode(path, 0o666);
        assert_eq!(with(&little, rule), [path]);
        little.mode(path, 0o664).owner(path, 0, 990);
        assert!(why(&little, rule).contains("change it"), "{path}");
    }
}

#[test]
fn a_key_that_lets_somebody_in_has_to_be_declared() {
    let little = good();
    let rule = "login-keys-as-declared";
    little.file("/root/.ssh/authorized_keys", 0o600, "# nobody yet\n");
    assert_eq!(with(&little, rule), ["pass"]);
    little.file(
        "/root/.ssh/authorized_keys",
        0o600,
        format!("# me\nno-pty,command=\"x\" {KEY}"),
    );
    assert_eq!(with(&little, rule), ["/root/.ssh/authorized_keys"]);
    for login in ["key", "password"] {
        let system =
            declared_with(json!({"root": {"uid": 0, "login": login}, "www": {"uid": 990}}));
        assert_eq!(says(&little, Some(&system), rule), ["pass"], "{login}");
    }
    // The root itself is the home of some accounts of services.
    let at_the_root = little.copy();
    passwd(&at_the_root, "svc:x:7:7::/:/bin/false\n");
    at_the_root
        .remove("/root/.ssh")
        .file("/.ssh/authorized_keys", 0o600, KEY);
    assert_eq!(with(&at_the_root, rule), ["/.ssh/authorized_keys"]);
    // Two accounts call one directory by two names: it is said once for each,
    // by the name it has on the disk.
    let by_a_link = little.copy();
    passwd(
        &by_a_link,
        "one:x:7:7::/srv/one:/bin/false\ntwo:x:8:8::/srv/two:/bin/false\n",
    );
    by_a_link.remove("/root/.ssh").link("/srv/one", "two").file(
        "/srv/two/.ssh/authorized_keys",
        0o600,
        KEY,
    );
    let there = "/srv/two/.ssh/authorized_keys";
    assert_eq!(with(&by_a_link, rule), [there, there]);
    little
        .file("/home/gone/.ssh/authorized_keys", 0o600, KEY)
        .file("/usr/sbin/sshd", 0o755, "")
        .file(
            "/etc/ssh/sshd_config",
            0o600,
            "AuthorizedKeysFile /etc/keys/%u .ssh/authorized_keys\nTrustedUserCAKeys /etc/ca.pub\n",
        )
        .file("/etc/keys/www", 0o600, KEY)
        .file("/etc/ca.pub", 0o644, KEY);
    assert_eq!(
        with(&little, rule),
        [
            "/root/.ssh/authorized_keys",
            "/etc/keys/www",
            "/home/gone/.ssh/authorized_keys",
            "/etc/ca.pub"
        ]
    );
}

/// What the settings, the account and the files say against a key is all said.
#[test]
fn everything_that_keeps_a_key_out_is_named() {
    let rule = "login-keys-as-declared";
    let with_key = |settings: &str| {
        let little = with_ssh(settings);
        little.file("/root/.ssh/authorized_keys", 0o600, KEY).file(
            "/etc/inittab",
            0o644,
            "::sysinit:/etc/init.d/rcS\n::respawn:/usr/sbin/sshd -D\n",
        );
        little
    };
    let says = |little: &Little| why(little, rule);
    let open = with_key("PermitRootLogin yes\n");
    assert!(
        says(&open).ends_with("gives that account no login."),
        "{}",
        says(&open)
    );
    for (settings, out) in [
        (
            "AllowUsers dev www@10.0.0.*\n",
            "that `AllowUsers` in `/etc/ssh/sshd_config` does not name it",
        ),
        ("DenyUsers ro*\n", "`DenyUsers` in `/etc/ssh/sshd_config`"),
        (
            "AllowGroups www\n",
            "that `AllowGroups` in `/etc/ssh/sshd_config` does not name it",
        ),
        (
            "DenyGroups root\n",
            "`DenyGroups` in `/etc/ssh/sshd_config`",
        ),
    ] {
        let little = with_key(settings);
        assert!(
            says(&little).ends_with(&format!("All that keeps it out is {out}.")),
            "{}",
            says(&little)
        );
    }
    for settings in [
        "AllowUsers dev root\n",
        "AllowUsers r?ot@10.*\n",
        "DenyUsers dev\n",
        "AllowGroups ro*\n",
    ] {
        assert!(
            !says(&with_key(settings)).contains("keeps it out"),
            "{settings}"
        );
    }
    // A locked password counts where nothing asks PAM.
    open.file("/etc/shadow", 0o600, "root:!:20000::::::\n");
    assert!(says(&open).contains("that its password is locked"));
    let pam = with_key("UsePAM yes\n");
    pam.file("/etc/shadow", 0o600, "root:!:20000::::::\n");
    assert!(!says(&pam).contains("keeps it out"));
    // The server passes over keys that others can change, and over the account
    // whose shell is gone. Two things are not all of it.
    let odd = with_key("");
    odd.mode("/root/.ssh", 0o777)
        .file("/etc/passwd", 0o644, "root:x:0:0::/root:/bin/gone\n");
    let both = says(&odd);
    assert!(
        both.contains("What keeps it out now is")
            && both.contains("`/bin/gone` is not there")
            && both.contains("`/root/.ssh` can be changed by others"),
        "{both}"
    );
    // Nothing starts the server.
    let still = with_ssh("");
    still.file("/root/.ssh/authorized_keys", 0o600, KEY);
    assert!(says(&still).contains("nothing was found that starts the SSH server"));
}

/// A key can be for one command alone.
#[test]
fn a_key_for_one_command_gives_no_shell() {
    let rule = "login-keys-as-declared";
    let little = good();
    let line = format!("no-pty,command=\"/usr/bin/backup --all\" {KEY}");
    little.file("/root/.ssh/authorized_keys", 0o600, &line);
    assert!(why(&little, rule).contains("has `/usr/bin/backup --all` run over SSH as `root`"));
    // One of two is for everything.
    little.file(
        "/root/.ssh/authorized_keys",
        0o600,
        format!("{line}\n{KEY}\n"),
    );
    assert!(why(&little, rule).contains("gets in over SSH as `root`"));
    little.remove("/root/.ssh");
    little
        .file("/etc/dropbear/initramfs/authorized_keys", 0o600, KEY)
        .file(
            "/etc/dropbear/initramfs/dropbear.conf",
            0o644,
            "DROPBEAR_OPTIONS=\"-p 22 -c cryptroot-unlock\"\n",
        );
    assert!(why(&little, rule).contains("has `cryptroot-unlock` run over SSH as `root` as long as"));
}

/// Some systems have no account called root, and some name one twice.
#[test]
fn a_root_of_another_name_can_be_the_only_one() {
    let little = good();
    little.file("/etc/passwd", 0o644, "admin:x:0:0::/root:/bin/sh\n");
    assert!(why(&little, "one-root-account").contains("no account is called root"));
    let little = good();
    passwd(&little, "www:x:991:990::/srv/www:/bin/false\n");
    let says = why(&little, "accounts-as-declared");
    assert!(
        says.starts_with("A second line for this name has the number 991"),
        "{says}"
    );
}

/// A line with a sign is an account for some C libraries and none for others,
/// and who reads the files is not told by a loader that lies there.
#[test]
fn a_line_with_a_sign_is_an_account_for_some_alone() {
    let rule = "one-root-account";
    let little = good();
    passwd(&little, "+::0:0:::\n");
    assert_eq!(with(&little, rule), ["+"]);
    little.file("/etc/nsswitch.conf", 0o644, "passwd: files systemd\n");
    assert_eq!(with(&little, rule), ["pass"]);
    // A comment is one for musl, and that alone reads nothing.
    passwd(&little, "#old::0:0:::\n");
    little
        .file(
            "/lib/ld-musl-x86_64.so.1",
            0o755,
            library("libc.musl-x86_64.so.1").bytes(),
        )
        .file("/bin/login", 0o755, linked().bytes());
    assert_eq!(with(&little, rule), ["pass"]);
    let musl = Make {
        interpreter: Some("/lib/ld-musl-x86_64.so.1".to_string()),
        ..linked()
    };
    little.file("/bin/login", 0o755, musl.bytes());
    assert_eq!(with(&little, rule), ["#old"]);
}

/// With `tcb` each account has the file for its own hash.
#[test]
fn the_file_of_its_own_hash_is_the_accounts() {
    let rule = "account-files-protected";
    let little = good();
    little
        .file("/etc/tcb/www/shadow", 0o640, "www:!:20000::::::\n")
        .owner("/etc/tcb/www/shadow", 990, 0)
        .owner("/etc/tcb/www", 990, 0)
        .mode("/etc/tcb", 0o710);
    assert_eq!(with(&little, rule), ["pass"]);
    little.owner("/etc/tcb/www/shadow", 7, 0);
    assert_eq!(with(&little, rule), ["/etc/tcb/www/shadow"]);
}

/// An empty password lets nobody stay whose shell ends at once.
#[test]
fn an_empty_password_weighs_less_without_a_shell() {
    let severity = |shell: &str| {
        let little = good();
        passwd(&little, &format!("svc::7:7::/:{shell}\n"));
        let rules = little.look(None);
        let one = of(&rules, "no-empty-password").findings[0].clone();
        (one.severity, one.why)
    };
    assert_eq!(severity("/bin/sh").0, None);
    let (medium, why) = severity("/usr/sbin/nologin");
    assert_eq!(medium, Some(crate::catalogue::Severity::Medium));
    assert!(
        why.contains("`/usr/sbin/nologin` lets nobody stay"),
        "{why}"
    );
}

/// The file for the hashes can have none yet.
#[test]
fn a_file_for_hashes_without_one_is_said_to_be_so() {
    let little = good();
    little.mode("/etc/shadow", 0o644);
    let says = why(&little, "account-files-protected");
    assert!(
        says.contains("the hash of the next password comes into it"),
        "{says}"
    );
    little.file("/etc/shadow", 0o644, "root:$6$salt$hash:20000::::::\n");
    let says = why(&little, "account-files-protected");
    assert!(says.contains("password hashes are kept in it"), "{says}");
}

/// A key says what it opens, and what keeps it from that now.
#[test]
fn a_key_is_looked_for_where_the_server_looks_and_says_what_is_in_its_way() {
    let rule = "login-keys-as-declared";
    let with_key = |settings: Option<&str>| {
        let little = settings.map_or_else(good, with_ssh);
        little.file("/root/.ssh/authorized_keys", 0o600, KEY);
        little
    };
    let some = "PermitRootLogin no\nMatch Address 10.0.0.0/8\nPermitRootLogin yes\n";
    for open in ["PermitRootLogin yes\n", "", some] {
        let says = why(&with_key(Some(open)), rule);
        assert!(
            says.contains("gets in over SSH as `root`, and"),
            "{open}: {says}"
        );
    }
    for (settings, in_the_way) in [
        (None, "no SSH server"),
        (Some("PermitRootLogin no\n"), "`PermitRootLogin no`"),
        (
            Some("PubkeyAuthentication no\n"),
            "`PubkeyAuthentication no`",
        ),
    ] {
        let says = why(&with_key(settings), rule);
        assert!(says.contains(in_the_way), "{settings:?}: {says}");
    }
    // The settings name another place, and nobody looks in the homes.
    let elsewhere = with_key(Some("AuthorizedKeysFile /etc/keys/%u\n"));
    assert_eq!(with(&elsewhere, rule), ["pass"]);
    elsewhere.file("/etc/keys/root", 0o600, KEY);
    assert_eq!(with(&elsewhere, rule), ["/etc/keys/root"]);
    // Nobody but another server.
    elsewhere.link("/usr/sbin/dropbear", "/bin/busybox");
    let both = ["/root/.ssh/authorized_keys", "/etc/keys/root"];
    assert_eq!(with(&elsewhere, rule), both);
    // The homes of nobody are asked for the same names.
    let named = with_ssh("AuthorizedKeysFile %h/keys\n");
    named.file("/home/gone/keys", 0o600, KEY);
    assert_eq!(with(&named, rule), ["/home/gone/keys"]);
}

/// The initial memory disk of a system that asks for the key of its disk over
/// the network has an SSH server too, and whom that lets in is root.
#[test]
fn a_key_of_the_initial_memory_disk_is_roots() {
    let rule = "login-keys-as-declared";
    for path in [
        "/etc/dropbear/initramfs/authorized_keys",
        "/etc/dropbear-initramfs/authorized_keys",
        "/etc/dropbear/initramfs/id_ed25519.pub",
    ] {
        let little = good();
        little
            .file("/usr/sbin/dropbear", 0o755, linked().bytes())
            .file(path, 0o600, "# nobody yet\n");
        assert_eq!(with(&little, rule), ["pass"], "{path}");
        little.file(path, 0o600, KEY);
        assert_eq!(with(&little, rule), [path]);
        let says = why(&little, rule);
        assert!(
            says.contains("as `root`") && says.contains("in its initial memory disk"),
            "{says}"
        );
        assert!(!says.contains("All that keeps it out"), "{says}");
        let key = declared_with(json!({"root": {"uid": 0, "login": "key"}, "www": {"uid": 990}}));
        assert_eq!(super::says(&little, Some(&key), rule), ["pass"]);
        // The package is gone, and its settings are still there.
        little.remove("/usr/sbin/dropbear");
        assert!(why(&little, rule).contains("All that keeps it out"));
    }
    // One file with all of them is taken before one for each key.
    let little = good();
    little
        .file("/usr/sbin/dropbear", 0o755, linked().bytes())
        .file("/etc/dropbear/initramfs/authorized_keys", 0o600, "")
        .file("/etc/dropbear/initramfs/id_rsa.pub", 0o600, KEY);
    assert_eq!(with(&little, rule), ["pass"]);
}

/// A module of dracut's puts an SSH server into the initial memory disk, with the
/// first of these files that is there: `dracut-sshd`.
#[test]
fn a_key_that_dracut_puts_into_the_memory_disk_is_roots() {
    let rule = "login-keys-as-declared";
    const FIRST: &str = "/root/.ssh/dracut_authorized_keys";
    const SECOND: &str = "/etc/dracut-sshd/authorized_keys";
    for path in [FIRST, SECOND] {
        let little = good();
        little.file(path, 0o600, KEY);
        // Without the module nobody reads it.
        assert_eq!(with(&little, rule), ["pass"], "{path}");
        little.dir("/usr/lib/dracut/modules.d/46sshd", 0o755);
        assert!(why(&little, rule).contains("All that keeps it out"));
        little.file("/usr/sbin/sshd", 0o755, linked().bytes());
        assert_eq!(with(&little, rule), [path]);
        let says = why(&little, rule);
        assert!(says.contains("in its initial memory disk"), "{says}");
        assert!(!says.contains("All that keeps it out"), "{says}");
    }
    let little = good();
    little
        .dir("/usr/lib/dracut/modules.d/46sshd", 0o755)
        .file("/usr/sbin/sshd", 0o755, linked().bytes())
        .file(FIRST, 0o600, "# nobody\n")
        .file(SECOND, 0o600, KEY);
    assert_eq!(with(&little, rule), ["pass"]);
}

/// The server can ask a program for keys, and what one says stands on no disk.
/// systemd's own has them out of its records, and those are on this one.
#[test]
fn a_program_that_has_no_keys_to_give_leaves_an_answer() {
    let rule = "login-keys-as-declared";
    let asking = |program: &str| {
        let little = good();
        let line = format!("AuthorizedKeysCommand {program}\nAuthorizedKeysCommandUser root\n");
        little.file("/usr/sbin/sshd", 0o755, server("9.9p1")).file(
            "/etc/ssh/sshd_config",
            0o600,
            line,
        );
        little
    };
    assert_eq!(with(&asking("none"), rule), ["pass"]);
    assert_eq!(with(&asking("/usr/bin/keys %u"), rule), ["not_answered"]);
    let little = asking("/usr/bin/userdbctl ssh-authorized-keys %u");
    assert_eq!(with(&little, rule), ["pass"]);
    little.file("/etc/userdb/dev.user", 0o644, "{\"userName\":\"dev\"}");
    assert_eq!(with(&little, rule), ["not_answered"]);
}

/// Keys in the settings of what sets a system up at its first start.
#[test]
fn a_key_that_somebody_gets_at_the_first_start_has_to_be_declared() {
    let rule = "login-keys-as-declared";
    let system = |settings: &str| {
        let little = super::startup::with_systemd();
        little
            .file("/usr/sbin/sshd", 0o755, server("9.9p1"))
            .file("/etc/ssh/sshd_config", 0o600, "PermitRootLogin no\n")
            .file("/usr/bin/cloud-init", 0o755, linked().bytes())
            .file(
                "/usr/lib/systemd/system/x.service",
                0o644,
                "[Service]\nExecStart=/usr/bin/cloud-init init\n",
            )
            .link(
                "/etc/systemd/system/multi-user.target.wants/x.service",
                "/usr/lib/systemd/system/x.service",
            )
            .file(
                "/etc/cloud/cloud.cfg",
                0o644,
                "users: [default]\nsystem_info: {default_user: {name: me}}\n",
            )
            .file("/etc/cloud/cloud.cfg.d/90-own.cfg", 0o644, settings);
        little
    };
    assert_eq!(with(&system(""), rule), ["pass"]);
    let little = system(&format!("ssh_authorized_keys:\n  - {KEY}"));
    // Where the key is, not where the account is.
    assert_eq!(with(&little, rule), ["/etc/cloud/cloud.cfg.d/90-own.cfg"]);
    let says = why(&little, rule);
    assert!(
        says.contains("`me`") && says.contains("when it finds data for this machine"),
        "{says}"
    );
    assert!(says.contains("does not name that account"), "{says}");
    let me = json!({"root": {"uid": 0}, "www": {"uid": 990}, "me": {"uid": 1000, "login": "key"}});
    let known = super::says(&little, Some(&declared_with(me)), rule);
    assert_eq!(known, ["pass"]);
}

/// A copy of the account files has the same hashes in it, whatever it is called;
/// what counts is what is in it.
#[test]
fn hashes_in_a_copy_are_as_secret_as_in_the_file() {
    let rule = "account-files-protected";
    let shadow = format!("root:*:19000:0:99999:7:::\nann:{STRONG}:19000:0:99999:7:::\n");
    let record = format!("{{\"privileged\": {{\"hashedPassword\": [\n  \"{STRONG}\"]}}}}");
    for (path, says) in [
        ("/var/backups/shadow.bak", shadow.clone()),
        ("/var/lib/extrausers/shadow", shadow.clone()),
        ("/etc/old/accounts", format!("# saved\n{shadow}")),
        (
            "/etc/shadow.rpmsave",
            "ann:!ab0123456789.:19000:0:99999:7:::\n".to_string(),
        ),
        (
            "/etc/passwd.old",
            format!("ann:{STRONG}:1000:1000::/home/ann:/bin/sh\n"),
        ),
        ("/etc/gshadow.org", format!("staff:{STRONG}::ann\n")),
        ("/etc/userdb/ann.user-privileged", record),
    ] {
        let little = good();
        little.file(path, 0o644, &says);
        assert_eq!(with(&little, rule), [path]);
        assert!(why(&little, rule).contains("password hashes"));
        // Closed to others, and below a directory that is.
        little.mode(path, 0o600);
        assert_eq!(with(&little, rule), ["pass"], "{path}");
        little.mode(path, 0o644);
        let above = &path[..path.rfind('/').unwrap()];
        if above != "/etc" {
            little.mode(above, 0o700);
            assert_eq!(with(&little, rule), ["pass"], "{path}");
        }
    }
    // The group that a few programs read them by, with nobody in it.
    let little = good();
    little
        .file("/etc/group", 0o644, "root:x:0:\nshadow:x:42:\nwww:x:990:\n")
        .file("/var/backups/shadow.bak", 0o640, &shadow)
        .owner("/var/backups/shadow.bak", 0, 42);
    assert_eq!(with(&little, rule), ["pass"]);
    // No hash in these, or none of an account of the system.
    little
        .file(
            "/etc/app/list",
            0o644,
            "one:configuration:3:x\ntwo:configuration:a:b:c:d:e\n",
        )
        .file(
            "/etc/passwd.old",
            0o644,
            "ann:x:1000:1000::/home/ann:/bin/sh\n",
        )
        .file("/etc/web/users", 0o644, format!("ann:{STRONG}\n"))
        .file("/usr/share/x/shadow", 0o644, &shadow);
    assert_eq!(with(&little, rule), ["pass"]);
}
