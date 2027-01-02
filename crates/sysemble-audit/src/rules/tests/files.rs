use super::*;
use crate::catalogue::Severity;
use crate::elf::Class;
use crate::report::Partition;
use crate::tree::Kind;

#[test]
fn a_program_with_more_rights_has_to_be_accounted_for() {
    let little = good();
    let rule = "privileged-programs-accounted-for";
    // All files were looked at, and there is none.
    assert_eq!(with(&little, rule), ["pass"]);
    little
        .file("/usr/lib/fonts/.cache", 0o4755, "x")
        .file("/usr/bin/group", 0o2755, "x")
        .file("/usr/bin/ping", 0o755, "x")
        // Nobody may start it, and a mark that means something else.
        .file("/usr/bin/off", 0o4644, "x")
        .file("/usr/bin/lock", 0o2744, "x");
    let mut raw = vec![1, 0, 0, 2];
    raw.extend((1u32 << 13).to_le_bytes());
    raw.resize(20, 0);
    little.capabilities("/usr/bin/ping", &raw);
    assert_eq!(
        with(&little, rule),
        ["/usr/bin/group", "/usr/bin/ping", "/usr/lib/fonts/.cache"]
    );
    let mut system = declared();
    system.privileged = ["/usr/bin/group", "/usr/bin/ping", "/usr/lib/fonts/.cache"]
        .map(str::to_string)
        .into();
    assert_eq!(says(&little, Some(&system), rule), ["pass"]);
}

#[test]
fn a_package_accounts_for_its_programs() {
    let little = good();
    let rule = "privileged-programs-accounted-for";
    little
        .file(
            "/lib/apk/db/installed",
            0o644,
            "P:bbsuid\nV:0.7\nF:bin\nR:bbsuid\na:0:0:4111\nR:busybox\na:0:0:755\n\n",
        )
        .file("/bin/bbsuid", 0o4111, "x");
    assert_eq!(says(&little, None, rule), ["pass"]);
    // Its package brought it without that.
    little.mode("/bin/busybox", 0o4755);
    assert_eq!(says(&little, None, rule), ["/bin/busybox"]);
    little.file("/bin/other", 0o4755, "x");
    assert_eq!(says(&little, None, rule), ["/bin/busybox", "/bin/other"]);
    // One nobody can ask.
    little
        .remove("/lib/apk")
        .remove("/bin/other")
        .file("/var/lib/rpm/Packages", 0o644, "x");
    assert_eq!(says(&little, None, rule), ["not_answered"]);
}

/// The value of the capabilities with these numbers.
pub(super) fn allowed(numbers: &[u32]) -> Vec<u8> {
    let bits = numbers.iter().fold(0u64, |all, one| all | 1 << one);
    let mut raw = vec![1, 0, 0, 2];
    raw.extend((bits as u32).to_le_bytes());
    raw.extend([0; 4]);
    raw.extend(((bits >> 32) as u32).to_le_bytes());
    raw.resize(20, 0);
    raw
}

/// Some databases have only the names of files. That one of them has `find`
/// says nothing about a `find` that starts anything as root for everybody.
#[test]
fn a_program_that_does_what_it_is_told_gives_root_away() {
    let rule = "privileged-programs-accounted-for";
    let files = [
        "/usr/bin/find",
        "/usr/bin/mawk",
        "/usr/bin/python3.12",
        "/usr/bin/vim.basic",
        "/usr/bin/tar",
        "/usr/bin/sudo",
        "/usr/bin/ping",
        "/usr/lib/tcl/interp",
        "/bin/busybox",
    ];
    let with_names = || {
        let little = good();
        for file in files.iter().filter(|file| **file != "/bin/busybox") {
            little.file(file, 0o755, linked().bytes());
        }
        little
            .link("/etc/alternatives/awk", "/usr/bin/mawk")
            .link("/usr/bin/awk", "/etc/alternatives/awk")
            .link("/usr/bin/tclsh", "../lib/tcl/interp")
            .file(
                "/var/lib/dpkg/status",
                0o644,
                "Package: all\nStatus: install ok installed\nVersion: 1\n",
            )
            .file(
                "/var/lib/dpkg/info/all.list",
                0o644,
                files.join("\n") + "\n",
            );
        little
    };
    let little = with_names();
    // What packages do bring so, and what several programs are made of.
    little
        .mode("/usr/bin/sudo", 0o4755)
        .mode("/bin/busybox", 0o4755)
        .capabilities("/usr/bin/ping", &allowed(&[13]));
    assert_eq!(says(&little, None, rule), ["pass"]);
    // The same under another name.
    let mut many = linked().bytes();
    many.extend(b"\0BusyBox v1.37.0 (2025)\0");
    little.file("/usr/bin/env", 0o4755, many).file(
        "/var/lib/dpkg/info/all.list",
        0o644,
        files.join("\n") + "\n/usr/bin/env\n",
    );
    assert_eq!(says(&little, None, rule), ["pass"]);

    let little = with_names();
    little
        .mode("/usr/bin/find", 0o4755)
        .mode("/usr/bin/mawk", 0o4755)
        .mode("/usr/lib/tcl/interp", 0o4755)
        .mode("/usr/bin/vim.basic", 0o2755)
        .capabilities("/usr/bin/python3.12", &allowed(&[7]))
        .capabilities("/usr/bin/tar", &allowed(&[2]));
    let found = [
        "/usr/bin/find",
        "/usr/bin/mawk",
        "/usr/bin/python3.12",
        "/usr/bin/tar",
        "/usr/bin/vim.basic",
        "/usr/lib/tcl/interp",
    ];
    assert_eq!(says(&little, None, rule), found);
    let rules = little.look(None);
    let why = |what: &str| {
        let mut all = of(&rules, rule).findings.iter();
        all.find(|one| one.what == what).unwrap().why.clone()
    };
    let find = why("/usr/bin/find");
    assert!(find.contains("starts every program"), "{find}");
    assert!(find.contains("package database"), "{find}");
    assert!(why("/usr/lib/tcl/interp").contains("`tclsh`"));
    // Somebody wants it so.
    let mut system = declared();
    system.privileged = found.map(str::to_string).into();
    assert_eq!(says(&little, Some(&system), rule), ["pass"]);

    // Marks that give nothing of root's.
    let little = with_names();
    little
        .mode("/usr/bin/find", 0o4755)
        .owner("/usr/bin/find", 990, 0)
        .capabilities("/usr/bin/python3.12", &allowed(&[10, 13]));
    assert_eq!(says(&little, None, rule), ["pass"]);
    // Nobody may start it.
    let little = with_names();
    little.mode("/usr/bin/find", 0o4700);
    let rules = little.look(None);
    let found = &of(&rules, rule).findings;
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].severity, Some(crate::catalogue::Severity::Low));
}

/// What a program has by capabilities ends where it starts another one. That it
/// runs as root does not.
#[test]
fn a_program_that_only_starts_others_hands_on_no_capabilities() {
    let marked = |put: &dyn Fn(&Little)| {
        let little = good();
        little.file("/usr/bin/nice", 0o755, linked().bytes());
        put(&little);
        let rules = little.look(None);
        let found = &of(&rules, "privileged-programs-accounted-for").findings;
        let one = found.iter().find(|one| one.what == "/usr/bin/nice");
        let one = one.expect("a finding about it");
        (one.severity, one.why.clone())
    };
    let (severity, why) = marked(&|little| {
        little.capabilities("/usr/bin/nice", &allowed(&[7]));
    });
    assert_eq!(severity, Some(Severity::Low));
    assert!(why.ends_with("these do not get that from it."), "{why}");
    let (severity, why) = marked(&|little| {
        little.mode("/usr/bin/nice", 0o4755);
    });
    assert_eq!(severity, None);
    assert!(why.contains("whoever starts it is root"), "{why}");
}

/// A database that has the rights as well says how the program came, and where
/// there is none at all nobody brings such a one so either.
#[test]
fn what_a_package_brought_so_is_its_own_affair() {
    let rule = "privileged-programs-accounted-for";
    let little = good();
    little
        .file(
            "/lib/apk/db/installed",
            0o644,
            "P:tools\nV:1\nF:usr/bin\nR:find\na:0:0:4755\nR:tool\n\n",
        )
        .file("/usr/bin/find", 0o4755, "x");
    assert_eq!(says(&little, None, rule), ["pass"]);
    little.remove("/lib/apk");
    let rules = little.look(None);
    let alone = of(&rules, rule);
    assert_eq!(alone.outcome, Outcome::Fail);
    assert_eq!(alone.findings[0].what, "/usr/bin/find");
    // What else there is nobody can say.
    little.file("/usr/bin/other", 0o4755, "x");
    let rules = little.look(None);
    let both = of(&rules, rule);
    assert_eq!(both.count, 1);
    assert!(both.note.as_ref().unwrap().contains("`/usr/bin/other`"));
    little.remove("/usr/bin/find");
    assert_eq!(says(&little, None, rule), ["not_applicable"]);
}

#[test]
fn a_file_open_to_everybody_is_found_where_everybody_gets() {
    let little = good();
    let rule = "no-file-anyone-can-change";
    assert_eq!(with(&little, rule), ["pass"]);
    little
        .mode("/etc/inittab", 0o777)
        .file("/root/open", 0o666, "")
        .link("/etc/link", "inittab");
    assert_eq!(with(&little, rule), ["/etc/inittab"]);
    let rules = little.look(None);
    assert!(of(&rules, rule).note.as_ref().unwrap().contains("1 file"));
}

#[test]
fn a_shared_directory_is_sticky_and_declared() {
    let little = good();
    let rule = "shared-directories-safe";
    assert_eq!(with(&little, rule), ["pass"]);
    little
        .dir("/var/drop", 0o777)
        .dir("/var/spool", 0o1777)
        .dir("/root/open", 0o777);
    assert_eq!(with(&little, rule), ["/var/drop", "/var/spool"]);
    assert_eq!(says(&little, None, rule), ["/var/drop"]);
    little
        .remove("/var")
        .mode("/tmp", 0o755)
        .link("/shared", "/tmp");
    assert_eq!(with(&little, rule), ["pass"]);
    // Declared by way of a link.
    little.mode("/tmp", 0o1777);
    let mut system = declared();
    system.shared_directories = ["/shared".to_string()].into();
    assert_eq!(says(&little, Some(&system), rule), ["pass"]);
}

/// It is two sentences: what lies in the system's directories is root's, and
/// nobody else changes what root starts. Each needs something to go by.
#[test]
fn what_is_roots_is_known_only_with_the_systems_directories_and_what_starts() {
    let answer = |little: &Little| {
        let rule = of(&little.look(None), "system-files-owned-by-root").clone();
        (rule.outcome, rule.note.unwrap_or_default())
    };
    let little = Little::new();
    little.file("/data/x", 0o644, "x");
    let (outcome, note) = answer(&little);
    assert_eq!(outcome, Outcome::NotAnswered);
    assert!(note.contains("`/etc`") && note.contains("`/usr`"), "{note}");
    // A first program of somebody's own: nobody knows what that starts.
    let little = good();
    little
        .file("/usr/sbin/own-init", 0o755, linked().bytes())
        .link("/sbin/init", "/usr/sbin/own-init");
    let (outcome, note) = answer(&little);
    assert_eq!(outcome, Outcome::Pass, "{note}");
    assert!(note.contains("nobody but root can change"), "{note}");
    for change in [
        |l: &Little| {
            _ = l
                .file("/data/run.sh", 0o755, "x")
                .owner("/data/run.sh", 990, 990)
        },
        |l: &Little| _ = l.file("/data/run.sh", 0o757, "x"),
        |l: &Little| {
            _ = l
                .file("/data/d/run.sh", 0o755, "x")
                .owner("/data", 990, 990)
        },
        |l: &Little| _ = l.file("/tmp/d/run.sh", 0o755, "x").mode("/tmp", 0o777),
    ] {
        let little = good();
        little
            .file("/usr/sbin/own-init", 0o755, linked().bytes())
            .link("/sbin/init", "/usr/sbin/own-init");
        change(&little);
        let (outcome, note) = answer(&little);
        assert_eq!(outcome, Outcome::NotAnswered, "{note}");
        for says in ["what `/sbin/init` starts is not known here", "run.sh`"] {
            assert!(note.to_lowercase().contains(says), "{note}");
        }
    }
}

