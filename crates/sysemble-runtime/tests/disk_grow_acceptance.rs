//! Growing the disk of a local image and of a workspace (design 0031 §4,
//! §6.4): larger only, only while nothing runs on it, and whole or not at
//! all when the runtime ends in the middle.

mod install_support;
mod support;

use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};

use install_support::*;
use serde_json::{json, Value};
use support::*;
use sysemble_api::Lang;

// ---- A local image.

fn grown(disk: &[u8], bytes: u64) -> Vec<u8> {
    let mut grown = disk.to_vec();
    grown.resize(bytes as usize, 0);
    grown
}

#[test]
fn a_local_image_grows_and_has_the_digest_of_what_it_is_then() {
    let bench = Bench::new("grow-image");
    let (image, disk) = bench.image("deb");
    for size in [1, 4] {
        bench.refused(
            "image.grow",
            json!({"name": "deb", "disk_gb": size}),
            "SYSEMBLE_INVALID_ARGUMENT",
        );
    }
    assert_eq!(
        bench.done("image.list", json!({}))["images"],
        json!([image])
    );
    let after = bench.done("image.grow", json!({"name": "deb", "disk_gb": 6}));
    let whole = grown(&disk, 6 * GB);
    assert_eq!(after["bytes"], 6 * GB, "{after}");
    assert_eq!(after["sha256"], sha256(&whole), "{after}");
    for field in [
        "name",
        "reference",
        "created_at",
        "iso",
        "cpus",
        "memory_mb",
    ] {
        assert_eq!(after[field], image[field], "{field}: {after}");
    }
    let dir = bench.home().join("local-images/deb");
    assert!(fs::read(dir.join("disk.img")).unwrap() == whole);
    assert_eq!(mode(&dir.join("disk.img")), 0o400);
    let row = bench.history("image.grow").pop().unwrap();
    assert_eq!(row["target"], "image:deb", "{row}");
    assert_eq!(row["actor"], "user", "{row}");
}

#[test]
fn growing_an_image_is_shown_with_how_far_it_has_come() {
    let bench = Bench::with("grow-progress", &|config| config.disk_gb = 32 * GB);
    let (image, _) = bench.image("deb");
    let before = image["bytes"].as_u64().unwrap();
    let total = before + 8 * 32 * GB;
    let runtime = bench.runtime.runtime();
    let grow = json!({"name": "deb", "disk_gb": 8});
    let mut seen = Vec::new();
    std::thread::scope(|scope| {
        let growing = scope.spawn(|| as_the_user(runtime, "image.grow", grow, Lang::En).unwrap());
        while !growing.is_finished() {
            let one = bench.done("image.list", json!({}))["images"][0].clone();
            if one["progress"].is_object() {
                assert_eq!(one["progress"]["total_bytes"], total, "{one}");
                seen.push(one["progress"]["done_bytes"].as_u64().unwrap());
            }
        }
        // It is what it was made into, and no longer being made.
        let after = growing.join().unwrap();
        assert!(after.get("progress").is_none(), "{after}");
        assert_eq!(
            bench.done("image.list", json!({}))["images"],
            json!([after])
        );
    });
    assert!(seen.is_sorted(), "{seen:?}");
    assert!(
        seen.iter().any(|done| (1..total).contains(done)),
        "{seen:?}"
    );
}

#[test]
fn a_damaged_image_does_not_get_a_good_digest_by_growing() {
    let bench = Bench::new("grow-damaged");
    let (image, _) = bench.image("deb");
    let disk = bench.home().join("local-images/deb/disk.img");
    fs::set_permissions(&disk, fs::Permissions::from_mode(0o600)).unwrap();
    write_at(&disk, b"other", 512);
    bench.refused(
        "image.grow",
        json!({"name": "deb", "disk_gb": 6}),
        "SYSEMBLE_INTERNAL",
    );
    assert_eq!(
        bench.done("image.list", json!({}))["images"],
        json!([image])
    );
    assert_eq!(length(&disk), 4 * GB);
}

