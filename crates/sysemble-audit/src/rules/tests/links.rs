//! Where a usual directory is a link, everything is said that is said where it
//! is none: the rules go by what `/home` and `/opt` are for, and not by where
//! they lie.

use super::*;
use crate::tree::Kind;

/// Put together so that nothing takes this file for a key.
fn key(letter: char) -> String {
    let body = letter.to_string().repeat(63);
    format!(
        "-----BEGIN {0} KEY-----\nMC4CAQAwBQYDK2VwBCIEI{body}\n-----END {0} KEY-----\n",
        "PRIVATE"
    )
}

/// Something in each of these places, right in some and wrong in most.
fn with_all_of_them() -> Little {
    let little = good();
    let public = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIA somebody\n";
    let hash = "$6$abcdefgh$0123456789012345678901234567890123456789012345678901234567890123456789012345678901234";
    let program = linked().bytes();
    let missing = crate::elf::make::Make {
        needed: vec!["libnowhere.so.1".to_string()],
        ..linked()
    };
    little
        .file(
            "/etc/passwd",
            0o644,
            "root:x:0:0:root:/root:/bin/sh\nwww:x:990:990::/srv/www:/bin/false\n\
             alice:x:1000:1000::/home/alice:/bin/sh\nbob:x:1001:1001::/home/bob:/bin/sh\n",
        )
        .file(
            "/etc/group",
            0o644,
            "root:x:0:\nwww:x:990:\nalice:x:1000:\nbob:x:1001:\n",
        )
        .file(
            "/etc/shadow",
            0o600,
            "root:!:20000::::::\nwww:!:20000::::::\nalice:!:20000::::::\nbob:!:20000::::::\n",
        )
        .file("/usr/sbin/sshd", 0o755, server("9.9p1"))
        .file("/etc/ssh/sshd_config", 0o600, "PermitRootLogin yes\n")
        // Homes: one nobody else gets into, one everybody does, and one of
        // somebody who is gone.
        .dir("/home/alice", 0o700)
        .file("/home/alice/bin/tool", 0o755, &program)
        .file("/home/alice/bin/more", 0o4755, &program)
        .file("/home/alice/.ssh/authorized_keys", 0o600, public)
        .file("/home/alice/.ssh/id_ed25519", 0o600, key('a'))
        .dir("/home/bob", 0o755)
        .file("/home/bob/run", 0o755, missing.bytes())
        .file("/home/bob/open", 0o666, "x")
        .file("/home/bob/.bash_history", 0o600, "ls\n")
        .dir("/home/carol", 0o755)
        .file("/home/carol/.ssh/authorized_keys", 0o600, public)
        .owner("/home/carol", 4242, 4242)
        .owner("/home/carol/.ssh/authorized_keys", 4242, 4242)
        .dir("/root", 0o755)
        .file("/root/.ssh/authorized_keys", 0o600, public)
        .file("/root/run", 0o755, missing.bytes())
        .file("/root/.bash_history", 0o600, "ls\n");
    for (owner, places) in [
        (
            1000,
            &[
                "",
                "/bin",
                "/bin/tool",
                "/bin/more",
                "/.ssh",
                "/.ssh/authorized_keys",
                "/.ssh/id_ed25519",
            ][..],
        ),
        (1001, &["", "/run", "/open", "/.bash_history"]),
    ] {
        let home = if owner == 1000 {
            "/home/alice"
        } else {
            "/home/bob"
        };
        for place in places {
            little.owner(&format!("{home}{place}"), owner, owner);
        }
    }
    little
        // What services have.
        .file("/srv/www/cgi-bin/show", 0o755, "#!/usr/bin/none\n")
        .file("/srv/www/key.pem", 0o644, key('b'))
        .file("/srv/tool", 0o755, &program)
        .owner("/srv/tool", 990, 990)
        .dir("/srv/pub", 0o1777)
        .dir("/srv/all", 0o777)
        .device("/srv/null", Kind::Character, 0x103)
        // What came with somebody's package, or without one.
        .file("/opt/app/bin/run", 0o755, missing.bytes())
        .file("/opt/app/bin/own", 0o755, &program)
        .owner("/opt/app/bin/own", 1000, 1000)
        .file(
            "/opt/app/etc/app.conf",
            0o644,
            "start = ttyd -p 80 /bin/sh\n",
        )
        .owner("/opt/app/etc/app.conf", 1000, 1000)
        .file("/opt/www/data", 0o600, "x")
        .owner("/opt/www/data", 990, 990)
        .file(
            "/opt/app/lib/libown.so.1",
            0o755,
            library("libown.so.1").bytes(),
        )
        .file("/opt/one", 0o644, "x")
        .file("/usr/bin/ttyd", 0o755, &program)
        .file("/usr/local/bin/run", 0o755, missing.bytes())
        .file("/usr/local/bin/own", 0o755, &program)
        .owner("/usr/local/bin/own", 1000, 1000)
        .file("/usr/local/bin/group", 0o775, "x")
        .file(
            "/usr/local/etc/app.conf",
            0o644,
            "start = ttyd -p 80 /bin/sh\n",
        )
        .file(
            "/usr/local/lib/libown.so.1",
            0o775,
            library("libown.so.1").bytes(),
        )
        .owner("/usr/local/lib/libown.so.1", 0, 990)
        .file("/usr/local/share/doc/app/key.pem", 0o644, key('c'))
        .file("/usr/local/share/app/one", 0o644, "x")
        .file("/usr/local/share/app/two", 0o644, "x")
        // Of another disk, and for a while.
        .file("/mnt/disk/tool", 0o755, &program)
        .owner("/mnt/disk/tool", 1000, 1000)
        .file("/media/disk/run", 0o755, missing.bytes())
        .owner("/media/disk/run", 1000, 1000)
        .file("/data/tool", 0o755, &program)
        .owner("/data/tool", 1000, 1000)
        .file("/tmp/tool", 0o755, &program)
        .owner("/tmp/tool", 1000, 1000)
        .dir("/var/tmp", 0o1777)
        .file("/var/tmp/tool", 0o755, &program)
        .owner("/var/tmp/tool", 1000, 1000)
        // Others keep whole systems there, and what is written in them.
        .file(
            "/var/lib/docker/overlay2/a/diff/app/run",
            0o755,
            missing.bytes(),
        )
        .owner("/var/lib/docker/overlay2/a/diff/app/run", 5151, 5151)
        .file("/var/lib/docker/volumes/a/_data/file", 0o644, "x")
        .owner("/var/lib/docker/volumes/a/_data/file", 5252, 5252)
        .file("/var/lib/lxc/a/run", 0o4755, missing.bytes())
        // What a package manager and a boot loader have.
        .file(
            "/var/lib/dpkg/status",
            0o644,
            "Package: tool\nStatus: install ok installed\nVersion: 1\nArchitecture: amd64\n\n",
        )
        .file(
            "/var/lib/dpkg/info/tool.list",
            0o644,
            "/.\n/usr\n/usr/bin\n/usr/bin/tool\n",
        )
        .file(
            "/var/lib/dpkg/info/tool.postinst",
            0o755,
            "#!/bin/sh\ntrue\n",
        )
        .file("/boot/grub/fonts/one.pf2", 0o644, "x")
        .file("/boot/efi/EFI/BOOT/one.cfg", 0o644, "x")
        .file("/boot/initrd.img-1", 0o644, "x")
        // Copies of the account files, and what the clock starts.
        .file(
            "/var/backups/shadow.old",
            0o644,
            format!("root:{hash}:20000::::::\n"),
        )
        .file("/usr/sbin/cron", 0o755, &program)
        .file("/var/spool/cron/crontabs/root", 0o600, "@daily /srv/tool\n")
        .owner("/var/spool/cron/crontabs/root", 990, 990);
    little
}

