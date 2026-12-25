//! `image: local:<name>` in a peer target's definition, and the disks a peer
//! target can have beside its main one (design 0031 §2, §5, §6.1): targets
//! of a workspace over the scripted helper. Checks and verdicts are in
//! `local_image_verdict_acceptance.rs`.

mod install_support;
mod support;

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

use install_support::*;
use serde_json::{json, Value};
use sysemble_runtime::gc::{self, GcOptions};

const LOCAL: &str = "apiVersion: sysemble.dev/target/v1\nimage: local:deb\narch: aarch64\nbackend: peer\nmemory_mb: 512\nnetwork: none\n";

/// A runtime with the workspace `dev`, the local image `deb` and a
/// definition that starts from it.
fn bench(tag: &str) -> (Bench, Vec<u8>) {
    let bench = Bench::new(tag);
    bench.up("dev", json!({"display": true}));
    let (_, disk) = bench.image("deb");
    bench.share("local.yaml", LOCAL);
    (bench, disk)
}

fn target(name: &str, file: &str) -> Value {
    json!({"env": "dev", "name": name, "file": file})
}

fn dir_of(bench: &Bench, name: &str) -> PathBuf {
    bench.home().join("targets/dev").join(name).join("peer")
}

fn starts(bench: &Bench) -> usize {
    bench
        .helpers
        .places(|line| line["sent"]["event"] == "ready")
        .len()
}

/// `target.up` is refused with this code, before a helper is started and
/// with nothing left of it. The refusal.
fn not_up(bench: &Bench, file: &str, code: &str) -> Value {
    let before = starts(bench);
    let error = bench.call("target.up", target("t1", file)).unwrap_err();
    assert_eq!(error["code"], code, "{file}: {error}");
    assert_eq!(starts(bench), before, "{file}");
    assert!(!dir_of(bench, "t1").exists(), "{file}");
    error
}

// ---- The image.

#[test]
fn a_target_starts_on_its_own_copy_of_the_disk_and_of_the_variables() {
    let (bench, disk) = bench("local-up");
    let image = bench.home().join("local-images/deb");
    let images = || {
        ["disk.img", "efi-vars.fd", "manifest.json"].map(|name| fs::read(image.join(name)).unwrap())
    };
    let before = images();
    bench.call("target.up", target("t1", "local.yaml")).unwrap();
    bench.call("target.up", target("t2", "local.yaml")).unwrap();
    for name in ["t1", "t2"] {
        let dir = dir_of(&bench, name);
        assert!(fs::read(dir.join("disk.img")).unwrap() == disk, "{name}");
        assert_eq!(
            fs::read(dir.join("efi-vars.fd")).unwrap(),
            b"variables of deb",
            "{name}"
        );
        assert_eq!(mode(&dir.join("disk.img")), 0o600);
        assert_eq!(mode(&dir.join("efi-vars.fd")), 0o600);
        // A machine like any other target's: no disc, no other disk.
        assert!(storage_of(&words_of(&dir)).is_empty());
    }
    // What the guests write is theirs alone.
    write_at(&dir_of(&bench, "t1").join("disk.img"), b"written", 512);
    fs::write(dir_of(&bench, "t1").join("efi-vars.fd"), "changed").unwrap();
    assert!(fs::read(dir_of(&bench, "t2").join("disk.img")).unwrap() == disk);
    assert!(images() == before);
    // Stopped and started again it goes on with what it had.
    let t1 = json!({"env": "dev", "name": "t1"});
    bench
        .call(
            "target.down",
            json!({"env": "dev", "name": "t1", "keep": true}),
        )
        .unwrap();
    bench.call("target.up", t1.clone()).unwrap();
    assert_eq!(
        fs::read(dir_of(&bench, "t1").join("efi-vars.fd")).unwrap(),
        b"changed"
    );
    // With the image gone, what was made from it runs on.
    bench.done("image.rm", json!({"name": "deb"}));
    bench
        .call(
            "target.down",
            json!({"env": "dev", "name": "t1", "keep": true}),
        )
        .unwrap();
    bench.call("target.up", t1.clone()).unwrap();
    bench.call("target.down", t1).unwrap();
    let error = bench
        .call("target.up", target("t1", "local.yaml"))
        .unwrap_err();
    assert_eq!(error["code"], "SYSEMBLE_NOT_FOUND", "{error}");
}

