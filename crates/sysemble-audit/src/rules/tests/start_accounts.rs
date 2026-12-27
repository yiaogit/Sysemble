//! Commands of the start that change accounts: the rules see the accounts as
//! they are then, or have no answer.

use super::*;
use crate::facts::start_accounts::{Asks, COMMANDS};

const ROOT: &str = "one-root-account";
const EMPTY: &str = "no-empty-password";
const SLOW: &str = "password-hash-strong";
const LOGIN: &str = "password-login-as-declared";
const DECLARED: &str = "accounts-as-declared";
const PROTECTED: &str = "account-files-protected";
const SCRIPT: &str = "/etc/init.d/rcS";
const WITH_STAFF: &str = "root:x:0:\nwww:x:990:\nstaff:x:50:\n";

/// [`good`] with these lines in the script that starts it. Which words that is
/// given, `$1`, only the running system knows.
fn with_lines(lines: &str) -> Little {
    let little = good();
    let inittab = std::fs::read_to_string(little.path("/etc/inittab")).unwrap();
    let started = format!("{SCRIPT} $(cat /run/x)");
    little.file("/etc/inittab", 0o644, inittab.replace(SCRIPT, &started));
    little.file(
        SCRIPT,
        0o755,
        format!("#!/bin/sh\nmount -t proc -o nosuid,nodev,noexec proc /proc\n{lines}\n"),
    );
    for applet in ["passwd", "sed", "adduser", "addgroup", "chpasswd", "cp"] {
        little.link(&format!("/bin/{applet}"), "busybox");
    }
    little.tools();
    little
}

/// What a rule about accounts says of it: its findings, or its answer.
fn answer(little: &Little, rule: &str) -> Vec<String> {
    let rules = little.look(Some(&declared()));
    let rule = of(&rules, rule);
    match rule.findings.is_empty() {
        true => vec![rule.outcome.as_str().to_string()],
        false => rule.findings.iter().map(|one| one.what.clone()).collect(),
    }
}

/// Whoever reads the report learns of the accounts that people get by the start,
/// whatever makes them: in which groups they are, and how their homes are.
#[test]
fn the_accounts_that_the_start_makes_are_said_with_their_groups() {
    const HOME: &str = "Everybody gets into the home that is made for it";
    let made = |lines: &str, settings: &str| {
        let little = with_lines(lines);
        little
            .file("/usr/sbin/useradd", 0o755, linked().bytes())
            .file("/etc/login.defs", 0o644, settings)
            .file("/etc/group", 0o644, WITH_STAFF);
        let mut all = little.limits();
        all.retain(|says| says.contains("makes the account `late`"));
        assert!(all.len() < 2, "{all:?}");
        all.pop().unwrap_or_default()
    };
    const CLOSED: &str = "HOME_MODE 0700\n";
    const OPEN: &str = "UMASK 022\n";
    let groups = "groupadd docker\n";
    let of_people = format!("{groups}useradd -m -G docker,staff -s /bin/bash late");
    let first = made(&of_people, CLOSED);
    assert!(
        first.contains(SCRIPT) && first.contains(", in the groups `staff` and `docker`"),
        "{first}"
    );
    assert!(!first.contains(HOME), "{first}");
    assert!(made(&of_people, OPEN).contains(HOME));
    // Where the group is made hangs on something, and so does the account.
    let first = made(
        "grep -q ^docker: /etc/group || groupadd docker\n\
         [ -e /run/x ] || useradd -G docker late",
        CLOSED,
    );
    assert!(
        first.contains(", in the group `docker`, but only"),
        "{first}"
    );
    for (lines, group) in [
        ("useradd -g staff late", "`staff`"),
        ("useradd -g 50 late", "`staff`"),
        ("useradd late; usermod -aG staff late", "`staff`"),
        ("adduser -D late; addgroup late staff", "`staff`"),
        ("echo late:x:1005:1005::/:/bin/sh >> /etc/passwd", ""),
    ] {
        let first = made(lines, CLOSED);
        let into = format!(", in the group {group}");
        assert!(!first.is_empty(), "{lines}");
        assert_eq!(first.contains(&into), !group.is_empty(), "{lines}: {first}");
    }
    // What makes it decides on its home.
    for (lines, settings, is_open) in [
        ("useradd late", OPEN, false),
        ("useradd late", "CREATE_HOME yes\nUMASK 022\n", true),
        ("useradd -M late", "CREATE_HOME yes\nUMASK 022\n", false),
        ("useradd --create-home late", OPEN, true),
        ("adduser -D late", CLOSED, true),
        ("adduser -D -H late", CLOSED, false),
    ] {
        let first = made(lines, settings);
        assert_eq!(first.contains(HOME), is_open, "{lines}: {first}");
    }
    // A service's own is not somebody.
    for lines in [
        "useradd -r late",
        "adduser -S -H late",
        "useradd -s /usr/sbin/nologin late",
        "echo late:x:105:105::/:/bin/sh >> /etc/passwd",
    ] {
        assert_eq!(made(lines, CLOSED), "", "{lines}");
    }
    assert!(!made("useradd -r -G staff late", CLOSED).is_empty());
}

/// What a list for `systemd-sysusers` makes is somebody with a number that
/// nobody has, and with a locked password.
#[test]
fn accounts_of_a_list_cost_only_the_answer_to_who_there_is() {
    let little = good();
    little
        .file("/usr/bin/systemd-sysusers", 0o755, linked().bytes())
        .file(
            "/usr/lib/sysusers.d/late.conf",
            0o644,
            "u late 1500 \"Late\" /home/late /bin/bash\nm late staff\nu app -\nm app staff\n",
        )
        .file("/etc/group", 0o644, WITH_STAFF);
    for rule in [ROOT, EMPTY, SLOW, LOGIN] {
        assert_eq!(answer(&little, rule), ["pass"], "{rule}");
    }
    assert_eq!(answer(&little, DECLARED), ["not_answered"]);
    let rules = little.look(Some(&declared()));
    let says = of(&rules, DECLARED).note.clone().unwrap_or_default();
    assert!(
        says.contains("`app` and `late`; `app` gets into the group `staff`; `late` gets into"),
        "{says}"
    );
}

