//! The `env.yaml` runtime contract (M0-C5, `sysemble/env/v1`).
//!
//! `env.yaml` is the minimal runtime description of one development
//! environment: its name, the optional dev image, an optional buildspec whose
//! path and SHA-256 are recorded but whose contents are not parsed, the
//! repository directory shared at `/work`, CPU/memory sizing, and an optional
//! SSH key. Everything else (the image manifest's `dev.ssh.user`, the fixed
//! `/work` mount, read-write access) is not configurable here.
//!
//! The model mirrors `spec/env.schema.json` field for field and uses
//! `deny_unknown_fields`: an unknown key is a hard parse error, because a
//! dropped runtime key would silently change the environment.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sysemble_core::Diagnostic;

use crate::error::EnvError;

/// Version of the `env.yaml` format understood by this crate.
pub const ENV_API_VERSION: &str = "sysemble/env/v1";

/// Stable diagnostic codes emitted for `env.yaml`.
pub mod env_codes {
    /// `/apiVersion` is not [`ENV_API_VERSION`].
    pub const API_VERSION_UNSUPPORTED: &str = "env.api_version.unsupported";
    /// `/name` does not match `^[a-z][a-z0-9-]{0,31}$`.
    pub const NAME_INVALID: &str = "env.name.invalid";
    /// The file named by `/spec` does not exist or cannot be read.
    pub const SPEC_MISSING: &str = "env.spec.missing";
    /// `runtime` is not `vm`.
    pub const RUNTIME_UNSUPPORTED: &str = "env.runtime.unsupported";
    /// `image` is neither an `name:x.y.z` ref nor a directory path.
    pub const IMAGE_INVALID: &str = "env.image.invalid";
    /// `repo.path` does not exist.
    pub const REPO_PATH_NOT_FOUND: &str = "env.repo.path.not_found";
    /// `repo.path` exists but is not a directory.
    pub const REPO_PATH_NOT_DIR: &str = "env.repo.path.not_dir";
    /// `resources.cpus` is outside 1..=8.
    pub const RESOURCES_CPUS: &str = "env.resources.cpus";
    /// `resources.memory_mb` is outside 2048..=16384.
    pub const RESOURCES_MEMORY_MB: &str = "env.resources.memory_mb";
    /// `display` names a size that is not offered.
    pub const DISPLAY_SIZE: &str = "env.display.size";
    /// `ssh.key` is set but empty.
    pub const SSH_KEY_EMPTY: &str = "env.ssh.key.empty";
    /// `ssh.key` is set but the matching `.pub` file is missing.
    pub const SSH_KEY_PUBLIC_MISSING: &str = "env.ssh.key.public_missing";
    /// `repo.path` is empty.
    pub const REPO_PATH_EMPTY: &str = "env.repo.path.empty";
}

/// Repository share. The mount point (`/work`) and read-write access are fixed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Repo {
    /// Host path, relative to the directory containing `env.yaml`.
    pub path: String,
}

/// Virtual machine sizing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Resources {
    #[serde(default = "default_cpus")]
    pub cpus: u32,
    #[serde(default = "default_memory_mb")]
    pub memory_mb: u32,
}

impl Default for Resources {
    fn default() -> Self {
        Self {
            cpus: default_cpus(),
            memory_mb: default_memory_mb(),
        }
    }
}

fn default_cpus() -> u32 {
    4
}

fn default_memory_mb() -> u32 {
    4096
}

/// SSH access to the guest.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ssh {
    /// Path to an existing private key. Omitted means "generate one per env".
    pub key: Option<String>,
}

fn default_runtime() -> String {
    "vm".to_string()
}

