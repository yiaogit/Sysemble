//! First-run engine bundle installation (P1-e5c).
//!
//! The app ships one frozen bundle (`bundle.json` and the files it lists). On first start
//! the desktop copies it into
//! `$SYSEMBLE_HOME/images/<image-name>-<vm_version>/` (K15), expanding
//! `disk.img.zst` into a sparse `disk.img` and verifying every digest on the
//! way. The installation is assembled in a sibling `.tmp-*` directory and moved
//! into place with one `rename`, so a crash or a failed verification can never
//! leave a half-installed version where the runtime image resolver would trust
//! it.
//!
//! This module is deliberately plain Rust (no Tauri types): the IPC layer is a
//! thin wrapper and the tests below exercise exactly the production code path.

use std::collections::BTreeMap;
use std::env;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufReader, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Environment override for the bundle directory. Unlike the development-tree
/// candidates it is exclusive: an explicit path must not silently fall back to
/// a different bundle.
pub const BUNDLE_DIR_ENV: &str = "SYSEMBLE_BUNDLE_DIR";

/// Frozen bundle manifest name.
pub const BUNDLE_MANIFEST_FILE: &str = "bundle.json";

/// Frozen installation record name.
pub const INSTALLED_FILE: &str = "installed.json";

/// Level-2 image manifest copied verbatim into the installation.
pub const VM_MANIFEST_FILE: &str = "sysemble-vm.json";

/// Expanded sparse disk image.
pub const DISK_FILE: &str = "disk.img";

/// Compressed disk image shipped in the bundle.
pub const DISK_ARCHIVE_FILE: &str = "disk.img.zst";

/// OCI archive loaded by the guest's `podman load`, for builds in the
/// machine. That mode is a Mac's; Linux has none (design 0037), and the
/// bundle for it comes without the archive.
pub const ENGINE_IMAGE_FILE: &str = "engine-image.tar";

/// Bundle files that must exist and be listed in `bundle.json`.
pub const REQUIRED_BUNDLE_FILES: &[&str] = if cfg!(target_arch = "x86_64") {
    &[VM_MANIFEST_FILE, DISK_ARCHIVE_FILE, "vmlinuz", "initrd.img"]
} else {
    &[
        VM_MANIFEST_FILE,
        DISK_ARCHIVE_FILE,
        "vmlinuz",
        "initrd.img",
        ENGINE_IMAGE_FILE,
    ]
};

/// Files that make an installed version a self-contained unit.
const INSTALLED_FILES: &[&str] = if cfg!(target_arch = "x86_64") {
    &[VM_MANIFEST_FILE, DISK_FILE, "vmlinuz", "initrd.img"]
} else {
    &[
        VM_MANIFEST_FILE,
        DISK_FILE,
        "vmlinuz",
        "initrd.img",
        ENGINE_IMAGE_FILE,
    ]
};

/// `bundle.json` / `installed.json` schema accepted by this build.
pub const INSTALL_SCHEMA: u64 = 1;

/// Free-space floor. ADR 0002 §4 recommends 12 GiB (install ~0.9 GiB + build
/// ~2.5 GiB + a non-APFS fallback that cannot punch holes + headroom).
pub const MIN_FREE_SPACE_BYTES: u64 = 12 * 1024 * 1024 * 1024;

/// Temporary directories older than this are leftovers of an interrupted run.
pub const STALE_TEMP_AGE: Duration = Duration::from_secs(60 * 60);

/// Streaming block size for hashing and zstd decoding.
const CHUNK_SIZE: usize = 1024 * 1024;

/// Prefix reserved for in-flight installations and the broken-version swap.
const TEMP_PREFIX: &str = ".tmp-";

/// What the bundled image has to say its architecture is: the host's own,
/// for the runtime starts no workspace from another.
const VM_ARCH: &str = if cfg!(target_arch = "x86_64") {
    "amd64"
} else {
    "arm64"
};

/// Image name used when a bundle does not record one (older `bundle.json`).
const DEFAULT_IMAGE_NAME: &str = "sysemble-vm";

/// Free-space floor for an install, from ADR 0002 §4.
pub const INSTALL_MIN_FREE_BYTES: u64 = MIN_FREE_SPACE_BYTES;

/// One installation phase, mirrored to the UI event `engine-install-progress`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum InstallPhase {
    Verifying,
    Installing,
    VerifyingImage,
    Ready,
    Error,
}

impl InstallPhase {
    /// Human-readable label for the progress event.
    pub fn message(self) -> &'static str {
        match self {
            Self::Verifying => "Verifying bundle",
            Self::Installing => "Installing engine",
            Self::VerifyingImage => "Verifying disk image",
            Self::Ready => "Engine installed",
            Self::Error => "Install failed",
        }
    }
}

/// Result of `engine_install`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct InstallReport {
    /// Installed VM version (`bundle.json` `vm_version`).
    pub version: String,
    /// Absolute `<version>/` directory.
    pub path: String,
    /// Wall-clock installation time.
    pub duration_ms: u64,
    /// Logical size of the expanded disk image.
    pub disk_size_bytes: u64,
    /// sha256 of the expanded disk image.
    pub disk_sha256: String,
    /// True when a valid installation already existed and nothing was written.
    pub reused: bool,
    /// Desktop app version recorded in `installed.json`.
    pub app_version: String,
}

/// Installation state rendered by the UI at startup.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum InstallStatus {
    NotInstalled,
    Installed {
        version: String,
        path: String,
        disk_size_bytes: u64,
    },
    InstalledBroken {
        reason: String,
        version: Option<String>,
        path: Option<String>,
    },
}

/// Tunables for [`install_from`].
///
/// The defaults are production values. Tests inject a small space requirement
/// and/or an explicit available-bytes value instead of writing a 12 GiB disk.
#[derive(Debug, Clone)]
pub struct InstallOptions {
    /// Version recorded in `installed.json` and checked against
    /// `bundle.json`'s `app_min_version`.
    pub app_version: String,
    /// Free-space floor checked before the expensive verification pass.
    pub min_free_bytes: u64,
    /// Test hook: pretend the target volume has exactly this many bytes free.
    pub available_space_override: Option<u64>,
}

impl Default for InstallOptions {
    fn default() -> Self {
        Self {
            app_version: env!("CARGO_PKG_VERSION").to_string(),
            min_free_bytes: MIN_FREE_SPACE_BYTES,
            available_space_override: None,
        }
    }
}

/// Frozen `bundle.json` shape (extra fields are ignored for forward
/// compatibility with later bundle revisions).
#[derive(Debug, Clone, Deserialize)]
struct BundleManifest {
    schema: u64,
    vm_version: String,
    /// Image name, e.g. `sysemble-vm`; older bundles omit it.
    #[serde(default)]
    image_name: Option<String>,
    #[serde(alias = "min_app_version")]
    app_min_version: String,
    installed: InstalledImage,
    files: BTreeMap<String, FileSpec>,
}

#[derive(Debug, Clone, Deserialize)]
struct InstalledImage {
    disk_size_bytes: u64,
    disk_sha256: String,
}

#[derive(Debug, Clone, Deserialize)]
struct FileSpec {
    sha256: String,
    size_bytes: u64,
}

/// Frozen `installed.json` shape.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstalledRecord {
    pub schema: u64,
    /// Image name, e.g. `sysemble-vm` (K15 directory name prefix).
    #[serde(default = "default_image_name")]
    pub image_name: String,
    pub vm_version: String,
    pub disk_sha256: String,
    pub installed_at: String,
    pub app_version: String,
}

fn default_image_name() -> String {
    DEFAULT_IMAGE_NAME.to_string()
}

/// One validated installation directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstalledVersion {
    pub image_name: String,
    pub version: String,
    pub name: String,
    pub path: PathBuf,
    pub disk_size_bytes: u64,
}

/// The subset of `sysemble-vm.json` the installer must trust.
///
/// The helper/probe still validates the complete image manifest; these checks
/// only make sure the copied manifest agrees with `bundle.json` and with the
/// frozen `<version>/{disk.img,vmlinuz,initrd.img}` layout.
#[derive(Debug, Clone, Deserialize)]
struct VmImageDocument {
    schema: u64,
    name: String,
    version: String,
    arch: String,
    kernel: VmImageFile,
    initrd: VmImageFile,
    disk: VmImageFile,
}

#[derive(Debug, Clone, Deserialize)]
struct VmImageFile {
    path: String,
    #[serde(default)]
    sha256: Option<String>,
    #[serde(default)]
    size_bytes: Option<u64>,
}

/// Install a bundle into `<root>/<version>/`.
///
/// `progress` is called at most once per phase/percent pair. On failure the
/// temporary directory is removed, existing versions are untouched, and an
/// `Error` callback is emitted before the error is returned.
pub fn install_from(
    bundle_dir: &Path,
    root: &Path,
    options: &InstallOptions,
    progress: &dyn Fn(InstallPhase, u8),
) -> Result<InstallReport, String> {
    match install_inner(bundle_dir, root, options, progress) {
        Ok(report) => Ok(report),
        Err(error) => {
            progress(InstallPhase::Error, 0);
            Err(error)
        }
    }
}

