use super::*;
use crate::little::Little;

fn there(found: &str) -> Result<Vec<u8>, Nowhere> {
    Ok(found.as_bytes().to_vec())
}

fn missing(at: &str) -> Result<Vec<u8>, Nowhere> {
    Err(Nowhere::Missing(at.as_bytes().to_vec()))
}

#[test]
fn a_link_never_leads_out_of_the_root() {
    let little = Little::new();
    little
        .file("/etc/passwd", 0o644, "inside")
        .link("/etc/up", "../../../../../../etc/passwd")
        .link("/etc/absolute", "/etc/passwd")
        .link("/etc/through", "/usr/../../etc/up")
        .dir("/usr", 0o755)
        .link("/etc/gone", "/etc/hostname-of-this-machine")
        .link("/etc/kernel", "/proc/version")
        .link("/etc/self", "/proc/../etc/passwd")
        .dir("/proc", 0o555);
    // As if the reader had /proc mounted below the root.
    little.file("/proc/version", 0o444, "outside");
    let tree = &little.tree;
    for path in ["/etc/up", "/etc/absolute", "/etc/through", "/etc/self"] {
        assert_eq!(
            tree.resolve(path.as_bytes()),
            there("/etc/passwd"),
            "{path}"
        );
        assert_eq!(
            tree.read(path.as_bytes(), 100),
            Found::There(b"inside".to_vec()),
            "{path}"
        );
    }
    assert_eq!(
        tree.resolve(b"/etc/gone"),
        missing("/etc/hostname-of-this-machine")
    );
    assert_eq!(tree.resolve(b"/etc/kernel"), missing("/proc/version"));
    assert!(matches!(tree.read(b"/etc/kernel", 100), Found::Unread(why) if why.contains("link")));
    assert_eq!(tree.resolve(b"/proc/version"), missing("/proc/version"));
    assert_eq!(tree.resolve(b"/.."), there("/"));
    assert_eq!(tree.resolve(b"/etc/../../usr/."), there("/usr"));
}

#[test]
fn links_in_a_circle_come_to_an_end() {
    let little = Little::new();
    little.dir("/a", 0o755);
    little.link("/a/b", "/a/c").link("/a/c", "b");
    assert_eq!(little.tree.resolve(b"/a/b/x"), Err(Nowhere::Loop));
    // Forty are followed, one more is not.
    little.file("/end", 0o644, "");
    let mut before = "/end".to_string();
    for number in 0..41 {
        let name = format!("/l{number}");
        little.link(&name, &before);
        before = name;
    }
    assert_eq!(little.tree.resolve(b"/l39"), there("/end"));
    assert_eq!(little.tree.resolve(b"/l40"), Err(Nowhere::Loop));
}

#[test]
fn a_place_need_not_be_there() {
    let little = Little::new();
    little.dir("/usr/bin", 0o755).link("/bin", "usr/bin");
    assert_eq!(little.tree.place(b"/bin/new"), there("/usr/bin/new"));
    assert_eq!(
        little.tree.placed(b"/bin/new"),
        Some(b"/usr/bin/new".to_vec())
    );
    assert_eq!(little.tree.place(b"/none/new"), missing("/none"));
    assert_eq!(little.tree.placed(b"/none/new"), None);
}

#[test]
fn only_regular_files_are_read() {
    let little = Little::new();
    little
        .file("/big", 0o644, vec![b'x'; 11])
        .file("/just", 0o644, vec![b'x'; 10])
        .dir("/dir", 0o755)
        .pipe("/pipe");
    let read = |path: &str| little.tree.read(path.as_bytes(), 10);
    assert!(matches!(read("/big"), Found::Unread(why) if why.contains("larger")));
    assert!(matches!(read("/just"), Found::There(bytes) if bytes.len() == 10));
    assert!(matches!(read("/dir"), Found::Unread(why) if why.contains("regular")));
    // Opening it would wait for ever.
    assert!(matches!(read("/pipe"), Found::Unread(why) if why.contains("regular")));
    assert_eq!(read("/none"), Found::Absent);
}

