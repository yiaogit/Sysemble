//! Sealing and reading evidence, against a real directory and a real
//! operation log.

use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::{json, Value};

use sysemble_api::{
    Arch, EmulatorInfo, EvidenceEnvironment, EvidenceInputs, InputFile, InputRole, Reason, Sealed,
    Tally,
};

use super::*;

static NEXT: AtomicU64 = AtomicU64::new(0);

struct Home {
    root: PathBuf,
    store: EvidenceStore,
    oplog: Oplog,
}

impl Home {
    fn new(tag: &str) -> Home {
        let root = std::env::temp_dir().join(format!(
            "sysemble-evidence-{tag}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::SeqCst)
        ));
        remove_tree(&root);
        let store = EvidenceStore::open(root.join("evidence")).unwrap();
        let oplog = Oplog::open(root.join("oplog")).unwrap();
        Home { root, store, oplog }
    }

    /// The line the request for a verdict leaves in the log.
    fn asked(&self, job: &str) {
        self.oplog
            .append(OplogEntry {
                session: "s".to_string(),
                actor: Actor::Agent,
                method: "verify.run".to_string(),
                target: "dev".to_string(),
                params_sha256: "0".repeat(64),
                summary: "check.yaml".to_string(),
                result: "ok".to_string(),
                duration_ms: 1,
                job: Some(job.to_string()),
            })
            .unwrap();
    }

    /// A staging directory with a little of everything in it.
    fn staged(&self, job: &str) -> Staging {
        let staging = self.store.staging(job).unwrap();
        staging.write("check.yaml", b"steps: []\n").unwrap();
        staging
            .write("target.yaml", b"image: out/disk.img\n")
            .unwrap();
        staging
            .write("frames/1.png", b"not really a picture")
            .unwrap();
        staging.append("serial/boot-1.raw", b"Linux ").unwrap();
        staging.append("serial/boot-1.raw", b"version\n").unwrap();
        staging.write("steps/2/stdout", b"1.0\n").unwrap();
        staging
    }

    fn sealed(&self, job: &str, verdict: Verdict) -> Seal {
        self.asked(job);
        self.staged(job)
            .seal(&self.store, &self.oplog, |id, previous| {
                manifest(&id, job, verdict, previous)
            })
            .unwrap()
    }

    fn names(&self) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(self.store.dir())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        remove_tree(&self.root);
    }
}

fn manifest(
    id: &str,
    job: &str,
    verdict: Verdict,
    previous: Option<PreviousEvidence>,
) -> EvidenceManifest {
    EvidenceManifest {
        id: id.to_string(),
        created_at: "2026-12-05T12:00:00.000Z".to_string(),
        job: job.to_string(),
        workspace: "dev".to_string(),
        inputs: EvidenceInputs {
            files: Vec::new(),
            check_file: None,
            check_sha256: "1".repeat(64),
            target_sha256: "2".repeat(64),
            base_image: Some("sysemble-vm:0.5.0".to_string()),
            base_image_sha256: Some("3".repeat(64)),
            runtime_version: "0.0.1".to_string(),
            emulator: Some(EmulatorInfo {
                version: "unknown".to_string(),
                machine: "unknown".to_string(),
                accel: "unknown".to_string(),
                arch: Arch::X86_64,
            }),
        },
        environment: EvidenceEnvironment::Simulated,
        protection: Sealed::Sealed,
        origin: None,
        verdict,
        reason: (verdict == Verdict::Inconclusive).then_some(Reason::Cancelled),
        tally: Tally {
            pass: u32::from(verdict == Verdict::Pass),
            fail: u32::from(verdict == Verdict::Fail),
            inconclusive: u32::from(verdict == Verdict::Inconclusive),
        },
        runs: Vec::new(),
        limitations: Vec::new(),
        previous,
        targets: Vec::new(),
        networks: Vec::new(),
        matrix: None,
        bisect: None,
        baseline: None,
        machine: None,
    }
}

