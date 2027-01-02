//! Who examines the examiner: rules that are broken on purpose, one link at a
//! time, systems on which they are known to be wrong, and the short second look
//! held against the whole one.

use std::time::Instant;

use super::fixtures::{not_noticed, systems};
use super::*;
use crate::elf::make::Make;
use crate::elf::{AARCH64, X86_64};
use crate::little::{Damage, Fault, Little};
use crate::look::{look_at, Draw as Named, StartSoFar};
use crate::rules::tests::{declared, good, library, linked, of, server, LOADER};
use crate::system::SystemDeclaration;

impl Fresh for Little {
    fn tree(&self) -> &Tree {
        &self.tree
    }
}

pub(super) fn named(number: &str) -> Named {
    Named {
        program: "a program".to_string(),
        number: number.to_string(),
    }
}

pub(super) fn look_of<'a>(
    root: &'a std::path::Path,
    system: Option<&'a SystemDeclaration>,
) -> Look<'a> {
    Look {
        root,
        system,
        partitions: &[],
        partition_ids: &[],
        beside: &[],
    }
}

/// Look at it and examine the rules.
fn examined(little: &Little, system: Option<&SystemDeclaration>) -> (Seen, Drawn) {
    let root = little.path("/");
    let look = look_of(&root, system);
    let mut seen = look_at(&little.tree, &look, StartSoFar::default());
    let fresh = || Ok(little.copy());
    let drawn = examine(&little.tree, &look, &mut seen, &named("0"), &fresh).unwrap();
    (seen, drawn)
}

/// The same for these rules only: the others would take most of the time.
fn examined_about(
    rules: &[&'static str],
    little: &Little,
    system: Option<&SystemDeclaration>,
) -> (Seen, Drawn) {
    *little.tree.given.about.lock().unwrap() = rules.to_vec();
    let seen = examined(little, system);
    little.tree.given.about.lock().unwrap().clear();
    seen
}

/// A system on which there is something for every rule to look at, and nothing
/// wrong; with more directories than are drawn at random, and than there are
/// copies for every kind of defect in every one.
pub(super) fn rich() -> (Little, SystemDeclaration) {
    let little = good();
    for number in 0..150 {
        little.file(&format!("/usr/lib/d{number}/f"), 0o644, "x");
    }
    let config = tables::protected("6.12.1", X86_64, false);
    little
        .file("/usr/sbin/sshd", 0o755, server("9.9p1"))
        .file(
            "/etc/ssh/sshd_config",
            0o600,
            "PasswordAuthentication no\nPermitRootLogin no\nAllowUsers www\nMaxAuthTries 3\n\
             MACs hmac-sha2-256\nLoginGraceTime 30\nMaxStartups 10:30:60\n\
             ClientAliveInterval 60\nDisableForwarding yes\n\
             AuthorizedKeysFile .ssh/authorized_keys /etc/ssh/keys/%u\n",
        )
        .file(
            "/boot/vmlinuz-6.12.1",
            0o644,
            crate::facts::kernel::make("6.12.1"),
        )
        .file("/boot/config-6.12.1", 0o644, config)
        .file(
            "/lib/modules/6.12.1/kernel/a.ko",
            0o644,
            "\x7fELF\0vermagic=6.12.1 SMP \0",
        )
        .file("/etc/ld.so.conf", 0o644, "/usr/lib\n")
        .file(
            "/etc/fstab",
            0o644,
            "proc /proc proc defaults 0 0\ntmpfs /tmp tmpfs nosuid,nodev,noexec 0 0\n",
        )
        // What systemd and others tell every kernel, and what is ours to say.
        .file(
            "/etc/sysctl.d/50.conf",
            0o644,
            "kernel.kptr_restrict=1\nkernel.yama.ptrace_scope=1\nnet.core.bpf_jit_harden=2\nkernel.sysrq=16\n\
             fs.protected_hardlinks=1\nfs.protected_symlinks=1\nfs.protected_regular=2\n\
             fs.protected_fifos=1\nvm.mmap_min_addr = 65536\nnet.ipv4.conf.*.rp_filter=2\nnet.ipv4.conf.*.accept_redirects=0\n\
             net.ipv6.conf.*.accept_redirects=0\n",
        )
        .file("/usr/lib/libx.so.1", 0o755, library("libx.so.1").bytes())
        .dir("/etc/skel", 0o755)
        .dir("/home/www", 0o755)
        .dir("/var/lib/site/data", 0o755)
        .dir("/pkg/web", 0o755);
    let mut system = declared();
    let more: Vec<crate::system::Component> = serde_json::from_value(serde_json::json!([
        {"name": "more", "version": "1", "files": [
            "/usr/lib/d*/f", "/usr/lib/libx.so*", "/usr/sbin/sshd", "/boot/vmlinuz-6.12.1",
            "/boot/config-6.12.1"
        ]}
    ]))
    .unwrap();
    system.components.extend(more);
    (little, system)
}

/// A script of the start that changes settings by a list makes up for some of
/// what is wrong, and what is planted is what it does not name.
#[test]
fn where_the_start_goes_by_a_list_nothing_is_missed() {
    const HARDENS: &str = "#!/bin/sh\nwhile read line; do\n\
        file=$(echo \"$line\" | cut -d: -f1)\n\
        sed -i \"\\$a $(echo \"$line\" | cut -d: -f2-)\" $file\ndone < $1\n";
    const LIST: &str = "/etc/ssh/sshd_config:MACs hmac-sha2-512\n\
        /etc/ssh/sshd_config:AllowTcpForwarding no\n/etc/sysctl.conf:kernel.dmesg_restrict=1\n\
        /etc/sysctl.conf:net.ipv4.conf.all.accept_redirects=0\n";
    let (little, system) = rich();
    let start = "/etc/init.d/rcS";
    let before = std::fs::read_to_string(little.path(start)).unwrap();
    little
        .file(
            start,
            0o755,
            format!("{before}\n/usr/sbin/harden /etc/harden.conf\n"),
        )
        .file("/usr/sbin/harden", 0o755, HARDENS)
        .file("/etc/harden.conf", 0o644, LIST)
        .file("/etc/sysctl.conf", 0o644, "# nothing\n")
        .tools();
    let seen = little.look(Some(&system));
    let limits = little.limits().join(" ");
    assert!(
        limits.contains("by the list in `/etc/harden.conf`"),
        "{limits}"
    );
    drop(seen);
    let rules = [
        "kernel-settings",
        "kernel-runtime-settings",
        "ssh-server-settings",
    ];
    let (seen, _) = examined_about(&rules, &little, Some(&system));
    for rule in seen
        .rules
        .iter()
        .filter(|rule| rules.contains(&&rule.id[..]))
    {
        assert_eq!(rule.exam, Exam::Noticed, "{}: {:?}", rule.id, rule.note);
    }
}

/// As systems have it whose `/usr` is made as a whole: what belongs to one
/// machine lies below `/var`, and the usual names for it are links.
#[test]
fn where_the_usual_directories_are_links_nothing_is_missed() {
    let (little, system) = rich();
    for (name, says, real) in [
        ("/home", "var/home", "/var/home"),
        ("/media", "/var/media", "/var/media"),
        ("/mnt", "var/mnt", "/var/mnt"),
        ("/opt", "var/opt", "/var/opt"),
        ("/root", "var/roothome", "/var/roothome"),
        ("/srv", "var/srv", "/var/srv"),
        ("/usr/local", "../var/usrlocal", "/var/usrlocal"),
    ] {
        little.leads(name, says, real);
    }
    let (seen, _) = examined(&little, Some(&system));
    for rule in &seen.rules {
        let is = (rule.exam, rule.planted - rule.noticed);
        assert_eq!(is, (Exam::Noticed, 0), "{}: {:?}", rule.id, rule.note);
    }
}

/// The same where a link leads to one directory only: to the settings of one
/// program on the partition that is kept, to what one service writes on a faster
/// disk. Whoever looks again after something was planted still knows of the link.
#[test]
fn where_a_single_directory_is_a_link_nothing_is_missed() {
    let (_, little) = systems().swap_remove(0);
    for (name, says, real) in [
        ("/etc/systemd/system", "/kept/units", "/kept/units"),
        ("/etc/ssh", "../kept/ssh", "/kept/ssh"),
        ("/etc/cron.d", "/kept/timed", "/kept/timed"),
        ("/var/lib/site", "/fast/site", "/fast/site"),
    ] {
        little.leads(name, says, real);
    }
    let about = [
        "system-files-owned-by-root",
        "sensitive-files-protected",
        "no-secrets-on-disk",
    ];
    let (seen, _) = examined_about(&about, &little, None);
    for rule in about {
        let rule = of(&seen.rules, rule);
        assert!(rule.planted > 0, "{}", rule.id);
        let is = (rule.exam, rule.planted - rule.noticed);
        assert_eq!(is, (Exam::Noticed, 0), "{}: {:?}", rule.id, rule.note);
    }
}

#[test]
fn with_nothing_broken_every_rule_notices_all_of_its_defects() {
    let (little, system) = rich();
    let (seen, drawn) = examined(&little, Some(&system));
    let ground = Ground::of(&little.tree).unwrap();
    assert_eq!(drawn.directories, ground.directories.len() as u64);
    assert_eq!((drawn.draw.as_str(), drawn.names.len()), ("0", 64));
    for rule in &seen.rules {
        assert_eq!(rule.outcome, Outcome::Pass, "{rule:#?}");
        assert_eq!(rule.exam, Exam::Noticed, "{}: {:?}", rule.id, rule.note);
        assert!(rule.proven() && !rule.untried());
        let planted = (rule.planted, rule.planted_alone);
        assert_eq!(planted, (rule.noticed, rule.noticed_alone), "{}", rule.id);
        assert!(
            rule.planted_alone > 0 && !rule.shapes.is_empty(),
            "{}",
            rule.id
        );
        // Rules about all files get the 59, those that are hard to get at, and
        // one right below the root for each directory there.
        if rule.places > 0 {
            assert!(rule.planted > 59 + 6 && rule.planted_alone >= 5, "{rule:?}");
        }
    }
}

/// What the rules that have this fault in them get for an exam.
fn with_fault(fault: Fault) -> Seen {
    let (little, system) = rich();
    examined(&little.broken_by(fault), Some(&system)).0
}

fn is_about_each_file(rule: &RuleResult) -> bool {
    let mut rules = [rule.clone()];
    rules[0].outcome = Outcome::Pass;
    crate::look::no_answer_about_each_file(&mut rules, "why");
    rules[0].outcome == Outcome::NotAnswered
}

/// One directory is missing in the rules' own list: they cannot say so, and
/// nobody has to be lucky with the draw to find out.
#[test]
fn a_directory_that_is_not_listed_leaves_no_answer() {
    let seen = with_fault(Fault::NotListed(|path| path == b"/usr/lib/d7"));
    for rule in seen.rules.iter().filter(|rule| is_about_each_file(rule)) {
        assert_eq!(rule.outcome, Outcome::NotAnswered, "{}", rule.id);
        assert!(
            rule.note.as_ref().unwrap().contains("the exam found"),
            "{rule:?}"
        );
    }
    assert!(seen.limits[0].contains("what was not seen may hold anything"));
    // The others go by what they read, and that is all there.
    let accounts = of(&seen.rules, "no-empty-password");
    assert!(accounts.proven(), "{accounts:?}");
}

/// Every fifth one, wherever it is.
fn some(path: &[u8]) -> bool {
    path.len() > 1 && path.iter().map(|b| usize::from(*b)).sum::<usize>() % 5 == 0
}

#[test]
fn directories_that_are_lost_or_not_entered_are_missed_and_leave_no_answer() {
    let usr: fn(&[u8]) -> bool = |path| path == b"/usr";
    for fault in [
        Fault::NotListed(some),
        Fault::NotEntered(some),
        Fault::NotListed(usr),
        Fault::NotEntered(usr),
    ] {
        let seen = with_fault(fault);
        for rule in seen.rules.iter().filter(|rule| is_about_each_file(rule)) {
            assert_eq!(rule.exam, Exam::Missed, "{fault:?}: {rule:?}");
            assert!(rule.noticed < rule.planted, "{rule:?}");
            assert_eq!(rule.outcome, Outcome::NotAnswered, "{fault:?}: {rule:?}");
        }
    }
}

#[test]
fn a_permission_that_is_misread_is_missed() {
    let seen = with_fault(Fault::Misread);
    for id in ["no-file-anyone-can-change", "shared-directories-safe"] {
        let (rule, note) = exam_of(&seen, id);
        // It found nothing, and that is no pass.
        assert_eq!(
            (rule.outcome, rule.exam),
            (Outcome::NotAnswered, Exam::Missed),
            "{id}"
        );
        let says = "Nothing was found, but it did not notice ";
        assert!(note.starts_with(says), "{note}");
        // Not every shape needs that bit.
        assert!(rule.noticed > 0, "{rule:?}");
    }
}

/// The rule has forgotten where it has to look. Were the exam to ask it, there
/// would be nothing planted there.
#[test]
fn a_filter_that_lost_a_place_is_missed() {
    let seen = with_fault(Fault::LostPlace);
    let rule = of(&seen.rules, "system-files-owned-by-root");
    assert_eq!(
        (rule.outcome, rule.exam),
        (Outcome::NotAnswered, Exam::Missed)
    );
    let others = seen.rules.iter().filter(|other| other.id != rule.id);
    assert!(others.clone().all(RuleResult::proven));
}

/// It is counted, and not in the answer.
#[test]
fn a_finding_that_is_dropped_before_the_report_is_missed() {
    let seen = with_fault(Fault::Dropped);
    for rule in &seen.rules {
        assert_eq!((rule.exam, rule.noticed), (Exam::Missed, 0), "{rule:?}");
        assert_eq!(rule.noticed_alone, 0, "{rule:?}");
    }
}

/// A rule that reports nothing fails its exam, each of them, and the others next
/// to it do not.
#[test]
fn a_blind_rule_is_missed() {
    fn is_even(rule: &str) -> bool {
        RULES.iter().position(|one| one.id == rule).unwrap() % 2 == 0
    }
    for blind in [is_even, |rule: &str| !is_even(rule)] {
        let seen = with_fault(Fault::Blind(blind));
        for rule in &seen.rules {
            let noticed = rule.noticed + rule.noticed_alone;
            let planted = rule.planted + rule.planted_alone;
            let is = (rule.exam, rule.outcome, noticed);
            let wanted = match blind(&rule.id) {
                true => (Exam::Missed, Outcome::NotAnswered, 0),
                false => (Exam::Noticed, Outcome::Pass, planted),
            };
            assert_eq!(is, wanted, "{rule:?}");
        }
    }
}

/// The files with code in these directories, each with what is in it. The tests
/// of the rules may speak of anything: they are in no reader.
fn code_in(places: &[&str]) -> Vec<(std::path::PathBuf, String)> {
    let is_of_tests = |part: &std::ffi::OsStr| part == "tests" || part == "tests.rs";
    let base = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut ahead: Vec<_> = places.iter().map(|place| base.join(place)).collect();
    let mut found = Vec::new();
    while let Some(path) = ahead.pop() {
        if path.is_dir() {
            let below = std::fs::read_dir(&path).unwrap();
            ahead.extend(below.map(|one| one.unwrap().path()));
        } else if !path.components().any(|part| is_of_tests(part.as_os_str())) {
            let text = std::fs::read_to_string(&path).unwrap().to_lowercase();
            found.push((path, text));
        }
    }
    assert!(found.len() > 20);
    found
}

/// A rule that went by what a system is called would hold on that one only. The
/// report says how it is called, and what is laid over a system by systemd has
/// to fit to that; nothing else asks for it.
#[test]
fn no_rule_goes_by_what_a_system_is_called() {
    const NAMES: [&str; 23] = [
        "debian",
        "ubuntu",
        "fedora",
        "alpine",
        "openwrt",
        "rocky",
        "rhel",
        "centos",
        "raspbian",
        "raspios",
        "flatcar",
        "coreos",
        "amzn",
        "amazon",
        "gentoo",
        "archarm",
        "opensuse",
        "suse",
        "void",
        "haos",
        "nixos",
        "openeuler",
        "poky",
    ];
    const SAYS_WHICH: [&str; 9] = [
        "os-release",
        "lsb-release",
        "debian_version",
        "openwrt_release",
        "gentoo-release",
        "alpine-release",
        "redhat-release",
        "fedora-release",
        "system-release",
    ];
    for (file, text) in code_in(&["rules", "facts", "tree", "elf", "exam"]) {
        let text = text.split("#[cfg(test)]\nmod tests").next().unwrap();
        for name in NAMES {
            let word = format!("\"{name}\"");
            assert!(!text.contains(&word), "{}: {word}", file.display());
        }
        let may = ["facts/mod.rs", "facts/extensions.rs"]
            .iter()
            .any(|one| file.ends_with(one));
        for word in SAYS_WHICH {
            assert!(may || !text.contains(word), "{}: {word}", file.display());
        }
    }
}

/// The names come from the draw. A rule that knew them could report what is
/// planted and nothing else.
#[test]
fn the_rules_know_no_word_of_the_exam() {
    let mut words: Vec<&str> = draw::WORDS.to_vec();
    words.extend([
        "planted",
        "sysemble-exam",
        "sysemble_exam",
        "crate::exam",
        "/pkg/",
    ]);
    for (file, text) in code_in(&["rules", "facts", "tree"]) {
        for word in &words {
            assert!(!text.contains(word), "{}: {word}", file.display());
        }
    }
}

/// In every copy of every question, all rules say the same after the short look
/// as after one that reads the whole copy again.
#[test]
fn the_short_look_says_what_the_whole_one_says() {
    let (little, system) = rich();
    // Something for each thing that is kept: a list, a key, a long file, one
    // that is packed, a file with two names; and what the disk gives errors
    // for, which nobody asks it a second time.
    let long = [&b"x".repeat(2 << 20)[..], b"\n"].concat();
    little
        .file("/srv/long", 0o644, &long)
        .file(
            "/srv/packed",
            0o644,
            [&[0x1f, 0x8b, 8][..], &b"x".repeat(99)].concat(),
        )
        .file("/etc/listed", 0o660, "x")
        .list(
            "/etc/listed",
            &crate::facts::access::make(0o640, &[(true, 990, 4)], 6),
        )
        .file(
            "/usr/lib/.x/id",
            0o600,
            "PuTTY-User-Key-File-3: ssh-ed25519\nQUJD\n",
        )
        .file("/opt/open", 0o666, "x")
        .unreadable("/srv/odd");
    little.dir("/srv/odd", 0o755).unreadable("/srv/odd");
    let twice = (little.path("/etc/fstab"), little.path("/etc/fstab.old"));
    std::fs::hard_link(twice.0, twice.1).unwrap();
    for (name, at) in [
        ("read", Damage::Read),
        ("open", Damage::Open),
        ("entry", Damage::Entry),
    ] {
        let path = format!("/srv/bad-{name}");
        little.file(&path, 0o644, "x".repeat(99)).damaged(&path, at);
    }
    let root = little.path("/");
    let look = look_of(&root, Some(&system));
    let seen = look_at(&little.tree, &look, StartSoFar::default());
    assert!(seen.kept.faults.len() >= 3, "{:?}", seen.kept.faults);
    let ground = Ground::of(&little.tree).unwrap();
    let drawn = drawn(&ground, &named("0"));
    let before = Of::default();
    let examiner = Examiner::of(&little.tree, &look, &ground, &drawn, &before);
    let again = Again::of(&little.tree, &look, &seen.kept, &ground);
    let mut asked = 0;
    for rule in RULES {
        let of_it = examiner.ask(rule.id);
        assert!(!of_it.many.is_empty(), "{}", rule.id);
        let alone = of_it.alone.iter().map(std::slice::from_ref);
        for plans in alone.chain([&of_it.many[..]]) {
            let copy = little.copy();
            let soil = Soil::of(&copy.tree);
            for choice in plans {
                (choice[0].put)(&soil).unwrap();
            }
            let short = again.facts(&copy.tree, soil.touched());
            let whole = crate::facts::Facts::gather(&copy.tree, &look);
            assert_eq!(short.walk.entries.len(), whole.walk.entries.len());
            let (short, whole) = (crate::rules::all(&short), crate::rules::all(&whole));
            for (short, whole) in short.iter().zip(&whole) {
                assert_eq!(short, whole, "{}: {}", rule.id, plans[0][0].what);
            }
            asked += 1;
        }
    }
    assert!(asked > 120, "{asked}");
}

fn exam_of<'a>(seen: &'a Seen, id: &str) -> (&'a RuleResult, &'a str) {
    let rule = of(&seen.rules, id);
    (rule, rule.note.as_deref().unwrap_or_default())
}