#[test]
fn what_makes_up_the_system_belongs_to_root() {
    let little = good();
    let rule = "system-files-owned-by-root";
    assert_eq!(with(&little, rule), ["pass"]);
    // Its own files are its own.
    little
        .owner("/srv/www", 990, 990)
        .owner("/srv/www/index.html", 990, 990);
    assert_eq!(with(&little, rule), ["pass"]);
    little
        .owner("/usr/bin/tool", 990, 0)
        .file("/etc/app/a", 0o644, "")
        .file("/etc/app/b", 0o644, "")
        .owner("/etc/app", 990, 0)
        .owner("/etc/app/a", 990, 0)
        .owner("/etc/app/b", 5, 0);
    assert_eq!(
        with(&little, rule),
        ["/etc/app", "/etc/app/b", "/usr/bin/tool"]
    );
    // What root starts at boot, wherever it is.
    little.owner("/usr/bin/tool", 0, 0).remove("/etc/app");
    // What the firmware starts, wherever its partition is.
    for path in ["/boot/efi/EFI/x.efi", "/efi/EFI/x.efi"] {
        let little = little.copy();
        little.file(path, 0o644, "MZ").owner(path, 990, 0);
        assert_eq!(with(&little, rule), [path]);
    }
    little
        .file("/home/dev/app", 0o755, linked().bytes())
        .owner("/home/dev/app", 990, 0)
        .file("/etc/inittab", 0o644, "::respawn:/home/dev/app\n");
    assert_eq!(with(&little, rule), ["/home/dev/app"]);
    little.file("/etc/inittab", 0o644, "::respawn:su www -c /home/dev/app\n");
    assert_eq!(with(&little, rule), ["pass"]);
}

/// Who can change what an interpreter is given to run, or what says what is
/// started, has his own commands run as root.
#[test]
fn what_decides_on_what_root_runs_is_the_systems_too() {
    let rule = "system-files-owned-by-root";
    let somebodys = |little: &Little, path: &str| {
        little.file(path, 0o644, "x\n").owner(path, 990, 0);
    };
    const APP: &str = "/home/dev/app.py";
    for line in [
        "python3 /home/dev/app.py",
        "nohup /usr/bin/python3 -u /home/dev/app.py --all &",
        "cd /home/dev && python3 app.py",
        "cd /home; cd dev; python3 ./app.py &",
        "screen -dmS app python3 /home/dev/app.py",
    ] {
        let little = good();
        for program in ["python3", "screen"] {
            little.file(&format!("/usr/bin/{program}"), 0o755, linked().bytes());
        }
        little.file("/etc/init.d/rcS", 0o755, format!("#!/bin/sh\n{line}\n"));
        assert_eq!(with(&little, rule), ["pass"], "{line}");
        somebodys(&little, APP);
        assert_eq!(with(&little, rule), [APP], "{line}");
        assert!(why(&little, rule).starts_with("Root starts it at boot, and"));
        // The directory it is in is his.
        little.owner(APP, 0, 0).owner("/home/dev", 990, 0);
        assert_eq!(with(&little, rule), [APP], "{line}");
    }
    for line in [
        "echo python3 /home/dev/app.py",
        "su www -c 'python3 /home/dev/app.py'",
        "python3 -m app /home/dev/app.py",
        "python3 -c 'x' /home/dev/app.py",
    ] {
        let little = good();
        little
            .file("/usr/bin/python3", 0o755, linked().bytes())
            .file("/etc/init.d/rcS", 0o755, format!("#!/bin/sh\n{line}\n"));
        somebodys(&little, APP);
        assert_eq!(with(&little, rule), ["pass"], "{line}");
    }

    // A unit that is only linked to, one that begins in a directory, the
    // settings of a service, and a file dropped in beside it.
    let units = |says: &str| {
        let little = super::ways::systemd();
        little
            .file("/usr/bin/python3", 0o755, linked().bytes())
            .file("/srv/units/x.service", 0o644, says)
            .link("/etc/systemd/system/x.service", "/srv/units/x.service")
            .link(
                "/etc/systemd/system/multi-user.target.wants/x.service",
                "../x.service",
            );
        little
    };
    let service = "[Service]\nExecStart=/usr/bin/python3 app.py\nWorkingDirectory=/home/dev\n\
                   EnvironmentFile=-/srv/x.env\n";
    let little = units(service);
    let before = with(&little, rule);
    for (path, says) in [
        (APP, "Root starts it at boot, and"),
        (
            "/srv/units/x.service",
            "It says what root starts at boot, and",
        ),
        (
            "/srv/x.env",
            "Root starts a service with the settings in it at boot, and",
        ),
    ] {
        let little = units(service);
        let text = if path.ends_with("service") {
            service
        } else {
            "A=1\n"
        };
        little.file(path, 0o644, text).owner(path, 990, 0);
        let found = of(&little.look(None), rule).clone();
        let own = found.findings.iter().find(|one| one.what == path);
        let own = own.unwrap_or_else(|| panic!("{path}: {:?}", found.findings));
        assert!(own.why.starts_with(says), "{path}: {}", own.why);
        // Of a user's own service nothing of root's hangs on it.
        let his = service.replace("[Service]\n", "[Service]\nUser=www\n");
        little.file("/srv/units/x.service", 0o644, his);
        little.owner("/srv/units/x.service", 0, 0);
        assert_eq!(with(&little, rule), before, "{path}");
    }
}

#[test]
fn every_owner_is_one_the_system_knows() {
    let little = good();
    let rule = "every-owner-exists";
    assert_eq!(with(&little, rule), ["pass"]);
    little
        .owner("/srv/www/index.html", 1000, 990)
        .owner("/etc/inittab", 0, 77)
        .file("/opt/a/b", 0o644, "")
        .owner("/opt/a", 1000, 1000)
        .owner("/opt/a/b", 1000, 1000);
    assert_eq!(
        with(&little, rule),
        ["/etc/inittab", "/opt/a", "/srv/www/index.html"]
    );
    little.remove("/etc/group");
    assert_eq!(with(&little, rule), ["not_answered"]);
}

/// The findings of a rule: what each is about, how grave it is, and why.
fn told(little: &Little, id: &str) -> Vec<(String, Option<Severity>, String)> {
    let rules = little.look(None);
    let findings = of(&rules, id).findings.iter();
    findings
        .map(|one| (one.what.clone(), one.severity, one.why.clone()))
        .collect()
}

fn note(little: &Little, id: &str) -> String {
    let rules = little.look(None);
    of(&rules, id).note.clone().unwrap_or_default()
}

/// What belongs to a number that no account has nobody can change now: whoever
/// gets the number next can.
#[test]
fn a_number_without_an_account_is_nobody_yet() {
    let little = good();
    little
        .file("/opt/app/run", 0o755, "x")
        .owner("/opt/app/run", 1000, 0);
    let rule = "system-files-owned-by-root";
    let says = &told(&little, rule)[0].2;
    assert_eq!(
        says,
        "It belongs to number 1000, which no account has: the next one that gets it can put \
         anything in it."
    );
    // By its directory, and by a list.
    little
        .owner("/opt/app/run", 0, 0)
        .file("/etc/init.d/rcS", 0o755, "#!/bin/sh\n/data/x/run\n")
        .file("/data/x/run", 0o755, "#!/bin/sh\n")
        .owner("/data/x", 1000, 0);
    let says = &told(&little, rule)[0].2;
    assert!(
        says.contains("whoever gets number 1000 next can put something else in its place (no account has it now)"),
        "{says}"
    );
    // The accounts of a domain are on no disk.
    little
        .file("/etc/nsswitch.conf", 0o644, "passwd: files sss\n")
        .file("/usr/lib64/libnss_sss.so.2", 0o755, "x");
    super::refuted::start(&little, "sssd");
    let says = &told(&little, rule)[0].2;
    assert!(says.contains("whoever has number 1000 can"), "{says}");
    // One of the numbers that somebody may use for his containers.
    little
        .file("/etc/nsswitch.conf", 0o644, "passwd: files\n")
        .file("/etc/subuid", 0o644, "www:1000:10\n");
    let says = &told(&little, rule)[0].2;
    assert!(
        says.contains(
            "`www` can put something else in its place, by the numbers that `/etc/subuid` gives it"
        ),
        "{says}"
    );
}

/// Whoever does not get into a directory changes nothing in it.
#[test]
fn what_lies_behind_a_closed_directory_is_changed_by_nobody() {
    let little = good();
    let rule = "system-files-owned-by-root";
    little
        .file("/etc/init.d/rcS", 0o755, "#!/bin/sh\n/root/scripts/x\n")
        .file("/root/scripts/x", 0o755, "#!/bin/sh\n")
        .mode("/root/scripts", 0o777);
    assert_eq!(told(&little, rule), []);
    little.owner("/root/scripts/x", 990, 0);
    let (_, severity, why) = told(&little, rule).remove(0);
    assert_eq!(severity, Some(Severity::Low));
    assert_eq!(
        why,
        "Root starts it at boot, and it belongs to `www`, which does not get into `/root`: nobody \
         changes anything by that now."
    );
    // By a group it does.
    little.owner("/root", 0, 990).mode("/root", 0o750);
    let (_, severity, why) = told(&little, rule).remove(0);
    assert_eq!(severity, None);
    assert!(why.ends_with("who can put anything in it."), "{why}");
}

/// A squashfs is made once, whatever the modes in it say.
#[test]
fn nobody_writes_to_what_is_made_once() {
    let little = good();
    little
        .file("/usr/share/open", 0o777, "x")
        .dir("/usr/share/all", 0o777)
        .file("/opt/app/run", 0o755, "x")
        .owner("/opt/app/run", 1000, 0)
        .file("/data/open", 0o666, "x");
    let part = |number, kind: &str, at: &str| Partition {
        number,
        bytes: 1 << 20,
        filesystem: Some(kind.to_string()),
        label: None,
        mounted_at: Some(at.to_string()),
    };
    let look = |little: &Little, kind: &str| {
        let parts = [part(1, kind, "/"), part(2, "ext4", "/data")];
        let rules = little.look_with(None, &parts, &[]);
        let all = [
            "no-file-anyone-can-change",
            "shared-directories-safe",
            "system-files-owned-by-root",
        ];
        let all = all.map(|id| of(&rules, id).findings.clone());
        let all = all.into_iter().flatten();
        all.map(|one| (one.what, one.severity, one.why))
            .collect::<Vec<_>>()
    };
    for (what, severity, why) in look(&little, "squashfs") {
        let is_fixed = what != "/data/open";
        assert_eq!(severity, is_fixed.then_some(Severity::Low), "{what}: {why}");
        assert_eq!(
            why.contains("it is a squashfs, which nobody writes to"),
            is_fixed,
            "{why}"
        );
    }
    assert_eq!(look(&little, "squashfs").len(), 4);
    assert!(look(&little, "ext4")
        .iter()
        .all(|(_, severity, _)| severity.is_none()));
    // OpenWrt lays another one over it every time.
    little
        .file("/sbin/procd", 0o755, linked().bytes())
        .link("/sbin/init", "procd");
    assert!(look(&little, "squashfs")
        .iter()
        .all(|(_, severity, _)| severity.is_none()));
}

/// Until the system has started `/tmp` is what the disk has, and then it is not.
#[test]
fn what_the_start_puts_right_counts_only_until_then() {
    let rule = "shared-directories-safe";
    let little = good();
    little.mode("/tmp", 0o777);
    assert_eq!(told(&little, rule)[0].1, None);
    let by_a_list = little.copy();
    by_a_list
        .file("/usr/bin/systemd-tmpfiles", 0o755, linked().bytes())
        .file(
            "/usr/lib/tmpfiles.d/tmp.conf",
            0o644,
            "q /tmp 1777 root root 10d\n",
        );
    let in_memory = little.copy();
    in_memory.file(
        "/etc/init.d/rcS",
        0o755,
        "#!/bin/sh\nmount -t tmpfs tmpfs /tmp\n",
    );
    // It looks first whether that is so already.
    let once = little.copy();
    once.file(
        "/etc/init.d/rcS",
        0o755,
        "#!/bin/sh\nmountpoint -q /tmp || mount -t tmpfs tmpfs /tmp\n",
    );
    // Where that may not come, all of it may count.
    let perhaps = little.copy();
    perhaps.file(
        "/etc/init.d/rcS",
        0o755,
        "#!/bin/sh\n[ -b /dev/sdz ] && mount -t tmpfs tmpfs /tmp\n",
    );
    perhaps.tools();
    assert_eq!(told(&perhaps, rule)[0].1, None);
    for (little, by) in [
        (by_a_list, "tmp.conf` makes it otherwise"),
        (in_memory, "rcS` mounts a tmpfs over `/tmp`"),
        (once, "rcS` mounts a tmpfs over `/tmp`"),
    ] {
        let (_, severity, why) = told(&little, rule).remove(0);
        assert!(why.contains(by), "{why}");
        assert_eq!(severity, Some(Severity::Low));
    }
}

