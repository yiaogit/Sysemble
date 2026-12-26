//! Finding and taking the images of the machines the runtime starts for work
//! of its own, the checker and the reader (MP2b contract item 5, AU contract
//! item 7): the same places for both, and the same care with what is there.

use std::fs::File;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use sysemble_api::{ApiError, ErrorCode};

use super::Supervisor;
use crate::artifacts::TakeError;
use crate::target::peer::clone;
use crate::target::peer::own_image::{self, Kind, OwnImage};

/// An image that has been taken into the artifact store and is the one its
/// manifest names.
pub(super) struct TakenOwnImage {
    pub(super) image: OwnImage,
    pub(super) file: File,
    pub(super) bytes: u64,
    pub(super) on_disk: u64,
}

impl Supervisor {
    /// The image of `kind` to use here, or every place that was looked in
    /// with why there is none. `first` is the directory the settings name.
    pub(super) fn own_image(&self, kind: &Kind, first: Option<&Path>) -> Result<OwnImage, String> {
        let named = kind.dir_name();
        let mut dirs: Vec<PathBuf> = first.into_iter().map(Path::to_path_buf).collect();
        dirs.extend(
            std::env::var_os(kind.dir_env)
                .filter(|value| !value.is_empty())
                .map(PathBuf::from),
        );
        dirs.push(self.config.home.join("images").join(&named));
        dirs.extend(
            self.config
                .app_resources
                .clone()
                .or_else(|| {
                    std::env::current_exe()
                        .ok()?
                        .parent()
                        .map(|parent| parent.join("../Resources"))
                })
                .map(|resources| resources.join("images").join(&named)),
        );
        dirs.extend(
            self.config
                .checkout()
                .map(|checkout| checkout.join(kind.build_dir)),
        );
        own_image::find(kind, &dirs, self.config.arch)
    }

    /// Take `image` into the artifact store, and see that its disk is the
    /// one its manifest names.
    pub(super) fn take_own_image(
        &self,
        kind: &Kind,
        image: OwnImage,
        keep_going: &dyn Fn() -> bool,
    ) -> Result<TakenOwnImage, ApiError> {
        let machine = kind.machine;
        let failed = |why: String| ApiError::internal(format!("the {machine}'s image {why}"));
        let disk = &image.manifest.disk;
        let store = self.artifacts();
        let taken = store
            .take(&image.dir, &disk.path, Some(kind.disk_max), keep_going)
            .map_err(|error| match error {
                TakeError::Stopped => ApiError::new(
                    ErrorCode::SysembleCancelled,
                    format!(
                        "cancelled while the {machine}'s image was being taken; there is no evidence"
                    ),
                ),
                other => failed(format!("could not be taken: {other:?}")),
            })?;
        if taken.sha256 != disk.sha256 || taken.size != disk.size_bytes {
            return Err(failed(format!(
                "in {} is not the one its manifest names: its sha256 is {}, not {}",
                image.dir.display(),
                taken.sha256,
                disk.sha256
            )));
        }
        let file = File::open(store.path_of(&taken.sha256)).map_err(|error| {
            failed(format!("cannot be opened from the artifact store: {error}"))
        })?;
        clone::check_image_file(&file, &disk.path)
            .map_err(|refusal| failed(format!("is not a disk: {}", refusal.0)))?;
        let on_disk = file
            .metadata()
            .map(|metadata| metadata.blocks().saturating_mul(512))
            .unwrap_or(0);
        Ok(TakenOwnImage {
            image,
            file,
            bytes: taken.size,
            on_disk,
        })
    }
}