/// A system for one processor with a shell and a first program, and three
/// programs for another one in it: more than its own. The rule takes the three
/// for right and says so wrongly of the two. With what other rules plant, all of
/// it for the right processor, it would notice every one of its defects. So all
/// rules are asked: nothing of the others may be in its copies.
#[test]
fn a_rule_that_takes_the_wrong_side_is_missed() {
    let arm = Make::program(AARCH64).bytes();
    let other = Make::program(X86_64).bytes();
    let little = Little::new();
    little
        .file("/sbin/init", 0o755, &arm)
        .file("/bin/sh", 0o755, &arm)
        .file("/etc/passwd", 0o644, "root:x:0:0:root:/root:/bin/sh\n")
        .file("/etc/group", 0o644, "root:x:0:\n")
        .file("/etc/shadow", 0o600, "root:!:20000::::::\n");
    for name in ["one", "two", "three"] {
        little.file(&format!("/usr/bin/{name}"), 0o755, &other);
    }
    for number in 0..80 {
        little.dir(&format!("/usr/lib/d{number}"), 0o755);
    }
    let (seen, _) = examined(&little, None);
    let (rule, note) = exam_of(&seen, "programs-fit-the-machine");
    let found: Vec<&str> = rule.findings.iter().map(|one| one.what.as_str()).collect();
    assert_eq!(found, ["/bin/sh", "/sbin/init"], "it takes the wrong side");
    assert_eq!(
        (rule.exam, rule.noticed_alone),
        (Exam::Missed, 0),
        "{rule:?}"
    );
    assert!(note.starts_with("It did not notice"), "{note}");
    // What the first program is made for decides once somebody says so.
    let mut system = declared();
    system.arch = Some(crate::system::Arch::Aarch64);
    let (seen, _) = examined(&little, Some(&system));
    let (rule, _) = exam_of(&seen, "programs-fit-the-machine");
    assert_eq!((rule.count, rule.exam), (3, Exam::Noticed), "{rule:?}");
}

/// The first review's system with three programs, and nothing on it that says
/// for which processor they are: 59 for another one put into it at once are the
/// most, and hide themselves. One alone is noticed.
#[test]
fn what_is_only_noticed_alone_is_noticed_and_said() {
    let little = good();
    little.remove(LOADER);
    for number in 0..70 {
        little.dir(&format!("/usr/lib/d{number}"), 0o755);
    }
    let (seen, _) = examined_about(&["programs-fit-the-machine"], &little, None);
    let (rule, note) = exam_of(&seen, "programs-fit-the-machine");
    assert_eq!((rule.outcome, rule.exam), (Outcome::Pass, Exam::Noticed));
    assert_eq!(rule.planted, rule.noticed);
    assert!(
        note.contains("only when each was alone in a copy"),
        "{note}"
    );
}

