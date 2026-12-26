//! What a system makes of its files at every start, by lines of `tmpfiles.d`:
//! the disk shows one mode, and the running system has another.

use super::*;

const BY: &str = "/etc/tmpfiles.d/x.conf";
const PROTECTED: &str = "account-files-protected";
const OPEN: &str = "no-file-anyone-can-change";
const PRIVILEGED: &str = "privileged-programs-accounted-for";
const OWNED: &str = "system-files-owned-by-root";
const SHARED: &str = "shared-directories-safe";

/// [`good`] with a program that goes through such lines, and these.
fn with_lines(lines: &str) -> Little {
    let little = good();
    little
        .file("/usr/bin/systemd-tmpfiles", 0o755, linked().bytes())
        .file(BY, 0o644, format!("{lines}\n"));
    little
}

#[test]
fn a_line_that_opens_a_file_at_every_start_is_found_by_the_rule_about_it() {
    for (line, rule, path) in [
        ("z /etc/shadow 0666 root root - -", PROTECTED, "/etc/shadow"),
        ("z /etc/shadow 0666 root root - -", OPEN, "/etc/shadow"),
        ("m /etc/shadow 0644", PROTECTED, "/etc/shadow"),
        ("f /etc/shadow 0640 www root", PROTECTED, "/etc/shadow"),
        ("a+ /etc/shadow - - - - u:www:rw", PROTECTED, "/etc/shadow"),
        ("a /etc/shadow - - - - g:www:r--", PROTECTED, "/etc/shadow"),
        ("A+ /etc - - - - user:990:rwx", PROTECTED, "/etc"),
        ("d /etc 0777 root root", PROTECTED, "/etc"),
        ("z! /etc/init* 0666", OPEN, "/etc/inittab"),
        // Not 0666: with that nobody gets into the directories any more.
        ("Z- /srv 0777", OPEN, "/srv/www/index.html"),
        ("f+ /srv/new 0666 root root", OPEN, "/srv/new"),
        ("\"z\" \"/etc/inittab\" 0666", OPEN, "/etc/inittab"),
        (
            "z /usr/bin/tool 4755 root root",
            PRIVILEGED,
            "/usr/bin/tool",
        ),
        ("d /srv/drop 0777 root root", SHARED, "/srv/drop"),
        ("d /srv/drop 1777 root root", SHARED, "/srv/drop"),
        ("d /run/x 0777 root root", SHARED, "/run/x"),
        (
            "c /srv/mem 0666 root root - 1:1",
            "no-stray-device-files",
            "/srv/mem",
        ),
        ("z /etc/inittab - www -", OWNED, "/etc/inittab"),
        ("z /srv/www - 4242 -", "every-owner-exists", "/srv/www"),
    ] {
        let found = with(&with_lines(line), rule);
        assert!(
            found.contains(&format!("{BY}: {path}")),
            "{line}: {rule}: {found:?}"
        );
    }
    // The place is the line's file, and the sentence says when.
    let little = with_lines("z /etc/shadow 0666 root root - -");
    assert_eq!(with(&little, PROTECTED), [format!("{BY}: /etc/shadow")]);
    let says = why(&little, PROTECTED);
    assert!(
        says.contains("mode 0666") && says.contains("every start"),
        "{says}"
    );
    // Where every program looks for libraries.
    let little = with_lines("z /lib 0777");
    assert_eq!(with(&little, "library-paths-safe"), ["/lib"]);
    assert!(why(&little, "library-paths-safe").contains(BY));
}

#[test]
fn a_line_that_opens_nothing_is_no_finding() {
    for line in [
        "z /etc/shadow 0600 root root",
        "#z /etc/shadow 0666 root root",
        "z /etc/gone 0666",
        // Only when the file is made, and it is there.
        "f /etc/shadow :0666 :www root",
        // A declaration need not name what is there only while it runs.
        "D! /tmp/.X11-unix 1777 root root 10d",
        // Nobody gets into it any more, so what is below it is open to nobody.
        "Z /srv 0666",
        // Something of another kind is there, and stays.
        "d /etc/shadow 0777",
        "f /srv/www 0777",
        // A link is left alone, and so is what it leads to.
        "z /etc/rc 0777",
        "L+ /srv/link - - - - www",
        "x /etc/shadow",
        // No account has this name: such a line is left out.
        "z /etc/shadow 0666 nobody-here root",
        "q /tmp 1777 root root 10d",
        // Only with something that whoever starts the machine hands over.
        "f^ /etc/shadow 0666 root root - some.name",
        // Paths and modes the program does not take.
        "z etc/shadow 0666",
        "z /etc/../etc/shadow 0666",
        "z /etc/shadow 99999",
        "z",
    ] {
        let little = with_lines(line);
        little.link("/etc/rc", "inittab");
        for rule in [PROTECTED, OPEN, SHARED, OWNED] {
            assert_eq!(with(&little, rule), ["pass"], "{line}: {rule}");
        }
    }
    // Only what is there already is taken away: nobody could start it before.
    let little = with_lines("z /etc/shadow ~0777");
    let says = why(&little, PROTECTED);
    assert!(says.contains("mode 0666"), "{says}");
}