fn install_inner(
    bundle_dir: &Path,
    root: &Path,
    options: &InstallOptions,
    progress: &dyn Fn(InstallPhase, u8),
) -> Result<InstallReport, String> {
    let started = Instant::now();
    let mut last: Option<(InstallPhase, u8)> = None;
    let mut emit = |phase: InstallPhase, percent: u8| {
        let percent = percent.min(100);
        if last != Some((phase, percent)) {
            progress(phase, percent);
            last = Some((phase, percent));
        }
    };

    emit(InstallPhase::Verifying, 0);
    let manifest = load_bundle_manifest(bundle_dir)?;
    validate_bundle_manifest(&manifest, &options.app_version)?;
    emit(InstallPhase::Verifying, 5);

    let image_name = manifest
        .image_name
        .clone()
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| DEFAULT_IMAGE_NAME.to_string());
    let target = root.join(installed_dir_name(&image_name, &manifest.vm_version));

    // Idempotent re-run: a valid installation is returned untouched. This is
    // checked before hashing ~600 MiB, so a second launch is cheap.
    if validate_installation(&target).is_ok() {
        emit(InstallPhase::Ready, 100);
        return Ok(InstallReport {
            version: manifest.vm_version.clone(),
            path: target.to_string_lossy().into_owned(),
            duration_ms: duration_ms(started.elapsed()),
            disk_size_bytes: manifest.installed.disk_size_bytes,
            disk_sha256: manifest.installed.disk_sha256.clone(),
            reused: true,
            app_version: options.app_version.clone(),
        });
    }

    ensure_space(root, options)?;
    fs::create_dir_all(root)
        .map_err(|error| format!("cannot create `{}`: {error}", root.display()))?;
    // Another app instance may have crashed; remove only genuinely old
    // temporaries so a concurrent install is not disturbed.
    let _ = clean_stale_temp_dirs(root, SystemTime::now(), STALE_TEMP_AGE);

    // While this directory is there, whoever asks the runtime for the image
    // hears that it is being installed, and not that there is none: so it is
    // made before the seconds that checking the bundle takes.
    let temp = TempGuard::create(root, &installed_dir_name(&image_name, &manifest.vm_version))?;
    verify_bundle_files(bundle_dir, &manifest, &mut emit)?;
    validate_bundle_vm_manifest(bundle_dir, &manifest)?;
    emit(InstallPhase::Installing, 40);

    let copy_work: u64 = [VM_MANIFEST_FILE, "vmlinuz", "initrd.img", ENGINE_IMAGE_FILE]
        .iter()
        .filter_map(|name| manifest.files.get(*name))
        .map(|spec| spec.size_bytes)
        .sum();
    let install_total = copy_work.saturating_add(manifest.installed.disk_size_bytes);
    let mut installed_done = 0u64;

    for name in [VM_MANIFEST_FILE, "vmlinuz", "initrd.img", ENGINE_IMAGE_FILE] {
        // What has to be listed is; the rest is copied where it comes along.
        let Some(spec) = manifest.files.get(name) else {
            continue;
        };
        copy_bundle_file(bundle_dir, temp.path(), name, spec)?;
        installed_done = installed_done.saturating_add(spec.size_bytes);
        emit(
            InstallPhase::Installing,
            percent(40, 45, installed_done, install_total),
        );
    }

    let disk_path = temp.path().join(DISK_FILE);
    decompress_disk(
        &bundle_dir.join(DISK_ARCHIVE_FILE),
        &disk_path,
        manifest.installed.disk_size_bytes,
        &mut |bytes| {
            installed_done = installed_done.saturating_add(bytes);
            emit(
                InstallPhase::Installing,
                percent(40, 45, installed_done, install_total),
            );
        },
    )?;
    // The archive digest was checked above; this is the second half of the
    // contract: the expanded bytes must match the disk digest.

    emit(InstallPhase::VerifyingImage, 85);
    let mut hashed = 0u64;
    let (disk_size, disk_sha) = hash_file_with(&disk_path, &mut |bytes| {
        hashed = hashed.saturating_add(bytes);
        emit(
            InstallPhase::VerifyingImage,
            percent(85, 14, hashed, manifest.installed.disk_size_bytes),
        );
    })?;
    if disk_size != manifest.installed.disk_size_bytes {
        return Err(format!(
            "`{DISK_FILE}` is {disk_size} bytes after expansion, expected {}",
            manifest.installed.disk_size_bytes
        ));
    }
    if disk_sha != manifest.installed.disk_sha256 {
        return Err(format!(
            "`{DISK_FILE}` sha256 is {disk_sha}, expected {} (bundle corrupt)",
            manifest.installed.disk_sha256
        ));
    }

    write_installed_record(temp.path(), &manifest, options, SystemTime::now())?;
    sync_dir(temp.path());

    // Whole-directory atomic publish. A broken same-version directory (e.g. a
    // truncated manual copy) is moved aside first and restored if the rename
    // fails; other versions are never touched.
    publish(temp.path(), &target)?;
    temp.defuse();
    sync_dir(root);

    if let Err(reason) = validate_installation(&target) {
        let _ = remove_path(&target);
        return Err(format!(
            "installation completed but failed validation, removed: {reason}"
        ));
    }

    emit(InstallPhase::Ready, 100);
    Ok(InstallReport {
        version: manifest.vm_version.clone(),
        path: target.to_string_lossy().into_owned(),
        duration_ms: duration_ms(started.elapsed()),
        disk_size_bytes: manifest.installed.disk_size_bytes,
        disk_sha256: manifest.installed.disk_sha256.clone(),
        reused: false,
        app_version: options.app_version.clone(),
    })
}

/// Root of the installed images: `$SYSEMBLE_HOME/images` (K15).
pub fn default_install_root() -> Result<PathBuf, String> {
    Ok(sysemble_runtime::home_from_env().join("images"))
}

/// Directory name for one image under `$SYSEMBLE_HOME/images/` (K15).
pub fn installed_dir_name(image_name: &str, version: &str) -> String {
    format!("{image_name}-{version}")
}

/// Discover a bundle directory.
///
/// `override_dir` comes from the IPC argument; when absent the order is
/// `SYSEMBLE_BUNDLE_DIR` → `<repo>/engine/vm/bundle/build` →
/// `<exe_dir>/../Resources/engine-vm` (packaged app). Explicit arguments and the
/// environment variable are exclusive; the filesystem candidates fall through
/// to the next one when they do not contain `bundle.json`.
pub fn discover_bundle_dir(override_dir: Option<&Path>) -> Result<PathBuf, String> {
    let env_dir = env::var_os(BUNDLE_DIR_ENV)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from);
    let exe_dir = env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf));
    let repo = crate::repo_root();
    discover_bundle_dir_with(
        override_dir,
        env_dir.as_deref(),
        Some(&repo),
        exe_dir.as_deref(),
    )
}

fn discover_bundle_dir_with(
    override_dir: Option<&Path>,
    env_dir: Option<&Path>,
    repo_root: Option<&Path>,
    exe_dir: Option<&Path>,
) -> Result<PathBuf, String> {
    if let Some(dir) = override_dir {
        return require_bundle_dir(dir)
            .map_err(|error| format!("bundle directory argument is unusable: {error}"));
    }
    if let Some(dir) = env_dir {
        return require_bundle_dir(dir)
            .map_err(|error| format!("{BUNDLE_DIR_ENV} is unusable: {error}"));
    }

    // A packaged app must prefer its own payload; a repository build is the
    // development fallback only.
    let in_app = exe_dir.is_some_and(|dir| {
        dir.ancestors()
            .any(|path| path.extension().is_some_and(|ext| ext == "app"))
    });
    let repo_candidate =
        repo_root.map(|repo| repo.join("engine").join("vm").join("bundle").join("build"));
    let app_candidate = exe_dir.map(|dir| dir.join("..").join("Resources").join("engine-vm"));
    let mut candidates = Vec::new();
    if in_app {
        if let Some(app) = &app_candidate {
            candidates.push(app.clone());
        }
        if let Some(repo) = &repo_candidate {
            candidates.push(repo.clone());
        }
    } else {
        if let Some(repo) = &repo_candidate {
            candidates.push(repo.clone());
        }
        if let Some(app) = &app_candidate {
            candidates.push(app.clone());
        }
    }
    if candidates.is_empty() {
        return Err("no bundle directory candidate is configured".to_string());
    }

    let mut tried = Vec::new();
    for candidate in candidates {
        match require_bundle_dir(&candidate) {
            Ok(found) => return Ok(found),
            Err(error) => tried.push(error),
        }
    }
    Err(format!(
        "no engine bundle found (set {BUNDLE_DIR_ENV}, build engine/vm/bundle/build, or ship Resources/engine-vm); tried: {}",
        tried.join("; ")
    ))
}

/// Validate one directory as a bundle root and return its canonical path.
pub fn require_bundle_dir(dir: &Path) -> Result<PathBuf, String> {
    if !dir.is_dir() {
        return Err(format!("`{}` is not a directory", dir.display()));
    }
    let manifest = dir.join(BUNDLE_MANIFEST_FILE);
    if !manifest.is_file() {
        return Err(format!("`{}` has no {BUNDLE_MANIFEST_FILE}", dir.display()));
    }
    fs::canonicalize(dir).map_err(|error| format!("cannot resolve `{}`: {error}", dir.display()))
}

