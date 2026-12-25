use super::*;
use std::fs;
use std::path::PathBuf;

struct Temp(PathBuf);

impl Temp {
    fn new() -> Self {
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "sysemble-archive-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn file(&self, name: &str, bytes: &[u8]) -> File {
        fs::write(self.0.join(name), bytes).unwrap();
        File::open(self.0.join(name)).unwrap()
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn go() -> bool {
    true
}

/// An archive of these files, and its members.
fn archive(temp: &Temp, files: &[(&str, &[u8])]) -> (Vec<u8>, Vec<Member>) {
    let mut sources: Vec<Source> = files
        .iter()
        .enumerate()
        .map(|(at, (path, bytes))| {
            Source::scan(path, temp.file(&format!("in-{at}"), bytes), &go).unwrap()
        })
        .collect();
    let members: Vec<Member> = sources.iter().map(|one| one.member().clone()).collect();
    let mut out = Vec::new();
    write(&mut out, b"{}", &mut sources, &go).unwrap();
    (out, members)
}

fn unpack(bytes: &[u8], members: &[Member]) -> Result<Vec<Vec<u8>>, ArchiveError> {
    let temp = Temp::new();
    Reader::open(bytes)?.unpack(members, &|_| true, &temp.0, &go)?;
    Ok(members
        .iter()
        .map(|member| fs::read(temp.0.join(&member.path)).unwrap())
        .collect())
}

fn why(bytes: &[u8], members: &[Member]) -> String {
    match unpack(bytes, members) {
        Err(ArchiveError::Damaged(what)) => what,
        other => panic!("not refused as damaged: {other:?}"),
    }
}

/// Data, a hole, data, a hole at the end; the last piece is odd.
fn holed() -> Vec<u8> {
    let mut bytes = vec![0u8; 5 * GRAIN as usize + 100];
    bytes[10] = 1;
    bytes[3 * GRAIN as usize + 7] = 2;
    bytes
}

#[test]
fn files_come_back_as_they_were_whatever_their_holes() {
    let temp = Temp::new();
    let grain = GRAIN as usize;
    let mut ends_in_data = holed();
    *ends_in_data.last_mut().unwrap() = 9;
    let files: Vec<(&str, Vec<u8>)> = vec![
        ("empty", vec![]),
        ("one", vec![1]),
        ("block", vec![3; 512]),
        ("zeros", vec![0; 3 * grain + 1]),
        ("holed", holed()),
        ("tail", ends_in_data),
        ("inputs/deep", vec![7; grain + 1]),
    ];
    let borrowed: Vec<(&str, &[u8])> = files.iter().map(|(p, b)| (*p, b.as_slice())).collect();
    let (bytes, members) = archive(&temp, &borrowed);
    let back = unpack(&bytes, &members).unwrap();
    for ((path, before), after) in files.iter().zip(&back) {
        assert!(before == after, "{path} came back different");
    }
    for (member, (_, before)) in members.iter().zip(&files) {
        assert_eq!(member.sha256, hex(Sha256::digest(before)), "{member:?}");
    }
}

#[test]
fn a_mostly_empty_disk_makes_a_small_archive_and_a_sparse_file_again() {
    use std::os::unix::fs::MetadataExt;
    let temp = Temp::new();
    let path = temp.0.join("disk");
    let size = 256 * 1024 * 1024;
    let mut disk = File::create(&path).unwrap();
    disk.set_len(size).unwrap();
    disk.write_all(b"boot").unwrap();
    disk.seek(SeekFrom::Start(100 * 1024 * 1024)).unwrap();
    disk.write_all(&[5; 4096]).unwrap();
    // Zeros that were written, not left out: they are a hole here all the same.
    disk.write_all(&vec![0; 8 * 1024 * 1024]).unwrap();
    let source = Source::scan("disk.img", File::open(&path).unwrap(), &go).unwrap();
    assert_eq!(source.data_bytes(), 2 * GRAIN);
    let members = vec![source.member().clone()];
    let mut bytes = Vec::new();
    write(&mut bytes, b"{}", &mut [source], &go).unwrap();
    assert!(bytes.len() < 200 * 1024, "{} bytes", bytes.len());
    let out = Temp::new();
    Reader::open(bytes.as_slice())
        .unwrap()
        .unpack(&members, &|_| true, &out.0, &go)
        .unwrap();
    let back = fs::metadata(out.0.join("disk.img")).unwrap();
    assert_eq!(back.len(), size);
    assert!(
        back.blocks() * 512 < 1024 * 1024,
        "{} blocks",
        back.blocks()
    );
}

#[test]
fn a_stock_tar_program_unpacks_it() {
    let temp = Temp::new();
    let (bytes, _) = archive(&temp, &[("disk.img", &holed()), ("vmlinuz", b"kernel")]);
    fs::write(temp.0.join("a.tar"), bytes).unwrap();
    let out = temp.0.join("out");
    fs::create_dir(&out).unwrap();
    let status = std::process::Command::new("tar")
        .arg("-xf")
        .arg(temp.0.join("a.tar"))
        .arg("-C")
        .arg(&out)
        .status()
        .unwrap();
    assert!(status.success());
    assert!(fs::read(out.join("disk.img")).unwrap() == holed());
    assert_eq!(fs::read(out.join("vmlinuz")).unwrap(), b"kernel");
}

#[test]
fn any_flipped_byte_is_noticed() {
    let temp = Temp::new();
    let (bytes, members) = archive(&temp, &[("a", b"some words"), ("b", &holed())]);
    // Every byte that is not the padding after a member: a byte there says
    // nothing about any file.
    let mut unnoticed = 0;
    for at in (0..bytes.len()).step_by(149) {
        let mut hurt = bytes.clone();
        hurt[at] ^= 0x20;
        match Reader::open(hurt.as_slice()) {
            Err(_) => {}
            Ok(reader) if reader.manifest() != b"{}" => {}
            Ok(_) => match unpack(&hurt, &members) {
                Err(_) => {}
                Ok(back) => {
                    assert_eq!(back[0], b"some words");
                    assert!(back[1] == holed());
                    unnoticed += 1;
                }
            },
        }
    }
    assert!(unnoticed < 60, "{unnoticed} flips went unnoticed");
}

#[test]
fn an_archive_cut_short_anywhere_is_refused() {
    let temp = Temp::new();
    let (bytes, members) = archive(&temp, &[("a", b"some words"), ("b", &holed())]);
    for length in (0..bytes.len()).step_by(251) {
        assert!(unpack(&bytes[..length], &members).is_err(), "{length}");
    }
}

#[test]
fn what_the_manifest_does_not_say_is_refused() {
    let temp = Temp::new();
    let (bytes, members) = archive(&temp, &[("a", b"one"), ("b", b"two")]);
    // A member too many, one too few, another order.
    assert!(why(&bytes, &members[..1]).contains("not in its manifest"));
    let mut more = members.clone();
    more.push(Member {
        path: "c".into(),
        ..members[0].clone()
    });
    assert!(why(&bytes, &more).contains("missing"));
    let swapped = vec![members[1].clone(), members[0].clone()];
    assert!(why(&bytes, &swapped).contains("is where the manifest says"));
    // A wrong digest and a wrong length.
    let mut wrong = members.clone();
    wrong[0].sha256 = "0".repeat(64);
    assert!(why(&bytes, &wrong).contains("digest"));
    let mut wrong = members.clone();
    wrong[0].size = 4;
    assert!(why(&bytes, &wrong).contains("bytes"));
    // Listed twice.
    let twice = vec![members[0].clone(), members[0].clone()];
    assert!(why(&bytes, &twice).contains("twice"));
    // Something after the end.
    let mut after = bytes.clone();
    after.extend_from_slice(b"more");
    assert!(why(&after, &members).contains("after the end"));
    let mut padded = bytes;
    padded.extend_from_slice(&[0; 10240]);
    assert!(unpack(&padded, &members).is_ok());
}

#[test]
fn a_path_that_leads_out_is_refused_in_the_manifest_and_in_the_archive() {
    let outer = Temp::new();
    let dir = outer.0.join("into");
    fs::create_dir(&dir).unwrap();
    for path in ["../out", "/etc/out", "a/../../out", "a//b", "./a", ""] {
        let temp = Temp::new();
        let (bytes, members) = archive(&temp, &[(path, b"x")]);
        let refused =
            Reader::open(bytes.as_slice())
                .unwrap()
                .unpack(&members, &|_| true, &dir, &go);
        assert!(matches!(refused, Err(ArchiveError::Damaged(_))), "{path}");
        // The manifest says something harmless; the archive does not.
        let mut said = members;
        said[0].path = "a".into();
        assert!(why(&bytes, &said).contains("is where the manifest says"));
    }
    assert_eq!(fs::read_dir(&outer.0).unwrap().count(), 1);
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
}

#[test]
fn links_and_directories_are_refused() {
    let member = Member {
        path: "a".into(),
        size: 0,
        sha256: hex(Sha256::digest(b"")),
    };
    for kind in *b"12356SLg" {
        let mut bytes = Vec::new();
        tar::write_header(&mut bytes, FILE_, MANIFEST, 2).unwrap();
        bytes.extend_from_slice(b"{}");
        tar::pad(&mut bytes, 2).unwrap();
        tar::write_header(&mut bytes, kind, "a", 0).unwrap();
        bytes.extend_from_slice(&[0; 1024]);
        assert!(why(&bytes, std::slice::from_ref(&member)).contains("not a plain file"));
    }
}
const FILE_: u8 = tar::FILE;

#[test]
fn lengths_beyond_eight_gigabytes_are_written_and_read() {
    for size in [0, 511, 0o77_777_777_777, 0o100_000_000_000, 1 << 40] {
        let mut bytes = Vec::new();
        tar::write_header(&mut bytes, tar::FILE, "disk.img", size).unwrap();
        let header = tar::read_header(&mut bytes.as_slice())
            .unwrap()
            .unwrap()
            .unwrap();
        assert_eq!(header.size, size);
    }
}

#[test]
fn a_stop_is_heeded_while_scanning_writing_and_unpacking() {
    let temp = Temp::new();
    let stop = || false;
    assert!(matches!(
        Source::scan("a", temp.file("a", &holed()), &stop),
        Err(ArchiveError::Stopped)
    ));
    let mut source = [Source::scan("a", temp.file("a", &holed()), &go).unwrap()];
    assert!(matches!(
        write(&mut Vec::new(), b"{}", &mut source, &stop),
        Err(ArchiveError::Stopped)
    ));
    let (bytes, members) = archive(&temp, &[("a", b"x")]);
    let out = Temp::new();
    assert!(matches!(
        Reader::open(bytes.as_slice())
            .unwrap()
            .unpack(&members, &|_| true, &out.0, &stop),
        Err(ArchiveError::Stopped)
    ));
}

#[test]
fn a_file_that_changes_between_the_two_readings_is_not_archived() {
    let temp = Temp::new();
    let mut source = [Source::scan("a", temp.file("a", b"before"), &go).unwrap()];
    fs::write(temp.0.join("a"), b"after!").unwrap();
    assert!(matches!(
        write(&mut Vec::new(), b"{}", &mut source, &go),
        Err(ArchiveError::Damaged(what)) if what.contains("changed")
    ));
}

#[test]
fn the_digest_of_a_disk_is_the_one_its_archive_would_have() {
    let temp = Temp::new();
    for (name, bytes) in [
        ("holed", holed()),
        ("small", b"x".to_vec()),
        ("empty", vec![]),
    ] {
        let source = Source::scan(name, temp.file(name, &bytes), &go).unwrap();
        let file = fs::File::open(temp.0.join(name)).unwrap();
        assert_eq!(digest_of(name, file, &go).unwrap(), source.member().sha256);
        assert_eq!(source.member().sha256, hex(Sha256::digest(&bytes)));
    }
    // Mostly a hole, as the disk of a machine is.
    let file = fs::File::create(temp.0.join("disk")).unwrap();
    file.set_len(3 * 1024 * 1024 + 5).unwrap();
    let file = fs::File::open(temp.0.join("disk")).unwrap();
    let zeros = vec![0u8; 3 * 1024 * 1024 + 5];
    assert_eq!(
        digest_of("disk", file, &go).unwrap(),
        hex(Sha256::digest(&zeros))
    );
    let file = fs::File::open(temp.0.join("disk")).unwrap();
    assert!(matches!(
        digest_of("disk", file, &|| false),
        Err(ArchiveError::Stopped)
    ));
}

/// Not a check: it times the digest of a real disk, the file named by
/// `SYSEMBLE_TEST_DIGEST_FILE`, and prints what that took.
#[test]
#[ignore = "a measurement on a file of the host's, not a check"]
fn how_long_the_digest_of_a_real_disk_takes() {
    let Some(path) = std::env::var_os("SYSEMBLE_TEST_DIGEST_FILE") else {
        return;
    };
    let file = File::open(&path).unwrap();
    let size = file.metadata().unwrap().len();
    let started = std::time::Instant::now();
    let digest = digest_of("disk.img", file, &|| true).unwrap();
    let took = started.elapsed().as_secs_f64();
    println!(
        "digest {digest} of {size} bytes in {took:.1} s ({:.2} s per GiB)",
        took / (size as f64 / 1_073_741_824.0)
    );
}