#[test]
fn an_image_that_is_missing_damaged_or_being_changed_is_refused_before_anything_starts() {
    let (bench, disk) = bench("local-damaged");
    let dir = bench.home().join("local-images/deb");
    bench.share("other.yaml", LOCAL.replace("local:deb", "local:none"));
    let error = not_up(&bench, "other.yaml", "SYSEMBLE_NOT_FOUND");
    // Which there are, and whose they are to make.
    let message = error["message"].as_str().unwrap();
    assert!(
        message.contains("deb") && message.contains("user"),
        "{message}"
    );

    let manifest = fs::read(dir.join("manifest.json")).unwrap();
    let write = |name: &str, bytes: &[u8]| {
        let path = dir.join(name);
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        fs::write(path, bytes).unwrap();
    };
    let mut other = disk.clone();
    other[600] ^= 1;
    let mut growing: Value = serde_json::from_slice(&manifest).unwrap();
    growing["growing"] = json!(true);
    // Good once does not make it good for ever.
    bench.call("target.up", target("t9", "local.yaml")).unwrap();
    bench
        .call("target.down", json!({"env": "dev", "name": "t9"}))
        .unwrap();
    for (name, wrong) in [
        ("disk.img", other.as_slice()),
        ("disk.img", &disk[..disk.len() - 512]),
        ("disk.img", b""),
        ("efi-vars.fd", b"other variables"),
        ("efi-vars.fd", b""),
        ("manifest.json", b"{"),
        ("manifest.json", growing.to_string().as_bytes()),
    ] {
        let good = fs::read(dir.join(name)).unwrap();
        write(name, wrong);
        let error = not_up(&bench, "local.yaml", "SYSEMBLE_INVALID_ARGUMENT");
        let message = error["message"].as_str().unwrap();
        assert!(message.starts_with("image:"), "{message}");
        assert!(message.contains("deb"), "{message}");
        write(name, &good);
    }
    for name in ["disk.img", "efi-vars.fd"] {
        let good = fs::read(dir.join(name)).unwrap();
        fs::remove_file(dir.join(name)).unwrap();
        not_up(&bench, "local.yaml", "SYSEMBLE_INVALID_ARGUMENT");
        fs::write(dir.join(name), good).unwrap();
    }
    bench.call("target.up", target("t1", "local.yaml")).unwrap();
}

#[test]
fn only_a_peer_target_starts_from_a_local_image_and_only_by_its_name() {
    let (bench, _) = bench("local-refused");
    let emulated = LOCAL
        .replace("backend: peer\n", "")
        .replace("network: none\n", "");
    // Also where a file of that name is in the shared directory.
    bench.share("local:deb", [7u8; 4096]);
    for (what, text) in [
        ("emulated", emulated),
        ("no name", LOCAL.replace("local:deb", "\"local:\"")),
        (
            "no name an image has",
            LOCAL.replace("local:deb", "local:Deb"),
        ),
        ("a way out", LOCAL.replace("local:deb", "local:../deb")),
        (
            "a path below",
            LOCAL.replace("local:deb", "local:deb/disk.img"),
        ),
    ] {
        bench.share("wrong.yaml", &text);
        let error = not_up(&bench, "wrong.yaml", "SYSEMBLE_INVALID_ARGUMENT");
        let message = error["message"].as_str().unwrap();
        assert!(message.contains("image:"), "{what}: {message}");
    }
    // The other way of writing it is a directory called `local`.
    bench.share("wrong.yaml", LOCAL.replace("local:deb", "local/deb"));
    not_up(&bench, "wrong.yaml", "SYSEMBLE_INVALID_ARGUMENT");
    bench.share("local/deb", [8u8; 4096]);
    bench.call("target.up", target("t1", "wrong.yaml")).unwrap();
    let disk = fs::read(dir_of(&bench, "t1").join("disk.img")).unwrap();
    assert_eq!(disk, [8u8; 4096]);
}

