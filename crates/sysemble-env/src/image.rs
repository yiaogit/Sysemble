//! Dev image resolution (M0-C5).
//!
//! Resolution order:
//!
//! 1. the CLI's `--image-dir`;
//! 2. `env.yaml`'s `image` (a directory path or an `name:x.y.z` ref);
//! 3. the built-in default `sysemble-vm:0.3.0`.
//!
//! A ref resolves to `<engine-vm root>/<version>/sysemble-vm.json`; the manifest
//! `ref` must equal the requested ref exactly. The directory must also contain
//! `vmlinuz`, `initrd.img`, and `disk.img`, and its manifest must advertise a
//! `dev` section whose `modes` includes `env`, whose `ssh.user` is non-empty,
//! and whose `disk.sha256` pins the base disk that `env up` clones.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::envfile::{absolutize, is_image_path, is_image_ref, resolve_relative};
use crate::error::EnvError;

/// The manifest file inside an image directory.
pub const MANIFEST_FILE: &str = "sysemble-vm.json";

/// Boot artifacts an image directory must contain.
pub const REQUIRED_IMAGE_FILES: [&str; 3] = ["vmlinuz", "initrd.img", "disk.img"];

/// Built-in default image ref.
pub const DEFAULT_IMAGE: &str = "sysemble-vm:0.3.0";

/// The `dev` section of `sysemble-vm.json`, schema 1 version 0.3.0.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ImageDev {
    #[serde(default)]
    pub modes: Vec<String>,
    #[serde(default)]
    pub cmdline: String,
    #[serde(default)]
    pub bootstrap_unit: String,
    #[serde(default)]
    pub repo_tag: String,
    #[serde(default)]
    pub control_tag: String,
    #[serde(default)]
    pub ssh: Option<ImageDevSsh>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImageDevSsh {
    #[serde(default)]
    pub port: u16,
    #[serde(default)]
    pub user: String,
}

impl ImageDev {
    /// Whether this image can serve the `env` runtime mode.
    pub fn supports_env(&self) -> bool {
        self.modes.iter().any(|mode| mode == "env")
    }
}

/// The base-disk pin in the image manifest.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImageDisk {
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub sha256: String,
    #[serde(default)]
    pub size_bytes: u64,
}

/// `sysemble-vm.json` (schema 1). Unknown fields are ignored on purpose: the
/// manifest grows over time and `env` only needs the fields below.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ImageManifest {
    #[serde(default)]
    pub schema: u32,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub version: String,
    #[serde(rename = "ref", default)]
    pub image_ref: String,
    #[serde(default)]
    pub arch: Option<String>,
    #[serde(default)]
    pub disk: Option<ImageDisk>,
    #[serde(default)]
    pub dev: Option<ImageDev>,
}

/// Which chain link selected the image.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageSource {
    /// `--image-dir` on the command line.
    CliDir,
    /// `env.yaml` `image` as a directory path.
    EnvDir,
    /// `env.yaml` `image` as an `name:x.y.z` ref.
    EnvRef,
    /// The built-in default.
    Default,
}

impl ImageSource {
    pub fn as_str(self) -> &'static str {
        match self {
            ImageSource::CliDir => "cli-dir",
            ImageSource::EnvDir => "env-dir",
            ImageSource::EnvRef => "env-ref",
            ImageSource::Default => "default",
        }
    }
}

/// A validated image directory.
#[derive(Debug, Clone)]
pub struct ResolvedImage {
    /// The manifest's `ref`, e.g. `sysemble-vm:0.3.0`.
    pub reference: String,
    /// Absolute image directory.
    pub dir: PathBuf,
    pub manifest: ImageManifest,
    pub source: ImageSource,
}

impl ResolvedImage {
    /// The repo virtiofs tag the guest bootstrap expects.
    pub fn repo_tag(&self) -> String {
        self.manifest
            .dev
            .as_ref()
            .map(|dev| dev.repo_tag.clone())
            .filter(|tag| !tag.is_empty())
            .unwrap_or_else(|| "sysemble-repo".to_string())
    }

    /// The control virtiofs tag the guest bootstrap expects.
    pub fn control_tag(&self) -> String {
        self.manifest
            .dev
            .as_ref()
            .map(|dev| dev.control_tag.clone())
            .filter(|tag| !tag.is_empty())
            .unwrap_or_else(|| "sysemble-control".to_string())
    }

    /// The guest SSH port advertised by the manifest (22 in the v3 image).
    pub fn ssh_port(&self) -> u16 {
        self.manifest
            .dev
            .as_ref()
            .and_then(|dev| dev.ssh.as_ref())
            .map(|ssh| ssh.port)
            .filter(|port| *port != 0)
            .unwrap_or(22)
    }