#[test]
fn of_lists_with_one_name_the_first_counts() {
    let line = "z /etc/shadow 0666 root root\n";
    let little = with_lines("");
    little.file("/usr/lib/tmpfiles.d/a.conf", 0o644, line);
    let found = ["/usr/lib/tmpfiles.d/a.conf: /etc/shadow"];
    assert_eq!(with(&little, PROTECTED), found);
    little.link("/etc/tmpfiles.d/a.conf", "/dev/null");
    assert_eq!(with(&little, PROTECTED), ["pass"]);
    little.remove("/etc/tmpfiles.d/a.conf");
    little.file("/etc/tmpfiles.d/a.conf", 0o644, "");
    assert_eq!(with(&little, PROTECTED), ["pass"]);
    // Of two lines for one path the first that makes it.
    little.file(
        "/etc/tmpfiles.d/a.conf",
        0o644,
        "f /etc/shadow 0600 root root\nf /etc/shadow 0666 root root\n",
    );
    assert_eq!(with(&little, PROTECTED), ["pass"]);
    // Nothing goes through them.
    little
        .file("/etc/tmpfiles.d/a.conf", 0o644, line)
        .remove("/usr/bin/systemd-tmpfiles");
    assert_eq!(with(&little, PROTECTED), ["pass"]);
}

/// Which line counts does not go by where it stands: what makes something comes
/// before what changes it, and a directory before what is below it.
#[test]
fn lines_are_followed_in_the_order_of_the_program() {
    let opens = |lines: &str| {
        let little = with_lines(lines);
        with(&little, OPEN) != ["pass"]
    };
    assert!(!opens(
        "z /srv/www/index.html 0644\nZ /srv 0777\nf /srv/www/run 0644"
    ));
    assert!(opens("z /srv/www/index.html 0666\nZ /srv ~0755"));
    assert!(!opens("z /etc/inittab 0600\nf /etc/inittab 0666"));
    assert!(opens("z /srv/new 0666\nf /srv/new 0600"));
    // The first line about one path that says what is there, and all that
    // change it.
    assert!(!opens("f /etc/inittab 0600\nf /etc/inittab 0666"));
    assert!(opens("z /etc/inittab 0600\nz /etc/inittab 0666"));
    // What another line makes in a directory that is like this already.
    let little = with_lines("f /srv/www/a 0600\nZ /srv/ww? 0777");
    little.mode("/srv/www", 0o777);
    let found = with(&little, OPEN);
    assert!(found.contains(&format!("{BY}: /srv/www/a")), "{found:?}");
}

#[test]
fn what_everybody_gets_to_only_then_is_seen_too() {
    let little = good();
    little
        .file("/usr/bin/systemd-tmpfiles", 0o755, linked().bytes())
        .file("/root/note", 0o666, "");
    assert_eq!(with(&little, OPEN), ["pass"]);
    little.file(BY, 0o644, "z /root 0755\n");
    assert_eq!(with(&little, OPEN), [format!("{BY}: /root/note")]);
    // What is wrong on the disk is not wrong once more.
    little
        .file("/etc/open", 0o666, "")
        .file(BY, 0o644, "z /etc/open 0666 root 990\n");
    assert_eq!(with(&little, OPEN), ["/etc/open"]);
}

/// A copy of a shell with more rights is made of something harmless.
#[test]
fn a_program_that_is_made_at_the_start_counts() {
    let little = with_lines("C /usr/bin/x 4755 - - - /usr/bin/tool\nC /srv/y - - - - /lib");
    assert_eq!(with(&little, PRIVILEGED), [format!("{BY}: /usr/bin/x")]);
    little.mode("/lib/libc.so.6", 0o777);
    let open = [
        "/lib/libc.so.6".to_string(),
        format!("{BY}: /srv/y/libc.so.6"),
    ];
    assert_eq!(with(&little, OPEN), open);
    // Into a directory that is there already: when it is empty, or when the
    // line says so.
    for (line, found) in [
        ("C /srv/empty - - - - /lib", 2),
        ("C /srv/www - - - - /lib", 1),
        ("C+ /srv/www - - - - /lib", 2),
    ] {
        let little = with_lines(line);
        little
            .mode("/lib/libc.so.6", 0o777)
            .dir("/srv/empty", 0o755);
        assert_eq!(with(&little, OPEN).len(), found, "{line}");
    }
}

