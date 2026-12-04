//! Reading the text off a picture (design 0009 §4).
//!
//! The reading itself is done by another program on the host (the helper's
//! `recognize` subcommand). This module is everything around it: the
//! interface, how the helper's answer is checked, the order lines are put
//! in, where on the screen a line is, and the second try on an enlarged
//! picture. What comes back is never fit to base a verdict on (contract
//! L9); it is for looking, and for waiting on text that is known to be
//! approximate.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::time::Duration;

use sysemble_api::ScreenCell;

use crate::oplog::sha256_hex;
use crate::target::picture::Picture;

/// How long one reading may take.
pub const RECOGNIZE_TIMEOUT: Duration = Duration::from_secs(5);

/// The longest answer of the helper that is looked at.
const ANSWER_MAX_BYTES: usize = 256 * 1024;
/// The most lines taken from one answer.
const LINES_MAX: usize = 500;
/// The most characters kept of one line.
const LINE_MAX_CHARACTERS: usize = 400;
/// How much of what the helper wrote to its error stream goes into a reason.
const REASON_MAX_CHARACTERS: usize = 400;
/// Fewer lines than this, and the picture is read once more, enlarged.
const FEW_LINES: usize = 2;
/// How much the picture is enlarged for the second reading.
const SECOND_TRY_FACTOR: u32 = 2;

/// A line of text found on a picture, with the box around it in the
/// picture's pixels (origin at the top left).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub text: String,
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

/// Something that reads text off a PNG file. A failure is a reason in
/// words; it is never a failure of the call that wanted the text.
pub trait Recognizer: Send + Sync {
    fn recognize(&self, png: &Path) -> Result<Vec<Found>, String>;
}

// ---------------------------------------------------------------------------
// the helper's answer
// ---------------------------------------------------------------------------

fn clean_text(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_control())
        .take(LINE_MAX_CHARACTERS)
        .collect::<String>()
        .trim()
        .to_string()
}

/// A number of pixels: a non-negative whole number, or a fraction that is
/// rounded to one.
fn pixels(value: &serde_json::Value) -> Option<u32> {
    let number = value.as_f64()?;
    (number.is_finite() && (0.0..=f64::from(u32::MAX)).contains(&number))
        .then(|| number.round() as u32)
}

/// Check the helper's answer for a picture of `width`×`height` and take the
/// lines from it. The answer is another program's output about pixels that
/// came from inside a workspace: one line of JSON of the agreed shape, or it
/// is refused whole; a line in it that is not a text with a box inside the
/// picture is dropped.
pub fn parse_answer(answer: &[u8], width: u32, height: u32) -> Result<Vec<Found>, String> {
    if answer.len() > ANSWER_MAX_BYTES {
        return Err(format!(
            "the text recognition answered with more than {ANSWER_MAX_BYTES} bytes"
        ));
    }
    let text = std::str::from_utf8(answer)
        .map_err(|_| "the text recognition's answer is not text".to_string())?;
    let line = text.strip_suffix('\n').unwrap_or(text);
    if line.is_empty() || line.contains('\n') {
        return Err("the text recognition's answer is not exactly one line".to_string());
    }
    let value: serde_json::Value = serde_json::from_str(line)
        .map_err(|_| "the text recognition's answer is not JSON".to_string())?;
    let object = value
        .as_object()
        .ok_or_else(|| "the text recognition's answer is not a JSON object".to_string())?;
    let seen = (
        object.get("width").and_then(pixels),
        object.get("height").and_then(pixels),
    );
    if seen != (Some(width), Some(height)) {
        return Err(format!(
            "the text recognition answered about a picture of another size than the {width}x{height} it was given"
        ));
    }
    let lines = object
        .get("lines")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| "the text recognition's answer has no list of lines".to_string())?;
    Ok(lines
        .iter()
        .take(LINES_MAX)
        .filter_map(|line| {
            let text = clean_text(line.get("text")?.as_str()?);
            let found = Found {
                text,
                x: pixels(line.get("x")?)?,
                y: pixels(line.get("y")?)?,
                width: pixels(line.get("width")?)?,
                height: pixels(line.get("height")?)?,
            };
            let inside = found.width > 0
                && found.height > 0
                && found.x.checked_add(found.width)? <= width
                && found.y.checked_add(found.height)? <= height;
            (inside && !found.text.is_empty()).then_some(found)
        })
        .collect())
}