/// There are no more copies from some time on, as when the time is over: whatever
/// was not asked by then is not examined, and nothing was missed.
#[test]
fn what_there_was_no_time_for_is_no_miss() {
    const RULE: &str = "programs-fit-the-machine";
    let little = good();
    little.remove(LOADER);
    for number in 0..70 {
        little.dir(&format!("/usr/lib/d{number}"), 0o755);
    }
    *little.tree.given.about.lock().unwrap() = vec![RULE];
    let root = little.path("/");
    let look = look_of(&root, None);
    let with = |copies: usize| {
        let asked = AtomicUsize::new(0);
        let fresh = || match asked.fetch_add(1, Ordering::Relaxed) < copies {
            true => Ok(little.copy()),
            false => Err("there was no time left".to_string()),
        };
        let mut seen = look_at(&little.tree, &look, StartSoFar::default());
        examine(&little.tree, &look, &mut seen, &named("0"), &fresh).unwrap();
        (seen, asked.into_inner())
    };
    let (_, all) = with(usize::MAX);
    assert!(all > 5, "{all}");
    for copies in 1..all {
        let (seen, _) = with(copies);
        let (rule, note) = exam_of(&seen, RULE);
        let is = (rule.outcome, rule.exam);
        assert_eq!(
            is,
            (Outcome::NotAnswered, Exam::NotExamined),
            "{copies}: {note}"
        );
        assert!(note.contains("no time left"), "{copies}: {note}");
    }
}

/// A system with one program, to which everything else leads. With another one
/// beside it nobody can say which of the two is for the wrong processor, so the
/// exam puts none there; it does as soon as the disk says it by itself.
#[test]
fn with_a_single_program_the_exam_leaves_no_doubt() {
    let one = || {
        let little = Little::new();
        little
            .file("/bin/busybox", 0o755, Make::program(AARCH64).bytes())
            .link("/bin/sh", "busybox")
            .link("/sbin/init", "../bin/busybox")
            .file("/etc/passwd", 0o644, "root:x:0:0:root:/root:/bin/sh\n")
            .file("/etc/group", 0o644, "root:x:0:\n")
            .file("/etc/shadow", 0o600, "root:!:20000::::::\n");
        for number in 0..70 {
            little.dir(&format!("/srv/d{number}"), 0o755);
        }
        little
    };
    let foreign = "a program for another processor".to_string();
    let rules = ["init-can-start", "programs-fit-the-machine"];
    let tried = |little: &Little, system: Option<&SystemDeclaration>| -> Vec<bool> {
        let (seen, _) = examined_about(&rules, little, system);
        let tried = rules.iter().map(|id| {
            let (rule, note) = exam_of(&seen, id);
            assert_eq!(rule.outcome, Outcome::Pass, "{rule:?}");
            assert_eq!(rule.exam, Exam::Noticed, "{rule:?} {note}");
            rule.shapes.contains(&foreign)
        });
        tried.collect()
    };
    assert_eq!(tried(&one(), None), [false, false]);
    let mut system = declared();
    system.arch = Some(crate::system::Arch::Aarch64);
    assert_eq!(tried(&one(), Some(&system)), [true, true]);
    let mut kernel = vec![0; 70 * 1024];
    kernel[56..60].copy_from_slice(b"ARM\x64");
    let little = one();
    little.file("/boot/Image", 0o644, kernel);
    assert_eq!(tried(&little, None), [true, true]);
    let little = one();
    little.dir("/usr/lib/aarch64-linux-gnu", 0o755);
    assert_eq!(tried(&little, None), [true, true]);
}

/// A program that is all commands at once can have any name itself, and a link
/// to it only gives the command that the link is called like: under a new name it
/// is no way in, and the exam does not say that it is one.
#[test]
fn the_program_with_all_commands_may_have_another_name() {
    let little = good();
    little
        .file("/bin/busybox.nosuid", 0o755, linked().bytes())
        .link("/usr/bin/nc", "/bin/busybox.nosuid");
    let (kinds, missed) = not_noticed(&little, None, "no-remote-shell-at-boot");
    assert!(missed.is_empty(), "{missed:?}");
    assert!(kinds.contains("as such a program under another name"));
}

/// What a package manager writes down about its packages, scripts of them among
/// it, belongs to none of these, and one more is told by nobody from the others.
#[test]
fn what_package_managers_keep_is_not_asked_for_an_origin() {
    for (kept, database, says) in [
        ("/var/db/pkg/app/x-1", "CONTENTS", "obj /usr/bin/tool 0 1\n"),
        ("/var/db/pkg/app/x-1", "SLOT", "0\n"),
        (
            "/var/lib/pacman/local/x-1",
            "files",
            "%FILES%\nusr/bin/tool\n",
        ),
    ] {
        let little = good();
        little.file("/var/db/pkg/app/x-1/SLOT", 0o644, "0\n").file(
            &format!("{kept}/{database}"),
            0o644,
            says,
        );
        let (_, missed) = not_noticed(&little, None, "every-file-has-an-origin");
        assert!(missed.is_empty(), "{kept}/{database}: {missed:?}");
    }
}

/// The same where a database is in another place than usual, because the settings
/// of its manager say so or because a whole tree stands beside the system. A file of
/// a package can have next to nothing in it, and what is planted is no copy of it.
#[test]
fn a_package_database_is_known_wherever_it_is() {
    const RULE: &str = "every-file-has-an-origin";
    let of_pacman = "%FILES%\nbin/busybox\nlib/libc.so.6\nlib/ld-linux-x86-64.so.2\nusr/bin/tool\n\
                     etc/init.d/rcS\nusr/share/small\n";
    let told = good();
    told.file(
        "/etc/pacman.conf",
        0o644,
        "[options]\nDBPath = /usr/lib/ours/known/\n",
    )
    .file(
        "/usr/lib/ours/known/local/x-1/desc",
        0o644,
        "%NAME%\nx\n\n%VERSION%\n1\n",
    )
    .file("/usr/lib/ours/known/local/x-1/files", 0o644, of_pacman)
    .file("/usr/share/small", 0o644, "x\n");
    let beside = good();
    beside
        .file(
            "/usr/lib/opkg/status",
            0o644,
            "Package: x\nStatus: install user installed\n",
        )
        .file(
            "/usr/lib/opkg/info/x.list",
            0o644,
            "/bin/busybox\n/lib/libc.so.6\n/lib/ld-linux-x86-64.so.2\n/usr/bin/tool\n\
             /etc/init.d/rcS\n",
        )
        .file(
            "/opt/var/lib/opkg/status",
            0o644,
            "Package: y\nStatus: install user installed\n",
        )
        .file("/opt/var/lib/opkg/info/y.list", 0o644, "/opt/share/small\n")
        .file("/opt/share/small", 0o644, "x\n");
    for little in [told, beside] {
        let (kinds, missed) = not_noticed(&little, None, RULE);
        assert!(kinds.contains("a file nobody accounts for"), "{kinds:?}");
        assert!(missed.is_empty(), "{}", missed.join("\n"));
    }
}

/// A server in a place of its own that does not say where its settings are:
/// the rule has no answer, whatever stands in them, and that is no exam.
#[test]
fn a_server_whose_settings_the_rule_does_not_find_is_not_examined() {
    let little = good();
    little
        .remove("/sbin/init")
        .remove("/etc/inittab")
        .file("/sbin/init", 0o755, linked().bytes())
        .file("/opt/ssh/sbin/sshd", 0o755, server("9.9p1"))
        .file(
            "/opt/ssh/etc/sshd_config",
            0o600,
            "Port 22\nPermitRootLogin no\n",
        );
    let (seen, _) = examined_about(
        &["ssh-server-settings", "no-remote-shell-at-boot"],
        &little,
        None,
    );
    let (rule, note) = exam_of(&seen, "ssh-server-settings");
    assert_eq!(rule.outcome, Outcome::NotAnswered, "{rule:?}");
    assert_eq!((rule.exam, rule.noticed), (Exam::NotExamined, 0));
    assert!(
        rule.planted > 15 && note.contains("`/opt/ssh/sbin/sshd` is an SSH server"),
        "{note}"
    );
    // Nor is there anything a defect could be planted in when nobody knows
    // what the first program starts, and the report says why.
    let (rule, note) = exam_of(&seen, "no-remote-shell-at-boot");
    assert_eq!(rule.exam, Exam::NotExamined, "{rule:?}");
    assert!(
        note.contains("how the system starts things is not known here"),
        "{note}"
    );
    assert_eq!(rule.outcome, Outcome::NotAnswered, "{note}");
}

/// Which file a server reads is found out here, by what starts it and by what
/// stands in it: a rule that reads another one has to be seen to miss it.
#[test]
fn the_exam_finds_the_settings_of_the_server_by_itself() {
    const UNIT: &str = "/usr/lib/systemd/system/ssh.service";
    let server = |default: &str| {
        let text = format!("\0OpenSSH_9.6\0{default}\0");
        [&linked().bytes()[..], text.as_bytes()].concat()
    };
    let files = |little: &Little| -> Vec<String> {
        let root = little.path("/");
        let look = look_of(&root, None);
        let ground = Ground::of(&little.tree).unwrap();
        let drawn = drawn(&ground, &named("0"));
        let before = Of::default();
        let examiner = Examiner::of(&little.tree, &look, &ground, &drawn, &before);
        let found = examiner.ssh_settings();
        found.iter().map(|path| shown(path)).collect()
    };
    let little = good();
    assert_eq!(files(&little), [""; 0]);
    // What stands in the program, there or not.
    little.file("/usr/sbin/sshd", 0o755, server("/etc/own/sshd_config"));
    assert_eq!(files(&little), ["/etc/own/sshd_config"]);
    little.file("/usr/sbin/sshd", 0o755, linked().bytes());
    assert_eq!(files(&little), ["/etc/ssh/sshd_config"]);
    // What its options say, and before that what the unit says.
    little.file(
        "/etc/default/ssh",
        0o644,
        "# -f /no\nSSHD_OPTS=\"-4 -f /etc/a\"\n",
    );
    little.file(
        UNIT,
        0o644,
        "[Service]\nExecStart=/usr/sbin/sshd -D $SSHD_OPTS\n",
    );
    assert_eq!(files(&little), ["/etc/a"]);
    // A place that is to be filled in is no path, but for the root of OpenRC.
    little.remove("/etc/default/ssh");
    for (line, wanted) in [
        (
            "SSHD_CONFDIR=\"${RC_PREFIX%/}/etc/own\"",
            "/etc/own/sshd_config",
        ),
        ("SSHD_CONFDIR=\"$BASE/etc/own\"", "/etc/ssh/sshd_config"),
        ("SSHD_CONFIG=/etc/c", "/etc/c"),
        ("#SSHD_CONFIG=/etc/c", "/etc/ssh/sshd_config"),
    ] {
        little.file("/etc/conf.d/sshd", 0o644, format!("{line}\n"));
        assert_eq!(files(&little), [wanted], "{line}");
    }
    little.remove("/etc/conf.d/sshd");
    let told =
        "[Service]\nExecStartPre=/usr/sbin/sshd -t\nExecStart=-/usr/sbin/sshd -D \\\n -f /etc/b\n";
    little.file(UNIT, 0o644, told);
    assert_eq!(files(&little), ["/etc/b"]);
    // One nobody starts does not count beside one that is started, and one of
    // another system never.
    little.file("/opt/x/sbin/sshd", 0o755, linked().bytes());
    little.file("/var/lib/docker/y/usr/sbin/sshd", 0o755, linked().bytes());
    assert_eq!(files(&little), ["/etc/b"]);
    little.file(
        "/etc/init.d/other",
        0o755,
        "#!/bin/sh\n/opt/x/sbin/sshd -f/opt/x/c\n",
    );
    assert_eq!(files(&little), ["/etc/b", "/opt/x/c"]);
}

