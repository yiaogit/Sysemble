//! What commands of the start make of the rights on files: the disk shows one
//! mode, and a script gives another one at every start.

use super::ways::{enabled, systemd, with_first};
use super::*;

const PROTECTED: &str = "account-files-protected";
const OPEN: &str = "no-file-anyone-can-change";
const PRIVILEGED: &str = "privileged-programs-accounted-for";
const OWNED: &str = "system-files-owned-by-root";
const SHARED: &str = "shared-directories-safe";

const SCRIPT: &str = "/etc/init.d/S50x";

/// A small system that runs this script when it starts.
fn running(commands: &str) -> Little {
    let little = with_first("busybox");
    little.file(SCRIPT, 0o755, format!("#!/bin/sh\n{commands}\n"));
    little
}

/// Each way to have a script of the system's own run, and the file it is in.
fn each_way(commands: &str) -> Vec<(Little, &'static str)> {
    let script = format!("#!/bin/sh\n{commands}\n");
    let of_systemd = systemd();
    of_systemd.file("/etc/rc.local", 0o755, script.clone());
    let of_openwrt = with_first("procd");
    let service = format!("#!/bin/sh /etc/rc.common\nstart() {{\n\t{commands}\n}}\n");
    of_openwrt
        .file("/etc/init.d/x", 0o755, service)
        .link("/etc/rc.d/S50x", "../init.d/x");
    let of_open_rc = with_first("openrc-init");
    let service = format!("#!/sbin/openrc-run\nstart_pre() {{\n\t{commands}\n}}\n");
    of_open_rc
        .file("/etc/init.d/x", 0o755, service)
        .link("/etc/runlevels/default/x", "/etc/init.d/x");
    vec![
        (of_systemd, "/etc/rc.local"),
        (running(commands), SCRIPT),
        (of_openwrt, "/etc/init.d/x"),
        (of_open_rc, "/etc/init.d/x"),
    ]
}

#[test]
fn a_script_that_opens_a_file_at_every_start_is_found() {
    let mut all = each_way("chmod 0666 /srv/www/index.html");
    let of_a_unit = systemd();
    enabled(
        &of_a_unit,
        "ExecStartPre=/bin/chmod 0666 /srv/www/index.html\nExecStart=/bin/true",
    );
    all.push((of_a_unit, "/usr/lib/systemd/system/x.service"));
    for (little, by) in all {
        assert_eq!(with(&little, OPEN), [format!("{by}: /srv/www/index.html")]);
        let says = why(&little, OPEN);
        let sentence = format!("When the system starts, `{by}` gives it mode 0666.");
        assert!(says.ends_with(&sentence), "{says}");
    }
    for (little, by) in each_way("chmod 0640 /srv/www/index.html") {
        assert_eq!(with(&little, OPEN), ["pass"], "{by}");
    }
}