#[test]
fn a_seal_numbers_protects_places_and_registers() {
    let home = Home::new("seal");
    let first = home.sealed("jaaaaaaaaaa", Verdict::Pass);
    assert_eq!(first.id, "e1");
    assert_eq!(first.dir, home.store.dir_of("e1"));
    // Only the evidence is there: the staging directory became it.
    assert_eq!(home.names(), ["e1"]);

    // Read-only, files and directories alike.
    for (relative, mode) in [
        ("", 0o555),
        ("frames", 0o555),
        ("manifest.json", 0o444),
        ("serial/boot-1.raw", 0o444),
        ("steps/2/stdout", 0o444),
    ] {
        let path = first.dir.join(relative);
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            mode,
            "{relative}"
        );
    }
    assert_eq!(
        fs::read(first.dir.join("serial/boot-1.raw")).unwrap(),
        b"Linux version\n"
    );

    // The digest is the contract's: the listing of every file, hashed.
    let (digest, files) = digest_of(&first.dir).unwrap();
    assert_eq!(digest, first.digest);
    let listing = evidence_listing(
        &files
            .iter()
            .map(|file| (file.path.clone(), file.sha256.clone()))
            .collect::<Vec<_>>(),
    );
    assert_eq!(first.digest, hex(Sha256::digest(listing.as_bytes())));
    let mut paths: Vec<&str> = files.iter().map(|file| file.path.as_str()).collect();
    paths.sort();
    assert_eq!(
        paths,
        [
            "check.yaml",
            "frames/1.png",
            "manifest.json",
            "serial/boot-1.raw",
            "steps/2/stdout",
            "target.yaml"
        ]
    );

    // The line in the log, field by field (L10).
    let registered = registrations(&home.oplog).unwrap();
    assert_eq!(registered.len(), 1);
    assert_eq!(registered[0].id, "e1");
    assert_eq!(registered[0].digest, first.digest);
    assert_eq!(registered[0].job.as_deref(), Some("jaaaaaaaaaa"));
    assert_eq!(registered[0].summary, "verdict=pass workspace=dev");
    let line = home
        .oplog
        .query(&QueryFilters {
            method: Some("evidence.seal".to_string()),
            ..QueryFilters::default()
        })
        .unwrap()
        .records
        .remove(0);
    assert_eq!(
        (line.actor, line.session.as_str()),
        (Actor::System, "system")
    );
    assert_eq!(line.result, "ok");
    assert!(home.oplog.verify().unwrap().ok);

    // The second one names the first, and the manifest does not hold its
    // own digest.
    let second = home.sealed("jbbbbbbbbbb", Verdict::Fail);
    assert_eq!(second.id, "e2");
    let read = read_manifest(&second.dir).unwrap();
    assert_eq!(
        read.previous,
        Some(PreviousEvidence {
            id: "e1".to_string(),
            digest: first.digest.clone()
        })
    );
    assert_eq!(read_manifest(&first.dir).unwrap().previous, None);
    assert!(!fs::read_to_string(second.dir.join("manifest.json"))
        .unwrap()
        .contains(&second.digest));
}