#[test]
fn a_target_from_a_local_image_gets_the_devices_it_asks_for() {
    let (bench, _) = bench("local-devices");
    bench.share(
        "devices.yaml",
        LOCAL.replace(
            "network: none\n",
            "outbound: true\nsound: true\ndisks:\n  - size_gb: 1\n",
        ),
    );
    // The agent has to ask first, as for every way out.
    let asked = bench.client.call_as(
        "target.up",
        json!({"env": "dev", "name": "t1", "file": "devices.yaml"}),
        "agent",
    );
    assert!(asked["result"].get("instance").is_none(), "{asked}");
    assert!(!dir_of(&bench, "t1").exists(), "{asked}");
    bench.done("target.up", target("t2", "devices.yaml"));
    let words = words_of(&dir_of(&bench, "t2"));
    for option in ["--outbound-mac", "--sound", "--data-disk"] {
        assert!(words.contains(&option.to_string()), "{option}: {words:?}");
    }
    let variables = fs::read(dir_of(&bench, "t2").join("efi-vars.fd")).unwrap();
    assert_eq!(variables, b"variables of deb");
}

// ---- Disks beside the main one.

const DISKS: &str = "disks:\n  - image: images/stick.img\n    readonly: false\n  - size_gb: 2\n  - image: images/driver.iso\n    readonly: true\n";

fn with_disks(bench: &Bench) {
    bench.share("images/a.img", [7u8; 4096]);
    bench.share("images/stick.img", [5u8; 2048]);
    bench.share("images/driver.iso", [6u8; 1024]);
    bench.share(
        "disks.yaml",
        LOCAL.replace("local:deb", "images/a.img") + DISKS,
    );
}

#[test]
fn a_peer_target_has_its_disks_until_it_is_removed_and_never_writes_to_the_shared_ones() {
    let (bench, _) = bench("disks-life");
    with_disks(&bench);
    bench.call("target.up", target("t1", "disks.yaml")).unwrap();
    let dir = dir_of(&bench, "t1");
    let file = |name: &str| dir.join(name).display().to_string();
    let words = [
        "--usb-disk",
        &file("stick-1.img"),
        "--data-disk",
        &file("blank-2.img"),
        "--usb-disk-ro",
        &file("stick-3.img"),
    ];
    assert_eq!(storage_of(&words_of(&dir)), words);
    assert_eq!(fs::read(dir.join("stick-1.img")).unwrap(), [5u8; 2048]);
    assert_eq!(fs::read(dir.join("stick-3.img")).unwrap(), [6u8; 1024]);
    assert_eq!(length(&dir.join("blank-2.img")), 2 * GB);
    for name in ["stick-1.img", "blank-2.img", "stick-3.img"] {
        assert_eq!(mode(&dir.join(name)), 0o600, "{name}");
    }
    // Written to, stopped and started again: still there, in the same order,
    // and the files it was made of are as they were.
    write_at(&dir.join("stick-1.img"), b"written", 0);
    write_at(&dir.join("blank-2.img"), b"written", 0);
    bench
        .call(
            "target.down",
            json!({"env": "dev", "name": "t1", "keep": true}),
        )
        .unwrap();
    bench
        .call("target.up", json!({"env": "dev", "name": "t1"}))
        .unwrap();
    assert_eq!(storage_of(&words_of(&dir)), words);
    for name in ["stick-1.img", "blank-2.img"] {
        assert_eq!(
            &fs::read(dir.join(name)).unwrap()[..7],
            b"written",
            "{name}"
        );
    }
    let shared = bench.fixture.repo.join("images");
    assert_eq!(fs::read(shared.join("stick.img")).unwrap(), [5u8; 2048]);
    assert_eq!(fs::read(shared.join("driver.iso")).unwrap(), [6u8; 1024]);
    bench
        .call("target.down", json!({"env": "dev", "name": "t1"}))
        .unwrap();
    assert!(!dir.exists());
}