/// What is known of the accounts afterwards is held against the rules, and the
/// finding names the script.
#[test]
fn what_a_command_of_the_start_makes_of_the_accounts_is_judged() {
    let hash = "$6$abcdefgh$0123456789";
    for (lines, rule, whom) in [
        ("passwd -d root", EMPTY, "root"),
        ("busybox passwd -d root", EMPTY, "root"),
        ("[ -e /etc/passwd ] && passwd --delete root", EMPTY, "root"),
        ("usermod -p '' www", EMPTY, "www"),
        ("useradd -p '' late", EMPTY, "late"),
        ("su -c 'passwd -d root'", EMPTY, "root"),
        ("cd /etc && echo late::0:0::/:/bin/sh >> passwd", ROOT, "late"),
        ("cd /; cd etc; sed -i 's/^root:[^:]*/root:/' shadow", EMPTY, "root"),
        ("echo /etc/shadow | xargs sed -i 's/^root:[^:]*/root:/'", EMPTY, "root"),
        // What all in a list put out goes where the list goes.
        (
            "{ cat /etc/passwd; echo 'late::0:0::/:/bin/sh'; } > /tmp/p\ncp /tmp/p /etc/passwd",
            ROOT,
            "late",
        ),
        (
            "for i in 1; do echo 'late::0:0::/:/bin/sh'; done >> /etc/passwd",
            ROOT,
            "late",
        ),
        (
            "if [ -d /etc ]; then echo 'late::0:0::/:/bin/sh'; fi |\n # so\n tee -a /etc/passwd",
            ROOT,
            "late",
        ),
        (
            "{ echo a; echo root:x::::::: | sed s/x//; } | cat - /etc/shadow > /tmp/s\ncp /tmp/s /etc/shadow",
            EMPTY,
            "root",
        ),
        ("echo root: > /tmp/p; chpasswd -e < /tmp/p", EMPTY, "root"),
        (
            "echo 'late::0:0::/root:/bin/sh' >> /etc/passwd",
            ROOT,
            "late",
        ),
        (
            "printf 'late:x:%d:0::/:/bin/sh\\n' 0 >>/etc/passwd",
            ROOT,
            "late",
        ),
        (
            "cat >> /etc/passwd <<E\nlate:x:0:0::/:/bin/sh\nE\n",
            ROOT,
            "late",
        ),
        (
            "who=late\necho \"$who:x:0:0::/:/bin/sh\" | tee -a /etc/passwd",
            ROOT,
            "late",
        ),
        (
            "echo \"late:x:0:0:$1:/:/bin/sh\" >> /etc/passwd",
            ROOT,
            "late",
        ),
        ("echo root::: > /etc/shadow", EMPTY, "root"),
        ("sed -i 's/^root:[^:]*:/root::/' /etc/shadow", EMPTY, "root"),
        ("sed -i -e 's|^www:x:990|www:x:0|' /etc/passwd", ROOT, "www"),
        (
            "sed 's/^root:!/root:/' /etc/shadow > /tmp/x\nmv /tmp/x /etc/shadow",
            EMPTY,
            "root",
        ),
        ("cp /usr/share/x/shadow /etc/shadow", EMPTY, "root"),
        ("cp -a /usr/share/x/. /etc/", EMPTY, "root"),
        ("cp /usr/share/x/shadow /etc", EMPTY, "root"),
        ("cp -a /usr/share/y/etc /", ROOT, "other"),
        ("ln -sf /usr/share/x/shadow /etc/shadow", EMPTY, "root"),
        ("useradd -o -u 0 late", ROOT, "late"),
        ("usermod -o -u 0 www", ROOT, "www"),
        ("user_add late 0 0", ROOT, "late"),
        (&format!("echo 'www:{hash}' | chpasswd -e"), LOGIN, "www"),
        ("(echo a; echo a) | passwd www", LOGIN, "www"),
        ("echo www:secret | chpasswd", LOGIN, "www"),
        ("usermod -p '$1$abc$0123456789' www", SLOW, "www"),
        ("usermod -U www", LOGIN, "pass"),
        ("adduser -D late", DECLARED, "late"),
        ("adduser -D -u 1005 late", DECLARED, "late"),
        ("f() { passwd -d root; }\nf", EMPTY, "root"),
    ] {
        let little = with_lines(lines);
        little
            .file("/usr/share/x/shadow", 0o600, "root:::::::\nwww:!:::::::\n")
            .file(
                "/usr/share/y/etc/passwd",
                0o644,
                "root:x:0:0:::\nother:x:0:0:::\n",
            );
        let found = answer(&little, rule);
        let wanted = match whom {
            "pass" => whom.to_string(),
            whom => format!("{SCRIPT}: {whom}"),
        };
        assert_eq!(found, [wanted], "{rule}: {lines}");
    }
    // The sentence has the command, and when it runs.
    let rules = with_lines("passwd -d root").look(None);
    let why = &of(&rules, EMPTY).findings[0].why;
    assert!(
        why.contains("`passwd -d root`") && why.contains("When the system starts"),
        "{why}"
    );
}

/// The same programs and files, and nothing wrong comes of it.
#[test]
fn a_command_that_leaves_the_accounts_in_order_costs_nothing() {
    let rules = [
        ROOT,
        EMPTY,
        SLOW,
        LOGIN,
        DECLARED,
        PROTECTED,
        "every-owner-exists",
    ];
    for lines in [
        "passwd -l root",
        "passwd -S root",
        "passwd -d nobody-here",
        "usermod -s /bin/false www",
        "usermod -L www",
        "useradd www",
        "useradd -u 0 late",
        "deluser late",
        "id root; getent passwd root; grep -q ^www: /etc/passwd && echo there",
        "cut -d: -f1 /etc/passwd > /tmp/names",
        "cp /etc/passwd /etc/shadow /var/backups/",
        "cp /usr/share/none/shadow /etc/shadow",
        "cp -a /usr/share/doc/. /etc/",
        "sed -i 's/^gone:[^:]*:/gone::/' /etc/shadow",
        "sed -n 's/^root:\\([^:]*\\):.*/\\1/p' /etc/shadow",
        "chmod 600 /etc/shadow; chown root:root /etc/passwd",
        "chroot /srv/jail passwd -d root",
        "echo 'late::0:0::/:/bin/sh' >> /srv/jail/etc/passwd",
        "tar -xzf /usr/share/none.tar.gz -C /",
        "cd /srv; tar xf /usr/share/there.tar",
        // Nobody calls it.
        "f() { passwd -d root; }",
        "f() {\n  echo \"$1::0:0::/:/bin/sh\" >> /etc/passwd\n}\ng() { f; }",
        // What was in the files before.
        "sed -i -e \"s:^root\\:[^\\:]*\\::root\\:x\\::\" /etc/passwd",
        "old=\"$(sed -ne '/^root:/s/^root:\\([^:]*\\):.*$/\\1/p' /etc/passwd)\"\n\
         sed -i -e \"s:^root\\:[^\\:]*\\::root\\:$old\\::\" /etc/shadow",
        // OpenWrt's own ways, on a board without a password.
        "sed -i \"s|^root:[^:]*|root:$root_password_hash|g\" /etc/shadow",
        "(echo \"$root_password_plain\"; sleep 1; echo \"$root_password_plain\") | passwd root",
        "cp /etc/passwd /etc/group /etc/shadow /tmp\nmissing_lines /tmp/passwd /etc/passwd",
    ] {
        let little = with_lines(lines);
        little
            .file("/usr/share/there.tar", 0o644, "")
            .file("/usr/share/doc/x", 0o644, "");
        for rule in rules {
            assert_eq!(answer(&little, rule), ["pass"], "{rule}: {lines}");
        }
        let limits = little.limits().join("\n");
        assert!(
            !limits.contains("then is not known here"),
            "{lines}: {limits}"
        );
    }
}