#[test]
fn what_is_sealed_has_attached_credential_values_masked() {
    let home = Home::new("mask");
    let masker = Arc::new(crate::credential::mask::Masker::new());
    masker.set(&[("gh".to_string(), b"ghp_SEAL0123456789".to_vec())]);
    home.store.set_masker(Arc::clone(&masker));
    home.asked("jcccccccccc");
    let staging = home.staged("jcccccccccc");
    staging
        .append("serial/boot-1.raw", b"token ghp_SEAL0123456789\n")
        .unwrap();
    staging
        .write(
            "steps/3/files/out.bin",
            b"\x00ghp_SEAL0123456789\x00ghp_SEAL0123456789",
        )
        .unwrap();
    // A file an agent brought out, named after the value, in a directory
    // named after it too.
    staging
        .write(
            "steps/3/files/ghp_SEAL0123456789/copy-ghp_SEAL0123456789",
            b"plain\n",
        )
        .unwrap();
    let seal = staging
        .seal(&home.store, &home.oplog, |id, previous| {
            let mut manifest = manifest(&id, "jcccccccccc", Verdict::Pass, previous);
            // What a step said, quoting the value.
            manifest
                .limitations
                .push("step 3 printed ghp_SEAL0123456789".to_string());
            manifest
        })
        .unwrap();

    assert_eq!(
        fs::read(seal.dir.join("serial/boot-1.raw")).unwrap(),
        b"Linux version\ntoken [credential:gh]\n"
    );
    assert_eq!(
        fs::read(seal.dir.join("steps/3/files/out.bin")).unwrap(),
        b"\x00[credential:gh]\x00[credential:gh]"
    );
    assert_eq!(
        fs::read(
            seal.dir
                .join("steps/3/files/[credential:gh]/copy-[credential:gh]")
        )
        .unwrap(),
        b"plain\n"
    );
    // Untouched files stay as they were; the manifest says which changed,
    // by their new names, and is masked itself.
    assert_eq!(fs::read(seal.dir.join("steps/2/stdout")).unwrap(), b"1.0\n");
    let read = read_manifest(&seal.dir).unwrap();
    let masked: Vec<&String> = read
        .limitations
        .iter()
        .filter(|line| line.contains("attached credential"))
        .collect();
    assert_eq!(masked.len(), 4, "{:?}", read.limitations);
    assert!(masked[0].starts_with("serial/boot-1.raw: ") && masked[0].contains("(1 place)"));
    assert!(
        masked[1].starts_with("steps/3/files/[credential:gh]: ") && masked[1].contains("its name")
    );
    assert!(masked[2].starts_with("steps/3/files/[credential:gh]/copy-[credential:gh]: "));
    assert!(masked[3].starts_with("steps/3/files/out.bin: ") && masked[3].contains("(2 places)"));
    assert!(read
        .limitations
        .iter()
        .any(|line| line == "step 3 printed [credential:gh]"));
    // The digest is of what was sealed.
    let (digest, files) = digest_of(&seal.dir).unwrap();
    assert_eq!(digest, seal.digest);
    // Nothing anywhere under the evidence holds the value, in a name or in
    // the bytes (the manifest included).
    for file in files {
        assert!(!file.path.contains("ghp_SEAL"), "{}", file.path);
        let bytes = fs::read(seal.dir.join(&file.path)).unwrap();
        assert!(
            !bytes.windows(9).any(|window| window == b"ghp_SEAL0"),
            "{}",
            file.path
        );
    }
}

#[test]
fn a_failure_at_any_step_leaves_no_directory_and_no_line() {
    for step in [
        Step::Manifest,
        Step::Protect,
        Step::Rename,
        Step::Digest,
        Step::Register,
    ] {
        let home = Home::new("fail");
        home.asked("jaaaaaaaaaa");
        let error = home
            .staged("jaaaaaaaaaa")
            .seal_failing(
                &home.store,
                &home.oplog,
                |id, previous| manifest(&id, "jaaaaaaaaaa", Verdict::Pass, previous),
                &mut |at| {
                    if at == step {
                        Err(io::Error::other("no"))
                    } else {
                        Ok(())
                    }
                },
            )
            .unwrap_err();
        assert_eq!(error.code, ErrorCode::SysembleInternal, "{step:?}");
        assert!(error.message.contains("none was registered"), "{step:?}");
        assert!(home.names().is_empty(), "{step:?}: {:?}", home.names());
        assert!(registrations(&home.oplog).unwrap().is_empty(), "{step:?}");
        // The number was not used up: the next seal is the first.
        assert_eq!(home.sealed("jbbbbbbbbbb", Verdict::Pass).id, "e1");
    }
}

#[test]
fn a_staging_directory_that_is_dropped_is_gone() {
    let home = Home::new("drop");
    let staging = home.staged("jaaaaaaaaaa");
    assert_eq!(home.names(), [".staging-jaaaaaaaaaa"]);
    drop(staging);
    assert!(home.names().is_empty());
    // And one cannot write outside it.
    let staging = home.store.staging("jaaaaaaaaaa").unwrap();
    for relative in ["", "../x", "/etc/x", "a//b", "a/./b", "a/../../b"] {
        assert!(staging.write(relative, b"x").is_err(), "{relative:?}");
    }
}

