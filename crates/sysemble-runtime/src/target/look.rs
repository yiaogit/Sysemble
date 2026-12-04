//! Looking at a target once (design 0009 §1.3).
//!
//! Everything that reads the screen goes through [`look`]: one frame from
//! the driver, the text buffer as well when the frame has the size of a text
//! screen, the mode judged from the two (contract L6), and the frame kept on
//! the host when it is not the one seen last. Reading text off a graphical
//! frame is not part of looking — it is slow, and done only by whoever
//! wants the text.

use std::io;
use std::path::PathBuf;

use sysemble_api::DisplayMode;

use crate::target::cp437;
use crate::target::driver::{DriverError, DriverErrorKind, Frame, TargetDriver};
use crate::target::frames::FrameStore;
use crate::target::launch::Instance;
use crate::target::store::FrameMark;

/// The size of the picture of a PC's text screen: 80×25 cells of 9×16.
pub const TEXT_SCREEN: (u32, u32) = (720, 400);

/// What one look saw.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Look {
    pub frame: Frame,
    pub mode: DisplayMode,
    /// In text mode, the 25 lines of the screen.
    pub lines: Option<Vec<String>>,
    /// Where the frame is kept on the host.
    pub kept: PathBuf,
}

impl Look {
    /// What goes into the record as "the last frame".
    pub fn mark(&self) -> FrameMark {
        FrameMark {
            digest: self.frame.sha256.clone(),
            width: self.frame.width,
            height: self.frame.height,
            taken_at: self.frame.taken_at.clone(),
            mode: self.mode,
        }
    }
}

/// Why a look could not be had.
#[derive(Debug)]
pub enum LookError {
    /// The driver said so; the caller turns it into an answer.
    Driver(DriverError),
    /// The frame could not be kept on the host.
    Keep(io::Error),
}

/// The mode of a screen (contract L6): text when the frame has the size of
/// a text screen and something is written in the text buffer; graphics
/// otherwise.
pub fn mode_of(frame_size: (u32, u32), lines: Option<&[String]>) -> DisplayMode {
    if frame_size == TEXT_SCREEN && lines.is_some_and(cp437::has_content) {
        DisplayMode::Text
    } else {
        DisplayMode::Graphics
    }
}

