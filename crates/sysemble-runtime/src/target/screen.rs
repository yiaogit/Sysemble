//! `target.ui` and `target.frame` (design 0009 §5), and what they share with
//! everything else that reads the screen: looking once, and the answers for
//! a target that has no screen to look at.

use std::sync::Mutex;

use base64::Engine;
use sysemble_api::{
    ApiError, DisplayMode, ErrorCode, FrameInfo, Region, TargetFrameResult, TargetUiResult,
    TextSource, UiLine,
};

use crate::target::driver::DriverErrorKind;
use crate::target::frames::FrameStore;
use crate::target::look::{self, Look, LookError};
use crate::target::picture::Picture;
use crate::target::recognize::{cell_of, read_frame, Found, Recognizer};
use crate::target::service::{common, Target};
use crate::target::store::{EndedBy, TargetRecord};
use crate::target::text::{last_lines, serial_text};

/// The most lines `target.ui` gives.
pub const UI_LINES_MAX: usize = sysemble_api::UI_MAX_LINES;

/// The largest picture `target.frame` gives, as a PNG.
pub const FRAME_RESULT_MAX_BYTES: usize = 32 * 1024 * 1024;

/// How many lines of serial output go with "the target is not running".
const EXITED_SERIAL_LINES: usize = 20;

/// The text read off the frame seen last, so that one frame is read once
/// however often it is asked about. Only the last frame is remembered, and
/// only a reading that succeeded: one that failed may have failed for a
/// passing reason, and a screen that stands still would otherwise never be
/// read again.
#[derive(Default)]
pub struct LastReading(Mutex<Option<(String, Vec<Found>)>>);

/// What reading a frame gave: its lines, or why there are none.
type Reading = Result<Vec<Found>, String>;

impl LastReading {
    pub fn new() -> Self {
        Self::default()
    }

    /// The reading of the frame with this digest: the remembered one, or
    /// `read`'s — which, if it succeeded, is then remembered instead of
    /// whatever was.
    pub fn of(&self, digest: &str, read: impl FnOnce() -> Reading) -> Reading {
        let remembered = self
            .0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_ref()
            .filter(|(of, _)| of == digest)
            .map(|(_, lines)| lines.clone());
        if let Some(lines) = remembered {
            return Ok(lines);
        }
        // Not under the lock: reading takes seconds.
        let reading = read();
        if let Ok(lines) = &reading {
            *self
                .0
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner()) =
                Some((digest.to_string(), lines.clone()));
        }
        reading
    }

    /// Forget what was read (the target was started anew).
    pub fn forget(&self) {
        *self
            .0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = None;
    }
}

fn frame_info(look: &Look) -> FrameInfo {
    FrameInfo {
        digest: look.frame.sha256.clone(),
        width: look.frame.width,
        height: look.frame.height,
        taken_at: look.frame.taken_at.clone(),
    }
}

/// The lines of a look, as `target.ui` gives them, with where they came
/// from, how many were left out, and why there are none if reading failed.
pub fn ui_lines(
    look: &Look,
    recognizer: &dyn Recognizer,
    last: &LastReading,
    scratch: &std::path::Path,
) -> (TextSource, Vec<UiLine>, u32, Option<String>) {
    if let Some(rows) = &look.lines {
        let lines = rows
            .iter()
            .enumerate()
            .map(|(index, text)| UiLine {
                text: text.clone(),
                cell: None,
                id: index as u32 + 1,
            })
            .collect();
        return (TextSource::Textbuf, lines, 0, None);
    }
    match last.of(&look.frame.sha256, || {
        read_frame(recognizer, &look.kept, scratch)
    }) {
        Ok(found) => {
            let omitted = found.len().saturating_sub(UI_LINES_MAX) as u32;
            let lines = found
                .iter()
                .take(UI_LINES_MAX)
                .enumerate()
                .map(|(index, line)| UiLine {
                    text: line.text.clone(),
                    cell: Some(cell_of(line, look.frame.width, look.frame.height)),
                    id: index as u32 + 1,
                })
                .collect();
            (TextSource::Ocr, lines, omitted, None)
        }
        Err(reason) => (TextSource::Ocr, Vec::new(), 0, Some(reason)),
    }
}