#[test]
fn reading_starts_from_the_log() {
    let home = Home::new("read");
    let first = home.sealed("jaaaaaaaaaa", Verdict::Pass);
    let second = home.sealed("jbbbbbbbbbb", Verdict::Inconclusive);
    // A directory nobody registered is not evidence, whatever it is called.
    fs::create_dir_all(home.store.dir_of("e9")).unwrap();

    let listed = home.store.list(&home.oplog).unwrap().evidence;
    assert_eq!(
        listed.iter().map(|one| one.id.as_str()).collect::<Vec<_>>(),
        ["e1", "e2"]
    );
    assert_eq!(listed[0].verdict, Verdict::Pass);
    assert_eq!(listed[1].reason, Some(Reason::Cancelled));
    assert_eq!(listed[1].job, "jbbbbbbbbbb");
    assert!(listed.iter().all(|one| one.problem.is_none()));

    let got = home.store.get(&home.oplog, "e2").unwrap();
    assert_eq!(got.digest, second.digest);
    assert_eq!(got.manifest.id, "e2");
    assert_eq!(got.dir, second.dir.to_string_lossy());
    assert_eq!(got.files.len(), 6);
    assert!(got
        .files
        .iter()
        .any(|file| file.path == "steps/2/stdout" && file.size == 4));
    for missing in ["e9", "e3"] {
        let error = home.store.get(&home.oplog, missing).unwrap_err();
        assert_eq!(error.code, ErrorCode::SysembleNotFound, "{missing}");
    }

    assert_eq!(
        home.store.verify(&home.oplog, None).unwrap().checked,
        ["e1", "e2"]
    );
    assert_eq!(
        home.store.verify(&home.oplog, Some("e1")).unwrap().checked,
        ["e1"]
    );
    let error = home.store.verify(&home.oplog, Some("e9")).unwrap_err();
    assert_eq!(error.code, ErrorCode::SysembleNotFound);
    let _ = first;

    // With nothing registered, verifying everything succeeds on nothing.
    let empty = Home::new("read-empty");
    assert!(empty
        .store
        .verify(&empty.oplog, None)
        .unwrap()
        .checked
        .is_empty());
    assert!(empty.store.list(&empty.oplog).unwrap().evidence.is_empty());
}

/// Something done to an evidence directory behind the runtime's back.
type Change = fn(&Path);

#[test]
fn any_change_to_a_registered_directory_is_an_integrity_error() {
    let change: [(&str, Change); 5] = [
        ("one byte", |dir| {
            let path = dir.join("steps/2/stdout");
            fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
            fs::write(&path, b"1.1\n").unwrap();
        }),
        ("a file removed", |dir| {
            fs::set_permissions(dir.join("frames"), fs::Permissions::from_mode(0o755)).unwrap();
            fs::remove_file(dir.join("frames/1.png")).unwrap();
        }),
        ("a file added", |dir| {
            fs::set_permissions(dir, fs::Permissions::from_mode(0o755)).unwrap();
            fs::write(dir.join("extra"), b"").unwrap();
        }),
        ("a file renamed", |dir| {
            fs::set_permissions(dir, fs::Permissions::from_mode(0o755)).unwrap();
            fs::rename(dir.join("check.yaml"), dir.join("check.yml")).unwrap();
        }),
        ("the manifest's verdict", |dir| {
            let path = dir.join("manifest.json");
            let text = fs::read_to_string(&path).unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
            fs::write(&path, text.replace("\"fail\"", "\"pass\"")).unwrap();
        }),
    ];
    for (what, change) in change {
        let home = Home::new("tamper");
        home.sealed("jaaaaaaaaaa", Verdict::Pass);
        let second = home.sealed("jbbbbbbbbbb", Verdict::Fail);
        change(&second.dir);
        let error = home.store.verify(&home.oplog, None).unwrap_err();
        assert_eq!(error.code, ErrorCode::SysembleIntegrity, "{what}");
        assert!(
            error.message.starts_with("e2:"),
            "{what}: {}",
            error.message
        );
        // The other one is still what it was.
        assert_eq!(
            home.store.verify(&home.oplog, Some("e1")).unwrap().checked,
            ["e1"],
            "{what}"
        );
    }
}

