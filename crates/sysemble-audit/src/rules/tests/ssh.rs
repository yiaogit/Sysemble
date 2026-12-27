//! What an SSH server takes, by its settings and by which server it is, and
//! what follows from that.

use super::*;

const RULE: &str = "ssh-server-settings";
const NO_PASSWORDS: &str = "PasswordAuthentication no\nKbdInteractiveAuthentication no\n";

fn answer(little: &Little) -> RuleResult {
    let rules = little.look(Some(&declared()));
    of(&rules, RULE).clone()
}

/// How a row fares: held, without an answer, not there, or what a finding says.
fn fares(little: &Little, row: &str) -> String {
    let found = answer(little);
    let is = |rows: &[String]| rows.iter().any(|one| one == row);
    let mut findings = found.findings.iter();
    match findings.find(|one| one.row.as_deref() == Some(row)) {
        Some(one) => one.why.clone(),
        None if is(&found.held) => "held".to_string(),
        None if is(&found.unanswered) => "unanswered".to_string(),
        None => "not there".to_string(),
    }
}

/// The same for these settings alone, of a server of today.
fn with_settings(settings: &str, row: &str) -> String {
    fares(&with_ssh(settings), row)
}

/// And for a server of another release.
fn of_release(release: &str, settings: &str, row: &str) -> String {
    let little = with_ssh(settings);
    little.file("/usr/sbin/sshd", 0o755, server(release));
    fares(&little, row)
}

#[test]
fn what_follows_when_root_may_log_in_goes_by_what_he_logs_in_with() {
    const ROW: &str = "PermitRootLogin";
    const HASH: &str = "root:$6$salt$0123456789012345678901234567890123456789012345678901\
                        234567890123456789012345678901234567:20000::::::\n";
    let fared = |settings: &str, shadow: &str| {
        let little = with_ssh(settings);
        little.file("/etc/shadow", 0o600, shadow);
        fares(&little, ROW)
    };
    let guessed = fared("PermitRootLogin yes\n", HASH);
    assert!(guessed.contains("guesses root's password"), "{guessed}");
    let off = format!("{NO_PASSWORDS}PermitRootLogin yes\n");
    for (settings, shadow) in [
        // Nobody asks for one,
        (&off[..], HASH),
        ("PermitRootLogin prohibit-password\n", HASH),
        ("", HASH),
        (
            "AuthenticationMethods publickey\nPermitRootLogin yes\n",
            HASH,
        ),
        // or there is none.
        ("PermitRootLogin yes\n", "root:*:20000::::::\n"),
    ] {
        let with_a_key = fared(settings, shadow);
        assert!(
            with_a_key.contains("a key of root's that is not tied to one command"),
            "{settings}: {with_a_key}"
        );
        assert!(!with_a_key.contains("guess"), "{settings}: {with_a_key}");
    }
    assert_eq!(fared("PermitRootLogin no\n", HASH), "held");
    // Before 7.0 a server without a line took root's password.
    let old = with_ssh("");
    old.file("/usr/sbin/sshd", 0o755, server("6.9p1"))
        .file("/etc/shadow", 0o600, HASH);
    let guessed = fares(&old, ROW);
    assert!(guessed.contains("guesses root's password"), "{guessed}");
    let empty = fared("PermitRootLogin yes\n", "root::20000::::::\n");
    assert!(empty.starts_with("Root has no password"), "{empty}");
}

/// A server that does not ask PAM looks at the mark of a locked account itself.
#[test]
fn root_who_is_locked_gets_in_nowhere_without_pam() {
    const ROW: &str = "PermitRootLogin";
    for (pam, field, gets_in) in [
        ("", "!", false),
        ("", "!*", false),
        ("", "!$6$salt$hash", false),
        ("UsePAM no\n", "!", false),
        ("UsePAM yes\n", "!", true),
        ("", "*", true),
    ] {
        let little = with_ssh(&format!("{NO_PASSWORDS}{pam}PermitRootLogin yes\n"));
        little.file("/etc/shadow", 0o600, format!("root:{field}:20000::::::\n"));
        let fared = fares(&little, ROW);
        assert_eq!(fared != "held", gets_in, "{pam}{field}: {fared}");
    }
}

/// What cloud-init writes at the first start comes before what the server does
/// without a line.
#[test]
fn passwords_that_the_first_start_switches_off_are_guessed_by_nobody() {
    let little = with_ssh("MaxAuthTries 10\n");
    little
        .file("/usr/bin/cloud-init", 0o755, "#!/bin/sh\n")
        .file("/etc/init.d/rcS", 0o755, "#!/bin/sh\ncloud-init init\n")
        .file("/etc/cloud/cloud.cfg", 0o644, "ssh_pwauth: true\n");
    assert!(fares(&little, "MaxAuthTries").contains("MaxAuthTries 10"));
    // It does so only where it finds data for this machine.
    const OFF: &str = "ssh_pwauth: false\n";
    little.file("/etc/cloud/cloud.cfg", 0o644, OFF);
    assert_eq!(fares(&little, "MaxAuthTries"), "unanswered");
    assert_eq!(fares(&little, "PasswordAuthentication"), "unanswered");
    let note = answer(&little).note.unwrap();
    assert!(note.contains("starts for the first time"), "{note}");
    // Somebody wrote that line all the same: it counts wherever there is none.
    let empty = little.copy();
    empty.file("/etc/ssh/sshd_config", 0o600, "PermitEmptyPasswords yes\n");
    let why = fares(&empty, "PermitEmptyPasswords");
    assert!(why.contains("PermitEmptyPasswords yes"), "{why}");
    assert!(why.contains("only where it finds data"), "{why}");
    let sure = format!("{OFF}datasource_list: [ NoCloud ]\n");
    empty.file("/etc/cloud/cloud.cfg", 0o644, &sure);
    assert_eq!(fares(&empty, "PermitEmptyPasswords"), "held");
    little.file("/etc/cloud/cloud.cfg", 0o644, sure);
    assert_eq!(fares(&little, "MaxAuthTries"), "not there");
    assert_eq!(fares(&little, "PasswordAuthentication"), "held");
    // A line in the settings is there already.
    let settings = "PasswordAuthentication yes\nMaxAuthTries 10\n";
    little.file("/etc/ssh/sshd_config", 0o600, settings);
    assert!(fares(&little, "MaxAuthTries").contains("MaxAuthTries 10"));
}