#[test]
fn every_command_that_gives_rights_is_followed() {
    for (command, rule, path) in [
        ("chmod 0644 /etc/shadow", PROTECTED, "/etc/shadow"),
        ("chmod a+r /etc/shadow", PROTECTED, "/etc/shadow"),
        ("chmod u=rw,o=u /etc/shadow", PROTECTED, "/etc/shadow"),
        ("/bin/chmod -c -- 666 /etc/shadow", PROTECTED, "/etc/shadow"),
        ("busybox chmod 666 /etc/shadow", PROTECTED, "/etc/shadow"),
        (
            "nice -n 5 env A=b chmod 666 /etc/shadow",
            PROTECTED,
            "/etc/shadow",
        ),
        (
            "chmod 600 /srv/none /etc/shadow; chmod 666 /srv/none /etc/shadow",
            PROTECTED,
            "/etc/shadow",
        ),
        (
            "f=/etc; [ -d /run/x ] && chmod 666 $f/shadow",
            PROTECTED,
            "/etc/shadow",
        ),
        ("chmod -R a+w /srv", OPEN, "/srv/www/index.html"),
        ("chmod --recursive o=rwX /srv", OPEN, "/srv/www/index.html"),
        ("chmod 666 /srv/*/*.html", OPEN, "/srv/www/index.html"),
        ("chmod 666 /etc/{shadow,none}", PROTECTED, "/etc/shadow"),
        ("chmod u+s /usr/bin/tool", PRIVILEGED, "/usr/bin/tool"),
        ("chmod 4755 /usr/bin/tool", PRIVILEGED, "/usr/bin/tool"),
        ("chown www /etc/shadow", PROTECTED, "/etc/shadow"),
        (
            "chown root:www /etc/shadow; chmod 660 /etc/shadow",
            PROTECTED,
            "/etc/shadow",
        ),
        (
            "chgrp 990 /etc/shadow; chmod g+w /etc/shadow",
            PROTECTED,
            "/etc/shadow",
        ),
        ("chown -R www: /usr/bin", OWNED, "/usr/bin"),
        ("chown -hR www:www /usr/bin", OWNED, "/usr/bin"),
        ("setfacl -m u:www:rw /etc/shadow", PROTECTED, "/etc/shadow"),
        (
            "setfacl -R --modify=u:www:rwX /etc",
            PROTECTED,
            "/etc/shadow",
        ),
        ("mkdir -m 0777 /srv/drop", SHARED, "/srv/drop"),
        ("mkdir -pm 777 /srv/a/drop", SHARED, "/srv/a/drop"),
        (
            "mkdir --parents --mode=a+rwx /srv/a/drop",
            SHARED,
            "/srv/a/drop",
        ),
        (
            "mkdir -p /run/drop; chmod 777 /run/drop",
            SHARED,
            "/run/drop",
        ),
        ("install -d -m 0777 /srv/drop", SHARED, "/srv/drop"),
        ("install -dm777 -oroot /srv/drop", SHARED, "/srv/drop"),
        (
            "checkpath --directory --mode 0777 /run/drop",
            SHARED,
            "/run/drop",
        ),
        (
            "install -m 4755 /usr/bin/tool /usr/bin/x",
            PRIVILEGED,
            "/usr/bin/x",
        ),
        ("install -m 4755 $from /usr/bin/x", PRIVILEGED, "/usr/bin/x"),
        (
            "install -m 4755 $from/$x $from/y /srv",
            PRIVILEGED,
            "/srv/y",
        ),
        (
            "install -m 4755 -t /srv /usr/bin/tool",
            PRIVILEGED,
            "/srv/tool",
        ),
        (
            "install -o www /srv/www/tool /srv/www/other /usr/bin",
            OWNED,
            "/usr/bin/other",
        ),
        // Not there yet: whoever makes it, it is open from then on.
        ("chmod 0666 /var/lib/site/x", OPEN, "/var/lib/site/x"),
        ("chmod 1777 /var/lib/site", SHARED, "/var/lib/site"),
        (
            "echo 1 > /run/x.pid; chmod 666 /run/x.pid",
            OPEN,
            "/run/x.pid",
        ),
        ("touch /run/x.pid; chmod 666 /run/x.pid", OPEN, "/run/x.pid"),
    ] {
        let little = running(command);
        let found = with(&little, rule);
        assert!(
            found.contains(&format!("{SCRIPT}: {path}")),
            "{command}: {rule}: {found:?}"
        );
    }
    // What is said of a directory everybody gets to only then, of an owner, a
    // list, and of what a command makes.
    let says = |command: &str, rule: &str, says: &str| {
        let little = running(command);
        little.file("/root/note", 0o666, "");
        let rules = little.look(Some(&declared()));
        let found = &of(&rules, rule).findings;
        let says = format!("When the system starts, `{SCRIPT}` {says}.");
        let told = found.iter().any(|one| one.why.contains(&says));
        assert!(told, "{command}: {found:#?}");
    };
    says("chmod 755 /root", OPEN, "gives `/root` mode 0755");
    says("chown www /etc/shadow", PROTECTED, "gives it to `www`");
    says(
        "chgrp www /etc/shadow; chmod g+w /etc/shadow",
        PROTECTED,
        "gives it mode 0620",
    );
    says(
        "setfacl -m u:www:rw /etc/shadow",
        PROTECTED,
        "gives it the access list `u:www:rw`",
    );
    says("mkdir -m 777 /srv/drop", SHARED, "makes it with mode 0777");
}