/// cron and others pass over a file that is not root's: nothing in it runs.
#[test]
fn a_list_that_is_passed_over_starts_nothing() {
    let rule = "system-files-owned-by-root";
    let little = super::ways::systemd();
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
        .file("/etc/cron.d/x", 0o644, "1 1 * * * root /bin/true\n");
    assert_eq!(told(&little, rule), []);
    little.owner("/etc/cron.d/x", 990, 0);
    let (_, severity, why) = told(&little, rule).remove(0);
    assert_eq!(severity, Some(Severity::Low));
    assert_eq!(
        why,
        "It belongs to `www`, so cron passes over it: nothing that stands in it is started."
    );
    // A script that is started by such a list is started when its time has come.
    little
        .file("/etc/cron.d/x", 0o644, "1 1 * * * root /srv/x.sh\n")
        .file("/srv/x.sh", 0o755, "#!/bin/sh\n")
        .owner("/srv/x.sh", 990, 0);
    let (_, severity, why) = told(&little, rule).remove(0);
    assert_eq!(severity, None);
    assert!(
        why.starts_with("Root starts it when its time has come, and it belongs to"),
        "{why}"
    );
}

/// A unit that asks for something first is passed over without it.
#[test]
fn what_has_conditions_is_started_when_they_are_met() {
    let rule = "system-files-owned-by-root";
    let little = super::ways::systemd();
    let unit = "/etc/systemd/system/x.service";
    little
        .file(
            unit,
            0o644,
            "[Unit]\nConditionPathExists=/etc/x\n[Service]\nExecStart=/srv/x\n",
        )
        .link(
            "/etc/systemd/system/multi-user.target.wants/x.service",
            "../x.service",
        )
        .file("/srv/x", 0o755, linked().bytes())
        .owner("/srv/x", 990, 0)
        .owner(unit, 990, 0);
    let why = |path: &str| {
        let all = told(&little, rule);
        all.into_iter().find(|one| one.0 == path).unwrap().2
    };
    assert!(why("/srv/x").starts_with(
        "Root starts it at boot if the conditions in `/etc/systemd/system/x.service` are met, and"
    ));
    assert!(why(unit)
        .starts_with("It says what root starts at boot if the conditions in it are met, and"));
}

/// Some directories belong to an account because it needs them so.
#[test]
fn what_is_called_like_an_account_is_its_own() {
    let rule = "system-files-owned-by-root";
    let little = good();
    little
        .file("/etc/www/key", 0o600, "x")
        .owner("/etc/www/key", 990, 0)
        .file("/etc/wwwx", 0o600, "x")
        .owner("/etc/wwwx", 990, 0);
    let all = told(&little, rule);
    let of = |path: &str| all.iter().find(|one| one.0 == path).unwrap().1;
    assert_eq!(
        (of("/etc/www/key"), of("/etc/wwwx")),
        (Some(Severity::Low), None)
    );
    // What root starts from there is another thing.
    little
        .file("/etc/init.d/rcS", 0o755, "#!/bin/sh\n/etc/www/key\n")
        .mode("/etc/www/key", 0o755);
    let all = told(&little, rule);
    let of = |path: &str| all.iter().find(|one| one.0 == path).unwrap().1;
    assert_eq!(of("/etc/www/key"), None);
}

/// A number is somebody's where a file lends it to him, where systemd gives it
/// out, and where the accounts of another system count.
#[test]
fn a_number_can_be_somebodys_who_is_no_account() {
    let rule = "every-owner-exists";
    let little = good();
    little
        .file("/srv/x", 0o644, "")
        .owner("/srv/x", 100_005, 100_005);
    assert_eq!(told(&little, rule).len(), 1);
    let lent = little.copy();
    lent.file("/etc/subuid", 0o644, "www:100000:65536\n").file(
        "/etc/subgid",
        0o644,
        "www:100000:65536\n",
    );
    assert_eq!(told(&lent, rule), []);
    // A directory service has accounts too, and nobody knows them here.
    let strangers = little.copy();
    strangers.file("/etc/nsswitch.conf", 0o644, "passwd: files sss\n");
    // They are only asked where the library for that is, and what that asks.
    let rules = strangers.look(None);
    assert_eq!(of(&rules, rule).outcome, Outcome::Fail);
    strangers.file("/usr/lib64/libnss_sss.so.2", 0o755, "x");
    super::refuted::start(&strangers, "sssd");
    let rules = strangers.look(None);
    assert_eq!(of(&rules, rule).outcome, Outcome::NotAnswered);
    assert!(note(&strangers, rule).contains("`/srv/x`"));
    // Of a container.
    little
        .owner("/srv/x", 0, 0)
        .file("/var/lib/docker/overlay2/a/diff/x", 0o644, "")
        .owner("/var/lib/docker/overlay2/a/diff/x", 7777, 0);
    assert_eq!(told(&little, rule), []);
    assert!(note(&little, rule).contains("left out: `/var/lib/docker`"));
    // What it writes into a volume stays when it goes.
    let volume = "/var/lib/docker/volumes/db/_data/x";
    little.file(volume, 0o644, "").owner(volume, 999, 0);
    assert_eq!(told(&little, rule)[0].0, volume);
    let systemd = super::ways::systemd();
    systemd.file("/srv/x", 0o644, "");
    for (number, is_known) in [
        (60_100, true),
        (60_550, false),
        (600_000, true),
        (1_900_000_000, false),
    ] {
        systemd.owner("/srv/x", number, 0);
        assert_eq!(told(&systemd, rule).is_empty(), is_known, "{number}");
    }
}

/// A program of a snapshot or a container is registered in its own database.
#[test]
fn a_marked_program_of_another_system_is_not_asked() {
    let rule = "privileged-programs-accounted-for";
    let little = good();
    let database = "Package: x\nStatus: install ok installed\nVersion: 1\n";
    little
        .file("/var/lib/dpkg/status", 0o644, database)
        .file("/var/lib/dpkg/info/x.list", 0o644, "/usr/bin/su\n")
        .file("/usr/bin/su", 0o4755, "x")
        .file("/.snapshots/1/snapshot/usr/bin/su", 0o4755, "x")
        .dir("/.snapshots/1/snapshot/etc", 0o755);
    assert_eq!(told(&little, rule), []);
    let note = note(&little, rule);
    assert!(note.contains("`/.snapshots/1/snapshot`"), "{note}");
    // dpkg knows the names only.
    assert!(
        note.contains("dpkg does not say with which rights a program came"),
        "{note}"
    );
    let other = "root root 0755 /usr/bin/su\n";
    little.file("/var/lib/dpkg/statoverride", 0o644, other);
    let why = &told(&little, rule)[0].2;
    assert!(
        why.contains("and `/var/lib/dpkg/statoverride` has it with mode 0755"),
        "{why}"
    );
}

/// What only its owner may start gives him something when he is not root.
#[test]
fn a_right_of_its_owners_alone_is_one() {
    let rule = "privileged-programs-accounted-for";
    let little = good();
    let net_admin = [
        0, 0, 0, 2, 0, 0x10, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    ];
    little
        .file("/usr/bin/x", 0o700, "x")
        .capabilities("/usr/bin/x", &net_admin);
    let severity = |little: &Little| {
        let rules = little.look(Some(&declared()));
        let one = of(&rules, rule).findings[0].clone();
        (one.severity, one.why)
    };
    assert_eq!(severity(&little).0, Some(Severity::Low));
    little.owner("/usr/bin/x", 990, 0);
    let (grave, why) = severity(&little);
    assert_eq!(grave, None);
    assert!(why.contains("only `www`, whose it is, may"), "{why}");
}

#[test]
fn a_device_file_belongs_into_dev() {
    let little = good();
    let rule = "no-stray-device-files";
    little
        .device("/dev/sda", Kind::Block, 0x0800)
        // The mark of a deleted file in a layer of a container.
        .device("/var/lib/docker/x", Kind::Character, 0);
    assert_eq!(with(&little, rule), ["pass"]);
    little.device("/usr/lib/disk", Kind::Block, 0x0801);
    assert_eq!(with(&little, rule), ["/usr/lib/disk"]);
    assert!(why(&little, rule).contains("block device 8:1 (a disk)"));
    // That of a service in a directory of its own reaches nothing.
    little
        .remove("/usr/lib/disk")
        .device("/var/spool/postfix/dev/null", Kind::Character, 0x0103);
    let (_, severity, why) = told(&little, rule).remove(0);
    assert_eq!(severity, Some(Severity::Low));
    assert!(
        why.ends_with("It leads to no disk and to no memory."),
        "{why}"
    );
    // In the `/dev` of another system each has its place.
    little
        .remove("/var/spool/postfix")
        .dir("/srv/root/usr", 0o755)
        .dir("/srv/root/etc", 0o755)
        .device("/srv/root/dev/null", Kind::Character, 0x0103);
    assert_eq!(told(&little, rule), []);
    assert!(note(&little, rule).contains("left out: `/srv/root`"));
    // A disk is one there, too.
    little.device("/srv/root/dev/sda", Kind::Block, 0x0800);
    assert_eq!(told(&little, rule).len(), 1);
}

#[test]
fn what_every_copy_would_share_is_found() {
    let little = good();
    let rule = "no-secrets-on-disk";
    little
        .file("/etc/machine-id", 0o444, "uninitialized\n")
        .link("/root/.bash_history", "/dev/null")
        .file("/root/.sh_history", 0o600, "");
    assert_eq!(with(&little, rule), ["pass"]);
    let key = format!(
        "-----BEGIN {} KEY-----\nMC4CAQAwBQYDK2VwBCIEIEFsbExldHRlcnNBcmVNYWRlVXBIZXJlRm9yQVRlc3Qh\n-----END\n",
        "PRIVATE"
    );
    little
        .file("/etc/keys/device", 0o600, &key)
        .file(
            "/etc/machine-id",
            0o444,
            "0123456789abcdef0123456789abcdef\n",
        )
        .link("/var/lib/dbus/machine-id", "/etc/machine-id")
        .file("/root/.ash_history", 0o600, "passwd\n");
    assert_eq!(
        with(&little, rule),
        ["/etc/keys/device", "/etc/machine-id", "/root/.ash_history"]
    );
    let mut system = declared();
    system.secrets = [
        "/etc/keys/device".to_string(),
        "/etc/machine-id".to_string(),
        "/root/.ash_history".to_string(),
    ]
    .into();
    assert_eq!(says(&little, Some(&system), rule), ["pass"]);
}

#[test]
fn a_file_nobody_claims_is_found() {
    let little = good();
    let rule = "every-file-has-an-origin";
    assert_eq!(with(&little, rule), ["pass"]);
    little
        // Settings and what services keep are made here.
        .file("/etc/hostname", 0o644, "x")
        .file("/var/lib/app/data", 0o644, "x")
        .file("/usr/lib/one", 0o644, "x")
        .file("/opt/app/bin/a", 0o755, "x")
        .file("/opt/app/share/b", 0o644, "x")
        .file("/etc/hook", 0o755, "#!/bin/sh\n")
        .file("/var/lib/app/plugin.so", 0o644, library("p").bytes())
        .link("/usr/bin/other", "tool");
    assert_eq!(
        with(&little, rule),
        [
            "/etc/hook",
            "/opt/app/",
            "/usr/lib/one",
            "/var/lib/app/plugin.so"
        ]
    );
}

#[test]
fn a_declaration_without_components_is_one_finding() {
    let little = good();
    let rule = "every-file-has-an-origin";
    let mut system = declared();
    system.components.clear();
    assert_eq!(says(&little, Some(&system), rule), ["/"]);
    // None of them is there any more.
    system = declared();
    system.components.truncate(1);
    system.components[0].files = vec!["/usr/lib/gone/".to_string()];
    let rules = little.look(Some(&system));
    let result = of(&rules, rule);
    assert_eq!(result.count, 1);
    assert!(result.note.as_ref().unwrap().contains("`busybox`"));
}