#[test]
fn patterns_are_filled_in() {
    let little = Little::new();
    little
        .file("/etc/ssh/a.conf", 0o644, "")
        .file("/etc/ssh/b.conf", 0o644, "")
        .file("/etc/ssh/.c.conf", 0o644, "")
        .file("/etc/two/a.conf", 0o644, "");
    let shown: Vec<String> = little
        .tree
        .glob(b"/etc/*/*.conf", &mut Vec::new())
        .iter()
        .map(|path| shown(path))
        .collect();
    assert_eq!(
        shown,
        ["/etc/ssh/a.conf", "/etc/ssh/b.conf", "/etc/two/a.conf"]
    );
    assert_eq!(
        little.tree.glob(b"/etc/ssh/a.conf", &mut Vec::new()).len(),
        1
    );
    assert!(little
        .tree
        .glob(b"/etc/ssh/none", &mut Vec::new())
        .is_empty());
}

#[test]
fn the_walk_sees_every_entry_once() {
    let little = Little::new();
    little
        .file("/etc/passwd", 0o644, "12345")
        .link("/etc/root", "/")
        .file("/proc/1/environ", 0o444, "not the disk's")
        .file("/dev/sda", 0o666, "nor this")
        .dir("/private", 0o700)
        .file("/private/open", 0o666, "x")
        .pipe("/pipe");
    std::fs::hard_link(little.path("/etc/passwd"), little.path("/etc/same")).unwrap();
    let walk = walk(&little.tree);
    let shown: Vec<String> = walk.entries.iter().map(|e| shown(&e.path)).collect();
    assert_eq!(
        shown,
        [
            "/",
            "/dev",
            "/etc",
            "/etc/passwd",
            "/etc/root",
            "/etc/same",
            "/pipe",
            "/private",
            "/private/open",
            "/proc",
        ]
    );
    assert_eq!((walk.files, walk.directories, walk.bytes), (5, 5, 6));
    assert_eq!((walk.unseen.len(), walk.left_out.len()), (0, 0));
    for entry in &walk.entries {
        assert_eq!(entry.reachable, entry.path != b"/private/open");
    }
}

#[test]
fn an_entry_is_found_by_its_path() {
    let little = Little::new();
    // `-` sorts before the slash.
    little
        .file("/a/x", 0o644, "")
        .file("/a-b/y", 0o644, "")
        .file("/a.b", 0o644, "");
    let walk = walk(&little.tree);
    for (index, entry) in walk.entries.iter().enumerate() {
        assert_eq!(walk.find(&entry.path), Some(index), "{entry:?}");
    }
    assert_eq!(walk.find(b"/a/z"), None);
}

#[test]
fn what_is_written_at_the_start_is_not_read_from_the_disk() {
    let little = Little::new();
    little
        .file("/etc/a", 0o644, "before")
        .link("/etc/l", "a")
        .file("/etc/d/b", 0o644, "")
        .dir("/usr/etc", 0o755)
        .link("/usr/e", "etc");
    let tree = &little.tree;
    let later = |copy_of: Option<&str>| Later {
        why: "is written by a test".to_string(),
        by: "a test".to_string(),
        then: copy_of.map(|path| Then::Copy(path.as_bytes().to_vec())),
    };
    let other = ["/etc/a", "/etc/d", "/usr/etc/new/c"];
    tree.is_other_later(
        other
            .map(|path| (path.as_bytes().to_vec(), later(None)))
            .into(),
    );
    for path in ["/etc/a", "/etc/l", "/etc/d/b", "/usr/e/new/c"] {
        let mut unseen = Vec::new();
        assert_eq!(tree.says(path.as_bytes(), 100, &mut unseen), None);
        assert!(unseen[0].contains("by a test"), "{path}: {unseen:?}");
    }
    assert_eq!(tree.list(b"/etc"), [&b"a"[..], b"d", b"l"]);
    // What is taken away is not known only where something is.
    let gone = Later {
        then: Some(Then::Gone),
        ..later(None)
    };
    tree.is_other_later([(b"/etc/d".to_vec(), gone)].into());
    assert!(matches!(tree.read(b"/etc/d/b", 100), Found::Unread(_)));
    assert_eq!(tree.read(b"/etc/d/c", 100), Found::Absent);
    // A copy of a directory has the names in it that this one has.
    tree.is_other_later([(b"/etc/new".to_vec(), later(Some("/etc")))].into());
    let found = tree.glob(b"/etc/n*", &mut Vec::new());
    assert_eq!(found, [b"/etc/new"]);
    let found = tree.glob(b"/etc/new/*/*", &mut Vec::new());
    assert_eq!(found, [b"/etc/new/d/b"]);
    assert!(matches!(tree.read(b"/etc/l", 100), Found::There(_)));
    assert_eq!(tree.place_to_be(b"/etc/a/x"), None);
}

