//! The screen of a machine, a workspace's (design 0024, design 0037 §6.2) or a
//! target's (§6.1): the devices QEMU gives it, a picture of it, and how the
//! control channel hands one over. There is no window yet.

use std::ffi::OsString;
use std::hash::Hasher;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{json, Map, Value};

use crate::control;
use crate::qmp::Qmp;
use crate::sys::os;

/// Width and height in pixels.
pub type Size = (u32, u32);

/// A picture as it is on the screen, as a PNG.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picture {
    pub png: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

/// The card, and a pointer that goes by positions. The keyboard is q35's own
/// PS/2 one: QEMU's USB keyboard forgets releases when nobody takes its events
/// for a while (LX15).
pub fn qemu_arguments((width, height): Size) -> [(&'static str, OsString); 3] {
    [
        (
            "-device",
            os(format!("bochs-display,xres={width},yres={height}")),
        ),
        // Room for the pointer and four sticks: with too few ports QEMU puts a
        // hub in between, and a slow one.
        ("-device", os("qemu-xhci,id=usb,p2=8,p3=8")),
        ("-device", os("usb-tablet,bus=usb.0")),
    ]
}

/// How pictures of one machine are taken.
#[derive(Debug)]
pub struct Camera {
    /// Where QEMU puts a picture before it is looked at.
    scratch: PathBuf,
    /// What QEMU itself draws until the guest has set up its display, and again
    /// while the guest restarts.
    blank: Vec<u8>,
}

impl Camera {
    /// To be called before the guest runs: what is on the screen then is no
    /// picture of its.
    pub fn new(qmp: &mut Qmp, state_dir: &Path, timeout: Duration) -> Result<Self, String> {
        let scratch = state_dir.join("screen.tmp");
        let blank = dump(qmp, &scratch, timeout)?;
        Ok(Self { scratch, blank })
    }

    /// What is on the screen; `None` as long as the guest shows nothing.
    pub fn take(&self, qmp: &mut Qmp, timeout: Duration) -> Result<Option<Picture>, String> {
        let png = dump(qmp, &self.scratch, timeout)?;
        if png == self.blank {
            return Ok(None);
        }
        let (width, height) = png_size(&png).ok_or("QEMU's picture is not a PNG")?;
        Ok(Some(Picture { png, width, height }))
    }
}

/// The screen as it is, as the bytes of a PNG.
fn dump(qmp: &mut Qmp, scratch: &Path, timeout: Duration) -> Result<Vec<u8>, String> {
    // Whatever has that name goes first: nothing is written through a link.
    let _ = std::fs::remove_file(scratch);
    let name = scratch
        .to_str()
        .ok_or("the state directory's name is not text")?;
    let taken = qmp
        .execute(
            "screendump",
            Some(json!({"filename": name, "format": "png"})),
            timeout,
        )
        .and_then(|_| {
            std::fs::read(scratch).map_err(|error| format!("cannot read the picture: {error}"))
        });
    let _ = std::fs::remove_file(scratch);
    taken
}

/// Width and height out of a PNG's first chunk.
fn png_size(png: &[u8]) -> Option<Size> {
    let number = |at: usize| Some(u32::from_be_bytes(*png.get(at..)?.first_chunk()?));
    (png.starts_with(b"\x89PNG\r\n\x1a\n") && png.get(12..16) == Some(b"IHDR"))
        .then(|| Some((number(16)?, number(20)?)))
        .flatten()
        .filter(|(width, height)| *width > 0 && *height > 0)
}

/// Why there is nothing to hand over. The words are the macOS helper's.
#[derive(Debug, PartialEq, Eq)]
pub enum NoFrame {
    BadPath,
    NoPicture,
    Other(String),
}

impl NoFrame {
    /// What a target's answer calls it; a workspace's has the words only.
    pub fn kind(&self) -> Option<&'static str> {
        match self {
            Self::BadPath => Some("invalid"),
            Self::NoPicture => Some("no_picture"),
            Self::Other(_) => None,
        }
    }

    pub fn into_words(self) -> String {
        match self {
            Self::BadPath => "the path is not a file in the state directory".into(),
            Self::NoPicture => "no picture yet".into(),
            Self::Other(why) => why,
        }
    }
}

/// `frame`: what `take` gives goes into the file `path`, unless it is the
/// picture the asker knows already. Returns what the answer has of its own.
pub fn frame(
    path: &Path,
    known: Option<&str>,
    state_dir: &Path,
    take: impl FnOnce() -> Result<Option<Picture>, String>,
) -> Result<(Size, Map<String, Value>), NoFrame> {
    if !is_directly_in(path, state_dir) {
        return Err(NoFrame::BadPath);
    }
    let picture = take().map_err(NoFrame::Other)?.ok_or(NoFrame::NoPicture)?;
    let size = (picture.width, picture.height);
    let seed = seed(&picture);
    let mut answer = Map::new();
    answer.insert("width".into(), json!(picture.width));
    answer.insert("height".into(), json!(picture.height));
    if known == Some(&seed) {
        answer.insert("unchanged".into(), json!(true));
    } else {
        crate::state::replace(path, &picture.png)
            .map_err(|error| NoFrame::Other(format!("cannot write {}: {error}", path.display())))?;
        answer.insert("bytes".into(), json!(picture.png.len()));
    }
    answer.insert("seed".into(), json!(seed));
    Ok((size, answer))
}