/// Root object of an `env.yaml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EnvFile {
    #[serde(rename = "apiVersion")]
    pub api_version: String,
    pub name: String,
    /// Optional image override: an `name:x.y.z` ref or a directory path.
    pub image: Option<String>,
    /// Optional buildspec path. Only the path and its SHA-256 are recorded.
    pub spec: Option<String>,
    #[serde(default = "default_runtime")]
    pub runtime: String,
    pub repo: Repo,
    #[serde(default)]
    pub resources: Resources,
    #[serde(default)]
    pub ssh: Ssh,
    /// A display for the workspace (a desktop): `true` for the usual size,
    /// or `{width, height}`. Absent or `false`: none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display: Option<Display>,
    /// Sound output (design 0029); needs a display. Absent or `false`: none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sound: Option<bool>,
}

/// `display` in `env.yaml`: the switch, or a size.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Display {
    Switch(bool),
    Size(DisplaySize),
}

/// A display's size in pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DisplaySize {
    pub width: u32,
    pub height: u32,
}

impl DisplaySize {
    /// What `display: true` means.
    pub const DEFAULT: DisplaySize = DisplaySize {
        width: 1280,
        height: 800,
    };

    /// Whether this size is offered: even numbers, 640-1920 wide and
    /// 480-1080 high.
    pub fn offered(&self) -> bool {
        (640..=1920).contains(&self.width)
            && (480..=1080).contains(&self.height)
            && self.width.is_multiple_of(2)
            && self.height.is_multiple_of(2)
    }
}

impl Display {
    /// The size asked for; `None`: no display.
    pub fn size(&self) -> Option<DisplaySize> {
        match self {
            Display::Switch(false) => None,
            Display::Switch(true) => Some(DisplaySize::DEFAULT),
            Display::Size(size) => Some(*size),
        }
    }
}

/// A loaded (and possibly invalid) environment definition.
///
/// `load_and_validate` always returns this; the caller decides whether
/// [`LoadedEnv::has_errors`] must stop the command.
#[derive(Debug)]
pub struct LoadedEnv {
    /// Absolute `env.yaml` path.
    pub path: PathBuf,
    /// Directory containing `env.yaml`; relative paths resolve from here.
    pub dir: PathBuf,
    pub file: EnvFile,
    /// `resources.cpus` and `resources.memory_mb` as they are written in the
    /// file; `None` when it leaves them out and `file` holds the default.
    pub cpus: Option<u32>,
    pub memory_mb: Option<u32>,
    /// Absolute path to the referenced buildspec, when `spec` was given.
    pub spec_path: Option<PathBuf>,
    /// SHA-256 of the buildspec bytes, when `spec` was given and readable.
    pub spec_sha256: Option<String>,
    pub diagnostics: Vec<Diagnostic>,
}

impl LoadedEnv {
    pub fn has_errors(&self) -> bool {
        self.diagnostics
            .iter()
            .any(sysemble_core::Diagnostic::is_error)
    }

    /// Warning messages, carried into `env.json` and printed by the CLI.
    pub fn warnings(&self) -> Vec<String> {
        self.diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.is_warning())
            .map(|diagnostic| diagnostic.message.clone())
            .collect()
    }

    /// Absolute host directory shared at `/work`.
    pub fn repo_path(&self) -> PathBuf {
        resolve_relative(&self.dir, &self.file.repo.path)
    }
}