/// Two kinds of forwarding lead to other machines, and the one of them is off by
/// itself.
#[test]
fn nobody_goes_on_to_other_machines_without_ports_and_networks() {
    const ROW: &str = "DisableForwarding";
    let off = "AllowTcpForwarding no\n";
    for (settings, held) in [
        ("DisableForwarding yes\n".to_string(), true),
        (off.to_string(), true),
        (format!("{off}AllowAgentForwarding yes\n"), true),
        (format!("{off}PermitTunnel no\n"), true),
        (format!("{off}PermitTunnel point-to-point\n"), false),
        (
            format!("{off}Match User www\nAllowTcpForwarding local\n"),
            false,
        ),
        (format!("{off}Match User www\nPermitTunnel yes\n"), false),
        ("AllowAgentForwarding no\n".to_string(), false),
        (String::new(), false),
    ] {
        let fared = with_settings(&settings, ROW);
        assert_eq!(fared == "held", held, "{settings}: {fared}");
    }
}

/// Settings of a server that nothing starts say what will be so, and the
/// sentence says that.
#[test]
fn of_a_server_that_nothing_starts_the_sentence_says_so() {
    const SAYS: &str = "Nothing was found that starts this server.";
    let little = with_ssh("StrictModes no\n");
    let why = fares(&little, "StrictModes");
    assert!(why.ends_with(SAYS), "{why}");
    little.file("/etc/init.d/rcS", 0o755, "#!/bin/sh\n/usr/sbin/sshd\n");
    let why = fares(&little, "StrictModes");
    assert!(
        why.contains("StrictModes no") && !why.contains(SAYS),
        "{why}"
    );
}

/// Something else in the settings, or on the disk, can see to it that a line
/// has no effect.
#[test]
fn a_line_without_an_effect_is_no_defect() {
    let off = |line: &str| format!("{NO_PASSWORDS}{line}\n");
    let on = |line: &str| format!("PasswordAuthentication yes\n{line}\n");
    let by_key = |line: &str| format!("AuthenticationMethods publickey\n{line}\n");
    let both = |line: &str| format!("AuthenticationMethods publickey,password\n{line}\n");
    for (row, line, without) in [
        ("PermitEmptyPasswords", "PermitEmptyPasswords yes", "held"),
        ("MaxAuthTries", "MaxAuthTries 10", "not there"),
    ] {
        assert_eq!(with_settings(&off(line), row), without);
        assert_eq!(with_settings(&by_key(line), row), without);
        assert_eq!(with_settings(&both(line), row), without);
        assert!(with_settings(&on(line), row).contains(line), "{row}");
        // PAM asks as well, unless that is off.
        let asks = format!("PasswordAuthentication no\nUsePAM yes\n{line}\n");
        assert!(with_settings(&asks, row).contains(line), "{row}");
        // For one of them is enough.
        let some = format!("{}Match User www\nPasswordAuthentication yes\n", off(line));
        assert!(with_settings(&some, row).contains(line), "{row}");
        let some = format!(
            "{}Match User www\nAuthenticationMethods any\n",
            by_key(line)
        );
        assert!(with_settings(&some, row).contains(line), "{row}");
    }
    assert_eq!(
        with_settings(
            &by_key("PasswordAuthentication yes"),
            "PasswordAuthentication"
        ),
        "held"
    );
    // The lists of machines in the homes count only where machines are trusted.
    let row = "IgnoreRhosts";
    assert_eq!(with_settings("IgnoreRhosts no\n", row), "held");
    let trusts = "IgnoreRhosts no\nHostbasedAuthentication yes\n";
    assert!(with_settings(trusts, row).contains("IgnoreRhosts no"));
    // Without `xauth` the server passes no windows on.
    let row = "X11Forwarding";
    const NOTHING: &str = "`X11Forwarding yes` passes nothing on";
    let little = with_ssh("X11Forwarding yes\n");
    assert_eq!(fares(&little, row), "held");
    let note = answer(&little).note.unwrap_or_default();
    assert!(note.contains(NOTHING), "{note}");
    little.file("/usr/bin/xauth", 0o755, linked().bytes());
    assert!(fares(&little, row).contains("X11Forwarding yes"));
    let note = answer(&little).note.unwrap_or_default();
    assert!(!note.contains(NOTHING), "{note}");
    let little = with_ssh("X11Forwarding yes\nXAuthLocation /opt/x/xauth\n");
    little.file("/usr/bin/xauth", 0o755, linked().bytes());
    assert_eq!(fares(&little, row), "held");
}