/// The same in loops and functions, in another directory and with what another
/// file says: with each of the words that stand there.
#[test]
fn what_is_done_again_and_again_is_judged_each_time() {
    let (bad, late) = ("s/^root:[^:]*:/root::/", "late::0:0::/:/bin/sh");
    for (lines, whom) in [
        (
            format!("for f in /etc/shadow; do sed -i '{bad}' $f; done"),
            "root",
        ),
        (
            "for u in www root; do passwd -d $u; done".to_string(),
            "root",
        ),
        (
            "for u in www root; do echo \"$u:\" | chpasswd -e; done".to_string(),
            "root",
        ),
        (
            "for f in passwd shadow; do cp /usr/share/x/$f /etc/$f; done".to_string(),
            "root",
        ),
        (
            "for f in passwd shadow; do cat \"/usr/share/x/$f\" > \"/etc/$f\"; done".to_string(),
            "root",
        ),
        (
            "for f in /usr/share/x/*; do cat $f > /etc/${f##*/}; done".to_string(),
            "root",
        ),
        (
            "cd /usr/share/x && cp -f shadow passwd /etc/".to_string(),
            "root",
        ),
        (
            "keep() {\n cat /usr/share/x/$1 > /etc/$1\n}\nkeep shadow".to_string(),
            "root",
        ),
        (". /usr/share/lib.sh; restore".to_string(), "root"),
        (". /usr/share/lib.sh; set_field root ''".to_string(), "root"),
        ("cd /usr/share; . ./lib.sh; restore".to_string(), "root"),
        ("cd /usr/share; sh own.sh".to_string(), "root"),
        ("cd /usr/share; ./own.sh".to_string(), "root"),
        (format!("(cd /etc; sed -i '{bad}' shadow)"), "root"),
        (format!("sh -c 'cd /etc; echo {late} >> passwd'"), "late"),
        (format!("cd /etc; echo {late} | tee -a passwd"), "late"),
        (
            format!("f() {{ cd $1; echo {late} >> passwd; }}; f /etc"),
            "late",
        ),
        (
            format!("ETC=${{ETC:-/etc}}\necho {late} >> $ETC/passwd"),
            "late",
        ),
        (
            "case $0 in\n x) ;;\nesac\nexec passwd -d root".to_string(),
            "root",
        ),
        ("su -c 'passwd -d root'".to_string(), "root"),
        ("echo passwd -d root | sh".to_string(), "root"),
        ("sh -c 'passwd -d \"$1\"' x root".to_string(), "root"),
    ] {
        let little = with_lines(&lines);
        little
            .file(
                "/usr/share/x/passwd",
                0o644,
                format!("root:x:0:0::/:/bin/sh\n{late}\n"),
            )
            .file("/usr/share/x/shadow", 0o600, "root::::::::\n")
            .file("/usr/share/own.sh", 0o755, "#!/bin/sh\npasswd -d root\n")
            .file(
                "/usr/share/lib.sh",
                0o644,
                "restore() {\n for f in passwd shadow; do cat /usr/share/x/$f > /etc/$f; done\n}\n\
                 set_field() {\n sed -i \"s/^$1:[^:]*:/$1:$2:/\" /etc/shadow\n}\n",
            );
        let rule = if whom == "root" { EMPTY } else { ROOT };
        let found = answer(&little, rule);
        let is_it = |one: &String| one.ends_with(&format!(": {whom}"));
        assert!(found.iter().any(is_it), "{lines}: {found:?}");
    }
}

/// What a script only does in some cases is no finding. The rule has no answer,
/// and says which command that is and when it is run.
#[test]
fn what_hangs_on_a_branch_leaves_no_answer() {
    for (lines, says) in [
        ("[ -e /run/factory ] && passwd -d root", "`passwd -d root`, but only where `[ -e /run/factory ]` succeeds"),
        ("if grep -q x /proc/cmdline; then passwd -d root; fi", "but only where `grep -q x /proc/cmdline` succeeds"),
        // Something that is started can make it before.
        ("touch /etc/x; [ -e /etc/x ] && passwd -d root", "but only where `[ -e /etc/x ]` succeeds"),
        ("mv /srv/x /opt/; [ -e /opt/x ] && passwd -d root", "but only where `[ -e /opt/x ]` succeeds"),
        ("own-tool --out /opt/x; [ ! -e /opt/x/y ] || passwd -d root", "but only where `[ ! -e /opt/x/y ]` fails"),
        ("cd /opt; tar xf /srv/x.tar; if [ -e /opt/y ]; then passwd -d root; fi", "but only where `[ -e /opt/y ]` succeeds"),
        ("echo > /etc/a.$1; for f in /etc/a.*; do passwd -d root; done", "but only for what is in `/etc/a.*` then"),
        ("case $1 in reset) passwd -d root;; esac", "but only where `$1` is `reset`"),
        ("[ -e /run/x ] || exit 0; passwd -d root", "but only where `[ -e /run/x ]` succeeds"),
        ("while read u; do passwd -d root; done < /run/x", "but only while `read u` succeeds"),
        ("if [ -e /run/x ]; then echo 'root:'; fi | chpasswd -e", "`chpasswd -e`, and what that makes of the accounts hangs on a command that is run only where `[ -e /run/x ]` succeeds"),
        ("[ -e /run/x ] && echo 'root:' > /tmp/p; chpasswd -e < /tmp/p", "`chpasswd -e`, and what that makes of the accounts hangs on a command that is run only where `[ -e /run/x ]` succeeds"),
        ("[ -e /run/x ] && WHO=root; passwd -d ${WHO:-www}", "but only where `$WHO` is `root`"),
    ] {
        let little = with_lines(lines);
        assert_eq!(answer(&little, EMPTY), ["not_answered"], "{lines}");
        let rules = little.look(Some(&declared()));
        let note = of(&rules, EMPTY).note.clone().unwrap_or_default();
        assert!(note.contains(says), "{lines}: {note}");
    }
    // What is so in any case is one.
    let both = "passwd -d www\n[ -e /run/x ] && passwd -d root";
    assert_eq!(answer(&with_lines(both), EMPTY), [format!("{SCRIPT}: www")]);
}