    /// The guest SSH user fixed by the image manifest (`dev` in the v3 image).
    pub fn ssh_user(&self) -> Result<&str, EnvError> {
        let user = self
            .manifest
            .dev
            .as_ref()
            .and_then(|dev| dev.ssh.as_ref())
            .map(|ssh| ssh.user.trim())
            .unwrap_or("");
        if user.is_empty() {
            return Err(EnvError::image(format!(
                "image `{}` has no `dev.ssh.user` in its manifest; the guest user is fixed by \
                 the image and cannot come from env.yaml",
                self.reference
            )));
        }
        Ok(user)
    }

    /// SHA-256 of the base `disk.img` that this environment clones.
    pub fn disk_sha256(&self) -> Result<&str, EnvError> {
        let digest = self
            .manifest
            .disk
            .as_ref()
            .map(|disk| disk.sha256.trim())
            .unwrap_or("");
        if digest.is_empty() {
            return Err(EnvError::image(format!(
                "image `{}` has no `disk.sha256` in its manifest; `env up` needs it to tell \
                 whether the cloned disk still matches the image",
                self.reference
            )));
        }
        Ok(digest)
    }
}

/// Inputs to [`resolve_image`], in precedence order.
pub struct ImageRequest<'a> {
    /// Directory containing `env.yaml`; relative paths resolve from here.
    pub base_dir: &'a Path,
    /// `--image-dir`.
    pub cli_dir: Option<&'a Path>,
    /// `env.yaml` `image`.
    pub env_image: Option<&'a str>,
    /// `SYSEMBLE_ENGINE_VM_ROOT` or the platform default.
    pub engine_vm_root: &'a Path,
}

/// Resolve the image directory for an environment.
pub fn resolve_image(request: &ImageRequest<'_>) -> Result<ResolvedImage, EnvError> {
    if let Some(dir) = request.cli_dir {
        let dir = absolutize(dir);
        return load_image_dir(&dir, ImageSource::CliDir, None);
    }

    if let Some(image) = request.env_image {
        if is_image_path(image) {
            let dir = resolve_relative(request.base_dir, image);
            return load_image_dir(&dir, ImageSource::EnvDir, None);
        }
        return resolve_ref(request.engine_vm_root, image, ImageSource::EnvRef);
    }

    resolve_ref(request.engine_vm_root, DEFAULT_IMAGE, ImageSource::Default)
}

/// Resolve an `name:x.y.z` ref through the engine-vm root.
pub fn resolve_ref(
    engine_vm_root: &Path,
    reference: &str,
    source: ImageSource,
) -> Result<ResolvedImage, EnvError> {
    if !is_image_ref(reference) {
        return Err(EnvError::image(format!(
            "image ref `{reference}` is not a `name:x.y.z` ref"
        )));
    }
    let version = reference
        .split_once(':')
        .map(|(_, version)| version)
        .unwrap_or_default();
    let dir = absolutize(&engine_vm_root.join(version));
    load_image_dir(&dir, source, Some(reference)).map_err(|error| match error {
        EnvError::Image { message } => EnvError::image(format!(
            "{message} (engine-vm root: `{}`; set SYSEMBLE_ENGINE_VM_ROOT to override it)",
            engine_vm_root.display()
        )),
        other => other,
    })
}

/// Validate a concrete image directory and load its manifest.
pub fn load_image_dir(
    dir: &Path,
    source: ImageSource,
    expected_ref: Option<&str>,
) -> Result<ResolvedImage, EnvError> {
    if !dir.is_dir() {
        return Err(EnvError::image(format!(
            "image directory `{}` does not exist",
            dir.display()
        )));
    }

    let manifest_path = dir.join(MANIFEST_FILE);
    if !manifest_path.is_file() {
        return Err(EnvError::image(format!(
            "image directory `{}` has no `{MANIFEST_FILE}`; expected a sysemble-vm image \
             (v3 `sysemble-vm:0.3.0` for env)",
            dir.display()
        )));
    }
    let text = std::fs::read_to_string(&manifest_path).map_err(|source| EnvError::Io {
        path: manifest_path.clone(),
        source,
    })?;
    let manifest: ImageManifest = serde_json::from_str(&text).map_err(|error| {
        EnvError::image(format!(
            "cannot parse image manifest `{}`: {error}",
            manifest_path.display()
        ))
    })?;

    if let Some(expected) = expected_ref {
        if manifest.image_ref != expected {
            return Err(EnvError::image(format!(
                "image manifest `{}` declares ref `{}`, but `{}` was requested; \
                 the manifest `ref` must match exactly",
                manifest_path.display(),
                manifest.image_ref,
                expected
            )));
        }
    }

    for name in REQUIRED_IMAGE_FILES {
        let path = dir.join(name);
        if !path.is_file() {
            return Err(EnvError::image(format!(
                "image `{}` is incomplete: missing `{}` (required: {})",
                manifest.image_ref,
                path.display(),
                REQUIRED_IMAGE_FILES.join(", ")
            )));
        }
    }

    let Some(dev) = manifest.dev.as_ref() else {
        return Err(EnvError::image(format!(
            "image `{}` (version `{}`) has no `dev` section and cannot run `env`; \
             env requires a v3 image (`sysemble-vm:0.3.0`) built with sshd and the \
             sysemble-bootstrap oneshot unit",
            manifest.image_ref,
            if manifest.version.is_empty() {
                "unknown"
            } else {
                &manifest.version
            }
        )));
    };

    if !dev.supports_env() {
        return Err(EnvError::image(format!(
            "image `{}` does not advertise the `env` mode in `dev.modes` \
             (found: {:?}); rebuild the image with `modes: [\"env\"]`",
            manifest.image_ref, dev.modes
        )));
    }

    Ok(ResolvedImage {
        reference: manifest.image_ref.clone(),
        dir: dir.to_path_buf(),
        manifest,
        source,
    })
}