/// What a server takes without a line is not the same in every release.
#[test]
fn what_is_taken_without_a_line_goes_by_the_release() {
    let unknown = |settings: &str, row: &str| {
        let little = with_ssh(settings);
        little.file("/usr/sbin/sshd", 0o755, linked().bytes());
        fares(&little, row)
    };
    for (row, last_weak, weak, first_good) in [
        (
            "KexAlgorithms",
            "8.1p1",
            "diffie-hellman-group14-sha1",
            "8.2p1",
        ),
        ("Ciphers", "6.6p1", "arcfour", "6.7p1"),
    ] {
        let says = of_release(last_weak, "", row);
        assert!(says.contains(weak), "{row}: {says}");
        assert_eq!(of_release(first_good, "", row), "held", "{row}");
        assert_eq!(of_release("10.0p2", "", row), "held", "{row}");
        assert_eq!(unknown("", row), "unanswered", "{row}");
    }
    // The first version of the protocol went with 7.4, and before that only
    // some were built with it.
    let one = "Protocol 2,1\n";
    assert_eq!(of_release("7.4p1", one, "Protocol"), "held");
    assert_eq!(of_release("7.3p1", one, "Protocol"), "unanswered");
    assert!(of_release("6.9p1", one, "Protocol").contains("Protocol 2,1"));
    assert_eq!(unknown(one, "Protocol"), "unanswered");
    assert_eq!(unknown("Protocol 2\n", "Protocol"), "held");
    let little = with_ssh("");
    little.file("/usr/sbin/sshd", 0o755, linked().bytes());
    let note = answer(&little).note.unwrap();
    assert!(note.contains("which release"), "{note}");
}

/// `-`, `+` and `^` change the list the server has by itself, and leave the
/// rest of it.
#[test]
fn a_list_that_is_only_changed_keeps_what_is_not_named() {
    let macs = |line: &str| with_settings(&format!("MACs {line}\n"), "MACs");
    assert_eq!(macs("hmac-sha2-256"), "held");
    for (line, left) in [
        ("+hmac-sha2-512", "umac-64"),
        ("^hmac-sha2-512", "umac-64"),
        ("-hmac-sha1*", "umac-64"),
        ("-umac-64*", "hmac-sha1"),
    ] {
        let says = macs(line);
        assert!(says.contains(left), "{line}: {says}");
    }
    assert_eq!(macs("-*sha1*,umac-64*"), "held");
    let kex = |line: &str| with_settings(&format!("KexAlgorithms {line}\n"), "KexAlgorithms");
    assert_eq!(kex("-ecdh*"), "held");
    assert!(kex("+diffie-hellman-group1-sha1").contains("group1-sha1"));
    let old = |line: &str| of_release("8.0p1", &format!("KexAlgorithms {line}\n"), "KexAlgorithms");
    assert_eq!(old("-diffie-hellman-group14-sha1"), "held");
    assert!(old("-ecdh*").contains("group14-sha1"));
}

#[test]
fn what_is_written_down_can_be_too_much_as_well() {
    let quiet = with_settings("LogLevel QUIET\n", "LogLevel");
    let all = with_settings("LogLevel DEBUG3\n", "LogLevel");
    assert!(quiet.contains("does not write down"), "{quiet}");
    assert!(
        !all.contains("does not write down") && all.contains("DEBUG3"),
        "{all}"
    );
    assert_eq!(with_settings("LogLevel VERBOSE\n", "LogLevel"), "held");
}

#[test]
fn dropbear_lets_root_in_by_password_or_only_by_key() {
    let started = |options: &str, shadow: &str| {
        let little = good();
        little
            .link("/usr/sbin/dropbear", "/bin/busybox")
            .file("/etc/shadow", 0o600, shadow)
            .file(
                "/etc/inittab",
                0o644,
                format!("::respawn:/usr/sbin/dropbear -F {options}\n"),
            );
        fares(&little, "PermitRootLogin")
    };
    const HASH: &str = "root:$1$salt$0123456789012345678901:20000::::::\n";
    assert!(started("", HASH).contains("guesses root's password"));
    for (options, shadow) in [("-g", HASH), ("-s", HASH), ("", "root:*:20000::::::\n")] {
        let says = started(options, shadow);
        assert!(says.contains("a key of root's"), "{options}: {says}");
    }
    assert_eq!(started("-w", HASH), "held");
}