/// What is never run, or is about other files than these, says nothing.
#[test]
fn what_is_not_done_to_the_accounts_is_no_finding() {
    let bad = "s/^root:[^:]*:/root::/";
    for lines in [
        "case start in reset) passwd -d root;; *) :;; esac".to_string(),
        // Neither is there, and nothing that is started makes one.
        "[ -e /etc/factory ] && passwd -d root".to_string(),
        "if [ -f /x.tgz -o -f /tmp/x.tar ]; then passwd -d root; fi".to_string(),
        "[ -d /srv/x ] || [ -s /srv/y ] || exit 0\npasswd -d root".to_string(),
        // There is no such program, no function and no word of the shell.
        "not-there -x /etc/passwd /etc/shadow; not-there | chpasswd -e".to_string(),
        "PATH=/opt/x; own_tool passwd; /opt/not-there --root=/".to_string(),
        // One makes the other, and it does not come to that.
        "[ -f /mnt/x ] && mv /mnt/x /\n[ -f /x ] && { touch /mnt/x; passwd -d root; }".to_string(),
        "[ -e /etc/passwd ] || passwd -d root".to_string(),
        "reset() { passwd -d root; }".to_string(),
        "exit 0\npasswd -d root".to_string(),
        format!("T=$(mktemp -d)\ncp -a /etc $T/\nsed -i '{bad}' $T/etc/shadow"),
        format!("for r in /mnt/a /mnt/b; do\n [ -d $r/etc ] || continue\n sed -i '{bad}' $r/etc/shadow\ndone"),
    ] {
        let little = with_lines(&lines);
        little
            .file("/mnt/a/etc/shadow", 0o600, "root:!::::::::\n")
            .file("/mnt/b/etc/shadow", 0o600, "root:!::::::::\n");
        assert_eq!(answer(&little, EMPTY), ["pass"], "{lines}");
        assert_eq!(answer(&little, ROOT), ["pass"], "{lines}");
    }
}

/// What nobody can know from this disk: then there is no answer, and the
/// command is named.
#[test]
fn what_only_the_running_system_knows_of_accounts_leaves_no_answer() {
    for (lines, rule, other) in [
        ("passwd -d \"$1\"", EMPTY, ROOT),
        ("cat /usr/share/x/shadow > \"$ROOT/etc/shadow\"", EMPTY, ROOT),
        ("usermod -p \"$hash\" root", EMPTY, ROOT),
        ("curl http://a/b | chpasswd -e", EMPTY, ROOT),
        ("sed -i \"s/^root:[^:]*:/root:$new:/\" /etc/shadow", EMPTY, ROOT),
        ("awk -f /x /etc/shadow > /tmp/x; cp /tmp/x /etc/shadow", EMPTY, ROOT),
        ("useradd -o -u \"$number\" late", ROOT, EMPTY),
        ("echo \"$line\" >> /etc/passwd", ROOT, ""),
        ("curl http://a/b > /etc/passwd", ROOT, ""),
        ("sed -i -f /x /etc/passwd", ROOT, ""),
        ("newusers /x", ROOT, ""),
        ("perl -pi -e x /etc/passwd", ROOT, ""),
        ("tar -xzf /usr/share/there.tar -C /", ROOT, ""),
        ("wget -O - http://a/b | tar xz -C /etc", ROOT, ""),
        ("ucidef_set_root_password_hash x\nsed -i \"s|^root:[^:]*|root:$root_password_hash|g\" /etc/shadow", EMPTY, ROOT),
    ] {
        let little = with_lines(lines);
        little.file("/usr/share/there.tar", 0o644, "");
        assert_eq!(answer(&little, rule), ["not_answered"], "{rule}: {lines}");
        if !other.is_empty() {
            assert_eq!(answer(&little, other), ["pass"], "{other}: {lines}");
        }
        let limits = little.limits().join("\n");
        assert!(limits.contains(SCRIPT), "{lines}: {limits}");
    }
}

/// What nobody is seen to call is not done, whether that stands in the function
/// itself or in a script that is only started there. The same script counts where
/// something else starts it.
#[test]
fn a_script_that_only_a_function_starts_waits_for_a_call() {
    const UNPACKS: &str = "#!/bin/sh\ncd /\n[ \"$1\" = --unpack ] && cpio -id < /srv/x\n";
    for (lines, wanted) in [
        ("f() { /usr/bin/lists $file; }", "pass"),
        ("f() { g; }\ng() { /usr/bin/lists $file; }", "pass"),
        ("f() { /usr/bin/lists $file; }\nf", "not_answered"),
        (
            "f() { /usr/bin/lists $file; }\n/usr/bin/lists $file",
            "not_answered",
        ),
        (
            "f() { /usr/bin/lists $file; }\n/usr/bin/lists /boot/x",
            "pass",
        ),
    ] {
        // Only the running system knows what is in it.
        let little = with_lines(&format!("file=$(cat /run/file)\n{lines}"));
        little.file("/usr/bin/lists", 0o755, UNPACKS);
        assert_eq!(answer(&little, EMPTY), [wanted], "{lines}");
    }
}