/// Read and deserialize an `env.yaml`.
fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(digest.len() * 2);
    for byte in digest {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

pub fn load(path: &Path) -> Result<EnvFile, EnvError> {
    let text = std::fs::read_to_string(path).map_err(|source| EnvError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    serde_yaml::from_str(&text).map_err(|source| EnvError::Parse {
        path: path.to_path_buf(),
        source,
    })
}

/// Read, deserialize, and validate an `env.yaml`.
///
/// Parse and IO failures are returned as errors; semantic findings are stored
/// in [`LoadedEnv::diagnostics`] so the CLI can print them in the same format as
/// `sysemble validate`. The buildspec named by `spec` is hashed but never
/// parsed.
pub fn load_and_validate(path: &Path) -> Result<LoadedEnv, EnvError> {
    let absolute = absolutize(path);
    let file = load(&absolute)?;
    let dir = absolute
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));

    let mut diagnostics = validate_file(&absolute, &file);

    let (spec_path, spec_sha256) = match &file.spec {
        Some(spec) => {
            let resolved = resolve_relative(&dir, spec);
            match std::fs::read(&resolved) {
                Ok(bytes) => (Some(resolved), Some(sha256_hex(&bytes))),
                Err(source) => {
                    diagnostics.push(Diagnostic::error(
                        env_codes::SPEC_MISSING,
                        "/spec",
                        format!(
                            "spec `{}` cannot be read (resolved to `{}`): {source}",
                            spec,
                            resolved.display()
                        ),
                    ));
                    (Some(resolved), None)
                }
            }
        }
        None => (None, None),
    };

    let written = written_resources(&absolute);
    Ok(LoadedEnv {
        path: absolute,
        dir,
        cpus: written.0.then_some(file.resources.cpus),
        memory_mb: written.1.then_some(file.resources.memory_mb),
        file,
        spec_path,
        spec_sha256,
        diagnostics,
    })
}

/// Whether the file says `resources.cpus` and `resources.memory_mb` itself.
fn written_resources(path: &Path) -> (bool, bool) {
    let resources = std::fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_yaml::from_str::<serde_yaml::Value>(&text).ok())
        .and_then(|value| value.get("resources").cloned())
        .unwrap_or_default();
    let has = |key: &str| resources.get(key).is_some();
    (has("cpus"), has("memory_mb"))
}

/// Everything that can be checked without the image manifest.
fn validate_file(env_path: &Path, file: &EnvFile) -> Vec<Diagnostic> {
    let mut diagnostics = Vec::new();

    if file.api_version != ENV_API_VERSION {
        diagnostics.push(Diagnostic::error(
            env_codes::API_VERSION_UNSUPPORTED,
            "/apiVersion",
            format!(
                "unsupported apiVersion `{}`; this build understands `{ENV_API_VERSION}`",
                file.api_version
            ),
        ));
    }

    if !is_env_name(&file.name) {
        diagnostics.push(Diagnostic::error(
            env_codes::NAME_INVALID,
            "/name",
            format!(
                "name `{}` must be 1-32 characters of lowercase letters, digits, or hyphens, \
                 starting with a letter",
                file.name
            ),
        ));
    }

    if file.runtime != "vm" {
        diagnostics.push(Diagnostic::error(
            env_codes::RUNTIME_UNSUPPORTED,
            "/runtime",
            format!(
                "runtime `{}` is not supported; the only accepted value is `vm`",
                file.runtime
            ),
        ));
    }

    if let Some(image) = &file.image {
        if !is_image_path(image) && !is_image_ref(image) {
            diagnostics.push(Diagnostic::error(
                env_codes::IMAGE_INVALID,
                "/image",
                format!(
                    "image `{image}` must be an `name:x.y.z` ref or a directory path \
                     (contains `/` or starts with `.`, `~`, or `/`)"
                ),
            ));
        }
    }

    let dir = env_path
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    if file.repo.path.trim().is_empty() {
        diagnostics.push(Diagnostic::error(
            env_codes::REPO_PATH_EMPTY,
            "/repo/path",
            "repo.path must not be empty",
        ));
    }
    let repo_path = resolve_relative(&dir, &file.repo.path);
    if !file.repo.path.trim().is_empty() && !repo_path.exists() {
        diagnostics.push(Diagnostic::error(
            env_codes::REPO_PATH_NOT_FOUND,
            "/repo/path",
            format!(
                "repo.path `{}` does not exist (resolved to `{}`)",
                file.repo.path,
                repo_path.display()
            ),
        ));
    } else if !file.repo.path.trim().is_empty() && !repo_path.is_dir() {
        diagnostics.push(Diagnostic::error(
            env_codes::REPO_PATH_NOT_DIR,
            "/repo/path",
            format!(
                "repo.path `{}` is not a directory (resolved to `{}`)",
                file.repo.path,
                repo_path.display()
            ),
        ));
    }

    if !(1..=8).contains(&file.resources.cpus) {
        diagnostics.push(Diagnostic::error(
            env_codes::RESOURCES_CPUS,
            "/resources/cpus",
            format!("resources.cpus {} is outside 1-8", file.resources.cpus),
        ));
    }
    if !(2048..=16384).contains(&file.resources.memory_mb) {
        diagnostics.push(Diagnostic::error(
            env_codes::RESOURCES_MEMORY_MB,
            "/resources/memory_mb",
            format!(
                "resources.memory_mb {} is outside 2048-16384",
                file.resources.memory_mb
            ),
        ));
    }

    if let Some(size) = file.display.and_then(|display| display.size()) {
        if !size.offered() {
            diagnostics.push(Diagnostic::error(
                env_codes::DISPLAY_SIZE,
                "/display",
                format!(
                    "display {}x{} is not offered: the width is an even number from 640 to 1920, \
                     the height an even number from 480 to 1080",
                    size.width, size.height
                ),
            ));
        }
    }

    if let Some(key) = &file.ssh.key {
        if key.trim().is_empty() {
            diagnostics.push(Diagnostic::error(
                env_codes::SSH_KEY_EMPTY,
                "/ssh/key",
                "ssh.key must not be empty; omit it to generate a per-env key",
            ));
        } else {
            let private = resolve_relative(&dir, key);
            let public = PathBuf::from(format!("{}.pub", private.display()));
            if !public.is_file() {
                diagnostics.push(Diagnostic::error(
                    env_codes::SSH_KEY_PUBLIC_MISSING,
                    "/ssh/key",
                    format!(
                        "ssh.key `{}` has no public key at `{}`; ssh-keygen writes both files",
                        key,
                        public.display()
                    ),
                ));
            }
        }
    }

    diagnostics
}

