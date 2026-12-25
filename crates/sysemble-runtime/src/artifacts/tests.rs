//! The store against a real filesystem, in a temporary directory.

use std::os::unix::fs::symlink;

use super::*;

struct Dirs {
    root: PathBuf,
}

impl Dirs {
    fn new(tag: &str) -> Self {
        let root = std::env::temp_dir().join(format!(
            "sysemble-artifacts-{tag}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("share")).unwrap();
        Self { root }
    }

    fn share(&self) -> PathBuf {
        self.root.join("share")
    }

    fn store(&self) -> Store {
        Store::open(self.root.join("artifacts")).unwrap()
    }

    fn write(&self, relative: &str, bytes: &[u8]) -> PathBuf {
        let path = self.share().join(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, bytes).unwrap();
        path
    }

    fn incoming_is_empty(&self) -> bool {
        fs::read_dir(self.root.join("artifacts/incoming"))
            .unwrap()
            .next()
            .is_none()
    }
}

impl Drop for Dirs {
    fn drop(&mut self) {
        // Stored files are read-only; the directories are not.
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn sha256(bytes: &[u8]) -> String {
    hex(Sha256::digest(bytes))
}

#[test]
fn a_plain_file_is_seen_and_taken_and_the_copy_is_what_was_hashed() {
    let dirs = Dirs::new("plain");
    let content = b"an image, as far as anyone here can tell\n".repeat(1000);
    dirs.write("out/disk.img", &content);
    let store = dirs.store();

    let seen = look(&dirs.share(), "out/disk.img").unwrap();
    assert_eq!(seen.size, content.len() as u64);

    let taken = store
        .take(&dirs.share(), "out/disk.img", None, &|| true)
        .unwrap();
    assert_eq!(taken.size, content.len() as u64);
    assert_eq!(taken.sha256, sha256(&content));
    let stored = store.path_of(&taken.sha256);
    assert_eq!(fs::read(&stored).unwrap(), content);
    // Read-only, and nothing left where copies are made.
    assert_eq!(
        fs::metadata(&stored).unwrap().permissions().mode() & 0o777,
        0o444
    );
    assert!(dirs.incoming_is_empty());
}

/// On the filesystems this runs on for real, the copy is a clone: nothing
/// is moved and the file is taken as it was at one instant. (Elsewhere the
/// plain copy is used, and the tests above cover it.)
#[cfg(target_os = "macos")]
#[test]
fn where_the_filesystem_can_the_copy_is_a_clone() {
    let dirs = Dirs::new("clone");
    dirs.write("disk.img", &vec![5u8; 3 * 1024 * 1024]);
    let store = dirs.store();
    let taken = store
        .take(&dirs.share(), "disk.img", None, &|| true)
        .unwrap();
    assert_eq!(taken.how, How::Cloned);
    assert_eq!(taken.sha256, sha256(&vec![5u8; 3 * 1024 * 1024]));
}

#[cfg(target_os = "linux")]
#[test]
fn on_linux_the_copy_is_a_clone_exactly_where_the_filesystem_shares_blocks() {
    let dirs = Dirs::new("copy");
    let content = vec![5u8; 3 * 1024 * 1024];
    dirs.write("disk.img", &content);
    let taken = dirs
        .store()
        .take(&dirs.share(), "disk.img", None, &|| true)
        .unwrap();
    let expected = if crate::reflink::tests::can_clone(&dirs.root) {
        How::Cloned
    } else {
        How::Copied
    };
    assert_eq!(taken.how, expected);
    assert_eq!(taken.sha256, sha256(&content));
    assert!(dirs.incoming_is_empty());
    assert_eq!(How::Copied.as_str(), "copied");
    assert_eq!(How::Cloned.as_str(), "cloned");
}

#[test]
fn the_original_can_change_afterwards_and_the_stored_copy_does_not() {
    let dirs = Dirs::new("later");
    let path = dirs.write("disk.img", b"first");
    let store = dirs.store();
    let taken = store
        .take(&dirs.share(), "disk.img", None, &|| true)
        .unwrap();
    fs::write(&path, b"second, and longer").unwrap();
    assert_eq!(fs::read(store.path_of(&taken.sha256)).unwrap(), b"first");
    // Taking again takes the new content, next to the old.
    let again = store
        .take(&dirs.share(), "disk.img", None, &|| true)
        .unwrap();
    assert_ne!(again.sha256, taken.sha256);
    assert_eq!(store.usage().files, 2);
}

#[test]
fn the_same_bytes_are_stored_once() {
    let dirs = Dirs::new("once");
    dirs.write("a.img", b"same");
    dirs.write("deep/b.img", b"same");
    let store = dirs.store();
    let a = store.take(&dirs.share(), "a.img", None, &|| true).unwrap();
    let before = fs::metadata(store.path_of(&a.sha256)).unwrap().ino();
    let b = store
        .take(&dirs.share(), "deep/b.img", None, &|| true)
        .unwrap();
    assert_eq!(a, b);
    // The first copy stays; the second was dropped, not swapped in.
    assert_eq!(
        fs::metadata(store.path_of(&a.sha256)).unwrap().ino(),
        before
    );
    assert_eq!(
        store.usage(),
        Usage {
            files: 1,
            bytes: 4,
            on_disk: store.usage().on_disk
        }
    );
    assert!(dirs.incoming_is_empty());
}

#[test]
fn a_link_anywhere_on_the_way_is_refused() {
    let dirs = Dirs::new("links");
    let outside = dirs.root.join("outside");
    fs::create_dir_all(&outside).unwrap();
    fs::write(outside.join("secret"), b"not the workspace's").unwrap();
    dirs.write("real/disk.img", b"x");
    // The file itself is a link.
    symlink(outside.join("secret"), dirs.share().join("disk.img")).unwrap();
    // A directory on the way is a link — to outside, and to inside.
    symlink(&outside, dirs.share().join("out")).unwrap();
    symlink(dirs.share().join("real"), dirs.share().join("alias")).unwrap();
    let store = dirs.store();
    for relative in ["disk.img", "out/secret", "alias/disk.img"] {
        assert_eq!(
            look(&dirs.share(), relative),
            Err(TakeError::NotPlain),
            "{relative}"
        );
        assert_eq!(
            store.take(&dirs.share(), relative, None, &|| true),
            Err(TakeError::NotPlain),
            "{relative}"
        );
    }
    assert_eq!(store.usage().files, 0);
    assert!(dirs.incoming_is_empty());
}

#[test]
fn what_is_not_a_regular_file_is_refused_without_waiting() {
    let dirs = Dirs::new("kinds");
    fs::create_dir_all(dirs.share().join("a-directory")).unwrap();
    let pipe = CString::new(dirs.share().join("a-pipe").as_os_str().as_encoded_bytes()).unwrap();
    // SAFETY: `pipe` is a valid C string naming a path in a directory of ours.
    assert_eq!(unsafe { libc::mkfifo(pipe.as_ptr(), 0o644) }, 0);
    let started = std::time::Instant::now();
    for relative in ["a-directory", "a-pipe", "not-there", "not/there/either"] {
        assert_eq!(
            look(&dirs.share(), relative),
            Err(TakeError::NotPlain),
            "{relative}"
        );
    }
    // A pipe with no writer would hold a blocking open for ever.
    assert!(started.elapsed() < std::time::Duration::from_secs(2));
}

#[test]
fn a_path_that_is_not_a_plain_relative_path_is_refused_before_anything_is_opened() {
    let dirs = Dirs::new("paths");
    dirs.write("disk.img", b"x");
    for relative in [
        "",
        "/etc/passwd",
        "../share/disk.img",
        "a/../disk.img",
        "./disk.img",
        "a//disk.img",
        "disk.img/",
        "disk\0.img",
    ] {
        assert_eq!(
            look(&dirs.share(), relative),
            Err(TakeError::BadPath),
            "{relative:?}"
        );
    }
}

#[test]
fn a_file_with_a_second_name_is_refused_under_either_name() {
    let dirs = Dirs::new("names");
    let path = dirs.write("disk.img", b"built once, named twice");
    // The second name may well lie outside the share: the count is all the
    // host looks at.
    let outside = dirs.root.join("elsewhere");
    fs::hard_link(&path, &outside).unwrap();
    let store = dirs.store();
    assert_eq!(look(&dirs.share(), "disk.img"), Err(TakeError::TwoNames));
    assert_eq!(
        store.take(&dirs.share(), "disk.img", None, &|| true),
        Err(TakeError::TwoNames)
    );
    assert!(TakeError::TwoNames.to_string().contains("hard link"));
    assert!(dirs.incoming_is_empty());
    // With one name again it is a file like any other.
    fs::remove_file(&outside).unwrap();
    let taken = store
        .take(&dirs.share(), "disk.img", None, &|| true)
        .unwrap();
    assert_eq!(taken.sha256, sha256(b"built once, named twice"));
}

#[test]
fn a_take_that_is_called_off_stops_and_leaves_nothing() {
    let dirs = Dirs::new("stopped");
    dirs.write("disk.img", &vec![9u8; 5 * 1024 * 1024]);
    let store = dirs.store();
    // Called off after two blocks; and before the first.
    for allowed in [2u32, 0] {
        let asked = std::cell::Cell::new(0u32);
        let result = store.take(&dirs.share(), "disk.img", None, &|| {
            asked.set(asked.get() + 1);
            asked.get() <= allowed
        });
        assert_eq!(result, Err(TakeError::Stopped), "allowed {allowed}");
        assert_eq!(asked.get(), allowed + 1);
        assert!(dirs.incoming_is_empty());
        assert_eq!(store.usage().files, 0);
    }
    // A file that is one long hole is called off just the same.
    File::create(dirs.share().join("hole.img"))
        .unwrap()
        .set_len(64 * 1024 * 1024)
        .unwrap();
    let asked = std::cell::Cell::new(0u32);
    let result = store.take(&dirs.share(), "hole.img", None, &|| {
        asked.set(asked.get() + 1);
        asked.get() <= 3
    });
    assert_eq!(result, Err(TakeError::Stopped));
    assert!(dirs.incoming_is_empty());
}

#[test]
fn a_limit_is_checked_before_anything_is_copied() {
    let dirs = Dirs::new("limit");
    dirs.write("tool.sh", &[b'x'; 11]);
    let store = dirs.store();
    assert_eq!(
        store.take(&dirs.share(), "tool.sh", Some(10), &|| true),
        Err(TakeError::TooLarge {
            size: 11,
            limit: 10
        })
    );
    assert!(dirs.incoming_is_empty());
    assert_eq!(store.usage().files, 0);
    assert!(store
        .take(&dirs.share(), "tool.sh", Some(11), &|| true)
        .is_ok());
}

#[test]
fn holes_stay_holes_and_the_digest_is_of_the_whole_length() {
    let dirs = Dirs::new("holes");
    let path = dirs.share().join("sparse.img");
    let length: u64 = 64 * 1024 * 1024;
    let data = b"in the middle".repeat(1000);
    {
        let mut file = File::create(&path).unwrap();
        file.set_len(length).unwrap();
        file.seek(SeekFrom::Start(length / 2)).unwrap();
        file.write_all(&data).unwrap();
    }
    let mut expected = Sha256::new();
    let mut whole = vec![0u8; length as usize];
    whole[(length / 2) as usize..(length / 2) as usize + data.len()].copy_from_slice(&data);
    expected.update(&whole);
    let expected = hex(expected.finalize());

    let store = dirs.store();
    let taken = store
        .take(&dirs.share(), "sparse.img", None, &|| true)
        .unwrap();
    assert_eq!(taken.size, length);
    assert_eq!(taken.sha256, expected);
    let stored = fs::metadata(store.path_of(&taken.sha256)).unwrap();
    assert_eq!(stored.len(), length);
    // Whether the source really had a hole depends on the filesystem under
    // the temporary directory; where it had one, the copy has one too.
    let source = fs::metadata(&path).unwrap();
    if source.blocks() * 512 < length / 2 {
        assert!(
            stored.blocks() * 512 < length / 2,
            "the copy occupies {} bytes",
            stored.blocks() * 512
        );
    }
}

#[test]
fn a_file_that_ends_in_a_hole_and_one_that_is_all_hole() {
    let dirs = Dirs::new("tail");
    let store = dirs.store();
    {
        let mut file = File::create(dirs.share().join("tail.img")).unwrap();
        file.write_all(b"head").unwrap();
        file.set_len(3 * 1024 * 1024 + 7).unwrap();
        File::create(dirs.share().join("empty.img"))
            .unwrap()
            .set_len(2 * 1024 * 1024)
            .unwrap();
        File::create(dirs.share().join("nothing")).unwrap();
    }
    let mut whole = vec![0u8; 3 * 1024 * 1024 + 7];
    whole[..4].copy_from_slice(b"head");
    let tail = store
        .take(&dirs.share(), "tail.img", None, &|| true)
        .unwrap();
    assert_eq!(
        (tail.size, &tail.sha256),
        (whole.len() as u64, &sha256(&whole))
    );
    let empty = store
        .take(&dirs.share(), "empty.img", None, &|| true)
        .unwrap();
    assert_eq!(empty.sha256, sha256(&vec![0u8; 2 * 1024 * 1024]));
    let nothing = store
        .take(&dirs.share(), "nothing", None, &|| true)
        .unwrap();
    assert_eq!((nothing.size, nothing.sha256), (0, sha256(b"")));
}

#[test]
fn a_source_cut_short_meanwhile_gives_a_copy_that_matches_its_own_digest() {
    // The copy path, driven directly: the source is shorter than it was
    // when its length was read.
    let dirs = Dirs::new("short");
    let path = dirs.write("disk.img", &[7u8; 5000]);
    let mut source = File::open(&path).unwrap();
    let private = dirs.root.join("copy");
    let mut copy = File::create(&private).unwrap();
    let taken = copy_keeping_holes(&mut source, &mut copy, 9000, &|| true)
        .unwrap()
        .unwrap();
    assert_eq!(taken.size, 5000);
    assert_eq!(taken.sha256, sha256(&fs::read(&private).unwrap()));
    assert_eq!(fs::metadata(&private).unwrap().len(), 5000);

    // And one that grew is not followed past the length seen at the open.
    let mut source = File::open(&path).unwrap();
    let mut copy = File::create(&private).unwrap();
    let taken = copy_keeping_holes(&mut source, &mut copy, 3000, &|| true)
        .unwrap()
        .unwrap();
    assert_eq!(taken.size, 3000);
    assert_eq!(taken.sha256, sha256(&[7u8; 3000]));
}

#[test]
fn the_layout_puts_every_file_where_the_definitions_say() {
    let dirs = Dirs::new("layout");
    dirs.write("out/disk.img", b"image");
    dirs.write("keys/id", b"key");
    dirs.write("tools/tool.sh", b"tool");
    let store = dirs.store();
    let image = store
        .take(&dirs.share(), "out/disk.img", None, &|| true)
        .unwrap();
    let key = store
        .take(&dirs.share(), "keys/id", None, &|| true)
        .unwrap();
    let tool = store
        .take(&dirs.share(), "tools/tool.sh", None, &|| true)
        .unwrap();
    let inputs = dirs.root.join("runner/inputs");
    store
        .lay_out(
            &inputs,
            &[
                ("out/disk.img".to_string(), image.sha256.clone()),
                ("keys/id".to_string(), key.sha256.clone()),
                ("tools/tool.sh".to_string(), tool.sha256.clone()),
                // Named twice with the same content: one file.
                ("out/disk.img".to_string(), image.sha256.clone()),
            ],
        )
        .unwrap();
    assert_eq!(fs::read(inputs.join("out/disk.img")).unwrap(), b"image");
    assert_eq!(fs::read(inputs.join("keys/id")).unwrap(), b"key");
    assert_eq!(fs::read(inputs.join("tools/tool.sh")).unwrap(), b"tool");
    // Nothing else is in there.
    let mut names: Vec<String> = fs::read_dir(&inputs)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    assert_eq!(names, ["keys", "out", "tools"]);
    // Removing the layout leaves the store as it was.
    fs::remove_dir_all(&inputs).unwrap();
    assert_eq!(fs::read(store.path_of(&image.sha256)).unwrap(), b"image");

    // The same path with two contents cannot be laid out.
    let error = store
        .lay_out(
            &inputs,
            &[
                ("a".to_string(), image.sha256.clone()),
                ("a".to_string(), key.sha256.clone()),
            ],
        )
        .unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
    // Nor a path that leaves the directory, nor something that is no digest.
    for (relative, digest) in [("../x", image.sha256.as_str()), ("x", "../../etc/passwd")] {
        assert!(store
            .lay_out(&inputs, &[(relative.to_string(), digest.to_string())])
            .is_err());
    }
}

#[test]
fn what_an_interrupted_take_left_is_swept_and_the_store_is_counted() {
    let dirs = Dirs::new("sweep");
    let store = dirs.store();
    fs::write(dirs.root.join("artifacts/incoming/123-0-abc"), b"half").unwrap();
    assert!(!dirs.incoming_is_empty());
    store.sweep_incoming();
    assert!(dirs.incoming_is_empty());

    assert_eq!(store.usage(), Usage::default());
    dirs.write("a", &[1u8; 3000]);
    dirs.write("b", &[2u8; 5000]);
    store.take(&dirs.share(), "a", None, &|| true).unwrap();
    store.take(&dirs.share(), "b", None, &|| true).unwrap();
    let usage = store.usage();
    assert_eq!((usage.files, usage.bytes), (2, 8000));
}
