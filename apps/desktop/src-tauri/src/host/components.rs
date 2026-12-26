//! Component locations for the app host (K15).
//!
//! The runtime now owns image resolution (`Supervisor::resolve_image`), so this
//! module only prepares what the supervisor needs before it starts:
//!
//! 1. the helper path,
//! 2. the `sysemble-guest` path,
//! 3. the default image reference and the explicit image root.
//!
//! Development and test overrides use only the names `sysemble-testhost`
//! already uses (`SYSEMBLE_TEST_HELPER`, `SYSEMBLE_TEST_IMAGE_ROOT`,
//! `SYSEMBLE_TEST_DEFAULT_IMAGE`) plus `SYSEMBLE_GUEST_TOOL`, which the runtime
//! itself honours (K14). The runtime development overrides
//! (`SYSEMBLE_VM_HELPER`, `SYSEMBLE_VM_IMAGE_DIR`) are not read by the App;
//! they are resolved by the runtime, not turned into App component paths.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use serde::Serialize;

/// Helper override used by `sysemble-testhost` and by the desktop tests.
pub const HELPER_ENV: &str = "SYSEMBLE_TEST_HELPER";
/// Image-root override used by `sysemble-testhost`; passed to the supervisor
/// as its explicit image root.
pub const IMAGE_ROOT_ENV: &str = "SYSEMBLE_TEST_IMAGE_ROOT";
/// Default image reference override used by `sysemble-testhost`.
pub const DEFAULT_IMAGE_ENV: &str = "SYSEMBLE_TEST_DEFAULT_IMAGE";
/// `sysemble-guest` override (K14 uses this name in the runtime).
pub const GUEST_TOOL_ENV: &str = "SYSEMBLE_GUEST_TOOL";

const DEFAULT_IMAGE_REF: &str = sysemble_runtime::DEFAULT_IMAGE_REF;
const DEFAULT_IMAGE_NAME: &str = "sysemble-vm";
const DEV_HELPER_RELEASE: &str = if cfg!(target_os = "linux") {
    "engine/vm/linux/target/release/sysemble-vm"
} else {
    "engine/vm/macos/.build/release/sysemble-vm"
};
const DEV_HELPER_DEBUG: &str = if cfg!(target_os = "linux") {
    "engine/vm/linux/target/debug/sysemble-vm"
} else {
    "engine/vm/macos/.build/debug/sysemble-vm"
};
/// How a developer makes the helper.
const DEV_HELPER_BUILD: &str = if cfg!(target_os = "linux") {
    "cargo build --release --manifest-path engine/vm/linux/Cargo.toml"
} else {
    "bash engine/vm/macos/build.sh"
};
const DEV_IMAGE_DIR: &str = "engine/vm/image/build";
const DEV_GUEST_TOOL: &str = if cfg!(target_os = "linux") {
    "target/guest/x86_64/sysemble-guest"
} else {
    "target/guest/aarch64/sysemble-guest"
};

/// Environment/option overrides. An override is authoritative: when it points
/// at a missing path the component is reported as missing instead of silently
/// falling back to another location.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ComponentOverrides {
    pub helper: Option<PathBuf>,
    pub image_root: Option<PathBuf>,
    pub default_image: Option<String>,
    pub guest_tool: Option<PathBuf>,
}