// ---------------------------------------------------------------------------
// order and place
// ---------------------------------------------------------------------------

/// Put lines in reading order: rows from the top, and within a row from the
/// left. Two lines are in the same row when their upper edges are less than
/// half the height of the row's first line apart.
pub fn in_reading_order(mut lines: Vec<Found>) -> Vec<Found> {
    lines.sort_by_key(|line| (line.y, line.x));
    let mut ordered: Vec<Found> = Vec::with_capacity(lines.len());
    let mut row: Vec<Found> = Vec::new();
    for line in lines {
        let same_row = row
            .first()
            .is_some_and(|first| u64::from(line.y - first.y) * 2 < u64::from(first.height));
        if !same_row {
            row.sort_by_key(|line| line.x);
            ordered.append(&mut row);
        }
        row.push(line);
    }
    row.sort_by_key(|line| line.x);
    ordered.append(&mut row);
    ordered
}

/// Which of the nine cells of a `width`×`height` picture the middle of a
/// line's box lies in.
pub fn cell_of(line: &Found, width: u32, height: u32) -> ScreenCell {
    let third = |middle: u64, whole: u32| -> u64 {
        if whole == 0 {
            0
        } else {
            (middle * 3 / u64::from(whole)).min(2)
        }
    };
    let column = third(u64::from(line.x) + u64::from(line.width) / 2, width);
    let row = third(u64::from(line.y) + u64::from(line.height) / 2, height);
    match (row, column) {
        (0, 0) => ScreenCell::TopLeft,
        (0, 1) => ScreenCell::TopCenter,
        (0, _) => ScreenCell::TopRight,
        (1, 0) => ScreenCell::MiddleLeft,
        (1, 1) => ScreenCell::MiddleCenter,
        (1, _) => ScreenCell::MiddleRight,
        (_, 0) => ScreenCell::BottomLeft,
        (_, 1) => ScreenCell::BottomCenter,
        (_, _) => ScreenCell::BottomRight,
    }
}

// ---------------------------------------------------------------------------
// reading a frame, with a second try
// ---------------------------------------------------------------------------

/// Read the text of the frame in the file `frame`, in reading order.
///
/// When fewer than two lines are found, the frame is enlarged and read once
/// more (small text is read better large); the boxes of that reading are
/// brought back to the frame's own pixels, and the reading with more lines
/// is the answer. The enlarged picture is a temporary file under `scratch`,
/// removed before this returns. A second try that cannot be made, or fails,
/// leaves the first reading as the answer.
pub fn read_frame(
    recognizer: &dyn Recognizer,
    frame: &Path,
    scratch: &Path,
) -> Result<Vec<Found>, String> {
    let first = recognizer.recognize(frame)?;
    if first.len() >= FEW_LINES {
        return Ok(in_reading_order(first));
    }
    let second = enlarged_reading(recognizer, frame, scratch).unwrap_or_default();
    Ok(in_reading_order(if second.len() > first.len() {
        second
    } else {
        first
    }))
}

