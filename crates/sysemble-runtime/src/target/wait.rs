//! `target.wait` (design 0009 §7): waiting for text on the serial port, for
//! text on the screen, or for a boot stage.
//!
//! The waiting is a loop of short rounds. A round is one method here
//! ([`Target::wait_round`]); the loop around it ([`wait_loop`]) is driven by
//! the caller, who holds the target's lock for a round at a time and not for
//! the whole wait — or nobody could so much as ask for the status meanwhile.

use std::time::Duration;

use sysemble_api::{ApiError, ErrorCode, Stage, TargetWaitResult, TextSource, UiLine};

use crate::stages::{at_least, built_in};
use crate::target::look::Look;
use crate::target::recognize::Recognizer;
use crate::target::screen::{ui_lines, LastReading};
use crate::target::service::Target;
use crate::target::store::TargetRecord;
use crate::target::text::{last_lines, serial_text};

/// How long a wait for text lasts when no limit is given.
pub const DEFAULT_TEXT_TIMEOUT_S: u64 = 60;
/// The pause between rounds when waiting on the serial port.
pub const SERIAL_INTERVAL: Duration = Duration::from_millis(500);
/// The pause between rounds when the screen is looked at.
pub const SCREEN_INTERVAL: Duration = Duration::from_secs(1);
/// How many lines of serial output a timeout shows.
const SCENE_SERIAL_LINES: usize = 20;

/// What is waited for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Condition {
    /// This text in the serial output of the current boot, from its start.
    Serial(String),
    /// This text on the screen.
    Text(String),
    /// This boot stage reached.
    Stage(Stage),
}

impl Condition {
    /// The one condition among the three parameters.
    pub fn from_params(
        serial: Option<&str>,
        text: Option<&str>,
        stage: Option<Stage>,
    ) -> Result<Condition, ApiError> {
        match (serial, text, stage) {
            (Some(serial), None, None) if !serial.is_empty() => {
                Ok(Condition::Serial(serial.to_string()))
            }
            (None, Some(text), None) if !text.trim().is_empty() => {
                Ok(Condition::Text(text.to_string()))
            }
            (None, None, Some(stage)) => Ok(Condition::Stage(stage)),
            (Some(_), None, None) | (None, Some(_), None) => {
                Err(ApiError::invalid("the text to wait for is empty"))
            }
            _ => Err(ApiError::invalid(
                "give exactly one of `serial`, `text` and `stage`",
            )),
        }
    }

    /// The pause between two rounds.
    pub fn interval(&self) -> Duration {
        match self {
            Condition::Serial(_) => SERIAL_INTERVAL,
            Condition::Text(_) | Condition::Stage(_) => SCREEN_INTERVAL,
        }
    }

    fn described(&self) -> String {
        match self {
            Condition::Serial(text) => format!("{text:?} on the serial port"),
            Condition::Text(text) => format!("{text:?} on the screen"),
            Condition::Stage(stage) => format!("the boot stage `{}`", stage.as_str()),
        }
    }
}

/// The condition came true.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    pub source: TextSource,
    pub line: Option<String>,
    pub frame_digest: Option<String>,
    pub stage: Option<Stage>,
}

/// What the rounds of a wait saw of the screen last. When its time is up,
/// this says how much not having seen something is worth (contract M2 L9,
/// revision 13): text recognition misses characters, and a host may have none.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Sight {
    /// No round had a picture, or none was looked for.
    #[default]
    Nothing,
    /// A text screen, read exactly.
    Text,
    /// A picture: the lines recognised on it, or why it could not be read.
    Picture(Result<Vec<String>, String>),
}

impl Sight {
    fn of(source: TextSource, lines: &[UiLine], unread: Option<&str>) -> Sight {
        match (source, unread) {
            (TextSource::Ocr, Some(why)) => Sight::Picture(Err(why.to_string())),
            (TextSource::Ocr, None) => {
                Sight::Picture(Ok(lines.iter().map(|line| line.text.clone()).collect()))
            }
            _ => Sight::Text,
        }
    }
}

/// What a wait remembers from round to round.
#[derive(Default)]
pub struct WaitState {
    /// The screen as it was looked at last.
    pub seen: Option<Look>,
    /// What the last round that had a picture made of it.
    pub sight: Sight,
}

/// Boot stages are recognised by a part of the runtime that does not exist
/// yet. Until it does, asking to wait for one is refused as a parameter this
/// build cannot serve — with the way that does work.
/// The answer for a stage that the target has got at least as far as: the
/// lowest recorded stage that is not below it, and what that one rests on.
/// A stage that was passed unseen is answered for by the next one seen.
fn stage_hit(record: &TargetRecord, wanted: Stage) -> Option<Hit> {
    at_least(&record.stages, wanted).map(|reached| Hit {
        source: reached.source,
        line: Some(reached.line.clone()),
        frame_digest: None,
        stage: Some(reached.stage),
    })
}

/// The answer for a wait whose time is up when not even the scene could be
/// gathered (the target is held by another call, or is gone): still a
/// timeout — that is what happened — with the reason the rest is missing.
pub fn timed_out_without_scene(
    condition: &Condition,
    waited: Duration,
    why: &ApiError,
) -> ApiError {
    ApiError::new(
        ErrorCode::SysembleTimeout,
        format!(
            "waited {} s and did not see {}\n(where things stand could not be gathered: {})",
            waited.as_secs(),
            condition.described(),
            why.message.lines().next().unwrap_or("")
        ),
    )
}

/// The line of `text` in which the first `needle` begins.
pub fn line_with(text: &str, needle: &str) -> Option<String> {
    let at = text.find(needle)?;
    let start = text[..at].rfind('\n').map_or(0, |newline| newline + 1);
    let end = text[at..]
        .find('\n')
        .map_or(text.len(), |newline| at + newline);
    Some(text[start..end].trim_end_matches('\r').to_string())
}