#[test]
fn a_package_is_an_origin_too_and_so_is_a_source() {
    let little = good();
    let rule = "every-file-has-an-origin";
    little
        .file(
            "/var/lib/dpkg/status",
            0o644,
            "Package: all\nStatus: install ok installed\nVersion: 1\n",
        )
        .file(
            "/var/lib/dpkg/info/all.list",
            0o644,
            "/bin/busybox\n/lib/libc.so.6\n/lib/ld-linux-x86-64.so.2\n/usr/bin/tool\n\
             /etc/init.d/rcS\n/usr/lib/python3/a.py\n",
        )
        .file("/usr/lib/python3/a.py", 0o644, "")
        .file("/usr/lib/python3/__pycache__/a.cpython-312.pyc", 0o644, "")
        .file("/usr/share/icons/hicolor/icon-theme.cache", 0o644, "");
    assert_eq!(says(&little, None, rule), ["pass"]);
    little.file("/usr/lib/python3/__pycache__/b.cpython-312.pyc", 0o644, "");
    assert_eq!(
        says(&little, None, rule),
        ["/usr/lib/python3/__pycache__/b.cpython-312.pyc"]
    );
    little
        .remove("/var/lib/dpkg")
        .file("/usr/lib/sysimage/rpm/Packages.db", 0o644, "x");
    assert_eq!(says(&little, None, rule), ["not_answered"]);
}

/// There are more package databases than are read here, and another system
/// inside of this one has its own.
#[test]
fn what_others_account_for_is_not_said_to_be_nobodys() {
    let rule = "every-file-has-an-origin";
    let little = good();
    little.file("/var/db/xbps/pkgdb-0.38.plist", 0o644, "x");
    let says = note(&little, rule);
    assert!(
        says.contains("no package database was found where they usually are"),
        "{says}"
    );
    // A manager without what it wrote down has that somewhere, or lost it.
    little.file("/usr/bin/apk", 0o755, linked().bytes());
    let says = "`apk` is on the disk, and where what it installed is written down is not known";
    assert!(note(&little, rule).contains(says));
    little.file("/usr/lib/sysimage/rpm/Packages.db", 0o644, "x");
    assert!(note(&little, rule)
        .contains("`/usr/lib/sysimage/rpm/Packages.db`) has a form that is not read here"));
    let little = good();
    let database = "Package: all\nStatus: install ok installed\nVersion: 1\n";
    little
        .file("/var/lib/dpkg/status", 0o644, database)
        .file("/var/lib/dpkg/info/all.list", 0o644, "/bin/busybox\n/lib/libc.so.6\n/lib/ld-linux-x86-64.so.2\n/usr/bin/tool\n/etc/init.d/rcS\n")
        .file("/.snapshots/1/snapshot/usr/bin/x", 0o755, "x")
        .dir("/.snapshots/1/snapshot/etc", 0o755)
        .file("/efi/loader/entries/a.conf", 0o644, "x")
        .file("/usr/share/info/dir.old", 0o644, "x")
        .file("/swapfile", 0o600, "x")
        .file("/etc/fstab", 0o644, "/swapfile none swap sw 0 0\n");
    assert_eq!(told(&little, rule), []);
    assert!(note(&little, rule).contains("`/.snapshots/1/snapshot`"));
    little.file("/usr/lib/x", 0o644, "x");
    let (what, _, why) = told(&little, rule).remove(0);
    assert_eq!(what, "/usr/lib/x");
    assert!(
        why.ends_with("somebody put it there, or a tool made it that is not known here."),
        "{why}"
    );
}

/// Python makes one of each file of a package, on every system the same.
#[test]
fn a_key_in_what_is_made_of_a_packaged_file_is_everybodys() {
    let little = good();
    let key = format!(
        "-----BEGIN {} KEY-----\nMC4CAQAwBQYDK2VwBCIEIEFsbExldHRlcnNBcmVNYWRlVXBIZXJlRm9yQVRlc3Qh\n-----END\n",
        "PRIVATE"
    );
    little
        .file(
            "/var/lib/dpkg/status",
            0o644,
            "Package: all\nStatus: install ok installed\nVersion: 1\n",
        )
        .file(
            "/var/lib/dpkg/info/all.list",
            0o644,
            "/usr/lib/python3/a.py\n",
        )
        .file("/usr/lib/python3/a.py", 0o644, "x\n")
        .file(
            "/usr/lib/python3/__pycache__/a.cpython-312.pyc",
            0o644,
            &key,
        )
        .file(
            "/usr/lib/python3/__pycache__/b.cpython-312.pyc",
            0o644,
            &key,
        );
    let rules = little.look(None);
    let findings = &of(&rules, "no-secrets-on-disk").findings;
    let of_all = |index: usize| {
        findings[index]
            .why
            .contains("every system with this package")
    };
    assert_eq!((findings.len(), of_all(0), of_all(1)), (2, true, false));
}

/// What is made or changed on this machine is on no other, though a package has
/// its name; and behind a password a key has to be opened first.
#[test]
fn a_key_that_was_made_here_is_not_everybodys() {
    let rule = "no-secrets-on-disk";
    let below = "MC4CAQAwBQYDK2VwBCIEIEFsbExldHRlcnNBcmVNYWRlVXBIZXJlRm9yQVRlc3Qh";
    let with = |kind: &str, below: &str| {
        format!("-----BEGIN {kind} KEY-----\n{below}\n-----END {kind} KEY-----\n")
    };
    let key = |kind: &str| with(kind, below);
    // How the key is locked comes before it.
    let how = [&[0x30, 87][..], &[7; 87]].concat();
    let locked = [&[0x30, 0x81, 155][..], &how, &[4, 64], &[9; 64]].concat();
    let locked = in_base64(&locked);
    let little = good();
    let database = "Package: all\nStatus: install ok installed\nVersion: 1\n";
    little
        .file("/var/lib/dpkg/status", 0o644, database)
        .file(
            "/var/lib/dpkg/info/all.list",
            0o644,
            "/etc/x/key.pem\n/usr/lib/x/key.pem\n",
        )
        .file("/etc/x/key.pem", 0o600, key("PRIVATE"))
        .file("/usr/lib/x/key.pem", 0o600, key("PRIVATE"))
        .file("/srv/locked.pem", 0o600, with("ENCRYPTED PRIVATE", &locked));
    let all = told(&little, rule);
    let of = |path: &str| &all.iter().find(|one| one.0 == path).unwrap().2;
    assert!(of("/etc/x/key.pem").ends_with("whoever has a copy of the image has it."));
    assert!(of("/usr/lib/x/key.pem").contains("every system with this package"));
    assert!(
        of("/srv/locked.pem").ends_with("and can use it once he knows or guesses its password.")
    );
    // Of an initial memory disk only what is not compressed is read.
    little.file(
        "/boot/initrd.img",
        0o600,
        format!("070701{}", "0".repeat(200)),
    );
    assert!(note(&little, rule).contains("was not searched either: 1 file has something in it"));
    // With the head that U-Boot wants in front of it, however it is packed.
    let with_a_head =
        |below: &[u8]| [&[0x27, 5, 0x19, 0x56][..], &[7; 60], below, &[7; 99]].concat();
    for (number, below) in [
        &b"070701"[..],
        b"\xfd7zXZ\0",
        &[0x1f, 0x8b, 8],
        &[0x5d, 0, 0, 0x80, 0, 255, 255, 255, 255, 255, 255, 255, 255],
    ]
    .into_iter()
    .enumerate()
    {
        little.file(&format!("/boot/uInit-{number}"), 0o600, with_a_head(below));
        let says = format!(
            "was not searched either: {} files have something in",
            number + 2
        );
        assert!(note(&little, rule).contains(&says), "{below:?}");
    }
    // Its scripts are text.
    little.file("/boot/boot.scr", 0o644, with_a_head(b"echo hello\n"));
    assert!(note(&little, rule).contains("was not searched either: 5 files have something in"));
}

/// Found by the exam on a real system: one directory was left out by its name.
#[test]
fn what_somebody_typed_is_found_among_documents_too() {
    let little = good();
    little
        .file("/usr/share/doc/.psql_history", 0o600, "select 1;\n")
        .file("/usr/share/doc/shell-history", 0o644, "a text about it\n");
    let found = with(&little, "no-secrets-on-disk");
    assert_eq!(found, ["/usr/share/doc/.psql_history"]);
}

/// With 64 letters, as settings have files in them.
pub(crate) fn in_base64(bytes: &[u8]) -> String {
    const LETTERS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for three in bytes.chunks(3) {
        let number = (0..3).fold(0u32, |all, at| {
            all << 8 | u32::from(three.get(at).copied().unwrap_or(0))
        });
        for at in 0..4 {
            let letter = LETTERS[(number >> (18 - 6 * at)) as usize & 63] as char;
            out.push(if at <= three.len() { letter } else { '=' });
        }
    }
    out
}

/// A private key is one in every way settings keep it.
#[test]
fn a_private_key_is_found_in_the_settings_that_hold_it() {
    let rule = "no-secrets-on-disk";
    // Put together so that nothing takes this file for a key.
    let pem = |kind: &str| {
        let below = "MC4CAQAwBQYDK2VwBCIEIEFsbExldHRlcnNBcmVNYWRlVXBIZXJlRm9yQVRlc3Qh";
        format!("-----BEGIN {kind} KEY-----\n{below}\n-----END {kind} KEY-----\n")
    };
    let secret = in_base64(pem("PRIVATE").as_bytes());
    let public = in_base64(pem("PUBLIC").as_bytes());
    let certificate = "-----BEGIN CERTIFICATE-----\nMIIBAAAA\n-----END CERTIFICATE-----\n";
    let both = in_base64(format!("{certificate}{}", pem("RSA PRIVATE")).as_bytes());
    let folded: Vec<String> = secret
        .as_bytes()
        .chunks(60)
        .map(|line| format!("      {}", String::from_utf8_lossy(line)))
        .collect();
    let one = format!("{}=", "a1B2c3D4".repeat(6).split_at(43).0);
    let number = "Q".repeat(43);
    let all = [
        (
            "/root/.kube/config",
            format!("users:\n- user:\n    client-key-data: {secret}\n"),
        ),
        (
            "/etc/app/secret.json",
            format!("{{\"data\": {{\"tls.pem\": \"{both}\"}}}}"),
        ),
        (
            "/etc/cloud/cloud.cfg.d/k.cfg",
            format!(
                "write_files:\n- encoding: b64\n  content: |\n{}\n",
                folded.join("\n")
            ),
        ),
        (
            "/etc/NetworkManager/system-connections/w.nmconnection",
            format!("[wireguard]\nlisten-port=1\nprivate-key={one}\n"),
        ),
        (
            "/etc/netplan/60-w.yaml",
            format!("tunnels:\n  w:\n    mode: wireguard\n    key: {one}\n"),
        ),
        (
            "/etc/netplan/61-w.yaml",
            format!("tunnels:\n  w:\n    mode: wireguard\n    keys:\n      private: \"{one}\"\n"),
        ),
        // One program takes all files here, and they can be another one's.
        (
            "/etc/NetworkManager/system-connections/62-w.yaml",
            format!("tunnels:\n  w:\n    mode: wireguard\n    key: {one}\n"),
        ),
        (
            "/etc/NetworkManager/system-connections/w.conf",
            format!("[wireguard]\nlisten-port=1\nprivate-key={one}\n"),
        ),
        (
            "/etc/NetworkManager/system-connections/w.netdev",
            format!("[NetDev]\nKind=wireguard\n[WireGuard]\nPrivateKey={one}\n"),
        ),
        (
            "/etc/letsencrypt/accounts/a/private_key.json",
            format!("{{\"e\": \"AQAB\", \"d\": \"{number}\", \"kty\": \"RSA\"}}"),
        ),
        (
            "/var/lib/tor/one/hs_ed25519_secret_key",
            format!("== ed25519v1-secret: type0 ==\0\0\0{}", "k".repeat(64)),
        ),
    ];
    for (path, says) in &all {
        let little = good();
        little.file(path, 0o600, says);
        assert_eq!(with(&little, rule), [*path], "{says}");
    }
    // Nobody keeps these to himself.
    let little = good();
    little
        .file(
            "/root/.kube/config",
            0o600,
            format!("certificate-authority-data: {public}\n"),
        )
        .file("/etc/app/ca.json", 0o600, in_base64(certificate.as_bytes()))
        .file(
            "/etc/netplan/62-w.yaml",
            0o600,
            format!(
                "mode: wireguard\nkey: /etc/wireguard/private.key\npeers:\n- keys:\n    \
                 public: {one}\n"
            ),
        )
        .file(
            "/etc/netplan/63-x.yaml",
            0o600,
            format!("mode: sit\nkey: {one}\n"),
        )
        .file(
            "/etc/app/public.json",
            0o600,
            format!("{{\"kty\": \"OKP\", \"x\": \"{number}\", \"d\": \"short\"}}"),
        )
        .file(
            "/etc/app/other.json",
            0o600,
            format!("{{\"d\": \"{number}\"}}"),
        );
    assert_eq!(with(&little, rule), ["pass"]);
}