/// Links, copies and texts: what the disk tells of them is read as it will be.
#[test]
fn what_is_linked_copied_or_written_at_the_start_is_read_where_it_comes_from() {
    let little = Little::new();
    little
        .file("/usr/share/a", 0o755, "the target")
        .file("/usr/share/d/b", 0o640, "in a directory")
        .file("/etc/old", 0o600, "before")
        .link("/etc/by-a-link", "new");
    let tree = &little.tree;
    let bytes = |text: &str| text.as_bytes().to_vec();
    let link = |to: &str| Then::Link(bytes(to));
    let known = [
        ("/etc/new", Some(link("/etc/../usr/share/a"))),
        ("/etc/chain", Some(link("/etc/by-a-link"))),
        ("/etc/old", Some(link("/usr/share/a"))),
        ("/etc/gone", Some(link("/usr/share/none"))),
        ("/etc/there-then", Some(link("/run/x"))),
        ("/etc/no/directory/yet", Some(link("/run/x"))),
        ("/etc/round", Some(link("/etc/about"))),
        ("/etc/about", Some(link("/etc/round"))),
        ("/etc/deeper", Some(link("/etc/deeper/still"))),
        ("/etc/d", Some(link("/usr/share/d"))),
        ("/etc/copy", Some(Then::Copy(bytes("/usr/share/d")))),
        ("/etc/copy/c", Some(Then::Says(bytes("beside it"), 0o604))),
        ("/etc/copy/b2", None),
    ];
    let known = known.map(|(path, then)| {
        let (why, by) = ("is written by a test".to_string(), "a test".to_string());
        (bytes(path), Later { why, by, then })
    });
    tree.is_other_later(known.into());
    let says = |path: &str| match tree.read(path.as_bytes(), 100) {
        Found::There(text) => String::from_utf8(text).unwrap(),
        Found::Absent => "absent".to_string(),
        Found::Unread(why) => why,
    };
    for (path, text) in [
        ("/etc/new", "the target"),
        ("/etc/by-a-link", "the target"),
        ("/etc/chain", "the target"),
        ("/etc/old", "the target"),
        ("/etc/d/b", "in a directory"),
        ("/etc/copy/b", "in a directory"),
        ("/etc/copy/c", "beside it"),
        ("/etc/copy/none", "absent"),
        ("/etc/copy/b2", "`/etc/copy/b2` is written by a test"),
    ] {
        assert_eq!(says(path), text, "{path}");
    }
    // Led nowhere, like a link that is there already.
    assert!(says("/etc/gone").contains("which is not on this disk"));
    assert!(says("/etc/there-then").contains("`/run/x`"));
    let mut unseen = Vec::new();
    for path in ["/etc/gone", "/etc/round", "/etc/deeper"] {
        assert_eq!(tree.says(path.as_bytes(), 100, &mut unseen), None);
    }
    assert_eq!(unseen, [""; 0]);
    for path in ["/etc/there-then", "/etc/no/directory/yet"] {
        assert_eq!(tree.says(path.as_bytes(), 100, &mut unseen), None);
        assert!(unseen.pop().unwrap().contains("`/run/x`"), "{path}");
    }
    // Where it is, and what it is like.
    let stat = |path: &str| {
        let (real, meta) = tree.stat(path.as_bytes()).unwrap();
        (shown(&real), meta.mode)
    };
    assert_eq!(stat("/etc/chain"), ("/usr/share/a".to_string(), 0o755));
    assert_eq!(stat("/etc/copy/c"), ("/etc/copy/c".to_string(), 0o604));
    assert_eq!(tree.link(b"/etc/d"), Some(bytes("/usr/share/d")));
    // The names, also for a pattern.
    assert_eq!(tree.list(b"/etc/d"), [b"b"]);
    assert_eq!(tree.list(b"/etc/copy"), [&b"b"[..], b"b2", b"c"]);
    let found = tree.glob(b"/etc/[cd]*/*", &mut Vec::new());
    let found: Vec<String> = found.iter().map(|path| shown(path)).collect();
    assert_eq!(
        found,
        ["/etc/copy/b", "/etc/copy/b2", "/etc/copy/c", "/etc/d/b"]
    );
}