/// The name of a picture: the same for the same pixels, as long as this helper
/// lives.
fn seed(picture: &Picture) -> String {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    hasher.write(&picture.png);
    format!(
        "{}x{}-{}-{:016x}",
        picture.width,
        picture.height,
        picture.png.len(),
        hasher.finish()
    )
}

/// A name of its own in that directory, however the directory is spelled.
fn is_directly_in(path: &Path, directory: &Path) -> bool {
    let (Some(parent), Some(_)) = (path.parent(), path.file_name()) else {
        return false;
    };
    let same = || Some(parent.canonicalize().ok()? == directory.canonicalize().ok()?);
    path.is_absolute()
        && (parent == directory || same().unwrap_or(false))
        && !std::fs::symlink_metadata(path).is_ok_and(|found| !found.is_file())
}

/// `display` in an answer to `status`: the size that was asked for.
pub fn display((width, height): Size) -> Value {
    json!({"width": width, "height": height, "shown": false})
}

/// The window's state: there is none, and the guest's picture is this large.
pub fn window((width, height): Size) -> Value {
    json!({
        "seq": 0,
        "open": false,
        "fullscreen": false,
        "resizes": false,
        "width": width,
        "height": height,
    })
}

/// The answer to a `window` command. Closing what is not open is done, as on
/// macOS: the runtime has every window closed before it saves a workspace.
pub fn window_answer(id: Option<i64>, close: bool, size: Size) -> Value {
    let mut line = if close {
        json!({"ok": true, "cmd": "window", "ms": 0})
    } else {
        control::refusal("window", NO_WINDOW)
    };
    line["window"] = window(size);
    if let Some(id) = id {
        line["id"] = json!(id);
    }
    line
}

/// The runtime knows these words and says what they mean for the user.
const NO_WINDOW: &str = "a machine has no window on Linux";

/// `save_restore` in `status` and in the `ready` event.
pub fn save_support() -> Value {
    json!({
        "supported": false,
        "kind": "system",
        "system": "Linux",
        "error": "saving a machine's memory is not available on Linux",
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sys::tests::TempDir;

    #[test]
    fn a_pictures_size_is_in_its_first_chunk() {
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
        assert_eq!(png_size(&png), None);
        png.extend([0, 0, 5, 0, 0, 0, 3, 0x20]);
        assert_eq!(png_size(&png), Some((1280, 800)));
        png[0] = b'x';
        assert_eq!(png_size(&png), None);
    }

    fn picture(bytes: &[u8]) -> Option<Picture> {
        Some(Picture {
            png: bytes.to_vec(),
            width: 1024,
            height: 768,
        })
    }

    #[test]
    fn a_picture_the_asker_knows_is_not_written_again() {
        let directory = TempDir::new("frames");
        let path = directory.0.join("frame.png");
        let (size, first) =
            frame(&path, None, &directory.0, || Ok(picture(b"one"))).expect("a frame");
        assert_eq!(size, (1024, 768));
        assert_eq!(std::fs::read(&path).expect("the picture"), b"one");
        assert_eq!(
            (&first["bytes"], &first["width"]),
            (&json!(3), &json!(1024))
        );
        std::fs::remove_file(&path).expect("taken away");

        let seed = first["seed"].as_str().expect("a seed");
        let (_, again) =
            frame(&path, Some(seed), &directory.0, || Ok(picture(b"one"))).expect("a frame");
        assert_eq!(again["unchanged"], true);
        assert_eq!(again["seed"], seed);
        assert!(!path.exists() && again.get("bytes").is_none());

        let (_, other) =
            frame(&path, Some(seed), &directory.0, || Ok(picture(b"two"))).expect("a frame");
        assert_ne!(other["seed"], seed);
        assert_eq!(std::fs::read(&path).expect("the picture"), b"two");
    }

    #[test]
    fn nothing_is_looked_at_for_a_path_outside_the_directory() {
        let directory = TempDir::new("elsewhere");
        let never = || panic!("a picture was taken");
        std::fs::create_dir(directory.0.join("inside")).expect("a directory");
        std::os::unix::fs::symlink("/dev/null", directory.0.join("link")).expect("a link");
        for path in [
            "/tmp/frame.png".into(),
            "frame.png".into(),
            directory.0.join("inside/frame.png"),
            directory.0.join("../frame.png"),
            directory.0.join("inside"),
            directory.0.join("link"),
        ] {
            let refused = frame(&path, None, &directory.0, never);
            assert_eq!(refused, Err(NoFrame::BadPath), "{path:?}");
        }
        let path = directory.0.join("frame.png");
        let refused = frame(&path, None, &directory.0, || Ok(None));
        assert_eq!(refused, Err(NoFrame::NoPicture));
        assert!(!path.exists());
    }
}