/// Root gets in by what else is said: by a list, by a key that is tied to one
/// command, or only with a second thing.
#[test]
fn root_can_be_kept_out_or_held_back_in_other_ways() {
    let fared = |settings: &str| {
        let little = with_ssh(&format!("{NO_PASSWORDS}{settings}"));
        little
            .file("/etc/shadow", 0o600, "root:*:20000::::::\n")
            .file(
                "/etc/group",
                0o644,
                "root:x:0:\nadm:x:4:dev\nusers:x:100:\n",
            );
        fares(&little, "PermitRootLogin")
    };
    const YES: &str = "PermitRootLogin yes\n";
    for (settings, out) in [
        ("AllowUsers dev admin\n", true),
        ("AllowUsers dev root@10.0.0.*\n", false),
        ("AllowUsers dev r*\n", false),
        ("AllowGroups adm users\n", true),
        ("AllowGroups adm root\n", false),
        ("DenyUsers root\n", true),
        // Only from there.
        ("DenyUsers root@10.0.0.*\n", false),
        ("DenyGroups root\n", true),
        // A list for some takes the place of the one for all.
        (
            "AllowUsers dev\nMatch Address 10.0.0.1\nAllowUsers root\n",
            false,
        ),
        (
            "AllowUsers dev\nMatch Address 10.0.0.1\nAllowUsers ops\n",
            true,
        ),
        (
            "DenyUsers root\nMatch Address 10.0.0.1\nDenyUsers ops\n",
            false,
        ),
        ("PubkeyAuthentication no\n", true),
        (
            "PubkeyAuthentication no\nMatch User root\nPubkeyAuthentication yes\n",
            false,
        ),
    ] {
        let fared = fared(&format!("{YES}{settings}"));
        assert_eq!(fared == "held", out, "{settings}: {fared}");
    }
    let one = fared("PermitRootLogin forced-commands-only\n");
    assert!(one.contains("the command that stands beside it"), "{one}");
    let two = fared(&format!("{YES}AuthenticationMethods publickey,password\n"));
    assert!(two.contains("what else the server asks for"), "{two}");
    // Nobody gets in with a key, and with a password as soon as there is one.
    let later = with_ssh(&format!(
        "{YES}PasswordAuthentication yes\nPubkeyAuthentication no\n"
    ));
    later.file("/etc/shadow", 0o600, "root:*:20000::::::\n");
    let later = fares(&later, "PermitRootLogin");
    assert!(
        later.starts_with("As soon as root has a password"),
        "{later}"
    );
}

/// How long a connection stays whose other end is gone goes by two numbers, and
/// the kernel asks as well.
#[test]
fn how_long_a_dead_connection_stays_goes_by_all_that_asks() {
    const ROW: &str = "ClientAliveInterval";
    let hours = |says: &str| says.contains("open for hours");
    let says = with_settings("ClientAliveInterval 600\n", ROW);
    assert!(says.contains("about 30 minutes"), "{says}");
    for settings in [
        "",
        "ClientAliveInterval 0\n",
        "ClientAliveInterval 7200\n",
        "ClientAliveInterval 600\nClientAliveCountMax 100\n",
        "ClientAliveInterval 600\nClientAliveCountMax 0\n",
    ] {
        let says = with_settings(settings, ROW);
        assert!(hours(&says), "{settings}: {says}");
    }
    assert_eq!(with_settings("ClientAliveInterval 300\n", ROW), "held");
    let ends = "ChannelTimeout session=15m\nUnusedConnectionTimeout 5m\n";
    assert_eq!(with_settings(ends, ROW), "held");
    let little = with_ssh("");
    let sets = |after: &str| format!("net.ipv4.tcp_keepalive_time = {after}\n");
    little.file("/etc/sysctl.conf", 0o644, sets("120"));
    assert_eq!(fares(&little, ROW), "held");
    little.file("/etc/sysctl.conf", 0o644, sets("600"));
    let says = fares(&little, ROW);
    assert!(says.contains("about 22 minutes"), "{says}");
    little.file("/etc/ssh/sshd_config", 0o600, "TCPKeepAlive no\n");
    assert!(hours(&fares(&little, ROW)));

    const COUNT: &str = "ClientAliveCountMax";
    assert_eq!(
        with_settings("ClientAliveCountMax 10\n", COUNT),
        "not there"
    );
    let none = "ClientAliveInterval 300\nClientAliveCountMax 0\n";
    assert_eq!(of_release("7.9p1", none, COUNT), "held");
    assert_eq!(of_release("8.0p1", none, COUNT), "unanswered");
    let never = of_release("8.2p1", none, COUNT);
    assert!(never.contains("never ends"), "{never}");
}

/// A value can say something else than more or less of the same.
#[test]
fn a_value_that_means_something_else_has_a_sentence_of_its_own() {
    let says = with_settings("LoginGraceTime 0\n", "LoginGraceTime");
    assert!(says.starts_with("Nobody is ever cut off"), "{says}");
    let says = of_release("9.6p1", "Ciphers aes256-ctr,arcfour\n", "Ciphers");
    assert!(says.contains("does not know `arcfour`"), "{says}");
    let says = of_release("7.5p1", "Ciphers aes256-ctr,arcfour\n", "Ciphers");
    assert!(says.starts_with("Parts of what is sent"), "{says}");
    let open = "PermitOpen 10.0.0.1:80\n";
    let says = with_settings(open, "DisableForwarding");
    assert!(says.contains("reaches the places"), "{says}");
    let pam = "PasswordAuthentication yes\nUsePAM yes\nPermitEmptyPasswords yes\n";
    let says = with_settings(pam, "PermitEmptyPasswords");
    assert!(says.contains("PAM is asked as well"), "{says}");
}