impl Target<'_> {
    /// The frames kept of this target, oldest first.
    pub fn frames_stored(&self) -> Vec<crate::target::frames::StoredFrame> {
        self.frames().list()
    }

    /// Whether the target has a screen at all (its definition's `display`).
    /// `false` when there is no target.
    pub fn has_display(&self) -> bool {
        matches!(self.store.load(), Ok(Some(record)) if record.display)
    }

    pub(super) fn frames(&self) -> FrameStore {
        FrameStore::new(&self.store.dir().join("frames"), self.store.frames_kept())
    }

    fn no_display(&self) -> ApiError {
        ApiError::new(
            ErrorCode::SysembleInvalidArgument,
            format!(
                "the target of `{}` has no display: its definition says `display: false`",
                self.name
            ),
        )
        .with_next(format!(
            "read its serial port instead: sysemble target serial {}",
            self.name
        ))
    }

    /// "The target is not running", with its exit code and the end of its
    /// serial output.
    pub(super) fn exited(&self, record: &mut TargetRecord) -> ApiError {
        // Whatever it printed last; if that cannot be fetched now, what the
        // host already has.
        if self.fetch_serial(record).is_ok() {
            let _ = self.save(record);
        }
        let how = match (record.ended_by, record.exit_code) {
            (Some(EndedBy::Down), _) => "it was stopped with `target down`".to_string(),
            (Some(EndedBy::Cut), _) => "its power was cut by a check".to_string(),
            (_, Some(code)) => format!("the emulator ended with exit code {code}"),
            (Some(EndedBy::Itself), None) => "the emulator was ended by a signal".to_string(),
            _ => "how the emulator ended is not known".to_string(),
        };
        let mut message = format!("the target of `{}` is not running: {how}", self.name);
        let serial = self
            .store
            .read_serial(record.boot, 0)
            .map(|raw| serial_text(&raw))
            .unwrap_or_default();
        let tail = last_lines(&serial, EXITED_SERIAL_LINES).trim_end();
        if !tail.is_empty() {
            message.push_str(&format!(
                "\n--- the last {} line(s) of its serial output ---\n{tail}",
                tail.lines().count()
            ));
        }
        ApiError::new(ErrorCode::SysembleTargetExited, message).with_next(self.exited_next())
    }

    /// What to do about a target that is not running.
    pub(super) fn exited_next(&self) -> String {
        format!(
            "start it again on the same disk: sysemble target up {workspace}{named}; or remove it: sysemble target down {workspace}{named}",
            workspace = self.name,
            named = self.store.name_option()
        )
    }

    /// The record of a target that is running and has a display, or the
    /// answer for one that is not there, has none, or is stopped. A target
    /// without a display is refused before the driver is asked anything.
    pub(super) fn with_screen(&self) -> Result<TargetRecord, ApiError> {
        let Some(record) = self.record()? else {
            return Err(self.no_target());
        };
        if !record.display {
            return Err(self.no_display());
        }
        self.running()
    }

    /// The record of a target that is running, or the answer for one that
    /// is not there or is stopped.
    pub(super) fn running(&self) -> Result<TargetRecord, ApiError> {
        let Some((mut record, status)) = self.present()? else {
            return Err(self.no_target());
        };
        if !status.running {
            return Err(self.exited(&mut record));
        }
        Ok(record)
    }

    /// The emulator would not give a picture, and said `said`. Either the
    /// target has just stopped or gone — then that is the answer (`Err`) —
    /// or it is still running and this is a passing condition (`Ok`).
    fn still_running_without_a_picture(&self, said: &str) -> Result<String, ApiError> {
        match self.present()? {
            None => Err(self.no_target()),
            Some((mut record, status)) if !status.running => Err(self.exited(&mut record)),
            Some(_) => Ok(said.to_string()),
        }
    }

    fn no_picture(said: &str) -> ApiError {
        ApiError::new(
            ErrorCode::SysembleBusy,
            format!("the emulator did not give a picture of the screen: {said}"),
        )
        .with_next("retry in a moment")
    }

    /// Look at the screen once and note it in the record. The inner `Err`
    /// is "running, but no picture this time", with what the emulator said:
    /// a failure for whoever asked for the screen now, and nothing more
    /// than "not seen yet" for whoever is waiting.
    pub(super) fn try_look(
        &self,
        record: &mut TargetRecord,
    ) -> Result<Result<Look, String>, ApiError> {
        match look::look(
            self.driver,
            &record.instance,
            &self.frames(),
            record.last_frame.as_ref(),
        ) {
            Ok(seen) => {
                record.last_frame = Some(seen.mark());
                // A text screen is read as it is looked at: its lines are
                // tried against the boot-stage rules (design 0010 §5).
                if let Some(rows) = &seen.lines {
                    self.note_screen(record, TextSource::Textbuf, rows.iter().map(String::as_str));
                }
                self.save(record)?;
                Ok(Ok(seen))
            }
            Err(LookError::Keep(error)) => Err(ApiError::internal(format!(
                "the frame could not be kept: {error}"
            ))),
            Err(LookError::Driver(error)) => match error.kind {
                DriverErrorKind::NotFound => {
                    self.forget();
                    Err(self.no_target())
                }
                DriverErrorKind::NotRunning => Err(self.exited(record)),
                DriverErrorKind::NotReady => self
                    .still_running_without_a_picture(&error.message)
                    .map(Err),
                _ => Err(common(error)),
            },
        }
    }

    /// Look at the screen once; no picture is a failure.
    pub(super) fn look(&self, record: &mut TargetRecord) -> Result<Look, ApiError> {
        self.try_look(record)?
            .map_err(|said| Self::no_picture(&said))
    }

    /// `target.ui`: what is written on the screen. In text mode, the 25
    /// lines of the text buffer, exactly. In graphics mode, what text
    /// recognition makes of the frame — approximate, and when it fails the
    /// call still succeeds, with no lines and the reason in `note`.
    pub fn ui(
        &self,
        recognizer: &dyn Recognizer,
        last: &LastReading,
    ) -> Result<TargetUiResult, ApiError> {
        let mut record = self.with_screen()?;
        let seen = self.look(&mut record)?;
        let (source, lines, omitted_lines, note) =
            self.reading(&mut record, &seen, recognizer, last)?;
        Ok(TargetUiResult {
            mode: seen.mode,
            source,
            lines,
            omitted_lines,
            frame: frame_info(&seen),
            note,
        })
    }

    /// `target.frame`: the screen as a picture — all of it, or a region,
    /// enlarged by a whole factor. First cut, then enlarged, every pixel
    /// repeated: pixel `(i, j)` of the result is pixel `(i / scale,
    /// j / scale)` of the region.
    pub fn frame(
        &self,
        region: Option<&str>,
        scale: Option<u32>,
    ) -> Result<TargetFrameResult, ApiError> {
        let invalid = |message: String| ApiError::new(ErrorCode::SysembleInvalidArgument, message);
        let wanted = region.map(Region::parse).transpose().map_err(&invalid)?;
        let factor = scale.unwrap_or(1);
        if !(1..=4).contains(&factor) {
            return Err(invalid(format!(
                "scale {factor} is not a whole number from 1 to 4"
            )));
        }
        let mut record = self.with_screen()?;
        let seen = self.look(&mut record)?;
        let (width, height) = (seen.frame.width, seen.frame.height);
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
        if wanted.is_none() && scale.is_none() {
            // The frame as the emulator gave it, untouched.
            if seen.frame.png.len() > FRAME_RESULT_MAX_BYTES {
                return Err(invalid(format!(
                    "the frame is {} bytes as a PNG, more than the {} MiB one answer carries",
                    seen.frame.png.len(),
                    FRAME_RESULT_MAX_BYTES / (1024 * 1024)
                ))
                .with_next("ask for a region of it"));
            }
            return Ok(TargetFrameResult {
                png_base64: encode(&seen.frame.png),
                frame: frame_info(&seen),
                region: whole,
                scale: 1,
                width,
                height,
            });
        }
        let too_large = || {
            invalid(format!(
                "the picture asked for is too large: a region of {}x{} enlarged {factor} times; no side may exceed {} pixels, the whole may not exceed {} million pixels, and the PNG may not exceed {} MiB",
                part.width,
                part.height,
                crate::target::picture::MAX_RESULT_SIDE,
                crate::target::picture::MAX_RESULT_PIXELS / 1_000_000,
                FRAME_RESULT_MAX_BYTES / (1024 * 1024)
            ))
            .with_next("ask for a smaller region or a smaller scale")
        };
        // A frame that cannot be read is a frame that could not be had.
        let picture = match Picture::decode(&seen.frame.png) {
            Ok(picture) => picture,
            Err(error) => {
                let said = self.still_running_without_a_picture(&error.to_string())?;
                return Err(Self::no_picture(&said));
            }
        };
        let cut = picture
            .crop(part.x, part.y, part.width, part.height)
            .ok_or_else(|| {
                invalid(format!(
                    "region {},{},{},{} reaches outside the frame, which is {}x{}",
                    part.x,
                    part.y,
                    part.width,
                    part.height,
                    picture.width(),
                    picture.height()
                ))
            })?;
        let result = cut.enlarge(factor).ok_or_else(too_large)?;
        let png = result.encode();
        if png.len() > FRAME_RESULT_MAX_BYTES {
            return Err(too_large());
        }
        Ok(TargetFrameResult {
            png_base64: encode(&png),
            frame: frame_info(&seen),
            region: part,
            scale: factor,
            width: result.width(),
            height: result.height(),
        })
    }
}