/// Platform default for the engine-vm root.
pub fn default_engine_vm_root() -> PathBuf {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    if cfg!(target_os = "macos") {
        home.join("Library")
            .join("Application Support")
            .join("Sysemble")
            .join("engine-vm")
    } else {
        std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .map(|dir| dir.join("sysemble").join("engine-vm"))
            .unwrap_or_else(|| {
                home.join(".local")
                    .join("share")
                    .join("sysemble")
                    .join("engine-vm")
            })
    }
}

/// `SYSEMBLE_ENGINE_VM_ROOT`, or [`default_engine_vm_root`].
pub fn engine_vm_root_from_env() -> PathBuf {
    match std::env::var_os("SYSEMBLE_ENGINE_VM_ROOT") {
        Some(value) if !value.is_empty() => absolutize(Path::new(&value)),
        _ => default_engine_vm_root(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_root(label: &str) -> PathBuf {
        static NEXT_ID: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let id = NEXT_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "sysemble-image-{}-{id}-{label}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn manifest_json(version: &str, with_dev: bool) -> String {
        let dev = if with_dev {
            r#",
  "disk": {"path": "disk.img", "sha256": "abc123", "size_bytes": 12},
  "dev": {
    "modes": ["env"],
    "cmdline": "sysemble.mode=env",
    "bootstrap_unit": "sysemble-bootstrap.service",
    "repo_tag": "sysemble-repo",
    "control_tag": "sysemble-control",
    "ssh": {"port": 22, "user": "dev"}
  }"#
        } else {
            ""
        };
        format!(
            r#"{{
  "schema": 1,
  "name": "sysemble-vm",
  "version": "{version}",
  "ref": "sysemble-vm:{version}",
  "arch": "arm64"{dev}
}}"#
        )
    }

    fn make_image(root: &Path, version: &str, with_dev: bool) -> PathBuf {
        let dir = root.join(version);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(MANIFEST_FILE), manifest_json(version, with_dev)).unwrap();
        for name in REQUIRED_IMAGE_FILES {
            std::fs::write(dir.join(name), b"x").unwrap();
        }
        dir
    }

    fn request<'a>(root: &'a Path) -> ImageRequest<'a> {
        ImageRequest {
            base_dir: root,
            cli_dir: None,
            env_image: None,
            engine_vm_root: root,
        }
    }

    #[test]
    fn resolves_a_ref_through_the_engine_vm_root() {
        let root = temp_root("ref");
        make_image(&root, "0.3.0", true);

        let mut req = request(&root);
        req.env_image = Some("sysemble-vm:0.3.0");
        let image = resolve_image(&req).unwrap();
        assert_eq!(image.reference, "sysemble-vm:0.3.0");
        assert_eq!(image.dir, root.join("0.3.0"));
        assert_eq!(image.source, ImageSource::EnvRef);
        assert_eq!(image.repo_tag(), "sysemble-repo");
        assert_eq!(image.control_tag(), "sysemble-control");
        assert_eq!(image.ssh_port(), 22);
        assert_eq!(image.ssh_user().unwrap(), "dev");
        assert_eq!(image.disk_sha256().unwrap(), "abc123");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn rejects_a_manifest_ref_mismatch() {
        let root = temp_root("mismatch");
        let dir = make_image(&root, "0.3.0", true);
        std::fs::write(
            dir.join(MANIFEST_FILE),
            manifest_json("0.3.0", true).replace("sysemble-vm:0.3.0", "sysemble-vm:9.9.9"),
        )
        .unwrap();

        let mut req = request(&root);
        req.env_image = Some("sysemble-vm:0.3.0");
        let error = resolve_image(&req).expect_err("mismatched ref must be rejected");
        let message = error.to_string();
        assert!(message.contains("must match exactly"), "{message}");
        assert!(message.contains("9.9.9"), "{message}");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn reports_missing_boot_files() {
        let root = temp_root("missing-file");
        let dir = make_image(&root, "0.3.0", true);
        std::fs::remove_file(dir.join("disk.img")).unwrap();

        let mut req = request(&root);
        req.env_image = Some("sysemble-vm:0.3.0");
        let error = resolve_image(&req).expect_err("incomplete image must be rejected");
        let message = error.to_string();
        assert!(message.contains("disk.img"), "{message}");
        assert!(message.contains("incomplete"), "{message}");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn rejects_a_v2_manifest_without_a_dev_section() {
        let root = temp_root("v2");
        make_image(&root, "0.2.0", false);

        let mut req = request(&root);
        req.env_image = Some("sysemble-vm:0.2.0");
        let error = resolve_image(&req).expect_err("v2 images must not serve env");
        let message = error.to_string();
        assert!(message.contains("no `dev` section"), "{message}");
        assert!(message.contains("0.2.0"), "{message}");
        assert!(message.contains("0.3.0"), "{message}");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn rejects_a_dev_section_without_the_env_mode() {
        let root = temp_root("modes");
        let dir = make_image(&root, "0.3.0", true);
        std::fs::write(
            dir.join(MANIFEST_FILE),
            manifest_json("0.3.0", true).replace("\"modes\": [\"env\"]", "\"modes\": [\"run\"]"),
        )
        .unwrap();

        let mut req = request(&root);
        req.env_image = Some("sysemble-vm:0.3.0");
        let error = resolve_image(&req).expect_err("missing env mode must be rejected");
        assert!(error.to_string().contains("env"), "{error}");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn requires_a_disk_sha_and_an_ssh_user() {
        let root = temp_root("manifest-required");
        let dir = make_image(&root, "0.3.0", true);
        std::fs::write(
            dir.join(MANIFEST_FILE),
            manifest_json("0.3.0", true).replace("\"sha256\": \"abc123\"", "\"sha256\": \"\""),
        )
        .unwrap();
        let mut req = request(&root);
        req.env_image = Some("sysemble-vm:0.3.0");
        let image = resolve_image(&req).unwrap();
        assert!(image
            .disk_sha256()
            .unwrap_err()
            .to_string()
            .contains("disk.sha256"));

        std::fs::write(
            dir.join(MANIFEST_FILE),
            manifest_json("0.3.0", true).replace("\"user\": \"dev\"", "\"user\": \"\""),
        )
        .unwrap();
        let image = resolve_image(&req).unwrap();
        assert!(image
            .ssh_user()
            .unwrap_err()
            .to_string()
            .contains("dev.ssh.user"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn resolves_a_directory_path_from_env_yaml() {
        let root = temp_root("dir");
        let dir = make_image(&root, "0.3.0", true);
        let env_dir = root.join("project");
        std::fs::create_dir_all(&env_dir).unwrap();

        let mut req = request(&root);
        req.base_dir = &env_dir;
        req.env_image = Some("../0.3.0");
        let image = resolve_image(&req).unwrap();
        assert_eq!(image.dir, dir);
        assert_eq!(image.source, ImageSource::EnvDir);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn cli_directory_beats_env_image_refs() {
        let root = temp_root("cli");
        let cli_dir = make_image(&root, "0.3.0", true);
        make_image(&root, "0.4.0", true);

        let mut req = request(&root);
        req.cli_dir = Some(&cli_dir);
        req.env_image = Some("sysemble-vm:0.4.0");
        let image = resolve_image(&req).unwrap();
        assert_eq!(image.dir, cli_dir);
        assert_eq!(image.source, ImageSource::CliDir);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn falls_back_to_the_built_in_default() {
        let root = temp_root("default");
        make_image(&root, "0.3.0", true);

        let req = request(&root);
        let image = resolve_image(&req).unwrap();
        assert_eq!(image.reference, DEFAULT_IMAGE);
        assert_eq!(image.source, ImageSource::Default);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn reports_a_missing_engine_vm_root() {
        let root = temp_root("no-root");
        let mut req = request(&root);
        req.env_image = Some("sysemble-vm:0.3.0");
        let error = resolve_image(&req).expect_err("missing root must be reported");
        let message = error.to_string();
        assert!(message.contains("does not exist"), "{message}");
        assert!(message.contains("SYSEMBLE_ENGINE_VM_ROOT"), "{message}");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn rejects_a_non_ref_value() {
        let root = temp_root("bad-ref");
        let mut req = request(&root);
        req.env_image = Some("sysemble-vm");
        let error = resolve_image(&req).expect_err("bad ref must be rejected");
        assert!(error.to_string().contains("name:x.y.z"), "{error}");
        let _ = std::fs::remove_dir_all(&root);
    }
}