/// More that belongs to one machine: every copy of an image would be the same
/// one to others.
#[test]
fn what_a_machine_is_known_by_is_found_where_programs_keep_it() {
    let rule = "no-secrets-on-disk";
    let uuid = "1b4e28ba-2fa1-11d2-883f-0016d3cca427";
    let card = "SUBSYSTEM==\"net\", ATTR{address}==\"52:54:00:12:34:56\", NAME=\"eth0\"\n";
    let all = [
        ("/etc/hostid", "\u{1}\u{2}\u{3}\u{4}".to_string()),
        (
            "/etc/iscsi/initiatorname.iscsi",
            "## x\nInitiatorName=iqn.1993-08.org:01:ab\n".into(),
        ),
        ("/etc/nvme/hostid", format!("{uuid}\n")),
        (
            "/etc/nvme/hostnqn",
            format!("nqn.2014-08.org.nvmexpress:uuid:{uuid}\n"),
        ),
        (
            "/etc/udev/rules.d/70-persistent-net.rules",
            card.to_string(),
        ),
        ("/etc/urandom.seed", "x".repeat(512)),
        (
            "/var/lib/dhcpcd/duid",
            "00:01:00:01:2a:52:54:00:12:34:56\n".into(),
        ),
        (
            "/etc/dhcpcd.duid",
            "00:01:00:01:2a:52:54:00:12:34:56\n".into(),
        ),
    ];
    for (path, says) in &all {
        let little = good();
        little.file(path, 0o600, says);
        assert_eq!(with(&little, rule), [*path]);
        little.file(path, 0o600, "");
        assert_eq!(with(&little, rule), ["pass"], "{path}");
    }
    // Each machine makes its own from these.
    let little = good();
    little
        .file(
            "/etc/iscsi/initiatorname.iscsi",
            0o600,
            "# InitiatorName=x\nGenerateName=yes\n",
        )
        .file("/etc/nvme/hostnqn", 0o600, "nqn.2014-08.com.example:one\n")
        .file(
            "/etc/udev/rules.d/70-persistent-net.rules",
            0o644,
            format!("# {card}SUBSYSTEM==\"net\", ATTR{{address}}==\"?*\", NAME=\"x\"\n"),
        );
    assert_eq!(with(&little, rule), ["pass"]);
}

/// Programs keep what was typed in directories for it, without a dot in front.
#[test]
fn what_somebody_typed_is_found_where_programs_keep_it_today() {
    let rule = "no-secrets-on-disk";
    let kept = [
        "/home/u/.config/nushell/history.txt",
        "/home/u/.local/share/nano/search_history",
        "/home/u/.local/share/nvim/shada/main.shada",
        "/home/u/.local/share/powershell/PSReadLine/ConsoleHost_history.txt",
        "/home/u/.local/state/bash/history",
        "/home/u/.nano/search_history",
        "/root/.local/state/lesshst",
        "/root/.local/state/nvim/shada/main.shada",
        "/root/.local/state/python_history",
    ];
    let little = good();
    for path in kept {
        little.file(path, 0o600, "mysql -psecret\n");
    }
    // These are something else.
    little
        .file("/home/u/.config/app/history.css", 0o600, "x\n")
        .file("/usr/lib/app/history", 0o644, "x\n")
        .file("/srv/state/lesshst", 0o644, "x\n")
        .file("/usr/share/x/main.shada", 0o644, "x\n")
        .file("/root/.local/state/zsh/history", 0o600, "");
    assert_eq!(with(&little, rule), kept);
}

/// Whoever may start something in `/var` starts a program, script or not. Only
/// scripts are the package managers' own, and only among their lists.
#[test]
fn what_may_be_started_in_var_has_an_origin_too() {
    let rule = "every-file-has-an-origin";
    const SCRIPT: &str = "#!/bin/sh\ntrue\n";
    for path in [
        "/var/ossec/bin/x",
        "/var/qmail/bin/x",
        "/var/www/cgi-bin/x",
        "/var/opt/x/a",
        "/var/cache/x/a",
        // Lists, and not of what is installed.
        "/var/lib/apt/x",
    ] {
        let little = good();
        little.file(path, 0o755, SCRIPT);
        assert_eq!(with(&little, rule), [path]);
        little.file(path, 0o755, linked().bytes());
        assert_eq!(with(&little, rule), [path]);
        // Nobody starts it.
        little.file(path, 0o644, SCRIPT);
        assert_eq!(with(&little, rule), ["pass"], "{path}");
    }
    let little = good();
    little
        .file("/var/lib/dpkg/info/x.postinst", 0o755, SCRIPT)
        .file("/var/lib/pacman/local/x/install", 0o755, SCRIPT);
    assert_eq!(with(&little, rule), ["pass"]);
    // What is in a container, or in another system inside of this one, is not
    // this one's.
    little
        .file(
            "/var/lib/docker/overlay2/x/diff/usr/bin/a",
            0o755,
            linked().bytes(),
        )
        .file("/var/lib/other/usr/bin/a", 0o755, linked().bytes())
        .dir("/var/lib/other/etc", 0o755)
        .file("/var/tmp/a", 0o755, linked().bytes());
    assert_eq!(with(&little, rule), ["pass"]);
    // No package manager keeps programs among them, and nobody has said where
    // one comes from that another service has.
    for path in [
        "/var/lib/dpkg/info/x.preinst",
        "/var/lib/apt/lists/x",
        "/var/lib/snapd/x",
        "/var/lib/libvirt/x",
    ] {
        let little = little.copy();
        little.file(path, 0o755, linked().bytes());
        assert_eq!(with(&little, rule), [path]);
    }
}

/// What the start runs has an origin wherever it lies. What a script only reads
/// in is a setting, and settings are made here.
#[test]
fn a_setting_that_a_start_script_reads_in_needs_no_origin() {
    let rule = "every-file-has-an-origin";
    let little = good();
    little
        .file(
            "/etc/init.d/rcS",
            0o755,
            "#!/bin/sh\n. /etc/x.conf\nsh /etc/y.sh\n/srv/z\n",
        )
        .file("/etc/x.conf", 0o644, "# what is switched on\nENABLED=no\n");
    assert_eq!(with(&little, rule), ["pass"]);
    little
        .file("/etc/y.sh", 0o644, "#!/bin/sh\ntrue\n")
        .file("/srv/z", 0o755, linked().bytes());
    assert_eq!(with(&little, rule), ["/etc/y.sh", "/srv/z"]);
}

/// Files that tools make from others are left out where packages are known. How
/// many, and what is not seen because of that, is said; what the kernel starts
/// no such tool makes, whatever it is called and wherever it lies.
#[test]
fn what_tools_make_from_others_is_left_out_and_counted() {
    let rule = "every-file-has-an-origin";
    let little = good();
    little
        .file(
            "/var/lib/dpkg/status",
            0o644,
            "Package: all\nStatus: install ok installed\nVersion: 1\n",
        )
        .file(
            "/var/lib/dpkg/info/all.list",
            0o644,
            "/bin/busybox\n/lib/libc.so.6\n/lib/ld-linux-x86-64.so.2\n/usr/bin/tool\n\
             /etc/init.d/rcS\n",
        );
    let note = |little: &Little| {
        let rules = little.look(None);
        of(&rules, rule).note.clone().unwrap()
    };
    assert!(!note(&little).contains("Left out"), "{}", note(&little));
    little
        .file("/usr/lib/modules/6.12.1/modules.dep", 0o644, "")
        .file("/usr/share/icons/hicolor/icon-theme.cache", 0o644, "")
        .file("/usr/share/gcc-data/16/info/dir", 0o644, "")
        .file("/usr/share/mime/text/plain.xml", 0o644, "")
        .file("/usr/share/mime/globs2", 0o644, "");
    let says_so = note(&little);
    assert!(says_so.contains("5 files that tools make"), "{says_so}");
    assert!(!says_so.contains("by hand"), "{says_so}");
    let part = Make {
        class: Class::Part,
        ..Make::program(X86_64)
    };
    little
        .file("/boot/grub/i386-pc/normal.mod", 0o644, part.bytes())
        .file("/boot/grub/grub.cfg", 0o644, "x")
        .file("/boot/efi/EFI/BOOT/BOOTX64.EFI", 0o755, "MZ");
    assert_eq!(says(&little, None, rule), ["pass"]);
    let says_so = note(&little);
    for part in [
        "Not looked at: links;",
        "8 files that tools make, 3 in `/boot/efi` and `/boot/grub`",
        "by hand",
        "the start goes by among it",
        "5 files are only registered",
        "whoever can write to the disk",
        // The end of it: a note has room for 400 letters.
        "what is in them was not compared.",
    ] {
        assert!(says_so.contains(part), "{part}: {says_so}");
    }
    for path in [
        "/usr/bin/x-cache",
        "/usr/lib/x.cache",
        "/boot/grub/x",
        "/boot/efi/x",
    ] {
        let little = little.copy();
        // One of its own: a copy of a packaged one could be the firmware's.
        let program = [&linked().bytes()[..], b"its own"].concat();
        little.file(path, 0o755, program);
        assert_eq!(says(&little, None, rule), [path]);
    }
    // In the same place, and none of those.
    for path in ["/usr/share/mime/own", "/usr/share/mime/packages/own.xml"] {
        let little = little.copy();
        little.file(path, 0o644, "");
        assert_eq!(says(&little, None, rule), [path]);
    }
}

/// A script of a package puts files where the firmware looks for them: what is in
/// such a copy is accounted for. A program is one more all the same, and the
/// sentence says what it is a copy of.
#[test]
fn a_copy_of_a_packaged_file_has_its_origin() {
    let rule = "every-file-has-an-origin";
    let little = good();
    let board: Vec<u8> = (0..200_000u32).flat_map(u32::to_le_bytes).collect();
    let mut another = board.clone();
    another[700_000] ^= 1;
    little
        .file(
            "/var/lib/dpkg/status",
            0o644,
            "Package: all\nStatus: install ok installed\nVersion: 1\n",
        )
        .file(
            "/var/lib/dpkg/info/all.list",
            0o644,
            "/bin/busybox\n/lib/libc.so.6\n/lib/ld-linux-x86-64.so.2\n/usr/bin/tool\n\
             /etc/init.d/rcS\n/usr/lib/raspi-firmware/board.dtb\n/usr/share/x/text.theme.in\n",
        )
        .file("/usr/lib/raspi-firmware/board.dtb", 0o644, &board)
        .file("/usr/share/x/text.theme.in", 0o644, "Name=@NAME@\n")
        .file("/usr/share/x/text.theme", 0o644, "Name=x\n")
        .file("/boot/firmware/board.dtb", 0o755, &board)
        .file("/boot/firmware/another-name.dtb", 0o755, &board);
    assert_eq!(says(&little, None, rule), ["pass"]);
    let rules = little.look(None);
    let note = of(&rules, rule).note.clone().unwrap();
    assert!(note.contains("2 copies of packaged files"), "{note}");
    little
        .file("/boot/firmware/changed.dtb", 0o755, &another)
        .file("/boot/firmware/config.txt", 0o755, "x\n");
    assert_eq!(
        says(&little, None, rule),
        ["/boot/firmware/changed.dtb", "/boot/firmware/config.txt"]
    );
    let little = little.copy();
    little
        .remove("/boot/firmware")
        .file("/usr/local/bin/tool", 0o755, linked().bytes());
    assert_eq!(says(&little, None, rule), ["/usr/local/bin/tool"]);
    let rules = little.look(None);
    let why = &of(&rules, rule).findings[0].why;
    assert!(why.ends_with("It is a copy of `/usr/bin/tool`."), "{why}");
}