/// Runs of blanks become one blank, and blanks at the ends go.
fn squeezed(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The first of the lines read off the screen that shows `needle`. On a
/// text screen blanks count as they are; text read off a picture is compared
/// with every run of blanks taken as one, since the reading does not
/// preserve spacing.
fn line_in(source: TextSource, lines: Vec<UiLine>, needle: &str) -> Option<(TextSource, String)> {
    match source {
        TextSource::Ocr => {
            let needle = squeezed(needle);
            lines
                .into_iter()
                .find(|line| squeezed(&line.text).contains(&needle))
                .map(|line| (source, line.text))
        }
        _ => lines
            .into_iter()
            .find(|line| line.text.contains(needle))
            .map(|line| (source, line.text)),
    }
}

impl Target<'_> {
    /// What can be told before the first round: whether this condition can
    /// be waited for on this target at all, and how long the wait lasts
    /// when the caller names no limit — for text a minute, for a stage what
    /// the definition allows a whole boot.
    pub fn wait_begin(&self, condition: &Condition) -> Result<Duration, ApiError> {
        let text_limit = Duration::from_secs(DEFAULT_TEXT_TIMEOUT_S);
        match condition {
            Condition::Serial(_) => Ok(text_limit),
            Condition::Stage(_) => {
                // Without rules no stage would ever be reached: say so
                // instead of waiting for the time to run out.
                built_in().map_err(|wrong| {
                    ApiError::internal(format!(
                        "the boot-stage rules of this build cannot be used: {wrong}"
                    ))
                })?;
                let Some(record) = self.record()? else {
                    return Err(self.no_target());
                };
                Ok(Duration::from_secs(record.boot_timeout_s))
            }
            Condition::Text(_) => {
                // No screen: refused before the driver is asked anything.
                let Some(record) = self.record()? else {
                    return Err(self.no_target());
                };
                if record.display {
                    Ok(text_limit)
                } else {
                    Err(ApiError::invalid(format!(
                        "the target of `{}` has no display (its definition says `display: false`), so no text can appear on its screen",
                        self.name
                    ))
                    .with_next("wait on the serial port instead: --serial"))
                }
            }
        }
    }

    fn stored_serial(&self, record: &TargetRecord) -> String {
        self.store
            .read_serial(record.boot, 0)
            .map(|raw| serial_text(&raw))
            .unwrap_or_default()
    }

    /// One round of a wait: bring the serial log up to date, look if the
    /// condition is about the screen, and say whether the condition holds.
    ///
    /// A target that has stopped ends the wait — but text that is in the
    /// serial log is found first, so that waiting for the last words of a
    /// target that then switches itself off succeeds. No picture this time,
    /// and a reading that failed, are "not seen yet".
    pub fn wait_round(
        &self,
        condition: &Condition,
        recognizer: &dyn Recognizer,
        last: &LastReading,
        state: &mut WaitState,
    ) -> Result<Option<Hit>, ApiError> {
        let Some((mut record, status)) = self.present()? else {
            return Err(self.no_target());
        };
        let fetched = self.fetch_serial(&mut record);
        if fetched.is_ok() {
            self.save(&record)?;
        }
        if let Condition::Serial(needle) = condition {
            if let Some(line) = line_with(&self.stored_serial(&record), needle) {
                return Ok(Some(Hit {
                    source: TextSource::Serial,
                    line: Some(line),
                    frame_digest: None,
                    stage: None,
                }));
            }
        }
        if !status.running {
            return Err(self.exited(&mut record));
        }
        fetched?;
        match condition {
            Condition::Serial(_) => Ok(None),
            Condition::Stage(wanted) => {
                // The serial output was tried against the rules as it was
                // fetched. Only when that did not get there is the screen
                // looked at — and read, if it is a picture.
                if let Some(hit) = stage_hit(&record, *wanted) {
                    return Ok(Some(hit));
                }
                if !record.display {
                    return Ok(None);
                }
                let Ok(seen) = self.try_look(&mut record)? else {
                    return Ok(None);
                };
                let read = self.reading(&mut record, &seen, recognizer, last)?;
                state.sight = Sight::of(read.0, &read.1, read.3.as_deref());
                state.seen = Some(seen);
                Ok(stage_hit(&record, *wanted))
            }
            Condition::Text(needle) => {
                let Ok(seen) = self.try_look(&mut record)? else {
                    return Ok(None);
                };
                let read = self.reading(&mut record, &seen, recognizer, last)?;
                state.sight = Sight::of(read.0, &read.1, read.3.as_deref());
                let hit = line_in(read.0, read.1, needle).map(|(source, line)| Hit {
                    source,
                    line: Some(line),
                    frame_digest: Some(seen.frame.sha256.clone()),
                    stage: None,
                });
                state.seen = Some(seen);
                Ok(hit)
            }
        }
    }

    /// The answer when the time is up: `SYSEMBLE_TIMEOUT`, with what there
    /// is to see — the stages reached, the end of the serial output, and
    /// what is on the screen — so that the caller need not ask three more
    /// times to find out where things stand.
    pub fn wait_timed_out(
        &self,
        condition: &Condition,
        waited: Duration,
        recognizer: &dyn Recognizer,
        last: &LastReading,
        state: &mut WaitState,
    ) -> ApiError {
        let mut message = format!(
            "waited {} s and did not see {}",
            waited.as_secs(),
            condition.described()
        );
        let record = self.record().ok().flatten();
        if let Some(record) = &record {
            let stages = if record.stages.is_empty() {
                "none observed".to_string()
            } else {
                record
                    .stages
                    .iter()
                    .map(|reached| {
                        let source = match reached.source {
                            TextSource::Serial => "serial",
                            TextSource::Textbuf => "textbuf",
                            TextSource::Ocr => "ocr",
                        };
                        format!("{} ({source})", reached.stage.as_str())
                    })
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            message.push_str(&format!("\n--- boot stages reached: {stages} ---"));
            let serial = self.stored_serial(record);
            let tail = last_lines(&serial, SCENE_SERIAL_LINES).trim_end();
            message.push_str(&format!(
                "\n--- the last {} line(s) of serial output ---",
                tail.lines().count()
            ));
            if !tail.is_empty() {
                message.push('\n');
                message.push_str(tail);
            }
        }
        if let Some(mut record) = record.filter(|record| record.display) {
            // The screen as it was looked at last; a wait that never looked
            // (it was waiting on the serial port) looks once now.
            if state.seen.is_none() {
                state.seen = self
                    .try_look(&mut record)
                    .ok()
                    .and_then(|looked| looked.ok());
            }
            match &state.seen {
                Some(seen) => {
                    let (source, lines, omitted, note) =
                        ui_lines(seen, recognizer, last, self.store.dir());
                    let source = match source {
                        TextSource::Textbuf => "the text buffer, exact",
                        TextSource::Ocr => "text recognition, approximate",
                        TextSource::Serial => "the serial port",
                    };
                    message.push_str(&format!("\n--- the screen (from {source}) ---"));
                    let shown: Vec<&str> = lines
                        .iter()
                        .map(|line| line.text.trim_end())
                        .filter(|line| !line.is_empty())
                        .collect();
                    if !shown.is_empty() {
                        message.push('\n');
                        message.push_str(&shown.join("\n"));
                    }
                    if omitted > 0 {
                        message.push_str(&format!("\n({omitted} more line(s) not shown)"));
                    }
                    if let Some(note) = note {
                        message.push_str(&format!("\n(the screen could not be read: {note})"));
                    }
                }
                None => message.push_str("\n--- the screen: no picture could be had ---"),
            }
        }
        ApiError::new(ErrorCode::SysembleTimeout, message).with_next(format!(
            "look at it: sysemble target ui {workspace}{named}; sysemble target serial {workspace}{named} --tail 50",
            workspace = self.name,
            named = self.store.name_option()
        ))
    }
}

/// How a wait ended without an answer for the caller.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WaitEnd {
    /// The answer is an error.
    Failed(ApiError),
    /// The time is up. An error too, by the answer `timed_out` made.
    OutOfTime(ApiError),
    /// The caller has gone; nothing more was done to the target.
    CallerGone,
}

