//! First-run setup: image installation, CLI link, entry skills (K15).
//!
//! The runtime starts before the image is installed so the socket is usable
//! and the window can show progress. The installer runs on a worker thread and
//! publishes `<root>/.tmp-*` only until it atomically renames the finished
//! image into `$SYSEMBLE_HOME/images/<name>-<version>/`.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use serde::Serialize;
use sysemble_runtime::supervisor::Supervisor;

use crate::install::{self, InstallOptions, InstallPhase, InstallStatus};

use super::provision::{self, ProvisionOptions, ProvisionView};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ImageInstallStatus {
    /// A usable image is already resolved.
    Ready,
    /// The installer is running.
    Installing,
    /// The installer finished successfully in this run.
    Installed,
    /// No installer payload and no usable image.
    Unavailable,
    /// The installer failed.
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ImageInstallView {
    pub status: ImageInstallStatus,
    pub phase: String,
    pub percent: u8,
    pub version: Option<String>,
    pub path: Option<String>,
    pub error: Option<String>,
    pub reused: bool,
}

impl ImageInstallView {
    fn ready(version: Option<String>, path: Option<String>) -> Self {
        Self {
            status: ImageInstallStatus::Ready,
            phase: "ready".to_string(),
            percent: 100,
            version,
            path,
            error: None,
            reused: true,
        }
    }

    fn unavailable(error: String) -> Self {
        Self {
            status: ImageInstallStatus::Unavailable,
            phase: "idle".to_string(),
            percent: 0,
            version: None,
            path: None,
            error: Some(error),
            reused: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Default)]
pub struct SetupView {
    pub bundle: Option<String>,
    pub image: Option<ImageInstallView>,
    pub provision: ProvisionView,
}

/// Shared state updated by the installer and provisioning workers.
pub struct SetupState {
    home: PathBuf,
    bundle: Option<PathBuf>,
    app_version: String,
    min_free_bytes: u64,
    image: Mutex<Option<ImageInstallView>>,
    provision: Mutex<ProvisionView>,
}

impl SetupState {
    pub fn new(
        home: PathBuf,
        bundle: Option<PathBuf>,
        app_version: String,
        min_free_bytes: u64,
    ) -> Arc<Self> {
        Arc::new(Self {
            home,
            bundle,
            app_version,
            min_free_bytes,
            image: Mutex::new(None),
            provision: Mutex::new(ProvisionView::default()),
        })
    }

    fn trace(&self, event: &str) {
        let _ = fs::create_dir_all(self.home.join("run"));
        let Ok(mut file) = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.home.join("run/app.log"))
        else {
            return;
        };
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_millis())
            .unwrap_or(0);
        let _ = writeln!(file, "{stamp} {} {event}", std::process::id());
    }

    fn image_lock(&self) -> MutexGuard<'_, Option<ImageInstallView>> {
        self.image.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn provision_lock(&self) -> MutexGuard<'_, ProvisionView> {
        self.provision
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Publish the installer state where a smoke test (or a developer) can
    /// inspect it even when the app was launched in the background without a
    /// window: `$SYSEMBLE_HOME/run/setup.json`.
    fn publish_image(&self, view: ImageInstallView) {
        *self.image_lock() = Some(view);
        let path = self.home.join("run/setup.json");
        let _ = fs::create_dir_all(self.home.join("run"));
        if let Some(install) = self.image_lock().clone() {
            if let Ok(text) = serde_json::to_vec_pretty(&install) {
                let temporary = path.with_extension("json.tmp");
                let written =
                    fs::write(&temporary, text).and_then(|()| fs::rename(&temporary, &path));
                if written.is_err() {
                    let _ = fs::remove_file(&temporary);
                }
            }
        }
    }

    pub fn view(&self) -> SetupView {
        SetupView {
            bundle: self.bundle.as_ref().map(|path| path.display().to_string()),
            image: self.image_lock().clone(),
            provision: self.provision_lock().clone(),
        }
    }

    /// Reconcile the already-resolved image with the installer payload and
    /// start the installer when needed.
    pub fn start_image_install(
        self: &Arc<Self>,
        supervisor: &Arc<Supervisor>,
        provision: Option<ProvisionOptions>,
    ) {
        if let Some(provision) = provision {
            self.trace(&format!(
                "provision requested user_home={} cli={}",
                provision.user_home.display(),
                provision.cli_path.display()
            ));
            let state = Arc::clone(self);
            std::thread::Builder::new()
                .name("sysemble-provision".to_string())
                .spawn(move || {
                    let view = provision::run(&provision);
                    let _ = fs::write(
                        state.home.join("run/provision.json"),
                        serde_json::to_vec_pretty(&view).unwrap_or_default(),
                    );
                    state.trace(&format!(
                        "provision finished: {} skill(s)",
                        view.skills.len()
                    ));
                    *state.provision_lock() = view;
                })
                .ok();
        } else {
            self.trace("provision skipped (no app-bundle CLI/skill)");
        }

        let resolved = supervisor.resolve_image(None);
        if let Ok(image) = &resolved {
            let version = image.manifest.version.clone();
            let path = image.dir.display().to_string();
            self.publish_image(ImageInstallView::ready(Some(version), Some(path)));
            return;
        }

        let Some(bundle) = self.bundle.clone() else {
            let reason = resolved
                .err()
                .map(|error| error.message)
                .unwrap_or_else(|| "no base image".to_string());
            self.publish_image(ImageInstallView::unavailable(format!(
                "{reason}; no installer payload is available (set SYSEMBLE_BUNDLE_DIR or ship \
                 {}/engine-vm)",
                if cfg!(target_os = "macos") {
                    "Contents/Resources"
                } else {
                    "Resources"
                }
            )));
            return;
        };

        let images_root = self.home.join("images");
        self.publish_image(ImageInstallView {
            status: ImageInstallStatus::Installing,
            phase: "verifying".to_string(),
            percent: 0,
            version: None,
            path: None,
            error: None,
            reused: false,
        });
        let state = Arc::clone(self);
        let options = InstallOptions {
            app_version: self.app_version.clone(),
            min_free_bytes: self.min_free_bytes,
            available_space_override: None,
        };
        std::thread::Builder::new()
            .name("sysemble-image-install".to_string())
            .spawn(move || {
                let progress_state = Arc::clone(&state);
                let result = install::install_from(
                    &bundle,
                    &images_root,
                    &options,
                    &move |phase, percent| {
                        let mut slot = progress_state.image_lock();
                        if let Some(view) = slot.as_mut() {
                            view.status = ImageInstallStatus::Installing;
                            view.phase = phase_label(phase).to_string();
                            view.percent = percent;
                        }
                    },
                );
                match result {
                    Ok(report) => {
                        eprintln!(
                            "sysemble-desktop: image {} installed at {}",
                            report.version, report.path
                        );
                        state.publish_image(ImageInstallView {
                            status: ImageInstallStatus::Installed,
                            phase: "ready".to_string(),
                            percent: 100,
                            version: Some(report.version),
                            path: Some(report.path),
                            error: None,
                            reused: report.reused,
                        });
                    }
                    Err(error) => {
                        eprintln!("sysemble-desktop: image installation failed: {error}");
                        state.publish_image(ImageInstallView {
                            status: ImageInstallStatus::Failed,
                            phase: "error".to_string(),
                            percent: 0,
                            version: None,
                            path: None,
                            error: Some(error),
                            reused: false,
                        });
                    }
                }
            })
            .ok();
    }

    /// Wait until the installer leaves the `Installing` state (tests).
    pub fn wait_for_install(&self, timeout: Duration) -> Option<ImageInstallView> {
        let deadline = std::time::Instant::now() + timeout;
        loop {
            let view = self.image_lock().clone();
            if let Some(view) = &view {
                if view.status != ImageInstallStatus::Installing {
                    return Some(view.clone());
                }
            }
            if std::time::Instant::now() >= deadline {
                return view;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
    }

    /// Wait until provisioning has published at least one outcome (tests).
    pub fn wait_for_provision(&self, timeout: Duration) -> ProvisionView {
        let deadline = std::time::Instant::now() + timeout;
        loop {
            let view = self.provision_lock().clone();
            if view.cli_link.is_some() || !view.skills.is_empty() || view.error.is_some() {
                return view;
            }
            if std::time::Instant::now() >= deadline {
                return view;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
    }

    pub fn installed_status(&self) -> InstallStatus {
        install::install_status(&self.home.join("images"))
    }
}

fn phase_label(phase: InstallPhase) -> &'static str {
    match phase {
        InstallPhase::Verifying => "verifying",
        InstallPhase::Installing => "installing",
        InstallPhase::VerifyingImage => "verifying_image",
        InstallPhase::Ready => "ready",
        InstallPhase::Error => "error",
    }
}

/// Whether an installed image directory has the expected K15 name.
pub fn expected_image_dir(home: &Path, image_name: &str, version: &str) -> PathBuf {
    home.join("images")
        .join(install::installed_dir_name(image_name, version))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            let path =
                std::env::temp_dir().join(format!("sysemble-setup-{}-{tag}", std::process::id()));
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

    fn ready() -> ImageInstallView {
        ImageInstallView::ready(Some("1.0.0".to_string()), Some("/images/test".to_string()))
    }

    #[test]
    fn a_failed_setup_publish_leaves_no_temporary_file() {
        let home = TempDir::new("publish-image");
        let state = SetupState::new(home.0.clone(), None, "1.0.0".to_string(), 0);
        let target = home.0.join("run/setup.json");
        let temporary = target.with_extension("json.tmp");
        fs::create_dir_all(target.parent().unwrap()).unwrap();

        fs::create_dir(&temporary).unwrap();
        state.publish_image(ready());
        assert!(temporary.is_dir(), "the pre-existing blocker was removed");
        assert!(!target.exists());

        fs::remove_dir(&temporary).unwrap();
        fs::create_dir(&target).unwrap();
        state.publish_image(ready());
        assert!(target.is_dir());
        assert!(!temporary.exists(), "temporary setup file was left behind");

        fs::remove_dir(&target).unwrap();
        state.publish_image(ready());
        assert!(fs::read_to_string(&target).unwrap().contains("\"ready\""));
        assert!(!temporary.exists());
    }
}
