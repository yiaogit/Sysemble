//! `probe [--json] [--image-dir <dir>]`: whether this host can run a machine,
//! and if not, what is missing.

use std::path::Path;

use crate::error::HelperError;

pub fn run(_json: bool, _image_dir: Option<&Path>) -> Result<i32, HelperError> {
    Err(HelperError::environment("probe is not written yet"))
}