#[test]
fn a_script_that_opens_nothing_is_no_finding() {
    let little = running(
        "chmod 0600 /etc/shadow\nchmod -R go-w /etc /usr\nchmod -w /etc/shadow\n\
         chmod +x /usr/bin/tool\nchmod 0644 /srv/www/index.html\nchown root:root /etc/shadow\n\
         chown -h www /etc/rc\nchown -R www /etc/rc\nchown nobody-here /etc/shadow\nchmod 99999 /etc/shadow\n\
         chmod o+s /usr/bin/tool\nchmod 1777 /tmp\nmkdir -m 0777 /srv\nmkdir -p /srv/a/b\n\
         install -d /srv/c\nmkdir -m 0755 /run/x\ninstall -d /run/y/z\nchown www /run/y/z\ninstall -m 0644 /usr/bin/tool /srv/c\numask 022\n\
         echo chmod 666 /etc/shadow\ntest chmod 666 /etc/shadow\n\
         chmod 666 /dev/x /proc/x /sys/x/y\nchmod 666\nchmod\nchown www\nmkdir\ninstall x\n\
         su www -s /bin/sh -c 'chmod 666 /etc/shadow'\nsetfacl -x u:www /etc/shadow\n\
         setfacl -d -m u:www:rwx /etc\nenv A=b apt-get install x\nmkdir -m o-w /srv/d\n\
         echo find -exec chmod 666 {}\nfind / -name install\nnice '' x\n\
         ls | xargs mkdir -p\nfind /srv -exec touch {} +",
    );
    little.link("/etc/rc", "inittab");
    for rule in [PROTECTED, OPEN, PRIVILEGED, OWNED, SHARED] {
        assert_eq!(with(&little, rule), ["pass"], "{rule}");
    }
    let limits = little.limits().join("; ");
    assert!(
        !limits.contains("which or to what is not known here"),
        "{limits}"
    );
}

/// What a list says and what a script does are both held against the rules,
/// for nobody knows which one is the last; the same of both is said once.
#[test]
fn a_list_and_a_script_about_one_file_both_count() {
    const LIST: &str = "/etc/tmpfiles.d/x.conf";
    let found = |line: &str, commands: &str| {
        let little = running(commands);
        little
            .file("/usr/bin/systemd-tmpfiles", 0o755, linked().bytes())
            .file(LIST, 0o644, format!("{line}\n"));
        with(&little, PROTECTED)
    };
    let (of_the_list, of_the_script) = (
        format!("{LIST}: /etc/shadow"),
        format!("{SCRIPT}: /etc/shadow"),
    );
    let (opens, closes) = ("z /etc/shadow 0666", "z /etc/shadow 0400");
    assert_eq!(found(opens, "chmod 600 /etc/shadow"), [&of_the_list[..]]);
    assert_eq!(found(closes, "chmod 666 /etc/shadow"), [&of_the_script[..]]);
    assert_eq!(found(opens, "chmod 666 /etc/shadow"), [&of_the_list[..]]);
    // Two commands: the first may be the only one that is run.
    let both = "if [ -f /run/x ]; then chmod 666 /etc/shadow; else chmod 600 /etc/shadow; fi";
    assert_eq!(found(closes, both), [&of_the_script[..]]);
}

/// Ordinary systems have many of them: that takes no answer away, and is said.
#[test]
fn a_command_about_something_only_the_running_system_knows_is_told() {
    let little = running(
        "chmod 666 $file /etc/shadow.old\nchmod $mode /srv/www\nchown www \"$dir/x\" \"$dir/y\"\n\
         cd /srv && chmod 666 www\nfind /srv -exec chmod 666 {} +\nchmod 666 /run/x.sock\n\
         ls | xargs chmod 666\nchmod --reference=/a /b",
    );
    let limits = little.limits();
    let said = limits.iter().find(|limit| limit.starts_with("8 commands"));
    let said = said.unwrap_or_else(|| panic!("{limits:?}"));
    for says in ["`chmod 666 $file /etc/shadow.old`", SCRIPT] {
        assert!(said.contains(says), "{said}");
    }
    let rules = little.look(Some(&declared()));
    for rule in [PROTECTED, OPEN, OWNED, SHARED] {
        assert_ne!(of(&rules, rule).outcome, Outcome::NotAnswered, "{rule}");
    }
    assert_eq!(with(&little, PROTECTED), ["pass"]);
}

/// Many commands over everything: that ends too.
#[test]
fn a_script_that_changes_everything_again_and_again_is_followed_for_a_while() {
    let commands: Vec<String> = (0..20_000)
        .map(|n| format!("chmod -R {} /\nmkdir -p /new/{n}", 700 + n % 78))
        .collect();
    let little = running(&commands.join("\n"));
    for number in 0..200 {
        little.file(&format!("/srv/{number}/a/b"), 0o600, "");
    }
    let begun = Work::begin();
    let says = with(&little, OPEN);
    assert!(begun.seconds() < 60, "{}", begun.seconds());
    assert_ne!(says, ["pass"]);
}
