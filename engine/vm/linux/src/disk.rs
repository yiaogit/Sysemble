//! The machine's own disk: a clone of the image's, made at the first start and
//! kept from then on (design 0037 §3.5).

use std::path::Path;

use crate::error::HelperError;

/// How the disk came to be; `serve` puts it in the log.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    /// It was already there.
    Reused,
    /// It shares its blocks with the image.
    Reflinked,
    /// The file system cannot share blocks: `bytes` were copied, holes kept.
    Copied { bytes: u64 },
}

/// Make `disk` from `image` unless it exists. An interrupted attempt never
/// leaves a file under the final name.
pub fn prepare(_image: &Path, _disk: &Path) -> Result<Origin, HelperError> {
    Err(HelperError::paths("cloning the disk is not written yet"))
}