impl ComponentOverrides {
    /// Read the overrides through `get` (normally `std::env::var`). Empty
    /// values count as unset.
    pub fn from_env(get: impl Fn(&str) -> Option<String>) -> Self {
        let path = |name: &str| {
            get(name)
                .filter(|value| !value.trim().is_empty())
                .map(PathBuf::from)
        };
        Self {
            helper: path(HELPER_ENV),
            image_root: path(IMAGE_ROOT_ENV),
            default_image: get(DEFAULT_IMAGE_ENV)
                .filter(|value| !value.trim().is_empty())
                .map(|value| value.trim().to_string()),
            guest_tool: path(GUEST_TOOL_ENV),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ComponentKind {
    /// The computer itself: whether machines can start on it at all. Said on
    /// a Linux host only.
    Host,
    Helper,
    BaseImage,
    GuestTool,
}

impl ComponentKind {
    pub fn label(self) -> &'static str {
        match self {
            ComponentKind::Host => "this computer",
            ComponentKind::Helper => "sysemble-vm helper",
            ComponentKind::BaseImage => "base image",
            ComponentKind::GuestTool => "sysemble-guest",
        }
    }
}

/// One resolved (or expected) component, rendered by the window.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ComponentStatus {
    pub kind: ComponentKind,
    pub path: String,
    pub found: bool,
    /// Where the path came from, for the status card and the report.
    pub source: String,
    /// Human-readable explanation; for missing components it names the paths
    /// that were tried.
    pub detail: String,
}

#[derive(Debug, Clone)]
pub struct Components {
    pub helper: ComponentStatus,
    pub guest_tool: ComponentStatus,
}

impl Components {
    pub fn statuses(&self) -> Vec<ComponentStatus> {
        vec![self.helper.clone(), self.guest_tool.clone()]
    }