#[test]
fn a_disk_that_will_not_do_is_refused_before_anything_starts() {
    let (bench, _) = bench("disks-refused");
    with_disks(&bench);
    let repo = &bench.fixture.repo;
    let mut qcow2 = vec![0u8; 1024];
    qcow2[..4].copy_from_slice(b"QFI\xfb");
    bench.share("images/qcow2.img", qcow2);
    std::os::unix::fs::symlink("stick.img", repo.join("images/link.img")).unwrap();
    let main = LOCAL.replace("local:deb", "images/a.img");
    let stick = |path: &str| format!("disks:\n  - image: {path}\n    readonly: true\n");
    let empty = |sizes: &[u32]| {
        sizes.iter().fold("disks:\n".to_string(), |text, size| {
            format!("{text}  - size_gb: {size}\n")
        })
    };
    for (what, disks) in [
        ("not there", stick("images/none.img")),
        ("a link", stick("images/link.img")),
        ("not raw", stick("images/qcow2.img")),
        ("out of /work", stick("../a.img")),
        ("a local image", stick("local:deb")),
        ("too large", empty(&[65])),
        ("five", empty(&[1, 1, 1, 1, 1])),
        (
            "not said whether it is written to",
            "disks:\n  - image: images/stick.img\n".to_string(),
        ),
    ] {
        bench.share("wrong.yaml", format!("{main}{disks}"));
        let error = not_up(&bench, "wrong.yaml", "SYSEMBLE_INVALID_ARGUMENT");
        let message = error["message"].as_str().unwrap();
        assert!(message.contains("disks"), "{what}: {message}");
    }
    // An emulated target keeps its own rule: nothing it can write to.
    let emulated = main
        .replace("backend: peer\n", "")
        .replace("network: none\n", "");
    bench.share("wrong.yaml", format!("{emulated}{DISKS}"));
    let error = not_up(&bench, "wrong.yaml", "SYSEMBLE_INVALID_ARGUMENT");
    let message = error["message"].as_str().unwrap();
    assert!(message.contains("readonly: true"), "{message}");
}

#[test]
fn empty_disks_that_could_fill_the_host_are_refused() {
    // A GB so large that no host has room for one of them.
    let bench = Bench::with("disks-room", &|config| config.disk_gb = 1 << 50);
    bench.up("dev", json!({}));
    bench.share("images/a.img", [7u8; 4096]);
    bench.share(
        "large.yaml",
        LOCAL.replace("local:deb", "images/a.img") + "disks:\n  - size_gb: 1\n",
    );
    let error = bench
        .call("target.up", target("t1", "large.yaml"))
        .unwrap_err();
    let message = error["message"].as_str().unwrap();
    assert!(message.contains("disks:"), "{error}");
    assert!(!dir_of(&bench, "t1").exists());
}

/// Design 0028: the memory and what is on the disks belong together, all of
/// the disks the guest can write to.
#[test]
fn a_suspended_target_goes_on_with_all_its_disks_as_they_were() {
    let (bench, _) = bench("disks-suspend");
    with_disks(&bench);
    bench.share("both.yaml", format!("{LOCAL}{DISKS}"));
    bench.call("target.up", target("t1", "both.yaml")).unwrap();
    bench.call("env.takeover", json!({"env": "dev"})).unwrap();
    let dir = dir_of(&bench, "t1");
    let files = ["disk.img", "efi-vars.fd", "stick-1.img", "blank-2.img"];
    let write = |bytes: &[u8]| {
        for name in files {
            write_at(&dir.join(name), bytes, 0);
        }
    };
    let read = || files.map(|name| fs::read(dir.join(name)).unwrap()[..4].to_vec());
    let act = |action: &str| {
        bench.ask(
            "target.suspend",
            json!({"env": "dev", "name": "t1", "action": action}),
        )
    };
    let then = [b"then"; 4].map(|bytes| bytes.to_vec());
    write(b"then");
    let words = words_of(&dir);
    act("suspend").unwrap();
    // The guest got as far as writing to each of them in a start that failed.
    bench.script("dev.t1", "restore-fails", "no such luck");
    act("resume").unwrap_err();
    write(b"late");
    act("resume").unwrap();
    assert_eq!(read(), then);
    let restored = words_of(&dir);
    assert!(restored.contains(&"--restore".to_string()), "{restored:?}");
    assert_eq!(storage_of(&restored), storage_of(&words));

    act("suspend").unwrap();
    write(b"late");
    act("discard").unwrap();
    assert_eq!(read(), then);
    assert_eq!(
        entries(&dir)
            .iter()
            .filter(|name| name.contains("suspend"))
            .count(),
        0
    );

    // Kept on a machine with other disks it is good for discarding only.
    bench
        .call("target.up", json!({"env": "dev", "name": "t1"}))
        .unwrap();
    act("suspend").unwrap();
    let path = dir.join("suspended/suspended.json");
    let mut record: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    record["machine"]["disks"] = json!("blank-1.img");
    fs::write(&path, record.to_string()).unwrap();
    let error = act("resume").unwrap_err();
    assert_eq!(error["code"], "SYSEMBLE_HOST_UNSUPPORTED", "{error}");
    assert_eq!(error["details"]["changed"], json!(["disks"]), "{error}");
}