/// Where nothing uses what a line is about, the line does no harm.
#[test]
fn a_line_about_what_nobody_uses_is_no_defect() {
    for (row, settings, wanted) in [
        (
            "StrictModes",
            "StrictModes no\nPubkeyAuthentication no\n",
            "held",
        ),
        (
            "GSSAPIAuthentication",
            "GSSAPIAuthentication yes\nAuthenticationMethods publickey\n",
            "held",
        ),
        (
            "MACs",
            "MACs hmac-md5\nCiphers aes256-gcm@openssh.com,chacha20-poly1305@openssh.com\n",
            "held",
        ),
        (
            "PermitUserEnvironment",
            "PermitUserEnvironment LANG,LC_*\n",
            "held",
        ),
        ("DisableForwarding", "AllowTcpForwarding remote\n", "held"),
        ("DisableForwarding", "PermitOpen none\n", "held"),
        ("MaxStartups", "MaxStartups 20:30:60\n", "held"),
    ] {
        assert_eq!(with_settings(settings, row), wanted, "{settings}");
    }
    for (row, settings) in [
        (
            "GSSAPIAuthentication",
            "GSSAPIAuthentication yes\nAuthenticationMethods publickey,gssapi-with-mic\n",
        ),
        (
            "MACs",
            "MACs hmac-md5\nCiphers aes256-gcm@openssh.com,aes256-ctr\n",
        ),
        (
            "PermitUserEnvironment",
            "PermitUserEnvironment LANG,LD_PRELOAD\n",
        ),
        ("PermitUserEnvironment", "PermitUserEnvironment yes\n"),
        (
            "DisableForwarding",
            "AllowTcpForwarding remote\nPermitTunnel yes\n",
        ),
        ("MaxStartups", "MaxStartups 10:30:61\n"),
    ] {
        let says = with_settings(settings, row);
        assert!(says.contains('`'), "{settings}: {says}");
    }
    // Up to 9.9 all forwarding off left the windows on.
    let little = with_ssh("DisableForwarding yes\nX11Forwarding yes\n");
    little.file("/usr/bin/xauth", 0o755, linked().bytes());
    for (release, wanted) in [("10.0p2", "held"), ("9.6p1", "unanswered")] {
        little.file("/usr/sbin/sshd", 0o755, server(release));
        assert_eq!(fares(&little, "X11Forwarding"), wanted, "{release}");
    }
}

/// What a unit's commands ask for and nobody sets is empty: systemd says of
/// each unit all that it is given.
#[test]
fn what_nobody_gives_the_server_is_no_open_question() {
    let unseen = |unit: &str, settings: Option<&str>| {
        let little = ways::systemd();
        little.tools();
        ways::enabled(&little, unit);
        little.file("/usr/sbin/sshd", 0o755, server("9.9p1")).file(
            "/etc/ssh/sshd_config",
            0o600,
            "StrictModes no\n",
        );
        if let Some(settings) = settings {
            little.file("/etc/sysconfig/sshd", 0o644, settings);
        }
        let found = answer(&little);
        let is_open = found
            .note
            .unwrap_or_default()
            .contains("nothing here says what stands for that");
        let why = fares(&little, "StrictModes");
        assert!(!why.contains("Nothing was found"), "{unit}: {why}");
        is_open
    };
    const FILE: &str =
        "EnvironmentFile=-/etc/sysconfig/sshd\nExecStart=/usr/sbin/sshd -D $OPTIONS\n";
    let some = Some("#OPTIONS=-4\n");
    assert!(!unseen(FILE, some));
    assert!(!unseen("ExecStart=/usr/sbin/sshd -D ${OPTIONS}\n", None));
    // Systemd goes on without a file that is not there, and nothing makes it.
    assert!(!unseen(FILE, None));
    assert!(!unseen(
        "EnvironmentFile=-/etc/sshd.d/*\nExecStart=/usr/sbin/sshd -D $OPTIONS\n",
        None
    ));
    // One can be there by then, and some names systemd sets.
    for makes in [
        "ExecStartPre=/bin/sh -c 'echo OPTIONS=-4 >/etc/sysconfig/sshd'\n",
        "EnvironmentFile=-/run/sshd\n",
    ] {
        assert!(unseen(&format!("{makes}{FILE}"), None), "{makes}");
    }
    // What only looks into an archive, or fills a directory of its own, puts
    // nothing there.
    let unpacks = |line: &str| format!("ExecStartPre=/bin/sh -c '{line}'\n{FILE}");
    for (line, wanted) in [
        ("cpio -id < /srv/x", true),
        ("cpio -i --to-stdout < /srv/x", false),
        ("cpio -it < /srv/x", false),
        ("d=$$(mktemp -d); cd $$d; cpio -id < /srv/x", false),
        ("unsquashfs -d /srv/y /srv/x", false),
        ("unsquashfs -f -d /etc /srv/x", true),
        ("tar -xf /srv/x", true),
        ("tar -xf /srv/x -C /srv", false),
        ("tar -xOf /srv/x", false),
    ] {
        assert_eq!(unseen(&unpacks(line), None), wanted, "{line}");
    }
    assert!(unseen("ExecStart=/usr/sbin/sshd -D $INVOCATION_ID\n", None));
    assert!(unseen(
        "PassEnvironment=OPTIONS\nExecStart=/usr/sbin/sshd -D $OPTIONS\n",
        None
    ));
}