/// `^[a-z][a-z0-9-]{0,31}$`
pub fn is_env_name(value: &str) -> bool {
    let mut chars = value.chars();
    match chars.next() {
        Some(first) if first.is_ascii_lowercase() => {}
        _ => return false,
    }
    let rest: Vec<char> = chars.collect();
    rest.len() <= 31
        && rest
            .iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == '-')
}

/// True when an `image` value names a directory rather than an image ref.
pub fn is_image_path(value: &str) -> bool {
    value.contains('/')
        || value.starts_with('.')
        || value.starts_with('~')
        || value.starts_with('/')
}

/// `^[a-z0-9][a-z0-9._-]*:[0-9]+\.[0-9]+\.[0-9]+$`
///
/// Moved here from `sysemble-core` when `dev.env` was removed from the
/// buildspec: the only consumer of image refs is the env runtime.
pub fn is_image_ref(value: &str) -> bool {
    let Some((name, version)) = value.split_once(':') else {
        return false;
    };
    let mut name_chars = name.chars();
    match name_chars.next() {
        Some(first) if first.is_ascii_lowercase() || first.is_ascii_digit() => {}
        _ => return false,
    }
    if !name_chars
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '_' | '-'))
    {
        return false;
    }

    let parts: Vec<&str> = version.split('.').collect();
    parts.len() == 3
        && parts
            .iter()
            .all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))
}

/// Expand `~` and make a path absolute (without resolving symlinks).
pub fn absolutize(path: &Path) -> PathBuf {
    let expanded = expand_tilde(path);
    if expanded.is_absolute() {
        normalize(&expanded)
    } else {
        let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        normalize(&cwd.join(expanded))
    }
}

/// Resolve a user-supplied path against a base directory, expanding `~`.
pub fn resolve_relative(base: &Path, value: &str) -> PathBuf {
    let expanded = expand_tilde(Path::new(value));
    if expanded.is_absolute() {
        normalize(&expanded)
    } else {
        normalize(&base.join(expanded))
    }
}