/// Round after round until the condition holds, the time is up, a round
/// fails or the caller has gone.
///
/// `round` is one round under whatever lock the caller holds for it;
/// `timed_out` makes the answer for a wait whose time is up. `elapsed` and
/// `pause` are the clock, so that tests need not wait.
pub fn wait_loop(
    interval: Duration,
    limit: Duration,
    round: &mut dyn FnMut() -> Result<Option<Hit>, ApiError>,
    timed_out: &mut dyn FnMut(Duration) -> ApiError,
    still_wanted: &dyn Fn() -> bool,
    elapsed: &dyn Fn() -> Duration,
    pause: &dyn Fn(Duration),
) -> Result<TargetWaitResult, WaitEnd> {
    loop {
        if !still_wanted() {
            return Err(WaitEnd::CallerGone);
        }
        if let Some(hit) = round().map_err(WaitEnd::Failed)? {
            return Ok(TargetWaitResult {
                source: hit.source,
                line: hit.line,
                frame_digest: hit.frame_digest,
                stage: hit.stage,
                waited_ms: u64::try_from(elapsed().as_millis()).unwrap_or(u64::MAX),
            });
        }
        let waited = elapsed();
        if waited >= limit {
            return Err(WaitEnd::OutOfTime(timed_out(waited)));
        }
        // Never sleep past the limit: the last round comes at the limit.
        pause(interval.min(limit - waited));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::oplog::sha256_hex;
    use crate::target::fake::FakeTarget;
    use crate::target::launch::in_workspace;
    use crate::target::picture::Picture;
    use crate::target::recognize::{FakeRecognizer, Found};
    use crate::target::store::TargetStore;
    use std::cell::{Cell, RefCell};
    use std::path::PathBuf;

    const WITH_DISPLAY: &str =
        "apiVersion: sysemble.dev/target/v1\nimage: out/disk.img\narch: x86_64\n";
    const WITHOUT_DISPLAY: &str =
        "apiVersion: sysemble.dev/target/v1\nimage: out/disk.img\narch: x86_64\ndisplay: false\n";

    /// Something that happens to the target while a wait pauses.
    type Happening = Box<dyn Fn(&Bench)>;

    struct Bench {
        root: PathBuf,
        driver: FakeTarget,
        recognizer: FakeRecognizer,
        last: LastReading,
        clock: Cell<Duration>,
        /// What happens during each pause, in order.
        meanwhile: RefCell<Vec<Happening>>,
        pauses: RefCell<Vec<Duration>>,
        /// What the last wait saw of the screen last.
        sight: RefCell<Sight>,
    }

    impl Bench {
        fn new(tag: &str, definition: &str) -> Bench {
            let root = std::env::temp_dir().join(format!(
                "sysemble-target-wait-{tag}-{}-{:?}",
                std::process::id(),
                std::thread::current().id()
            ));
            let _ = std::fs::remove_dir_all(&root);
            let bench = Bench {
                root,
                driver: FakeTarget::new(),
                recognizer: FakeRecognizer::new(),
                last: LastReading::new(),
                clock: Cell::new(Duration::ZERO),
                meanwhile: RefCell::new(Vec::new()),
                pauses: RefCell::new(Vec::new()),
                sight: RefCell::new(Sight::Nothing),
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

        /// During the next pause that has nothing planned yet, do this.
        fn then(&self, what: impl Fn(&Bench) + 'static) {
            self.meanwhile.borrow_mut().push(Box::new(what));
        }

        fn show(&self, width: u32, height: u32, shade: u8) -> String {
            let picture =
                Picture::from_rgb(width, height, vec![shade; (width * height * 3) as usize])
                    .unwrap();
            let png = picture.encode();
            self.driver.show(width, height, &png);
            sha256_hex(&png)
        }

        /// The whole wait, on a clock that only moves when the wait pauses.
        fn wait(&self, condition: Condition, limit_s: u64) -> Result<TargetWaitResult, WaitEnd> {
            self.wait_while(condition, limit_s, &|| true)
        }

        fn wait_while(
            &self,
            condition: Condition,
            limit_s: u64,
            still_wanted: &dyn Fn() -> bool,
        ) -> Result<TargetWaitResult, WaitEnd> {
            self.clock.set(Duration::ZERO);
            self.pauses.borrow_mut().clear();
            let target = self.target();
            target.wait_begin(&condition).map_err(WaitEnd::Failed)?;
            let state = RefCell::new(WaitState::default());
            let end = wait_loop(
                condition.interval(),
                Duration::from_secs(limit_s),
                &mut || {
                    target.wait_round(
                        &condition,
                        &self.recognizer,
                        &self.last,
                        &mut state.borrow_mut(),
                    )
                },
                &mut |waited| {
                    target.wait_timed_out(
                        &condition,
                        waited,
                        &self.recognizer,
                        &self.last,
                        &mut state.borrow_mut(),
                    )
                },
                still_wanted,
                &|| self.clock.get(),
                &|pause| {
                    self.pauses.borrow_mut().push(pause);
                    self.clock.set(self.clock.get() + pause);
                    let next = {
                        let mut planned = self.meanwhile.borrow_mut();
                        (!planned.is_empty()).then(|| planned.remove(0))
                    };
                    if let Some(happens) = next {
                        happens(self);
                    }
                },
            );
            self.sight.replace(state.take().sight);
            end
        }
    }

    impl Drop for Bench {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    fn failed(end: Result<TargetWaitResult, WaitEnd>) -> ApiError {
        match end {
            Err(WaitEnd::Failed(error) | WaitEnd::OutOfTime(error)) => error,
            other => panic!("{other:?}"),
        }
    }

    fn serial(text: &str) -> Condition {
        Condition::Serial(text.to_string())
    }

    fn on_screen(text: &str) -> Condition {
        Condition::Text(text.to_string())
    }

    // -- the condition ----------------------------------------------------------

    #[test]
    fn exactly_one_condition_and_not_an_empty_one() {
        assert_eq!(
            Condition::from_params(Some("login:"), None, None),
            Ok(serial("login:"))
        );
        assert_eq!(
            Condition::from_params(None, Some("Install"), None),
            Ok(on_screen("Install"))
        );
        assert_eq!(
            Condition::from_params(None, None, Some(Stage::Login)),
            Ok(Condition::Stage(Stage::Login))
        );
        for (serial, text, stage) in [
            (None, None, None),
            (Some("a"), Some("b"), None),
            (Some("a"), None, Some(Stage::Login)),
            (None, Some("b"), Some(Stage::Login)),
            (Some("a"), Some("b"), Some(Stage::Login)),
            (Some(""), None, None),
            (None, Some(""), None),
            (None, Some("  \t"), None),
        ] {
            let error = Condition::from_params(serial, text, stage).unwrap_err();
            assert_eq!(error.code, ErrorCode::SysembleInvalidArgument);
        }
        // Blanks alone are a text one can wait for on a serial port.
        assert!(Condition::from_params(Some(" "), None, None).is_ok());
        assert_eq!(serial("x").interval(), SERIAL_INTERVAL);
        assert_eq!(on_screen("x").interval(), SCREEN_INTERVAL);
    }

    #[test]
    fn the_line_is_the_one_in_which_the_text_begins() {
        let text = "first\nsecond line here\nthird\n";
        assert_eq!(line_with(text, "second"), Some("second line here".into()));
        assert_eq!(line_with(text, "line"), Some("second line here".into()));
        assert_eq!(line_with(text, "first"), Some("first".into()));
        assert_eq!(line_with(text, "third"), Some("third".into()));
        // Across a line end: the line it begins in.
        assert_eq!(
            line_with(text, "here\nthi"),
            Some("second line here".into())
        );
        // Carriage returns are not part of the line.
        assert_eq!(
            line_with("a\r\nlogin: \r\n", "login:"),
            Some("login: ".into())
        );
        // No line end at all, and not there.
        assert_eq!(line_with("only", "nl"), Some("only".into()));
        assert_eq!(line_with(text, "fourth"), None);
        // Case matters.
        assert_eq!(line_with(text, "Second"), None);
    }

    // -- serial -----------------------------------------------------------------

    #[test]
    fn text_already_in_the_serial_log_is_found_at_once() {
        let bench = Bench::new("serial-there", WITH_DISPLAY);
        bench.driver.print_serial(b"booting\r\nhost login: \r\n");
        let hit = bench.wait(serial("login:"), 60).expect("hit");
        assert_eq!(hit.source, TextSource::Serial);
        assert_eq!(hit.line.as_deref(), Some("host login: "));
        assert_eq!((hit.frame_digest, hit.stage), (None, None));
        assert_eq!(hit.waited_ms, 0);
        assert!(bench.pauses.borrow().is_empty());
    }

    #[test]
    fn text_that_comes_later_is_found_when_it_comes_and_the_time_is_counted() {
        let bench = Bench::new("serial-later", WITH_DISPLAY);
        bench.driver.print_serial(b"booting\r\n");
        bench.then(|_| {});
        bench.then(|bench| bench.driver.print_serial(b"half a li"));
        bench.then(|bench| bench.driver.print_serial(b"ne and READY now\r\n"));
        let hit = bench.wait(serial("READY"), 60).expect("hit");
        assert_eq!(hit.line.as_deref(), Some("half a line and READY now"));
        assert_eq!(hit.waited_ms, 1500);
        assert_eq!(*bench.pauses.borrow(), vec![SERIAL_INTERVAL; 3]);
        // Colour codes around the text do not hide it.
        bench
            .driver
            .print_serial(b"\x1b[32m  OK  \x1b[0m Reached target\r\n");
        let hit = bench.wait(serial("OK   Reached"), 60).expect("hit");
        assert_eq!(hit.line.as_deref(), Some("  OK   Reached target"));
    }

    #[test]
    fn a_wait_on_the_serial_port_works_without_a_display() {
        let bench = Bench::new("serial-headless", WITHOUT_DISPLAY);
        bench.driver.print_serial(b"up\r\n");
        assert!(bench.wait(serial("up"), 5).is_ok());
        // And a timeout there has no screen to show.
        let error = failed(bench.wait(serial("never"), 2));
        assert_eq!(error.code, ErrorCode::SysembleTimeout);
        assert!(!error.message.contains("the screen"), "{}", error.message);
    }

    // -- screen -----------------------------------------------------------------

    #[test]
    fn text_on_a_text_screen_is_found_exactly_with_the_frame_it_was_on() {
        let bench = Bench::new("text-mode", WITH_DISPLAY);
        let digest = bench.show(720, 400, 0);
        bench
            .driver
            .show_text(&["GNU GRUB", "", "  Install  system"]);
        let hit = bench.wait(on_screen("Install  system"), 60).expect("hit");
        assert_eq!(hit.source, TextSource::Textbuf);
        assert_eq!(hit.line.as_deref(), Some("  Install  system"));
        assert_eq!(hit.frame_digest.as_deref(), Some(digest.as_str()));
        // Blanks count as they are on a text screen, and so does case.
        let error = failed(bench.wait(on_screen("Install system"), 2));
        assert_eq!(error.code, ErrorCode::SysembleTimeout);
        assert_eq!(
            failed(bench.wait(on_screen("install"), 2)).code,
            ErrorCode::SysembleTimeout
        );
        assert!(bench.recognizer.asked().is_empty());
    }

    #[test]
    fn text_on_a_graphical_screen_is_found_by_recognition_with_blanks_squeezed() {
        let bench = Bench::new("graphics", WITH_DISPLAY);
        let digest = bench.show(800, 600, 0);
        bench.recognizer.answer(
            &digest,
            Ok(vec![
                Found {
                    text: "Boot  menu".into(),
                    x: 10,
                    y: 10,
                    width: 100,
                    height: 20,
                },
                Found {
                    text: "Install   Debian".into(),
                    x: 10,
                    y: 50,
                    width: 100,
                    height: 20,
                },
            ]),
        );
        let hit = bench.wait(on_screen("Install Debian"), 60).expect("hit");
        assert_eq!(hit.source, TextSource::Ocr);
        assert_eq!(hit.line.as_deref(), Some("Install   Debian"));
        assert_eq!(hit.frame_digest.as_deref(), Some(digest.as_str()));
        // The frame did not change over three rounds: it was read once.
        let error = failed(bench.wait(on_screen("Rescue"), 2));
        assert_eq!(error.code, ErrorCode::SysembleTimeout);
        assert_eq!(bench.recognizer.asked(), std::slice::from_ref(&digest));
    }

    #[test]
    fn the_screen_is_looked_at_every_second_until_the_text_is_there() {
        let bench = Bench::new("screen-later", WITH_DISPLAY);
        // Nothing drawn yet: no picture is "not seen yet", not a failure.
        bench.then(|bench| {
            bench.show(720, 400, 0);
            bench.driver.show_text(&["loading"]);
        });
        bench.then(|bench| {
            bench.show(720, 400, 1);
            bench.driver.show_text(&["host login:"]);
        });
        let hit = bench.wait(on_screen("login:"), 60).expect("hit");
        assert_eq!(hit.waited_ms, 2000);
        assert_eq!(*bench.pauses.borrow(), vec![SCREEN_INTERVAL; 2]);
        assert_eq!(hit.line.as_deref(), Some("host login:"));
    }

    #[test]
    fn recognition_that_fails_is_not_seen_yet_and_the_wait_goes_on() {
        let bench = Bench::new("ocr-fails", WITH_DISPLAY);
        let digest = bench.show(800, 600, 0);
        bench
            .recognizer
            .answer(&digest, Err("out of time".to_string()));
        bench.then(|bench| {
            let digest = bench.show(800, 600, 9);
            bench.recognizer.answer(
                &digest,
                Ok(vec![Found {
                    text: "Welcome".into(),
                    x: 1,
                    y: 1,
                    width: 50,
                    height: 10,
                }]),
            );
        });
        let hit = bench.wait(on_screen("Welcome"), 60).expect("hit");
        assert_eq!(hit.source, TextSource::Ocr);
        assert_eq!(hit.waited_ms, 1000);
    }

    #[test]
    fn waiting_for_text_on_the_screen_of_a_target_without_one_is_refused_at_once() {
        let bench = Bench::new("no-display", WITHOUT_DISPLAY);
        let before = bench.driver.calls().len();
        let error = failed(bench.wait(on_screen("x"), 60));
        assert_eq!(error.code, ErrorCode::SysembleInvalidArgument);
        assert!(
            error.message.contains("display: false"),
            "{}",
            error.message
        );
        assert!(error.next.as_deref().unwrap_or("").contains("--serial"));
        assert_eq!(bench.driver.calls().len(), before, "the driver was asked");
        assert!(bench.pauses.borrow().is_empty());
    }

    // -- the ways a wait ends without the text -------------------------------------

    #[test]
    fn a_timeout_shows_where_things_stand() {
        let bench = Bench::new("timeout", WITH_DISPLAY);
        let mut printed = String::new();
        for n in 1..=25 {
            printed.push_str(&format!("boot line {n}\r\n"));
        }
        bench.driver.print_serial(printed.as_bytes());
        bench.show(720, 400, 0);
        bench.driver.show_text(&["GNU GRUB", "", "*Debian"]);
        let error = failed(bench.wait(serial("login:"), 3));
        assert_eq!(error.code, ErrorCode::SysembleTimeout);
        let message = &error.message;
        assert!(message.starts_with("waited 3 s and did not see \"login:\" on the serial port"));
        assert!(
            message.contains("boot stages reached: none observed"),
            "{message}"
        );
        assert!(
            message.contains("the last 20 line(s) of serial output"),
            "{message}"
        );
        assert!(message.contains("boot line 25"), "{message}");
        assert!(message.contains("boot line 6\n"), "{message}");
        assert!(!message.contains("boot line 5\n"), "{message}");
        // A wait on the serial port never looked; the screen is looked at
        // once for the answer.
        assert!(
            message.contains("the screen (from the text buffer, exact)"),
            "{message}"
        );
        assert!(message.contains("GNU GRUB\n*Debian"), "{message}");
        assert!(error
            .next
            .as_deref()
            .unwrap_or("")
            .contains("target ui dev"));
        // Rounds at 0, 0.5 … 3.0: the last one exactly at the limit.
        assert_eq!(bench.pauses.borrow().len(), 6);
        assert_eq!(bench.clock.get(), Duration::from_secs(3));
    }

    #[test]
    fn a_timeout_on_a_graphical_screen_shows_what_recognition_made_of_it() {
        let bench = Bench::new("timeout-graphics", WITH_DISPLAY);
        let digest = bench.show(800, 600, 0);
        bench.recognizer.answer(
            &digest,
            Ok(vec![Found {
                text: "Press any key".into(),
                x: 1,
                y: 1,
                width: 50,
                height: 10,
            }]),
        );
        let error = failed(bench.wait(on_screen("login:"), 2));
        let message = &error.message;
        assert!(
            message.contains("did not see \"login:\" on the screen"),
            "{message}"
        );
        assert!(
            message.contains("the last 0 line(s) of serial output"),
            "{message}"
        );
        assert!(
            message.contains("the screen (from text recognition, approximate) ---\nPress any key"),
            "{message}"
        );
        // Recognition unavailable: said so, and still a timeout.
        let other = bench.show(800, 600, 5);
        bench
            .recognizer
            .answer(&other, Err("this host has no text recognition".to_string()));
        let error = failed(bench.wait(on_screen("login:"), 1));
        assert_eq!(error.code, ErrorCode::SysembleTimeout);
        assert!(
            error
                .message
                .contains("(the screen could not be read: this host has no text recognition)"),
            "{}",
            error.message
        );
        // No picture at all.
        let bench = Bench::new("timeout-nothing", WITH_DISPLAY);
        let error = failed(bench.wait(on_screen("x"), 1));
        assert!(
            error.message.contains("no picture could be had"),
            "{}",
            error.message
        );
    }

    /// What was seen last says how much a wait in vain is worth.
    #[test]
    fn a_wait_remembers_what_it_saw_of_the_screen_last() {
        let in_vain = |bench: &Bench, condition: Condition| {
            let end = bench.wait(condition, 2);
            assert!(matches!(end, Err(WaitEnd::OutOfTime(_))), "{end:?}");
            bench.sight.borrow().clone()
        };
        let bench = Bench::new("sight", WITH_DISPLAY);
        // Not one round had a picture; the one look for the answer's scene
        // comes too late to count.
        assert_eq!(in_vain(&bench, on_screen("x")), Sight::Nothing);
        bench.show(720, 400, 0);
        bench.driver.show_text(&["GNU GRUB"]);
        assert_eq!(in_vain(&bench, on_screen("x")), Sight::Text);
        assert_eq!(in_vain(&bench, stage(Stage::Login)), Sight::Text);
        // The serial port was all that was asked about.
        assert_eq!(in_vain(&bench, serial("x")), Sight::Nothing);

        let bench = Bench::new("sight-picture", WITH_DISPLAY);
        let digest = bench.show(800, 600, 0);
        bench
            .recognizer
            .answer(&digest, Ok(one_line("Press any key")));
        let read = Sight::Picture(Ok(vec!["Press any key".to_string()]));
        assert_eq!(in_vain(&bench, on_screen("x")), read);
        assert_eq!(in_vain(&bench, stage(Stage::Login)), read);
        let digest = bench.show(800, 600, 5);
        bench
            .recognizer
            .answer(&digest, Err("no text recognition here".to_string()));
        assert_eq!(
            in_vain(&bench, on_screen("x")),
            Sight::Picture(Err("no text recognition here".to_string()))
        );
    }

    #[test]
    fn a_target_that_stops_ends_the_wait_with_its_exit_code_and_last_output() {
        let bench = Bench::new("exits", WITH_DISPLAY);
        bench.driver.print_serial(b"starting\r\n");
        bench.then(|bench| {
            bench.driver.print_serial(b"Kernel panic\r\n");
            bench.driver.exit_by_itself(1);
        });
        let error = failed(bench.wait(serial("login:"), 60));
        assert_eq!(error.code, ErrorCode::SysembleTargetExited);
        assert!(error.message.contains("exit code 1"), "{}", error.message);
        assert!(error.message.contains("Kernel panic"), "{}", error.message);
        assert_eq!(bench.pauses.borrow().len(), 1);
        // Stopped from the start: the same, at once, for both conditions.
        for condition in [serial("login:"), on_screen("login:")] {
            let error = failed(bench.wait(condition, 60));
            assert_eq!(error.code, ErrorCode::SysembleTargetExited);
            assert!(bench.pauses.borrow().is_empty());
        }
    }

    #[test]
    fn the_last_words_of_a_target_that_switches_itself_off_are_still_found() {
        let bench = Bench::new("last-words", WITH_DISPLAY);
        bench.then(|bench| {
            bench.driver.print_serial(b"reboot: Power down\r\n");
            bench.driver.exit_by_itself(0);
        });
        let hit = bench.wait(serial("Power down"), 60).expect("hit");
        assert_eq!(hit.line.as_deref(), Some("reboot: Power down"));
        // And again afterwards, with the target stopped: the log is there.
        assert!(bench.wait(serial("Power down"), 60).is_ok());
    }

    #[test]
    fn no_target_ends_the_wait_and_so_does_one_that_vanishes() {
        let bench = Bench::new("vanishes", WITH_DISPLAY);
        bench.then(|bench| bench.driver.vanish());
        let error = failed(bench.wait(serial("x"), 60));
        assert_eq!(error.code, ErrorCode::SysembleNotFound);
        for condition in [serial("x"), on_screen("x")] {
            assert_eq!(
                failed(bench.wait(condition, 60)).code,
                ErrorCode::SysembleNotFound
            );
        }
    }

    #[test]
    fn a_caller_that_has_gone_ends_the_wait_and_the_target_is_left_alone() {
        let bench = Bench::new("gone", WITH_DISPLAY);
        let rounds = Cell::new(0);
        let end = bench.wait_while(serial("never"), 60, &|| {
            rounds.set(rounds.get() + 1);
            rounds.get() <= 3
        });
        assert_eq!(end, Err(WaitEnd::CallerGone));
        assert_eq!(bench.pauses.borrow().len(), 3);
        // Gone before the first round: the target is not even asked.
        let before = bench.driver.calls().len();
        assert_eq!(
            bench.wait_while(serial("never"), 60, &|| false),
            Err(WaitEnd::CallerGone)
        );
        assert_eq!(bench.driver.calls().len(), before);
    }

    // -- stages -----------------------------------------------------------------

    fn stage(stage: Stage) -> Condition {
        Condition::Stage(stage)
    }

    fn one_line(text: &str) -> Vec<Found> {
        vec![Found {
            text: text.into(),
            x: 10,
            y: 10,
            width: 100,
            height: 20,
        }]
    }

    #[test]
    fn a_stage_is_reached_when_the_serial_port_says_so() {
        let bench = Bench::new("stage-serial", WITH_DISPLAY);
        bench.driver.print_serial(b"BdsDxe: loading Boot0001\r\n");
        bench.then(|_| {});
        // A line is tried again once the rest of it has come.
        bench.then(|bench| bench.driver.print_serial(b"[    0.000000] Linux ver"));
        bench.then(|bench| bench.driver.print_serial(b"sion 6.1.0 (x)\r\n"));
        let hit = bench.wait(stage(Stage::Kernel), 60).expect("hit");
        assert_eq!(hit.stage, Some(Stage::Kernel));
        assert_eq!(hit.source, TextSource::Serial);
        assert_eq!(
            hit.line.as_deref(),
            Some("[    0.000000] Linux version 6.1.0 (x)")
        );
        assert_eq!(hit.frame_digest, None);
        assert_eq!(hit.waited_ms, 3000);
        assert_eq!(*bench.pauses.borrow(), vec![SCREEN_INTERVAL; 3]);
        let record = bench.target().record().unwrap().unwrap();
        let reached: Vec<(Stage, &str)> = record
            .stages
            .iter()
            .map(|reached| (reached.stage, reached.rule.as_str()))
            .collect();
        assert_eq!(
            reached,
            [
                (Stage::Firmware, "firmware-uefi-boot-manager"),
                (Stage::Kernel, "kernel-banner"),
            ]
        );
        // Reached already: at once, and the earlier stage too.
        for earlier in [Stage::Kernel, Stage::Firmware] {
            let hit = bench.wait(stage(earlier), 60).expect("hit");
            assert_eq!(hit.stage, Some(earlier));
            assert_eq!(hit.waited_ms, 0);
            assert!(bench.pauses.borrow().is_empty());
        }
    }

    #[test]
    fn a_stage_that_was_passed_unseen_is_answered_for_by_the_next_one_seen() {
        let bench = Bench::new("stage-skipped", WITHOUT_DISPLAY);
        bench.driver.print_serial(b"\r\nhost login: ");
        for wanted in [Stage::Firmware, Stage::Kernel, Stage::Init, Stage::Login] {
            let hit = bench.wait(stage(wanted), 60).expect("hit");
            assert_eq!(hit.stage, Some(Stage::Login), "{wanted:?}");
            assert_eq!(hit.source, TextSource::Serial);
            assert_eq!(hit.line.as_deref(), Some("host login:"));
        }
        // Without a display nobody asks for a picture.
        assert!(!bench.driver.calls().iter().any(|call| call == "frame"));
        // A kernel line that comes after is not a stage reached late.
        bench.driver.print_serial(b"\r\nLinux version 6\r\n");
        let hit = bench.wait(stage(Stage::Kernel), 60).expect("hit");
        assert_eq!(hit.stage, Some(Stage::Login));
        assert_eq!(bench.target().record().unwrap().unwrap().stages.len(), 1);
    }

    #[test]
    fn a_stage_is_reached_when_a_text_screen_says_so_exactly() {
        let bench = Bench::new("stage-textbuf", WITH_DISPLAY);
        bench.then(|bench| {
            bench.show(720, 400, 0);
            bench
                .driver
                .show_text(&["Debian GNU/Linux 12 host tty1", "", "host login:"]);
        });
        let hit = bench.wait(stage(Stage::Login), 60).expect("hit");
        assert_eq!(hit.stage, Some(Stage::Login));
        assert_eq!(hit.source, TextSource::Textbuf);
        assert_eq!(hit.line.as_deref(), Some("host login:"));
        assert_eq!(hit.waited_ms, 1000);
        assert!(bench.recognizer.asked().is_empty());
    }

    #[test]
    fn a_stage_read_off_a_picture_is_approximate_until_the_serial_port_agrees() {
        let bench = Bench::new("stage-ocr", WITH_DISPLAY);
        let digest = bench.show(800, 600, 0);
        bench
            .recognizer
            .answer(&digest, Ok(one_line("host   login:")));
        let hit = bench.wait(stage(Stage::Login), 60).expect("hit");
        assert_eq!(hit.source, TextSource::Ocr);
        assert_eq!(hit.stage, Some(Stage::Login));
        assert_eq!(hit.frame_digest, None);
        let first = bench.target().record().unwrap().unwrap().stages[0].clone();
        assert_eq!(first.rule, "login-prompt-screen");
        // The same prompt on the serial port: exact evidence, same moment.
        bench.driver.print_serial(b"host login: ");
        let hit = bench.wait(stage(Stage::Login), 60).expect("hit");
        assert_eq!(hit.source, TextSource::Serial);
        let now = bench.target().record().unwrap().unwrap().stages[0].clone();
        assert_eq!((now.rule.as_str(), &now.at), ("login-prompt", &first.at));
    }

    #[test]
    fn a_stopped_target_ends_a_wait_for_a_stage_even_one_it_had_reached() {
        let bench = Bench::new("stage-stopped", WITH_DISPLAY);
        bench.driver.print_serial(b"host login: ");
        bench.driver.exit_by_itself(0);
        let error = failed(bench.wait(stage(Stage::Login), 60));
        assert_eq!(error.code, ErrorCode::SysembleTargetExited);
        // What it had reached is still on record.
        let record = bench.target().record().unwrap().unwrap();
        assert_eq!(record.stages[0].stage, Stage::Login);
    }

    #[test]
    fn a_stage_that_does_not_come_is_a_timeout_that_says_how_far_it_got() {
        // An empty disk: the firmware speaks, nothing else ever does.
        let bench = Bench::new("stage-timeout", WITH_DISPLAY);
        bench.driver.print_serial(
            b"BdsDxe: failed to load Boot0001 \"UEFI Misc Device\": Not Found\r\n>>Start PXE over IPv4.\r\n",
        );
        let error = failed(bench.wait(stage(Stage::Bootloader), 60));
        assert_eq!(error.code, ErrorCode::SysembleTimeout);
        assert!(
            error
                .message
                .starts_with("waited 60 s and did not see the boot stage `bootloader`\n"),
            "{}",
            error.message
        );
        assert!(
            error
                .message
                .contains("--- boot stages reached: firmware (serial) ---"),
            "{}",
            error.message
        );
        assert!(error.message.contains(">>Start PXE over IPv4."));
        assert_eq!(bench.pauses.borrow().len(), 60);
        // Nothing at all on the serial port: none observed.
        let silent = Bench::new("stage-silent", WITHOUT_DISPLAY);
        let error = failed(silent.wait(stage(Stage::Bootloader), 3));
        assert!(
            error
                .message
                .contains("--- boot stages reached: none observed ---"),
            "{}",
            error.message
        );
    }

    #[test]
    fn without_a_limit_a_stage_is_waited_for_as_long_as_the_definition_allows_a_boot() {
        let bench = Bench::new("stage-default", WITH_DISPLAY);
        let target = bench.target();
        assert_eq!(
            target.wait_begin(&stage(Stage::Login)),
            Ok(Duration::from_secs(300))
        );
        assert_eq!(
            target.wait_begin(&serial("x")),
            Ok(Duration::from_secs(DEFAULT_TEXT_TIMEOUT_S))
        );
        assert_eq!(
            target.wait_begin(&on_screen("x")),
            Ok(Duration::from_secs(DEFAULT_TEXT_TIMEOUT_S))
        );
        let brief = Bench::new(
            "stage-brief",
            &format!("{WITHOUT_DISPLAY}boot_timeout_s: 45\n"),
        );
        assert_eq!(
            brief.target().wait_begin(&stage(Stage::Login)),
            Ok(Duration::from_secs(45))
        );
        // No target: said before any round.
        brief.target().down(false).unwrap();
        assert_eq!(
            brief
                .target()
                .wait_begin(&stage(Stage::Login))
                .unwrap_err()
                .code,
            ErrorCode::SysembleNotFound
        );
    }

    #[test]
    fn waiting_for_text_notices_stages_on_the_way() {
        let bench = Bench::new("stage-by-the-way", WITH_DISPLAY);
        bench.driver.print_serial(b"Linux version 6\r\nstarted\r\n");
        bench.wait(serial("started"), 60).expect("hit");
        let record = bench.target().record().unwrap().unwrap();
        assert_eq!(record.stages[0].stage, Stage::Kernel);
        // And reading the screen for a text does the same for its lines.
        let digest = bench.show(800, 600, 0);
        bench
            .recognizer
            .answer(&digest, Ok(one_line("host login:")));
        bench.wait(on_screen("host"), 60).expect("hit");
        let record = bench.target().record().unwrap().unwrap();
        assert_eq!(
            record
                .stages
                .last()
                .map(|reached| (reached.stage, reached.source)),
            Some((Stage::Login, TextSource::Ocr))
        );
    }

    #[test]
    fn a_timeout_whose_scene_cannot_be_gathered_is_still_a_timeout() {
        let busy = ApiError::new(
            ErrorCode::SysembleBusy,
            "another target operation is in progress in workspace `dev`\nsecond line",
        );
        let error = timed_out_without_scene(&serial("login:"), Duration::from_secs(60), &busy);
        assert_eq!(error.code, ErrorCode::SysembleTimeout);
        assert!(error
            .message
            .starts_with("waited 60 s and did not see \"login:\" on the serial port"));
        assert!(error
            .message
            .contains("another target operation is in progress"));
        assert!(!error.message.contains("second line"));
    }

    #[test]
    fn the_last_pause_is_cut_so_that_the_last_round_is_at_the_limit() {
        let rounds = Cell::new(0);
        let clock = Cell::new(Duration::ZERO);
        let pauses = RefCell::new(Vec::new());
        let end = wait_loop(
            Duration::from_secs(1),
            Duration::from_millis(2500),
            &mut || {
                rounds.set(rounds.get() + 1);
                Ok(None)
            },
            &mut |waited| ApiError::new(ErrorCode::SysembleTimeout, format!("{waited:?}")),
            &|| true,
            &|| clock.get(),
            &|pause| {
                pauses.borrow_mut().push(pause);
                clock.set(clock.get() + pause);
            },
        );
        assert_eq!(
            *pauses.borrow(),
            [
                Duration::from_secs(1),
                Duration::from_secs(1),
                Duration::from_millis(500)
            ]
        );
        assert_eq!(rounds.get(), 4);
        assert_eq!(failed(end).message, "2.5s");
    }
}