/// Two servers are started, and the rule reads the settings of one: something
/// wrong with the other one gets no answer, so there is none at all.
#[test]
fn a_second_server_that_the_rule_does_not_read_leaves_no_answer() {
    let (little, system) = rich();
    little
        .file("/opt/x/sbin/sshd", 0o755, linked().bytes())
        .file("/opt/x/etc/sshd_config", 0o600, "PermitRootLogin no\n")
        .file(
            "/etc/init.d/rcS",
            0o755,
            "#!/bin/sh\n/usr/sbin/sshd\n/opt/x/sbin/sshd\n",
        );
    let (seen, _) = examined_about(&["ssh-server-settings"], &little, Some(&system));
    let (rule, note) = exam_of(&seen, "ssh-server-settings");
    assert_eq!(rule.planted, rule.noticed, "{note}");
    assert_eq!(
        (rule.exam, rule.planted_alone - rule.noticed_alone),
        (Exam::NotExamined, 1),
        "{note}"
    );
    assert_eq!(rule.outcome, Outcome::NotAnswered, "{note}");
    assert!(note.contains("`/opt/x/sbin/sshd`"), "{note}");
}

/// The second half of a rule cannot be tried where nobody knows how the system
/// starts things: without that word the first half would stand for both.
#[test]
fn a_half_of_a_rule_that_could_not_be_tried_is_said() {
    const RULE: &str = "system-files-owned-by-root";
    let halves = [
        "what root starts at boot, and a group can write to",
        "what root starts at boot, and is another account's",
    ];
    let little = good();
    let (seen, _) = examined_about(&[RULE], &little, None);
    let (rule, note) = exam_of(&seen, RULE);
    assert!(halves
        .iter()
        .all(|half| rule.shapes.contains(&half.to_string())));
    assert!(!note.contains("Not tried here"), "{note}");
    // A first program of somebody's own.
    little
        .remove("/sbin/init")
        .file("/sbin/init", 0o755, linked().bytes());
    let (seen, _) = examined_about(&[RULE], &little, None);
    let (rule, note) = exam_of(&seen, RULE);
    assert!(!halves
        .iter()
        .any(|half| rule.shapes.contains(&half.to_string())));
    let says = format!(
        "Not tried here, because how the system starts things is not known: {}.",
        halves.join("; ")
    );
    assert!(note.contains(&says), "{note}");
}

/// Settings that are not where the rule about owners looks for them.
#[test]
fn settings_in_another_place_are_missed() {
    let (little, system) = rich();
    little
        .file("/pkg/web/etc/web.conf", 0o644, "port = 80\n")
        .owner("/pkg/web/etc/web.conf", 990, 990);
    let (seen, _) = examined_about(&["system-files-owned-by-root"], &little, Some(&system));
    let (rule, note) = exam_of(&seen, "system-files-owned-by-root");
    assert_eq!(
        (rule.outcome, rule.exam),
        (Outcome::NotAnswered, Exam::Missed)
    );
    assert!(note.contains("a setting of another account") && note.contains("/pkg/web/etc/"));
}

/// Where it takes no more than a few hundred copies, every kind of defect is
/// alone in every directory once, and nothing is left to chance.
#[test]
fn in_a_small_system_every_kind_is_alone_in_every_directory() {
    const RULES: [&str; 2] = ["no-stray-device-files", "every-owner-exists"];
    let mut little = good();
    let (seen, drawn) = examined_about(&RULES, &little, Some(&declared()));
    let (rule, note) = exam_of(&seen, RULES[0]);
    // But for `/proc`, which has nothing in it that is on the disk.
    assert_eq!(u64::from(rule.places), drawn.directories - 1);
    let kinds = rule.shapes.len() as u32;
    assert_eq!(
        (rule.planted_alone, rule.exam, kinds),
        (rule.places * kinds, Exam::Noticed, 3)
    );
    let says = format!(
        "It has {} directories to look in, and in each of them every kind of defect that is one \
         there was alone in a copy.",
        rule.places
    );
    assert!(note.contains(&says), "{note}");
    // One of them is of a kind that keeps no owners.
    little.dir("/boot", 0o755);
    little.keeps_no_rights("/boot");
    let (seen, _) = examined_about(&RULES, &little, Some(&declared()));
    let (rule, note) = exam_of(&seen, RULES[1]);
    assert_eq!(rule.exam, Exam::Noticed, "{note}");
    let kinds = rule.shapes.len() as u32;
    assert_eq!(rule.planted_alone, (rule.places - 1) * kinds, "{note}");
    assert!(
        note.contains("alone in a copy, but for what could not be planted.")
            && note.contains("were not planted"),
        "{note}"
    );
}

/// With more kinds and directories there is one in each, of a kind that was
/// drawn, and the report does not claim more.
#[test]
fn where_that_is_too_much_there_is_one_in_every_directory() {
    const RULE: &str = "privileged-programs-accounted-for";
    let little = good();
    for number in 0..45 {
        little.dir(&format!("/srv/d{number}"), 0o755);
    }
    let (seen, _) = examined_about(&[RULE], &little, Some(&declared()));
    let (rule, note) = exam_of(&seen, RULE);
    assert_eq!(rule.exam, Exam::Noticed, "{note}");
    assert!(rule.places < 59 && rule.places * (rule.shapes.len() as u32 - 1) > 300);
    // And the one where the system forbids it.
    assert_eq!(rule.planted_alone, rule.places + 1);
    let says = format!(
        "It has only {} directories to look in, and in each there was one defect alone, of a \
         kind that was drawn by lot.",
        rule.places
    );
    assert!(note.contains(&says), "{note}");
}

/// Its files belong to packages nobody can read: the rule says so of the copies
/// as well, and that is neither noticed nor missed.
#[test]
fn a_rule_without_an_answer_was_not_examined() {
    let little = good();
    little.file("/var/lib/rpm/Packages", 0o644, "x".repeat(4096));
    let (seen, _) = examined_about(&["every-file-has-an-origin"], &little, None);
    let (rule, note) = exam_of(&seen, "every-file-has-an-origin");
    assert_eq!(
        (rule.outcome, rule.exam),
        (Outcome::NotAnswered, Exam::NotExamined)
    );
    assert!(note.contains("it gave no answer"), "{note}");
}

/// Where nobody can be asked for more accounts than the files have, a number that
/// is not among them is nobody's: then the rule about owners is examined.
#[test]
fn a_source_of_accounts_that_nobody_answers_for_is_none() {
    const RULE: &str = "every-owner-exists";
    let little = good();
    little.file(
        "/etc/nsswitch.conf",
        0o644,
        "passwd: files sss\ngroup: files sss\n",
    );
    let exam = |little: &Little| {
        let (seen, _) = examined_about(&[RULE], little, None);
        exam_of(&seen, RULE).0.exam
    };
    // There is no library for it, and then nobody wrote its settings.
    assert_eq!(exam(&little), Exam::Noticed);
    little.file("/usr/lib64/libnss_sss.so.2", 0o755, "x");
    assert_eq!(exam(&little), Exam::Noticed);
    little.file("/etc/sssd/conf.d/a.conf", 0o600, "[sssd]\ndomains = x\n");
    // The library asks a program, and that one is not there either.
    assert_eq!(exam(&little), Exam::Noticed);
    little.file("/usr/sbin/sssd", 0o755, linked().bytes());
    assert_eq!(exam(&little), Exam::NotExamined);
}

#[test]
fn after_an_exam_without_copies_nothing_passes() {
    let (little, system) = rich();
    let root = little.path("/");
    let look = look_of(&root, Some(&system));
    let ask = |fresh: &(dyn Fn() -> Result<Little, String> + Sync)| {
        let mut seen = look_at(&little.tree, &look, StartSoFar::default());
        examine(&little.tree, &look, &mut seen, &named("0"), &fresh).unwrap();
        seen
    };
    let seen = ask(&|| Err("no room".to_string()));
    for rule in &seen.rules {
        let is = (rule.outcome, rule.exam);
        assert_eq!(is, (Outcome::NotAnswered, Exam::NotExamined), "{rule:?}");
        let note = rule.note.as_deref().unwrap_or_default();
        let says = "Nothing was found, but no defect was planted for it: ";
        assert!(note.starts_with(says) && note.contains("no room"), "{note}");
    }
    // Nobody asked for an exam: what was found stands as it is.
    let mut seen = look_at(&little.tree, &look, StartSoFar::default());
    assert!(seen.rules.iter().all(RuleResult::untried));
    assert!(seen.rules.iter().any(|one| one.outcome == Outcome::Pass));
    // One was asked for, and could not even begin.
    came_to_nothing(&mut seen.rules, "there are too many files");
    for rule in &seen.rules {
        assert_ne!(rule.outcome, Outcome::Pass, "{rule:?}");
        let note = rule.note.as_deref().unwrap_or_default();
        let says = "Nothing was found, but it was not examined: there are too many files.";
        let is_so = rule.outcome == Outcome::NotAnswered;
        assert_eq!(is_so, note.starts_with(says), "{note}");
    }
}

/// One copy fails and the others do not: the one with most of the defects, one
/// of those with a single one, or the one with nothing in it. Which of them is
/// made first is not the same each time.
#[test]
fn one_copy_that_cannot_be_made_is_enough_for_no_answer() {
    const RULE: &str = "no-file-anyone-can-change";
    let (little, system) = rich();
    let root = little.path("/");
    *little.tree.given.about.lock().unwrap() = vec![RULE];
    let look = look_of(&root, Some(&system));
    for fails in 0..5 {
        let asked = AtomicUsize::new(0);
        let fresh = || match asked.fetch_add(1, Ordering::Relaxed) == fails {
            true => Err("no room".to_string()),
            false => Ok(little.copy()),
        };
        let mut seen = look_at(&little.tree, &look, StartSoFar::default());
        examine(&little.tree, &look, &mut seen, &named("0"), &fresh).unwrap();
        let rule = of(&seen.rules, RULE);
        let is = (rule.outcome, rule.exam);
        assert_eq!(is, (Outcome::NotAnswered, Exam::NotExamined), "{rule:?}");
        assert!(rule.note.as_deref().unwrap_or_default().contains("no room"));
    }
}

/// Whoever waits for the answer gives up at some time: a look at a copy that is
/// not done by then is stopped in the middle, and what is known is said.
#[test]
fn when_the_time_is_over_the_copies_are_left_as_they_are() {
    const FIRST: &str = "no-file-anyone-can-change";
    const RULES: &[&str] = &[
        FIRST,
        "every-owner-exists",
        "privileged-programs-accounted-for",
    ];
    let (little, system) = rich();
    let root = little.path("/");
    *little.tree.given.about.lock().unwrap() = RULES.to_vec();
    let look = look_of(&root, Some(&system));
    let before = look_at(&little.tree, &look, StartSoFar::default());
    // The first few have all the time there is, and the others none.
    for in_time in [0, 1, 4] {
        let asked = AtomicUsize::new(0);
        let fresh = || {
            let mut copy = little.copy();
            let is_in_time = asked.fetch_add(1, Ordering::Relaxed) < in_time;
            let tree = std::mem::replace(&mut copy.tree, Tree::at(&root));
            copy.tree = tree.only_until((!is_in_time).then(Instant::now));
            Ok(copy)
        };
        let mut seen = look_at(&little.tree, &look, StartSoFar::default());
        examine(&little.tree, &look, &mut seen, &named("0"), &fresh).unwrap();
        for id in RULES {
            let (rule, was) = (of(&seen.rules, id), of(&before.rules, id));
            assert_eq!(rule.findings.len(), was.findings.len(), "{id}");
            let is = (rule.outcome, rule.exam);
            assert_eq!(is, (Outcome::NotAnswered, Exam::NotExamined), "{rule:?}");
            let note = rule.note.as_deref().unwrap_or_default();
            assert!(note.contains("no time left"), "{note}");
        }
    }
}