fn enlarged_reading(
    recognizer: &dyn Recognizer,
    frame: &Path,
    scratch: &Path,
) -> Option<Vec<Found>> {
    let picture = Picture::decode(&fs::read(frame).ok()?).ok()?;
    let enlarged = picture.enlarge(SECOND_TRY_FACTOR)?;
    let file = scratch.join(format!(
        ".enlarged-{}-{}.png",
        std::process::id(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
    ));
    crate::supervisor::write_bytes_atomic(&file, &enlarged.encode()).ok()?;
    let reading = recognizer.recognize(&file);
    let _ = fs::remove_file(&file);
    let lines = reading.ok()?;
    Some(
        lines
            .into_iter()
            .filter_map(|line| {
                let back = Found {
                    text: line.text,
                    x: line.x / SECOND_TRY_FACTOR,
                    y: line.y / SECOND_TRY_FACTOR,
                    // A box at least one pixel in each direction.
                    width: (line.width / SECOND_TRY_FACTOR).max(1),
                    height: (line.height / SECOND_TRY_FACTOR).max(1),
                };
                let inside = back.x.checked_add(back.width)? <= picture.width()
                    && back.y.checked_add(back.height)? <= picture.height();
                inside.then_some(back)
            })
            .collect(),
    )
}

static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

// ---------------------------------------------------------------------------
// the real one
// ---------------------------------------------------------------------------

/// Reads text by running the host's helper: `<helper> recognize <png>`.
/// Without a helper (a host that has none) every reading fails with the
/// same plain reason.
pub struct HelperRecognizer {
    helper: Option<PathBuf>,
    timeout: Duration,
}

impl HelperRecognizer {
    pub fn new(helper: Option<PathBuf>) -> Self {
        HelperRecognizer {
            helper,
            timeout: RECOGNIZE_TIMEOUT,
        }
    }

    /// The same, with another time limit (for tests).
    pub fn with_timeout(helper: Option<PathBuf>, timeout: Duration) -> Self {
        HelperRecognizer { helper, timeout }
    }
}

impl Recognizer for HelperRecognizer {
    fn recognize(&self, png: &Path) -> Result<Vec<Found>, String> {
        let helper = self
            .helper
            .as_ref()
            .ok_or_else(|| "this host has no text recognition".to_string())?;
        let bytes = fs::read(png).map_err(|error| format!("the frame cannot be read: {error}"))?;
        let (width, height) = crate::target::picture::claimed_size(&bytes)
            .ok_or_else(|| "the frame is not a PNG".to_string())?;
        let mut command = Command::new(helper);
        command.arg("recognize").arg(png);
        let captured = match run_helper(&mut command, self.timeout) {
            Ok(Some(captured)) => captured,
            Ok(None) => {
                return Err(format!(
                    "the text recognition did not finish within {} seconds",
                    self.timeout.as_secs_f32()
                ))
            }
            Err(error) => return Err(format!("the text recognition could not be run: {error}")),
        };
        if captured.exit_code != 0 {
            let said: String = String::from_utf8_lossy(&captured.stderr)
                .chars()
                .filter(|c| !c.is_control() || *c == ' ')
                .take(REASON_MAX_CHARACTERS)
                .collect();
            return Err(format!(
                "the text recognition failed (exit code {}): {}",
                captured.exit_code,
                said.trim()
            ));
        }
        parse_answer(&captured.stdout, width, height)
    }
}

/// What the helper left behind when it ended by itself.
struct HelperOutput {
    exit_code: i32,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

/// Run the helper to its end, or end it at `limit` (`Ok(None)`). The helper
/// is a program of the host's own; at the limit it is killed outright —
/// there is nothing it needs to tidy up, and whoever asked is waiting. Of
/// what it prints, no more than can be a valid answer is kept.
fn run_helper(command: &mut Command, limit: Duration) -> std::io::Result<Option<HelperOutput>> {
    use std::io::Read;
    use std::os::unix::process::{CommandExt, ExitStatusExt};
    use std::process::Stdio;

    fn keep<R: Read + Send + 'static>(
        mut from: R,
        most: usize,
    ) -> std::thread::JoinHandle<Vec<u8>> {
        std::thread::spawn(move || {
            let mut kept = Vec::new();
            let _ = (&mut from).take(most as u64).read_to_end(&mut kept);
            // Whatever more there is, is read and dropped, so that the
            // helper is never stuck writing.
            let _ = std::io::copy(&mut from, &mut std::io::sink());
            kept
        })
    }

    // In a group of its own, so that whatever it may have started ends
    // with it and nothing is left holding its output open.
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .spawn()?;
    let stdout = keep(child.stdout.take().expect("piped"), ANSWER_MAX_BYTES + 1);
    let stderr = keep(child.stderr.take().expect("piped"), 16 * 1024);
    let started = std::time::Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break Some(status);
        }
        if started.elapsed() >= limit {
            // SAFETY: a signal to the process group this function created.
            unsafe {
                libc::killpg(child.id() as libc::pid_t, libc::SIGKILL);
            }
            let _ = child.wait();
            break None;
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    let stdout = stdout.join().unwrap_or_default();
    let stderr = stderr.join().unwrap_or_default();
    Ok(status.map(|status| HelperOutput {
        exit_code: status
            .code()
            .unwrap_or_else(|| 128 + status.signal().unwrap_or(0)),
        stdout,
        stderr,
    }))
}

// ---------------------------------------------------------------------------
// the stand-in
// ---------------------------------------------------------------------------

/// A recognizer for tests: answers what it was told to for a picture, known
/// by the SHA-256 of its file. A picture it was told nothing about has no
/// text on it.
#[derive(Default)]
pub struct FakeRecognizer {
    answers: Mutex<BTreeMap<String, Result<Vec<Found>, String>>>,
    asked: Mutex<Vec<String>>,
}

impl FakeRecognizer {
    pub fn new() -> Self {
        Self::default()
    }

    /// What to answer for the picture with this digest.
    pub fn answer(&self, digest: &str, answer: Result<Vec<Found>, String>) {
        self.answers
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(digest.to_string(), answer);
    }

    /// The digests of the pictures it was asked about, in order.
    pub fn asked(&self) -> Vec<String> {
        self.asked
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }
}

impl Recognizer for FakeRecognizer {
    fn recognize(&self, png: &Path) -> Result<Vec<Found>, String> {
        let bytes = fs::read(png).map_err(|error| format!("the frame cannot be read: {error}"))?;
        let digest = sha256_hex(&bytes);
        self.asked
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push(digest.clone());
        self.answers
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(&digest)
            .cloned()
            .unwrap_or_else(|| Ok(Vec::new()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(text: &str, x: u32, y: u32, width: u32, height: u32) -> Found {
        Found {
            text: text.to_string(),
            x,
            y,
            width,
            height,
        }
    }

    fn scratch(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "sysemble-recognize-{label}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn texts(lines: &[Found]) -> Vec<&str> {
        lines.iter().map(|line| line.text.as_str()).collect()
    }

    // -- the answer ---------------------------------------------------------

    #[test]
    fn an_answer_of_the_agreed_shape_is_taken_line_by_line() {
        let answer = br#"{"width":1280,"height":800,"lines":[{"text":"Install","x":412,"y":300,"width":96,"height":22,"confidence":0.98},{"text":"  Rescue mode ","x":412.4,"y":330.6,"width":140,"height":22}]}
"#;
        assert_eq!(
            parse_answer(answer, 1280, 800).expect("answer"),
            vec![
                found("Install", 412, 300, 96, 22),
                found("Rescue mode", 412, 331, 140, 22),
            ]
        );
        // Nothing found is an answer too.
        assert_eq!(
            parse_answer(br#"{"width":8,"height":8,"lines":[]}"#, 8, 8),
            Ok(Vec::new())
        );
    }

    #[test]
    fn an_answer_of_any_other_shape_is_refused_whole() {
        let big = format!(
            r#"{{"width":8,"height":8,"lines":[],"pad":"{}"}}"#,
            "x".repeat(ANSWER_MAX_BYTES)
        );
        for (answer, what) in [
            (&b""[..], "empty"),
            (b"\n", "an empty line"),
            (b"not json\n", "not JSON"),
            (b"[1,2]\n", "not an object"),
            (b"{\"width\":8,\"height\":8}\n", "no lines"),
            (b"{\"width\":8,\"height\":8,\"lines\":{}}\n", "lines not a list"),
            (
                b"{\"width\":8,\"height\":8,\"lines\":[]}\n{\"width\":8,\"height\":8,\"lines\":[]}\n",
                "two lines",
            ),
            (b"{\"width\":8,\"height\":8,\"lines\":[]}\n\n", "a blank line after"),
            (b"{\"width\":9,\"height\":8,\"lines\":[]}\n", "another width"),
            (b"{\"width\":8,\"height\":7,\"lines\":[]}\n", "another height"),
            (b"{\"height\":8,\"lines\":[]}\n", "no width"),
            (b"{\"width\":-8,\"height\":8,\"lines\":[]}\n", "a negative width"),
            (b"\xff\xfe{}\n", "not text"),
            (big.as_bytes(), "too long"),
        ] {
            assert!(parse_answer(answer, 8, 8).is_err(), "{what}");
        }
    }

    #[test]
    fn a_line_that_is_not_a_text_in_a_box_inside_the_picture_is_dropped() {
        let answer = serde_json::json!({
            "width": 100, "height": 50,
            "lines": [
                {"text": "kept", "x": 0, "y": 0, "width": 100, "height": 50},
                {"text": "past the right edge", "x": 1, "y": 0, "width": 100, "height": 10},
                {"text": "past the bottom", "x": 0, "y": 41, "width": 10, "height": 10},
                {"text": "no width", "x": 0, "y": 0, "width": 0, "height": 10},
                {"text": "no height", "x": 0, "y": 0, "width": 10, "height": 0},
                {"text": "negative", "x": -1, "y": 0, "width": 10, "height": 10},
                {"text": "huge", "x": 4294967295u64, "y": 0, "width": 4294967295u64, "height": 1},
                {"text": "not a number", "x": "3", "y": 0, "width": 10, "height": 10},
                {"text": "a field missing", "x": 0, "y": 0, "width": 10},
                {"text": 7, "x": 0, "y": 0, "width": 10, "height": 10},
                {"text": "   ", "x": 0, "y": 0, "width": 10, "height": 10},
                {"text": "\u{1b}\u{7}", "x": 0, "y": 0, "width": 10, "height": 10},
                "not an object",
                {"text": "also kept", "x": 90, "y": 40, "width": 10, "height": 10}
            ]
        });
        let lines = parse_answer(answer.to_string().as_bytes(), 100, 50).expect("answer");
        assert_eq!(texts(&lines), ["kept", "also kept"]);
    }

    #[test]
    fn text_is_cleaned_and_cut_and_only_so_many_lines_are_taken() {
        let long = "é".repeat(LINE_MAX_CHARACTERS + 50);
        let mut lines = vec![
            serde_json::json!({"text": "a\u{1b}[31mb\tc\u{0}", "x": 0, "y": 0, "width": 1, "height": 1}),
            serde_json::json!({"text": long, "x": 0, "y": 0, "width": 1, "height": 1}),
        ];
        for n in 0..LINES_MAX + 20 {
            lines.push(
                serde_json::json!({"text": format!("line {n}"), "x": 0, "y": 0, "width": 1, "height": 1}),
            );
        }
        let answer = serde_json::json!({"width": 4, "height": 4, "lines": lines});
        let got = parse_answer(answer.to_string().as_bytes(), 4, 4).expect("answer");
        assert_eq!(got.len(), LINES_MAX);
        // Control characters are gone, the rest stays.
        assert_eq!(got[0].text, "a[31mbc");
        assert_eq!(got[1].text.chars().count(), LINE_MAX_CHARACTERS);
        assert_eq!(got.last().unwrap().text, format!("line {}", LINES_MAX - 3));
    }

    // -- order and place ----------------------------------------------------

    #[test]
    fn lines_are_read_row_by_row_and_left_to_right() {
        let lines = vec![
            found("bottom", 10, 300, 80, 20),
            found("right of top", 400, 104, 80, 20),
            found("top", 10, 100, 80, 20),
            found("middle", 300, 200, 80, 20),
            // Nine pixels lower than "top": less than half its height.
            found("between", 200, 109, 80, 20),
        ];
        assert_eq!(
            texts(&in_reading_order(lines)),
            ["top", "between", "right of top", "middle", "bottom"]
        );
        // Exactly half a line lower is the next row.
        let lines = vec![
            found("second", 0, 110, 80, 20),
            found("first", 500, 100, 80, 20),
        ];
        assert_eq!(texts(&in_reading_order(lines)), ["first", "second"]);
        assert!(in_reading_order(Vec::new()).is_empty());
    }

    #[test]
    fn a_tall_first_line_does_not_swallow_the_rows_below_it() {
        // A row is measured against its first line only, so a chain of
        // lines each a little lower does not become one row.
        let lines = vec![
            found("a", 0, 0, 10, 20),
            found("b", 20, 9, 10, 20),
            found("c", 0, 18, 10, 20),
            found("d", 20, 27, 10, 20),
        ];
        assert_eq!(texts(&in_reading_order(lines)), ["a", "b", "c", "d"]);
    }

    #[test]
    fn the_cell_is_where_the_middle_of_the_box_lies() {
        // A 300x300 picture: the thirds are 0-99, 100-199, 200-299.
        let cases = [
            (found("", 0, 0, 10, 10), ScreenCell::TopLeft),
            (found("", 145, 0, 10, 10), ScreenCell::TopCenter),
            (found("", 290, 0, 10, 10), ScreenCell::TopRight),
            (found("", 0, 145, 10, 10), ScreenCell::MiddleLeft),
            (found("", 145, 145, 10, 10), ScreenCell::MiddleCenter),
            (found("", 290, 145, 10, 10), ScreenCell::MiddleRight),
            (found("", 0, 290, 10, 10), ScreenCell::BottomLeft),
            (found("", 145, 290, 10, 10), ScreenCell::BottomCenter),
            (found("", 290, 290, 10, 10), ScreenCell::BottomRight),
            // The middle decides, not the corner: a wide box that starts at
            // the left edge but whose middle is in the centre.
            (found("", 0, 0, 300, 10), ScreenCell::TopCenter),
            // On the boundary: pixel 99 is the left third, 100 the centre.
            (found("", 98, 0, 2, 2), ScreenCell::TopLeft),
            (found("", 99, 0, 2, 2), ScreenCell::TopCenter),
            (found("", 0, 199, 2, 2), ScreenCell::BottomLeft),
            (found("", 0, 198, 2, 2), ScreenCell::MiddleLeft),
        ];
        for (line, expected) in cases {
            assert_eq!(cell_of(&line, 300, 300), expected, "{line:?}");
        }
        // A box that claims to lie outside still gets a cell, never a panic.
        assert_eq!(
            cell_of(&found("", u32::MAX, u32::MAX, u32::MAX, u32::MAX), 300, 300),
            ScreenCell::BottomRight
        );
        assert_eq!(cell_of(&found("", 5, 5, 1, 1), 0, 0), ScreenCell::TopLeft);
    }

    // -- the second try -----------------------------------------------------

    fn frame_file(dir: &Path, width: u32, height: u32) -> (PathBuf, String, String) {
        let picture =
            Picture::from_rgb(width, height, vec![7; (width * height * 3) as usize]).unwrap();
        let png = picture.encode();
        let path = dir.join("frame.png");
        fs::write(&path, &png).unwrap();
        let enlarged = picture.enlarge(SECOND_TRY_FACTOR).unwrap().encode();
        (path, sha256_hex(&png), sha256_hex(&enlarged))
    }

    #[test]
    fn enough_lines_at_once_and_the_picture_is_read_only_once() {
        let dir = scratch("once");
        let (frame, digest, _) = frame_file(&dir, 40, 20);
        let fake = FakeRecognizer::new();
        fake.answer(
            &digest,
            Ok(vec![found("two", 0, 10, 5, 5), found("one", 0, 0, 5, 5)]),
        );
        let lines = read_frame(&fake, &frame, &dir).expect("read");
        assert_eq!(texts(&lines), ["one", "two"]);
        assert_eq!(fake.asked(), [digest]);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn too_few_lines_and_the_enlarged_picture_is_read_and_brought_back_to_scale() {
        let dir = scratch("second");
        let (frame, digest, enlarged) = frame_file(&dir, 40, 20);
        let fake = FakeRecognizer::new();
        fake.answer(&digest, Ok(vec![found("blurry", 0, 0, 5, 5)]));
        fake.answer(
            &enlarged,
            Ok(vec![
                found("small print", 20, 30, 41, 9),
                found("title", 10, 4, 30, 8),
                // One pixel in the enlarged picture is still a box.
                found("dot", 79, 39, 1, 1),
            ]),
        );
        let lines = read_frame(&fake, &frame, &dir).expect("read");
        assert_eq!(
            lines,
            vec![
                found("title", 5, 2, 15, 4),
                found("small print", 10, 15, 20, 4),
                found("dot", 39, 19, 1, 1),
            ]
        );
        assert_eq!(fake.asked(), [digest, enlarged]);
        // The enlarged picture is gone again.
        let left: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(left, ["frame.png"]);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_first_reading_stands_when_the_second_finds_no_more_or_fails() {
        let dir = scratch("stands");
        let (frame, digest, enlarged) = frame_file(&dir, 40, 20);
        // No more lines the second time.
        let fake = FakeRecognizer::new();
        fake.answer(&digest, Ok(vec![found("only", 1, 1, 5, 5)]));
        fake.answer(&enlarged, Ok(vec![found("other", 2, 2, 10, 10)]));
        assert_eq!(
            texts(&read_frame(&fake, &frame, &dir).expect("read")),
            ["only"]
        );
        // The second reading fails.
        let fake = FakeRecognizer::new();
        fake.answer(&digest, Ok(vec![found("only", 1, 1, 5, 5)]));
        fake.answer(&enlarged, Err("out of time".to_string()));
        assert_eq!(
            texts(&read_frame(&fake, &frame, &dir).expect("read")),
            ["only"]
        );
        // Nothing either time is nothing, not a failure.
        let fake = FakeRecognizer::new();
        assert!(read_frame(&fake, &frame, &dir).expect("read").is_empty());
        assert_eq!(fake.asked().len(), 2);
        // The first reading fails: that is the failure, and nothing more is
        // tried.
        let fake = FakeRecognizer::new();
        fake.answer(&digest, Err("no text recognition".to_string()));
        assert_eq!(
            read_frame(&fake, &frame, &dir),
            Err("no text recognition".to_string())
        );
        assert_eq!(fake.asked().len(), 1);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_frame_too_large_to_enlarge_or_not_a_picture_is_read_once() {
        let dir = scratch("large");
        // Not a picture at all: the stand-in still answers by digest, and
        // the second try is quietly not made.
        let frame = dir.join("frame.png");
        fs::write(&frame, b"not a png").unwrap();
        let fake = FakeRecognizer::new();
        assert!(read_frame(&fake, &frame, &dir).expect("read").is_empty());
        assert_eq!(fake.asked().len(), 1);
        let _ = fs::remove_dir_all(&dir);
    }

    // -- the real one, against a helper that is a script ----------------------

    /// A stand-in helper: a shell script. It is written by a child process
    /// and not by this one — a file this process has open for writing can be
    /// inherited by a child another test thread is just starting, and then
    /// running the script fails with "Text file busy".
    fn helper(dir: &Path, script: &str) -> PathBuf {
        use std::io::Write;
        let path = dir.join("helper");
        let mut writer = Command::new("sh")
            .args(["-c", "cat > \"$1\" && chmod 755 \"$1\"", "sh"])
            .arg(&path)
            .stdin(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        writer
            .stdin
            .take()
            .unwrap()
            .write_all(format!("#!/bin/sh\n{script}\n").as_bytes())
            .unwrap();
        assert!(writer.wait().unwrap().success());
        path
    }

    #[test]
    fn the_helper_is_run_with_the_subcommand_and_the_file_and_its_answer_is_checked() {
        let dir = scratch("helper");
        let (frame, _, _) = frame_file(&dir, 40, 20);
        let script = r#"[ "$1" = recognize ] || exit 9
[ -f "$2" ] || exit 8
[ $# -eq 2 ] || exit 7
echo '{"width":40,"height":20,"lines":[{"text":"login:","x":1,"y":2,"width":30,"height":8}]}'"#;
        let recognizer = HelperRecognizer::new(Some(helper(&dir, script)));
        assert_eq!(
            recognizer.recognize(&frame),
            Ok(vec![found("login:", 1, 2, 30, 8)])
        );
        // An answer about a picture of another size is refused.
        let wrong = HelperRecognizer::new(Some(helper(
            &dir,
            r#"echo '{"width":41,"height":20,"lines":[]}'"#,
        )));
        assert!(wrong
            .recognize(&frame)
            .unwrap_err()
            .contains("another size"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_helper_that_fails_hangs_or_is_missing_is_a_reason_in_words() {
        let dir = scratch("failing");
        let (frame, _, _) = frame_file(&dir, 40, 20);
        // Fails, and says why — with a control sequence that must not pass.
        let failing = HelperRecognizer::new(Some(helper(
            &dir,
            "printf 'no \\033[31mvision\\033[0m here\\n' >&2; exit 3",
        )));
        let reason = failing.recognize(&frame).unwrap_err();
        assert!(reason.contains("exit code 3"), "{reason}");
        assert!(reason.contains("vision"), "{reason}");
        assert!(!reason.contains('\u{1b}'), "{reason:?}");
        // Hangs: ended at the time limit.
        let started = std::time::Instant::now();
        let hanging = HelperRecognizer::with_timeout(
            Some(helper(&dir, "sleep 30")),
            Duration::from_millis(300),
        );
        let reason = hanging.recognize(&frame).unwrap_err();
        assert!(reason.contains("did not finish"), "{reason}");
        assert!(started.elapsed() < Duration::from_secs(3));
        // Not there.
        let missing = HelperRecognizer::new(Some(dir.join("no-such-helper")));
        assert!(missing
            .recognize(&frame)
            .unwrap_err()
            .contains("could not be run"));
        // No helper on this host at all.
        let none = HelperRecognizer::new(None);
        assert_eq!(
            none.recognize(&frame),
            Err("this host has no text recognition".to_string())
        );
        // The frame is not there, or is not a picture.
        let present = HelperRecognizer::new(Some(helper(&dir, "exit 0")));
        assert!(present.recognize(&dir.join("gone.png")).is_err());
        fs::write(dir.join("junk.png"), b"junk").unwrap();
        assert_eq!(
            present.recognize(&dir.join("junk.png")),
            Err("the frame is not a PNG".to_string())
        );
        let _ = fs::remove_dir_all(&dir);
    }

    /// The real helper on a real frame. Needs a Mac with the helper built:
    /// `SYSEMBLE_VM_HELPER=<path to sysemble-vm> cargo test -p
    /// sysemble-runtime --lib the_real_helper -- --ignored --nocapture`.
    #[test]
    #[ignore = "needs the host's helper; run with --ignored and SYSEMBLE_VM_HELPER set"]
    fn the_real_helper_reads_the_login_prompt_off_real_frames() {
        use base64::Engine;
        let helper = PathBuf::from(
            std::env::var("SYSEMBLE_VM_HELPER").expect("SYSEMBLE_VM_HELPER is not set"),
        );
        let dir = scratch("real-helper");
        let recognizer = HelperRecognizer::new(Some(helper));
        for (name, fixture, size) in [
            (
                "uefi",
                include_str!("../../tests/fixtures/frame-uefi-login-800x600.png.b64"),
                (800, 600),
            ),
            (
                "bios",
                include_str!("../../tests/fixtures/frame-bios-login-720x400.png.b64"),
                (720, 400),
            ),
        ] {
            let joined: String = fixture.split_whitespace().collect();
            let png = base64::engine::general_purpose::STANDARD
                .decode(joined)
                .expect("fixture");
            let frame = dir.join(format!("{name}.png"));
            fs::write(&frame, png).unwrap();
            let started = std::time::Instant::now();
            let lines = read_frame(&recognizer, &frame, &dir).expect("recognition");
            let took = started.elapsed();
            println!("{name}: {} line(s) in {took:?}", lines.len());
            for line in &lines {
                println!(
                    "  {:?} at {},{} {}x{} -> {:?}",
                    line.text,
                    line.x,
                    line.y,
                    line.width,
                    line.height,
                    cell_of(line, size.0, size.1)
                );
            }
            // Both frames show "Debian GNU/Linux 12 m2b-test tty1" and
            // "m2b-test login:" at the top left.
            assert!(
                lines.iter().any(|line| line.text.contains("login")),
                "{name}: no line with the login prompt: {lines:?}"
            );
            assert!(
                lines.iter().any(|line| line.text.contains("Debian")),
                "{name}: {lines:?}"
            );
            assert!(lines
                .iter()
                .all(|line| cell_of(line, size.0, size.1) == ScreenCell::TopLeft));
            assert!(took < Duration::from_secs(10), "{took:?}");
        }
        let _ = fs::remove_dir_all(&dir);
    }
}
