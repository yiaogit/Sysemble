use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use sysemble_runtime::exec::ssh::{control_path, control_path_in, remove_control_socket};
use sysemble_runtime::exec::WorkspaceAccess;

fn temp(tag: &str) -> PathBuf {
    static N: AtomicUsize = AtomicUsize::new(0);
    let path = std::path::PathBuf::from(format!(
        "/tmp/sys-ssh-{tag}-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    path
}

fn access(name: &str, root: &Path) -> WorkspaceAccess {
    WorkspaceAccess {
        name: name.to_string(),
        address: "192.168.64.200".to_string(),
        connector: None,
        user: "dev".to_string(),
        port: 22,
        key: root.join("id"),
        known_hosts: root.join("known_hosts"),
        control_dir: root.join("control"),
        logs_dir: root.join("logs"),
    }
}

#[test]
fn control_path_is_short_and_has_an_8_byte_digest_name() {
    let root = temp("short");
    let path = control_path_in(
        &root.join("control"),
        &access("a-very-long-workspace-name", &root),
    )
    .unwrap();
    assert!(path.as_os_str().len() <= 60, "{}", path.display());
    assert_eq!(path.file_name().unwrap().to_string_lossy().len(), 8);
    let mode = fs::metadata(path.parent().unwrap())
        .unwrap()
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(mode, 0o700);
    let _ = fs::remove_dir_all(root);
}

#[test]
fn control_directory_symlink_is_rejected() {
    let root = temp("symlink");
    let real = root.join("real");
    fs::create_dir_all(&real).unwrap();
    fs::set_permissions(&real, fs::Permissions::from_mode(0o700)).unwrap();
    let link = root.join("control");
    std::os::unix::fs::symlink(&real, &link).unwrap();
    let error = control_path_in(&link, &access("dev", &root)).unwrap_err();
    assert!(
        error.to_string().contains("not a real directory"),
        "{error}"
    );
    let _ = fs::remove_dir_all(root);
}

#[test]
fn control_directory_wrong_mode_is_rejected() {
    let root = temp("mode");
    let directory = root.join("control");
    fs::create_dir_all(&directory).unwrap();
    fs::set_permissions(&directory, fs::Permissions::from_mode(0o755)).unwrap();
    let error = control_path_in(&directory, &access("dev", &root)).unwrap_err();
    assert!(error.to_string().contains("0700"), "{error}");
    let _ = fs::remove_dir_all(root);
}

#[test]
fn control_socket_is_removed_for_down_cleanup() {
    let root = temp("cleanup");
    let access = access("cleanup-test", &root);
    let path = control_path(&access).unwrap();
    fs::write(&path, b"socket").unwrap();
    remove_control_socket(&access);
    assert!(!path.exists());
    let _ = fs::remove_dir_all(root);
}