/// What some programs keep for themselves is made by them, where they are there,
/// and by the names they give it.
#[test]
fn what_a_program_that_is_there_makes_needs_no_package() {
    let rule = "every-file-has-an-origin";
    // Where, what makes it, whether that makes programs, and what lies beside it
    // and is not its own.
    let all = [
        (
            "/etc/console-setup/cached_setup_font.sh",
            "/usr/bin/setupcon",
            true,
            "/etc/console-setup/other.sh",
        ),
        (
            "/usr/lib/fontconfig/cache/0123-le64.cache-9x",
            "/usr/bin/fc-cache",
            false,
            "/usr/lib/fontconfig/cache/other",
        ),
        (
            "/usr/lib/sysimage/libdnf5/comps_groups/core.xml",
            "/usr/bin/dnf5",
            false,
            "/usr/lib/sysimage/libdnf5/other",
        ),
        (
            "/lib/modules/6.12.1/initramfs-suffix",
            "/sbin/mkinitfs",
            false,
            "/lib/modules/6.12.1/other",
        ),
        (
            "/boot/vmlinuz-0-rescue-0123",
            "/usr/bin/dracut",
            true,
            "/boot/other",
        ),
    ];
    for (path, program, makes_programs, beside) in all {
        let little = good();
        little
            .file(
                "/var/lib/dpkg/status",
                0o644,
                "Package: all\nStatus: install ok installed\nVersion: 1\n",
            )
            .file(
                "/var/lib/dpkg/info/all.list",
                0o644,
                format!(
                    "/bin/busybox\n/lib/libc.so.6\n/lib/ld-linux-x86-64.so.2\n/usr/bin/tool\n\
                     /etc/init.d/rcS\n{program}\n"
                ),
            )
            .file(path, 0o755, "#!/bin/sh\n");
        assert_eq!(says(&little, None, rule), [path]);
        little.file(program, 0o755, linked().bytes());
        let one = if makes_programs { "pass" } else { path };
        assert_eq!(says(&little, None, rule), [one], "{path}");
        little.file(path, 0o644, "x\n");
        let is_a_setting = path.starts_with("/etc");
        assert_eq!(says(&little, None, rule), ["pass"], "{path}");
        little.file(beside, 0o755, "#!/bin/sh\n");
        assert_eq!(says(&little, None, rule), [beside], "{path}");
        little.file(beside, 0o644, "x\n");
        let one = if is_a_setting { "pass" } else { beside };
        assert_eq!(says(&little, None, rule), [one], "{path}");
    }
}

/// A system on which one package has these files besides those of [`good`].
fn with_a_package(files: &str) -> Little {
    let little = good();
    let list = format!(
        "/bin/busybox\n/lib/libc.so.6\n/lib/ld-linux-x86-64.so.2\n/usr/bin/tool\n\
         /etc/init.d/rcS\n{files}"
    );
    little
        .file(
            "/var/lib/dpkg/status",
            0o644,
            "Package: all\nStatus: install ok installed\nVersion: 1\n",
        )
        .file("/var/lib/dpkg/info/all.list", 0o644, list);
    little
}

const ORIGIN: &str = "every-file-has-an-origin";

/// `dkms` keeps one of each module that it has built, and in which directory of
/// the kernel it puts another one goes by the distribution. One that it does not
/// know is somebody's, wherever that lies.
#[test]
fn a_module_is_of_dkms_when_that_has_it() {
    const KERNEL: &str = "/usr/lib/modules/6.12.1";
    let kept = |module: &str| format!("wifi/1.2/6.12.1/x86_64/module/{module}");
    for place in ["extra", "updates", "updates/dkms", "kernel/net"] {
        let path = format!("{KERNEL}/{place}/wifi.ko.zst");
        let little = with_a_package("");
        little.file(&path, 0o644, "x");
        assert_eq!(says(&little, None, ORIGIN), [&path[..]]);
        let of_dkms = format!("/var/lib/dkms/{}", kept("wifi.ko.xz"));
        little.file(&of_dkms, 0o644, "x");
        assert_eq!(says(&little, None, ORIGIN), ["pass"], "{place}");
        let another = format!("{KERNEL}/{place}/wifi-more.ko");
        little.file(&another, 0o644, "x");
        assert_eq!(says(&little, None, ORIGIN), [&another[..]]);
        // Built for this kernel, and not for that one.
        little
            .remove(&another)
            .file("/usr/lib/modules/6.12.2/extra/wifi.ko", 0o644, "x");
        assert_eq!(
            says(&little, None, ORIGIN),
            ["/usr/lib/modules/6.12.2/extra/wifi.ko"]
        );
    }
    let little = with_a_package("");
    little
        .file(
            "/etc/dkms/framework.conf",
            0o644,
            "# x\ndkms_tree=\"/srv/dkms\"\n",
        )
        .file(&format!("/srv/dkms/{}", kept("wifi.ko")), 0o644, "x")
        .file(&format!("{KERNEL}/extra/wifi.ko"), 0o644, "x");
    assert_eq!(says(&little, None, ORIGIN), ["pass"]);
}

/// Many files are compiled from others when a package is installed: each has the
/// name of its source and one more letter, or lies in a directory for these.
#[test]
fn what_is_compiled_from_a_packaged_file_has_its_origin() {
    for (source, compiled, stray) in [
        (
            "/usr/lib/python2.7/ast.py",
            "/usr/lib/python2.7/ast.pyc",
            "ast2.pyc",
        ),
        (
            "/usr/lib/python2.7/ast.py",
            "/usr/lib/python2.7/ast.pyo",
            "ast.pyx",
        ),
        (
            "/usr/share/emacs/site-lisp/s.el",
            "/usr/share/emacs/site-lisp/s.elc",
            "t.elc",
        ),
        (
            "/usr/share/lua/5.4/x.lua",
            "/usr/share/lua/5.4/x.luac",
            "y.luac",
        ),
    ] {
        let little = with_a_package(&format!("{source}\n"));
        little.file(source, 0o644, "x").file(compiled, 0o644, "y");
        assert_eq!(says(&little, None, ORIGIN), ["pass"], "{compiled}");
        let stray = format!("{}/{stray}", compiled.rsplit_once('/').unwrap().0);
        little.file(&stray, 0o644, "y");
        assert_eq!(says(&little, None, ORIGIN), [&stray[..]]);
    }
    // The source is there by a link, which no package has.
    let little = with_a_package("/usr/share/el-src/s.el\n");
    little
        .file("/usr/share/el-src/s.el", 0o644, "x")
        .link("/usr/share/el/s.el", "../el-src/s.el")
        .file("/usr/share/el/s.elc", 0o644, "y");
    assert_eq!(says(&little, None, ORIGIN), ["pass"]);
}

/// What a script of a package makes is in no list, and the script that takes the
/// package away names it.
#[test]
fn what_a_script_of_a_package_names_is_made_by_it() {
    let script = "#!/bin/sh\nset -e\n# not /usr/share/x/said.idx\n\
                  if [ \"$1\" = remove ]; then\n\trm -f \"/usr/lib/$ARCH/player/plugins.idx\"\n\
                  \tINDEX=/usr/share/x/all.idx; rm -f $INDEX\nfi\n";
    let with = |path: &str| {
        let little = with_a_package("/usr/share/x/one\n");
        little
            .file("/usr/share/x/one", 0o644, "x")
            .file("/var/lib/dpkg/info/all.prerm", 0o755, script)
            .file(path, 0o644, "y");
        little
    };
    for path in [
        "/usr/lib/x86_64-linux-gnu/player/plugins.idx",
        "/usr/share/x/all.idx",
    ] {
        assert_eq!(says(&with(path), None, ORIGIN), ["pass"], "{path}");
        // It makes no programs.
        let little = with(path);
        little.file(path, 0o755, linked().bytes());
        assert_eq!(says(&little, None, ORIGIN), [path]);
    }
    for path in [
        "/usr/share/x/said.idx",
        "/usr/share/y/all.idx",
        "/usr/share/x/two",
    ] {
        assert_eq!(says(&with(path), None, ORIGIN), [path]);
    }
}

/// A package can move a file of another one aside, and so can whoever keeps the
/// machine: what he puts there is his, and what was there is the package's still.
#[test]
fn what_is_in_the_place_of_a_file_that_was_moved_is_whose_who_moved_it() {
    const PLACE: &str = "/usr/sbin/notify";
    const MOVED: &str = "/usr/sbin/notify.orig";
    for (by, wanted) in [(":", PLACE), ("another", "pass"), ("gone", PLACE)] {
        let little = with_a_package(&format!("{PLACE}\n"));
        little
            .file(
                "/var/lib/dpkg/status",
                0o644,
                "Package: all\nStatus: install ok installed\nVersion: 1\n\n\
                 Package: another\nStatus: install ok installed\nVersion: 1\n",
            )
            .file(
                "/var/lib/dpkg/info/another.list",
                0o644,
                format!("{PLACE}\n"),
            )
            .file(
                "/var/lib/dpkg/diversions",
                0o644,
                format!("{PLACE}\n{MOVED}\n{by}\n"),
            )
            .file(PLACE, 0o755, "#!/bin/sh\ntrue\n")
            .file(MOVED, 0o755, linked().bytes());
        if by != "another" {
            little.remove("/var/lib/dpkg/info/another.list");
        }
        assert_eq!(says(&little, None, ORIGIN), [wanted], "{by}");
    }
}

/// An interpreter reads whatever it is given: that has no mark, and need not
/// begin like a script. It runs all the same, wherever it is and whoever starts
/// it. What a script reads in is a setting.
#[test]
fn what_an_interpreter_is_given_at_boot_needs_an_origin() {
    for (line, path, wanted) in [
        (
            "/usr/bin/perl /var/lib/job/run.pl",
            "/var/lib/job/run.pl",
            true,
        ),
        ("/bin/sh -e /etc/job/run", "/etc/job/run", true),
        (
            "/usr/bin/node --title=x /srv/job/run.js",
            "/srv/job/run.js",
            true,
        ),
        ("/bin/sh -c 'echo /etc/job/run'", "/etc/job/run", false),
        (". /etc/job/run", "/etc/job/run", false),
        (
            "/usr/bin/perl -e 1 /var/lib/job/run.pl",
            "/var/lib/job/run.pl",
            false,
        ),
    ] {
        let little = with_a_package("/usr/bin/perl\n/usr/bin/node\n");
        little
            .file("/usr/bin/perl", 0o755, linked().bytes())
            .file("/usr/bin/node", 0o755, linked().bytes())
            .file("/etc/init.d/rcS", 0o755, format!("#!/bin/sh\n{line}\n"))
            .file(path, 0o644, "a = 1\n");
        let wanted = if wanted { path } else { "pass" };
        assert_eq!(says(&little, None, ORIGIN), [wanted], "{line}");
    }
}

/// Each boot loader has its menu somewhere else, and some have a directory of
/// their own. What was read as a menu is one; what lies beside it is asked.
#[test]
fn a_menu_of_any_boot_loader_is_its_own() {
    let menu = "default a\nlabel a\n linux /boot/vmlinuz\n append root=/dev/sda1 ro\n";
    for (path, its_own, beside) in [
        (
            "/boot/extlinux/extlinux.conf",
            "/boot/extlinux/menu.c32",
            "/boot/more.cfg",
        ),
        (
            "/boot/extlinux.conf",
            "/boot/ldlinux.sys",
            "/boot/ldlinux.txt",
        ),
        (
            "/boot/syslinux/syslinux.cfg",
            "/boot/syslinux/syslinux.cfg",
            "/boot/syslinux.old",
        ),
    ] {
        let little = with_a_package("");
        little.file(path, 0o644, menu).file(its_own, 0o644, menu);
        assert_eq!(says(&little, None, ORIGIN), ["pass"], "{path}");
        little.file(beside, 0o644, "x");
        assert_eq!(says(&little, None, ORIGIN), [beside]);
    }
    // What was made for U-Boot has a head that says so, and an initial memory disk
    // a name, wherever its kernel is.
    let head = [crate::facts::kernel::UBOOT, &[0; 80]].concat();
    for (path, says_so) in [
        ("/boot/start.scr", &head[..]),
        ("/boot/uInitramfs-6.6", b"x"),
        ("/usr/lib/modules/6.12.1/initrd", b"x"),
    ] {
        let little = with_a_package("");
        little.file(path, 0o644, says_so);
        assert_eq!(says(&little, None, ORIGIN), ["pass"], "{path}");
        let other = format!("{}/start", path.rsplit_once('/').unwrap().0);
        little.file(&other, 0o644, "x");
        assert_eq!(says(&little, None, ORIGIN), [&other[..]]);
    }
}