#[test]
fn an_interrupted_growth_is_undone_and_an_interrupted_removal_is_finished() {
    let manifest = |dir: &Path| -> Value {
        serde_json::from_slice(&fs::read(dir.join("manifest.json")).unwrap()).unwrap()
    };
    let flag = |dir: &Path| {
        let mut changed = manifest(dir);
        changed["growing"] = json!(true);
        fs::write(dir.join("manifest.json"), changed.to_string()).unwrap();
    };
    let lengthen = |dir: &Path, mode: u32| {
        let disk = dir.join("disk.img");
        fs::set_permissions(&disk, fs::Permissions::from_mode(0o600)).unwrap();
        fs::File::options()
            .write(true)
            .open(&disk)
            .unwrap()
            .set_len(6 * GB)
            .unwrap();
        fs::set_permissions(&disk, fs::Permissions::from_mode(mode)).unwrap();
    };
    for step in ["said", "made longer", "read through"] {
        let bench = Bench::new("grow-cut");
        let (image, disk) = bench.image("deb");
        let bench = bench.restarted(|home| {
            let dir = home.join("local-images/deb");
            flag(&dir);
            match step {
                "said" => {}
                "made longer" => lengthen(&dir, 0o600),
                _ => lengthen(&dir, 0o400),
            }
        });
        assert_eq!(
            bench.done("image.list", json!({}))["images"],
            json!([image]),
            "{step}"
        );
        let dir = bench.home().join("local-images/deb");
        assert!(fs::read(dir.join("disk.img")).unwrap() == disk, "{step}");
        assert_eq!(mode(&dir.join("disk.img")), 0o400, "{step}");
        assert!(manifest(&dir).get("growing").is_none(), "{step}");
        let after = bench.done("image.grow", json!({"name": "deb", "disk_gb": 6}));
        assert_eq!(after["sha256"], sha256(&grown(&disk, 6 * GB)), "{step}");
    }
    // Removed in the middle of removing it: nothing of it takes the name.
    let bench = Bench::new("rm-cut");
    bench.image("deb");
    let bench = bench.restarted(|home| {
        let images = home.join("local-images");
        fs::rename(images.join("deb"), images.join(".gone-deb")).unwrap();
        fs::remove_file(images.join(".gone-deb/manifest.json")).unwrap();
    });
    assert!(entries(&bench.home().join("local-images")).is_empty());
    bench.image("deb");
}

// ---- A workspace.

fn disk_of(bench: &Bench, name: &str) -> PathBuf {
    bench
        .home()
        .join("workspaces")
        .join(name)
        .join("vm-disk.img")
}

fn grow(size: u64) -> Value {
    json!({"env": "dev", "disk_gb": size})
}

#[test]
fn a_stopped_workspaces_disk_grows_and_what_is_on_it_stays() {
    let bench = Bench::new("grow-env");
    bench.up("dev", json!({"display": true}));
    let disk = disk_of(&bench, "dev");
    bench.refused("env.grow", grow(2), "SYSEMBLE_BUSY");
    bench.call("env.down", json!({"env": "dev"})).unwrap();
    let before = [9u8; 4096].to_vec();
    fs::write(&disk, &before).unwrap();
    let done = bench.done("env.grow", grow(2));
    assert_eq!(done["env"], "dev", "{done}");
    assert_eq!(done["disk_bytes_before"], before.len(), "{done}");
    assert_eq!(done["disk_bytes"], 2 * GB, "{done}");
    assert!(
        done["note"].as_str().unwrap().contains("resize2fs"),
        "{done}"
    );
    assert!(fs::read(&disk).unwrap() == grown(&before, 2 * GB));
    for size in [1, 2] {
        bench.refused("env.grow", grow(size), "SYSEMBLE_INVALID_ARGUMENT");
    }
    // It starts with it, and the history says who did it.
    bench.up("dev", json!({}));
    assert_eq!(length(&disk), 2 * GB);
    let status = bench.call("env.status", json!({"env": "dev"})).unwrap();
    assert_eq!(status["disk_bytes"], 2 * GB, "{status}");
    // What was added takes no room on the host until it is written to.
    let used = status["disk_used_bytes"].as_u64().unwrap();
    assert!(used > 0 && used < GB, "{status}");
    assert_eq!(used, fs::metadata(&disk).unwrap().blocks() * 512);
    let row = bench.history("env.grow").pop().unwrap();
    assert_eq!(row["target"], "dev", "{row}");
    assert_eq!(row["actor"], "user", "{row}");
}