/// A script asks for a variable that a file of settings may have, and goes on
/// without the file: then nobody gives it.
#[test]
fn what_a_script_only_asks_for_is_no_open_question() {
    let is_open = |head: &str, settings: Option<&str>| {
        let little = good();
        let script = format!("#!/bin/sh\n{head}\n/usr/sbin/sshd $SSHD_OPTS\n");
        little
            .file("/usr/sbin/sshd", 0o755, server("9.9p1"))
            .file("/etc/ssh/sshd_config", 0o600, "StrictModes no\n")
            .file("/etc/init.d/rcS", 0o755, script);
        little.tools();
        if let Some(settings) = settings {
            little.file("/etc/default/ssh", 0o644, settings);
        }
        let note = answer(&little).note.unwrap_or_default();
        note.contains("nothing here says what stands for that")
    };
    const READS: &str = "if test -f /etc/default/ssh; then\n    . /etc/default/ssh\nfi";
    assert!(!is_open(READS, None));
    assert!(!is_open(READS, Some("SYSCONFDIR=/etc/ssh\n")));
    // What stands in a comment is no value.
    let commented = format!("# /etc/default/ssh may set SYSCONFDIR and SSHD_OPTS\n{READS}");
    assert!(!is_open(&commented, None));
    assert!(!is_open(&commented, Some("  # SSHD_OPTS=-4\n")));
    assert!(is_open(
        &format!("{commented}\nSSHD_OPTS=$(cat /run/x)"),
        None
    ));
    assert!(!is_open("[ -z \"$SSHD_OPTS\" ] || echo ${SSHD_OPTS}", None));
    for head in [
        "read SSHD_OPTS < /run/x",
        "SSHD_OPTS=$(cat /run/x)",
        ": ${SSHD_OPTS:=$(cat /run/x)}",
        ". /run/ssh",
        ". $D/ssh",
    ] {
        assert!(is_open(head, None), "{head}");
    }
}

/// Several options for the server can stand in one variable, wherever a unit gets
/// that from.
#[test]
fn options_in_a_variable_count_from_wherever_it_comes() {
    const OPTIONS: &str = "OPTIONS=-o PasswordAuthentication=yes -o StrictModes=no";
    const STARTS: &str = "ExecStart=/usr/sbin/sshd -D $OPTIONS\n";
    let with = |unit: &str, file: &str, says: &str| {
        let little = ways::systemd();
        ways::enabled(&little, unit);
        little
            .file("/usr/sbin/sshd", 0o755, server("9.9p1"))
            .file("/etc/ssh/sshd_config", 0o600, "StrictModes yes\n")
            .file(file, 0o644, says);
        fares(&little, "StrictModes")
    };
    let quoted = format!("\"{OPTIONS}\"");
    for (unit, file, says) in [
        (
            STARTS.to_string(),
            "/etc/systemd/system.conf.d/10-env.conf",
            format!("[Manager]\nDefaultEnvironment=A=b {quoted}\n"),
        ),
        (
            STARTS.to_string(),
            "/etc/systemd/system.conf",
            format!("[Manager]\nDefaultEnvironment=\\\n  {quoted}\n"),
        ),
        (
            format!("Environment={quoted}\n{STARTS}"),
            "/etc/x",
            String::new(),
        ),
        (
            format!("EnvironmentFile=/etc/default/ssh\n{STARTS}"),
            "/etc/default/ssh",
            OPTIONS.replace("OPTIONS=", "OPTIONS='") + "'\n",
        ),
    ] {
        let why = with(&unit, file, &says);
        assert!(why.contains("StrictModes"), "{unit}{file}: {why}");
    }
    // What is taken back is not given.
    let taken = format!("[Manager]\nDefaultEnvironment={quoted}\nDefaultEnvironment=\n");
    assert_eq!(with(STARTS, "/etc/systemd/system.conf", &taken), "held");
}

/// The sentence says so when the server does not run each time, or not for
/// everybody.
#[test]
fn a_server_that_waits_or_listens_only_here_is_told_so() {
    let little = with_ssh("StrictModes no\nListenAddress 127.0.0.1\nListenAddress ::1\n");
    let started = "#!/bin/sh\ngrep -q ssh /proc/cmdline && /usr/sbin/sshd\n";
    little.file("/etc/init.d/rcS", 0o755, started);
    let why = fares(&little, "StrictModes");
    assert!(
        why.contains("It is started only where `grep -q ssh /proc/cmdline` succeeds."),
        "{why}"
    );
    assert!(why.ends_with("but this machine itself."), "{why}");
    little
        .file("/etc/init.d/rcS", 0o755, "#!/bin/sh\n/usr/sbin/sshd\n")
        .file(
            "/etc/ssh/sshd_config",
            0o600,
            "StrictModes no\nListenAddress 0.0.0.0\n",
        );
    let why = fares(&little, "StrictModes");
    assert!(why.ends_with("(`StrictModes no`)."), "{why}");
}