/// Every rule's answer, with the names of the places as the lists have them.
fn answers(little: &Little, links: &[(&str, &str, &str)]) -> Vec<String> {
    let mut deepest: Vec<(&str, &str)> = links.iter().map(|(name, _, to)| (*to, *name)).collect();
    deepest.sort_by_key(|(to, _)| std::cmp::Reverse(to.len()));
    let named = |text: &str| {
        let named = |text: String, (to, name): &(&str, &str)| text.replace(to, name);
        deepest.iter().fold(text.to_string(), named)
    };
    let mut all = Vec::new();
    for system in [None, Some(&declared())] {
        for rule in little.look(system) {
            let mut one = vec![format!("{} {:?} {}", rule.id, rule.outcome, rule.count)];
            let found = rule.findings.iter();
            let mut found: Vec<String> = found
                .map(|one| {
                    format!(
                        "{} {:?} | {} | {}",
                        one.what, one.severity, one.below, one.why
                    )
                })
                .collect();
            // By their paths, which are others now.
            found = found.iter().map(|one| named(one)).collect();
            found.sort();
            one.extend(found);
            one.push(named(rule.note.as_deref().unwrap_or_default()));
            all.push(one.join("\n  "));
        }
    }
    all
}

/// Its name, what the link says, and where that is.
type Leads = (&'static str, &'static str, &'static str);

/// As systems have it whose `/usr` is made as a whole.
const BELOW_VAR: &[Leads] = &[
    ("/home", "var/home", "/var/home"),
    ("/root", "var/roothome", "/var/roothome"),
    ("/srv", "var/srv", "/var/srv"),
    ("/opt", "/var/opt", "/var/opt"),
    ("/mnt", "var/mnt", "/var/mnt"),
    ("/media", "/var/media", "/var/media"),
    ("/usr/local", "../var/usrlocal", "/var/usrlocal"),
];

/// And as somebody has it who moved what is large.
const ELSEWHERE: &[Leads] = &[
    ("/home", "/usr/home", "/usr/home"),
    ("/srv", "/big/srv", "/big/srv"),
    ("/opt", "big/opt", "/big/opt"),
    ("/usr/local", "/etc/local", "/etc/local"),
    ("/data", "large/data", "/large/data"),
    ("/var/tmp", "../big/for-a-while", "/big/for-a-while"),
    ("/var/lib/docker", "/big/docker", "/big/docker"),
    ("/var/lib/lxc", "/big/lxc", "/big/lxc"),
    ("/var/lib/dpkg", "/usr/share/dpkg-db", "/usr/share/dpkg-db"),
    ("/var/backups", "/big/backups", "/big/backups"),
    ("/var/spool/cron", "/big/cron", "/big/cron"),
    ("/boot/grub", "/big/grub", "/big/grub"),
    ("/boot/efi", "/big/efi", "/big/efi"),
];

#[test]
fn where_the_usual_directories_are_links_the_same_is_said() {
    let plain = with_all_of_them();
    for links in [BELOW_VAR, ELSEWHERE] {
        let little = plain.copy();
        for (name, says, real) in links {
            little.leads(name, says, real);
        }
        let (are, were) = (answers(&little, links), answers(&plain, links));
        for (is, was) in are.iter().zip(&were) {
            assert_eq!(is, was, "\n--- with links\n{is}\n--- without\n{was}");
        }
    }
}

/// What a rule names of this system: only the places.
fn places(little: &Little, id: &str) -> Vec<String> {
    let rules = little.look(None);
    let found = of(&rules, id).findings.iter();
    found.map(|one| one.what.clone()).collect()
}

const OWNERS: &str = "system-files-owned-by-root";
const ORIGIN: &str = "every-file-has-an-origin";

/// With a package that has the files of [`good`].
fn with_packages() -> Little {
    let little = good();
    let own = "/bin/busybox\n/lib/libc.so.6\n/lib/ld-linux-x86-64.so.2\n/usr/bin/tool\n\
               /etc/init.d/rcS\n";
    let status = "Package: all\nStatus: install ok installed\nVersion: 1\n";
    little.file("/var/lib/dpkg/status", 0o644, status).file(
        "/var/lib/dpkg/info/all.list",
        0o644,
        own,
    );
    little
}

/// Any directory and any file can be somewhere else, and not only those that a
/// list names. By the name of the link it is what it would be without one.
#[test]
fn whatever_a_link_leads_to_goes_by_its_name() {
    // The link, what it says, where that is, and a file in it.
    for (link, says, real, file) in [
        (
            "/etc/openvpn",
            "/keep/openvpn",
            "/keep/openvpn",
            "/server.conf",
        ),
        (
            "/etc/openvpn",
            "../var/etc/vpn",
            "/var/etc/vpn",
            "/server.conf",
        ),
        ("/etc/openvpn", "/data/vpn", "/data/vpn", "/deep/er.conf"),
        ("/usr/share/app", "/big/app", "/big/app", "/data.bin"),
        ("/opt/app", "/srv/app", "/srv/app", "/lib/data.bin"),
        (
            "/usr/lib/app/plugins",
            "/home/plugins",
            "/home/plugins",
            "/x",
        ),
        // A whole one of the usual directories, in another usual one.
        ("/opt", "/data", "/data", "/app/data.bin"),
        // Only one file.
        ("/etc/vpn.conf", "/keep/vpn.conf", "/keep/vpn.conf", ""),
        ("/usr/local/bin/x", "/data/bin/x", "/data/bin/x", ""),
    ] {
        let little = with_packages();
        let path = format!("{real}{file}");
        little.file(&path, 0o644, "x").owner(&path, 990, 990);
        assert_eq!(places(&little, OWNERS), [""; 0], "{path}");
        little.link(link, says);
        assert_eq!(places(&little, OWNERS), [&path[..]], "{link}");
    }
    // A link that leads to another one, in a directory that is one itself.
    let little = with_packages();
    let path = "/keep/etc/app.d/x";
    little
        .file(path, 0o644, "x")
        .owner(path, 990, 990)
        .link("/keep/app", "etc/app.d")
        .link("/etc/app", "/keep/app");
    assert_eq!(places(&little, OWNERS), [path]);
}

/// What services write is theirs, wherever the room for it is.
#[test]
fn what_services_write_elsewhere_needs_no_origin() {
    for (link, real) in [
        ("/var/lib/mysql", "/ssd/mysql"),
        ("/var/log/app", "/keep/log"),
        ("/var/cache/app", "/ssd/for-app"),
        ("/etc/app", "/keep/app"),
        ("/srv/site", "/ssd/www"),
        ("/home/dora", "/ssd/dora"),
    ] {
        let little = with_packages();
        let path = format!("{real}/one");
        little.file(&path, 0o600, "x");
        assert_eq!(places(&little, ORIGIN), [&path[..]], "{real}");
        little.link(link, real);
        assert_eq!(places(&little, ORIGIN), [""; 0], "{link}");
        // A program among it is one all the same, but for those of people.
        little.file(&path, 0o755, linked().bytes());
        let is_somebodys = link.starts_with("/srv") || link.starts_with("/home");
        let wanted = if is_somebodys { vec![] } else { vec![path] };
        assert_eq!(places(&little, ORIGIN), wanted, "{link}");
    }
}

/// A place that says itself what it is for is that, whatever leads there.
#[test]
fn a_place_with_a_name_of_its_own_keeps_it() {
    for (link, real) in [
        ("/etc/httpd/logs", "/var/log/httpd"),
        ("/etc/httpd/run", "/run/httpd"),
        ("/usr/share/tomcat/work", "/var/cache/tomcat"),
        ("/etc/app/mine", "/etc/app"),
    ] {
        let little = with_packages();
        let path = format!("{real}/one");
        little.file(&path, 0o644, "x").owner(&path, 990, 990);
        let before = places(&little, OWNERS);
        little.link(link, real);
        assert_eq!(places(&little, OWNERS), before, "{link}");
    }
    // What somebody made for himself says nothing of what it leads to.
    for link in ["/home/alice/app", "/root/app", "/mnt/app", "/tmp/app"] {
        let little = with_packages();
        little.file("/ssd/app/run", 0o755, linked().bytes());
        little.link(link, "/ssd/app");
        assert_eq!(places(&little, ORIGIN), ["/ssd/app/run"], "{link}");
        little.link(link.replace("app", "bin").as_str(), "/usr/bin");
        little.file("/usr/bin/more", 0o644, "x");
        let wanted = ["/ssd/app/run", "/usr/bin/more"];
        assert_eq!(places(&little, ORIGIN), wanted, "{link}");
    }
    // Nor does a link of a system that is only kept on this one.
    let little = with_packages();
    little
        .file("/keep/app/one", 0o644, "x")
        .dir("/srv/other/usr/bin", 0o755)
        .link("/srv/other/etc/app", "/keep/app");
    assert_eq!(places(&little, ORIGIN), ["/keep/app/one"]);
}

/// The table about files that not everybody may change goes by the same names, and
/// so do the directories in which programs are for others.
#[test]
fn the_other_lists_go_by_these_names_too() {
    let little = with_packages();
    let unit = "/keep/units/one.service";
    little
        .file(unit, 0o666, "[Service]\nExecStart=/bin/true\n")
        .link("/etc/systemd/system", "/keep/units");
    assert_eq!(places(&little, "sensitive-files-protected"), [unit]);
    let little = good();
    let code = crate::elf::make::Make::program(94).bytes();
    little.file("/vendor/fw/dsp.elf", 0o755, code);
    let rule = "programs-fit-the-machine";
    assert_eq!(places(&little, rule), ["/vendor/fw/dsp.elf"]);
    little.link("/lib/firmware", "/vendor/fw");
    assert_eq!(places(&little, rule), [""; 0]);
}

/// A system can show a directory in another place without a link.
#[test]
fn what_is_shown_in_another_place_goes_by_that_one() {
    let little = with_packages();
    let path = "/keep/etc-app/app.conf";
    little.file(path, 0o644, "x").owner(path, 990, 990);
    assert_eq!(places(&little, OWNERS), [""; 0]);
    little.dir("/etc/app", 0o755).file(
        "/etc/fstab",
        0o644,
        "/keep/etc-app /etc/app none bind 0 0\n",
    );
    assert_eq!(places(&little, OWNERS), [path]);
}

/// Whoever has a directory on the way to what is elsewhere decides what is there.
#[test]
fn what_lies_above_something_of_the_systems_is_roots_too() {
    let little = with_packages();
    little
        .file("/keep/all/openvpn/server.conf", 0o644, "x")
        .file("/keep/other/x", 0o644, "x")
        .owner("/keep/all", 990, 990)
        .owner("/keep/other", 990, 990);
    assert_eq!(places(&little, OWNERS), [""; 0]);
    little.link("/etc/openvpn", "/keep/all/openvpn");
    assert_eq!(places(&little, OWNERS), ["/keep/all"]);
    let rules = little.look(None);
    let why = &of(&rules, OWNERS).findings[0].why;
    let says = "put something else in the place of `/keep/all/openvpn`, which `/etc/openvpn` leads";
    assert!(why.contains(says), "{why}");
}
