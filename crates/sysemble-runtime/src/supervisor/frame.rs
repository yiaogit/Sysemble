//! `env.frame` (design 0024 §4): the picture of a workspace's own display,
//! asked of its helper and cut the way `target.frame` cuts.

use std::time::{Duration, Instant};

use base64::Engine as _;
use serde_json::{json, Value};
use sysemble_api::{ApiError, ErrorCode, FrameInfo, Region};

use super::record::WorkspacePaths;
use super::Supervisor;
use crate::oplog::{now_timestamp, sha256_hex};
use crate::target::picture::Picture;
use crate::target::screen::FRAME_RESULT_MAX_BYTES;

/// The file in a workspace's state directory the helper writes a frame to.
pub(super) const FRAME_FILE: &str = "frame.png";

/// How long a workspace that has just come up is given to show a first
/// picture, and how often it is asked meanwhile.
const FIRST_PICTURE_WAIT: Duration = Duration::from_secs(2);
const FIRST_PICTURE_STEP: Duration = Duration::from_millis(100);

/// The last frame taken of a workspace: kept so that a picture that has
/// not changed is not read, written and hashed again. One for a workspace,
/// whoever asks.
#[derive(Clone)]
pub(super) struct Kept {
    /// What the helper called this state of the surface.
    seed: String,
    png: std::sync::Arc<Vec<u8>>,
    info: FrameInfo,
}

impl Kept {
    /// Whether an answer's width and height are this frame's. An answer
    /// that carries neither has nothing to compare.
    fn has_the_size_in(&self, answer: &Value) -> bool {
        let same = |name: &str, kept: u32| {
            answer
                .get(name)
                .is_none_or(|value| value.as_u64() == Some(u64::from(kept)))
        };
        same("width", self.info.width) && same("height", self.info.height)
    }
}

/// Remove what a helper that died midway may have left of a frame.
pub(super) fn clear_files(paths: &WorkspacePaths) {
    let _ = std::fs::remove_file(paths.dir.join(FRAME_FILE));
    let _ = std::fs::remove_file(paths.dir.join(format!("{FRAME_FILE}.tmp")));
}

fn invalid(message: String) -> ApiError {
    ApiError::new(ErrorCode::SysembleInvalidArgument, message)
}

impl Supervisor {
    /// `env.frame`. Who may ask is decided before this is reached (the
    /// control rules treat it like a method that acts).
    pub fn env_frame(
        &self,
        params: &sysemble_api::EnvFrameParams,
        session: &str,
    ) -> Result<sysemble_api::EnvFrameResult, ApiError> {
        let name = self.resolve(params.env.as_deref(), session)?;
        let wanted = params
            .region
            .as_deref()
            .map(Region::parse)
            .transpose()
            .map_err(invalid)?;
        let factor = params.scale.unwrap_or(1);
        if !(1..=4).contains(&factor) {
            return Err(invalid(format!(
                "scale {factor} is not a whole number from 1 to 4"
            )));
        }
        self.refuse_archived(&name)?;
        let record = self.records().get(&name).cloned().ok_or_else(|| {
            ApiError::new(ErrorCode::SysembleNotFound, format!("workspace `{name}`"))
        })?;
        if record.display.is_none() {
            return Err(invalid(format!(
                "workspace `{name}` has no display: it was started without `display`"
            ))
            .with_next("start it again with `display` to give it one"));
        }
        self.refuse_while_suspended(&name)?;
        if !record.is_active() {
            return Err(ApiError::new(
                ErrorCode::SysembleBusy,
                format!("workspace `{name}` is not running (state {})", record.state),
            )
            .with_next("start the workspace, then retry"));
        }
        let kept = self.take_frame(&name)?;
        let (width, height) = (kept.info.width, kept.info.height);
        let whole = Region {
            x: 0,
            y: 0,
            width,
            height,
        };
        let part = wanted.unwrap_or(whole);
        if !part.fits(width, height) {
            return Err(invalid(format!(
                "region {},{},{},{} is empty or reaches outside the frame, which is {width}x{height}",
                part.x, part.y, part.width, part.height
            ))
            .with_next(format!("stay inside 0,0,{width},{height}")));
        }
        let encode = |bytes: &[u8]| base64::engine::general_purpose::STANDARD.encode(bytes);
        let too_large = || {
            invalid(format!(
                "the picture asked for is too large: a region of {}x{} enlarged {factor} times",
                part.width, part.height
            ))
            .with_next("ask for a smaller region or a smaller scale")
        };
        if wanted.is_none() && params.scale.is_none() {
            if kept.png.len() > FRAME_RESULT_MAX_BYTES {
                return Err(too_large());
            }
            return Ok(sysemble_api::EnvFrameResult {
                png_base64: encode(&kept.png),
                frame: kept.info.clone(),
                region: whole,
                scale: 1,
                width,
                height,
            });
        }
        let picture = Picture::decode(&kept.png).map_err(|error| {
            ApiError::internal(format!("the helper's picture cannot be read: {error}"))
        })?;
        let cut = picture
            .crop(part.x, part.y, part.width, part.height)
            .ok_or_else(|| invalid("the region reaches outside the frame".to_string()))?;
        let result = cut.enlarge(factor).ok_or_else(too_large)?;
        let png = result.encode();
        if png.len() > FRAME_RESULT_MAX_BYTES {
            return Err(too_large());
        }
        Ok(sysemble_api::EnvFrameResult {
            png_base64: encode(&png),
            frame: kept.info.clone(),
            region: part,
            scale: factor,
            width: result.width(),
            height: result.height(),
        })
    }