/// Other systems do not take such a name.
#[cfg(target_os = "linux")]
#[test]
fn a_name_that_is_no_text_is_seen_too() {
    let little = Little::new();
    little.file_named(b"/etc/\xff\n", 0o644, b"");
    let walk = walk(&little.tree);
    assert_eq!(shown(&walk.entries[2].path), "/etc/\\xff\\n");
}

#[test]
fn a_walk_that_ends_early_says_so() {
    let little = Little::new();
    for number in 0..10 {
        little.file(&format!("/f{number}"), 0o644, "");
    }
    let walk = walk_up_to(&little.tree, 5);
    assert_eq!(walk.entries.len(), 5);
    assert!(walk.unseen[0].contains("more than 5"), "{:?}", walk.unseen);
}

/// Not what a test says of a file, but what the file system keeps beside it.
#[cfg(target_os = "linux")]
#[test]
fn a_list_and_capabilities_are_read_from_the_file_system() {
    use crate::facts::access::{make, List};
    use std::os::unix::ffi::OsStrExt;
    let scratch = crate::little::Scratch::new();
    let path = scratch.0.join("file");
    std::fs::write(&path, "x").unwrap();
    let tree = Tree::at(&scratch.0);
    assert_eq!(tree.access_list(b"/file"), Ok(None));
    assert_eq!(tree.capabilities(b"/file"), Ok(None));
    assert!(tree.capabilities(b"/none").is_err());
    let set = |name: &std::ffi::CStr, value: &[u8]| {
        let path = std::ffi::CString::new(path.as_os_str().as_bytes()).unwrap();
        // SAFETY: both names end with NUL, and the value has the length given.
        let done = unsafe {
            libc::setxattr(
                path.as_ptr(),
                name.as_ptr(),
                value.as_ptr().cast(),
                value.len(),
                0,
            )
        };
        done == 0
    };
    // Not every file system a test runs on keeps one, and only root gives
    // capabilities.
    let list = make(0o640, &[(true, 1000, 6)], 6);
    if set(c"system.posix_acl_access", &list) {
        let read = tree.access_list(b"/file").unwrap().unwrap();
        assert_eq!(List::read(&read), List::read(&list));
        // The mode shows no more than the most that anybody on it gets.
        assert_eq!(tree.entry(b"/file").unwrap().mode & 0o070, 0o060);
    }
    let raw = [&[1u8, 0, 0, 2][..], &(1u32 << 13).to_le_bytes(), &[0; 12]].concat();
    if set(c"security.capability", &raw) {
        assert_eq!(tree.capabilities(b"/file"), Ok(Some(raw)));
    }
}