/// A script that is called like the server only starts it, and what it tells it
/// stands in it, or in the settings that it reads.
#[test]
fn a_script_that_is_called_like_the_server_is_none() {
    const SCRIPT: &str = "/etc/rc.d/dropbear";
    let little = |more: &str| {
        let little = with_ssh("");
        little
            .remove("/usr/sbin/sshd")
            .file("/opt/net/sbin/dropbearmulti", 0o755, linked().bytes())
            .link("/usr/sbin/dropbear", "/opt/net/sbin/dropbearmulti")
            .file(
                "/etc/init.d/rcS",
                0o755,
                format!("#!/bin/sh\n{SCRIPT} start\n"),
            )
            .file("/etc/own/remote", 0o644, more)
            .file(
                SCRIPT,
                0o755,
                "#!/bin/sh\nMORE=\nON=yes\n. /etc/own/remote\n[ \"$ON\" = yes ] || exit 0\n\
                 [ \"$1\" = start ] && start-stop-daemon -S -x /usr/sbin/dropbear -p /run/x.pid \
                 -- -p 2222 $MORE\n",
            );
        little
    };
    let of = |more: &str, row: &str| fares(&little(more), row);
    let root = of("", "PermitRootLogin");
    let says = format!("`{SCRIPT}` starts Dropbear without `-w`");
    assert!(root.contains(&says), "{root}");
    assert_eq!(of("MORE='-w -s'\n", "PermitRootLogin"), "held");
    assert_eq!(of("MORE='-w -s'\n", "PermitEmptyPasswords"), "held");
    let blank = of("MORE=-wB\n", "PermitEmptyPasswords");
    assert!(blank.contains("starts Dropbear with `-B`"), "{blank}");
    // It is switched off there, and nothing is wrong with what does not run.
    assert_eq!(of("ON=no\nMORE=-B\n", "PermitEmptyPasswords"), "not there");
    // What only the running system knows is said.
    let open = little("MORE=$(cat /proc/own)\n");
    let note = answer(&open).note.unwrap_or_default();
    assert!(
        note.contains("to the SSH server, and nothing here says what stands for that"),
        "{note}"
    );
}

/// A command that ends the server, asks for it, or has its name in a path does
/// not start it.
#[test]
fn what_only_speaks_of_the_server_does_not_start_it() {
    const SAYS: &str = "Nothing was found that starts this server.";
    let of = |script: &str| {
        let little = with_ssh("StrictModes no\n");
        for tool in ["mkdir", "killall", "systemctl", "install", "chown", "nice"] {
            little.file(&format!("/usr/bin/{tool}"), 0o755, linked().bytes());
        }
        little
            .file("/etc/own/remote", 0o644, "REMOTE=off\n")
            .file("/etc/rc.d/sshd", 0o755, format!("#!/bin/sh\n{script}\n"))
            .file(
                "/etc/init.d/rcS",
                0o755,
                "#!/bin/sh\n/etc/rc.d/sshd start\n",
            );
        fares(&little, "StrictModes")
    };
    for script in [
        "mkdir -p /run/sshd",
        "install -d -m 755 /var/empty/sshd",
        "killall sshd",
        "systemctl disable --now sshd",
        "[ -x /usr/sbin/sshd ] || exit 0",
        "start-stop-daemon --stop --exec /usr/sbin/sshd",
        "/usr/sbin/sshd -t",
        ". /etc/own/remote\nif [ \"$REMOTE\" = on ]; then /usr/sbin/sshd; fi",
    ] {
        let why = of(script);
        assert!(why.ends_with(SAYS), "{script}: {why}");
    }
    for script in [
        "/usr/sbin/sshd",
        "mkdir -p /run/sshd\nnice -n 5 /usr/sbin/sshd -D",
        ". /etc/own/remote\nif [ \"$REMOTE\" = off ]; then /usr/sbin/sshd; fi",
        "case \"$(uname -n)\" in a*) /usr/sbin/sshd -4 ;; *) /usr/sbin/sshd ;; esac",
    ] {
        let why = of(script);
        assert!(why.ends_with("(`StrictModes no`)."), "{script}: {why}");
    }
    // A function out of a file that is not there may do it.
    let why = of("begin_daemon /usr/sbin/sshd");
    assert!(why.contains("that surely starts this server"), "{why}");
    assert!(why.contains("`begin_daemon /usr/sbin/sshd`"), "{why}");
}

/// What a unit asks for before it starts is known where that is a file, and one
/// that is switched off starts nothing, by its script neither.
#[test]
fn a_unit_that_is_passed_over_starts_no_server() {
    let with = |unit: &str| {
        let little = with_ssh("StrictModes no\n");
        let from = super::startup::with_systemd();
        for (path, is_file) in [
            ("/usr/lib/systemd/systemd", true),
            ("/usr/lib/systemd/system/basic.target", true),
            ("/usr/lib/systemd/system/multi-user.target", true),
        ] {
            if is_file {
                let says = std::fs::read(from.path(path)).unwrap();
                little.file(path, 0o755, says);
            }
        }
        little
            .link("/sbin/init", "/usr/lib/systemd/systemd")
            .link(
                "/usr/lib/systemd/system/default.target",
                "multi-user.target",
            )
            .file("/etc/remote/on", 0o644, "")
            .file("/etc/init.d/sshd", 0o755, "#!/bin/sh\n/usr/sbin/sshd\n")
            .link("/etc/rc3.d/S40sshd", "../init.d/sshd");
        if unit.is_empty() {
            little.link("/etc/systemd/system/sshd.service", "/dev/null");
            return fares(&little, "StrictModes");
        }
        const UNIT: &str = "/usr/lib/systemd/system/sshd.service";
        little
            .file(
                UNIT,
                0o644,
                format!("{unit}\n[Service]\nExecStart=/usr/sbin/sshd -D\n"),
            )
            .link(
                "/etc/systemd/system/multi-user.target.wants/sshd.service",
                UNIT,
            );
        fares(&little, "StrictModes")
    };
    const WAITS: &str = "It is started only if the conditions in its unit are met";
    for unit in [
        "[Unit]\nConditionPathExists=/etc/remote/on",
        "[Unit]\nAfter=x.target",
    ] {
        let why = with(unit);
        assert!(why.ends_with("(`StrictModes no`)."), "{unit}: {why}");
    }
    for unit in [
        "ConditionPathExists=!/etc/remote/on",
        "AssertPathExists=/etc/remote/off",
        "ConditionDirectoryNotEmpty=/etc/remote/more",
    ] {
        let why = with(&format!("[Unit]\n{unit}"));
        let says = format!("{WAITS}, and now they are not: `{unit}`");
        assert!(why.contains(&says), "{unit}: {why}");
    }
    // Only the running system knows these.
    for unit in [
        "ConditionVirtualization=no",
        "ConditionPathExists=/run/remote",
    ] {
        let why = with(&format!("[Unit]\n{unit}"));
        assert!(why.ends_with(&format!("{WAITS}.")), "{unit}: {why}");
    }
    let why = with("");
    assert!(
        why.ends_with("Nothing was found that starts this server."),
        "{why}"
    );
}

