use super::*;
use serde_json::json;
use std::fs;

struct Root(PathBuf);

impl std::ops::Deref for Root {
    type Target = std::path::Path;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl Drop for Root {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn root(tag: &str) -> Root {
    let root = std::env::temp_dir().join(format!(
        "sysemble-roster-{tag}-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    Root(root)
}

/// A record as `target.json` holds it, with number `slot` (none: an M2
/// record) and interfaces on `nets`.
fn record_text(slot: Option<u8>, nets: &[&str]) -> Vec<u8> {
    let mut value = json!({
        "version": 1,
        "instance": "5f0c2a9e7b1d4c3a8e6f0a1b2c3d4e5f",
        "definition_sha256": "00",
        "arch": "x86_64",
        "memory_mb": 1024,
        "display": false,
        "access": null,
        "boot": 1,
        "started_at": "2026-12-06T12:00:00.000Z",
        "state": "running",
        "exit_code": null,
        "stopped_at": null
    });
    if let Some(slot) = slot {
        value["slot"] = json!(slot);
        value["launch_version"] = json!(2);
    }
    value["nics"] = json!(nets
        .iter()
        .enumerate()
        .map(|(index, net)| json!({"net": net, "mac": "52:54:00:00:00:01", "tap": format!("sxt-1-{}", index + 1)}))
        .collect::<Vec<_>>());
    serde_json::to_vec(&value).unwrap()
}

fn put(dir: &Path, name: &str, bytes: &[u8]) {
    fs::create_dir_all(dir).unwrap();
    fs::write(dir.join(name), bytes).unwrap();
}

#[test]
fn names_paths_and_numbers_follow_the_design() {
    assert_eq!(state_dir_of("main"), "/var/tmp/sysemble-target");
    assert_eq!(state_dir_of("server"), "/var/tmp/sysemble-target-server");
    assert_eq!(ssh_host_port_of(1), 2222);
    assert_eq!(ssh_host_port_of(8), 2229);
    assert_eq!(bridge_of(4), "sxb-4");
    assert_eq!(tap_of(8, 4), "sxt-8-4");
    // The longest interface names fit the 15 bytes Linux allows.
    assert!(tap_of(8, 4).len() <= 15 && bridge_of(4).len() <= 15);
}

#[test]
fn an_m2_target_is_moved_to_main_and_read_as_number_one() {
    let root = root("move");
    let ws = root.join("dev");
    put(&ws, "target.json", &record_text(None, &[]));
    put(&ws, "target.yaml", b"image: x\n");
    put(&ws.join("serial"), "boot-1.raw", b"hello");
    put(&ws.join("frames"), "1.png", b"png");
    let roster = Roster::open(&root, "dev").unwrap();
    assert_eq!(roster.names().unwrap(), ["main"]);
    assert!(!ws.join("target.json").exists());
    assert_eq!(
        fs::read(ws.join("main/serial/boot-1.raw")).unwrap(),
        b"hello"
    );
    assert!(ws.join("main/frames/1.png").exists());
    let record = roster.store("main").load().unwrap().unwrap();
    assert_eq!((record.slot, record.launch_version), (1, 1));
    assert!(record.nics.is_empty());
    // Opening again changes nothing.
    let again = Roster::open(&root, "dev").unwrap();
    assert_eq!(again.names().unwrap(), ["main"]);
}

#[test]
fn a_move_that_stopped_half_way_is_finished_by_the_next_open() {
    let root = root("half");
    let ws = root.join("dev");
    // The record and the serial log are moved; the definition is not yet.
    put(&ws.join(MOVING), "target.json", &record_text(None, &[]));
    put(&ws.join(MOVING).join("serial"), "boot-1.raw", b"x");
    put(&ws, "target.yaml", b"image: x\n");
    let roster = Roster::open(&root, "dev").unwrap();
    assert_eq!(roster.names().unwrap(), ["main"]);
    assert!(ws.join("main/target.yaml").exists());
    assert!(ws.join("main/serial/boot-1.raw").exists());
    assert!(!ws.join(MOVING).exists());
}

#[test]
fn an_m2_record_that_cannot_be_moved_is_removed_and_there_is_no_target() {
    let root = root("cannot");
    let ws = root.join("dev");
    put(&ws, "target.json", &record_text(None, &[]));
    // Not something the tool writes: a `main` beside the M2 record.
    put(&ws.join("main"), "target.json", &record_text(Some(1), &[]));
    let roster = Roster::open(&root, "dev").unwrap();
    assert!(roster.names().unwrap().is_empty());
}

#[test]
fn only_a_directory_with_a_valid_name_and_a_record_is_a_target() {
    let root = root("names");
    let ws = root.join("dev");
    put(
        &ws.join("server"),
        "target.json",
        &record_text(Some(1), &[]),
    );
    put(
        &ws.join("client"),
        "target.json",
        &record_text(Some(2), &[]),
    );
    put(&ws.join("leftover"), "serial.raw", b"");
    put(&ws.join("Bad"), "target.json", &record_text(Some(3), &[]));
    put(&ws, "networks.json", b"{}");
    fs::create_dir_all(ws.join("dir-record/target.json")).unwrap();
    let roster = Roster::open(&root, "dev").unwrap();
    assert_eq!(roster.names().unwrap(), ["client", "server"]);
    assert!(Roster::open(&root, "nothing")
        .unwrap()
        .names()
        .unwrap()
        .is_empty());
}

#[test]
fn a_call_without_a_name_means_the_only_target_and_is_refused_among_several() {
    let root = root("resolve");
    let ws = root.join("dev");
    let roster = Roster::open(&root, "dev").unwrap();
    assert_eq!(roster.resolve(None).unwrap(), None);
    assert_eq!(roster.resolve(Some("x")).unwrap().as_deref(), Some("x"));
    let bad = roster.resolve(Some("Not-A-Name")).unwrap_err();
    assert_eq!(bad.code, ErrorCode::SysembleInvalidArgument);
    put(
        &ws.join("server"),
        "target.json",
        &record_text(Some(1), &[]),
    );
    assert_eq!(roster.resolve(None).unwrap().as_deref(), Some("server"));
    put(
        &ws.join("client"),
        "target.json",
        &record_text(Some(2), &[]),
    );
    let many = roster.resolve(None).unwrap_err();
    assert_eq!(many.code, ErrorCode::SysembleInvalidArgument);
    assert!(many.message.contains("client, server"), "{}", many.message);
    assert_eq!(
        roster.resolve(Some("server")).unwrap().as_deref(),
        Some("server")
    );
}

#[test]
fn a_new_target_takes_the_smallest_free_number_and_a_ninth_is_refused() {
    let root = root("slots");
    let ws = root.join("dev");
    let roster = Roster::open(&root, "dev").unwrap();
    assert_eq!(roster.slot_for_new().unwrap(), 1);
    put(&ws.join("a"), "target.json", &record_text(Some(1), &[]));
    put(&ws.join("c"), "target.json", &record_text(Some(3), &[]));
    assert_eq!(roster.slot_for_new().unwrap(), 2);
    for (name, slot) in [("b", 2), ("d", 4), ("e", 5), ("f", 6), ("g", 7)] {
        put(&ws.join(name), "target.json", &record_text(Some(slot), &[]));
    }
    assert_eq!(roster.slot_for_new().unwrap(), 8);
    put(&ws.join("h"), "target.json", &record_text(Some(8), &[]));
    let full = roster.slot_for_new().unwrap_err();
    assert_eq!(full.code, ErrorCode::SysembleBudgetExceeded);
    // A record nobody can read holds a number nobody knows.
    let root = self::root("slots-broken");
    let ws = root.join("dev");
    put(&ws.join("a"), "target.json", b"not json");
    let roster = Roster::open(&root, "dev").unwrap();
    assert_eq!(
        roster.slot_for_new().unwrap_err().code,
        ErrorCode::SysembleInternal
    );
}

#[test]
fn networks_are_kept_numbered_and_checked_before_they_are_added() {
    let root = root("networks");
    let roster = Roster::open(&root, "dev").unwrap();
    let mut book = roster.networks().unwrap();
    assert!(book.networks.is_empty());
    assert_eq!(book.free_id(), Some(1));
    assert!(book.refusal("lan", "10.80.0.0/24").is_none());
    book.networks.push(NetworkEntry {
        name: "lan".into(),
        subnet: "10.80.0.0/24".into(),
        id: 1,
        attach: true,
        made_by: MadeBy::Agent,
    });
    roster.save_networks(&book).unwrap();
    let read = roster.networks().unwrap();
    assert_eq!(read, book);
    assert_eq!(read.get("lan").unwrap().bridge(), "sxb-1");
    assert_eq!(read.free_id(), Some(2));
    for (name, subnet, says) in [
        ("lan", "10.81.0.0/24", "already has"),
        ("Lan", "10.81.0.0/24", "not a valid network name"),
        ("wan", "10.80.0.128/25", "overlaps network `lan`"),
        ("wan", "10.0.0.0/16", "management network"),
        ("wan", "10.81.0.0/30", "subnet"),
        ("wan", "10.81.0.1/24", "subnet"),
    ] {
        let refusal = read.refusal(name, subnet).expect(subnet);
        assert!(refusal.contains(says), "{name} {subnet}: {refusal}");
    }
    let mut full = read.clone();
    for id in 2..=4 {
        full.networks.push(NetworkEntry {
            name: format!("n{id}"),
            subnet: format!("10.9{id}.0.0/24"),
            id,
            attach: false,
            made_by: MadeBy::Check,
        });
    }
    assert_eq!(full.free_id(), None);
    // An empty list leaves no file behind.
    roster.save_networks(&NetworkBook::default()).unwrap();
    assert!(!roster.dir().join("networks.json").exists());
    assert!(roster.networks().unwrap().networks.is_empty());
}

#[test]
fn the_users_of_a_network_are_the_targets_on_it_and_any_unreadable_one() {
    let root = root("users");
    let ws = root.join("dev");
    put(
        &ws.join("server"),
        "target.json",
        &record_text(Some(1), &["lan"]),
    );
    put(
        &ws.join("client"),
        "target.json",
        &record_text(Some(2), &["lan", "wan"]),
    );
    put(&ws.join("other"), "target.json", &record_text(Some(3), &[]));
    let roster = Roster::open(&root, "dev").unwrap();
    assert_eq!(roster.users_of("lan").unwrap(), ["client", "server"]);
    assert_eq!(roster.users_of("wan").unwrap(), ["client"]);
    assert!(roster.users_of("dmz").unwrap().is_empty());
    put(&ws.join("broken"), "target.json", b"{");
    assert_eq!(roster.users_of("dmz").unwrap(), ["broken"]);
}