    pub fn missing(&self) -> Vec<ComponentStatus> {
        self.statuses()
            .into_iter()
            .filter(|component| !component.found)
            .collect()
    }
}

/// Resolve the helper and guest tool. The image status comes from the running
/// supervisor after startup (`Supervisor::resolve_image`), not from here.
pub fn resolve_components(
    resource_dir: Option<&Path>,
    repo_root: Option<&Path>,
    overrides: &ComponentOverrides,
) -> Components {
    Components {
        helper: resolve_helper(resource_dir, repo_root, overrides),
        guest_tool: resolve_guest_tool(resource_dir, repo_root, overrides),
    }
}

fn executable(path: &Path) -> bool {
    path.is_file()
        && fs::metadata(path)
            .map(|metadata| metadata.permissions().mode() & 0o111 != 0)
            .unwrap_or(false)
}

fn resolve_helper(
    resource_dir: Option<&Path>,
    repo_root: Option<&Path>,
    overrides: &ComponentOverrides,
) -> ComponentStatus {
    if let Some(path) = &overrides.helper {
        let found = executable(path);
        return ComponentStatus {
            kind: ComponentKind::Helper,
            path: path.display().to_string(),
            found,
            source: format!("environment ({HELPER_ENV})"),
            detail: if found {
                "configured helper".to_string()
            } else if path.exists() {
                format!(
                    "configured path exists but is not an executable file; build it with \
                     `{DEV_HELPER_BUILD}`"
                )
            } else {
                format!("configured path does not exist: {}", path.display())
            },
        };
    }

    let mut tried: Vec<(PathBuf, &'static str)> = Vec::new();
    if let Some(resource) = resource_dir {
        if let Some(contents) = resource.parent() {
            tried.push((contents.join("Helpers/sysemble-vm"), "app bundle Helpers"));
        }
        tried.push((resource.join("sysemble-vm"), "app Resources"));
    }
    if let Some(repo) = repo_root {
        tried.push((repo.join(DEV_HELPER_RELEASE), "repository build (release)"));
        tried.push((repo.join(DEV_HELPER_DEBUG), "repository build (debug)"));
    }

    for (path, source) in &tried {
        if executable(path) {
            return ComponentStatus {
                kind: ComponentKind::Helper,
                path: path.display().to_string(),
                found: true,
                source: (*source).to_string(),
                detail: "helper found".to_string(),
            };
        }
    }

    let fallback = tried
        .first()
        .map(|(path, _)| path.clone())
        .unwrap_or_else(|| PathBuf::from("sysemble-vm"));
    let looked = if tried.is_empty() {
        "no bundle or repository path is known".to_string()
    } else {
        tried
            .iter()
            .map(|(path, source)| format!("{} ({source})", path.display()))
            .collect::<Vec<_>>()
            .join(", ")
    };
    ComponentStatus {
        kind: ComponentKind::Helper,
        path: fallback.display().to_string(),
        found: false,
        source: "not found".to_string(),
        detail: format!(
            "sysemble-vm helper not found; looked at {looked}. Build it with \
             `{DEV_HELPER_BUILD}`, or set {HELPER_ENV}."
        ),
    }
}

fn resolve_guest_tool(
    resource_dir: Option<&Path>,
    repo_root: Option<&Path>,
    overrides: &ComponentOverrides,
) -> ComponentStatus {
    if let Some(path) = &overrides.guest_tool {
        let found = path.is_file();
        return ComponentStatus {
            kind: ComponentKind::GuestTool,
            path: path.display().to_string(),
            found,
            source: format!("environment ({GUEST_TOOL_ENV})"),
            detail: if found {
                "configured sysemble-guest".to_string()
            } else {
                format!("configured path does not exist: {}", path.display())
            },
        };
    }

    let mut tried: Vec<(PathBuf, &'static str)> = Vec::new();
    if let Some(resource) = resource_dir {
        tried.push((resource.join("sysemble-guest"), "app Resources"));
        if let Some(contents) = resource.parent() {
            tried.push((
                contents.join("Helpers/sysemble-guest"),
                "app bundle Helpers",
            ));
        }
    }
    if let Some(repo) = repo_root {
        tried.push((repo.join(DEV_GUEST_TOOL), "repository build"));
    }

    for (path, source) in &tried {
        if path.is_file() {
            return ComponentStatus {
                kind: ComponentKind::GuestTool,
                path: path.display().to_string(),
                found: true,
                source: (*source).to_string(),
                detail: "sysemble-guest found".to_string(),
            };
        }
    }

    let fallback = tried
        .first()
        .map(|(path, _)| path.clone())
        .unwrap_or_else(|| PathBuf::from(DEV_GUEST_TOOL));
    let looked = if tried.is_empty() {
        "no bundle or repository path is known".to_string()
    } else {
        tried
            .iter()
            .map(|(path, source)| format!("{} ({source})", path.display()))
            .collect::<Vec<_>>()
            .join(", ")
    };
    ComponentStatus {
        kind: ComponentKind::GuestTool,
        path: fallback.display().to_string(),
        found: false,
        source: "not found".to_string(),
        detail: format!(
            "sysemble-guest not found; looked at {looked}. Build it with \
             `bash tools/build-guest.sh`, or set {GUEST_TOOL_ENV}."
        ),
    }
}

/// The explicit image root passed to `SupervisorConfig`: the test override when
/// set, otherwise `$SYSEMBLE_HOME/images` (the K15 level-2 directory). The
/// supervisor still checks its own K15 order, including app resources.
pub fn image_root(home: &Path, overrides: &ComponentOverrides) -> PathBuf {
    overrides
        .image_root
        .clone()
        .unwrap_or_else(|| home.join("images"))
}

/// The image reference the runtime should use. Order:
/// `SYSEMBLE_TEST_DEFAULT_IMAGE` > the bundled `bundle.json` > the highest
/// installed image under `$SYSEMBLE_HOME/images` > the repository image build >
/// `sysemble-vm:0.5.0` (runtime `DEFAULT_IMAGE_REF`).
pub fn expected_image_ref(
    home: &Path,
    resource_dir: Option<&Path>,
    repo_root: Option<&Path>,
    overrides: &ComponentOverrides,
) -> (String, String) {
    if let Some(reference) = &overrides.default_image {
        return (
            reference.clone(),
            format!("environment ({DEFAULT_IMAGE_ENV})"),
        );
    }
    if let Some(resource) = resource_dir {
        if let Some((name, version)) = bundle_image(&resource.join("engine-vm")) {
            return (
                format!("{name}:{version}"),
                "app bundle payload".to_string(),
            );
        }
    }
    if let Some((name, version)) = newest_installed_image(&home.join("images")) {
        return (format!("{name}:{version}"), "installed images".to_string());
    }
    if let Some(repo) = repo_root {
        if let Some((name, version)) = image_manifest(&repo.join(DEV_IMAGE_DIR)) {
            return (format!("{name}:{version}"), "repository build".to_string());
        }
    }
    (
        DEFAULT_IMAGE_REF.to_string(),
        "built-in default".to_string(),
    )
}

fn read_json_string(path: &Path, key: &str) -> Option<String> {
    let text = fs::read_to_string(path).ok()?;
    let value: serde_json::Value = serde_json::from_str(&text).ok()?;
    value
        .get(key)
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

fn image_manifest(dir: &Path) -> Option<(String, String)> {
    let manifest = dir.join("sysemble-vm.json");
    let name = read_json_string(&manifest, "name")?;
    let version = read_json_string(&manifest, "version")?;
    let disk = dir.join("disk.img");
    let kernel = dir.join("vmlinuz");
    let initrd = dir.join("initrd.img");
    if disk.is_file() && kernel.is_file() && initrd.is_file() {
        Some((name, version))
    } else {
        None
    }
}

fn bundle_image(dir: &Path) -> Option<(String, String)> {
    let manifest = dir.join("bundle.json");
    let text = fs::read_to_string(manifest).ok()?;
    let value: serde_json::Value = serde_json::from_str(&text).ok()?;
    let version = value.get("vm_version")?.as_str()?.to_string();
    let name = value
        .get("image_name")
        .and_then(serde_json::Value::as_str)
        .unwrap_or(DEFAULT_IMAGE_NAME)
        .to_string();
    if version.is_empty() {
        None
    } else {
        Some((name, version))
    }
}

fn newest_installed_image(root: &Path) -> Option<(String, String)> {
    let entries = fs::read_dir(root).ok()?;
    let mut found: Vec<(Vec<u64>, String, String)> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        if let Some((name, version)) = image_manifest(&path) {
            found.push((version_key(&version), name, version));
        }
    }
    found.sort_by(|left, right| right.0.cmp(&left.0));
    found
        .into_iter()
        .next()
        .map(|(_, name, version)| (name, version))
}

fn version_key(version: &str) -> Vec<u64> {
    version
        .split('.')
        .map(|part| part.parse::<u64>().unwrap_or(0))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let path = std::env::temp_dir().join(format!(
                "sysemble-host-components-{}-{id}-{tag}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn executable(path: &Path) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "#!/bin/sh\nexit 0\n").unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn image(dir: &Path, name: &str, version: &str) {
        fs::create_dir_all(dir).unwrap();
        fs::write(dir.join("vmlinuz"), b"kernel").unwrap();
        fs::write(dir.join("initrd.img"), b"initrd").unwrap();
        fs::write(dir.join("disk.img"), b"disk").unwrap();
        fs::write(
            dir.join("sysemble-vm.json"),
            format!(
                r#"{{"schema":1,"name":"{name}","version":"{version}","ref":"{name}:{version}","arch":"arm64","disk":{{"path":"disk.img","sha256":"abc","size_bytes":4}},"dev":{{"modes":["env"]}}}}"#
            ),
        )
        .unwrap();
    }

    #[test]
    fn finds_helper_and_guest_in_the_app_bundle() {
        let temp = TempDir::new("bundle");
        let resources = temp.0.join("Sysemble.app/Contents/Resources");
        let helper = temp.0.join("Sysemble.app/Contents/Helpers/sysemble-vm");
        executable(&helper);
        let guest = resources.join("sysemble-guest");
        executable(&guest);

        let components = resolve_components(
            Some(&resources),
            Some(&temp.0.join("repo")),
            &ComponentOverrides::default(),
        );
        assert!(components.helper.found);
        assert_eq!(components.helper.path, helper.display().to_string());
        assert!(components.guest_tool.found);
        assert_eq!(components.guest_tool.path, guest.display().to_string());
    }

    #[test]
    fn finds_the_repository_development_pieces() {
        let temp = TempDir::new("repo");
        let helper = temp.0.join(DEV_HELPER_RELEASE);
        executable(&helper);
        let guest = temp.0.join(DEV_GUEST_TOOL);
        executable(&guest);

        let components = resolve_components(None, Some(&temp.0), &ComponentOverrides::default());
        assert!(components.helper.found);
        assert!(components.guest_tool.found);
        assert_eq!(components.helper.source, "repository build (release)");
    }

    #[test]
    fn runtime_development_overrides_are_not_read_by_the_app() {
        let vars = [
            ("SYSEMBLE_VM_HELPER", "/tmp/dev/helper"),
            ("SYSEMBLE_VM_IMAGE_DIR", "/tmp/dev/image"),
            ("SYSEMBLE_TEST_HELPER", "/tmp/new/helper"),
            ("SYSEMBLE_TEST_IMAGE_ROOT", "/tmp/new/images"),
            ("SYSEMBLE_TEST_DEFAULT_IMAGE", "sysemble-vm:1.2.3"),
            ("SYSEMBLE_GUEST_TOOL", "/tmp/new/guest"),
        ];
        let overrides = ComponentOverrides::from_env(|key| {
            vars.iter()
                .find(|(name, _)| *name == key)
                .map(|(_, value)| (*value).to_string())
        });
        assert_eq!(overrides.helper, Some(PathBuf::from("/tmp/new/helper")));
        assert_eq!(overrides.image_root, Some(PathBuf::from("/tmp/new/images")));
        assert_eq!(overrides.guest_tool, Some(PathBuf::from("/tmp/new/guest")));
        assert_eq!(
            overrides.default_image.as_deref(),
            Some("sysemble-vm:1.2.3")
        );
    }

    #[test]
    fn missing_components_are_reported_not_fatal() {
        let temp = TempDir::new("missing");
        let components = resolve_components(None, Some(&temp.0), &ComponentOverrides::default());
        assert!(!components.helper.found);
        assert!(!components.guest_tool.found);
        assert_eq!(components.missing().len(), 2);
        assert!(components.helper.detail.contains(DEV_HELPER_BUILD));
        assert!(components
            .guest_tool
            .detail
            .contains("tools/build-guest.sh"));
    }

    #[test]
    fn image_ref_prefers_the_bundle_then_installed_then_repo() {
        let temp = TempDir::new("refs");
        let resources = temp.0.join("Contents/Resources");
        let bundle = resources.join("engine-vm");
        fs::create_dir_all(&bundle).unwrap();
        fs::write(
            bundle.join("bundle.json"),
            r#"{"schema":1,"vm_version":"1.0.0","image_name":"sysemble-vm"}"#,
        )
        .unwrap();
        let (reference, source) = expected_image_ref(
            &temp.0,
            Some(&resources),
            None,
            &ComponentOverrides::default(),
        );
        assert_eq!(reference, "sysemble-vm:1.0.0");
        assert_eq!(source, "app bundle payload");

        image(
            &temp.0.join("images/sysemble-vm-0.5.0"),
            "sysemble-vm",
            "0.5.0",
        );
        let (reference, source) =
            expected_image_ref(&temp.0, None, None, &ComponentOverrides::default());
        assert_eq!(reference, "sysemble-vm:0.5.0");
        assert_eq!(source, "installed images");
    }

    #[test]
    fn image_root_defaults_to_sysemble_home_images() {
        let temp = TempDir::new("root");
        let root = image_root(&temp.0, &ComponentOverrides::default());
        assert_eq!(root, temp.0.join("images"));
        let overridden = ComponentOverrides {
            image_root: Some(temp.0.join("fixture")),
            ..ComponentOverrides::default()
        };
        assert_eq!(image_root(&temp.0, &overridden), temp.0.join("fixture"));
    }
}