/// What OpenRC does before it starts a service can fail, and then it starts
/// nothing: not with what the settings were before that, either.
#[test]
fn a_step_before_the_start_that_fails_starts_nothing() {
    let of = |leaves: &str| {
        let little = super::ways::with_first("openrc-init");
        little
            .file("/usr/sbin/sshd", 0o755, server("9.9p1"))
            .file("/etc/ssh/sshd_config", 0o600, "StrictModes yes\n")
            .file("/etc/own/settings", 0o600, "StrictModes no\n")
            .link("/etc/runlevels/default/remote", "/etc/init.d/remote")
            .file(
                "/etc/init.d/remote",
                0o755,
                format!(
                    "#!/sbin/openrc-run\ncommand=/usr/sbin/sshd\ncommand_args=-4\n\
                     ready() {{\n\tgrep -q x /run/own || return {leaves}\n\
                     \tcommand_args=\"$command_args -f /etc/own/settings\"\n}}\n\
                     start_pre() {{\n\tready\n}}\n"
                ),
            );
        answer(&little).note.unwrap_or_default()
    };
    const ANOTHER: &str = "which was not looked at: only the first of its files was";
    let note = of("1");
    assert!(!note.contains(ANOTHER), "{note}");
    // It goes on then, and is told what it was told before.
    let note = of("0");
    assert!(note.contains(ANOTHER), "{note}");
}

/// Whoever asks the server about itself first does not start it more seldom.
#[test]
fn a_question_to_the_server_is_no_condition() {
    let of = |asks: &str| {
        let little = with_ssh("StrictModes no\n");
        let script = format!("#!/bin/sh\n{asks} || exit 0\n/usr/sbin/sshd\n");
        little.file("/etc/init.d/rcS", 0o755, script);
        fares(&little, "StrictModes")
    };
    for asks in [
        "/usr/sbin/sshd -T > /dev/null",
        "( /usr/sbin/sshd -V 2>&1 | grep -q SSH )",
    ] {
        let why = of(asks);
        assert!(why.ends_with("(`StrictModes no`)."), "{asks}: {why}");
    }
    let why = of("( /usr/bin/tool sshd | grep -q yes )");
    assert!(why.contains("It is started only where"), "{why}");
}

/// What presets allow is written down as links in `/etc` when the first program
/// begins, and until then nobody can write to the root unless the kernel is told
/// so: `manager_preset_all()` fails.
#[test]
fn a_preset_switches_nothing_on_where_nobody_can_write_to_the_root() {
    let with = |line: Option<&str>| {
        let little = super::startup::with_systemd();
        let own = with_ssh("StrictModes no\n");
        for path in ["/usr/sbin/sshd", "/etc/ssh/sshd_config"] {
            little.file(path, 0o755, std::fs::read(own.path(path)).unwrap());
        }
        little.mode("/etc/ssh/sshd_config", 0o600);
        little
            .file("/etc/machine-id", 0o444, "uninitialized\n")
            .file(
                "/usr/lib/systemd/system/sshd.service",
                0o644,
                "[Service]\nExecStart=/usr/sbin/sshd -D\n[Install]\nWantedBy=multi-user.target\n",
            );
        if let Some(line) = line {
            let entry = format!("title x\nlinux /vmlinuz\noptions root=/dev/vda2 {line}\n");
            little.file("/boot/loader/entries/x.conf", 0o644, entry);
        }
        fares(&little, "StrictModes")
    };
    const ONLY: &str = "It is started only by a preset at the first start, where `/etc` can be \
                        written to by then: the kernel is not told `rw`.";
    for line in ["", "quiet", "rw ro", "rootflags=subvol=root", "x=rw"] {
        let why = with(Some(line));
        assert!(why.ends_with(ONLY), "{line}: {why}");
    }
    let sure = "(`StrictModes no`).";
    for line in [
        "rw",
        "ro rw",
        "rootflags=subvol=root,rw",
        "systemd.volatile=overlay",
    ] {
        let why = with(Some(line));
        assert!(why.ends_with(sure), "{line}: {why}");
    }
    let why = with(None);
    assert!(why.ends_with(sure), "{why}");
}