/// The partition firmware starts from keeps neither rights nor owners, and
/// nobody else gets into it: what everybody reads or changes cannot be there.
/// That is no fault of the rules. Another place is taken for it, or it is not
/// counted, and the report says so.
#[test]
fn what_cannot_be_there_is_not_held_against_a_rule() {
    const SECRETS: &str = "sensitive-files-protected";
    let (mut little, system) = rich();
    for number in 0..40 {
        little.dir(&format!("/boot/efi/d{number}"), 0o755);
    }
    let whole = examined(&little, Some(&system)).0;
    let planted = of(&whole.rules, SECRETS).planted;
    little.mode("/boot", 0o700);
    let (seen, _) = examined_about(&[SECRETS], &little, Some(&system));
    let (rule, note) = exam_of(&seen, SECRETS);
    let came = (rule.exam, rule.planted, rule.noticed);
    assert_eq!(came, (Exam::Noticed, planted - 2, planted - 2), "{note}");
    assert!(
        note.contains("2 defects cannot be where they were meant to be")
            && note.contains("a secret that everybody reads, `/boot/grub2/user.cfg`")
            && note.contains("others do not get into `/boot`"),
        "{note}"
    );
    little.keeps_no_rights("/boot");
    let (seen, _) = examined(&little, Some(&system));
    for (rule, before) in seen.rules.iter().zip(&whole.rules) {
        let note = rule.note.as_deref().unwrap_or_default();
        assert_eq!(rule.exam, Exam::Noticed, "{}: {note}", rule.id);
        // One in three of the directories is there, and only what is meant for
        // just this place is lost.
        let lost = before.planted - rule.planted;
        assert!(lost <= 6 && rule.planted_alone >= 1, "{}: {note}", rule.id);
        assert!(rule.places == 0 || rule.planted >= 64, "{}", rule.id);
        // What nobody else gets to is none of the places for some rules.
        if rule.places == before.places {
            let says_so = note.contains("not planted");
            assert_eq!(says_so, lost > 0, "{}: {lost} {note}", rule.id);
        }
    }
    let lost = |id| of(&whole.rules, id).planted - of(&seen.rules, id).planted;
    // How a kernel was built is wrong there whatever rights the file has.
    assert_eq!((lost("kernel-settings"), lost(SECRETS)), (0, 6));
}

/// Whether it is there as it was meant is looked at without the reading that
/// the rules go by; that it holds something else is seen, too.
#[test]
fn the_soil_says_what_does_not_grow_there() {
    let mut little = Little::new();
    little.dir("/boot", 0o755).dir("/srv", 0o755);
    little.keeps_no_rights("/boot");
    let soil = Soil::of(&little.tree);
    let why = |done: Done| done.err().map(|error| error.to_string());
    let exactly = |path: &str, mode: u32, uid: u32| {
        why(soil.file_of(path.as_bytes(), b"x", mode, uid, 0)).unwrap_or_default()
    };
    assert_eq!(exactly("/srv/a", 0o4755, 7), "");
    assert_eq!(exactly("/boot/a", 0o600, 0), "");
    assert_eq!(exactly("/boot/b", 0o644, 0), "rights cannot be set there");
    assert_eq!(
        exactly("/boot/c", 0o600, 7),
        "nothing there can be given to anybody"
    );
    // What it holds, and that it starts, is all that is asked of the others.
    assert_eq!(why(soil.file(b"/boot/d/e", b"x", 0o755)), None);
    assert!(why(soil.capabilities(b"/boot/a", 1, None)).is_some());
    assert!(why(soil.access(b"/boot/a", &[(true, 7, 6)], 6)).is_some());
    assert!(why(soil.directory(b"/boot/f", 0o1777)).is_some());
    assert_eq!(why(soil.others_get_to(b"/srv/a")), None);
    assert_eq!(
        why(soil.others_get_to(b"/boot/d/e")).as_deref(),
        Some("others do not get into `/boot/d`")
    );
    // The same where only the table of mounts says that it is of such a kind.
    let little = Little::new();
    little
        .dir("/efi", 0o755)
        .file("/etc/fstab", 0o644, "LABEL=x /efi vfat umask=0077 0 1\n");
    let soil = Soil::of(&little.tree);
    assert_eq!(why(soil.file(b"/efi/a", b"x", 0o755)), None);
    assert!(why(soil.mode(b"/efi/a", 0o666)).is_some());
    assert!(why(soil.owner(b"/efi/a", 7, 0)).is_some());
    assert!(why(soil.access(b"/efi/a", &[(true, 7, 6)], 6)).is_some());
    assert_eq!(
        why(soil.others_get_to(b"/efi/a")).as_deref(),
        Some("others do not get into `/efi`")
    );
    // A reading that misses the right of everybody to write changes nothing.
    let little = Little::new().broken_by(Fault::Misread);
    little.dir("/srv", 0o755);
    let soil = Soil::of(&little.tree);
    assert_eq!(why(soil.file_of(b"/srv/a", b"x", 0o606, 0, 0)), None);
    assert_eq!(little.tree.entry(b"/srv/a").unwrap().mode, 0o604);
}

/// What a file says to the kernel at every start makes up for how the kernel was
/// built. A kernel built wrongly is a defect here only when that is taken back,
/// and in the list that is read last.
#[test]
fn what_makes_up_for_a_kernel_is_taken_back_first() {
    const RULES_ABOUT: [&str; 2] = ["kernel-settings", "kernel-runtime-settings"];
    let says = "kernel.unprivileged_bpf_disabled = 1\nkernel.randomize_va_space = 2\n\
                vm.mmap_min_addr = 65536\nkernel.kexec_load_disabled = 1\n\
                dev.tty.ldisc_autoload = 0\nkernel.panic_on_oops = 1\nkernel.panic = 10\n\
                kernel.dmesg_restrict = 1";
    for (list, says) in [
        ("/etc/sysctl.conf", says),
        ("/etc/sysctl.d/10-x.conf", says),
        ("/usr/lib/sysctl.d/99-x.conf", says),
        // As OpenWrt has it.
        ("/etc/sysctl.conf", "kernel.panic=3\n"),
        ("/etc/sysctl.d/10-default.conf", "kernel.panic=3\n"),
    ] {
        let (little, system) = rich();
        little.file(list, 0o644, says);
        let (seen, _) = examined_about(&RULES_ABOUT, &little, Some(&system));
        for id in RULES_ABOUT {
            let (rule, note) = exam_of(&seen, id);
            let is = (rule.outcome, rule.exam, rule.planted - rule.noticed);
            assert_eq!(is, (Outcome::Pass, Exam::Noticed, 0), "{list}: {note}");
        }
    }
    // What the loader says about the same is taken back in the same way, and
    // what no file says anything about is not.
    let (little, system) = rich();
    let words = "oops=panic panic_on_warn=1 panic=10 module.sig_enforce=1 slab_nomerge";
    let menu = format!("linux /vmlinuz-6.12.1 root=/dev/vda1 ro {words}\n");
    little.file("/boot/grub/grub.cfg", 0o644, menu);
    let (seen, _) = examined_about(&RULES_ABOUT, &little, Some(&system));
    for id in RULES_ABOUT {
        let (rule, note) = exam_of(&seen, id);
        let is = (rule.outcome, rule.exam, rule.planted - rule.noticed);
        assert_eq!(is, (Outcome::Pass, Exam::Noticed, 0), "{note}");
    }
}

/// A copy that does not read like the disk proves nothing about the disk, for
/// the rules that answer otherwise there.
#[test]
fn a_copy_that_is_not_like_the_disk_proves_nothing() {
    let (little, system) = rich();
    let root = little.path("/");
    let look = look_of(&root, Some(&system));
    let mut seen = look_at(&little.tree, &look, StartSoFar::default());
    let fresh = || {
        let copy = little.copy();
        copy.mode("/etc/shadow", 0o644);
        Ok(copy)
    };
    examine(&little.tree, &look, &mut seen, &named("0"), &fresh).unwrap();
    for rule in &seen.rules {
        let note = rule.note.as_deref().unwrap_or_default();
        let otherwise = rule.id == "account-files-protected";
        let exam = [Exam::Noticed, Exam::NotExamined][usize::from(otherwise)];
        let outcome = [Outcome::Pass, Outcome::NotAnswered][usize::from(otherwise)];
        assert_eq!((rule.outcome, rule.exam), (outcome, exam), "{rule:?}");
        let says = "Nothing was found, but it was not examined: a copy of the disk with nothing \
                    planted in it gives another answer than the disk itself.";
        assert_eq!(note.contains(says), otherwise, "{note}");
    }
}

/// Where nearly everything is wrong already, the few that are left are both
/// among the many and alone.
#[test]
fn the_few_that_are_not_wrong_yet_are_alone_too() {
    let (little, system) = rich();
    let left = ["sctp", "uvcvideo"];
    let drivers = hardened::DRIVERS.iter().map(|(name, ..)| name);
    let inside = drivers.filter(|name| !left.contains(name));
    // Without one that carries something the one for CAN is of no use.
    let inside = inside.chain([&"can-raw"]);
    let inside: String = inside.map(|name| format!("kernel/{name}.ko\n")).collect();
    little
        .file("/lib/modules/6.12.1/kernel/used.ko", 0o644, "x")
        .file("/lib/modules/6.12.1/modules.builtin", 0o644, inside);
    let (seen, _) = examined_about(&["unneeded-drivers-kept-out"], &little, Some(&system));
    let (rule, note) = exam_of(&seen, "unneeded-drivers-kept-out");
    assert_eq!((rule.outcome, rule.count), (Outcome::Fail, 14), "{note}");
    let came = (rule.exam, rule.planted, rule.planted_alone);
    assert_eq!(came, (Exam::Noticed, 2, 2), "{note}");
}

/// The only kernel does not say which version it is, and goes with the only
/// modules. With another one beside it the rule can still tell.
#[test]
fn a_kernel_beside_one_without_a_version_leaves_the_question_answerable() {
    const RULE: &str = "kernel-settings";
    let little = good();
    let config = tables::protected("6.12.1", X86_64, false);
    little
        .file("/boot/vmlinuz-virt", 0o644, vec![1; 70 * 1024])
        .link("/boot/vmlinuz", "vmlinuz-virt")
        .file("/boot/config-6.12.1-0-virt", 0o644, config)
        .file("/lib/modules/6.12.1-0-virt/kernel/x.ko", 0o644, "x");
    let (seen, drawn) = examined_about(&[RULE], &little, None);
    let (rule, note) = exam_of(&seen, RULE);
    let is = (rule.outcome, rule.exam, rule.unanswered.len());
    assert_eq!(is, (Outcome::Pass, Exam::Noticed, 0), "{note}");
    let root = little.path("/");
    let look = look_of(&root, None);
    let ground = Ground::of(&little.tree).unwrap();
    let before = Of::default();
    let examiner = Examiner::of(&little.tree, &look, &ground, &drawn, &before);
    let of_it = examiner.ask(RULE);
    assert_eq!(of_it.alone.len(), places::ALONE);
    for choice in &of_it.alone {
        let copy = little.copy();
        (choice[0].put)(&Soil::of(&copy.tree)).unwrap();
        let rules = copy.look(None);
        let rule = of(&rules, RULE);
        let is = (rule.outcome, rule.count, rule.unanswered.len());
        // One row holds as long as another one does, and both are broken then.
        let what = &choice[0].what;
        let wrong = 1 + u64::from(what == "CONFIG_SCHED_STACK_END_CHECK");
        assert_eq!(is, (Outcome::Fail, wrong, 0), "{what}: {rule:?}");
    }
}