/// Inspect `$SYSEMBLE_HOME/images/` installations without hashing the disk.
///
/// The highest valid version wins so a broken upgrade never hides a working
/// older version. Broken candidates are reported only when no version is
/// usable.
pub fn install_status(root: &Path) -> InstallStatus {
    let entries = match fs::read_dir(root) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return InstallStatus::NotInstalled
        }
        Err(error) => {
            return InstallStatus::InstalledBroken {
                reason: format!("cannot read `{}`: {error}", root.display()),
                version: None,
                path: None,
            }
        }
    };

    let mut valid: Vec<InstalledVersion> = Vec::new();
    let mut first_broken: Option<(String, PathBuf, String)> = None;
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let display_name = entry.file_name().to_string_lossy().into_owned();
        if display_name.starts_with('.') {
            continue;
        }
        match validate_installation(&path) {
            Ok(record) => valid.push(record),
            Err(reason) => {
                if first_broken.is_none() {
                    let version = fs::read_to_string(path.join(INSTALLED_FILE))
                        .ok()
                        .and_then(|text| serde_json::from_str::<InstalledRecord>(&text).ok())
                        .map(|record| record.vm_version)
                        .filter(|version| !version.is_empty())
                        .unwrap_or(display_name);
                    first_broken = Some((version, path, reason));
                }
            }
        }
    }

    valid.sort_by(|left, right| {
        version_key(&right.version)
            .cmp(&version_key(&left.version))
            .then_with(|| right.version.cmp(&left.version))
    });
    if let Some(found) = valid.into_iter().next() {
        return InstallStatus::Installed {
            version: found.version,
            path: found.path.to_string_lossy().into_owned(),
            disk_size_bytes: found.disk_size_bytes,
        };
    }

    if let Some((version, path, reason)) = first_broken {
        InstallStatus::InstalledBroken {
            reason,
            version: Some(version),
            path: Some(path.to_string_lossy().into_owned()),
        }
    } else {
        InstallStatus::NotInstalled
    }
}

/// Remove `.tmp-*` directories under `root` older than `max_age`.
///
/// Removal failures are ignored: startup cleanup is best effort and must never
/// prevent the app from opening or an installation from proceeding.
pub fn clean_stale_temp_dirs(
    root: &Path,
    now: SystemTime,
    max_age: Duration,
) -> Result<usize, String> {
    let entries = match fs::read_dir(root) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(0),
        Err(error) => return Err(format!("cannot read `{}`: {error}", root.display())),
    };

    let mut removed = 0usize;
    for entry in entries {
        let Ok(entry) = entry else { continue };
        let name = entry.file_name();
        if !name.to_string_lossy().starts_with(TEMP_PREFIX) {
            continue;
        }
        let Ok(metadata) = entry.metadata() else {
            continue;
        };
        let modified = metadata.modified().unwrap_or(UNIX_EPOCH);
        let age = now.duration_since(modified).unwrap_or(Duration::ZERO);
        if age >= max_age && remove_path(&entry.path()).is_ok() {
            removed += 1;
        }
    }
    Ok(removed)
}

/// Remove every in-flight installation directory. Safe at startup: the app is
/// single-instance, so no other process can be writing one.
pub fn clean_interrupted_temp_dirs(root: &Path) -> Result<usize, String> {
    let entries = match fs::read_dir(root) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(0),
        Err(error) => return Err(format!("cannot read `{}`: {error}", root.display())),
    };
    let mut removed = 0usize;
    for entry in entries.flatten() {
        if !entry.file_name().to_string_lossy().starts_with(TEMP_PREFIX) {
            continue;
        }
        if remove_path(&entry.path()).is_ok() {
            removed += 1;
        }
    }
    Ok(removed)
}

/// Startup hook: clean interrupted installations in the default root.
pub fn cleanup_startup() -> usize {
    let Ok(root) = default_install_root() else {
        return 0;
    };
    clean_interrupted_temp_dirs(&root).unwrap_or(0)
}

fn load_bundle_manifest(bundle_dir: &Path) -> Result<BundleManifest, String> {
    let path = bundle_dir.join(BUNDLE_MANIFEST_FILE);
    let mut manifest: BundleManifest = read_json(&path)?;
    manifest.vm_version = manifest.vm_version.trim().to_string();
    manifest.app_min_version = manifest.app_min_version.trim().to_string();
    manifest.installed.disk_sha256 = manifest.installed.disk_sha256.trim().to_ascii_lowercase();
    for spec in manifest.files.values_mut() {
        spec.sha256 = spec.sha256.trim().to_ascii_lowercase();
    }
    Ok(manifest)
}

fn validate_bundle_manifest(manifest: &BundleManifest, app_version: &str) -> Result<(), String> {
    if manifest.schema != INSTALL_SCHEMA {
        return Err(format!(
            "`{BUNDLE_MANIFEST_FILE}` has schema {}, expected {INSTALL_SCHEMA}",
            manifest.schema
        ));
    }
    validate_version_component(&manifest.vm_version)?;
    if let Some(name) = &manifest.image_name {
        if name.is_empty()
            || !name
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-'))
        {
            return Err(format!(
                "`{BUNDLE_MANIFEST_FILE}` has an invalid image_name `{name}`"
            ));
        }
    }
    validate_sha256(&manifest.installed.disk_sha256)?;
    if manifest.installed.disk_size_bytes == 0
        || !manifest.installed.disk_size_bytes.is_multiple_of(512)
    {
        return Err(format!(
            "installed.disk_size_bytes must be a positive multiple of 512, got {}",
            manifest.installed.disk_size_bytes
        ));
    }
    if manifest.app_min_version.is_empty() {
        return Err(format!(
            "`{BUNDLE_MANIFEST_FILE}` has an empty app_min_version"
        ));
    }
    let required = parse_version(app_version)
        .ok_or_else(|| format!("app version `{app_version}` is not a dotted numeric version"))?;
    let minimum = parse_version(&manifest.app_min_version).ok_or_else(|| {
        format!(
            "bundle app_min_version `{}` is not a dotted numeric version",
            manifest.app_min_version
        )
    })?;
    if !version_at_least(&required, &minimum) {
        return Err(format!(
            "bundle VM {} requires Sysemble >= {}, this build is {}",
            manifest.vm_version, manifest.app_min_version, app_version
        ));
    }

    for name in REQUIRED_BUNDLE_FILES {
        if !manifest.files.contains_key(*name) {
            return Err(format!(
                "`{BUNDLE_MANIFEST_FILE}` does not describe `{name}`"
            ));
        }
    }
    for (name, spec) in &manifest.files {
        if !is_safe_file_name(name) {
            return Err(format!(
                "`{BUNDLE_MANIFEST_FILE}` names an unsafe file `{name}`"
            ));
        }
        if spec.size_bytes == 0 {
            return Err(format!("bundle file `{name}` is listed with size 0"));
        }
        validate_sha256(&spec.sha256)
            .map_err(|error| format!("bundle file `{name}` has an invalid digest: {error}"))?;
    }
    Ok(())
}

fn validate_bundle_vm_manifest(bundle_dir: &Path, manifest: &BundleManifest) -> Result<(), String> {
    let document: VmImageDocument = read_json(&bundle_dir.join(VM_MANIFEST_FILE))?;
    if document.schema != 1 {
        return Err(format!(
            "`{VM_MANIFEST_FILE}` has schema {}, expected 1",
            document.schema
        ));
    }
    if document.name != "sysemble-vm" {
        return Err(format!(
            "`{VM_MANIFEST_FILE}` names `{}`, expected `sysemble-vm`",
            document.name
        ));
    }
    if document.version != manifest.vm_version {
        return Err(format!(
            "`{VM_MANIFEST_FILE}` version `{}` does not match bundle vm_version `{}`",
            document.version, manifest.vm_version
        ));
    }
    if document.arch != VM_ARCH {
        return Err(format!(
            "`{VM_MANIFEST_FILE}` arch `{}`, expected `{VM_ARCH}`",
            document.arch
        ));
    }
    if document.kernel.path != "vmlinuz" {
        return Err(format!(
            "`{VM_MANIFEST_FILE}` kernel.path `{}` is not `vmlinuz`",
            document.kernel.path
        ));
    }
    if document.initrd.path != "initrd.img" {
        return Err(format!(
            "`{VM_MANIFEST_FILE}` initrd.path `{}` is not `initrd.img`",
            document.initrd.path
        ));
    }
    if document.disk.path != DISK_FILE {
        return Err(format!(
            "`{VM_MANIFEST_FILE}` disk.path `{}` is not `{DISK_FILE}`",
            document.disk.path
        ));
    }
    if let Some(size) = document.disk.size_bytes {
        if size != manifest.installed.disk_size_bytes {
            return Err(format!(
                "`{VM_MANIFEST_FILE}` disk.size_bytes {size} does not match bundle installed.disk_size_bytes {}",
                manifest.installed.disk_size_bytes
            ));
        }
    }
    if let Some(sha) = &document.disk.sha256 {
        if !sha.eq_ignore_ascii_case(&manifest.installed.disk_sha256) {
            return Err(format!(
                "`{VM_MANIFEST_FILE}` disk.sha256 does not match bundle installed.disk_sha256"
            ));
        }
    }
    check_manifest_file_digest(&document.kernel, manifest, "vmlinuz", "kernel.sha256")?;
    check_manifest_file_digest(&document.initrd, manifest, "initrd.img", "initrd.sha256")?;
    Ok(())
}

fn check_manifest_file_digest(
    document_file: &VmImageFile,
    manifest: &BundleManifest,
    bundle_name: &str,
    label: &str,
) -> Result<(), String> {
    let Some(sha) = &document_file.sha256 else {
        return Ok(());
    };
    let spec = manifest
        .files
        .get(bundle_name)
        .ok_or_else(|| format!("bundle.json does not list `{bundle_name}`"))?;
    if !sha.eq_ignore_ascii_case(&spec.sha256) {
        return Err(format!(
            "`{VM_MANIFEST_FILE}` {label} does not match bundle.json's `{bundle_name}`"
        ));
    }
    Ok(())
}