#[test]
fn a_workspace_that_starts_is_suspended_or_archived_does_not_grow() {
    let bench = Bench::new("grow-not");
    // While it is being started its disk is spoken for.
    bench.script("dev", "start-held", "");
    let started = bench.client.call(
        "env.up",
        json!({"name": "dev", "repo": bench.fixture.repo, "display": true}),
    );
    let job = result(&started)["job"].as_str().unwrap().to_string();
    bench.until("its helper is there", || {
        bench.home().join("workspaces/dev/state.json").is_file()
    });
    bench.refused("env.grow", grow(2), "SYSEMBLE_BUSY");
    fs::remove_file(bench.home().join("stand-in/helpers/dev/start-held")).unwrap();
    assert_eq!(
        bench.client.wait_job(&job, 20)["result"]["state"],
        "succeeded"
    );

    let disk = disk_of(&bench, "dev");
    let before = length(&disk);
    bench.call("env.takeover", json!({"env": "dev"})).unwrap();
    bench.done("env.suspend", json!({"env": "dev", "action": "suspend"}));
    let error = bench.refused("env.grow", grow(2), "SYSEMBLE_BUSY");
    assert!(
        error["message"].as_str().unwrap().contains("挂起"),
        "{error}"
    );
    assert_eq!(length(&disk), before);
    // Without its memory it is a stopped one like any other.
    bench.done("env.suspend", json!({"env": "dev", "action": "discard"}));
    bench.done("env.grow", grow(2));
    bench.up("dev", json!({}));

    // Removed while a workspace that came of it is there.
    bench.call("env.handback", json!({"env": "dev"})).unwrap();
    let kept = bench.call("env.checkpoint", json!({"env": "dev"})).unwrap();
    let kept = kept["checkpoint"].as_str().unwrap();
    bench.up("two", json!({"from": format!("dev:{kept}")}));
    let removed = bench.call("env.rm", json!({"env": "dev"})).unwrap();
    assert_eq!(removed["archived"], true, "{removed}");
    bench.refused("env.grow", grow(3), "SYSEMBLE_PROTECTED");
}

#[test]
fn a_checkpoint_brings_back_the_size_it_was_made_with() {
    let bench = Bench::new("grow-back");
    bench.up("dev", json!({}));
    let disk = disk_of(&bench, "dev");
    fs::write(&disk, [9u8; 4096]).unwrap();
    let base = length(&disk);
    let checkpoint = || {
        bench.call("env.checkpoint", json!({"env": "dev"})).unwrap()["checkpoint"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let restore = |to: &str| {
        bench
            .call("env.restore", json!({"env": "dev", "checkpoint": to}))
            .unwrap()
    };
    let small = checkpoint();
    bench.call("env.down", json!({"env": "dev"})).unwrap();
    bench.done("env.grow", grow(2));
    bench.up("dev", json!({}));
    let large = checkpoint();
    let kept = |id: &str| {
        length(
            &bench
                .home()
                .join("workspaces/dev/checkpoints")
                .join(id)
                .join("disk.img"),
        )
    };
    // The one from before was not touched, and each brings its own size.
    assert_eq!((kept(&small), kept(&large)), (base, 2 * GB));
    restore(&small);
    assert_eq!(length(&disk), base);
    assert_eq!(
        bench.call("env.status", json!({"env": "dev"})).unwrap()["state"],
        "ready"
    );
    restore(&large);
    assert_eq!(length(&disk), 2 * GB);
    restore(&small);
    // It can grow again from there, and a reset is the base image's size.
    bench.call("env.down", json!({"env": "dev"})).unwrap();
    bench.done("env.grow", grow(3));
    assert_eq!(length(&disk), 3 * GB);
    // A workspace made of a checkpoint has the checkpoint's size.
    bench.up("two", json!({"from": format!("dev:{large}")}));
    assert_eq!(length(&disk_of(&bench, "two")), 2 * GB);
    bench.call("env.reset", json!({"env": "dev"})).unwrap();
    let image = bench.fixture.image_root.join("0.5.0/disk.img");
    assert_eq!(length(&disk), length(&image));
}

#[test]
fn what_is_added_to_a_workspaces_disk_must_fit() {
    let bench = Bench::with("grow-room", &|config| {
        config.disk_free_bytes = Some((1 << 30) + 2 * GB);
    });
    bench.up("dev", json!({}));
    bench.call("env.down", json!({"env": "dev"})).unwrap();
    bench.refused("env.grow", grow(3), "SYSEMBLE_INVALID_ARGUMENT");
    bench.done("env.grow", grow(2));
    bench.done("env.grow", grow(4));
    assert_eq!(length(&disk_of(&bench, "dev")), 4 * GB);
}