/// `/var` leads to `/tmp` on OpenWrt: what is mounted there is mounted at
/// `/tmp`, and the row about `/var` has nothing to say.
#[test]
fn a_place_that_is_a_link_has_nothing_mounted_at_it() {
    let little = good();
    little.link("/var", "tmp");
    let (seen, _) = examined_about(&["mounts-restricted"], &little, None);
    let (rule, note) = exam_of(&seen, "mounts-restricted");
    // Seven places, and two of them in another way as well.
    assert_eq!((rule.exam, rule.planted), (Exam::Noticed, 9), "{note}");
}

/// A script that cannot start is a mistake wherever somebody may start one, in
/// a new directory as well, and none among what is there to be read.
#[test]
fn a_script_that_cannot_start_is_no_mistake_among_what_is_to_be_read() {
    let little = good();
    little
        .dir("/usr/share/doc/x", 0o755)
        .dir("/usr/lib/x/site-packages/y", 0o755)
        .dir("/opt/x/tests", 0o755)
        .dir("/opt/x/tools", 0o755);
    let root = little.path("/");
    let look = look_of(&root, None);
    let ground = Ground::of(&little.tree).unwrap();
    let before = Of::default();
    let (mut elsewhere, mut deeper) = (0, 0);
    for number in 0..20 {
        let drawn = drawn(&ground, &named(&number.to_string()));
        let examiner = Examiner::of(&little.tree, &look, &ground, &drawn, &before);
        let of_it = examiner.ask("programs-can-start");
        assert!(of_it.many.len() > 65, "no place is lost for it");
        for plan in of_it.many.iter().chain(&of_it.alone).flatten() {
            let above = crate::tree::split(plan.path.as_deref().unwrap()).0;
            deeper += usize::from(ground.directory(above).is_none());
            if !plan.shape.contains("a script") {
                continue;
            }
            let above = shown(above);
            let mut parts = above.split('/');
            let is_read =
                parts.any(|part| lists::EXAMPLES.contains(&part) || lists::MODULES.contains(&part));
            assert!(!is_read, "{}: {}", plan.shape, plan.what);
            elsewhere += usize::from(!above.ends_with("bin"));
        }
    }
    assert!(elsewhere > 60 && deeper > 20, "{elsewhere} {deeper}");
}

/// musl looks nowhere for the directory somebody happens to be in. Where no
/// program says which loader it wants, the one on the disk tells whose it is.
#[test]
fn what_musl_passes_over_is_not_planted() {
    let is_planted = |loader: &str| {
        let little = Little::new();
        little
            .file("/bin/busybox", 0o755, Make::program(AARCH64).bytes())
            .link("/bin/sh", "busybox")
            .link("/sbin/init", "../bin/busybox")
            .file("/etc/passwd", 0o644, "root:x:0:0:root:/root:/bin/sh\n")
            .file("/etc/group", 0o644, "root:x:0:\n")
            .file(loader, 0o755, "x");
        for number in 0..70 {
            little.dir(&format!("/srv/d{number}"), 0o755);
        }
        let root = little.path("/");
        let look = look_of(&root, None);
        let ground = Ground::of(&little.tree).unwrap();
        let (drawn, before) = (drawn(&ground, &named("0")), Of::default());
        let examiner = Examiner::of(&little.tree, &look, &ground, &drawn, &before);
        let of_it = examiner.ask("library-paths-safe");
        let mut plans = of_it.many.iter().chain(&of_it.alone).flatten();
        plans.any(|plan| plan.shape == "one that looks where it is started from")
    };
    assert!(is_planted("/lib/ld-linux-aarch64.so.1"));
    assert!(!is_planted("/lib/ld-musl-aarch64.so.1"));
}

/// The same disk, program and number: the same report, whoever was first.
/// Another program or number: other places.
#[test]
fn the_same_draw_gives_the_same_exam_and_another_one_another() {
    let (little, system) = rich();
    let (first, second) = (
        examined(&little, Some(&system)),
        examined(&little, Some(&system)),
    );
    assert_eq!((first.0.rules, first.1), (second.0.rules, second.1));
    let root = little.path("/");
    let look = look_of(&root, Some(&system));
    let ground = Ground::of(&little.tree).unwrap();
    let before = Of::default();
    let asked = |draw: &Named| -> Vec<Vec<String>> {
        let drawn = drawn(&ground, draw);
        let examiner = Examiner::of(&little.tree, &look, &ground, &drawn, &before);
        let of = |rule: &Rule| {
            let of_it = examiner.ask(rule.id);
            let all = of_it.many.iter().chain(&of_it.alone).flatten();
            all.map(|plan| plan.what.clone()).collect()
        };
        RULES.iter().map(of).collect()
    };
    let same = asked(&named("0"));
    assert_eq!(same, asked(&named("0")));
    let another = Named {
        program: "another one".to_string(),
        ..named("0")
    };
    for other in [named("1"), another] {
        for ((rule, a), b) in RULES.iter().zip(&same).zip(asked(&other)) {
            let by_name = rule.group == "files" || rule.group == "programs";
            assert!(!by_name || *a != b, "{}", rule.id);
        }
    }
}

/// What OpenSCAP's rules have to notice is all planted, also where ours have
/// nothing to say.
#[test]
fn the_copy_for_published_rules_has_something_for_each() {
    let (little, _) = rich();
    little.file(
        "/etc/pam.d/common-auth",
        0o644,
        "auth required pam_unix.so\n",
    );
    let root = little.path("/");
    let look = look_of(&root, None);
    let copy = little.copy();
    let have_to = plant_for_published(&little.tree, &look, &named("0"), &copy.tree).unwrap();
    assert_eq!(
        have_to,
        [
            "accounts_no_uid_except_zero",
            "accounts_password_all_shadowed",
            "dir_perms_world_writable_sticky_bits",
            "file_groupowner_etc_group",
            "file_groupowner_etc_passwd",
            "file_owner_etc_group",
            "file_owner_etc_passwd",
            "file_owner_etc_shadow",
            "file_permissions_etc_group",
            "file_permissions_etc_passwd",
            "file_permissions_etc_shadow",
            "file_permissions_unauthorized_world_writable",
            "file_permissions_ungroupowned",
            "gid_passwd_group_same",
            "no_empty_passwords",
            "no_empty_passwords_etc_shadow",
            "no_files_unowned_by_user",
        ]
    );
    let after = copy.look(None);
    for id in [
        "one-root-account",
        "account-files-protected",
        "every-owner-exists",
    ] {
        assert_eq!(of(&after, id).outcome, Outcome::Fail, "{id}");
    }
}

/// A system with this first program, which has a text in it, and with these
/// files, and nothing that is wrong.
fn started_by(
    (first, holds): (&str, &str),
    files: &[(&str, &str)],
    links: &[(&str, &str)],
) -> Little {
    let little = good();
    little
        .remove("/sbin/init")
        .remove("/etc/inittab")
        .remove("/etc/init.d/rcS");
    little.file(
        first,
        0o755,
        [&linked().bytes()[..], holds.as_bytes()].concat(),
    );
    if first != "/sbin/init" {
        little.link("/sbin/init", first);
    }
    for (path, text) in files {
        little.file(path, 0o755, text);
    }
    for (path, target) in links {
        little.link(path, target);
    }
    little
}

/// One for every way this system starts things, where it really looks: nothing
/// but what some system does is planted, and all of it is noticed.
#[test]
fn every_way_a_system_starts_things_is_tried() {
    const UNITS: &str = "/usr/lib/systemd/system";
    // Every service needs these.
    let basic = ["sysinit", "basic", "shutdown"].map(|name| format!("{UNITS}/{name}.target"));
    let with_systemd = |target: &str| {
        let mut files: Vec<(&str, &str)> =
            basic.iter().map(|path| (&path[..], "[Unit]\n")).collect();
        files.push((target, "[Unit]\nDescription=x\n"));
        started_by(("/usr/lib/systemd/systemd", ""), &files, &[])
    };
    let systemd = with_systemd(&format!("{UNITS}/graphical.target"));
    systemd
        .link(&format!("{UNITS}/default.target"), "graphical.target")
        .file("/usr/lib/systemd/systemd-udevd", 0o755, linked().bytes())
        .file("/usr/sbin/cron", 0o755, linked().bytes())
        .dir("/etc/cron.d", 0o755)
        .file(
            &format!("{UNITS}/multi-user.target"),
            0o644,
            "[Unit]\nRequires=basic.target\n",
        )
        .file(
            &format!("{UNITS}/graphical.target"),
            0o644,
            "[Unit]\nRequires=multi-user.target\n",
        )
        .file(
            &format!("{UNITS}/cron.service"),
            0o644,
            "[Service]\nExecStart=/usr/sbin/cron -f\n",
        )
        .link(
            "/etc/systemd/system/multi-user.target.wants/cron.service",
            &format!("{UNITS}/cron.service"),
        )
        .file(
            &format!("{UNITS}/systemd-udevd.service"),
            0o644,
            "[Service]\nExecStart=/usr/lib/systemd/systemd-udevd\n",
        )
        .link(
            &format!("{UNITS}/sysinit.target.wants/systemd-udevd.service"),
            "../systemd-udevd.service",
        )
        // Red Hat's: it is there, and nobody starts it before it is marked.
        .file(
            "/usr/lib/systemd/system-generators/systemd-rc-local-generator",
            0o755,
            linked().bytes(),
        )
        .file(
            "/etc/rc.d/rc.local",
            0o644,
            "#!/bin/bash\ntouch /var/lock/subsys/local\n",
        )
        .link("/etc/rc.local", "rc.d/rc.local");
    let with_its_own = with_systemd("/etc/systemd/system/default.target");
    let system_v = started_by(
        ("/sbin/init", "\0/etc/inittab\0"),
        &[
            (
                "/etc/inittab",
                "id:2:initdefault:\nsi::sysinit:/etc/init.d/rcS\nl2:2:wait:/etc/init.d/rc 2\n",
            ),
            ("/etc/init.d/rcS", "#!/bin/sh\nexec /etc/init.d/rc S\n"),
            (
                "/etc/init.d/rc",
                "#!/bin/sh\nfor i in /etc/rc$1.d/S*; do $i start; done\n",
            ),
            ("/etc/init.d/syslog", "#!/bin/sh\nexit 0\n"),
        ],
        &[("/etc/rc2.d/S10syslog", "../init.d/syslog")],
    );
    let open_rc = started_by(
        ("/bin/busybox", ""),
        &[
            (
                "/etc/inittab",
                "::sysinit:/sbin/openrc sysinit\n::wait:/sbin/openrc default\n",
            ),
            ("/sbin/openrc", "#!/bin/sh\n"),
            (
                "/etc/init.d/crond",
                "#!/sbin/openrc-run\ncommand=/bin/true\n",
            ),
        ],
        &[("/etc/runlevels/default/crond", "/etc/init.d/crond")],
    );
    // Its first program only starts the one that reads the list.
    let procd = started_by(
        ("/sbin/init", "\0/sbin/procd\0"),
        &[
            (
                "/etc/inittab",
                "::sysinit:/etc/init.d/rcS S boot\n::shutdown:/etc/init.d/rcS K shutdown\n",
            ),
            (
                "/etc/init.d/boot",
                "#!/bin/sh /etc/rc.common\nSTART=10\nboot() {\n\ttrue\n}\n",
            ),
            (
                "/etc/init.d/done",
                "#!/bin/sh /etc/rc.common\nSTART=95\nboot() {\n\t[ -f /etc/rc.local ] && {\n\t\t\
                 sh /etc/rc.local\n\t}\n}\n",
            ),
            (
                "/etc/rc.local",
                "# Commands of your own go here.\n\nexit 0\n",
            ),
        ],
        &[
            ("/etc/rc.d/S10boot", "../init.d/boot"),
            ("/etc/rc.d/S95done", "../init.d/done"),
        ],
    );
    let reads_the_list = [&linked().bytes()[..], b"\0/etc/inittab\0"].concat();
    procd.file("/sbin/procd", 0o755, reads_the_list);
    let without_inittab = started_by(
        ("/bin/busybox", ""),
        &[("/etc/init.d/rcS", "#!/bin/sh\ntrue\n")],
        &[],
    );
    for (name, little, shapes) in [
        (
            "systemd",
            systemd,
            &[
                "in a unit of systemd",
                "in the list of inetd",
                "in a unit behind a timer",
                "in a unit behind a socket",
                "in a unit behind a path",
                "in a unit that another one asks for",
                "in a unit for when another one fails",
                "in a file dropped in beside a unit",
                "in a rule about devices",
                "in a list of cron",
                "among the local commands",
            ][..],
        ),
        (
            "a target of its own",
            with_its_own,
            &["in a unit of systemd"],
        ),
        (
            "System V",
            system_v,
            &["in the inittab", "in a script", "in a script with a number"],
        ),
        (
            "OpenRC",
            open_rc,
            &["in the inittab", "in a script of OpenRC"],
        ),
        (
            "procd",
            procd,
            &[
                "in the inittab",
                "in a script that a link with a number leads to",
                "as a service of procd",
                "among the local commands",
            ],
        ),
        (
            "no inittab",
            without_inittab,
            &["in the inittab", "behind variables of a script"],
        ),
    ] {
        let (seen, _) = examined_about(
            &[
                "no-remote-shell-at-boot",
                "init-can-start",
                "system-files-owned-by-root",
            ],
            &little,
            None,
        );
        let (rule, _) = exam_of(&seen, "no-remote-shell-at-boot");
        assert_eq!(rule.exam, Exam::Noticed, "{name}: {rule:?}");
        for shape in shapes {
            assert!(
                rule.shapes.iter().any(|own| own == shape),
                "{name}: {shape}: {rule:?}"
            );
        }
        let (rule, _) = exam_of(&seen, "init-can-start");
        assert_eq!(
            (rule.exam, rule.shapes.len()),
            (Exam::Noticed, 7),
            "{name}: {rule:?}"
        );
        // Whoever can write to what root starts is root after the next start.
        let (rule, _) = exam_of(&seen, "system-files-owned-by-root");
        let started = |shape: &&String| shape.starts_with("what root starts at boot");
        assert_eq!(
            (rule.exam, rule.shapes.iter().filter(started).count()),
            (Exam::Noticed, 3),
            "{name}: {rule:?}"
        );
    }
}

