//! What a packaged app does not take from the directory it stands in. One test
//! in a process of its own: that directory is the process's.
mod support;

use std::fs;
use std::path::Path;

use serde_json::json;
use support::*;
use sysemble_api::Arch;
use sysemble_runtime::supervisor::{Supervisor, SupervisorConfig};
use sysemble_runtime::target::peer::checker::{image as checker, PROTOCOL};

/// A checkout with everything built in it, for a host with an arm64 processor.
fn checkout(at: &Path) {
    let built = at.join("engine/vm/image/build");
    fs::create_dir_all(built.parent().unwrap()).unwrap();
    fs::rename(image(&at.join("made")), &built).unwrap();
    let guest = at.join(if cfg!(target_arch = "x86_64") {
        "target/guest/x86_64"
    } else {
        "target/guest/aarch64"
    });
    fs::create_dir_all(&guest).unwrap();
    write_executable(&guest.join("sysemble-guest"), b"#!/bin/sh\n");
    let machine = at.join("engine/vm/checker/build");
    fs::create_dir_all(&machine).unwrap();
    fs::write(machine.join("checker.img"), [1u8; 1024]).unwrap();
    let manifest = json!({
        "schema": 1, "name": checker::IMAGE_NAME, "version": checker::IMAGE_VERSION, "protocol": PROTOCOL,
        "arch": "arm64", "disk": {"path": "checker.img", "size_bytes": 1024, "sha256": "a".repeat(64)},
    });
    fs::write(machine.join(checker::MANIFEST_FILE), manifest.to_string()).unwrap();
}

#[test]
fn an_app_takes_nothing_from_the_directory_it_was_started_in() {
    for name in [
        "SYSEMBLE_VM_IMAGE_DIR",
        "SYSEMBLE_GUEST_TOOL",
        "SYSEMBLE_HOME",
        checker::IMAGE_DIR_ENV,
    ] {
        std::env::remove_var(name);
    }
    let temp = TempHome::new("own-parts");
    let stood = fs::canonicalize(temp.path()).unwrap().join("somebodys");
    checkout(&stood);
    std::env::set_current_dir(&stood).unwrap();

    let start = |resources: Option<&Path>| {
        let home = temp
            .path()
            .join(if resources.is_some() { "app" } else { "own" });
        fs::create_dir_all(&home).unwrap();
        let mut config = SupervisorConfig::new(&home);
        config.image_root = home.join("none");
        config.arch = Some(Arch::Aarch64);
        config.app_resources = resources.map(Path::to_path_buf);
        Supervisor::new(config).unwrap()
    };
    let lacks_a_checker = |supervisor: &Supervisor| {
        let (_, said) = supervisor.offline_readiness();
        said.contains(&format!("the checker's image {}", checker::IMAGE_NAME))
    };

    // A run from the checkout: this is what the place is for.
    let own = start(None);
    assert_eq!(
        own.resolve_image(None).unwrap().dir,
        stood.join("engine/vm/image/build")
    );
    assert!(own.guest_tool_path().unwrap().starts_with(&stood));
    assert!(!lacks_a_checker(&own));

    // An app lacks what it does not have, and does not name the place either.
    let resources = temp.path().join("Resources");
    fs::create_dir_all(&resources).unwrap();
    let app = start(Some(&resources));
    let error = app.resolve_image(None).unwrap_err();
    assert!(!error.message.contains("somebodys"), "{error}");
    assert_eq!(app.guest_tool_path(), None);
    assert!(lacks_a_checker(&app));
    let said = sysemble_runtime::doctor::run(
        &temp.path().join("app"),
        Some(app.clone()),
        Default::default(),
    );
    let tool = said
        .checks
        .iter()
        .find(|check| check.name == "runtime-guest-tool")
        .unwrap();
    assert!(!tool.ok, "{tool:?}");
    assert!(!tool.detail.contains("somebodys"), "{tool:?}");

    // What it does have it finds, wherever it stands.
    image(&temp.path().join("made"));
    let named = resources.join("images/sysemble-vm-0.5.0");
    fs::create_dir_all(named.parent().unwrap()).unwrap();
    fs::rename(temp.path().join("made/0.5.0"), &named).unwrap();
    assert_eq!(app.resolve_image(None).unwrap().dir, named);

    std::env::set_current_dir("/").unwrap();
}