// ---- What takes room.

#[test]
fn gc_and_doctor_leave_images_and_installations_alone_and_say_what_images_take() {
    let (bench, _) = bench("local-gc");
    bench.start("zebra");
    bench.guest_writes("zebra", b"half installed");
    let kept = bench.outside.path().join("kept");
    copy_tree(&bench.home().join("local-images/deb"), &kept);
    let before = fs::read(bench.peer("zebra").join("disk.img")).unwrap();
    let options = |dry_run: bool| GcOptions {
        dry_run,
        creation_grace: std::time::Duration::ZERO,
        now: std::time::SystemTime::now() + std::time::Duration::from_secs(400 * 86_400),
        ssh_socket_root: Some(bench.outside.path().join("no-sockets")),
        ..GcOptions::default()
    };
    for dry_run in [true, false] {
        let done = gc::run_with(
            bench.home(),
            Some(bench.supervisor().clone()),
            options(dry_run),
        )
        .unwrap();
        let done = serde_json::to_value(done).unwrap();
        for item in done["removed"].as_array().unwrap() {
            let path = item["path"].as_str().unwrap();
            assert!(!path.contains("installs"), "{item}");
            assert!(!path.contains("local-images"), "{item}");
        }
        let said = done["skipped"]
            .as_array()
            .unwrap()
            .iter()
            .find(|one| one["id"] == "local-images")
            .unwrap_or_else(|| panic!("nothing of local images: {done}"))["reason"]
            .as_str()
            .unwrap()
            .to_string();
        assert!(said.contains("deb") && said.contains("App"), "{said}");
        assert!(!done.to_string().contains("zebra"), "{done}");
    }
    for name in entries(&kept) {
        let now = fs::read(bench.home().join("local-images/deb").join(&name)).unwrap();
        assert!(now == fs::read(kept.join(&name)).unwrap(), "{name}");
    }
    assert!(fs::read(bench.peer("zebra").join("disk.img")).unwrap() == before);
    assert_eq!(bench.status("zebra")["state"], "running");

    // The app is told of the installations too, which are the user's.
    let ids = |answer: Value| names_of(&answer["skipped"], "id");
    let dry = json!({"dry_run": true});
    let agents = bench.on_the_socket("gc", dry.clone(), "agent").unwrap();
    assert!(!ids(agents).contains(&"installs".to_string()));
    assert!(ids(bench.done("gc", dry)).contains(&"installs".to_string()));
    let checks = |answer: &Value| names_of(&answer["checks"], "name");
    let agents = bench.on_the_socket("doctor", json!({}), "agent").unwrap();
    let users = bench.done("doctor", json!({}));
    for (answer, installs) in [(&agents, false), (&users, true)] {
        let names = checks(answer);
        assert!(
            names.contains(&"runtime-local-images".to_string()),
            "{names:?}"
        );
        assert_eq!(names.contains(&"runtime-installs".to_string()), installs);
    }
    assert!(!agents.to_string().contains("zebra"), "{agents}");
    // Said in the language it is asked in, and only where there is one.
    let bench = Bench::new("local-none");
    for (method, field) in [("gc", "skipped"), ("doctor", "checks")] {
        let answer = bench.done(
            method,
            if method == "gc" {
                json!({"dry_run": true})
            } else {
                json!({})
            },
        );
        let text = answer[field].to_string();
        assert!(!text.contains("local-images"), "{text}");
    }
}