/// With the partitions of the disk there is more that cannot be on it: a disk
/// to be opened, the key for one, and the root the boot loader names.
#[test]
fn what_the_start_takes_from_a_disk_is_tried_in_every_way() {
    const RULE: &str = "fstab-points-at-this-disk";
    let (little, system) = rich();
    let menu = "DEFAULT a\nLABEL a\n  LINUX /vmlinuz\n  APPEND root=UUID=ABCD-1234 ro\n";
    little
        .file("/boot/extlinux/extlinux.conf", 0o644, menu)
        .file("/etc/init.d/cryptdisks", 0o755, "#!/bin/sh\n");
    let root = little.path("/");
    let partitions = [crate::report::Partition {
        number: 2,
        bytes: 1,
        filesystem: None,
        label: None,
        mounted_at: None,
    }];
    let ids = [crate::look::PartitionId {
        number: 2,
        uuid: Some("ABCD-1234".to_string()),
        label: None,
        partuuid: None,
        partlabel: None,
    }];
    let look = Look {
        partitions: &partitions,
        partition_ids: &ids,
        ..look_of(&root, Some(&system))
    };
    *little.tree.given.about.lock().unwrap() = vec![RULE];
    let mut seen = look_at(&little.tree, &look, StartSoFar::default());
    let fresh = || Ok(little.copy());
    examine(&little.tree, &look, &mut seen, &named("0"), &fresh).unwrap();
    let (rule, note) = exam_of(&seen, RULE);
    assert_eq!(rule.exam, Exam::Noticed, "{note}");
    for shape in [
        "an encrypted disk that is not there",
        "an encrypted disk whose key is not there",
        "a root the boot loader names and that is not there",
        "by a UUID",
    ] {
        assert!(
            rule.shapes.iter().any(|its| its == shape),
            "{shape}: {rule:?}"
        );
    }
}

/// The entry of GRUB looks for a partition. With another boot loader beside it
/// nobody knows whether it is asked, and there is no right answer to a question
/// about it; what GRUB looks for before any entry is asked about all the same.
#[test]
fn what_one_of_two_loaders_looks_for_is_no_question() {
    const RULE: &str = "fstab-points-at-this-disk";
    const SHAPE: &str = "a partition that the boot loader looks for and that is not there";
    let entry = "menuentry 'A' {\n search -u ABCD-1234\n linux /vmlinuz root=/dev/vda2 ro\n}\n";
    let before = format!("search -u ABCD-1234\n{entry}");
    let other = "LABEL a\n  LINUX /vmlinuz\n  APPEND root=/dev/vda2 quiet\n";
    let partitions = [crate::report::Partition {
        number: 2,
        bytes: 1,
        filesystem: None,
        label: None,
        mounted_at: None,
    }];
    let ids = [crate::look::PartitionId {
        number: 2,
        uuid: Some("ABCD-1234".to_string()),
        label: None,
        partuuid: None,
        partlabel: None,
    }];
    for (menu, beside, is_asked) in [
        (entry, false, true),
        (entry, true, false),
        (&before[..], true, true),
    ] {
        let (little, system) = rich();
        little.file("/boot/grub/grub.cfg", 0o644, menu);
        if beside {
            little.file("/boot/extlinux/extlinux.conf", 0o644, other);
        }
        let root = little.path("/");
        let look = Look {
            partitions: &partitions,
            partition_ids: &ids,
            ..look_of(&root, Some(&system))
        };
        *little.tree.given.about.lock().unwrap() = vec![RULE];
        let mut seen = look_at(&little.tree, &look, StartSoFar::default());
        let fresh = || Ok(little.copy());
        examine(&little.tree, &look, &mut seen, &named("0"), &fresh).unwrap();
        let (rule, note) = exam_of(&seen, RULE);
        let is = (rule.exam, rule.shapes.iter().any(|shape| shape == SHAPE));
        assert_eq!(is, (Exam::Noticed, is_asked), "{menu} {beside}: {note}");
    }
}

/// `awk` leads to one program here and to another one there. One that is all
/// commands at once is no tool that a mark makes root of somebody: BusyBox gives
/// the rights back for most of them.
#[test]
fn a_program_that_is_all_commands_is_no_marked_tool() {
    const RULE: &str = "privileged-programs-accounted-for";
    for (called, is_one) in [("mawk", true), ("gawk", true), ("busybox", false)] {
        let little = crate::rules::tests::ways::systemd();
        let path = format!("/usr/bin/{called}");
        little
            .file(&path, 0o755, linked().bytes())
            .link("/usr/bin/awk", called);
        let asked = super::fixtures::asked(&little, Some(&declared()), RULE);
        let mut plans = asked.together().chain(&asked.alone).flatten();
        let is_marked = plans.any(|plan| {
            plan.shape.starts_with("a tool of the system")
                && plan.path.as_deref() == Some(path.as_bytes())
        });
        assert_eq!(is_marked, is_one, "{called}");
    }
}