#[test]
fn a_registered_directory_that_is_gone_or_unreadable() {
    let home = Home::new("gone");
    home.sealed("jaaaaaaaaaa", Verdict::Fail);
    let second = home.sealed("jbbbbbbbbbb", Verdict::Pass);
    let third = home.sealed("jcccccccccc", Verdict::Pass);
    remove_tree(&second.dir);
    let manifest = third.dir.join("manifest.json");
    fs::set_permissions(&manifest, fs::Permissions::from_mode(0o644)).unwrap();
    fs::write(&manifest, b"{ not a manifest").unwrap();

    // Listed all the same, from what the line says, with the problem named.
    let listed = home.store.list(&home.oplog).unwrap().evidence;
    assert_eq!(listed.len(), 3);
    assert_eq!(listed[0].problem, None);
    assert_eq!(
        listed[1].problem.as_deref(),
        Some("the directory is not there")
    );
    assert_eq!(
        (
            listed[1].verdict,
            listed[1].workspace.as_str(),
            listed[1].job.as_str()
        ),
        (Verdict::Pass, "dev", "jbbbbbbbbbb")
    );
    assert_eq!(
        listed[2].problem.as_deref(),
        Some("the manifest cannot be read")
    );

    for id in ["e2", "e3"] {
        let error = home.store.get(&home.oplog, id).unwrap_err();
        assert_eq!(error.code, ErrorCode::SysembleIntegrity, "{id}");
    }
    let error = home.store.verify(&home.oplog, None).unwrap_err();
    assert_eq!(error.code, ErrorCode::SysembleIntegrity);
    assert!(error
        .message
        .contains("e2: registered, and the directory is not there"));
    assert!(error.message.contains("e3:"));
    assert!(!error.message.contains("e1:"));
}