/// The account `root`, which nobody gets into but with a key.
fn with_a_key_only() -> SystemDeclaration {
    let mut system = declared();
    let root = system.accounts.get_mut("root").unwrap();
    root.login = crate::system::Login::Key;
    system
}

/// A server for logins, whose settings read in others, and these lines.
fn with_ssh_and(line: &str) -> Little {
    let little = with_ssh("Include /etc/ssh/sshd_config.d/*.conf\nPermitRootLogin no\n");
    little
        .file("/usr/bin/systemd-tmpfiles", 0o755, linked().bytes())
        .file(BY, 0o644, format!("{line}\n"));
    little
}

/// What a line writes, copies or links is read by every rule as if it were
/// there already.
#[test]
fn what_is_written_at_every_start_is_read_like_what_is_there() {
    for (line, rule, what) in [
        ("w+ /etc/passwd - - - - toor:x:0:0::/:/bin/sh", ONE_ROOT, "toor"),
        ("F /etc/shadow - - - - root::1::::::", NO_PASSWORD, "root"),
        ("f~ /root/.ssh/authorized_keys - - - - c3NoLWVkMjU1MTkgQUFBQUMzTnphQzFsWkRJMU5URTVBQUFBSUVGc2JFeGxkSFJsY25OQmNtVk5ZV1JsVlhBIG1lCg==", KEYS, "/root/.ssh/authorized_keys"),
        ("L+ /etc/ssh/sshd_config - - - - ../other", SSH, "PermitRootLogin"),
        ("C /etc/ssh/sshd_config.d - - - -", SSH, "PermitRootLogin"),
        ("f /etc/ssh/sshd_config.d/x.conf - - - - PermitRootLogin yes", SSH, "PermitRootLogin"),
        ("w /etc/ssh/sshd_c* - - - - PermitRootLogin yes\\n#", SSH, "PermitRootLogin"),
    ] {
        let little = with_ssh_and("");
        let yes = "PermitRootLogin yes\n";
        little
            .file("/usr/share/factory/etc/ssh/sshd_config.d/a.conf", 0o644, yes)
            .file("/etc/other", 0o644, yes);
        // Nobody is to get in as root, or only with a key.
        let system = match rule {
            KEYS => declared(),
            _ => with_a_key_only(),
        };
        let found = || {
            let rules = little.look(Some(&system));
            let found = &of(&rules, rule).findings;
            found.iter().map(|one| one.what.clone()).collect::<Vec<_>>()
        };
        let before = found();
        little.file(BY, 0o644, format!("{line}\n"));
        let new: Vec<String> = found().into_iter().filter(|one| !before.contains(one)).collect();
        assert!(new.iter().any(|one| one.contains(what)), "{line}: {rule}: {new:?}");
    }
    // It is there already, so nothing is copied, made or linked; and nothing
    // is where nothing is to be copied or linked.
    let little = with_lines(
        "C /etc/passwd - - - - /srv/passwd\nf /etc/passwd - - - - x\nL /etc/shadow - - - - x\n\
         C /etc/gone - - - - /srv/gone\nL? /etc/group - - - - /srv/group",
    );
    for rule in [ONE_ROOT, NO_PASSWORD, "every-owner-exists"] {
        assert_eq!(with(&little, rule), ["pass"]);
    }
}

/// What the disk does not tell: a text with something in it that only the
/// running system knows, or that two lines write, and what is taken away.
#[test]
fn what_is_written_at_every_start_and_is_not_on_the_disk_is_not_known() {
    let system = with_a_key_only();
    for (line, rule) in [
        ("w+ /etc/passwd - - - - toor-%v::0:0:::", ONE_ROOT),
        (
            "w+ /etc/passwd - - - - a:x:7:7:::\\n\nw+ /etc/passwd - - - - b:x:8:8:::\\n",
            ONE_ROOT,
        ),
        ("R /etc/passwd", ONE_ROOT),
        ("F /etc/shadow - - - - root\\q", NO_PASSWORD),
        (
            "f /etc/ssh/sshd_config.d/x.conf - - - - #\nw+ /etc/ssh/sshd_config.d/x* - - - - #",
            SSH,
        ),
        ("C /etc/ssh/sshd_config.d - - - - /usr/%v", SSH),
    ] {
        let missing = |little: &Little| {
            let rules = little.look(Some(&system));
            let rule = of(&rules, rule);
            let note = rule.note.clone().unwrap_or_default();
            note.contains(BY).then_some(note)
        };
        assert_eq!(missing(&with_ssh_and("")), None, "{line}");
        let note = missing(&with_ssh_and(line)).expect(line);
        assert!(note.contains("at every start"), "{note}");
    }
}