/// Look at the target once.
///
/// The text buffer is asked for only when the frame has the size of a text
/// screen. A driver without one (another architecture) and a buffer that is
/// not one screen both mean "no text": the screen is then graphics. The two
/// driver calls are not one instant; the frame's digest and time are the
/// frame's.
///
/// `last` is the frame seen before this one. A frame with the same digest
/// that is still on the host is not kept a second time.
pub fn look(
    driver: &dyn TargetDriver,
    instance: &Instance,
    frames: &FrameStore,
    last: Option<&FrameMark>,
) -> Result<Look, LookError> {
    let frame = driver.frame(instance).map_err(LookError::Driver)?;
    let lines = if (frame.width, frame.height) == TEXT_SCREEN {
        match driver.textbuf(instance) {
            Ok(buffer) => cp437::lines(&buffer.cells),
            Err(error) if error.kind == DriverErrorKind::Unsupported => None,
            Err(error) => return Err(LookError::Driver(error)),
        }
    } else {
        None
    };
    let mode = mode_of((frame.width, frame.height), lines.as_deref());
    let already_kept = last
        .filter(|mark| mark.digest == frame.sha256)
        .and_then(|_| frames.latest())
        .filter(|kept| frame.sha256.starts_with(&kept.digest_start));
    let kept = match already_kept {
        Some(kept) => kept.path,
        None => {
            frames
                .add(&frame.sha256, &frame.png)
                .map_err(LookError::Keep)?
                .path
        }
    };
    Ok(Look {
        lines: (mode == DisplayMode::Text).then(|| lines.unwrap_or_default()),
        frame,
        mode,
        kept,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::oplog::sha256_hex;
    use crate::target::driver::{
        DownReport, SerialChunk, StatusReport, StopReason, TextBuffer, UpReport,
    };
    use crate::target::launch::LaunchSpec;
    use crate::target::picture::Picture;
    use std::sync::Mutex;

    /// A driver that only has a screen.
    struct Screen {
        frame: Mutex<Result<Frame, DriverError>>,
        textbuf: Mutex<Result<TextBuffer, DriverError>>,
        asked: Mutex<Vec<&'static str>>,
    }

    fn error(kind: DriverErrorKind) -> DriverError {
        DriverError::new(kind, "scripted")
    }

    fn png(width: u32, height: u32, shade: u8) -> Frame {
        let picture =
            Picture::from_rgb(width, height, vec![shade; (width * height * 3) as usize]).unwrap();
        let png = picture.encode();
        Frame {
            width,
            height,
            sha256: sha256_hex(&png),
            taken_at: "2026-01-01T00:00:00.000Z".to_string(),
            png,
        }
    }

    fn buffer(text: &[u8]) -> TextBuffer {
        let mut cells = Vec::new();
        for index in 0..cp437::COLUMNS * cp437::ROWS {
            cells.push(text.get(index).copied().unwrap_or(b' '));
            cells.push(0x07);
        }
        TextBuffer {
            cols: 80,
            rows: 25,
            taken_at: "2026-01-01T00:00:00.100Z".to_string(),
            cells,
        }
    }

    impl Screen {
        fn new(frame: Frame, textbuf: Result<TextBuffer, DriverError>) -> Self {
            Screen {
                frame: Mutex::new(Ok(frame)),
                textbuf: Mutex::new(textbuf),
                asked: Mutex::new(Vec::new()),
            }
        }

        fn asked(&self) -> Vec<&'static str> {
            self.asked.lock().unwrap().clone()
        }
    }

    impl TargetDriver for Screen {
        fn up(&self, _: &LaunchSpec) -> Result<UpReport, DriverError> {
            unreachable!("not looked at")
        }
        fn resume(&self, _: &Instance) -> Result<UpReport, DriverError> {
            unreachable!("not looked at")
        }
        fn down(&self, _: &Instance, _: bool, _: StopReason) -> Result<DownReport, DriverError> {
            unreachable!("not looked at")
        }
        fn status(&self, _: &Instance) -> Result<StatusReport, DriverError> {
            unreachable!("not looked at")
        }
        fn serial(&self, _: &Instance, _: u64, _: u64) -> Result<SerialChunk, DriverError> {
            unreachable!("not looked at")
        }
        fn frame(&self, _: &Instance) -> Result<Frame, DriverError> {
            self.asked.lock().unwrap().push("frame");
            self.frame.lock().unwrap().clone()
        }
        fn textbuf(&self, _: &Instance) -> Result<TextBuffer, DriverError> {
            self.asked.lock().unwrap().push("textbuf");
            self.textbuf.lock().unwrap().clone()
        }
        fn keys(&self, _: &Instance, _: &[Vec<String>]) -> Result<u32, DriverError> {
            unreachable!("not looked at")
        }
        fn serial_write(&self, _: &Instance, _: &[u8]) -> Result<u64, DriverError> {
            unreachable!("not looked at")
        }
    }

    fn store(label: &str) -> (PathBuf, FrameStore) {
        let root = std::env::temp_dir().join(format!(
            "sysemble-look-{label}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        let frames = FrameStore::new(&root.join("frames"), 50);
        (root, frames)
    }

    #[test]
    fn the_mode_is_text_only_for_a_text_sized_frame_with_something_written() {
        let written = vec!["login:".to_string()];
        let blank = vec![String::new(); 25];
        assert_eq!(mode_of((720, 400), Some(&written)), DisplayMode::Text);
        assert_eq!(mode_of((720, 400), Some(&blank)), DisplayMode::Graphics);
        assert_eq!(mode_of((720, 400), None), DisplayMode::Graphics);
        assert_eq!(mode_of((800, 600), Some(&written)), DisplayMode::Graphics);
        assert_eq!(mode_of((400, 720), Some(&written)), DisplayMode::Graphics);
    }

    #[test]
    fn a_text_screen_is_read_from_the_text_buffer() {
        let (root, frames) = store("text");
        let screen = Screen::new(png(720, 400, 0), Ok(buffer(b"host login:")));
        let seen = look(&screen, &Instance::generate(), &frames, None).expect("look");
        assert_eq!(seen.mode, DisplayMode::Text);
        let lines = seen.lines.as_ref().expect("lines");
        assert_eq!(lines.len(), 25);
        assert_eq!(lines[0], "host login:");
        assert_eq!(screen.asked(), ["frame", "textbuf"]);
        // The frame is on the host, and it is the frame.
        assert_eq!(std::fs::read(&seen.kept).unwrap(), seen.frame.png);
        assert_eq!(seen.mark().mode, DisplayMode::Text);
        assert_eq!(seen.mark().digest, seen.frame.sha256);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_frame_of_any_other_size_is_graphics_and_the_text_buffer_is_not_asked_for() {
        let (root, frames) = store("graphics");
        let screen = Screen::new(png(800, 600, 0), Ok(buffer(b"never read")));
        let seen = look(&screen, &Instance::generate(), &frames, None).expect("look");
        assert_eq!(seen.mode, DisplayMode::Graphics);
        assert_eq!(seen.lines, None);
        assert_eq!(screen.asked(), ["frame"]);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_text_sized_frame_with_nothing_in_the_buffer_is_graphics() {
        // What a machine started with UEFI answers when its console happens
        // to be 720x400: a buffer of 0xff.
        let (root, frames) = store("blank");
        let mut blank = buffer(b"");
        blank.cells = vec![0xff; cp437::BUFFER_BYTES];
        let screen = Screen::new(png(720, 400, 0), Ok(blank));
        let seen = look(&screen, &Instance::generate(), &frames, None).expect("look");
        assert_eq!(seen.mode, DisplayMode::Graphics);
        assert_eq!(seen.lines, None);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn no_text_buffer_on_this_machine_or_one_of_the_wrong_size_is_graphics() {
        let (root, frames) = store("unsupported");
        let screen = Screen::new(png(720, 400, 0), Err(error(DriverErrorKind::Unsupported)));
        let seen = look(&screen, &Instance::generate(), &frames, None).expect("look");
        assert_eq!(seen.mode, DisplayMode::Graphics);
        let mut short = buffer(b"text");
        short.cells.truncate(100);
        let screen = Screen::new(png(720, 400, 1), Ok(short));
        let seen = look(&screen, &Instance::generate(), &frames, None).expect("look");
        assert_eq!(seen.mode, DisplayMode::Graphics);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_driver_that_cannot_answer_is_the_callers_to_report() {
        let (root, frames) = store("errors");
        for kind in [
            DriverErrorKind::NotReady,
            DriverErrorKind::Busy,
            DriverErrorKind::NotRunning,
            DriverErrorKind::Timeout,
        ] {
            let screen = Screen::new(png(720, 400, 0), Ok(buffer(b"x")));
            *screen.frame.lock().unwrap() = Err(error(kind));
            match look(&screen, &Instance::generate(), &frames, None) {
                Err(LookError::Driver(got)) => assert_eq!(got.kind, kind),
                other => panic!("{other:?}"),
            }
            // The same from the text buffer — except "unsupported".
            let screen = Screen::new(png(720, 400, 0), Err(error(kind)));
            match look(&screen, &Instance::generate(), &frames, None) {
                Err(LookError::Driver(got)) => assert_eq!(got.kind, kind),
                other => panic!("{other:?}"),
            }
        }
        // Nothing was kept of looks that failed at the frame; a frame whose
        // text buffer failed is not kept either.
        assert!(frames.list().is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_same_frame_seen_again_is_kept_once_and_a_new_one_gets_the_next_number() {
        let (root, frames) = store("dedup");
        let instance = Instance::generate();
        let screen = Screen::new(png(800, 600, 0), Err(error(DriverErrorKind::Unsupported)));
        let first = look(&screen, &instance, &frames, None).expect("look");
        let again = look(&screen, &instance, &frames, Some(&first.mark())).expect("look");
        assert_eq!(again.kept, first.kept);
        assert_eq!(frames.list().len(), 1);
        // Another picture.
        *screen.frame.lock().unwrap() = Ok(png(800, 600, 9));
        let other = look(&screen, &instance, &frames, Some(&again.mark())).expect("look");
        assert_ne!(other.kept, first.kept);
        assert_eq!(
            frames
                .list()
                .iter()
                .map(|frame| frame.sequence)
                .collect::<Vec<_>>(),
            [1, 2]
        );
        // Back to the first picture: it is not the last one seen, so it is
        // kept again, as the third.
        *screen.frame.lock().unwrap() = Ok(png(800, 600, 0));
        let back = look(&screen, &instance, &frames, Some(&other.mark())).expect("look");
        assert_eq!(frames.latest().unwrap().sequence, 3);
        assert_eq!(back.frame.sha256, first.frame.sha256);
        // The record says this frame was the last, but the host no longer
        // has it (cleared): it is kept anew.
        frames.clear().unwrap();
        let anew = look(&screen, &instance, &frames, Some(&back.mark())).expect("look");
        assert_eq!(frames.latest().unwrap().sequence, 1);
        assert!(anew.kept.exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_frame_that_cannot_be_kept_is_an_error_of_its_own() {
        let (root, _) = store("keep");
        std::fs::create_dir_all(&root).unwrap();
        // The place for frames is a file.
        std::fs::write(root.join("frames"), b"in the way").unwrap();
        let frames = FrameStore::new(&root.join("frames"), 50);
        let screen = Screen::new(png(800, 600, 0), Err(error(DriverErrorKind::Unsupported)));
        assert!(matches!(
            look(&screen, &Instance::generate(), &frames, None),
            Err(LookError::Keep(_))
        ));
        let _ = std::fs::remove_dir_all(&root);
    }
}