/// Verify metadata and sha256 of every file listed in `bundle.json`.
fn verify_bundle_files(
    bundle_dir: &Path,
    manifest: &BundleManifest,
    emit: &mut dyn FnMut(InstallPhase, u8),
) -> Result<(), String> {
    let total: u64 = manifest.files.values().map(|spec| spec.size_bytes).sum();
    let mut done = 0u64;
    for (name, spec) in &manifest.files {
        let path = bundle_dir.join(name);
        let metadata = fs::metadata(&path)
            .map_err(|error| format!("cannot stat bundle file `{name}`: {error}"))?;
        if !metadata.is_file() {
            return Err(format!("bundle file `{name}` is not a regular file"));
        }
        if metadata.len() != spec.size_bytes {
            return Err(format!(
                "bundle file `{name}` is {} bytes, bundle.json says {}",
                metadata.len(),
                spec.size_bytes
            ));
        }
        let (size, actual) = hash_file_with(&path, &mut |bytes| {
            done = done.saturating_add(bytes);
            emit(InstallPhase::Verifying, percent(5, 35, done, total));
        })?;
        if size != spec.size_bytes {
            return Err(format!(
                "bundle file `{name}` changed while being read ({size} bytes, expected {})",
                spec.size_bytes
            ));
        }
        if actual != spec.sha256 {
            return Err(format!(
                "bundle file `{name}` sha256 is {actual}, expected {} (bundle corrupt)",
                spec.sha256
            ));
        }
    }
    Ok(())
}

fn copy_bundle_file(
    bundle_dir: &Path,
    target_dir: &Path,
    name: &str,
    spec: &FileSpec,
) -> Result<(), String> {
    let source = bundle_dir.join(name);
    let target = target_dir.join(name);
    let copied = fs::copy(&source, &target).map_err(|error| {
        format!("cannot copy `{name}` into the temporary installation: {error}")
    })?;
    if copied != spec.size_bytes {
        return Err(format!(
            "copied `{name}` is {copied} bytes, expected {}",
            spec.size_bytes
        ));
    }
    Ok(())
}

/// Stream-decompress `disk.img.zst` into a sparse `disk.img`.
///
/// Each 1 MiB block that is entirely zero becomes a `seek`, so an APFS volume
/// stores only the non-zero extents. The explicit `set_len` is required when
/// the final block is a hole: seeking past EOF alone does not extend the file.
fn decompress_disk(
    archive: &Path,
    target: &Path,
    expected_size: u64,
    on_chunk: &mut dyn FnMut(u64),
) -> Result<(), String> {
    let input = File::open(archive)
        .map_err(|error| format!("cannot open `{}`: {error}", archive.display()))?;
    let mut decoder =
        zstd::Decoder::new(BufReader::with_capacity(CHUNK_SIZE, input)).map_err(|error| {
            format!(
                "cannot start zstd decoding `{}`: {error}",
                archive.display()
            )
        })?;
    let mut output = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(target)
        .map_err(|error| format!("cannot create `{}`: {error}", target.display()))?;

    let mut block = vec![0u8; CHUNK_SIZE];
    let mut total = 0u64;
    loop {
        let read = read_block(&mut decoder, &mut block)
            .map_err(|error| format!("cannot decompress `{}`: {error}", archive.display()))?;
        if read == 0 {
            break;
        }
        total = total.saturating_add(read as u64);
        if total > expected_size {
            return Err(format!(
                "`{}` expands past the declared {} bytes",
                archive.display(),
                expected_size
            ));
        }
        let chunk = &block[..read];
        if chunk.iter().all(|byte| *byte == 0) {
            // Leave a hole; the current offset still advances so the next
            // non-zero block lands at the right logical position.
            output
                .seek(SeekFrom::Current(read as i64))
                .map_err(|error| format!("cannot seek `{}`: {error}", target.display()))?;
        } else {
            output
                .write_all(chunk)
                .map_err(|error| format!("cannot write `{}`: {error}", target.display()))?;
        }
        on_chunk(read as u64);
    }
    if total != expected_size {
        return Err(format!(
            "`{}` expands to {total} bytes, bundle.json declares {expected_size}",
            archive.display()
        ));
    }
    output
        .set_len(expected_size)
        .map_err(|error| format!("cannot size `{}`: {error}", target.display()))?;
    output
        .sync_all()
        .map_err(|error| format!("cannot fsync `{}`: {error}", target.display()))?;
    Ok(())
}

fn write_installed_record(
    dir: &Path,
    manifest: &BundleManifest,
    options: &InstallOptions,
    now: SystemTime,
) -> Result<(), String> {
    let record = InstalledRecord {
        schema: INSTALL_SCHEMA,
        image_name: manifest
            .image_name
            .clone()
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| DEFAULT_IMAGE_NAME.to_string()),
        vm_version: manifest.vm_version.clone(),
        disk_sha256: manifest.installed.disk_sha256.clone(),
        installed_at: format_rfc3339(now),
        app_version: options.app_version.clone(),
    };
    let path = dir.join(INSTALLED_FILE);
    let mut file = File::create(&path)
        .map_err(|error| format!("cannot create `{}`: {error}", path.display()))?;
    serde_json::to_writer_pretty(&mut file, &record)
        .map_err(|error| format!("cannot write `{}`: {error}", path.display()))?;
    file.write_all(b"\n")
        .map_err(|error| format!("cannot write `{}`: {error}", path.display()))?;
    file.sync_all()
        .map_err(|error| format!("cannot fsync `{}`: {error}", path.display()))?;
    Ok(())
}

/// Publish the completed temporary directory as `<root>/<version>/`.
fn publish(temp: &Path, target: &Path) -> Result<(), String> {
    if !target.exists() {
        return fs::rename(temp, target)
            .map_err(|error| format!("cannot move the installation into place: {error}"));
    }

    // Only a broken same-version directory reaches this point (valid ones are
    // reused earlier). Move it aside so the swap can be rolled back.
    let pid = process::id();
    let name = target
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("version");
    let backup = target.with_file_name(format!("{TEMP_PREFIX}old-{name}-{pid}"));
    let _ = remove_path(&backup);
    fs::rename(target, &backup).map_err(|error| {
        format!(
            "cannot move the broken installation `{}` aside: {error}",
            target.display()
        )
    })?;
    match fs::rename(temp, target) {
        Ok(()) => {
            let _ = remove_path(&backup);
            Ok(())
        }
        Err(error) => {
            let _ = fs::rename(&backup, target);
            Err(format!("cannot move the installation into place: {error}"))
        }
    }
}

/// Validate one installed image directory without hashing the disk.
fn validate_installation(dir: &Path) -> Result<InstalledVersion, String> {
    if !dir.is_dir() {
        return Err(format!("`{}` is not a directory", dir.display()));
    }
    let dir_name = dir
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| format!("`{}` has no UTF-8 directory name", dir.display()))?;
    let record: InstalledRecord = read_json(&dir.join(INSTALLED_FILE))?;
    if record.schema != INSTALL_SCHEMA {
        return Err(format!(
            "`{INSTALLED_FILE}` has schema {}, expected {INSTALL_SCHEMA}",
            record.schema
        ));
    }
    if record.image_name.is_empty() {
        return Err(format!("`{INSTALLED_FILE}` has no image_name"));
    }
    let expected_dir = installed_dir_name(&record.image_name, &record.vm_version);
    if dir_name != expected_dir {
        return Err(format!(
            "`{INSTALLED_FILE}` records image `{}` version `{}`, expected directory `{expected_dir}`, found `{dir_name}`",
            record.image_name, record.vm_version
        ));
    }
    validate_version_component(&record.vm_version)?;
    validate_sha256(&record.disk_sha256)?;
    if record.installed_at.trim().is_empty() {
        return Err(format!("`{INSTALLED_FILE}` has no installed_at timestamp"));
    }

    for name in INSTALLED_FILES {
        let path = dir.join(name);
        let metadata = fs::metadata(&path)
            .map_err(|error| format!("installed file `{name}` is missing: {error}"))?;
        if !metadata.is_file() || metadata.len() == 0 {
            return Err(format!("installed file `{name}` is missing or empty"));
        }
    }
    let disk_path = dir.join(DISK_FILE);
    let disk_size = fs::metadata(&disk_path)
        .map_err(|error| format!("cannot stat `{DISK_FILE}`: {error}"))?
        .len();
    if disk_size == 0 || !disk_size.is_multiple_of(512) {
        return Err(format!(
            "`{DISK_FILE}` is {disk_size} bytes; expected a non-empty multiple of 512"
        ));
    }

    let document: VmImageDocument = read_json(&dir.join(VM_MANIFEST_FILE))?;
    if document.schema != 1
        || document.name != record.image_name
        || document.version != record.vm_version
        || document.arch != VM_ARCH
    {
        return Err(format!(
            "`{VM_MANIFEST_FILE}` is not a matching {}/{}/{VM_ARCH} manifest",
            record.image_name, record.vm_version
        ));
    }
    if document.kernel.path != "vmlinuz" || document.initrd.path != "initrd.img" {
        return Err(format!(
            "`{VM_MANIFEST_FILE}` does not reference vmlinuz/initrd.img"
        ));
    }
    if document.disk.path != DISK_FILE {
        return Err(format!(
            "`{VM_MANIFEST_FILE}` disk.path `{}` is not `{DISK_FILE}`",
            document.disk.path
        ));
    }
    if let Some(size) = document.disk.size_bytes {
        if size != disk_size {
            return Err(format!(
                "`{DISK_FILE}` is {disk_size} bytes, manifest declares {size}"
            ));
        }
    }
    if let Some(sha) = &document.disk.sha256 {
        if !sha.eq_ignore_ascii_case(&record.disk_sha256) {
            return Err(format!(
                "`{INSTALLED_FILE}` disk_sha256 does not match `{VM_MANIFEST_FILE}`"
            ));
        }
    }
    Ok(InstalledVersion {
        image_name: record.image_name,
        version: record.vm_version,
        name: dir_name.to_string(),
        path: dir.to_path_buf(),
        disk_size_bytes: disk_size,
    })
}