#[test]
fn a_log_that_cannot_be_read_through_is_not_an_empty_one() {
    let home = Home::new("log");
    let first = home.sealed("jaaaaaaaaaa", Verdict::Pass);
    // The last line was cut off while it was being written.
    let file = fs::read_dir(home.root.join("oplog"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let mut text = fs::read(&file).unwrap();
    text.extend_from_slice(b"{\"seq\":99,\"ts\":\"2026-12");
    fs::write(&file, text).unwrap();

    assert!(registrations(&home.oplog).is_err());
    let error = home.store.list(&home.oplog).unwrap_err();
    assert_eq!(error.code, ErrorCode::SysembleInternal);
    assert!(error.message.contains("not known"));
    assert_eq!(
        home.store.verify(&home.oplog, None).unwrap_err().code,
        ErrorCode::SysembleIntegrity
    );
    // Nothing can be sealed on top of a log like that…
    let error = home
        .staged("jbbbbbbbbbb")
        .seal(&home.store, &home.oplog, |id, previous| {
            manifest(&id, "jbbbbbbbbbb", Verdict::Pass, previous)
        })
        .unwrap_err();
    assert_eq!(error.code, ErrorCode::SysembleInternal);
    // …and the sweep removes nothing but staging directories.
    fs::create_dir_all(home.store.dir.join(".staging-jzzzzzzzzzz")).unwrap();
    home.store.sweep(&home.oplog);
    assert_eq!(home.names(), ["e1"]);
    assert!(first.dir.is_dir());
}

#[test]
fn the_sweep_removes_what_an_interrupted_seal_left_and_nothing_else() {
    let home = Home::new("sweep");
    let first = home.sealed("jaaaaaaaaaa", Verdict::Pass);

    // An interrupted seal: asked for here, renamed into place, never
    // registered.
    home.asked("jbbbbbbbbbb");
    let interrupted = home.staged("jbbbbbbbbbb");
    fs::write(
        interrupted.dir().join("manifest.json"),
        serde_json::to_vec(&manifest("e2", "jbbbbbbbbbb", Verdict::Pass, None)).unwrap(),
    )
    .unwrap();
    set_mode(interrupted.dir(), true).unwrap();
    fs::rename(interrupted.dir(), home.store.dir_of("e2")).unwrap();
    std::mem::forget(interrupted);

    // A directory with a number that this log knows nothing about: the job
    // its manifest names was never asked for here.
    let foreign = home.store.dir_of("e7");
    fs::create_dir_all(&foreign).unwrap();
    fs::write(
        foreign.join("manifest.json"),
        serde_json::to_vec(&manifest("e7", "jqqqqqqqqqq", Verdict::Pass, None)).unwrap(),
    )
    .unwrap();
    // One without a manifest at all, and a staging directory.
    fs::create_dir_all(home.store.dir_of("e8")).unwrap();
    fs::create_dir_all(home.store.dir.join(".staging-jzzzzzzzzzz/frames")).unwrap();
    // Something that is not evidence's business.
    fs::write(home.store.dir.join("README"), b"hands off").unwrap();

    home.store.sweep(&home.oplog);
    assert_eq!(home.names(), ["README", "e1", "e7", "e8"]);
    assert!(first.dir.join("manifest.json").is_file());
    // The next number steps over what was left alone.
    assert_eq!(home.sealed("jcccccccccc", Verdict::Pass).id, "e9");
    assert_eq!(
        home.store.verify(&home.oplog, None).unwrap().checked,
        ["e1", "e9"]
    );
}

#[test]
fn a_registered_number_is_never_given_again_even_when_its_directory_is_gone() {
    let home = Home::new("numbers");
    let first = home.sealed("jaaaaaaaaaa", Verdict::Pass);
    remove_tree(&first.dir);
    let second = home.sealed("jbbbbbbbbbb", Verdict::Pass);
    assert_eq!(second.id, "e2");
    // And the chain goes on from the last line, directory or no directory.
    assert_eq!(
        read_manifest(&second.dir).unwrap().previous.unwrap().id,
        "e1"
    );
}

#[test]
fn the_summary_of_a_line_is_read_back() {
    assert_eq!(
        from_summary("verdict=fail workspace=build-7"),
        (Verdict::Fail, "build-7".to_string())
    );
    assert_eq!(
        from_summary("something else"),
        (Verdict::Inconclusive, String::new())
    );
}

fn list_params(value: Value) -> sysemble_api::EvidenceListParams {
    serde_json::from_value(value).unwrap()
}

fn seal_with(
    home: &Home,
    job: &str,
    created: &str,
    workspace: &str,
    verdict: Verdict,
    check: &str,
    images: &[(&str, &str)],
) -> Seal {
    home.asked(job);
    let images: Vec<(String, String)> = images
        .iter()
        .map(|(role, digest)| (role.to_string(), digest.to_string()))
        .collect();
    home.staged(job)
        .seal(&home.store, &home.oplog, |id, previous| {
            let mut manifest = manifest(&id, job, verdict, previous);
            manifest.created_at = created.to_string();
            manifest.workspace = workspace.to_string();
            manifest.inputs.check_sha256 = check.to_string();
            manifest.inputs.files = images
                .iter()
                .map(|(role, digest)| InputFile {
                    role: if role == "disk" {
                        InputRole::Disk
                    } else if role == "key" {
                        InputRole::Key
                    } else {
                        InputRole::Image
                    },
                    path: format!("{role}.img"),
                    sha256: digest.clone(),
                    size: 1,
                })
                .collect();
            manifest
        })
        .unwrap()
}

#[test]
fn index_is_derived_filterable_and_problem_rows_only_match_chain_fields() {
    let home = Home::new("index");
    let a = "a".repeat(64);
    let b = "b".repeat(64);
    let c = "c".repeat(64);
    let d = "d".repeat(64);
    let e1 = seal_with(
        &home,
        "j1",
        "2026-12-01T00:00:00.000Z",
        "dev",
        Verdict::Pass,
        &a,
        &[("image", &c)],
    );
    let _e2 = seal_with(
        &home,
        "j2",
        "2026-12-02T00:00:00.000Z",
        "dev",
        Verdict::Fail,
        &b,
        &[("disk", &d)],
    );
    let _e3 = seal_with(
        &home,
        "j3",
        "2026-12-03T00:00:00.000Z",
        "other",
        Verdict::Inconclusive,
        &b,
        &[("image", &c)],
    );
    home.store.sync_index(&home.oplog).unwrap();
    let all = home.store.list(&home.oplog).unwrap().evidence;
    let index = home.root.join("index/evidence.jsonl");
    let lines: Vec<Value> = fs::read_to_string(&index)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(lines.len(), 3);
    assert_eq!(lines[0]["id"], "e1");
    assert_eq!(lines[0]["seal_seq"], 2);
    assert_eq!(lines[0]["images"], json!([c]));
    assert_eq!(lines[0]["check_sha256"], a);

    let cases = [
        (json!({"image": c[..12]}), vec!["e1", "e3"]),
        (json!({"check": b[..12]}), vec!["e2", "e3"]),
        (json!({"verdict": "fail"}), vec!["e2"]),
        (json!({"workspace": "dev"}), vec!["e1", "e2"]),
        (json!({"job": "j3"}), vec!["e3"]),
        (
            json!({"since": "2020-01-01", "until": "2999-01-01"}),
            vec!["e1", "e2", "e3"],
        ),
        (json!({"since": "2999-01-01"}), Vec::new()),
        (json!({"limit": 1}), vec!["e3"]),
    ];
    for (value, expected) in cases {
        let listed = home
            .store
            .list_filtered(&home.oplog, &list_params(value.clone()))
            .unwrap()
            .evidence;
        assert_eq!(
            listed.iter().map(|one| one.id.as_str()).collect::<Vec<_>>(),
            expected,
            "{value}"
        );
        for one in &listed {
            assert_eq!(
                one,
                all.iter().find(|full| full.id == one.id).unwrap(),
                "{value}: filtered row differs from full row"
            );
        }
    }
    assert_eq!(
        home.store
            .list_filtered(&home.oplog, &list_params(json!({"image": "abc"})))
            .unwrap_err()
            .code,
        ErrorCode::SysembleInvalidArgument
    );

    // A registered directory that is gone is still selected by the fields
    // the chain has, and by none of the manifest-only fields.
    remove_tree(&e1.dir);
    let _ = fs::remove_file(home.root.join("index/evidence.jsonl"));
    let reopened = EvidenceStore::open(home.store.dir()).unwrap();
    reopened.sync_index(&home.oplog).unwrap();
    let by_workspace = reopened
        .list_filtered(&home.oplog, &list_params(json!({"workspace": "dev"})))
        .unwrap()
        .evidence;
    assert_eq!(by_workspace.len(), 2);
    assert_eq!(by_workspace[0].id, "e1");
    assert!(by_workspace[0].problem.is_some());
    let full = reopened.list(&home.oplog).unwrap().evidence;
    for one in &by_workspace {
        assert_eq!(
            one,
            full.iter().find(|full| full.id == one.id).unwrap(),
            "problem row differs under workspace filter"
        );
    }
    let by_verdict = reopened
        .list_filtered(&home.oplog, &list_params(json!({"verdict": "pass"})))
        .unwrap()
        .evidence;
    assert!(
        by_verdict.iter().all(|one| one.id != "e1"),
        "a problem row must not be selected by verdict: {by_verdict:?}"
    );
    let by_image = reopened
        .list_filtered(&home.oplog, &list_params(json!({"image": c[..12]})))
        .unwrap()
        .evidence;
    assert_eq!(
        by_image
            .iter()
            .map(|one| one.id.as_str())
            .collect::<Vec<_>>(),
        ["e3"]
    );
}

#[test]
fn index_rebuilds_after_deletion_corruption_short_extra_and_order_changes() {
    let home = Home::new("index-rebuild");
    let a = "a".repeat(64);
    for (job, image) in [("j1", "1".repeat(64)), ("j2", "2".repeat(64))] {
        seal_with(
            &home,
            job,
            "2026-12-01T00:00:00.000Z",
            "dev",
            Verdict::Pass,
            &a,
            &[("image", &image)],
        );
    }
    home.store.sync_index(&home.oplog).unwrap();
    let path = home.root.join("index/evidence.jsonl");
    let original = fs::read_to_string(&path).unwrap();
    let expected = home
        .store
        .list_filtered(&home.oplog, &list_params(json!({"workspace": "dev"})))
        .unwrap();
    for damage in ["delete", "bad", "short", "extra", "order"] {
        let mut lines: Vec<String> = original.lines().map(str::to_string).collect();
        match damage {
            "delete" => {
                lines.remove(0);
            }
            "bad" => {
                lines[0] = "not json".to_string();
            }
            "short" => {
                lines.pop();
            }
            "extra" => {
                lines.push(lines[0].clone());
            }
            "order" => {
                lines.swap(0, 1);
            }
            _ => unreachable!(),
        }
        fs::write(&path, lines.join("\n") + "\n").unwrap();
        let reopened = EvidenceStore::open(home.store.dir()).unwrap();
        reopened.sync_index(&home.oplog).unwrap();
        let got = reopened
            .list_filtered(&home.oplog, &list_params(json!({"workspace": "dev"})))
            .unwrap();
        assert_eq!(got, expected, "{damage}");
        let rebuilt: Vec<Value> = fs::read_to_string(&path)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert_eq!(rebuilt.len(), 2, "{damage}");
    }
}

#[test]
fn index_append_after_seal_is_seen_without_a_rebuild() {
    let home = Home::new("index-append");
    home.store.sync_index(&home.oplog).unwrap();
    let a = "a".repeat(64);
    let seal = seal_with(
        &home,
        "j1",
        "2026-12-01T00:00:00.000Z",
        "dev",
        Verdict::Pass,
        &a,
        &[("image", &a)],
    );
    let listed = home
        .store
        .list_filtered(&home.oplog, &list_params(json!({"job": "j1"})))
        .unwrap()
        .evidence;
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].id, seal.id);
    let line = fs::read_to_string(home.root.join("index/evidence.jsonl")).unwrap();
    assert!(line.contains("\"id\":\"e1\""), "{line}");
}