/// The mode to report for a target with a display that has not been looked
/// at yet.
pub const MODE_BEFORE_ANY_LOOK: DisplayMode = DisplayMode::Graphics;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::oplog::sha256_hex;
    use crate::target::fake::FakeTarget;
    use crate::target::launch::in_workspace;
    use crate::target::recognize::FakeRecognizer;
    use crate::target::store::TargetStore;
    use std::path::PathBuf;
    use sysemble_api::ScreenCell;

    const WITH_DISPLAY: &str =
        "apiVersion: sysemble.dev/target/v1\nimage: out/disk.img\narch: x86_64\n";
    const WITHOUT_DISPLAY: &str =
        "apiVersion: sysemble.dev/target/v1\nimage: out/disk.img\narch: x86_64\ndisplay: false\n";

    struct Bench {
        root: PathBuf,
        driver: FakeTarget,
        recognizer: FakeRecognizer,
        last: LastReading,
    }

    impl Bench {
        fn new(tag: &str, definition: &str) -> Bench {
            let root = std::env::temp_dir().join(format!(
                "sysemble-target-screen-{tag}-{}-{:?}",
                std::process::id(),
                std::thread::current().id()
            ));
            let _ = std::fs::remove_dir_all(&root);
            let bench = Bench {
                root,
                driver: FakeTarget::new(),
                recognizer: FakeRecognizer::new(),
                last: LastReading::new(),
            };
            bench
                .target()
                .up_new(definition.as_bytes(), 4096, &in_workspace)
                .expect("up");
            bench
        }

        fn target(&self) -> Target<'_> {
            Target {
                name: "dev",
                store: TargetStore::new(&self.root.join("targets"), "dev"),
                driver: &self.driver,
            }
        }

        fn ui(&self) -> Result<TargetUiResult, ApiError> {
            self.target().ui(&self.recognizer, &self.last)
        }

        /// Show a picture in which every pixel says where it is; returns
        /// the PNG and its digest.
        fn show_numbered(&self, width: u32, height: u32) -> (Picture, String) {
            let mut rgb = Vec::new();
            for y in 0..height {
                for x in 0..width {
                    rgb.extend_from_slice(&[x as u8, y as u8, (x ^ y) as u8]);
                }
            }
            let picture = Picture::from_rgb(width, height, rgb).unwrap();
            let png = picture.encode();
            self.driver.show(width, height, &png);
            (picture, sha256_hex(&png))
        }
    }

    impl Drop for Bench {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    fn found(text: &str, x: u32, y: u32, width: u32, height: u32) -> Found {
        Found {
            text: text.to_string(),
            x,
            y,
            width,
            height,
        }
    }

    fn decode(result: &TargetFrameResult) -> Picture {
        let png = base64::engine::general_purpose::STANDARD
            .decode(&result.png_base64)
            .expect("base64");
        Picture::decode(&png).expect("a PNG")
    }

    // -- ui -------------------------------------------------------------------

    #[test]
    fn a_text_screen_is_given_line_by_line_from_the_text_buffer() {
        let bench = Bench::new("ui-text", WITH_DISPLAY);
        let (_, digest) = bench.show_numbered(720, 400);
        bench
            .driver
            .show_text(&["Debian GNU/Linux 12 host tty1", "", "host login:"]);
        let ui = bench.ui().expect("ui");
        assert_eq!(ui.mode, DisplayMode::Text);
        assert_eq!(ui.source, TextSource::Textbuf);
        assert_eq!(ui.lines.len(), 25);
        assert_eq!(ui.lines[0].text, "Debian GNU/Linux 12 host tty1");
        assert_eq!(ui.lines[1].text, "");
        assert_eq!(ui.lines[2].text, "host login:");
        assert_eq!((ui.lines[0].id, ui.lines[24].id), (1, 25));
        assert!(ui.lines.iter().all(|line| line.cell.is_none()));
        assert_eq!((ui.omitted_lines, ui.note.as_deref()), (0, None));
        assert_eq!(
            (ui.frame.digest.as_str(), ui.frame.width, ui.frame.height),
            (digest.as_str(), 720, 400)
        );
        // Text recognition was not asked.
        assert!(bench.recognizer.asked().is_empty());
        // The record knows the mode now.
        assert_eq!(
            bench.target().status().expect("status").display_mode,
            DisplayMode::Text
        );
    }

    #[test]
    fn a_graphical_screen_is_read_by_recognition_in_order_with_cells_and_numbers() {
        let bench = Bench::new("ui-graphics", WITH_DISPLAY);
        let (_, digest) = bench.show_numbered(300, 300);
        bench.recognizer.answer(
            &digest,
            Ok(vec![
                found("Rescue mode", 100, 160, 100, 20),
                found("Install", 100, 130, 80, 20),
                found("Boot menu", 100, 10, 100, 20),
            ]),
        );
        let ui = bench.ui().expect("ui");
        assert_eq!(ui.mode, DisplayMode::Graphics);
        assert_eq!(ui.source, TextSource::Ocr);
        let got: Vec<(&str, Option<ScreenCell>, u32)> = ui
            .lines
            .iter()
            .map(|line| (line.text.as_str(), line.cell, line.id))
            .collect();
        assert_eq!(
            got,
            [
                ("Boot menu", Some(ScreenCell::TopCenter), 1),
                ("Install", Some(ScreenCell::MiddleCenter), 2),
                ("Rescue mode", Some(ScreenCell::MiddleCenter), 3),
            ]
        );
        assert_eq!(ui.note, None);
        // The same frame again: not read a second time.
        let again = bench.ui().expect("ui");
        assert_eq!(again.lines, ui.lines);
        assert_eq!(bench.recognizer.asked(), std::slice::from_ref(&digest));
        // Another frame: read anew, and the numbers start again.
        let (_, other) = bench.show_numbered(300, 299);
        bench.recognizer.answer(
            &other,
            Ok(vec![found("a", 0, 0, 9, 9), found("b", 0, 50, 9, 9)]),
        );
        let ui = bench.ui().expect("ui");
        assert_eq!(ui.lines.len(), 2);
        assert_eq!(ui.lines[0].id, 1);
        assert_eq!(bench.recognizer.asked(), [digest, other]);
    }

    #[test]
    fn more_lines_than_fit_are_counted_and_left_out() {
        let bench = Bench::new("ui-many", WITH_DISPLAY);
        let (_, digest) = bench.show_numbered(200, 200);
        let many: Vec<Found> = (0..75)
            .map(|n| found(&format!("line {n}"), 0, n * 2, 10, 2))
            .collect();
        bench.recognizer.answer(&digest, Ok(many));
        let ui = bench.ui().expect("ui");
        assert_eq!(ui.lines.len(), UI_LINES_MAX);
        assert_eq!(ui.omitted_lines, 15);
        assert_eq!(ui.lines[59].text, "line 59");
        assert_eq!(ui.lines[59].id, 60);
    }

    #[test]
    fn recognition_that_fails_is_a_note_and_not_a_failure() {
        let bench = Bench::new("ui-failed", WITH_DISPLAY);
        let (_, digest) = bench.show_numbered(200, 200);
        bench.recognizer.answer(
            &digest,
            Err("this host has no text recognition".to_string()),
        );
        let ui = bench.ui().expect("still an answer");
        assert_eq!(ui.source, TextSource::Ocr);
        assert!(ui.lines.is_empty());
        assert_eq!(
            ui.note.as_deref(),
            Some("this host has no text recognition")
        );
        assert_eq!(ui.frame.digest, digest);
    }

    // -- frame ----------------------------------------------------------------

    #[test]
    fn the_whole_frame_untouched_when_nothing_else_is_asked() {
        let bench = Bench::new("frame-whole", WITH_DISPLAY);
        let (picture, digest) = bench.show_numbered(40, 30);
        let frame = bench.target().frame(None, None).expect("frame");
        // Byte for byte what the emulator gave.
        let png = base64::engine::general_purpose::STANDARD
            .decode(&frame.png_base64)
            .unwrap();
        assert_eq!(sha256_hex(&png), digest);
        assert_eq!(frame.frame.digest, digest);
        assert_eq!((frame.width, frame.height, frame.scale), (40, 30, 1));
        assert_eq!(
            frame.region,
            Region {
                x: 0,
                y: 0,
                width: 40,
                height: 30
            }
        );
        assert_eq!(decode(&frame), picture);
    }

    #[test]
    fn a_region_enlarged_is_cut_first_and_every_pixel_is_the_one_the_rule_names() {
        // Acceptance item 13, on the answer of the method itself.
        let bench = Bench::new("frame-region", WITH_DISPLAY);
        let (picture, digest) = bench.show_numbered(40, 30);
        for factor in 1..=4_u32 {
            let frame = bench
                .target()
                .frame(Some("7,5,11,9"), Some(factor))
                .expect("frame");
            assert_eq!(frame.frame.digest, digest);
            assert_eq!(
                (frame.width, frame.height, frame.scale),
                (11 * factor, 9 * factor, factor)
            );
            assert_eq!(
                frame.region,
                Region {
                    x: 7,
                    y: 5,
                    width: 11,
                    height: 9
                }
            );
            let result = decode(&frame);
            assert_eq!(
                (result.width(), result.height()),
                (frame.width, frame.height)
            );
            for j in 0..result.height() {
                for i in 0..result.width() {
                    assert_eq!(
                        result.pixel(i, j),
                        picture.pixel(7 + i / factor, 5 + j / factor),
                        "factor {factor}, pixel ({i}, {j})"
                    );
                }
            }
        }
        // Only a scale: the whole frame, enlarged.
        let frame = bench.target().frame(None, Some(2)).expect("frame");
        assert_eq!((frame.width, frame.height), (80, 60));
        assert_eq!(frame.region.width, 40);
        // Only a region: at scale 1.
        let frame = bench.target().frame(Some("0,0,1,1"), None).expect("frame");
        assert_eq!((frame.width, frame.height, frame.scale), (1, 1, 1));
        // What is kept on the host is always the whole frame, once.
        assert_eq!(bench.target().frames().list().len(), 1);
    }

    #[test]
    fn a_region_or_scale_that_cannot_be_is_refused_with_the_size_of_the_frame() {
        let bench = Bench::new("frame-invalid", WITH_DISPLAY);
        bench.show_numbered(40, 30);
        for region in [
            "0,0,41,30",
            "0,0,40,31",
            "40,0,1,1",
            "0,30,1,1",
            "0,0,0,5",
            "0,0,5,0",
            "39,29,2,2",
            "4294967295,0,2,1",
        ] {
            let error = bench.target().frame(Some(region), None).unwrap_err();
            assert_eq!(error.code, ErrorCode::SysembleInvalidArgument, "{region}");
            assert!(error.message.contains("40x30"), "{}", error.message);
        }
        for region in ["1,2,3", "a,b,c,d", "-1,0,1,1", "1,1,1,99999999999", ""] {
            let error = bench.target().frame(Some(region), None).unwrap_err();
            assert_eq!(error.code, ErrorCode::SysembleInvalidArgument, "{region}");
        }
        for scale in [0, 5, 100] {
            let error = bench.target().frame(None, Some(scale)).unwrap_err();
            assert_eq!(error.code, ErrorCode::SysembleInvalidArgument, "{scale}");
        }
    }

    #[test]
    fn a_result_too_large_is_refused_and_names_the_way_out() {
        let bench = Bench::new("frame-large", WITH_DISPLAY);
        // 2049 pixels wide: four times over is one past the limit.
        let wide = Picture::from_rgb(2049, 2, vec![0; 2049 * 2 * 3]).unwrap();
        bench.driver.show(2049, 2, &wide.encode());
        let error = bench.target().frame(None, Some(4)).unwrap_err();
        assert_eq!(error.code, ErrorCode::SysembleInvalidArgument);
        assert!(error.message.contains("too large"), "{}", error.message);
        assert!(error.next.as_deref().unwrap_or("").contains("smaller"));
        // Three times is fine, and so is four times a part of it.
        assert_eq!(
            bench.target().frame(None, Some(3)).expect("frame").width,
            6147
        );
        assert_eq!(
            bench
                .target()
                .frame(Some("0,0,2048,2"), Some(4))
                .expect("frame")
                .width,
            8192
        );
    }

    #[test]
    fn a_frame_that_is_not_a_picture_is_not_a_crash() {
        let bench = Bench::new("frame-junk", WITH_DISPLAY);
        bench.driver.show(40, 30, b"not a png at all");
        // Untouched, it is handed on as it came …
        assert!(bench.target().frame(None, None).is_ok());
        // … but it cannot be cut: a picture could not be had.
        let error = bench.target().frame(Some("0,0,1,1"), None).unwrap_err();
        assert_eq!(error.code, ErrorCode::SysembleBusy, "{}", error.message);
    }

    // -- what both answer when there is no screen to look at --------------------

    #[test]
    fn no_target_no_display_stopped_and_gone_each_have_their_answer() {
        // No target at all.
        let bench = Bench::new("none", WITH_DISPLAY);
        bench.target().down(false).expect("down");
        assert_eq!(bench.ui().unwrap_err().code, ErrorCode::SysembleNotFound);
        assert_eq!(
            bench.target().frame(None, None).unwrap_err().code,
            ErrorCode::SysembleNotFound
        );

        // No display: refused before the driver is asked anything.
        let bench = Bench::new("no-display", WITHOUT_DISPLAY);
        let before = bench.driver.calls().len();
        let error = bench.ui().unwrap_err();
        assert_eq!(error.code, ErrorCode::SysembleInvalidArgument);
        assert!(
            error.message.contains("display: false"),
            "{}",
            error.message
        );
        assert!(error
            .next
            .as_deref()
            .unwrap_or("")
            .contains("target serial dev"));
        assert_eq!(
            bench.target().frame(None, None).unwrap_err().code,
            ErrorCode::SysembleInvalidArgument
        );
        assert_eq!(bench.driver.calls().len(), before, "the driver was asked");

        // Stopped: with the exit code and the end of the serial output.
        let bench = Bench::new("stopped", WITH_DISPLAY);
        bench.show_numbered(40, 30);
        let mut printed = String::new();
        for n in 1..=30 {
            printed.push_str(&format!("line {n}\r\n"));
        }
        bench.driver.print_serial(printed.as_bytes());
        bench.driver.exit_by_itself(3);
        for error in [
            bench.ui().unwrap_err(),
            bench.target().frame(None, None).unwrap_err(),
        ] {
            assert_eq!(error.code, ErrorCode::SysembleTargetExited);
            assert!(error.message.contains("exit code 3"), "{}", error.message);
            assert!(error.message.contains("line 30"), "{}", error.message);
            assert!(error.message.contains("line 11"), "{}", error.message);
            assert!(!error.message.contains("line 10\n"), "{}", error.message);
            assert!(error
                .next
                .as_deref()
                .unwrap_or("")
                .contains("target up dev"));
        }

        // Stopped, nobody knows how.
        let bench = Bench::new("lost", WITH_DISPLAY);
        bench.driver.lose_the_emulator();
        let error = bench.ui().unwrap_err();
        assert_eq!(error.code, ErrorCode::SysembleTargetExited);
        assert!(error.message.contains("not known"), "{}", error.message);

        // Gone from under the host: forgotten.
        let bench = Bench::new("vanished", WITH_DISPLAY);
        bench.driver.vanish();
        assert_eq!(bench.ui().unwrap_err().code, ErrorCode::SysembleNotFound);
        assert!(bench.target().store.load().unwrap().is_none());
    }

    #[test]
    fn an_emulator_that_gives_no_picture_is_busy_while_running_and_exited_when_not() {
        // Nothing drawn yet: the stand-in answers "not ready".
        let bench = Bench::new("no-picture", WITH_DISPLAY);
        for error in [
            bench.ui().unwrap_err(),
            bench.target().frame(None, None).unwrap_err(),
        ] {
            assert_eq!(error.code, ErrorCode::SysembleBusy, "{}", error.message);
            assert!(error.message.contains("did not give a picture"));
            assert_eq!(error.next.as_deref(), Some("retry in a moment"));
        }
        // A driver that is busy is busy.
        bench.driver.set_busy(true);
        assert_eq!(bench.ui().unwrap_err().code, ErrorCode::SysembleBusy);
    }

    #[test]
    fn started_again_the_frames_of_the_boot_before_are_gone_and_numbers_start_at_one() {
        let bench = Bench::new("restart", WITH_DISPLAY);
        bench.show_numbered(40, 30);
        bench.target().frame(None, None).expect("frame");
        bench.show_numbered(40, 31);
        bench.target().frame(None, None).expect("frame");
        let kept: Vec<u64> = bench
            .target()
            .frames()
            .list()
            .iter()
            .map(|frame| frame.sequence)
            .collect();
        assert_eq!(kept, [1, 2]);
        bench.target().down(true).expect("stop and keep");
        bench.target().up_again().expect("start again");
        assert!(bench.target().frames().list().is_empty());
        assert_eq!(bench.target().status().expect("status").last_frame_at, None);
        bench.show_numbered(40, 30);
        bench.target().frame(None, None).expect("frame");
        assert_eq!(bench.target().frames().latest().expect("kept").sequence, 1);
    }

    /// A driver whose target stops, or goes, just when its screen is asked
    /// for: after the question "is it running" was answered with yes.
    struct EndsAtTheFrame<'a> {
        inner: &'a FakeTarget,
        vanish: bool,
    }

    impl crate::target::TargetDriver for EndsAtTheFrame<'_> {
        fn up(
            &self,
            launch: &crate::target::launch::LaunchSpec,
        ) -> Result<crate::target::driver::UpReport, crate::target::DriverError> {
            self.inner.up(launch)
        }
        fn resume(
            &self,
            instance: &crate::target::launch::Instance,
        ) -> Result<crate::target::driver::UpReport, crate::target::DriverError> {
            self.inner.resume(instance)
        }
        fn down(
            &self,
            instance: &crate::target::launch::Instance,
            keep: bool,
            reason: crate::target::driver::StopReason,
        ) -> Result<crate::target::driver::DownReport, crate::target::DriverError> {
            self.inner.down(instance, keep, reason)
        }
        fn status(
            &self,
            instance: &crate::target::launch::Instance,
        ) -> Result<crate::target::driver::StatusReport, crate::target::DriverError> {
            self.inner.status(instance)
        }
        fn serial(
            &self,
            instance: &crate::target::launch::Instance,
            since: u64,
            max_bytes: u64,
        ) -> Result<crate::target::driver::SerialChunk, crate::target::DriverError> {
            self.inner.serial(instance, since, max_bytes)
        }
        fn frame(
            &self,
            instance: &crate::target::launch::Instance,
        ) -> Result<crate::target::driver::Frame, crate::target::DriverError> {
            if self.vanish {
                self.inner.vanish();
            } else {
                self.inner.exit_by_itself(9);
            }
            self.inner.frame(instance)
        }
        fn textbuf(
            &self,
            instance: &crate::target::launch::Instance,
        ) -> Result<crate::target::driver::TextBuffer, crate::target::DriverError> {
            self.inner.textbuf(instance)
        }
        fn keys(
            &self,
            instance: &crate::target::launch::Instance,
            keys: &[Vec<String>],
        ) -> Result<u32, crate::target::DriverError> {
            self.inner.keys(instance, keys)
        }
        fn serial_write(
            &self,
            instance: &crate::target::launch::Instance,
            bytes: &[u8],
        ) -> Result<u64, crate::target::DriverError> {
            self.inner.serial_write(instance, bytes)
        }
    }

    #[test]
    fn status_never_says_running_of_a_target_that_ended_while_it_looked() {
        // Stopped between "is it running" and "show me the screen".
        let bench = Bench::new("status-stops", WITH_DISPLAY);
        bench.show_numbered(40, 30);
        let stops = EndsAtTheFrame {
            inner: &bench.driver,
            vanish: false,
        };
        let target = Target {
            name: "dev",
            store: TargetStore::new(&bench.root.join("targets"), "dev"),
            driver: &stops,
        };
        let status = target.status().expect("status");
        assert_eq!(status.state, sysemble_api::TargetState::Stopped);
        assert_eq!(status.exit_code, Some(9));
        // And the record agrees with the answer.
        assert_eq!(
            bench.target().status().expect("status").state,
            sysemble_api::TargetState::Stopped
        );

        // Gone altogether in that moment: "no target", at once and again.
        let bench = Bench::new("status-vanishes", WITH_DISPLAY);
        bench.show_numbered(40, 30);
        let goes = EndsAtTheFrame {
            inner: &bench.driver,
            vanish: true,
        };
        let target = Target {
            name: "dev",
            store: TargetStore::new(&bench.root.join("targets"), "dev"),
            driver: &goes,
        };
        assert_eq!(
            target.status().unwrap_err().code,
            ErrorCode::SysembleNotFound
        );
        assert_eq!(
            bench.target().status().unwrap_err().code,
            ErrorCode::SysembleNotFound
        );
    }

    #[test]
    fn status_keeps_what_is_recorded_when_only_the_picture_cannot_be_had() {
        let bench = Bench::new("status-no-picture", WITH_DISPLAY);
        // Nothing drawn yet: running, and the mode is the one for "not
        // looked at yet".
        let status = bench.target().status().expect("status");
        assert_eq!(status.state, sysemble_api::TargetState::Running);
        assert_eq!(status.display_mode, MODE_BEFORE_ANY_LOOK);
        assert_eq!(status.last_frame_at, None);
        bench.show_numbered(720, 400);
        bench.driver.show_text(&["text"]);
        let seen = bench.target().status().expect("status");
        assert_eq!(seen.display_mode, DisplayMode::Text);
        // That look grows old; the next status looks again, and this time
        // the emulator has no picture to give. Not a failure: the mode and
        // the moment recorded stand.
        let target = bench.target();
        let mut record = target.record().unwrap().unwrap();
        let old = "2026-12-04T06:00:00.000Z".to_string();
        record.last_frame.as_mut().unwrap().taken_at = old.clone();
        target.save(&record).unwrap();
        bench
            .driver
            .fail_next_frame(crate::target::DriverError::new(
                DriverErrorKind::NotReady,
                "the display is not ready",
            ));
        let frames_before = bench
            .driver
            .calls()
            .iter()
            .filter(|call| *call == "frame")
            .count();
        let status = target.status().expect("status");
        let frames_after = bench
            .driver
            .calls()
            .iter()
            .filter(|call| *call == "frame")
            .count();
        assert_eq!(frames_after, frames_before + 1, "it did look");
        assert_eq!(status.state, sysemble_api::TargetState::Running);
        assert_eq!(status.display_mode, DisplayMode::Text);
        assert_eq!(status.last_frame_at, Some(old));
    }

    #[test]
    fn the_last_reading_is_remembered_for_one_frame_only() {
        let last = LastReading::new();
        let mut reads = 0;
        let mut read = |text: &str| {
            reads += 1;
            Ok(vec![found(text, 0, 0, 1, 1)])
        };
        assert_eq!(last.of("a", || read("first")).unwrap()[0].text, "first");
        assert_eq!(last.of("a", || read("unused")).unwrap()[0].text, "first");
        assert_eq!(last.of("b", || read("second")).unwrap()[0].text, "second");
        // "a" was replaced by "b": read anew.
        assert_eq!(last.of("a", || read("third")).unwrap()[0].text, "third");
        // A failure is not remembered: the next asking reads again, and
        // what was remembered before the failure is still there.
        assert_eq!(
            last.of("c", || Err("no".to_string())),
            Err("no".to_string())
        );
        assert_eq!(last.of("c", || read("fourth")).unwrap()[0].text, "fourth");
        assert_eq!(
            last.of("d", || Err("no".to_string())),
            Err("no".to_string())
        );
        assert_eq!(last.of("c", || read("unused")).unwrap()[0].text, "fourth");
        last.forget();
        assert_eq!(last.of("c", || Ok(Vec::new())), Ok(Vec::new()));
        assert_eq!(reads, 4);
    }
}