fn ensure_space(root: &Path, options: &InstallOptions) -> Result<(), String> {
    if options.min_free_bytes == 0 {
        return Ok(());
    }
    let available = match options.available_space_override {
        Some(bytes) => bytes,
        None => available_space(root)?,
    };
    if available < options.min_free_bytes {
        return Err(format!(
            "not enough free space at `{}`: {} required, {} available",
            root.display(),
            human_bytes(options.min_free_bytes),
            human_bytes(available)
        ));
    }
    Ok(())
}

/// `statfs`-based free-space check. The target may not exist yet, so the
/// nearest existing ancestor is measured (same volume).
#[cfg(unix)]
fn available_space(path: &Path) -> Result<u64, String> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;

    let probe = path
        .ancestors()
        .find(|candidate| candidate.exists())
        .ok_or_else(|| format!("cannot find an existing ancestor of `{}`", path.display()))?;
    let c_path = CString::new(probe.as_os_str().as_bytes())
        .map_err(|_| format!("path `{}` contains a NUL byte", probe.display()))?;
    let mut stat: libc::statfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statfs(c_path.as_ptr(), &mut stat) } != 0 {
        return Err(format!(
            "cannot stat free space for `{}`: {}",
            probe.display(),
            io::Error::last_os_error()
        ));
    }
    let blocks = stat.f_bavail as i128;
    let block_size = stat.f_bsize as i128;
    if blocks <= 0 || block_size <= 0 {
        return Ok(0);
    }
    let bytes = (blocks as u128).saturating_mul(block_size as u128);
    Ok(bytes.min(u64::MAX as u128) as u64)
}

#[cfg(not(unix))]
fn available_space(_path: &Path) -> Result<u64, String> {
    Err("free-space checks are only implemented on Unix".to_string())
}

/// Read `path` in 1 MiB chunks, feeding the sha256 and the byte callback.
fn hash_file_with(path: &Path, on_read: &mut dyn FnMut(u64)) -> Result<(u64, String), String> {
    let file =
        File::open(path).map_err(|error| format!("cannot open `{}`: {error}", path.display()))?;
    let mut reader = BufReader::with_capacity(CHUNK_SIZE, file);
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; CHUNK_SIZE];
    let mut total = 0u64;
    loop {
        let read = reader
            .read(&mut buffer)
            .map_err(|error| format!("cannot read `{}`: {error}", path.display()))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
        total = total.saturating_add(read as u64);
        on_read(read as u64);
    }
    Ok((total, hex_encode(&hasher.finalize())))
}

fn read_block(reader: &mut impl Read, block: &mut [u8]) -> io::Result<usize> {
    let mut filled = 0usize;
    while filled < block.len() {
        match reader.read(&mut block[filled..]) {
            Ok(0) => break,
            Ok(read) => filled += read,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        }
    }
    Ok(filled)
}

fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T, String> {
    let text = fs::read_to_string(path)
        .map_err(|error| format!("cannot read `{}`: {error}", path.display()))?;
    serde_json::from_str(&text)
        .map_err(|error| format!("`{}` is not valid JSON: {error}", path.display()))
}

fn percent(base: u64, span: u64, done: u64, total: u64) -> u8 {
    if total == 0 {
        return (base + span).min(100) as u8;
    }
    let scaled = (u128::from(done.min(total)) * u128::from(span) / u128::from(total)) as u64;
    (base + scaled).min(100) as u8
}

fn duration_ms(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}

fn validate_version_component(version: &str) -> Result<(), String> {
    if version.is_empty() || version.len() > 64 {
        return Err(format!("invalid VM version `{version}`"));
    }
    if version == "." || version == ".." || version.starts_with('.') {
        return Err(format!("invalid VM version `{version}`"));
    }
    if !version
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | '_' | '+'))
    {
        return Err(format!(
            "invalid VM version `{version}`: only ASCII letters, digits, `.`, `-`, `_`, `+` are allowed"
        ));
    }
    if !version
        .chars()
        .next()
        .is_some_and(|ch| ch.is_ascii_alphanumeric())
        || !version
            .chars()
            .last()
            .is_some_and(|ch| ch.is_ascii_alphanumeric())
    {
        return Err(format!(
            "invalid VM version `{version}`: must start and end with a letter or digit"
        ));
    }
    Ok(())
}

fn is_safe_file_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('.')
        && !name.contains('/')
        && !name.contains('\\')
        && name != ".."
}

fn validate_sha256(value: &str) -> Result<(), String> {
    if value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        Ok(())
    } else {
        Err(format!(
            "`{value}` is not a 64-character hexadecimal sha256"
        ))
    }
}

fn parse_version(version: &str) -> Option<Vec<u64>> {
    if version.is_empty() {
        return None;
    }
    version
        .split('.')
        .map(|part| part.parse::<u64>().ok())
        .collect()
}

fn version_at_least(current: &[u64], minimum: &[u64]) -> bool {
    let len = current.len().max(minimum.len());
    for index in 0..len {
        let left = current.get(index).copied().unwrap_or(0);
        let right = minimum.get(index).copied().unwrap_or(0);
        if left != right {
            return left > right;
        }
    }
    true
}

fn version_key(version: &str) -> Vec<u64> {
    parse_version(version).unwrap_or_default()
}

fn format_rfc3339(time: SystemTime) -> String {
    let seconds = time
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0);
    let days = (seconds / 86_400) as i64;
    let seconds_of_day = seconds % 86_400;
    let (year, month, day) = civil_from_days(days);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        seconds_of_day / 3_600,
        (seconds_of_day % 3_600) / 60,
        seconds_of_day % 60
    )
}

/// Howard Hinnant's `civil_from_days` (days since 1970-01-01).
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let day_of_era = z - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_prime + 2) / 5 + 1;
    let month = month_prime + if month_prime < 10 { 3 } else { -9 };
    (year + i64::from(month <= 2), month as u32, day as u32)
}

fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut encoded = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        encoded.push(HEX[(byte >> 4) as usize] as char);
        encoded.push(HEX[(byte & 0x0f) as usize] as char);
    }
    encoded
}

fn human_bytes(bytes: u64) -> String {
    const MIB: u64 = 1024 * 1024;
    const GIB: u64 = 1024 * MIB;
    if bytes >= GIB {
        format!("{:.1} GiB", bytes as f64 / GIB as f64)
    } else if bytes >= MIB {
        format!("{:.1} MiB", bytes as f64 / MIB as f64)
    } else {
        format!("{bytes} bytes")
    }
}