fn expand_tilde(path: &Path) -> PathBuf {
    let Some(text) = path.to_str() else {
        return path.to_path_buf();
    };
    if text == "~" {
        return home_dir();
    }
    if let Some(rest) = text.strip_prefix("~/") {
        return home_dir().join(rest);
    }
    path.to_path_buf()
}

fn home_dir() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("~"))
}

/// Lexically remove `.` and `..` components without touching the filesystem.
pub fn normalize(path: &Path) -> PathBuf {
    let mut result = PathBuf::new();
    for component in path.components() {
        match component {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                if !result.pop() {
                    result.push("..");
                }
            }
            other => result.push(other.as_os_str()),
        }
    }
    if result.as_os_str().is_empty() {
        PathBuf::from(".")
    } else {
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ENV: &str = "\
apiVersion: sysemble/env/v1
name: dev
repo:
  path: .
";

    fn temp_dir(label: &str) -> PathBuf {
        static NEXT_ID: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let id = NEXT_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "sysemble-envfile-{}-{id}-{label}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write_env(dir: &Path, contents: &str) -> PathBuf {
        std::fs::create_dir_all(dir).unwrap();
        let path = dir.join("env.yaml");
        std::fs::write(&path, contents).unwrap();
        path
    }

    fn validate_with(env: &str) -> LoadedEnv {
        let dir = temp_dir("case");
        let path = write_env(&dir, env);
        let loaded = load_and_validate(&path).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        loaded
    }

    #[test]
    fn display_is_a_switch_or_a_size_and_only_offered_sizes_pass() {
        let none = validate_with(ENV);
        assert!(!none.has_errors());
        assert_eq!(none.file.display, None);

        let on = validate_with(&format!("{ENV}display: true\n"));
        assert!(!on.has_errors());
        assert_eq!(on.file.display.unwrap().size(), Some(DisplaySize::DEFAULT));
        let off = validate_with(&format!("{ENV}display: false\n"));
        assert!(!off.has_errors());
        assert_eq!(off.file.display.unwrap().size(), None);

        let sized = validate_with(&format!("{ENV}display:\n  width: 1920\n  height: 1080\n"));
        assert!(!sized.has_errors());
        assert_eq!(
            sized.file.display.unwrap().size(),
            Some(DisplaySize {
                width: 1920,
                height: 1080
            })
        );

        for (width, height) in [
            (638, 480),
            (1922, 1080),
            (800, 478),
            (800, 1082),
            (801, 600),
        ] {
            let loaded = validate_with(&format!(
                "{ENV}display:\n  width: {width}\n  height: {height}\n"
            ));
            assert_eq!(
                codes(&loaded),
                vec![env_codes::DISPLAY_SIZE],
                "{width}x{height}"
            );
        }
        // Neither shape: the file does not parse as an environment.
        let dir = temp_dir("display-shape");
        for wrong in [
            "display: on-please\n",
            "display:\n  width: 800\n",
            "display:\n  width: 800\n  height: 600\n  depth: 24\n",
        ] {
            let path = write_env(&dir, &format!("{ENV}{wrong}"));
            let loaded = load_and_validate(&path);
            assert!(
                loaded.is_err() || loaded.as_ref().is_ok_and(LoadedEnv::has_errors),
                "{wrong}"
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn codes(loaded: &LoadedEnv) -> Vec<&str> {
        loaded
            .diagnostics
            .iter()
            .map(|diagnostic| diagnostic.code.as_str())
            .collect()
    }

    fn error_for<'a>(loaded: &'a LoadedEnv, code: &str) -> &'a Diagnostic {
        loaded
            .diagnostics
            .iter()
            .find(|diagnostic| diagnostic.code == code)
            .unwrap_or_else(|| panic!("missing `{code}` in {:?}", loaded.diagnostics))
    }

    #[test]
    fn accepts_the_minimal_env_yaml() {
        let loaded = validate_with(ENV);
        assert!(!loaded.has_errors(), "{:?}", loaded.diagnostics);
        assert_eq!(loaded.file.name, "dev");
        assert_eq!(loaded.file.runtime, "vm");
        assert_eq!(loaded.file.resources, Resources::default());
        assert_eq!(loaded.file.resources.cpus, 4);
        assert_eq!(loaded.file.resources.memory_mb, 4096);
        assert_eq!(loaded.file.ssh, Ssh::default());
        assert!(loaded.file.image.is_none());
        assert!(loaded.file.spec.is_none());
        assert!(loaded.spec_path.is_none());
        assert!(loaded.spec_sha256.is_none());
        assert_eq!(loaded.repo_path(), loaded.dir);
    }

    #[test]
    fn accepts_every_optional_field() {
        let env = "\
apiVersion: sysemble/env/v1
name: dev-2
runtime: vm
image: sysemble-vm:0.3.0
spec: buildspec.yaml
repo:
  path: .
resources:
  cpus: 8
  memory_mb: 16384
ssh:
  key: null
";
        let dir = temp_dir("full");
        std::fs::write(dir.join("buildspec.yaml"), "anything: true\n").unwrap();
        let path = write_env(&dir, env);
        let loaded = load_and_validate(&path).unwrap();
        assert!(!loaded.has_errors(), "{:?}", loaded.diagnostics);
        assert_eq!(loaded.file.image.as_deref(), Some("sysemble-vm:0.3.0"));
        assert_eq!(
            loaded.spec_path.as_deref(),
            Some(dir.join("buildspec.yaml").as_path())
        );
        assert_eq!(
            loaded.spec_sha256.as_deref(),
            Some(sha256_hex(b"anything: true\n").as_str())
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn validates_the_api_version() {
        let loaded = validate_with(&ENV.replace("sysemble/env/v1", "sysemble/env/v2"));
        let diagnostic = error_for(&loaded, env_codes::API_VERSION_UNSUPPORTED);
        assert_eq!(diagnostic.path, "/apiVersion");
        assert!(diagnostic.message.contains("sysemble/env/v1"));
    }

    #[test]
    fn validates_the_name_pattern() {
        let max_name = "a".repeat(32);
        let long_name = "a".repeat(33);
        for (name, ok) in [
            ("dev", true),
            ("a", true),
            ("dev-2", true),
            (max_name.as_str(), true),
            ("", false),
            ("Dev", false),
            ("1dev", false),
            ("-dev", false),
            ("dev_x", false),
            (long_name.as_str(), false),
        ] {
            let env = ENV.replace("name: dev", &format!("name: {name}"));
            let loaded = validate_with(&env);
            let has = codes(&loaded).contains(&env_codes::NAME_INVALID);
            assert_eq!(!has, ok, "name `{name}`: {:?}", loaded.diagnostics);
        }
    }

    #[test]
    fn accepts_only_the_vm_runtime() {
        let loaded = validate_with(&ENV.replace("name: dev", "name: dev\nruntime: vm"));
        assert!(!loaded.has_errors(), "{:?}", loaded.diagnostics);

        let loaded = validate_with(&ENV.replace("name: dev", "name: dev\nruntime: container"));
        let diagnostic = error_for(&loaded, env_codes::RUNTIME_UNSUPPORTED);
        assert_eq!(diagnostic.path, "/runtime");
        assert!(diagnostic.message.contains("vm"));
    }

    #[test]
    fn validates_image_refs_and_paths() {
        for image in [
            "sysemble-vm:0.3.0",
            "./images",
            "images/dev",
            "/abs/image",
            "~/img",
        ] {
            let env = format!("{ENV}image: {image}\n");
            let loaded = validate_with(&env);
            assert!(
                !codes(&loaded).contains(&env_codes::IMAGE_INVALID),
                "`{image}` should be accepted: {:?}",
                loaded.diagnostics
            );
        }
        for image in ["sysemble-vm", "sysemble-vm:latest", "Sysemble:1.2.3", "a:b"] {
            let env = format!("{ENV}image: {image}\n");
            let loaded = validate_with(&env);
            let diagnostic = error_for(&loaded, env_codes::IMAGE_INVALID);
            assert_eq!(diagnostic.path, "/image");
            assert!(diagnostic.message.contains(image));
        }

        // An explicitly empty image is not an omitted image.
        let loaded = validate_with(&format!("{ENV}image: \"\"\n"));
        assert!(codes(&loaded).contains(&env_codes::IMAGE_INVALID));
    }

    #[test]
    fn records_the_spec_without_parsing_it() {
        let dir = temp_dir("spec");
        std::fs::write(dir.join("buildspec.yaml"), "not: [a, buildspec\n").unwrap();
        let path = write_env(&dir, &format!("{ENV}spec: buildspec.yaml\n"));
        let loaded = load_and_validate(&path).unwrap();
        assert!(!loaded.has_errors(), "{:?}", loaded.diagnostics);
        assert_eq!(
            loaded.spec_path.as_deref(),
            Some(dir.join("buildspec.yaml").as_path())
        );
        assert!(loaded.spec_sha256.is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rejects_a_missing_spec_file() {
        let dir = temp_dir("missing-spec");
        let path = write_env(&dir, &format!("{ENV}spec: nope.yaml\n"));
        let loaded = load_and_validate(&path).unwrap();
        let diagnostic = error_for(&loaded, env_codes::SPEC_MISSING);
        assert_eq!(diagnostic.path, "/spec");
        assert!(diagnostic.message.contains("nope.yaml"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reports_missing_and_non_directory_repo_paths() {
        let dir = temp_dir("repo");
        let path = write_env(&dir, &ENV.replace("path: .", "path: missing-dir"));
        let loaded = load_and_validate(&path).unwrap();
        let diagnostic = error_for(&loaded, env_codes::REPO_PATH_NOT_FOUND);
        assert_eq!(diagnostic.path, "/repo/path");
        assert!(diagnostic.message.contains("missing-dir"));

        std::fs::write(dir.join("not-a-dir"), "x").unwrap();
        let path = write_env(&dir, &ENV.replace("path: .", "path: not-a-dir"));
        let loaded = load_and_validate(&path).unwrap();
        assert!(codes(&loaded).contains(&env_codes::REPO_PATH_NOT_DIR));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn enforces_resource_ranges() {
        for (field, value, code) in [
            ("cpus", "0", env_codes::RESOURCES_CPUS),
            ("cpus", "9", env_codes::RESOURCES_CPUS),
            ("memory_mb", "1024", env_codes::RESOURCES_MEMORY_MB),
            ("memory_mb", "16385", env_codes::RESOURCES_MEMORY_MB),
        ] {
            let env = format!("{ENV}resources:\n  {field}: {value}\n");
            let loaded = validate_with(&env);
            assert!(
                codes(&loaded).contains(&code),
                "{field}={value} should emit {code}: {:?}",
                loaded.diagnostics
            );
        }

        for (cpus, memory) in [(1, 2048), (8, 16384)] {
            let env = format!("{ENV}resources:\n  cpus: {cpus}\n  memory_mb: {memory}\n");
            let loaded = validate_with(&env);
            assert!(
                !loaded.has_errors(),
                "boundary {cpus}/{memory} should pass: {:?}",
                loaded.diagnostics
            );
        }
    }

    #[test]
    fn reports_a_missing_public_key_for_an_explicit_ssh_key() {
        let dir = temp_dir("ssh-key");
        let path = write_env(&dir, &format!("{ENV}ssh:\n  key: my-key\n"));
        let loaded = load_and_validate(&path).unwrap();
        let diagnostic = error_for(&loaded, env_codes::SSH_KEY_PUBLIC_MISSING);
        assert_eq!(diagnostic.path, "/ssh/key");
        assert!(diagnostic.message.contains("my-key.pub"));

        std::fs::write(dir.join("my-key.pub"), "ssh-ed25519 AAAA\n").unwrap();
        let path = write_env(&dir, &format!("{ENV}ssh:\n  key: my-key\n"));
        let loaded = load_and_validate(&path).unwrap();
        assert!(!loaded.has_errors(), "{:?}", loaded.diagnostics);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rejects_unknown_fields() {
        let dir = temp_dir("unknown");
        let path = write_env(&dir, &format!("{ENV}bogus: 1\n"));
        let error = load_and_validate(&path).expect_err("unknown key must fail parsing");
        assert!(error.to_string().contains("bogus"), "{error}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Every field removed by M0-C5 must be a parse error that names the field.
    #[test]
    fn every_removed_field_is_rejected_by_name() {
        let cases = [
            ("ports:\n  - {host: 3000, guest: 3000}\n", "ports"),
            ("idle_timeout_minutes: 120\n", "idle_timeout_minutes"),
            ("evidence:\n  enabled: true\n", "evidence"),
        ];
        for (snippet, field) in cases {
            let dir = temp_dir(field);
            let path = write_env(&dir, &format!("{ENV}{snippet}"));
            let error = load_and_validate(&path)
                .err()
                .unwrap_or_else(|| panic!("`{field}` must be rejected"));
            assert!(
                error.to_string().contains(field),
                "error for `{field}` must name it: {error}"
            );
            let _ = std::fs::remove_dir_all(&dir);
        }

        for (snippet, field) in [
            ("resources:\n  disk_gb: 20\n", "disk_gb"),
            ("repo:\n  path: .\n  mount: /work\n", "mount"),
            ("repo:\n  path: .\n  access: rw\n", "access"),
            ("ssh:\n  user: dev\n", "user"),
        ] {
            let dir = temp_dir(field);
            let path = write_env(&dir, &format!("{ENV}{snippet}"));
            let error = load_and_validate(&path)
                .err()
                .unwrap_or_else(|| panic!("`{field}` must be rejected"));
            assert!(
                error.to_string().contains(field),
                "error for `{field}` must name it: {error}"
            );
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn rejects_an_empty_repo_path() {
        let env = ENV.replace("path: .", "path: \"\"");
        let loaded = validate_with(&env);
        let diagnostic = error_for(&loaded, env_codes::REPO_PATH_EMPTY);
        assert_eq!(diagnostic.path, "/repo/path");
    }

    #[test]
    fn rejects_an_empty_ssh_key() {
        let env = format!("{ENV}ssh:\n  key: \"\"\n");
        let loaded = validate_with(&env);
        let diagnostic = error_for(&loaded, env_codes::SSH_KEY_EMPTY);
        assert_eq!(diagnostic.path, "/ssh/key");
    }

    #[test]
    fn image_ref_and_path_grammar_match_the_schema() {
        assert!(is_image_ref("sysemble-vm:0.3.0"));
        assert!(is_image_ref("a:0.0.1"));
        assert!(is_image_ref("sysemble-vm.dev_1:12.34.56"));
        assert!(!is_image_ref("sysemble-vm:latest"));
        assert!(!is_image_ref("sysemble-vm"));
        assert!(!is_image_ref("Sysemble:1.2.3"));
        assert!(is_image_path("./image"));
        assert!(is_image_path("/image"));
        assert!(is_image_path("images/dev"));
        assert!(!is_image_path("sysemble-vm:0.3.0"));
    }

    #[test]
    fn name_pattern_matches_the_schema() {
        assert!(is_env_name("dev"));
        assert!(is_env_name("a-2"));
        assert!(!is_env_name("A"));
        assert!(!is_env_name(""));
    }

    #[test]
    fn resolves_paths_relative_to_env_yaml() {
        let dir = temp_dir("relative");
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(dir.join("buildspec.yaml"), "x: 1\n").unwrap();
        let path = write_env(&dir, &format!("{ENV}spec: buildspec.yaml\n"));
        let loaded = load_and_validate(&path).unwrap();
        assert_eq!(
            loaded.spec_path.as_deref(),
            Some(dir.join("buildspec.yaml").as_path())
        );
        assert_eq!(loaded.repo_path(), dir);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