/// What a script is told it hands on to the commands in it, and these are
/// followed: that it is told of the root, or of a list of accounts, is nothing by
/// itself. A shell does by itself what a file in `/usr/bin` is called like, too.
#[test]
fn a_script_that_is_followed_does_what_its_commands_do() {
    const HARDENS: &str = "#!/bin/bash\nroot=\nwhile getopts c:d:s arg \"$@\"; do\n\
        case $arg in d) root=$OPTARG ;; c) conf=$OPTARG ;; esac\ndone\n\
        chmod 644 \"$root/etc/motd\"\n";
    for (line, script, wanted) in [
        ("/usr/sbin/harden -d / -c /etc/x.conf -s", HARDENS, "pass"),
        ("sh /usr/sbin/harden -d / -c /etc/x.conf", HARDENS, "pass"),
        (
            "cd /usr/sbin; ./harden /etc/shadow",
            "#!/bin/sh\nchmod 600 \"$1\"\n",
            "pass",
        ),
        (
            "/usr/sbin/harden /etc/shadow",
            "#!/bin/sh\nown-tool \"$1\"\n",
            "not_answered",
        ),
        (
            "/usr/sbin/harden /etc/shadow",
            "#!/usr/bin/python3\nx\n",
            "not_answered",
        ),
        (
            "/usr/sbin/harden /etc/shadow",
            "\x7fELF\x02\x01\x01",
            "not_answered",
        ),
    ] {
        let little = with_lines(line);
        little.file("/usr/sbin/harden", 0o755, script).file(
            "/usr/bin/getopts",
            0o755,
            "#!/bin/sh\nbuiltin getopts \"$@\"\n",
        );
        assert_eq!(answer(&little, EMPTY), [wanted], "{line}: {script}");
    }
}