const ONE_ROOT: &str = "one-root-account";
const NO_PASSWORD: &str = "no-empty-password";
const KEYS: &str = "login-keys-as-declared";
const SSH: &str = "ssh-server-settings";

/// A path with something in it that only the running system knows.
#[test]
fn a_line_nobody_can_follow_is_told() {
    let little = with_lines("z /srv/%v 0666");
    assert_eq!(with(&little, OPEN), ["not_answered"]);
    // Known from the disk, or nothing on this disk is called that.
    let little = with_lines("z %S/%m 0666\nz /srv/%b 0666\nz /run/log/%b 0666");
    assert_eq!(with(&little, OPEN), ["pass"]);
}

/// Names that get their number only when they are made.
#[test]
fn accounts_that_are_made_at_the_start_are_known_by_their_names() {
    let little = with_lines("z /etc/inittab - later later\nz /srv/www - later -");
    little.file("/usr/bin/systemd-sysusers", 0o755, linked().bytes());
    assert_eq!(with(&little, OWNED), ["pass"]);
    little.file("/etc/sysusers.d/x.conf", 0o644, "u later -\n");
    assert_eq!(with(&little, OWNED), [format!("{BY}: /etc/inittab")]);
    assert!(why(&little, OWNED).contains("belongs to `later`"));
    assert_eq!(with(&little, "every-owner-exists"), ["pass"]);
}

/// Many lines, long ones, patterns over everything: all of that ends.
#[test]
fn a_list_made_to_be_read_for_ever_is_read_in_a_moment() {
    let little = with_lines("");
    for number in 0..60 {
        little.file(&format!("/srv/{number}/a/b"), 0o600, "");
    }
    let mut lines: Vec<String> = (0..25_000).map(|n| format!("z /*/*/{n}* 0666")).collect();
    lines.push(format!("d {} 0777", "/a".repeat(100_000)));
    lines.push(format!("d {} 0777", "/a".repeat(2_000)));
    lines.push(format!("z /srv/{} 0600", "{a,b}".repeat(40)));
    lines.push(format!("a+ /srv - - - - {}", "u:5:r,".repeat(100_000)));
    let deep = |n: usize| format!("d /new{n}{} 0777", "/a".repeat(2_000));
    let names: Vec<String> = (0..5_000).map(|n| format!("u:{n}:r")).collect();
    let lists = (0..100).map(|n| format!("A+ /{} - - - - {}", ".".repeat(n % 2), names.join(",")));
    let copies = (0..300).map(|n| format!("C /copy{n}/of - - - - /"));
    for lines in [
        lines.join("\n"),
        (0..200).map(deep).collect::<Vec<_>>().join("\n"),
        lists.collect::<Vec<_>>().join("\n"),
        copies.collect::<Vec<_>>().join("\n"),
    ] {
        little.file(BY, 0o644, lines);
        let begun = Work::begin();
        let says = with(&little, OPEN);
        assert!(begun.seconds() < 60, "{}", begun.seconds());
        assert_ne!(says, ["pass"]);
    }
}

/// Whole trees that are laid over `/usr` or `/etc` when the system starts: what
/// is in them nobody looked at.
#[test]
fn what_is_laid_over_the_system_at_the_start_is_not_known() {
    let little = good();
    little.file("/var/lib/extensions/tools.raw", 0o644, "an image");
    // Nothing lays it over.
    assert_eq!(with(&little, OPEN), ["pass"]);
    little.link(
        "/etc/systemd/system/sysinit.target.wants/systemd-sysext.service",
        "/usr/lib/systemd/system/systemd-sysext.service",
    );
    assert_eq!(with(&little, OPEN), ["not_answered"]);
    assert_eq!(with(&little, "one-root-account"), ["pass"]);
    let little = good();
    little
        .file("/var/lib/confexts/site.raw", 0o644, "an image")
        .file(
            "/usr/lib/systemd/system/x.target.wants/systemd-confext.service",
            0o644,
            "",
        );
    assert_eq!(with(&little, OPEN), ["not_answered"]);
    assert_eq!(with(&little, "one-root-account"), ["not_answered"]);
}