/// Whoever keeps whole systems writes something down about each: that lies beside
/// it. Where there is something else, too, each file is asked.
#[test]
fn what_describes_a_system_inside_of_this_one_is_not_asked() {
    let little = with_a_package("");
    little
        .file("/.states/7/tree/usr/bin/x", 0o755, "x")
        .file("/.states/7/tree/etc/passwd", 0o644, "x")
        .file("/.states/7/about.xml", 0o644, "<x/>\n");
    assert_eq!(says(&little, None, ORIGIN), ["pass"]);
    little.dir("/.states/7/more", 0o755);
    assert_eq!(says(&little, None, ORIGIN), ["/.states/7/about.xml"]);
}

/// Two managers can have been at work here. That one's database is not read says
/// nothing of the files that the other one accounts for.
#[test]
fn a_database_that_is_not_read_hides_only_what_nobody_else_has() {
    let little = with_a_package("");
    little.file("/var/lib/rpm/Packages", 0o644, "an older form");
    assert_eq!(says(&little, None, ORIGIN), ["pass"]);
    little.file("/usr/share/x/one", 0o644, "x");
    assert_eq!(says(&little, None, ORIGIN), ["not_answered"]);
    let why = "a package brought `/usr/share/x/one` cannot be said";
    assert!(note(&little, ORIGIN).contains(why));
}

/// Whether a program of a package made a file that it names, or only reads it,
/// nobody can say. So that is said, and weighs less. That a directory is called
/// like a program says nothing yet: `python3` makes no module.
#[test]
fn a_file_that_a_program_may_have_made_weighs_little() {
    let program = [&linked().bytes()[..], b"\0/usr/share/composer/state.json"].concat();
    let little = with_a_package("/usr/bin/composer\n/usr/share/composer\n/usr/share/composer/a\n");
    little
        .file("/usr/bin/composer", 0o755, program)
        .file("/usr/share/composer/a", 0o644, "x")
        .file("/usr/share/composer/state.json", 0o644, "{}")
        .file("/usr/share/composer/more.json", 0o644, "{}")
        .file("/usr/share/other/state.json", 0o644, "{}");
    let found = told(&little, ORIGIN);
    let one = |path: &str| found.iter().find(|one| one.0 == path).unwrap();
    let (_, weight, why) = one("/usr/share/composer/state.json");
    assert_eq!(*weight, Some(Severity::Low), "{found:?}");
    assert!(why.contains("`composer`, a program of a package, names this file itself"));
    for path in [
        "/usr/share/composer/more.json",
        "/usr/share/other/state.json",
    ] {
        let (_, weight, why) = one(path);
        assert_eq!(*weight, None, "{found:?}");
        assert!(!why.contains("composer`"), "{why}");
    }
}

/// What a tool writes down about the image it put together, whatever it is
/// called. It makes no programs.
#[test]
fn what_a_tool_writes_down_about_the_image_needs_no_package() {
    let rule = ORIGIN;
    let with = |files: &str, place: &str| {
        let little = with_a_package(files);
        little.file(&format!("/usr/lib/sysimage/{place}/past.db"), 0o644, "x");
        little
    };
    assert_eq!(
        says(&with("", "any-tool"), None, rule),
        ["/usr/lib/sysimage/any-tool/past.db"]
    );
    // A directory can be called after its tool and what is in it.
    let little = with("/usr/bin/any-tool\n", "any-tool-of-the-start");
    little.file("/usr/bin/any-tool", 0o755, linked().bytes());
    assert_eq!(says(&little, None, rule), ["pass"]);
    let little = with("/usr/bin/any-tool\n", "any-tool");
    little.file("/usr/bin/any-tool", 0o755, linked().bytes());
    assert_eq!(says(&little, None, rule), ["pass"]);
    little.file("/usr/lib/sysimage/any-tool/x", 0o755, linked().bytes());
    assert_eq!(says(&little, None, rule), ["/usr/lib/sysimage/any-tool/x"]);
}

/// What stands in the first line of a script that root runs is run by root too,
/// wherever it is.
#[test]
fn the_program_that_reads_a_script_of_roots_is_started_by_root() {
    let rule = "system-files-owned-by-root";
    const OWN: &str = "/srv/own/sh";
    for (first, wanted) in [
        ("#!/srv/own/sh -e", OWN),
        ("#! /srv/link", OWN),
        ("#!/usr/bin/env -S /srv/own/sh -e", OWN),
        ("#!/bin/sh", "pass"),
    ] {
        let little = good();
        little
            .file(OWN, 0o755, linked().bytes())
            .owner(OWN, 990, 0)
            .link("/srv/link", "own/sh")
            .file("/usr/bin/env", 0o755, linked().bytes())
            .file("/etc/init.d/rcS", 0o755, "#!/bin/sh\n/usr/local/bin/x\n")
            .file("/usr/local/bin/x", 0o755, format!("{first}\ntrue\n"));
        assert_eq!(with(&little, rule), [wanted], "{first}");
    }
    // One script can be read by another one.
    let little = good();
    little
        .file(OWN, 0o755, linked().bytes())
        .owner(OWN, 990, 0)
        .file("/usr/local/bin/y", 0o755, "#!/srv/own/sh\n")
        .file("/usr/local/bin/x", 0o755, "#!/usr/local/bin/y\n")
        .file("/etc/init.d/rcS", 0o755, "#!/bin/sh\n/usr/local/bin/x\n");
    assert_eq!(with(&little, rule), [OWN]);
}

/// A service can have a `PATH` of its own, and `env` looks there for what reads
/// its script.
#[test]
fn the_path_of_a_service_of_roots_leads_to_what_root_starts() {
    let rule = "system-files-owned-by-root";
    const OWN: &str = "/srv/x/python3";
    for (setting, first, wanted) in [
        (
            "Environment=PATH=/srv/x:/usr/bin",
            "#!/usr/bin/env python3",
            OWN,
        ),
        (
            "Environment=\"A=1 2\" \"PATH=/srv/x:/usr/bin\"",
            "#!/usr/bin/env python3",
            OWN,
        ),
        (
            "Environment=PATH=/srv/x\nUser=www",
            "#!/usr/bin/env python3",
            "pass",
        ),
        // The first one that is there is taken.
        (
            "Environment=PATH=/usr/bin:/srv/x",
            "#!/usr/bin/env python3",
            "pass",
        ),
        (
            "Environment=PATH=/srv/x:/usr/bin",
            "#!/usr/bin/python3",
            "pass",
        ),
        ("Environment=A=/srv/x", "#!/usr/bin/env python3", "pass"),
    ] {
        let little = super::startup::with_systemd();
        for path in [OWN, "/usr/bin/env", "/usr/bin/python3"] {
            little.file(path, 0o755, linked().bytes());
        }
        let unit = format!("[Service]\n{setting}\nExecStart=/usr/local/bin/x\n");
        let link = "/etc/systemd/system/multi-user.target.wants/x.service";
        little
            .owner(OWN, 990, 0)
            .file("/usr/local/bin/x", 0o755, format!("{first}\nprint()\n"))
            .file("/etc/systemd/system/x.service", 0o644, unit)
            .link(link, "../x.service");
        assert_eq!(with(&little, rule), [wanted], "{setting}, {first}");
    }
}

/// An image for many machines has what makes one of them out of it: the first
/// start takes away what every copy has, and makes it anew.
#[test]
fn what_the_first_start_takes_away_is_only_there_until_then() {
    let rule = "no-secrets-on-disk";
    let key = format!(
        "-----BEGIN {} KEY-----\nMC4CAQAwBQYDK2VwBCIEIEFsbExldHRlcnNBcmVNYWRlVXBIZXJlRm9yQVRlc3Qh\n-----END\n",
        "PRIVATE"
    );
    let system = |lines: &str| {
        let little = super::startup::a_service_with("", lines);
        little
            .file("/etc/ssh/ssh_host_ed25519_key", 0o600, &key)
            .file(
                "/etc/machine-id",
                0o444,
                "0123456789abcdef0123456789abcdef\n",
            );
        little
    };
    let told = |little: &Little| -> Vec<(String, bool, bool)> {
        let rules = little.look(None);
        let findings = of(&rules, rule).findings.iter();
        let one = |one: &crate::report::Finding| {
            let is_told = one
                .why
                .contains("When the system starts, `/usr/bin/own` takes it away");
            let is_sure = one.severity == Some(crate::catalogue::Severity::Low);
            (one.what.clone(), is_told, is_sure)
        };
        findings.map(one).collect()
    };
    let both = |number: (bool, bool), key: (bool, bool)| {
        vec![
            ("/etc/machine-id".to_string(), number.0, number.1),
            ("/etc/ssh/ssh_host_ed25519_key".to_string(), key.0, key.1),
        ]
    };
    for (lines, number, key) in [
        ("true", (false, false), (false, false)),
        (
            "rm -f /etc/ssh/ssh_host_* /etc/machine-id",
            (true, true),
            (true, true),
        ),
        (
            "cd /etc/ssh && rm ssh_host_*\n: > /etc/machine-id",
            (true, true),
            (true, true),
        ),
        ("rm -rf /etc/ssh", (false, false), (true, true)),
        ("rm /etc/ssh", (false, false), (false, false)),
        (
            "[ -e /run/x ] && rm -v /etc/machine-id",
            (true, false),
            (false, false),
        ),
        (
            "[ -e /run/x ] && rm -v /etc/machine-id\nrm /etc/machine-id",
            (true, true),
            (false, false),
        ),
        (
            "echo x >> /etc/machine-id\nrm -f /etc/ssh/$(cat /run/x)",
            (false, false),
            (false, false),
        ),
    ] {
        let mut found = told(&system(lines));
        found.sort();
        assert_eq!(found, both(number, key), "{lines}");
    }
}

/// Everybody may change a file and a directory in `/mnt`, and one there belongs to
/// nobody: what the three rules about that say of it, on a system whose inittab
/// names a start script of its own with these lines. `partitions` is what is known
/// of its disk.
fn told_of_mnt(lines: &str, partitions: &[Partition]) -> Vec<String> {
    let little = good();
    little.tools();
    little
        .file("/etc/inittab", 0o644, "::sysinit:/usr/lib/box/begin\n")
        .file("/usr/lib/box/begin", 0o755, format!("#!/bin/sh\n{lines}\n"))
        .file("/mnt/open", 0o666, "x")
        .dir("/mnt/all", 0o777)
        .file("/mnt/left", 0o644, "x")
        .owner("/mnt/left", 4321, 4321);
    let rules = little.look_with(None, partitions, &[]);
    let about = [
        "no-file-anyone-can-change",
        "shared-directories-safe",
        "every-owner-exists",
    ];
    let found = about.iter().flat_map(|id| &of(&rules, id).findings);
    let found = found.filter(|one| one.what.starts_with("/mnt/"));
    found.map(|one| one.what.clone()).collect()
}

const IN_MNT: [&str; 3] = ["/mnt/open", "/mnt/all", "/mnt/left"];

/// A partition with a FAT, and the one with the system; the first one was put at
/// this place for the look.
fn with_a_fat(at: Option<&str>) -> [Partition; 2] {
    let part = |number, kind: &str, at: Option<&str>| Partition {
        number,
        bytes: 1 << 20,
        filesystem: Some(kind.to_string()),
        label: None,
        mounted_at: at.map(str::to_string),
    };
    [part(1, "vfat", at), part(2, "ext4", Some("/"))]
}