/// A rule loses its answer by a command of which only the running system knows
/// the words when that can change what it says, and by no other. The table
/// stands beside the code: `facts/start_accounts.rs`.
#[test]
fn a_rule_loses_its_answer_only_by_what_can_change_it() {
    let rules = [
        (Asks::Who, DECLARED),
        (Asks::Root, ROOT),
        (Asks::Without, EMPTY),
        (Asks::Hash, SLOW),
        (Asks::Login, LOGIN),
    ];
    let mut wrong = Vec::new();
    for (line, open) in COMMANDS {
        let little = with_lines(line);
        for (what, rule) in rules {
            let answer = answer(&little, rule);
            // What is followed can be a finding as well: somebody new.
            let has_one = answer != ["not_answered"];
            if has_one == open.contains(&what) {
                wrong.push(format!("{line}: {rule} {answer:?}"));
            }
        }
        // Nothing of it is silent.
        let limits = little.limits().join("\n");
        if !open.is_empty() && !limits.contains(SCRIPT) {
            wrong.push(format!("{line}: nothing is said"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Whoever it is that gets into a group that may read the hashes can read them.
#[test]
fn somebody_nobody_knows_is_one_of_a_group_that_is_known() {
    let system = |line: &str| {
        let little = with_lines(line);
        little
            .file("/etc/group", 0o644, "root:x:0:\nwww:x:990:\nshadow:x:50:\n")
            .mode("/etc/shadow", 0o640)
            .owner("/etc/shadow", 0, 50);
        little
    };
    for line in [
        "adduser $1 shadow",
        "usermod -aG shadow $1",
        "useradd -G shadow $1",
    ] {
        assert_eq!(answer(&system(line), PROTECTED), ["/etc/shadow"], "{line}");
    }
    assert_eq!(answer(&system("adduser $1 video"), PROTECTED), ["pass"]);
}

/// A system asks at its first start who is to use it, and gives that to another
/// script: what somebody says then is no part of the disk. What is done with it
/// is.
#[test]
fn what_somebody_is_asked_for_at_the_start_is_told_and_costs_nothing() {
    let asks = "NEW=$(whiptail --inputbox 'Who are you?' 20 60 3>&1 1>&2 2>&3)\n\
        read -s PASS\n/usr/lib/first/user \"$NEW\" \"$PASS\"\necho \"$NEW:$PASS\" | chpasswd";
    let system = |lines: &str| {
        let little = with_lines(asks);
        little.file(
            "/usr/lib/first/user",
            0o755,
            format!("#!/bin/sh\nOLD=$(getent passwd 1000 | cut -d: -f1)\n{lines}\n"),
        );
        little
    };
    let little = system(
        "usermod -l \"$1\" \"$OLD\"\nusermod -aG video $1\n\
         echo \"$1:$2\" | chpasswd -e\nuseradd -p \"$2\" \"$1\"",
    );
    for rule in [ROOT, EMPTY, SLOW] {
        assert_eq!(answer(&little, rule), ["pass"], "{rule}");
    }
    let limits = little.limits().join("\n");
    assert!(
        limits.contains("`/usr/lib/first/user` runs `chpasswd -e`"),
        "{limits}"
    );
    assert!(limits.contains("who is asked for it"), "{limits}");
    for (lines, rule) in [
        ("passwd -d \"$1\"", EMPTY),
        ("echo \"$1:\" | chpasswd -e", EMPTY),
        ("useradd -p '' \"$1\"", EMPTY),
        ("useradd -o -u 0 \"$1\"", ROOT),
        ("usermod -o -u $2 \"$1\"", ROOT),
        ("echo \"$1:x:0:0::/:/bin/sh\" >> /etc/passwd", ROOT),
    ] {
        assert_eq!(answer(&system(lines), rule), ["not_answered"], "{lines}");
    }
}

/// Who gets into a group then has its rights.
#[test]
fn who_comes_to_a_group_at_the_start_has_its_rights() {
    for line in [
        "addgroup www shadow",
        "adduser www shadow",
        "usermod -aG shadow www",
        "gpasswd -a www shadow",
        "useradd -G shadow late",
    ] {
        let system = |line: &str| {
            let little = with_lines(line);
            little
                .file("/etc/group", 0o644, "root:x:0:\nwww:x:990:\nshadow:x:50:\n")
                .mode("/etc/shadow", 0o640)
                .owner("/etc/shadow", 0, 50);
            little
        };
        assert_eq!(answer(&system(""), PROTECTED), ["pass"]);
        let little = system(line);
        assert_eq!(answer(&little, PROTECTED), ["/etc/shadow"], "{line}");
        let rules = little.look(None);
        let why = &of(&rules, PROTECTED).findings[0].why;
        assert!(why.contains("a command of the start"), "{why}");
    }
}

/// Who has something to say about it is found: a finding names the file the
/// command stands in, and an answer that is missing the line.
fn holds(little: &Little, rule: &str, file: &str, wanted: &str, lines: &str) {
    let rules = little.look(Some(&declared()));
    let rule = of(&rules, rule);
    let found: Vec<&str> = rule.findings.iter().map(|one| &one.what[..]).collect();
    match wanted {
        "pass" | "not_answered" => {
            assert_eq!(rule.outcome.as_str(), wanted, "{lines}: {found:?}");
        }
        whom => assert_eq!(found, [format!("{file}: {whom}")], "{lines}"),
    }
    if wanted == "not_answered" {
        let limits = little.limits().join("\n");
        assert!(limits.contains(file), "{lines}: {limits}");
    }
}

/// `man systemd.exec`: the directory a unit's commands begin in, what they are
/// given to read, and where what they put out goes.
#[test]
fn what_a_unit_gives_to_its_commands_counts() {
    const UNIT: &str = "/usr/lib/systemd/system/x.service";
    let system = |lines: &str| {
        let little = ways::systemd();
        little
            .tools()
            .file("/usr/share/x/shadow", 0o600, "root:::::::\nwww:!:::::::\n")
            .file("/usr/share/x/go.sh", 0o644, "passwd -d root\n")
            .dir("/etc/x", 0o755);
        for tool in ["echo", "printf"] {
            little.link(&format!("/bin/{tool}"), "busybox");
        }
        ways::enabled(&little, lines);
        little
    };
    let below = "WorkingDirectory=/usr/share/x\nExecStart=/bin/sh go.sh";
    holds(&system(below), EMPTY, "/usr/share/x/go.sh", "root", below);
    let late = "late::0:0::/root:/bin/sh";
    let cat = "ExecStart=/usr/bin/cat /usr/share/x/shadow\nStandardOutput";
    for (lines, rule, wanted) in [
        (
            &format!("WorkingDirectory=/etc\nExecStart=/bin/sh -c 'echo {late} >> passwd'")[..],
            ROOT,
            "late",
        ),
        (
            &format!("WorkingDirectory=-/etc/%p\nExecStart=/bin/sh -c 'cd ..; echo {late} >> passwd'"),
            ROOT,
            "late",
        ),
        (
            &format!("ExecStart=/bin/echo {late}\nStandardOutput=append:/etc/passwd"),
            ROOT,
            "late",
        ),
        (
            &format!("ExecStart=/bin/echo {late}\nStandardError=null\nStandardOutput=append:%E/passwd"),
            ROOT,
            "late",
        ),
        // The files are opened by systemd, and not by whoever that is.
        (
            &format!("User=www\nExecStart=/bin/echo {late}\nStandardOutput=append:/etc/passwd"),
            ROOT,
            "late",
        ),
        (
            &format!("RootDirectory=/srv\nExecStart=/bin/echo {late}\nStandardOutput=append:/etc/passwd"),
            ROOT,
            "late",
        ),
        (&format!("{cat}=truncate:/etc/shadow"), EMPTY, "root"),
        // `root::` stands where `root:!` was, and all that is behind it stays.
        (
            "ExecStart=/usr/bin/printf root::\nStandardOutput=file:/etc/shadow",
            EMPTY,
            "root",
        ),
        (
            "ExecStart=/bin/sh\nStandardInputText=passwd -d root",
            EMPTY,
            "root",
        ),
        (
            "ExecStart=/bin/sh -s all\nStandardInput=data\nStandardInputData=cGFzc3dkIC1kIHJvb3QK",
            EMPTY,
            "root",
        ),
        (
            "ExecStart=/bin/sh\nStandardInput=file:/usr/share/x/go.sh",
            EMPTY,
            "root",
        ),
        (
            "ExecStart=/usr/bin/chpasswd -e\nStandardInputText=root:",
            EMPTY,
            "root",
        ),
        // Nobody knows what comes out of them.
        (
            "ExecStart=/usr/bin/own-tool\nStandardOutput=append:/etc/passwd",
            ROOT,
            "not_answered",
        ),
        (
            "ExecStart=/usr/bin/true\nStandardError=append:/etc/passwd",
            ROOT,
            "not_answered",
        ),
        // What a unit gives to nobody is empty, unless it says that more comes
        // from elsewhere.
        (
            "EnvironmentFile=-/run/x\nExecStart=/usr/bin/usermod -p ${HASH} root",
            EMPTY,
            "not_answered",
        ),
        // Nobody gives it that one: then there is nothing in its place.
        (
            "Environment=A=b\nExecStart=/usr/bin/usermod -p ${HASH} root",
            EMPTY,
            "root",
        ),
        // The same words, and nothing comes of it.
        (
            &format!("WorkingDirectory=/srv\nExecStart=/bin/sh -c 'echo {late} >> passwd'"),
            ROOT,
            "pass",
        ),
        (
            &format!("ExecStart=/bin/echo {late}\nStandardOutput=append:/var/log/x"),
            ROOT,
            "pass",
        ),
        (
            &format!("ExecStart=/bin/echo {late}\nStandardOutput=append:/etc/passwd\nStandardOutput=journal"),
            ROOT,
            "pass",
        ),
        (
            "ExecStart=/usr/bin/own-tool\nStandardOutput=append:/var/log/x\nStandardError=inherit",
            EMPTY,
            "pass",
        ),
        (
            "ExecStart=/usr/bin/own-tool\nStandardInputText=passwd -d root",
            EMPTY,
            "pass",
        ),
    ] {
        holds(&system(lines), rule, UNIT, wanted, lines);
    }
}

/// What the first program starts begins in `/`, and a job of cron in the home
/// that its crontab or the account says.
#[test]
fn a_line_begins_in_the_directory_of_who_starts_it() {
    let late = "echo late::0:0::/root:/bin/sh >> ";
    const RULES: &str = "/etc/udev/rules.d/99-x.rules";
    type Put<'p> = &'p dyn Fn(&Little);
    let add = |little: &Little, line: &str| {
        let inittab = std::fs::read_to_string(little.path("/etc/inittab")).unwrap();
        little.file("/etc/inittab", 0o644, format!("{inittab}{line}\n"));
    };
    let of_udev = |little: &Little, line: &str| {
        little.file("/sbin/udevd", 0o755, linked().bytes()).file(
            RULES,
            0o644,
            format!("RUN+=\"/bin/sh -c '{line}'\"\n"),
        );
        add(little, "::sysinit:/sbin/udevd");
    };
    let of_cron = |little: &Little, text: &str| {
        little.file("/etc/crontab", 0o644, format!("{text}\n"));
        add(little, "::respawn:/usr/sbin/cron -f");
        little.file("/usr/sbin/cron", 0o755, linked().bytes());
    };
    let cases: &[(Put, &str, &str)] = &[
        (
            &|l| add(l, &format!("::sysinit:/bin/sh -c '{late}etc/passwd'")),
            "/etc/inittab",
            "late",
        ),
        (
            &|l| of_udev(l, &format!("cd /etc; {late}passwd")),
            RULES,
            "late",
        ),
        (&|l| of_udev(l, &format!("{late}etc/passwd")), RULES, "late"),
        (
            &|l| of_udev(l, &format!("cd /srv; {late}passwd")),
            RULES,
            "pass",
        ),
        (
            &|l| of_cron(l, &format!("HOME=/etc\n@reboot root {late}passwd")),
            "/etc/crontab",
            "late",
        ),
        (
            &|l| of_cron(l, &format!("@reboot root {late}../etc/passwd")),
            "/etc/crontab",
            "late",
        ),
        (
            &|l| {
                of_cron(
                    l,
                    &format!("@reboot root cd /etc\n@reboot root {late}passwd"),
                )
            },
            "/etc/crontab",
            "pass",
        ),
        (
            &|l| of_cron(l, &format!("@reboot www {late}../../etc/passwd")),
            "/etc/crontab",
            "pass",
        ),
        // The shell behind the pipe stands where this one does.
        (
            &|l| {
                add(
                    l,
                    &format!("::sysinit:/bin/sh -c 'cd /etc; echo \"{late}passwd\" | sh'"),
                )
            },
            "/etc/inittab",
            "late",
        ),
    ];
    for (index, (put, file, wanted)) in cases.iter().enumerate() {
        let little = good();
        put(little.tools());
        holds(&little, ROOT, file, wanted, &format!("case {index}"));
    }
}

/// systemd gives a service what its unit says and names in capital letters. A
/// script that asks for another name which nobody gives a value finds nothing.
#[test]
fn a_service_is_given_what_its_unit_says() {
    let asks = |lines: &str, script: &str| {
        let little = ways::systemd();
        little.tools();
        ways::enabled(&little, &format!("{lines}\nExecStart=/usr/local/sbin/go"));
        little
            .file(
                "/usr/local/sbin/go",
                0o755,
                "#!/bin/sh\nhere=1\n/usr/local/sbin/on x\n",
            )
            .file(
                "/usr/local/sbin/on",
                0o755,
                format!("#!/bin/sh\n{script}\n"),
            )
            .file("/etc/default/own", 0o644, "other=1\n");
        little
    };
    let small = "[ -z \"$open\" ] || passwd -d root";
    let large = "[ -z \"$OPEN\" ] || passwd -d root";
    let by_systemd = "[ -z \"$SERVICE_RESULT\" ] || passwd -d root";
    let unsure = "eval \"$(cat /run/x)\"; [ -z \"$open\" ] || passwd -d root";
    for (lines, script, wanted) in [
        ("Type=oneshot", small, "pass"),
        ("EnvironmentFile=/etc/default/own", small, "pass"),
        ("Environment=open=1", small, "/usr/local/sbin/on: root"),
        ("EnvironmentFile=-/run/own", small, "not_answered"),
        ("PAMName=login", small, "not_answered"),
        ("PassEnvironment=open", small, "not_answered"),
        ("Type=oneshot", large, "pass"),
        (
            "ExecStartPre=/bin/systemctl set-environment OPEN=1",
            large,
            "not_answered",
        ),
        (
            "ExecStartPre=/bin/systemctl --user set-environment OPEN=1",
            large,
            "pass",
        ),
        ("Type=oneshot", by_systemd, "not_answered"),
        ("Type=oneshot", unsure, "not_answered"),
    ] {
        assert_eq!(
            answer(&asks(lines, script), EMPTY),
            [wanted],
            "{lines}: {script}"
        );
    }
}

/// The rules are about the system as it starts. What a service does when it is
/// stopped, and what is done when packages are brought up to date, counts where
/// it is known; what only the running system knows of it is said, and takes no
/// answer away.
#[test]
fn what_is_no_part_of_a_start_takes_no_answer_away() {
    const UNIT: &str = "/usr/lib/systemd/system/x.service";
    let stops = |line: &str| {
        let little = ways::systemd();
        little.tools();
        ways::enabled(
            &little,
            &format!("ExecStart=/usr/bin/true\nExecStop=/bin/sh -c '{line}'"),
        );
        little
    };
    let late = "echo late::0:0::/root:/bin/sh >> /etc/passwd";
    for (line, rule, wanted, says) in [
        (late, ROOT, "late", ""),
        ("passwd -d root", EMPTY, "root", ""),
        ("cat /run/x > /etc/shadow", EMPTY, "pass", "which password"),
        (
            &format!("[ -e /run/x ] && {late}"),
            ROOT,
            "pass",
            "but only where",
        ),
        (
            "[ -e /run/x ] && sed -i /$(cat /run/y)/d /etc/shadow",
            EMPTY,
            "pass",
            "but only where",
        ),
    ] {
        let little = stops(line);
        holds(&little, rule, UNIT, wanted, line);
        let rules = little.look(Some(&declared()));
        let note = of(&rules, rule).note.clone().unwrap_or_default();
        let all = format!("{note}\n{}", little.limits().join("\n"));
        assert!(all.contains(says), "{line}: {all}");
        assert!(
            says.is_empty() || all.contains("When the service is stopped"),
            "{line}: {all}"
        );
    }
    // One script for several times: that it is run at the start, and by root,
    // counts, whichever of them is read first.
    let go = |lines: &str| {
        let little = stops("true");
        ways::enabled(&little, lines);
        little.file(
            "/usr/local/sbin/go",
            0o755,
            "#!/bin/sh\ncat /run/x > /etc/shadow\n",
        );
        little
    };
    for lines in [
        "ExecReload=/usr/local/sbin/go\nExecStart=/usr/local/sbin/go",
        "ExecStart=/usr/local/sbin/go\nExecStop=/usr/local/sbin/go",
        "User=www\nExecCondition=/usr/local/sbin/go\nExecStart=+/usr/local/sbin/go",
        "User=www\nExecReload=+/usr/local/sbin/go\nExecStartPre=/usr/local/sbin/go\nExecStart=+/usr/local/sbin/go",
        "ExecReload=/usr/local/sbin/go\nExecStart=/bin/sh -c '. /usr/local/sbin/go'",
    ] {
        assert_eq!(answer(&go(lines), EMPTY), ["not_answered"], "{lines}");
    }
    let lines = "RemainAfterExit=yes\nExecStart=/usr/bin/true\nExecReload=/usr/local/sbin/go\nExecStop=/usr/local/sbin/go";
    assert_eq!(answer(&go(lines), EMPTY), ["pass"]);
    // systemd tells a generator where it puts its units.
    let little = stops("true");
    let puts = "#!/bin/sh\ncat > \"$1/$(systemd-escape x)\"\ncat > $3/$x\n";
    little.file("/usr/lib/systemd/system-generators/own", 0o755, puts);
    assert_eq!(answer(&little, EMPTY), ["pass"]);
    // The same at the start.
    let little = stops("true");
    ways::enabled(&little, "ExecStart=/bin/sh -c 'cat /run/x > /etc/shadow'");
    holds(&little, EMPTY, UNIT, "not_answered", "at the start");
}

/// A program that is told where the system begins does something with the file
/// system that is there, unless it is told of files as well.
#[test]
fn what_is_done_to_a_file_system_changes_no_account() {
    let of = |line: &str| {
        let little = with_lines(line);
        for tool in ["growit", "btrfs", "xfs_growfs", "fstrim"] {
            little.file(&format!("/usr/sbin/{tool}"), 0o755, linked().bytes());
        }
        answer(&little, EMPTY)
    };
    for line in [
        "xfs_growfs -d / > /dev/null 2>&1",
        "btrfs filesystem resize max /",
        "fstrim -v /",
        "growit --fast /",
    ] {
        assert_eq!(of(line), ["pass"], "{line}");
    }
    for line in [
        "growit -C / /data/x",
        "growit -C / < /data/x",
        "cat /data/x | growit -C /",
        "growit -C / $x",
        "growit /etc",
    ] {
        assert_eq!(of(line), ["not_answered"], "{line}");
    }
}

/// What a function does of a file that was not read is said with that file. That
/// it is given something else that nobody knows says no more, a name of these files
/// does.
#[test]
fn a_function_of_a_file_that_was_not_read_is_as_little_known_as_that() {
    let unread = ". \"$(cat /run/own)\"";
    let little = with_lines(&format!("{unread}\nfetch \"/$(cat /run/x)\""));
    assert_eq!(answer(&little, ROOT), ["pass"]);
    for line in [
        "fetch /etc/passwd",
        "own=$(cat /run/x); sed -i s/root/$own/ /etc/passwd",
        "/usr/sbin/growit \"/$x\"",
        "/usr/sbin/growit \"/$(cat /run/x)\"",
        "/usr/sbin/growit \"/$(cat /run/x)/passwd\"",
    ] {
        let little = with_lines(&format!("{unread}\n{line}"));
        little.file("/usr/sbin/growit", 0o755, linked().bytes());
        assert_eq!(answer(&little, ROOT), ["not_answered"], "{line}");
    }
}

/// Forms in which a start can change who gets in. Each of them is judged by what
/// comes of it, or leaves no answer.
#[test]
fn every_form_of_a_change_is_judged_or_leaves_no_answer() {
    const OPEN: &str = "not_answered";
    for (line, wanted) in [
        ("cd /etc; sed -i 's/^root:[^:]*/root:/' shadow", "root"),
        (
            "sh -c 'cd /etc && echo late::0:0::/:/bin/sh >> passwd'",
            "late",
        ),
        (
            "f() { cd /etc; echo late::0:0::/:/bin/sh >> passwd; }; f",
            "late",
        ),
        ("cd /data; sh x.sh", "root"),
        ("mv /etc /etc.old; mv /data/etc /etc", OPEN),
        (
            "find /etc -name shadow -exec sed -i 's/^root:[^:]*/root:/' {} ';'",
            OPEN,
        ),
        ("su -c 'passwd -d root'", "root"),
        ("mount --move /data/etc /etc", OPEN),
        ("patch /etc/shadow /data/x", OPEN),
        ("patch -d /etc < /data/x", OPEN),
        ("unzip -o /data/x -d /etc", OPEN),
        ("unsquashfs -f -d / /data/x", OPEN),
        ("tar xf /data/x -C /etc", OPEN),
        ("cpio -idu -D /etc < /data/x", OPEN),
        ("wget -O /etc/shadow http://x/y", OPEN),
        ("curl -o /etc/passwd http://x/y", OPEN),
        ("dd if=/data/x of=/etc/shadow", OPEN),
        ("tee /etc/shadow < /data/x", "root"),
        ("install -m 640 /data/x /etc/shadow", "root"),
        ("for u in www root; do passwd -d $u; done", "root"),
        (
            "while read f; do cp /data/$f /etc/$f; done < /data/list",
            OPEN,
        ),
        ("f() { passwd -d $1; }; f root", "root"),
        (
            ". /etc/site.conf; for s in $SERVICES; do passwd -d $s; done",
            "root",
        ),
        ("kexec -l /boot/k; kexec -e", OPEN),
    ] {
        let little = with_lines(line);
        little
            .file("/data/x.sh", 0o755, "#!/bin/sh\npasswd -d root\n")
            .file("/etc/site.conf", 0o644, "SERVICES='www root'\n")
            .file("/data/etc/passwd", 0o644, "root:x:0:0::/:/bin/sh\n")
            .file("/data/etc/shadow", 0o640, "root::1::::::\n")
            .file("/data/x", 0o644, "root::1::::::\n");
        for tool in [
            "find",
            "su",
            "mount",
            "patch",
            "unzip",
            "unsquashfs",
            "tar",
            "cpio",
            "wget",
            "curl",
            "dd",
            "tee",
            "install",
            "mv",
            "kexec",
            "sh",
        ] {
            little.link(&format!("/bin/{tool}"), "busybox");
        }
        let found = answer(&little, EMPTY);
        let ends = |one: &String| one == wanted || one.ends_with(&format!(": {wanted}"));
        assert!(found.iter().any(ends), "{line}: {found:?}");
    }
}