fn remove_path(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_dir() => fs::remove_dir_all(path),
        Ok(_) => fs::remove_file(path),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

fn sync_dir(path: &Path) {
    if let Ok(dir) = File::open(path) {
        let _ = dir.sync_all();
    }
}

/// Temporary directory guard: removes the directory on every error path.
struct TempGuard {
    path: PathBuf,
    keep: bool,
}

impl TempGuard {
    fn create(root: &Path, version: &str) -> Result<Self, String> {
        let path = root.join(format!("{TEMP_PREFIX}{version}-{}", process::id()));
        // A leftover from a previous process with the same pid is not trusted.
        let _ = remove_path(&path);
        fs::create_dir(&path).map_err(|error| {
            format!(
                "cannot create temporary directory `{}`: {error}",
                path.display()
            )
        })?;
        Ok(Self { path, keep: false })
    }

    fn path(&self) -> &Path {
        &self.path
    }

    fn defuse(mut self) {
        self.keep = true;
    }
}

impl Drop for TempGuard {
    fn drop(&mut self) {
        if !self.keep {
            let _ = remove_path(&self.path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::sync::atomic::{AtomicU64, Ordering};

    use serde_json::{json, Value};

    const MIB: usize = 1024 * 1024;
    static NEXT_TEMP: AtomicU64 = AtomicU64::new(1);

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new(tag: &str) -> Self {
            let unique = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
            let path =
                env::temp_dir().join(format!("sysemble-install-{tag}-{}-{unique}", process::id()));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).expect("temporary directory should be creatable");
            Self { path }
        }

        fn path(&self) -> &Path {
            &self.path
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    struct SyntheticBundle {
        dir: PathBuf,
        disk: Vec<u8>,
        disk_sha256: String,
    }

    fn test_options() -> InstallOptions {
        InstallOptions {
            app_version: "0.0.1".to_string(),
            min_free_bytes: 0,
            available_space_override: Some(u64::MAX),
        }
    }

    fn make_disk() -> Vec<u8> {
        // Five 1 MiB blocks: zero, data, zero, data, zero. The trailing hole
        // proves that `set_len` is required for the logical size to be right.
        let mut disk = vec![0u8; 5 * MIB];
        for (index, byte) in disk.iter_mut().enumerate() {
            if (MIB..2 * MIB).contains(&index) || (3 * MIB..4 * MIB).contains(&index) {
                *byte = ((index * 31 + 7) % 251) as u8;
            }
        }
        disk
    }

    fn file_sha(path: &Path) -> String {
        hash_file_with(path, &mut |_| {})
            .expect("test file should hash")
            .1
    }

    fn write_synthetic_bundle(dir: &Path) -> SyntheticBundle {
        fs::create_dir_all(dir).expect("bundle dir");
        let disk = make_disk();
        let disk_sha256 = {
            let mut hasher = Sha256::new();
            hasher.update(&disk);
            hex_encode(&hasher.finalize())
        };

        let vmlinuz = b"fake kernel for installer tests\n";
        let initrd = b"fake initrd for installer tests\n";
        let engine_tar = b"fake OCI archive for installer tests\n";
        let disk_zst =
            zstd::stream::encode_all(&disk[..], 3).expect("synthetic disk should compress");

        fs::write(dir.join("vmlinuz"), vmlinuz).expect("vmlinuz");
        fs::write(dir.join("initrd.img"), initrd).expect("initrd");
        fs::write(dir.join(ENGINE_IMAGE_FILE), engine_tar).expect("engine tar");
        fs::write(dir.join(DISK_ARCHIVE_FILE), &disk_zst).expect("disk archive");

        let vm_manifest = json!({
            "schema": 1,
            "name": "sysemble-vm",
            "version": "0.2.0",
            "arch": VM_ARCH,
            "kernel": { "path": "vmlinuz", "sha256": sha256_bytes(vmlinuz) },
            "initrd": { "path": "initrd.img", "sha256": sha256_bytes(initrd) },
            "disk": {
                "path": "disk.img",
                "sha256": disk_sha256,
                "size_bytes": disk.len(),
            },
            "guest": { "build_mode": "minimal" },
        });
        let vm_text = serde_json::to_vec_pretty(&vm_manifest).expect("manifest encodes");
        fs::write(dir.join(VM_MANIFEST_FILE), &vm_text).expect("vm manifest");

        let files = [
            (VM_MANIFEST_FILE, vm_text.as_slice()),
            (DISK_ARCHIVE_FILE, disk_zst.as_slice()),
            ("vmlinuz", vmlinuz.as_slice()),
            ("initrd.img", initrd.as_slice()),
            (ENGINE_IMAGE_FILE, engine_tar.as_slice()),
        ];
        let mut file_map = serde_json::Map::new();
        for (name, bytes) in files {
            file_map.insert(
                name.to_string(),
                json!({
                    "sha256": sha256_bytes(bytes),
                    "size_bytes": bytes.len(),
                }),
            );
        }
        let bundle = json!({
            "schema": 1,
            "vm_version": "0.2.0",
            "app_min_version": "0.0.1",
            "installed": {
                "disk_size_bytes": disk.len(),
                "disk_sha256": disk_sha256,
            },
            "files": Value::Object(file_map),
        });
        fs::write(
            dir.join(BUNDLE_MANIFEST_FILE),
            serde_json::to_vec_pretty(&bundle).expect("bundle encodes"),
        )
        .expect("bundle manifest");

        SyntheticBundle {
            dir: dir.to_path_buf(),
            disk,
            disk_sha256,
        }
    }

    fn sha256_bytes(bytes: &[u8]) -> String {
        let mut hasher = Sha256::new();
        hasher.update(bytes);
        hex_encode(&hasher.finalize())
    }

    fn read_bundle_json(dir: &Path) -> Value {
        serde_json::from_str(
            &fs::read_to_string(dir.join(BUNDLE_MANIFEST_FILE)).expect("bundle read"),
        )
        .expect("bundle JSON")
    }

    fn write_bundle_json(dir: &Path, value: &Value) {
        fs::write(
            dir.join(BUNDLE_MANIFEST_FILE),
            serde_json::to_vec_pretty(value).expect("bundle encodes"),
        )
        .expect("bundle write");
    }

    fn installed_json(dir: &Path) -> Value {
        serde_json::from_str(&fs::read_to_string(dir.join(INSTALLED_FILE)).expect("installed read"))
            .expect("installed JSON")
    }

    fn assert_no_temp_dirs(root: &Path) {
        let leftovers: Vec<String> = fs::read_dir(root)
            .map(|entries| {
                entries
                    .filter_map(Result::ok)
                    .map(|entry| entry.file_name().to_string_lossy().into_owned())
                    .filter(|name| name.starts_with(TEMP_PREFIX))
                    .collect()
            })
            .unwrap_or_default();
        assert!(
            leftovers.is_empty(),
            "failed install must remove its temporary directories: {leftovers:?}"
        );
    }

    /// The runtime tells by this directory that an image is on its way.
    #[test]
    fn the_image_is_on_its_way_while_the_bundle_is_checked() {
        let temp = TempDir::new("on-its-way");
        let bundle = write_synthetic_bundle(&temp.path().join("bundle"));
        let root = temp.path().join("engine-vm");
        let name = installed_dir_name("sysemble-vm", "0.2.0");
        let is_on_its_way = || {
            let entries = fs::read_dir(&root).into_iter().flatten().flatten();
            let mut names = entries.map(|entry| entry.file_name());
            let begins = format!("{TEMP_PREFIX}{name}-");
            names.any(|name| name.to_string_lossy().starts_with(&begins))
        };
        let seen = RefCell::new(Vec::new());
        install_from(&bundle.dir, &root, &test_options(), &|phase, percent| {
            if phase == InstallPhase::Verifying && percent > 5 {
                seen.borrow_mut().push(is_on_its_way());
            }
        })
        .expect("synthetic bundle should install");
        let seen = seen.into_inner();
        assert!(!seen.is_empty() && seen.iter().all(|one| *one), "{seen:?}");
        assert_no_temp_dirs(&root);
    }

    #[test]
    fn installs_a_synthetic_bundle_with_a_sparse_disk() {
        let temp = TempDir::new("ok");
        let bundle = write_synthetic_bundle(&temp.path().join("bundle"));
        let root = temp.path().join("engine-vm");
        let events = RefCell::new(Vec::new());
        let report = install_from(&bundle.dir, &root, &test_options(), &|phase, percent| {
            events.borrow_mut().push((phase, percent));
        })
        .expect("synthetic bundle should install");

        assert_eq!(report.version, "0.2.0");
        assert_eq!(
            Path::new(&report.path),
            root.join(installed_dir_name("sysemble-vm", "0.2.0"))
                .as_path()
        );
        assert!(!report.reused);
        assert_eq!(report.disk_size_bytes, bundle.disk.len() as u64);
        assert_eq!(report.disk_sha256, bundle.disk_sha256);

        let installed = root.join(installed_dir_name("sysemble-vm", "0.2.0"));
        let disk = fs::read(installed.join(DISK_FILE)).expect("installed disk");
        assert_eq!(disk, bundle.disk, "expanded disk bytes must match");
        let metadata = fs::metadata(installed.join(DISK_FILE)).expect("disk metadata");
        assert_eq!(metadata.len(), bundle.disk.len() as u64);
        assert_eq!(file_sha(&installed.join(DISK_FILE)), bundle.disk_sha256);

        let record = installed_json(&installed);
        assert_eq!(record["schema"], 1);
        assert_eq!(record["image_name"], "sysemble-vm");
        assert_eq!(record["vm_version"], "0.2.0");
        assert_eq!(record["disk_sha256"], bundle.disk_sha256);
        assert_eq!(record["app_version"], "0.0.1");
        assert!(record["installed_at"]
            .as_str()
            .expect("installed_at")
            .ends_with('Z'));

        for name in INSTALLED_FILES {
            assert!(installed.join(name).is_file(), "{name} should be installed");
        }
        assert_no_temp_dirs(&root);

        // Note: allocation is deliberately not asserted here. APFS may round a
        // tiny (<8 MiB) file up to its logical size even when written through
        // seeks; the sparse behaviour that matters is exercised by the real
        // 12 GiB bundle, whose holes dwarf the allocated extents.

        let events = events.into_inner();
        assert_eq!(events.first(), Some(&(InstallPhase::Verifying, 0)));
        assert_eq!(events.last(), Some(&(InstallPhase::Ready, 100)));
        assert!(events
            .iter()
            .any(|(phase, _)| *phase == InstallPhase::Installing));
        assert!(events
            .iter()
            .any(|(phase, _)| *phase == InstallPhase::VerifyingImage));
        assert!(
            events.windows(2).all(|pair| pair[0].1 <= pair[1].1),
            "progress must be monotonic: {events:?}"
        );
    }

    #[test]
    fn repeated_install_is_idempotent() {
        let temp = TempDir::new("idempotent");
        let bundle = write_synthetic_bundle(&temp.path().join("bundle"));
        let root = temp.path().join("engine-vm");
        let options = test_options();

        let first = install_from(&bundle.dir, &root, &options, &|_, _| {}).expect("first install");
        assert!(!first.reused);
        let record_before = fs::read_to_string(
            root.join(installed_dir_name("sysemble-vm", "0.2.0"))
                .join(INSTALLED_FILE),
        )
        .expect("record");
        let second =
            install_from(&bundle.dir, &root, &options, &|_, _| {}).expect("second install");
        assert!(second.reused, "a valid installation should be reused");
        assert_eq!(second.version, first.version);
        assert_eq!(second.path, first.path);
        let record_after = fs::read_to_string(
            root.join(installed_dir_name("sysemble-vm", "0.2.0"))
                .join(INSTALLED_FILE),
        )
        .expect("record");
        assert_eq!(record_before, record_after);
        assert_eq!(
            fs::read_dir(&root).expect("root entries").count(),
            1,
            "reinstall must not duplicate the version directory"
        );
    }

    #[test]
    fn corrupt_bundle_digest_fails_without_leaving_state() {
        let temp = TempDir::new("corrupt");
        let bundle = write_synthetic_bundle(&temp.path().join("bundle"));
        let root = temp.path().join("engine-vm");
        let mut manifest = read_bundle_json(&bundle.dir);
        manifest["files"][ENGINE_IMAGE_FILE]["sha256"] =
            json!("0000000000000000000000000000000000000000000000000000000000000000");
        write_bundle_json(&bundle.dir, &manifest);

        let events = RefCell::new(Vec::new());
        let error = install_from(&bundle.dir, &root, &test_options(), &|phase, percent| {
            events.borrow_mut().push((phase, percent));
        })
        .expect_err("a corrupt digest must fail");
        assert!(error.contains("sha256"), "unexpected error: {error}");
        assert!(!root
            .join(installed_dir_name("sysemble-vm", "0.2.0"))
            .exists());
        assert_no_temp_dirs(&root);
        assert_eq!(
            events.into_inner().last(),
            Some(&(InstallPhase::Error, 0)),
            "the failure must be reported as an Error event"
        );
    }

    #[test]
    fn rejects_a_bundle_file_size_mismatch() {
        let temp = TempDir::new("size");
        let bundle = write_synthetic_bundle(&temp.path().join("bundle"));
        let root = temp.path().join("engine-vm");
        let mut manifest = read_bundle_json(&bundle.dir);
        let declared = manifest["files"]["vmlinuz"]["size_bytes"]
            .as_u64()
            .expect("vmlinuz size");
        manifest["files"]["vmlinuz"]["size_bytes"] = json!(declared + 1);
        write_bundle_json(&bundle.dir, &manifest);

        let error = install_from(&bundle.dir, &root, &test_options(), &|_, _| {})
            .expect_err("a declared size mismatch must fail");
        assert!(
            error.contains("bundle.json says"),
            "unexpected error: {error}"
        );
        assert!(!root
            .join(installed_dir_name("sysemble-vm", "0.2.0"))
            .exists());
        assert_no_temp_dirs(&root);
    }

    #[test]
    fn insufficient_space_is_rejected_before_installing() {
        let temp = TempDir::new("space");
        let bundle = write_synthetic_bundle(&temp.path().join("bundle"));
        let root = temp.path().join("engine-vm");
        let options = InstallOptions {
            app_version: "0.0.1".to_string(),
            min_free_bytes: MIN_FREE_SPACE_BYTES,
            available_space_override: Some(1024 * 1024),
        };
        let error = install_from(&bundle.dir, &root, &options, &|_, _| {})
            .expect_err("insufficient space must fail");
        assert!(error.contains("free space"), "unexpected error: {error}");
        assert!(!root.exists());
    }

    #[test]
    fn rejects_a_bundle_that_requires_a_newer_app() {
        let temp = TempDir::new("app-min");
        let bundle = write_synthetic_bundle(&temp.path().join("bundle"));
        let mut manifest = read_bundle_json(&bundle.dir);
        manifest["app_min_version"] = json!("9.0.0");
        write_bundle_json(&bundle.dir, &manifest);
        let root = temp.path().join("engine-vm");
        let error = install_from(&bundle.dir, &root, &test_options(), &|_, _| {})
            .expect_err("app_min_version must be enforced");
        assert!(
            error.contains("requires Sysemble"),
            "unexpected error: {error}"
        );
        assert!(!root
            .join(installed_dir_name("sysemble-vm", "0.2.0"))
            .exists());
    }

    #[test]
    fn rejects_a_bundle_missing_a_required_file_entry() {
        let temp = TempDir::new("missing");
        let bundle = write_synthetic_bundle(&temp.path().join("bundle"));
        let whole = read_bundle_json(&bundle.dir);
        let root = temp.path().join("engine-vm");
        for name in REQUIRED_BUNDLE_FILES {
            let mut manifest = whole.clone();
            manifest["files"]
                .as_object_mut()
                .expect("files object")
                .remove(*name);
            write_bundle_json(&bundle.dir, &manifest);
            let error = install_from(&bundle.dir, &root, &test_options(), &|_, _| {})
                .expect_err("required files must be listed");
            assert!(error.contains(name), "unexpected error: {error}");
        }
    }

    #[test]
    fn only_a_host_that_builds_in_the_machine_needs_the_engine_archive() {
        let temp = TempDir::new("no-engine");
        let bundle = write_synthetic_bundle(&temp.path().join("bundle"));
        fs::remove_file(bundle.dir.join(ENGINE_IMAGE_FILE)).expect("no archive");
        let mut manifest = read_bundle_json(&bundle.dir);
        manifest["files"]
            .as_object_mut()
            .expect("files object")
            .remove(ENGINE_IMAGE_FILE);
        write_bundle_json(&bundle.dir, &manifest);
        let root = temp.path().join("engine-vm");
        let install = || install_from(&bundle.dir, &root, &test_options(), &|_, _| {});
        if cfg!(target_arch = "x86_64") {
            let report = install().expect("whole without the archive");
            let installed = Path::new(&report.path);
            assert!(!installed.join(ENGINE_IMAGE_FILE).exists());
            assert!(installed.join(DISK_FILE).is_file());
            assert!(install().expect("whole the second time too").reused);
        } else {
            let error = install().expect_err("a Mac's bundle has the archive");
            assert!(error.contains(ENGINE_IMAGE_FILE), "{error}");
        }
    }

    #[test]
    fn expanded_disk_digest_mismatch_is_rejected_and_cleaned_up() {
        let temp = TempDir::new("image-sha");
        let bundle = write_synthetic_bundle(&temp.path().join("bundle"));
        let fake_sha = "1111111111111111111111111111111111111111111111111111111111111111";

        // Keep bundle.json and the image manifest internally consistent so the
        // failure can only be detected by hashing the expanded disk.
        let mut manifest = read_bundle_json(&bundle.dir);
        manifest["installed"]["disk_sha256"] = json!(fake_sha);
        let vm_path = bundle.dir.join(VM_MANIFEST_FILE);
        let mut vm_manifest: Value =
            serde_json::from_str(&fs::read_to_string(&vm_path).expect("vm manifest"))
                .expect("vm JSON");
        vm_manifest["disk"]["sha256"] = json!(fake_sha);
        let vm_text = serde_json::to_vec_pretty(&vm_manifest).expect("vm manifest encodes");
        fs::write(&vm_path, &vm_text).expect("vm manifest write");
        manifest["files"][VM_MANIFEST_FILE]["sha256"] = json!(sha256_bytes(&vm_text));
        manifest["files"][VM_MANIFEST_FILE]["size_bytes"] = json!(vm_text.len());
        write_bundle_json(&bundle.dir, &manifest);

        let root = temp.path().join("engine-vm");
        let events = RefCell::new(Vec::new());
        let error = install_from(&bundle.dir, &root, &test_options(), &|phase, percent| {
            events.borrow_mut().push((phase, percent));
        })
        .expect_err("expanded disk digest must be verified");
        assert!(
            error.contains(&format!("`{DISK_FILE}` sha256")),
            "unexpected error: {error}"
        );
        assert!(!root
            .join(installed_dir_name("sysemble-vm", "0.2.0"))
            .exists());
        assert_no_temp_dirs(&root);
        assert!(events
            .into_inner()
            .iter()
            .any(|(phase, _)| *phase == InstallPhase::VerifyingImage));
    }

    #[test]
    fn failed_install_does_not_touch_an_existing_version() {
        let temp = TempDir::new("old-version");
        let bundle = write_synthetic_bundle(&temp.path().join("bundle"));
        let root = temp.path().join("engine-vm");
        let first =
            install_from(&bundle.dir, &root, &test_options(), &|_, _| {}).expect("initial install");

        // Make the second bundle a different, unusable version after the first
        // version is in place. A same-version bundle would (correctly) be
        // reused before its hashes are re-read.
        let mut manifest = read_bundle_json(&bundle.dir);
        manifest["vm_version"] = json!("0.3.0");
        manifest["files"]["vmlinuz"]["sha256"] =
            json!("2222222222222222222222222222222222222222222222222222222222222222");
        write_bundle_json(&bundle.dir, &manifest);

        let error = install_from(&bundle.dir, &root, &test_options(), &|_, _| {})
            .expect_err("second install must fail");
        assert!(error.contains("vmlinuz"), "unexpected error: {error}");
        assert!(Path::new(&first.path).join(DISK_FILE).is_file());
        assert_eq!(
            file_sha(&Path::new(&first.path).join(DISK_FILE)),
            first.disk_sha256
        );
        assert_eq!(
            install_status(&root),
            InstallStatus::Installed {
                version: "0.2.0".to_string(),
                path: first.path.clone(),
                disk_size_bytes: first.disk_size_bytes,
            }
        );
        assert_no_temp_dirs(&root);
    }

    #[test]
    fn status_reports_not_installed_installed_and_broken() {
        let temp = TempDir::new("status");
        let bundle = write_synthetic_bundle(&temp.path().join("bundle"));
        let root = temp.path().join("engine-vm");
        assert_eq!(install_status(&root), InstallStatus::NotInstalled);

        let report =
            install_from(&bundle.dir, &root, &test_options(), &|_, _| {}).expect("install");
        assert_eq!(
            install_status(&root),
            InstallStatus::Installed {
                version: "0.2.0".to_string(),
                path: report.path.clone(),
                disk_size_bytes: report.disk_size_bytes,
            }
        );

        // A truncated disk is the classic interrupted-copy symptom.
        let disk = root
            .join(installed_dir_name("sysemble-vm", "0.2.0"))
            .join(DISK_FILE);
        fs::write(&disk, b"truncated").expect("truncate disk");
        match install_status(&root) {
            InstallStatus::InstalledBroken {
                reason, version, ..
            } => {
                assert_eq!(version.as_deref(), Some("0.2.0"));
                assert!(reason.contains(DISK_FILE), "unexpected reason: {reason}");
            }
            other => panic!("expected InstalledBroken, got {other:?}"),
        }

        // Reinstalling replaces the broken same-version directory.
        let replaced = install_from(&bundle.dir, &root, &test_options(), &|_, _| {})
            .expect("reinstall broken version");
        assert!(!replaced.reused);
        assert_eq!(fs::read(&disk).expect("restored disk"), bundle.disk);
        assert!(matches!(
            install_status(&root),
            InstallStatus::Installed { .. }
        ));
        assert_no_temp_dirs(&root);
    }

    #[test]
    fn startup_cleanup_removes_every_interrupted_install() {
        let temp = TempDir::new("interrupted-startup");
        let root = temp.path().join("images");
        fs::create_dir_all(root.join(".tmp-sysemble-vm-0.2.0-1")).unwrap();
        fs::create_dir_all(root.join(".tmp-sysemble-vm-0.2.0-2")).unwrap();
        fs::write(root.join(".tmp-sysemble-vm-0.2.0-1/partial"), b"x").unwrap();
        fs::create_dir_all(root.join("sysemble-vm-0.2.0")).unwrap();
        let removed = clean_interrupted_temp_dirs(&root).expect("cleanup");
        assert_eq!(removed, 2);
        assert!(!root.join(".tmp-sysemble-vm-0.2.0-1").exists());
        assert!(root.join("sysemble-vm-0.2.0").is_dir());
    }

    #[test]
    fn stale_temp_cleanup_uses_the_age_threshold() {
        let temp = TempDir::new("stale");
        let root = temp.path().join("engine-vm");
        fs::create_dir_all(root.join(".tmp-0.2.0-1")).expect("temp one");
        fs::create_dir_all(root.join(".tmp-0.2.0-2")).expect("temp two");
        fs::write(root.join("keep-me"), b"not a temp dir").expect("marker");

        let now = SystemTime::now();
        assert_eq!(
            clean_stale_temp_dirs(&root, now, Duration::from_secs(60 * 60)).expect("cleanup"),
            0,
            "fresh temporaries must survive"
        );
        assert_eq!(
            clean_stale_temp_dirs(
                &root,
                now + Duration::from_secs(2 * 60 * 60),
                STALE_TEMP_AGE
            )
            .expect("cleanup"),
            2
        );
        assert!(!root.join(".tmp-0.2.0-1").exists());
        assert!(!root.join(".tmp-0.2.0-2").exists());
        assert!(root.join("keep-me").is_file());
        assert_eq!(
            clean_stale_temp_dirs(&root.join("missing"), now, STALE_TEMP_AGE)
                .expect("missing root is fine"),
            0
        );
    }

    #[test]
    fn bundle_discovery_order_is_override_env_repo_then_app_bundle() {
        let temp = TempDir::new("discovery");
        let make = |dir: PathBuf| {
            fs::create_dir_all(&dir).expect("bundle candidate");
            fs::write(dir.join(BUNDLE_MANIFEST_FILE), b"{}").expect("bundle manifest");
            dir
        };
        let override_dir = make(temp.path().join("override"));
        let env_dir = make(temp.path().join("env"));
        let repo = temp.path().join("repo");
        let repo_bundle = make(repo.join("engine/vm/bundle/build"));
        let exe = temp.path().join("App/Contents/MacOS");
        fs::create_dir_all(&exe).expect("exe dir");
        let app_bundle = make(temp.path().join("App/Contents/Resources/engine-vm"));

        let from_override =
            discover_bundle_dir_with(Some(&override_dir), Some(&env_dir), Some(&repo), Some(&exe))
                .expect("override wins");
        assert_eq!(
            from_override,
            fs::canonicalize(&override_dir).expect("canonical override")
        );

        let from_env = discover_bundle_dir_with(None, Some(&env_dir), Some(&repo), Some(&exe))
            .expect("env wins without override");
        assert_eq!(from_env, fs::canonicalize(&env_dir).expect("canonical env"));

        let from_repo =
            discover_bundle_dir_with(None, None, Some(&repo), Some(&exe)).expect("repository");
        assert_eq!(
            from_repo,
            fs::canonicalize(&repo_bundle).expect("canonical repository")
        );

        let discovered_app =
            discover_bundle_dir_with(None, None, None, Some(&exe)).expect("app bundle");
        assert_eq!(
            discovered_app,
            fs::canonicalize(&app_bundle).expect("canonical app")
        );
    }

    #[test]
    fn wire_shapes_match_the_ui_contract() {
        let status = serde_json::to_value(InstallStatus::NotInstalled).expect("status JSON");
        assert_eq!(status["state"], "not_installed");

        let status = serde_json::to_value(InstallStatus::Installed {
            version: "0.2.0".to_string(),
            path: "/tmp/0.2.0".to_string(),
            disk_size_bytes: 5,
        })
        .expect("status JSON");
        assert_eq!(status["state"], "installed");
        assert_eq!(status["version"], "0.2.0");

        let status = serde_json::to_value(InstallStatus::InstalledBroken {
            reason: "truncated".to_string(),
            version: Some("0.2.0".to_string()),
            path: None,
        })
        .expect("status JSON");
        assert_eq!(status["state"], "installed_broken");
        assert_eq!(status["reason"], "truncated");

        let phase = serde_json::to_value(InstallPhase::VerifyingImage).expect("phase JSON");
        assert_eq!(phase, json!("verifying_image"));
        assert_eq!(
            serde_json::to_value(InstallPhase::Ready).expect("phase JSON"),
            json!("ready")
        );
        assert_eq!(InstallPhase::Error.message(), "Install failed");
    }

    #[test]
    fn version_comparison_pads_missing_components() {
        assert!(version_at_least(&[0, 0, 1], &[0, 0, 1]));
        assert!(version_at_least(&[0, 10, 0], &[0, 2, 0]));
        assert!(version_at_least(&[1], &[0, 9, 9]));
        assert!(!version_at_least(&[0, 0, 1], &[0, 0, 2]));
    }

    #[test]
    fn rfc3339_format_is_utc() {
        assert_eq!(format_rfc3339(UNIX_EPOCH), "1970-01-01T00:00:00Z");
        assert_eq!(
            format_rfc3339(UNIX_EPOCH + Duration::from_secs(1_700_000_000)),
            "2023-11-14T22:13:20Z"
        );
    }

    #[test]
    #[ignore = "requires engine/vm/bundle/build; run explicitly after the e5c bundle build"]
    fn real_bundle_install() {
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
        let bundle_dir = repo.join("engine/vm/bundle/build");
        assert!(
            bundle_dir.join(BUNDLE_MANIFEST_FILE).is_file(),
            "bundle not built at {}; run engine/vm/bundle/build-bundle.sh first",
            bundle_dir.display()
        );
        let root = PathBuf::from("/tmp").join(format!("sysemble-real-install-{}", process::id()));
        let _ = remove_path(&root);
        let started = Instant::now();
        let report = install_from(
            &bundle_dir,
            &root,
            &InstallOptions::default(),
            &|phase, percent| {
                eprintln!("install: {phase:?} {percent}%");
            },
        )
        .expect("real bundle should install");
        eprintln!(
            "real bundle installed in {:?}: version={} path={} disk={} bytes sha256={}",
            started.elapsed(),
            report.version,
            report.path,
            report.disk_size_bytes,
            report.disk_sha256
        );
        let installed = Path::new(&report.path);
        let disk = installed.join(DISK_FILE);
        assert_eq!(
            fs::metadata(&disk).expect("installed disk").len(),
            report.disk_size_bytes
        );
        assert_eq!(file_sha(&disk), report.disk_sha256);
        use std::os::unix::fs::MetadataExt;
        let allocated = fs::metadata(&disk).expect("disk metadata").blocks() * 512;
        eprintln!(
            "installed disk logical={} allocated={} ({:.1}%)",
            report.disk_size_bytes,
            allocated,
            100.0 * allocated as f64 / report.disk_size_bytes as f64
        );
        assert!(
            allocated < report.disk_size_bytes / 2,
            "the installed disk must stay sparse: {allocated} allocated of {}",
            report.disk_size_bytes
        );
        for name in INSTALLED_FILES {
            assert!(installed.join(name).is_file(), "{name} should be installed");
        }
        assert!(installed.join(INSTALLED_FILE).is_file());
    }
}