#[test]
fn index_write_failure_is_rebuilt_at_the_next_open() {
    let home = Home::new("index-write-failure");
    home.store.sync_index(&home.oplog).unwrap();
    let index_dir = home.root.join("index");
    fs::set_permissions(&index_dir, fs::Permissions::from_mode(0o555)).unwrap();
    let a = "a".repeat(64);
    let _seal = seal_with(
        &home,
        "j1",
        "2026-12-01T00:00:00.000Z",
        "dev",
        Verdict::Pass,
        &a,
        &[("image", &a)],
    );
    fs::set_permissions(&index_dir, fs::Permissions::from_mode(0o755)).unwrap();
    let reopened = EvidenceStore::open(home.store.dir()).unwrap();
    reopened.sync_index(&home.oplog).unwrap();
    let listed = reopened
        .list_filtered(&home.oplog, &list_params(json!({"workspace": "dev"})))
        .unwrap();
    assert_eq!(listed.evidence.len(), 1);
}

#[test]
fn explicit_limit_is_not_treated_as_no_filter() {
    let home = Home::new("explicit-limit");
    let check = "a".repeat(64);
    for number in 0..101 {
        let job = format!("j{number:010}");
        seal_with(
            &home,
            &job,
            "2026-12-01T00:00:00.000Z",
            "dev",
            Verdict::Pass,
            &check,
            &[],
        );
    }
    home.store.sync_index(&home.oplog).unwrap();
    assert_eq!(home.store.list(&home.oplog).unwrap().evidence.len(), 101);
    let params = sysemble_api::EvidenceListParams {
        workspace: None,
        verdict: None,
        image: None,
        check: None,
        job: None,
        since: None,
        until: None,
        limit: Some(100),
    };
    let listed = home.store.list_filtered(&home.oplog, &params).unwrap();
    assert_eq!(listed.evidence.len(), 100);
}

#[test]
fn old_index_format_is_rebuilt() {
    let home = Home::new("index-old-format");
    let a = "a".repeat(64);
    seal_with(
        &home,
        "j1",
        "2026-12-01T00:00:00.000Z",
        "dev",
        Verdict::Pass,
        &a,
        &[],
    );
    home.store.sync_index(&home.oplog).unwrap();
    let path = home.root.join("index/evidence.jsonl");
    let mut value: Value =
        serde_json::from_str(fs::read_to_string(&path).unwrap().lines().next().unwrap()).unwrap();
    value.as_object_mut().unwrap().remove("created_at");
    value.as_object_mut().unwrap().remove("reason");
    fs::write(&path, format!("{value}\n")).unwrap();
    let reopened = EvidenceStore::open(home.store.dir()).unwrap();
    reopened.sync_index(&home.oplog).unwrap();
    let listed = reopened
        .list_filtered(&home.oplog, &list_params(json!({"workspace": "dev"})))
        .unwrap();
    assert_eq!(listed.evidence.len(), 1);
}