/// A walk through a copy that takes what was not touched from an earlier one
/// finds what a whole one finds.
#[test]
fn a_second_walk_finds_the_same_as_a_whole_one() {
    let little = Little::new();
    little
        .file("/a/b/c", 0o644, "x")
        .file("/a/b-", 0o644, "x")
        .file("/a/shut/in/x", 0o644, "x")
        .mode("/a/shut", 0o700)
        .file("/srv/odd/unseen", 0o644, "x")
        .unreadable("/srv/odd")
        .file("/srv/www/x", 0o644, "x")
        .file("/usr/lib/x/y", 0o644, "x");
    let first = walk(&little.tree);
    let known = Known::of(&first, Vec::new());
    let said = |walk: &Walk| -> Vec<(Vec<u8>, u32, u64, bool)> {
        let one = |e: &Entry| (e.path.clone(), e.meta.mode, e.meta.size, e.reachable);
        walk.entries
            .iter()
            .filter(|e| e.meta.is_file())
            .map(one)
            .collect()
    };
    type Change = fn(&Little);
    let changes: [(&[&str], Change); 6] = [
        (&["/usr/lib/x/new"], |copy| {
            copy.file("/usr/lib/x/new", 0o666, "");
        }),
        (&["/srv/odd/new"], |copy| {
            copy.file("/srv/odd/new", 0o666, "");
        }),
        (&["/srv/www/x"], |copy| {
            copy.file("/srv/www/x", 0o644, "y");
        }),
        (&["/a/shut"], |copy| {
            copy.mode("/a/shut", 0o755);
        }),
        (&["/a/b/c", "/a/b/d"], |copy| {
            copy.remove("/a/b/c")
                .dir("/a/b/d/e", 0o755)
                .file("/a/b/d/e/f", 0o644, "");
        }),
        (&["/a"], |copy| {
            copy.mode("/a", 0o700);
        }),
    ];
    for (places, change) in changes {
        let copy = little.copy();
        change(&copy);
        let mut touched = Touched::default();
        places
            .iter()
            .for_each(|place| touched.add(place.as_bytes().to_vec()));
        let (again, from) = walk_again(&copy.tree, &known, &touched);
        let whole = walk(&copy.tree);
        assert_eq!(said(&again), said(&whole), "{places:?}");
        assert_eq!(
            (again.files, again.directories),
            (whole.files, whole.directories)
        );
        assert_eq!(
            (&again.unseen, again.damaged),
            (&whole.unseen, whole.damaged),
            "{places:?}"
        );
        assert_eq!(from.len(), again.entries.len());
        // What was touched is never taken from the first one.
        for (entry, from) in again.entries.iter().zip(&from) {
            assert!(from.is_none() || !places.contains(&&*shown(&entry.path)));
            let same = |index: &usize| first.entries[*index].path == entry.path;
            assert!(from.as_ref().is_none_or(same));
        }
    }
    // Where nobody can say what else was touched, everything is read again.
    let mut touched = Touched::default();
    touched.add_all();
    let (_, from) = walk_again(&little.copy().tree, &known, &touched);
    assert!(from.iter().all(Option::is_none));
}

/// What is done to a file by one of its names is done under each of them. Whoever
/// knows them all need not take the whole disk for touched.
#[test]
fn a_file_is_touched_under_all_of_its_names() {
    let names: [&[u8]; 2] = [b"/bin/a", b"/usr/bin/b"];
    let known = |place: &[u8]| names.contains(&place).then_some(&names[..]);
    let touched = |place: &[u8], count: u64| {
        let mut touched = Touched::default();
        touched.add(b"/etc/x".to_vec());
        touched.add_of_several(place.to_vec(), count);
        assert!(touched.is_all(), "nobody has said yet which ones they are");
        touched.with_all_names(known);
        touched
    };
    let both = touched(b"/bin/a", 2);
    assert!(!both.is_all());
    let all: Vec<&[u8]> = both.iter().collect();
    assert_eq!(all, [&b"/bin/a"[..], b"/etc/x", b"/usr/bin/b"]);
    // One lies where nobody looked, and one is known by no other name.
    assert!(touched(b"/bin/a", 3).is_all());
    assert!(touched(b"/bin/c", 2).is_all());
}
