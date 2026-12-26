//! First-run setup integration tests (M1-13 items 2, 3, 5).

mod support;

use std::fs;
use std::time::Duration;

use serde_json::json;
use sysemble_desktop_lib::host::provision::{LinkStatus, ProvisionOptions, SkillStatus};
use sysemble_desktop_lib::host::setup::ImageInstallStatus;
use sysemble_desktop_lib::host::{DesktopApp, StartOutcome};

fn start(options: sysemble_desktop_lib::host::options::HostOptions) -> DesktopApp {
    match DesktopApp::start(options).expect("start the desktop host") {
        StartOutcome::Running(host) => *host,
        StartOutcome::SecondInstance { .. } => panic!("unexpected second instance"),
    }
}

#[test]
fn installs_the_bundled_image_then_env_up_works() {
    let fixture = support::Fixture::new("setup-install");
    let bundle = support::synthetic_bundle(&fixture.home().join("bundle"), "0.4.0");
    let mut options = fixture.options();
    // Prove the image comes from the installer, not from the fixture.
    fs::remove_dir_all(&fixture.image_root).expect("remove fixture image");
    options.overrides.image_root = Some(fixture.home().join("no-images"));
    options.overrides.default_image = Some("sysemble-vm:0.4.0".to_string());
    options.bundle_dir = Some(bundle);
    options.install_min_free_bytes = 0;

    let host = start(options);
    assert!(support::wait_ready(&host));
    let image = host
        .wait_for_image_setup(Duration::from_secs(30))
        .expect("installer state");
    assert_eq!(
        image.status,
        ImageInstallStatus::Installed,
        "image: {image:?}"
    );
    let installed = fixture.home().join("images").join("sysemble-vm-0.4.0");
    assert!(installed.join("disk.img").is_file());
    assert!(installed.join("installed.json").is_file());
    assert!(!installed.join("disk.img.zst").exists());

    // The runtime's own resolver sees the installed image.
    let snapshot = serde_json::to_value(host.snapshot()).unwrap();
    let base = snapshot["runtime"]["components"]
        .as_array()
        .unwrap()
        .iter()
        .find(|component| component["kind"] == "base_image")
        .expect("base image component");
    assert_eq!(base["found"], true, "component: {base}");

    support::up(&host, "dev", &fixture.repo);
    let list = host.call("env.list", json!({})).expect("env.list");
    assert_eq!(list["envs"][0]["state"], "ready");
    host.shutdown();
}

#[test]
fn a_corrupt_bundle_fails_without_a_half_install() {
    let fixture = support::Fixture::new("setup-corrupt");
    let bundle = support::synthetic_bundle(&fixture.home().join("bundle"), "0.4.0");
    let archive = bundle.join("disk.img.zst");
    let mut bytes = fs::read(&archive).unwrap();
    let middle = bytes.len() / 2;
    bytes[middle] ^= 0xff;
    fs::write(&archive, bytes).unwrap();
    let mut options = fixture.options();
    fs::remove_dir_all(&fixture.image_root).expect("remove fixture image");
    options.overrides.image_root = Some(fixture.home().join("no-images"));
    options.overrides.default_image = Some("sysemble-vm:0.4.0".to_string());
    options.bundle_dir = Some(bundle);
    options.install_min_free_bytes = 0;

    let host = start(options);
    assert!(support::wait_ready(&host));
    let image = host
        .wait_for_image_setup(Duration::from_secs(30))
        .expect("installer state");
    assert_eq!(image.status, ImageInstallStatus::Failed, "image: {image:?}");
    assert!(image.error.as_deref().unwrap_or("").contains("sha256"));
    let target = fixture.home().join("images/sysemble-vm-0.4.0");
    assert!(
        !target.exists(),
        "a failed install must not publish a target"
    );
    let leftovers: Vec<String> = fs::read_dir(fixture.home().join("images"))
        .map(|entries| {
            entries
                .flatten()
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .filter(|name| name.starts_with(".tmp-"))
                .collect()
        })
        .unwrap_or_default();
    assert!(leftovers.is_empty(), "temporary dirs left: {leftovers:?}");
    host.shutdown();
}

#[test]
fn an_interrupted_install_is_cleaned_and_retried() {
    let fixture = support::Fixture::new("setup-interrupted");
    let images = fixture.home().join("images");
    let interrupted = images.join(".tmp-sysemble-vm-0.4.0-4242");
    fs::create_dir_all(&interrupted).unwrap();
    fs::write(interrupted.join("partial"), b"half").unwrap();
    let bundle = support::synthetic_bundle(&fixture.home().join("bundle"), "0.4.0");
    let mut options = fixture.options();
    fs::remove_dir_all(&fixture.image_root).expect("remove fixture image");
    options.overrides.image_root = Some(fixture.home().join("no-images"));
    options.overrides.default_image = Some("sysemble-vm:0.4.0".to_string());
    options.bundle_dir = Some(bundle);
    options.install_min_free_bytes = 0;

    let host = start(options);
    assert!(support::wait_ready(&host));
    let image = host
        .wait_for_image_setup(Duration::from_secs(30))
        .expect("installer state");
    assert_eq!(
        image.status,
        ImageInstallStatus::Installed,
        "image: {image:?}"
    );
    assert!(!interrupted.exists(), "the interrupted directory survived");
    assert!(images.join("sysemble-vm-0.4.0/disk.img").is_file());
    host.shutdown();
}

#[test]
fn provisioning_runs_during_startup() {
    let fixture = support::Fixture::new("setup-provision");
    let user_home = fixture.home().join("user");
    fs::create_dir_all(user_home.join(".claude")).unwrap();
    let app = fixture.home().join("Sysemble.app");
    let macos = app.join("Contents/MacOS");
    fs::create_dir_all(&macos).unwrap();
    let cli = macos.join("sysemble");
    fs::write(&cli, "#!/bin/sh\nexit 0\n").unwrap();
    let mut permissions = fs::metadata(&cli).unwrap().permissions();
    use std::os::unix::fs::PermissionsExt;
    permissions.set_mode(0o755);
    fs::set_permissions(&cli, permissions).unwrap();
    let skill_source = fixture.home().join("source/SKILL.md");
    fs::create_dir_all(skill_source.parent().unwrap()).unwrap();
    fs::write(
        &skill_source,
        b"---\nname: sysemble\n---\nRun `sysemble skill`.\n",
    )
    .unwrap();

    let mut options = fixture.options();
    options.user_home = user_home.clone();
    options.install_min_free_bytes = 0;
    let provision = ProvisionOptions {
        user_home: user_home.clone(),
        app_bundle: app,
        cli_path: cli.clone(),
        install_link: true,
        skill_source,
        app_version: "0.0.1".to_string(),
    };
    options.provision = Some(provision);

    let host = start(options);
    assert!(support::wait_ready(&host));
    let view = host.wait_for_provision(Duration::from_secs(10));
    assert_eq!(
        view.cli_link.as_ref().unwrap().status,
        LinkStatus::Created,
        "view: {view:?}"
    );
    assert_eq!(
        view.skills[0].status,
        SkillStatus::Installed,
        "view: {view:?}"
    );
    let link = user_home.join(".local/bin/sysemble");
    assert_eq!(fs::read_link(&link).unwrap(), cli);
    assert!(user_home.join(".claude/skills/sysemble/SKILL.md").is_file());
    let snapshot = serde_json::to_value(host.snapshot()).unwrap();
    assert_eq!(
        snapshot["setup"]["provision"]["skills"][0]["status"],
        "installed"
    );
    host.shutdown();
}