    /// The frame as it is now: asked of the helper, or the kept one when
    /// the helper says nothing changed. One at a time for a workspace, from
    /// the question to the file being read and removed.
    fn take_frame(&self, name: &str) -> Result<Kept, ApiError> {
        let lock = self.frame_lock(name);
        let _one_at_a_time = lock.lock().unwrap_or_else(|p| p.into_inner());
        let paths = self.paths(name);
        let file = paths.dir.join(FRAME_FILE);
        let deadline = Instant::now() + FIRST_PICTURE_WAIT;
        loop {
            let known = self.kept_frame(name);
            let mut question = json!({ "cmd": "frame", "path": file.to_string_lossy() });
            if let Some(known) = &known {
                question["known"] = json!(known.seed);
            }
            // The helpers' lock is held only for this one question: between
            // two of them a checkpoint or a pause gets its turn.
            match self.helper_ask(name, &question) {
                Ok(answer) => {
                    let seed = answer
                        .get("seed")
                        .map(|seed| match seed {
                            Value::String(text) => text.clone(),
                            other => other.to_string(),
                        })
                        .unwrap_or_default();
                    if answer.get("unchanged").and_then(Value::as_bool) == Some(true) {
                        let Some(known) = known else {
                            // Asked without a name, it has nothing to call
                            // the same; asking again would not end.
                            return Err(ApiError::internal(format!(
                                "the helper of `{name}` says the picture has not changed, but it was not told of one"
                            )));
                        };
                        if known.has_the_size_in(&answer) {
                            return Ok(known);
                        }
                        // The screen has another size now, whatever the
                        // seed says: ask once more without naming any.
                        self.forget_frame(name);
                        continue;
                    }
                    let png = std::fs::read(&file);
                    let _ = std::fs::remove_file(&file);
                    let png = png.map_err(|error| {
                        ApiError::internal(format!(
                            "the helper wrote no picture to {}: {error}",
                            file.display()
                        ))
                    })?;
                    let (width, height) =
                        crate::target::picture::claimed_size(&png).ok_or_else(|| {
                            ApiError::internal("what the helper wrote is not a PNG picture")
                        })?;
                    let kept = Kept {
                        seed,
                        info: FrameInfo {
                            digest: sha256_hex(&png),
                            width,
                            height,
                            taken_at: now_timestamp(),
                        },
                        png: std::sync::Arc::new(png),
                    };
                    self.keep_frame(name, kept.clone());
                    return Ok(kept);
                }
                Err(said) if said.contains("no picture yet") => {
                    if Instant::now() >= deadline {
                        return Err(ApiError::new(
                            ErrorCode::SysembleBusy,
                            format!("workspace `{name}` shows no picture yet"),
                        )
                        .with_next("it has only just started; ask again in a moment"));
                    }
                    std::thread::sleep(FIRST_PICTURE_STEP);
                }
                // Stopping just now, or not started far enough to have a
                // machine: the record says "active" a little before and a
                // little after there is one to ask.
                Err(said)
                    if said.contains("the machine has stopped")
                        || said.contains("has no live helper") =>
                {
                    return Err(ApiError::new(
                        ErrorCode::SysembleBusy,
                        format!("workspace `{name}` has no machine running just now"),
                    )
                    .with_next("wait until the workspace is ready, then retry"))
                }
                Err(said) => {
                    return Err(ApiError::internal(format!(
                        "the helper of `{name}` gave no frame: {said}"
                    )))
                }
            }
        }
    }
}