/// What a script mounts for a moment and takes away again is not there when the
/// system runs: the files of the disk in that place have the rights that the
/// disk gives them, and not those of a FAT that was there before.
#[test]
fn a_fat_that_is_taken_away_again_gives_no_file_its_rights() {
    for lines in [
        // Which one it is stands on no disk.
        "for u in /sys/class/block/*/uevent; do\n\tgrep -q '^PARTNAME=EFI' \"$u\" || continue\n\t\
         d=${u%/uevent}; d=/dev/${d##*/}\n\t\
         if mount -t vfat -o ro \"$d\" /mnt 2>/dev/null; then\n\t\t\
         [ -f /mnt/RESET ] && touch /srv/reset\n\t\tumount /mnt\n\tfi\n\tbreak\ndone",
        "mount -t vfat \"/dev/$(cat /run/disk)\" /mnt && { cp /mnt/x /run/x; umount /mnt; }",
        "mount -t vfat $dev /mnt || exit 0\ncp /mnt/x /run/x\numount -l /mnt",
        // By what is mounted there, and not by where.
        "dev=/dev/$(cat /run/disk)\nmount -t vfat $dev /mnt\numount \"$dev\"",
        "mount -t vfat /dev/sda1 /mnt\nbusybox umount -f /mnt/",
        "look() {\n\tmount -t vfat \"$1\" /mnt || return\n\tcp /mnt/x /run/x\n\tumount /mnt\n}\n\
         for d in /dev/sd?1; do look $d; done",
        "mount -t vfat /dev/sda1 /mnt\nmountpoint -q /mnt && umount /mnt",
        "if [ -e /run/look ]; then\n\tmount -t vfat /dev/sda1 /mnt\n\tumount /mnt\nfi",
        // It has not stayed there, but is somewhere else now.
        "mkdir -p /run/x\nmount -t vfat /dev/sda1 /mnt\nmount --move /mnt /run/x",
        // The same once more, and the last time it goes, too.
        "mount -t vfat /dev/sda1 /mnt\numount /mnt\nmount -t vfat /dev/sda1 /mnt\numount /mnt",
    ] {
        for partitions in [&[][..], &with_a_fat(None)] {
            assert_eq!(told_of_mnt(lines, partitions), IN_MNT, "{lines}");
        }
    }
}

/// The rights of a FAT count for what was looked at there, and that is another
/// thing where the partition could not be put in its place.
#[test]
fn a_fat_that_was_not_looked_at_gives_no_file_its_rights() {
    for lines in [
        "mount -t vfat \"/dev/$(cat /run/disk)\" /mnt",
        "mount -t vfat UUID=ABCD-1234 /mnt",
        "mount -t vfat -o loop /srv/image /mnt",
    ] {
        assert_eq!(told_of_mnt(lines, &with_a_fat(None)), IN_MNT, "{lines}");
        // It is at another place.
        let elsewhere = with_a_fat(Some("/boot"));
        assert_eq!(told_of_mnt(lines, &elsewhere), IN_MNT, "{lines}");
        // That is what was looked at, or nobody says what was.
        let there = with_a_fat(Some("/mnt"));
        assert_eq!(told_of_mnt(lines, &there), [""; 0], "{lines}");
        assert_eq!(told_of_mnt(lines, &[]), [""; 0], "{lines}");
    }
    // What is taken away only where something is so may still be there, and so may
    // what comes back once more.
    for lines in [
        "mount -t vfat /dev/sda1 /mnt\n[ -e /mnt/keep ] || umount /mnt",
        "mount -t vfat /dev/sda1 /mnt\numount /mnt\nmount -t vfat /dev/sda1 /mnt",
        "mount -t vfat /dev/sda1 /mnt\numount /srv",
        "mount -t vfat /dev/sda1 /mnt\nif mount /dev/sdb1 /srv; then umount /mnt; fi",
        "case $(cat /run/do) in a) mount -t vfat /dev/sda1 /mnt;; b) umount /mnt;; esac",
        "stop() { umount /mnt; }\nmount -t vfat /dev/sda1 /mnt",
        "mount -t vfat /dev/sda1 /mnt\nmount -t vfat /dev/sdb1 /mnt\numount /mnt",
    ] {
        let there = with_a_fat(Some("/mnt"));
        assert_eq!(told_of_mnt(lines, &there), [""; 0], "{lines}");
    }
}

/// Why this file has a finding, when it has one.
fn why_of(little: &Little, rule: &str, what: &str) -> Option<String> {
    let rules = little.look(None);
    let mut findings = of(&rules, rule).findings.iter();
    let one = findings.find(|one| one.what == what);
    one.map(|one| one.why.clone())
}

/// A package knows a file by one name, and a script of its own gave it another
/// one: it is the same file.
#[test]
fn another_name_of_a_packaged_file_has_its_origin() {
    const NAME: &str = "/usr/lib/cups/backend/usb";
    const OF: &str = "/usr/lib/cups/backend-available/usb";
    let little = with_a_package(&format!("{OF}\n"));
    little.file(OF, 0o755, linked().bytes()).also(NAME, OF);
    assert_eq!(says(&little, None, ORIGIN), ["pass"]);
    // Nobody has either of these.
    let little = with_a_package("");
    little.file(OF, 0o755, linked().bytes()).also(NAME, OF);
    assert_eq!(says(&little, None, ORIGIN), ["/usr/lib/cups/"]);
    // One with the same in it is another file.
    let little = with_a_package(&format!("{OF}\n"));
    little
        .file(OF, 0o755, linked().bytes())
        .file(NAME, 0o755, linked().bytes());
    let why = why_of(&little, ORIGIN, NAME).unwrap();
    assert!(why.ends_with(&format!("It is a copy of `{OF}`.")), "{why}");
}

/// What `git` keeps of a repository is one thing, and says from where it is. That
/// some of it are copies of what the package of `git` brings changes nothing.
#[test]
fn a_repository_is_one_finding_and_says_from_where_it_is() {
    const PLACE: &str = "/usr/lib/firmware/updates";
    let little = with_a_package(
        "/usr/lib/firmware/one.bin\n/usr/share/git-core/templates/hooks/a.sample\n\
         /usr/share/git-core/templates/description\n",
    );
    little
        .file("/usr/lib/firmware/one.bin", 0o644, "one")
        .file(
            "/usr/share/git-core/templates/hooks/a.sample",
            0o755,
            "#!/bin/sh\ntrue a\n",
        )
        .file(
            "/usr/share/git-core/templates/description",
            0o644,
            "Unnamed\n",
        )
        .file(&format!("{PLACE}/two.bin"), 0o644, "two")
        .file(&format!("{PLACE}/.git/description"), 0o644, "Unnamed\n")
        .file(&format!("{PLACE}/.git/HEAD"), 0o644, "ref: refs/heads/x\n")
        .file(
            &format!("{PLACE}/.git/hooks/a.sample"),
            0o755,
            "#!/bin/sh\ntrue a\n",
        )
        .file(
            &format!("{PLACE}/.git/config"),
            0o644,
            "[core]\n\tbare = false\n[remote \"origin\"]\n\turl = https://example.org/fw.git\n",
        );
    assert_eq!(says(&little, None, ORIGIN), [format!("{PLACE}/")]);
    let why = why_of(&little, ORIGIN, &format!("{PLACE}/")).unwrap();
    for says in [
        "any of the 4 files below it: `two.bin`, ",
        "1 more there is a copy of packaged files.",
        "1 of them is a copy of programs of packages, as `.git/hooks/a.sample` is of \
         `/usr/share/git-core/templates/hooks/a.sample`.",
        "They are what `git` got from `https://example.org/fw.git`, by what \
         `/usr/lib/firmware/updates/.git/config` says.",
    ] {
        assert!(why.contains(says), "{why}");
    }
    // Among files that a package has only its own directory is one.
    let little = little.copy();
    little.file(
        "/var/lib/dpkg/info/all.list",
        0o644,
        format!(
            "/bin/busybox\n/lib/libc.so.6\n/lib/ld-linux-x86-64.so.2\n/usr/bin/tool\n\
             /etc/init.d/rcS\n/usr/lib/firmware/one.bin\n{PLACE}/two.bin\n\
             /usr/share/git-core/templates/hooks/a.sample\n\
             /usr/share/git-core/templates/description\n"
        ),
    );
    let own = format!("{PLACE}/.git/");
    assert_eq!(says(&little, None, ORIGIN), [&own[..]]);
    let why = why_of(&little, ORIGIN, &own).unwrap();
    assert!(
        why.contains("`git` got from `https://example.org/fw.git`"),
        "{why}"
    );
}

/// What a script of a package makes is in no list. Where it names a program, or
/// goes to a directory and makes something there, the sentence says which package
/// that is: somebody has to account for it all the same.
#[test]
fn a_script_of_a_package_that_may_have_made_it_is_named() {
    let script = "#!/bin/sh\ncd /usr/src/all-headers-1\nmake scripts\n\
                  echo '#!/bin/sh' > /usr/share/setup.sh; mkdir -p /usr/local/bin\n";
    let with = |more: &str| {
        let little = with_a_package("/usr/src/all-headers-1/Makefile\n/usr/share/x/one\n");
        little
            .file("/usr/src/all-headers-1/Makefile", 0o644, "x")
            .file("/usr/share/x/one", 0o644, "x")
            .file("/var/lib/dpkg/info/all:arm64.postinst", 0o755, script)
            .file("/usr/src/all-headers-1/include/config/RELR", 0o644, "")
            .file("/usr/share/setup.sh", 0o755, "#!/bin/sh\n")
            .file("/usr/share/other.sh", 0o755, "#!/bin/sh\n")
            .file("/usr/local/bin/two", 0o755, linked().bytes())
            .file("/usr/local/bin/three", 0o755, linked().bytes());
        if !more.is_empty() {
            little.file("/var/lib/dpkg/info/more.postinst", 0o755, more);
        }
        little
    };
    let little = with("");
    for (what, named) in [
        (
            "/usr/src/all-headers-1/include/config/RELR",
            "`/usr/src/all-headers-1`",
        ),
        ("/usr/share/setup.sh", "this"),
    ] {
        let why = why_of(&little, ORIGIN, what).unwrap();
        let says = format!("A script of the package `all` names {named}: that may have made it.");
        assert!(why.ends_with(&says), "{what}: {why}");
    }
    // Nobody names this one, and a directory for all is no sign.
    for what in ["/usr/share/other.sh", "/usr/local/bin/"] {
        let why = why_of(&little, ORIGIN, what).unwrap();
        assert!(!why.contains("may have made it"), "{what}: {why}");
    }
    // Which one of two, nobody knows.
    let little = with("#!/bin/sh\nrm -f /usr/share/setup.sh\n");
    let why = why_of(&little, ORIGIN, "/usr/share/setup.sh").unwrap();
    assert!(!why.contains("may have made it"), "{why}");
}

/// A library brings keys to try itself out with: by the name of the place. What
/// Python made of such a file is the same key once more. Where somebody else put
/// one, the name says nothing.
#[test]
fn a_packaged_key_for_tests_weighs_little_and_counts_once() {
    let rule = "no-secrets-on-disk";
    let key = format!(
        "-----BEGIN {} KEY-----\nMC4CAQAwBQYDK2VwBCIEIEFsbExldHRlcnNBcmVNYWRlVXBIZXJlRm9yQVRlc3Qh\n-----END\n",
        "PRIVATE"
    );
    const BELOW: &str = "/usr/lib/python3/dist-packages/x/SelfTest";
    let little = with_a_package(&format!("{BELOW}/a.py\n/usr/lib/python3/b.py\n"));
    little
        .file(&format!("{BELOW}/a.py"), 0o644, &key)
        .file(
            &format!("{BELOW}/__pycache__/a.cpython-313.pyc"),
            0o644,
            &key,
        )
        .file("/usr/lib/python3/b.py", 0o644, &key)
        .file("/srv/tests/c.pem", 0o644, &key);
    let rules = little.look(None);
    let found = &of(&rules, rule).findings;
    let all: Vec<(&str, bool)> = found
        .iter()
        .map(|one| (&one.what[..], one.severity == Some(Severity::Low)))
        .collect();
    let first = format!("{BELOW}/a.py");
    assert_eq!(
        all,
        [
            ("/srv/tests/c.pem", false),
            ("/usr/lib/python3/b.py", false),
            (&first[..], true),
        ]
    );
    assert!(
        found[2].why.contains("one to try something out with")
            && found[2].why.ends_with(&format!(
                "So has what was made of it: `{BELOW}/__pycache__/a.cpython-313.pyc`."
            )),
        "{}",
        found[2].why
    );
}