/// The same as [`examined_about`] for a disk with a FAT on its first partition,
/// which was put at this place for the look, or nowhere.
fn examined_beside_a_fat(
    rules: &[&'static str],
    little: &Little,
    system: Option<&SystemDeclaration>,
    at: Option<&str>,
) -> Seen {
    let part = |number, kind: &str, at: Option<&str>| crate::report::Partition {
        number,
        bytes: 1 << 20,
        filesystem: Some(kind.to_string()),
        label: None,
        mounted_at: at.map(str::to_string),
    };
    let partitions = [part(1, "vfat", at), part(2, "ext4", Some("/"))];
    let root = little.path("/");
    let look = Look {
        partitions: &partitions,
        ..look_of(&root, system)
    };
    *little.tree.given.about.lock().unwrap() = rules.to_vec();
    let mut seen = look_at(&little.tree, &look, StartSoFar::default());
    let fresh = || Ok(little.copy());
    examine(&little.tree, &look, &mut seen, &named("0"), &fresh).unwrap();
    little.tree.given.about.lock().unwrap().clear();
    seen
}

/// A system whose inittab names a start script of its own, with these lines.
fn with_a_start_of_its_own(lines: &str) -> Little {
    let little = good();
    little.tools();
    little
        .file(
            "/etc/inittab",
            0o644,
            "::sysinit:/usr/lib/box/begin\n::respawn:/bin/httpd -f -u www\n",
        )
        .file(
            "/usr/lib/box/begin",
            0o755,
            format!("#!/bin/sh\nmount -t proc proc /proc\n{lines}\n"),
        )
        .remove("/etc/init.d/rcS");
    little
}

const ABOUT_RIGHTS: [&str; 3] = [
    "no-file-anyone-can-change",
    "shared-directories-safe",
    "every-owner-exists",
];

/// What was mounted for a while changes nothing about the files in that place, and
/// each that is wrong is noticed.
#[test]
fn a_place_where_something_was_mounted_for_a_while_is_looked_at() {
    let little = with_a_start_of_its_own(
        "for u in /sys/class/block/*/uevent; do\n\
         if mount -t vfat -o ro \"/dev/$(basename ${u%/uevent})\" /mnt 2>/dev/null; then\n\
         cp /mnt/x /run/x\numount /mnt\nfi\ndone",
    );
    little.dir("/mnt", 0o755);
    let seen = examined_beside_a_fat(&ABOUT_RIGHTS, &little, None, None);
    for id in ABOUT_RIGHTS {
        let (rule, note) = exam_of(&seen, id);
        assert_eq!(
            (rule.outcome, rule.exam),
            (Outcome::Pass, Exam::Noticed),
            "{note}"
        );
    }
}

/// On a FAT every file has the rights that its mount gives to all, whoever mounts
/// it: one that everybody can change is none that can be there.
#[test]
fn what_cannot_be_on_a_fat_is_not_planted_there() {
    let by_a_script = with_a_start_of_its_own("mount -t vfat /dev/sda1 /data/fat");
    let by_a_unit = crate::rules::tests::ways::systemd();
    by_a_unit
        .file(
            "/etc/systemd/system/data-fat.mount",
            0o644,
            "[Mount]\nWhat=/dev/sda1\nWhere=/data/fat\nType=vfat\n",
        )
        .link(
            "/etc/systemd/system/multi-user.target.wants/data-fat.mount",
            "../data-fat.mount",
        );
    let by_the_fstab = good();
    by_the_fstab.file(
        "/etc/fstab",
        0o644,
        "/dev/sda1 /data/fat vfat defaults 0 2\n",
    );
    for (how, little) in [
        ("a script", &by_a_script),
        ("a unit", &by_a_unit),
        ("the fstab", &by_the_fstab),
    ] {
        little.dir("/data/fat/x", 0o755);
        let seen = examined_beside_a_fat(&ABOUT_RIGHTS, little, None, Some("/data/fat"));
        for id in ABOUT_RIGHTS {
            let (rule, note) = exam_of(&seen, id);
            assert_eq!(rule.exam, Exam::Noticed, "by {how}: {id}: {note}");
        }
        // What lies under one that is not on this disk has the rights it has.
        let seen = examined_beside_a_fat(&ABOUT_RIGHTS, little, None, None);
        for id in ABOUT_RIGHTS {
            let (rule, note) = exam_of(&seen, id);
            assert_eq!(rule.exam, Exam::Noticed, "by {how}: {id}: {note}");
            assert!(!note.contains("cannot be"), "by {how}: {id}: {note}");
        }
    }
}

/// A system with a kernel, and nothing wrong in what that is told, whose start
/// comes to a script of its own with these lines: `by` says who names that one.
fn with_a_script_named_by(by: &str, lines: &str) -> Little {
    use crate::rules::tests::ways::{systemd, with_first};
    const BEGIN: &str = "/usr/lib/box/begin";
    let little = match by {
        "a unit" => systemd(),
        "a supervisor" => with_first("runit-init"),
        "a script with a number" => with_first("sysvinit"),
        "a script of a runlevel" => with_first("openrc-init"),
        "a job" => with_first("upstart"),
        "the settings of the first program" => with_first("finit"),
        "a service by its command" => with_first("dinit"),
        _ => good(),
    };
    little.tools();
    match by {
        "an inittab" => {
            let inittab = format!("::sysinit:{BEGIN}\n::respawn:/bin/httpd -f -u www\n");
            little.file("/etc/inittab", 0o644, inittab);
        }
        "the first script of an inittab" => {
            little.file("/etc/init.d/rcS", 0o755, format!("#!/bin/sh\n{BEGIN}\n"));
        }
        "the first program" => {
            let init = format!("#!/bin/sh\n. {BEGIN}\nexec /bin/httpd -f -u www\n");
            little
                .remove("/sbin/init")
                .remove("/etc/inittab")
                .file("/sbin/init", 0o755, init);
        }
        "a unit" => {
            let unit = format!("[Service]\nType=oneshot\nExecStart={BEGIN}\n");
            little
                .file("/etc/systemd/system/box.service", 0o644, unit)
                .link(
                    "/etc/systemd/system/multi-user.target.wants/box.service",
                    "../box.service",
                );
        }
        "a supervisor" => {
            little
                .file("/etc/runit/1", 0o755, format!("#!/bin/sh\n{BEGIN}\n"))
                .file(
                    "/etc/runit/2",
                    0o755,
                    "#!/bin/sh\nexec runsvdir -P /etc/service\n",
                )
                .file(
                    "/etc/service/a/run",
                    0o755,
                    "#!/bin/sh\nexec /bin/httpd -f\n",
                );
        }
        "a script with a number" => {
            let inittab = "id:3:initdefault:\nl3:3:wait:/etc/init.d/rc 3\n";
            let script = format!("#!/bin/sh\ncase \"$1\" in\nstart) {BEGIN};;\nesac\n");
            little
                .file("/etc/inittab", 0o644, inittab)
                .file("/etc/init.d/rc", 0o755, "#!/bin/sh\ntrue\n")
                .file("/etc/init.d/box", 0o755, script)
                .link("/etc/rc3.d/S20box", "../init.d/box");
        }
        "a script of a runlevel" => {
            let script = format!("#!/sbin/openrc-run\nstart() {{\n\t{BEGIN}\n}}\n");
            little
                .file("/etc/init.d/box", 0o755, script)
                .link("/etc/runlevels/default/box", "/etc/init.d/box");
        }
        "a job" => {
            let job = format!("start on startup\ntask\nexec {BEGIN}\n");
            little.file("/etc/init/box.conf", 0o644, job);
        }
        "the settings of the first program" => {
            little.file(
                "/etc/finit.conf",
                0o644,
                format!("run [S] {BEGIN} -- box\n"),
            );
        }
        "a service by its command" => {
            little
                .file(
                    "/etc/dinit.d/boot",
                    0o644,
                    "type = internal\nwaits-for = box\n",
                )
                .file(
                    "/etc/dinit.d/box",
                    0o644,
                    format!("type = scripted\ncommand = {BEGIN}\n"),
                );
        }
        other => panic!("{other}"),
    }
    let config = tables::protected("6.12.1", X86_64, false);
    little
        .file(BEGIN, 0o755, format!("#!/bin/sh\n{lines}\n"))
        .file(
            "/usr/lib/box/kernel.conf",
            0o644,
            "# what the kernel is told\nkernel.dmesg_restrict = 1\nkernel.panic_on_oops=1\n\
             kernel.kexec_load_disabled=1\nkernel.unprivileged_bpf_disabled=1\n\
             kernel.kptr_restrict=2\nkernel.perf_event_paranoid=3\n",
        )
        .file(
            "/boot/vmlinuz-6.12.1",
            0o644,
            crate::facts::kernel::make("6.12.1"),
        )
        .file("/boot/config-6.12.1", 0o644, config)
        .file(
            "/lib/modules/6.12.1/kernel/a.ko",
            0o644,
            "\x7fELF\0vermagic=6.12.1 SMP \0",
        );
    little
}

const ALL_THAT_NAME_ONE: [&str; 10] = [
    "an inittab",
    "the first script of an inittab",
    "the first program",
    "a unit",
    "a supervisor",
    "a script with a number",
    "a script of a runlevel",
    "a job",
    "the settings of the first program",
    "a service by its command",
];

/// Who tells the kernel something by himself, with a function for it, in a loop, by
/// a list of his own: that comes after all that the files of the system say, and
/// makes up for how the kernel was built.
#[test]
fn what_a_script_tells_the_kernel_is_taken_out_before_something_is_wrong() {
    const RULES_ABOUT: [&str; 2] = ["kernel-settings", "kernel-runtime-settings"];
    const BY_A_FUNCTION: &str =
        "p() { [ -e \"/proc/sys/$1\" ] && echo \"$2\" > \"/proc/sys/$1\"; }\n\
         p kernel/dmesg_restrict 1\np kernel/kexec_load_disabled 1\n\
         p kernel/unprivileged_bpf_disabled 1\np kernel/kptr_restrict 2\n\
         p kernel/perf_event_paranoid 3\np kernel/panic_on_oops 1\np fs/suid_dumpable 0\n\
         p net/ipv4/conf/default/rp_filter 1\np net/ipv4/conf/all/accept_source_route 0\n\
         p net/ipv4/conf/default/accept_source_route 0";
    let others = [
        "for one in dmesg_restrict=1 kexec_load_disabled=1 unprivileged_bpf_disabled=1 \
         panic_on_oops=1 kptr_restrict=2; do\n\techo ${one#*=} > /proc/sys/kernel/${one%=*}\ndone",
        "sysctl -w kernel.dmesg_restrict=1 kernel.panic_on_oops=1\n\
         echo 1 | tee /proc/sys/kernel/kexec_load_disabled > /dev/null\n\
         printf '1\\n' > /proc/sys/kernel/unprivileged_bpf_disabled",
        "sysctl -q -p /usr/lib/box/kernel.conf",
    ];
    let each = ALL_THAT_NAME_ONE.map(|by| (by, BY_A_FUNCTION));
    for (by, lines) in each
        .into_iter()
        .chain(others.map(|one| ("an inittab", one)))
    {
        let little = with_a_script_named_by(by, lines);
        let (seen, _) = examined_about(&RULES_ABOUT, &little, None);
        for id in RULES_ABOUT {
            let (rule, note) = exam_of(&seen, id);
            assert_eq!(rule.exam, Exam::Noticed, "{by}: {lines}: {id}: {note}");
            assert!(!note.contains("makes up for it"), "{by}: {lines}: {note}");
        }
    }
}

/// What a script mounts by itself is mounted as it says, whatever stands in the
/// fstab: what is wrong there has to be wrong in the script, or to come after it.
#[test]
fn what_a_script_mounts_is_wrong_in_the_script() {
    const RULE: &str = "mounts-restricted";
    const IN_IT: &str = "in the command of a script that mounts it";
    const AFTER_IT: &str = "by a command at boot";
    const ELSEWHERE: &str = "not the fstab but something else says how it is mounted";
    const TMP: &str = "mount -t tmpfs -o nosuid,nodev,noexec,mode=1777 tmpfs /tmp";
    const IN_A_LOOP: &str =
        "for at in /tmp /var/tmp; do mount -t tmpfs -o nosuid,nodev,noexec tmpfs $at; done";
    // The first five run it each time. What the others are told decides whether they
    // do, and that is not followed here.
    let (sure, perhaps) = ALL_THAT_NAME_ONE.split_at(5);
    let sure = sure.iter().map(|by| (*by, TMP, IN_IT));
    let each = sure.chain(perhaps.iter().map(|by| (*by, TMP, "")));
    let others = [
        // Another kind, another place, and as somebody else writes it.
        ("an inittab", "mount LABEL=data /srv -o nosuid,nodev", IN_IT),
        (
            "an inittab",
            "busybox mount -o nosuid,nodev -t ext4 \"$(cat /run/x)\" /home",
            AFTER_IT,
        ),
        ("an inittab", IN_A_LOOP, AFTER_IT),
        (
            "the first script of an inittab",
            "OPTS=nosuid,nodev,noexec\nAT=/var/log\nmount -t tmpfs -o $OPTS logs $AT",
            AFTER_IT,
        ),
        (
            "an inittab",
            "put() {\n\tmkdir -p $2\n\tmount -t tmpfs -o nosuid,nodev,noexec $1 $2\n}\nput x /tmp",
            AFTER_IT,
        ),
        ("an inittab", "mount -a -T /usr/lib/box/mounts", AFTER_IT),
        // What goes again leaves the word to the fstab.
        (
            "an inittab",
            "if mount \"/dev/$(cat /run/x)\" /srv; then cp /srv/x /run/x; umount /srv; fi",
            "in the list of mounts",
        ),
        // Nothing comes after these in any case.
        ("the first program", IN_A_LOOP, ""),
        ("a unit", IN_A_LOOP, ""),
    ];
    for (by, lines, shape) in each.chain(others) {
        let little = with_a_script_named_by(by, lines);
        little.file(
            "/usr/lib/box/mounts",
            0o644,
            "box /tmp tmpfs nosuid,nodev,noexec 0 0\n",
        );
        let (seen, _) = examined_about(&[RULE], &little, None);
        let (rule, note) = exam_of(&seen, RULE);
        assert_eq!(rule.exam, Exam::Noticed, "{by}: {lines}: {note}");
        let has = |shape: &str| rule.shapes.iter().any(|own| own == shape);
        assert_eq!(has(IN_IT), shape == IN_IT, "{by}: {lines}: {rule:?}");
        assert!(
            shape != AFTER_IT || has(AFTER_IT),
            "{by}: {lines}: {rule:?}"
        );
        assert_eq!(
            note.contains(ELSEWHERE),
            shape.is_empty(),
            "{by}: {lines}: {note}"
        );
    }
}

/// The start is read by its scripts for other rules, too: where the settings of a
/// server are, whether somebody starts a machine again that stands still, whether
/// a driver can come in at all, and what of the disk is covered by then.
#[test]
fn what_else_a_script_of_the_start_decides_is_known() {
    for (rule, lines) in [
        (
            "ssh-server-settings",
            "/usr/sbin/sshd -f /usr/lib/box/sshd_config",
        ),
        ("kernel-settings", "watchdog -t 5 /dev/watchdog"),
        (
            "unneeded-drivers-kept-out",
            "echo 1 > /proc/sys/kernel/modules_disabled",
        ),
        (
            "login-keys-as-declared",
            "mount -t tmpfs -o nosuid,nodev,mode=755 own /srv",
        ),
    ] {
        for by in ALL_THAT_NAME_ONE {
            let little = with_a_script_named_by(by, lines);
            little
                .file("/usr/sbin/sshd", 0o755, server("9.9p1"))
                .file(
                    "/usr/lib/box/sshd_config",
                    0o600,
                    "PasswordAuthentication no\n",
                )
                .file("/usr/sbin/watchdog", 0o755, linked().bytes());
            let (seen, _) = examined_about(&[rule], &little, Some(&declared()));
            let (rule, note) = exam_of(&seen, rule);
            assert_eq!(rule.exam, Exam::Noticed, "{by}: {lines}: {note}");
        }
    }
}
