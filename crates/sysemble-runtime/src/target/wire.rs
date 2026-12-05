//! Reading what `sysemble-guest target …` prints (design 0008 §4.1, §5.2).
//!
//! The tool runs inside a workspace where the agent is root, so nothing it
//! prints is believed as it stands. An answer is accepted only when it is one
//! line of JSON of the documented shape with every number in range; anything
//! else is [`DriverErrorKind::Malformed`], and the text that was received is
//! not repeated in that error. Text the tool passes on (a message, the
//! emulator's command line) is cut to length and stripped of control
//! characters before it goes anywhere.

use serde::Deserialize;
use serde_json::Value;
use sysemble_api::is_target_checkpoint_id;

use std::time::Duration;

use super::driver::{
    DownReport, DriverError, DriverErrorKind, EmulatorInfo, ExecReport, ExitBy, ExitInfo, Loaded,
    Moved, PresentStatus, Probed, ProbedKind, Saved, SavedFile, StatusReport, UpReport, Was,
    COPY_MAX, DIFF_REPORT_MAX, OUTPUT_MAX, SAVE_FILES_MAX, SERIAL_READ_MAX,
};
use super::launch::HOST_SSH_PORT;

/// Most bytes of standard output that are looked at.
pub const STDOUT_MAX: usize = 64 * 1024;
/// Limits on text passed on from the tool.
pub const MESSAGE_MAX_CHARS: usize = 2000;
pub const STDERR_TAIL_LINES: usize = 20;
pub const STDERR_LINE_MAX_BYTES: usize = 400;
pub const ARGV_MAX_ITEMS: usize = 256;
pub const ARGV_ITEM_MAX_BYTES: usize = 4096;
pub const SHORT_TEXT_MAX_BYTES: usize = 256;
/// Limits on what a frame may claim to be.
pub const DIMENSION_MAX: u32 = 4096;
pub const FRAME_MAX_BYTES: u64 = 32 * 1024 * 1024;
/// The text buffer is always exactly this: 80 × 25 cells of two bytes.
pub const TEXTBUF_COLS: u32 = 80;
pub const TEXTBUF_ROWS: u32 = 25;
pub const TEXTBUF_BYTES: u64 = 4000;
/// More save points than this is not a list the tool would print.
pub const SAVES_MAX: usize = 1000;

/// The one JSON object the tool printed.
///
/// `Ok` is the object of a successful call (exit code 0). `Err` is either an
/// error the tool reported in the documented form — its kind, a cleaned
/// message, and for the two kinds that have them the extra fields — or
/// [`DriverErrorKind::Malformed`].
pub fn read_answer(exit_code: i32, stdout: &[u8]) -> Result<Value, DriverError> {
    if stdout.len() > STDOUT_MAX {
        return Err(DriverError::malformed("more output than an answer has"));
    }
    let text = std::str::from_utf8(stdout)
        .map_err(|_| DriverError::malformed("the output is not UTF-8"))?;
    let line = text.strip_suffix('\n').unwrap_or(text);
    if line.is_empty() || line.contains('\n') || line.contains('\r') {
        return Err(DriverError::malformed("the output is not exactly one line"));
    }
    let value: Value =
        serde_json::from_str(line).map_err(|_| DriverError::malformed("the output is not JSON"))?;
    if !value.is_object() {
        return Err(DriverError::malformed("the output is not a JSON object"));
    }
    let error = value.get("error");
    match (exit_code, error) {
        (0, None) => Ok(value),
        (0, Some(_)) => Err(DriverError::malformed("an error with exit code 0")),
        (_, None) => Err(DriverError::malformed(format!(
            "exit code {exit_code} without an error"
        ))),
        (_, Some(error)) => Err(reported_error(exit_code, error)),
    }
}

fn reported_error(exit_code: i32, error: &Value) -> DriverError {
    #[derive(Deserialize)]
    struct WireError {
        code: String,
        message: String,
        #[serde(default)]
        stderr_tail: Option<Vec<String>>,
        #[serde(default)]
        sent: Option<u32>,
    }
    let Ok(wire) = WireError::deserialize(error) else {
        return DriverError::malformed("an error without a code and a message");
    };
    let Some(kind) = DriverErrorKind::from_wire(&wire.code, exit_code) else {
        return DriverError::malformed("an error code and exit code that do not go together");
    };
    let mut result = DriverError::new(kind, clean_chars(&wire.message, MESSAGE_MAX_CHARS));
    if kind == DriverErrorKind::StartFailed {
        result.stderr_tail = wire
            .stderr_tail
            .unwrap_or_default()
            .iter()
            .rev()
            .take(STDERR_TAIL_LINES)
            .rev()
            .map(|line| clean_bytes(line, STDERR_LINE_MAX_BYTES))
            .collect();
    }
    // How far it got: keys that had gone out before one was refused, or
    // serial input the target had taken before the time ran out.
    if matches!(kind, DriverErrorKind::Invalid | DriverErrorKind::Timeout) {
        result.sent = wire.sent;
    }
    result
}

/// `text` without control characters and at most `max_chars` characters long.
pub fn clean_chars(text: &str, max_chars: usize) -> String {
    text.chars()
        .take(max_chars)
        .map(|character| {
            if character.is_control() {
                '\u{fffd}'
            } else {
                character
            }
        })
        .collect()
}

/// `text` without control characters and at most `max_bytes` bytes long,
/// never cut inside a character.
pub fn clean_bytes(text: &str, max_bytes: usize) -> String {
    let mut out = String::new();
    for character in text.chars() {
        let character = if character.is_control() {
            '\u{fffd}'
        } else {
            character
        };
        if out.len() + character.len_utf8() > max_bytes {
            break;
        }
        out.push(character);
    }
    out
}

/// UTC, millisecond precision: `2026-12-04T06:00:00.000Z`.
pub fn is_wire_time(text: &str) -> bool {
    let bytes = text.as_bytes();
    const SHAPE: &[u8; 24] = b"dddd-dd-ddTdd:dd:dd.dddZ";
    bytes.len() == SHAPE.len()
        && bytes
            .iter()
            .zip(SHAPE.iter())
            .all(|(byte, shape)| match shape {
                b'd' => byte.is_ascii_digit(),
                other => byte == other,
            })
}

/// 64 lowercase hexadecimal digits.
pub fn is_sha256(text: &str) -> bool {
    text.len() == 64
        && text
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn shaped<T: for<'de> Deserialize<'de>>(value: Value, what: &str) -> Result<T, DriverError> {
    serde_json::from_value(value)
        .map_err(|_| DriverError::malformed(format!("the answer of `{what}` has the wrong shape")))
}

fn time(text: String, what: &str) -> Result<String, DriverError> {
    if is_wire_time(&text) {
        Ok(text)
    } else {
        Err(DriverError::malformed(format!("`{what}` is not a time")))
    }
}

fn optional_time(text: Option<String>) -> Option<String> {
    // A time that is not in the agreed form is treated as not given.
    text.filter(|text| is_wire_time(text))
}

fn ssh_port(port: Option<u32>) -> Result<Option<u16>, DriverError> {
    match port {
        None => Ok(None),
        Some(port) if port == u32::from(HOST_SSH_PORT) => Ok(Some(HOST_SSH_PORT)),
        Some(_) => Err(DriverError::malformed(
            "an SSH port other than the agreed one",
        )),
    }
}

fn boot(boot: u32) -> Result<u32, DriverError> {
    if boot >= 1 {
        Ok(boot)
    } else {
        Err(DriverError::malformed("a boot count below 1"))
    }
}

#[derive(Deserialize)]
struct WireExit {
    code: Option<i32>,
    signal: Option<i32>,
    by: String,
}

fn exit_info(wire: WireExit) -> Result<ExitInfo, DriverError> {
    let by = match wire.by.as_str() {
        "self" => ExitBy::Itself,
        "down" => ExitBy::Down,
        "cut" => ExitBy::Cut,
        "unknown" => ExitBy::Unknown,
        _ => return Err(DriverError::malformed("an unknown cause of exit")),
    };
    let consistent = match by {
        ExitBy::Unknown => wire.code.is_none() && wire.signal.is_none(),
        _ => wire.code.is_some() != wire.signal.is_some(),
    };
    if !consistent {
        return Err(DriverError::malformed(
            "an exit that has both or neither of a code and a signal",
        ));
    }
    Ok(ExitInfo {
        code: wire.code,
        signal: wire.signal,
        by,
    })
}

/// The answer of `up` (new or resumed).
pub fn up_report(value: Value) -> Result<UpReport, DriverError> {
    #[derive(Deserialize)]
    struct WireEmulator {
        binary: String,
        version: String,
        machine: String,
        accel: String,
        argv: Vec<String>,
    }
    #[derive(Deserialize)]
    struct WireUp {
        state: String,
        boot: u32,
        pid: u32,
        started_at: String,
        emulator: WireEmulator,
        ssh_port: Option<u32>,
    }
    let wire: WireUp = shaped(value, "up")?;
    if wire.state != "running" {
        return Err(DriverError::malformed(
            "`up` succeeded without a running target",
        ));
    }
    if wire.pid == 0 {
        return Err(DriverError::malformed("a process number of 0"));
    }
    Ok(UpReport {
        boot: boot(wire.boot)?,
        pid: wire.pid,
        started_at: time(wire.started_at, "started_at")?,
        emulator: EmulatorInfo {
            binary: clean_bytes(&wire.emulator.binary, SHORT_TEXT_MAX_BYTES),
            version: clean_bytes(&wire.emulator.version, SHORT_TEXT_MAX_BYTES),
            machine: clean_bytes(&wire.emulator.machine, SHORT_TEXT_MAX_BYTES),
            accel: clean_bytes(&wire.emulator.accel, SHORT_TEXT_MAX_BYTES),
            argv: wire
                .emulator
                .argv
                .iter()
                .take(ARGV_MAX_ITEMS)
                .map(|item| clean_bytes(item, ARGV_ITEM_MAX_BYTES))
                .collect(),
        },
        ssh_port: ssh_port(wire.ssh_port)?,
    })
}

/// The answer of `status`.
pub fn status_report(value: Value) -> Result<StatusReport, DriverError> {
    #[derive(Deserialize)]
    struct WireStatus {
        state: String,
        boot: Option<u32>,
        pid: Option<u32>,
        started_at: Option<String>,
        stopped_at: Option<String>,
        exit: Option<WireExit>,
        serial_bytes: Option<u64>,
        ssh_port: Option<u32>,
        saves: Option<Vec<String>>,
    }
    let wire: WireStatus = shaped(value, "status")?;
    let running = match wire.state.as_str() {
        "absent" => return Ok(StatusReport::Absent),
        "running" => true,
        "stopped" => false,
        _ => return Err(DriverError::malformed("an unknown state")),
    };
    let missing = || DriverError::malformed("a `status` answer with a field missing");
    let exit = wire.exit.map(exit_info).transpose()?;
    if running != exit.is_none() {
        return Err(DriverError::malformed(
            "a running target with an exit, or a stopped one without",
        ));
    }
    if running && wire.pid.is_none_or(|pid| pid == 0) {
        return Err(DriverError::malformed("a running target without a process"));
    }
    let saves = wire.saves.ok_or_else(missing)?;
    if saves.len() > SAVES_MAX || !saves.iter().all(|save| is_target_checkpoint_id(save)) {
        return Err(DriverError::malformed(
            "a list of save points that is not one",
        ));
    }
    Ok(StatusReport::Present(PresentStatus {
        running,
        boot: boot(wire.boot.ok_or_else(missing)?)?,
        pid: wire.pid,
        started_at: time(wire.started_at.ok_or_else(missing)?, "started_at")?,
        stopped_at: optional_time(wire.stopped_at),
        exit,
        serial_bytes: wire.serial_bytes.ok_or_else(missing)?,
        ssh_port: ssh_port(wire.ssh_port)?,
        saves,
    }))
}

/// The answer of `down`. `keep` is what was asked for.
pub fn down_report(value: Value, keep: bool) -> Result<DownReport, DriverError> {
    #[derive(Deserialize)]
    struct WireDown {
        state: String,
        was: String,
        exit: Option<WireExit>,
    }
    let wire: WireDown = shaped(value, "down")?;
    let was = match wire.was.as_str() {
        "running" => Was::Running,
        "stopped" => Was::Stopped,
        "absent" => Was::Absent,
        _ => return Err(DriverError::malformed("an unknown earlier state")),
    };
    let now_absent = match wire.state.as_str() {
        "absent" => true,
        "stopped" => false,
        _ => return Err(DriverError::malformed("an unknown state after `down`")),
    };
    let exit = wire.exit.map(exit_info).transpose()?;
    // Without --keep nothing may be left; with it, a target that existed is
    // left stopped and one that did not exist is still not there.
    let consistent = if keep {
        now_absent == (was == Was::Absent)
    } else {
        now_absent
    };
    // A target this call stopped always has an exit; one that was already
    // stopped may have none on record (its hosting machine was restarted
    // under it), and the tool then says `null` (design 0008 §4.4).
    if !consistent || (!now_absent && was == Was::Running && exit.is_none()) {
        return Err(DriverError::malformed(
            "a `down` answer that does not fit what was asked",
        ));
    }
    Ok(DownReport {
        now_absent,
        was,
        exit: if now_absent { None } else { exit },
    })
}

/// What `serial` says about the file it wrote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SerialHeader {
    pub boot: u32,
    pub since: u64,
    pub next: u64,
    pub size: u64,
    pub bytes: u64,
    pub sha256: String,
}

/// The answer of `serial`, checked against what was asked.
pub fn serial_header(
    value: Value,
    asked_since: u64,
    asked_max: u64,
) -> Result<SerialHeader, DriverError> {
    #[derive(Deserialize)]
    struct WireSerial {
        boot: u32,
        since: u64,
        next: u64,
        size: u64,
        bytes: u64,
        sha256: String,
    }
    let wire: WireSerial = shaped(value, "serial")?;
    // Asking from beyond the end is answered with nothing and the end.
    let start = asked_since.min(wire.size);
    let consistent = wire.since == asked_since
        && wire.next <= wire.size
        && start.checked_add(wire.bytes) == Some(wire.next)
        && wire.bytes <= asked_max.min(SERIAL_READ_MAX)
        && is_sha256(&wire.sha256);
    if !consistent {
        return Err(DriverError::malformed(
            "offsets of `serial` that do not add up",
        ));
    }
    Ok(SerialHeader {
        boot: boot(wire.boot)?,
        since: wire.since,
        next: wire.next,
        size: wire.size,
        bytes: wire.bytes,
        sha256: wire.sha256,
    })
}

/// What `frame` says about the picture it wrote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrameHeader {
    pub width: u32,
    pub height: u32,
    pub bytes: u64,
    pub sha256: String,
    pub taken_at: String,
}

/// The answer of `frame`.
pub fn frame_header(value: Value) -> Result<FrameHeader, DriverError> {
    #[derive(Deserialize)]
    struct WireFrame {
        width: u32,
        height: u32,
        bytes: u64,
        sha256: String,
        taken_at: String,
    }
    let wire: WireFrame = shaped(value, "frame")?;
    let in_range = (1..=DIMENSION_MAX).contains(&wire.width)
        && (1..=DIMENSION_MAX).contains(&wire.height)
        && (1..=FRAME_MAX_BYTES).contains(&wire.bytes)
        && is_sha256(&wire.sha256);
    if !in_range {
        return Err(DriverError::malformed(
            "a frame outside what a frame can be",
        ));
    }
    Ok(FrameHeader {
        width: wire.width,
        height: wire.height,
        bytes: wire.bytes,
        sha256: wire.sha256,
        taken_at: time(wire.taken_at, "taken_at")?,
    })
}

/// What `textbuf` says about the file it wrote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextbufHeader {
    pub sha256: String,
    pub taken_at: String,
}

/// The answer of `textbuf`: always 80 × 25 cells, 4000 bytes.
pub fn textbuf_header(value: Value) -> Result<TextbufHeader, DriverError> {
    #[derive(Deserialize)]
    struct WireTextbuf {
        cols: u32,
        rows: u32,
        bytes: u64,
        sha256: String,
        taken_at: String,
    }
    let wire: WireTextbuf = shaped(value, "textbuf")?;
    if wire.cols != TEXTBUF_COLS
        || wire.rows != TEXTBUF_ROWS
        || wire.bytes != TEXTBUF_BYTES
        || !is_sha256(&wire.sha256)
    {
        return Err(DriverError::malformed("a text buffer of the wrong size"));
    }
    Ok(TextbufHeader {
        sha256: wire.sha256,
        taken_at: time(wire.taken_at, "taken_at")?,
    })
}

/// The answer of `keys`: how many went out, never more than were handed over.
pub fn keys_sent(value: Value, offered: usize) -> Result<u32, DriverError> {
    #[derive(Deserialize)]
    struct WireKeys {
        sent: u32,
    }
    let wire: WireKeys = shaped(value, "keys")?;
    if wire.sent as usize > offered {
        return Err(DriverError::malformed(
            "more keys sent than were handed over",
        ));
    }
    Ok(wire.sent)
}

/// The answer of `serial-write`.
pub fn serial_written(value: Value, offered: usize) -> Result<u64, DriverError> {
    #[derive(Deserialize)]
    struct WireWritten {
        bytes: u64,
    }
    let wire: WireWritten = shaped(value, "serial-write")?;
    if wire.bytes > offered as u64 {
        return Err(DriverError::malformed(
            "more bytes written than were handed over",
        ));
    }
    Ok(wire.bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const SHA: &str = "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08";
    const TIME: &str = "2026-12-04T06:00:00.000Z";

    fn line(value: &Value) -> Vec<u8> {
        format!("{value}\n").into_bytes()
    }

    fn malformed<T: std::fmt::Debug>(result: Result<T, DriverError>) {
        match result {
            Err(error) => assert_eq!(error.kind, DriverErrorKind::Malformed, "{error:?}"),
            Ok(value) => panic!("accepted: {value:?}"),
        }
    }

    #[test]
    fn an_answer_is_one_line_of_json_object_and_nothing_else() {
        let ok = json!({"sent": 3});
        assert_eq!(read_answer(0, &line(&ok)).unwrap(), ok);
        // The final newline is optional.
        assert_eq!(read_answer(0, ok.to_string().as_bytes()).unwrap(), ok);
        for bad in [
            &b""[..],
            b"\n",
            b"{\"sent\":3}\n{\"sent\":4}\n",
            b"{\"sent\":3}\r\n",
            b"not json\n",
            b"[1,2]\n",
            b"3\n",
            b"{\"sent\":\xff}\n",
        ] {
            malformed(read_answer(0, bad));
        }
        let mut long = vec![b' '; STDOUT_MAX];
        long.extend_from_slice(b"{}");
        malformed(read_answer(0, &long));
    }

    #[test]
    fn what_was_received_is_not_repeated_in_the_refusal() {
        let error = read_answer(0, b"SECRET-LOOKING-TEXT\n").unwrap_err();
        assert!(!error.message.contains("SECRET"), "{}", error.message);
    }

    #[test]
    fn an_error_needs_a_code_and_an_exit_code_that_agree() {
        let busy = json!({"error": {"code": "busy", "message": "another call holds the lock"}});
        let error = read_answer(26, &line(&busy)).unwrap_err();
        assert_eq!(error.kind, DriverErrorKind::Busy);
        assert_eq!(error.message, "another call holds the lock");
        malformed(read_answer(27, &line(&busy)));
        malformed(read_answer(0, &line(&busy)));
        malformed(read_answer(26, &line(&json!({"sent": 1}))));
        malformed(read_answer(26, &line(&json!({"error": {"code": "busy"}}))));
        malformed(read_answer(26, &line(&json!({"error": "busy"}))));
        malformed(read_answer(
            1,
            &line(&json!({"error": {"code": "malformed", "message": "x"}})),
        ));
    }

    #[test]
    fn text_from_the_tool_is_cut_and_cleaned() {
        let long = "x".repeat(MESSAGE_MAX_CHARS + 50);
        let noisy = format!("line one\nline two\u{1b}[31m{long}");
        let error = read_answer(
            1,
            &line(&json!({"error": {"code": "internal", "message": noisy}})),
        )
        .unwrap_err();
        assert_eq!(error.kind, DriverErrorKind::Internal);
        assert_eq!(error.message.chars().count(), MESSAGE_MAX_CHARS);
        assert!(
            !error.message.chars().any(char::is_control),
            "{}",
            error.message
        );
        assert_eq!(clean_bytes("añb", 2), "a");
        assert_eq!(clean_bytes("a\tb", 10), "a\u{fffd}b");
    }

    #[test]
    fn a_failed_start_carries_the_last_twenty_lines_and_only_it_does() {
        let tail: Vec<String> = (0..30)
            .map(|index| format!("line {index} {}", "y".repeat(500)))
            .collect();
        let failed = json!({"error": {
            "code": "start_failed", "message": "the emulator exited", "stderr_tail": tail, "sent": 5
        }});
        let error = read_answer(28, &line(&failed)).unwrap_err();
        assert_eq!(error.kind, DriverErrorKind::StartFailed);
        assert_eq!(error.stderr_tail.len(), STDERR_TAIL_LINES);
        assert!(error.stderr_tail[0].starts_with("line 10 "));
        assert!(error
            .stderr_tail
            .iter()
            .all(|l| l.len() <= STDERR_LINE_MAX_BYTES));
        assert_eq!(error.sent, None);

        let invalid = json!({"error": {
            "code": "invalid", "message": "key 3 is not a key", "sent": 2, "stderr_tail": ["x"]
        }});
        let error = read_answer(20, &line(&invalid)).unwrap_err();
        assert_eq!(error.sent, Some(2));
        assert!(error.stderr_tail.is_empty());

        // Serial input the target did not take in time: how much it did take.
        let timeout = json!({"error": {
            "code": "timeout", "message": "the target took 700 of 4096 bytes", "sent": 700
        }});
        let error = read_answer(27, &line(&timeout)).unwrap_err();
        assert_eq!(error.kind, DriverErrorKind::Timeout);
        assert_eq!(error.sent, Some(700));
        // On any other kind the field means nothing and is not kept.
        let busy = json!({"error": {"code": "busy", "message": "locked", "sent": 9}});
        assert_eq!(read_answer(26, &line(&busy)).unwrap_err().sent, None);
    }

    #[test]
    fn times_and_digests_have_one_form() {
        assert!(is_wire_time(TIME));
        for bad in [
            "2026-12-04T06:00:00Z",
            "2026-12-04T06:00:00.000+00:00",
            "2026-12-04 06:00:00.000Z",
            "2026-12-04T06:00:00.0000Z",
            "",
        ] {
            assert!(!is_wire_time(bad), "{bad}");
        }
        assert!(is_sha256(SHA));
        assert!(!is_sha256(&SHA.to_uppercase()));
        assert!(!is_sha256(&SHA[1..]));
    }

    fn up_value() -> Value {
        json!({
            "state": "running", "boot": 1, "pid": 4242, "started_at": TIME,
            "emulator": {
                "binary": "/usr/bin/qemu-system-x86_64", "version": "10.0.13",
                "machine": "q35", "accel": "tcg", "argv": ["qemu-system-x86_64", "-S"]
            },
            "ssh_port": 2222
        })
    }

    #[test]
    fn up_is_read_and_its_numbers_are_checked() {
        let report = up_report(up_value()).unwrap();
        assert_eq!(
            (report.boot, report.pid, report.ssh_port),
            (1, 4242, Some(2222))
        );
        assert_eq!(report.emulator.argv, ["qemu-system-x86_64", "-S"]);
        let mut no_port = up_value();
        no_port["ssh_port"] = Value::Null;
        assert_eq!(up_report(no_port).unwrap().ssh_port, None);
        for (field, bad) in [
            ("state", json!("stopped")),
            ("boot", json!(0)),
            ("boot", json!(-1)),
            ("boot", json!(1.5)),
            ("pid", json!(0)),
            ("started_at", json!("yesterday")),
            ("ssh_port", json!(22)),
            ("ssh_port", json!(70000)),
            ("emulator", json!({"binary": "x"})),
        ] {
            let mut value = up_value();
            value[field] = bad;
            malformed(up_report(value));
        }
        let mut missing = up_value();
        missing.as_object_mut().unwrap().remove("pid");
        malformed(up_report(missing));
        // The command line is data: cut, cleaned, and that is all.
        let mut huge = up_value();
        huge["emulator"]["argv"] = json!(vec!["a\u{7}".to_string(); ARGV_MAX_ITEMS + 10]);
        let report = up_report(huge).unwrap();
        assert_eq!(report.emulator.argv.len(), ARGV_MAX_ITEMS);
        assert_eq!(report.emulator.argv[0], "a\u{fffd}");
    }

    fn running_value() -> Value {
        json!({
            "state": "running", "boot": 2, "pid": 4242, "started_at": TIME, "stopped_at": null,
            "exit": null, "serial_bytes": 18234, "ssh_port": null, "saves": ["t1", "t2"]
        })
    }

    #[test]
    fn status_tells_absent_running_and_stopped_apart() {
        assert_eq!(
            status_report(json!({"state": "absent"})).unwrap(),
            StatusReport::Absent
        );
        let StatusReport::Present(running) = status_report(running_value()).unwrap() else {
            panic!("absent");
        };
        assert!(running.running);
        assert_eq!((running.boot, running.serial_bytes), (2, 18234));
        assert_eq!(running.saves, ["t1", "t2"]);

        let mut stopped = running_value();
        stopped["state"] = json!("stopped");
        stopped["stopped_at"] = json!(TIME);
        stopped["exit"] = json!({"code": 0, "signal": null, "by": "self"});
        let StatusReport::Present(report) = status_report(stopped.clone()).unwrap() else {
            panic!("absent");
        };
        assert!(!report.running);
        assert_eq!(
            report.exit,
            Some(ExitInfo {
                code: Some(0),
                signal: None,
                by: ExitBy::Itself
            })
        );

        // Nobody recorded the end: neither a code nor a signal, no time.
        let mut unknown = stopped.clone();
        unknown["exit"] = json!({"code": null, "signal": null, "by": "unknown"});
        unknown["stopped_at"] = Value::Null;
        let StatusReport::Present(report) = status_report(unknown).unwrap() else {
            panic!("absent");
        };
        assert_eq!(report.exit.unwrap().by, ExitBy::Unknown);
        assert_eq!(report.stopped_at, None);

        // A time in another form is treated as not given, not as an error.
        let mut odd_time = stopped.clone();
        odd_time["stopped_at"] = json!("some time ago");
        let StatusReport::Present(report) = status_report(odd_time).unwrap() else {
            panic!("absent");
        };
        assert_eq!(report.stopped_at, None);
    }

    #[test]
    fn a_status_that_contradicts_itself_is_refused() {
        let mut running_with_exit = running_value();
        running_with_exit["exit"] = json!({"code": 0, "signal": null, "by": "self"});
        malformed(status_report(running_with_exit));
        let mut running_without_pid = running_value();
        running_without_pid["pid"] = Value::Null;
        malformed(status_report(running_without_pid));
        let mut stopped_without_exit = running_value();
        stopped_without_exit["state"] = json!("stopped");
        malformed(status_report(stopped_without_exit));
        for exit in [
            json!({"code": 0, "signal": 9, "by": "down"}),
            json!({"code": null, "signal": null, "by": "down"}),
            json!({"code": 1, "signal": null, "by": "unknown"}),
            json!({"code": 0, "signal": null, "by": "someone"}),
        ] {
            let mut value = running_value();
            value["state"] = json!("stopped");
            value["exit"] = exit;
            malformed(status_report(value));
        }
        for (field, bad) in [
            ("state", json!("paused")),
            ("boot", json!(0)),
            ("saves", json!(["t1", "../x"])),
            ("saves", json!(["t01"])),
            ("serial_bytes", json!(-1)),
            ("started_at", json!(null)),
        ] {
            let mut value = running_value();
            value[field] = bad;
            malformed(status_report(value));
        }
        let mut missing = running_value();
        missing.as_object_mut().unwrap().remove("saves");
        malformed(status_report(missing));
    }

    #[test]
    fn down_has_to_fit_what_was_asked() {
        let gone = json!({"state": "absent", "was": "running", "exit": null});
        let report = down_report(gone.clone(), false).unwrap();
        assert!(report.now_absent);
        assert_eq!(report.was, Was::Running);

        let kept = json!({
            "state": "stopped", "was": "running",
            "exit": {"code": null, "signal": 9, "by": "down"}
        });
        let report = down_report(kept.clone(), true).unwrap();
        assert!(!report.now_absent);
        assert_eq!(report.exit.unwrap().signal, Some(9));

        let nothing = json!({"state": "absent", "was": "absent", "exit": null});
        assert_eq!(down_report(nothing.clone(), true).unwrap().was, Was::Absent);
        assert_eq!(down_report(nothing, false).unwrap().was, Was::Absent);

        // Asked to remove, answered "kept"; asked to keep, answered "gone".
        malformed(down_report(kept, false));
        malformed(down_report(gone, true));
        malformed(down_report(
            json!({"state": "stopped", "was": "absent", "exit": null}),
            true,
        ));
        // Stopped before, and nobody recorded how it ended: no exit is fine.
        let unrecorded = down_report(
            json!({"state": "stopped", "was": "stopped", "exit": null}),
            true,
        )
        .unwrap();
        assert_eq!((unrecorded.was, unrecorded.exit), (Was::Stopped, None));
        // But one this very call stopped must say how.
        malformed(down_report(
            json!({"state": "stopped", "was": "running", "exit": null}),
            true,
        ));
        malformed(down_report(
            json!({"state": "absent", "was": "paused", "exit": null}),
            false,
        ));
    }

    fn serial_value(since: u64, next: u64, size: u64, bytes: u64) -> Value {
        json!({"boot": 2, "since": since, "next": next, "size": size, "bytes": bytes, "sha256": SHA})
    }

    #[test]
    fn serial_offsets_have_to_add_up() {
        let header = serial_header(serial_value(18000, 18234, 18234, 234), 18000, 1 << 20).unwrap();
        assert_eq!(
            (header.next, header.size, header.bytes),
            (18234, 18234, 234)
        );
        // Not everything fitted: there is more to fetch.
        serial_header(serial_value(0, 100, 5000, 100), 0, 100).unwrap();
        // Asked from beyond the end: nothing, and the end.
        let beyond = serial_header(serial_value(9000, 5000, 5000, 0), 9000, 1 << 20).unwrap();
        assert_eq!((beyond.next, beyond.bytes), (5000, 0));

        malformed(serial_header(serial_value(0, 100, 5000, 100), 10, 1 << 20)); // other offset
                                                                                // An answer to another question, with nothing else wrong about it:
                                                                                // both offsets lie beyond the end, so the rest adds up either way.
        malformed(serial_header(
            serial_value(8000, 5000, 5000, 0),
            9000,
            1 << 20,
        ));
        malformed(serial_header(serial_value(0, 6000, 5000, 6000), 0, 1 << 20)); // past the end
        malformed(serial_header(serial_value(0, 100, 5000, 90), 0, 1 << 20)); // does not add up
        malformed(serial_header(serial_value(0, 200, 5000, 200), 0, 100)); // more than asked
        malformed(serial_header(
            serial_value(9000, 5000, 5000, 1),
            9000,
            1 << 20,
        ));
        let mut bad_digest = serial_value(0, 1, 1, 1);
        bad_digest["sha256"] = json!("abc");
        malformed(serial_header(bad_digest, 0, 10));
        let mut boot_zero = serial_value(0, 1, 1, 1);
        boot_zero["boot"] = json!(0);
        malformed(serial_header(boot_zero, 0, 10));
        malformed(serial_header(
            serial_value(
                0,
                SERIAL_READ_MAX + 1,
                SERIAL_READ_MAX + 1,
                SERIAL_READ_MAX + 1,
            ),
            0,
            u64::MAX,
        ));
    }

    #[test]
    fn a_frame_and_a_text_buffer_have_to_be_plausible() {
        let frame =
            json!({"width": 720, "height": 400, "bytes": 9123, "sha256": SHA, "taken_at": TIME});
        let header = frame_header(frame.clone()).unwrap();
        assert_eq!(
            (header.width, header.height, header.bytes),
            (720, 400, 9123)
        );
        for (field, bad) in [
            ("width", json!(0)),
            ("width", json!(DIMENSION_MAX + 1)),
            ("height", json!(0)),
            ("bytes", json!(0)),
            ("bytes", json!(FRAME_MAX_BYTES + 1)),
            ("sha256", json!("x")),
            ("taken_at", json!("now")),
        ] {
            let mut value = frame.clone();
            value[field] = bad;
            malformed(frame_header(value));
        }

        let buffer =
            json!({"cols": 80, "rows": 25, "bytes": 4000, "sha256": SHA, "taken_at": TIME});
        textbuf_header(buffer.clone()).unwrap();
        for (field, bad) in [
            ("cols", json!(132)),
            ("rows", json!(50)),
            ("bytes", json!(4001)),
        ] {
            let mut value = buffer.clone();
            value[field] = bad;
            malformed(textbuf_header(value));
        }
    }

    #[test]
    fn no_more_goes_out_than_was_handed_over() {
        assert_eq!(keys_sent(json!({"sent": 3}), 3).unwrap(), 3);
        assert_eq!(keys_sent(json!({"sent": 0}), 3).unwrap(), 0);
        malformed(keys_sent(json!({"sent": 4}), 3));
        malformed(keys_sent(json!({"sent": "3"}), 3));
        assert_eq!(serial_written(json!({"bytes": 12}), 12).unwrap(), 12);
        malformed(serial_written(json!({"bytes": 13}), 12));
        malformed(serial_written(json!({}), 12));
    }
}

/// The answer of `exec`.
pub fn exec_report(value: Value, timeout: Duration) -> Result<ExecReport, DriverError> {
    #[derive(Deserialize)]
    struct WireExec {
        exit_code: i64,
        stdout_bytes: u64,
        stdout_sha256: String,
        stdout_dropped: u64,
        stderr_bytes: u64,
        stderr_sha256: String,
        stderr_dropped: u64,
        duration_ms: u64,
    }
    let wire: WireExec = shaped(value, "exec")?;
    if !(0..=255).contains(&wire.exit_code) {
        return Err(DriverError::malformed("an exit code outside 0 through 255"));
    }
    for (bytes, sha) in [
        (wire.stdout_bytes, &wire.stdout_sha256),
        (wire.stderr_bytes, &wire.stderr_sha256),
    ] {
        if bytes > OUTPUT_MAX {
            return Err(DriverError::malformed("an output larger than it may be"));
        }
        if !is_sha256(sha) {
            return Err(DriverError::malformed("an output digest that is not one"));
        }
    }
    let limit = timeout
        .as_secs()
        .saturating_mul(1000)
        .saturating_add(60_000);
    if wire.duration_ms > limit {
        return Err(DriverError::malformed(
            "a duration longer than the call may have taken",
        ));
    }
    Ok(ExecReport {
        exit_code: wire.exit_code as i32,
        stdout: Vec::new(),
        stderr: Vec::new(),
        stdout_bytes: wire.stdout_bytes,
        stdout_sha256: wire.stdout_sha256,
        stderr_bytes: wire.stderr_bytes,
        stderr_sha256: wire.stderr_sha256,
        stdout_dropped: wire.stdout_dropped,
        stderr_dropped: wire.stderr_dropped,
        duration_ms: wire.duration_ms,
    })
}

/// The answer of `put`, `get` and `sha256`.
pub fn moved(value: Value) -> Result<Moved, DriverError> {
    #[derive(Deserialize)]
    struct WireMoved {
        bytes: u64,
        sha256: String,
    }
    let wire: WireMoved = shaped(value, "copy")?;
    if wire.bytes > COPY_MAX {
        return Err(DriverError::malformed("a file larger than a copy may move"));
    }
    if !is_sha256(&wire.sha256) {
        return Err(DriverError::malformed("a file digest that is not one"));
    }
    Ok(Moved {
        bytes: wire.bytes,
        sha256: wire.sha256,
    })
}

#[cfg(test)]
mod reach_tests {
    use super::*;

    fn sha() -> String {
        "a".repeat(64)
    }

    fn exec_value() -> Value {
        serde_json::json!({
            "exit_code": 7,
            "stdout_bytes": 3, "stdout_sha256": sha(), "stdout_dropped": 2,
            "stderr_bytes": 0, "stderr_sha256": sha(), "stderr_dropped": 0,
            "duration_ms": 5
        })
    }

    #[test]
    fn exec_answers_are_checked_field_by_field() {
        assert!(exec_report(exec_value(), Duration::from_secs(1)).is_ok());
        for (field, bad) in [
            ("exit_code", serde_json::json!(256)),
            ("stdout_bytes", serde_json::json!(65537)),
            ("stdout_sha256", serde_json::json!("A".repeat(64))),
            ("stderr_sha256", serde_json::json!("not a digest")),
            ("stdout_dropped", serde_json::json!(-1)),
            ("duration_ms", serde_json::json!(61_001)),
        ] {
            let mut value = exec_value();
            value[field] = bad;
            assert!(
                exec_report(value, Duration::from_secs(1)).is_err(),
                "{field} was accepted"
            );
        }
    }

    #[test]
    fn moved_answers_have_a_bound_and_a_digest() {
        assert!(moved(serde_json::json!({"bytes": 1, "sha256": sha()})).is_ok());
        assert!(moved(serde_json::json!({"bytes": COPY_MAX + 1, "sha256": sha()})).is_err());
        assert!(moved(serde_json::json!({"bytes": 1, "sha256": "bad"})).is_err());
    }
}

// ---------------------------------------------------------------------------
// save / load / diff (design 0012 §3.1)
// ---------------------------------------------------------------------------

/// The most blank disks a definition can have, and so the highest `<k>` in
/// `disk-<k>`.
const BLANK_DISKS_MAX: u32 = 32;
/// Partitions looked at on one disk, and the highest partition number.
const PARTITIONS_MAX: usize = 128;
/// Entries of `skipped` in one comparison.
const SKIPPED_MAX: usize = 4096;
const REASON_MAX_CHARS: usize = 400;

/// `disk-<k>` with k from 1 through 32 and no leading zero, between `prefix`
/// and `suffix`.
fn is_numbered(name: &str, prefix: &str, suffix: &str) -> bool {
    name.strip_prefix(prefix)
        .and_then(|rest| rest.strip_suffix(suffix))
        .is_some_and(|digits| {
            !digits.is_empty()
                && !digits.starts_with('0')
                && digits.bytes().all(|byte| byte.is_ascii_digit())
                && digits
                    .parse::<u32>()
                    .is_ok_and(|number| (1..=BLANK_DISKS_MAX).contains(&number))
        })
}

/// A name a file of a save point may have.
fn is_save_file_name(name: &str) -> bool {
    name == "overlay.qcow2" || name == "vars.fd" || is_numbered(name, "disk-", ".qcow2")
}

/// A name a compared disk may have.
fn is_disk_name(name: &str) -> bool {
    name == "main" || is_numbered(name, "disk-", "")
}

/// The answer of `probe`: one entry for each path asked about, in the order
/// asked.
pub fn probed(value: Value, asked: &[String]) -> Result<Vec<Probed>, DriverError> {
    #[derive(Deserialize)]
    struct WireFile {
        path: String,
        kind: String,
        #[serde(default)]
        bytes: Option<u64>,
        #[serde(default)]
        readable: Option<bool>,
    }
    #[derive(Deserialize)]
    struct WireProbed {
        files: Vec<WireFile>,
    }
    let wire: WireProbed = shaped(value, "probe")?;
    if wire.files.len() != asked.len() {
        return Err(DriverError::malformed(
            "`probe` answered for a different number of paths than it was asked about",
        ));
    }
    wire.files
        .into_iter()
        .zip(asked)
        .map(|(file, asked)| {
            if &file.path != asked {
                return Err(DriverError::malformed(
                    "`probe` answered about a path it was not asked about",
                ));
            }
            let kind = match file.kind.as_str() {
                "file" => ProbedKind::File,
                "dir" => ProbedKind::Dir,
                "missing" => ProbedKind::Missing,
                "other" => ProbedKind::Other,
                _ => return Err(DriverError::malformed("`probe` named a kind there is not")),
            };
            let (bytes, readable) =
                match (kind, file.bytes, file.readable) {
                    (ProbedKind::File, Some(bytes), Some(readable)) => (bytes, readable),
                    (ProbedKind::File, _, _) => return Err(DriverError::malformed(
                        "`probe` named a file without its length or without whether it can be read",
                    )),
                    _ => (0, false),
                };
            Ok(Probed {
                path: file.path,
                kind,
                bytes,
                readable,
            })
        })
        .collect()
}

/// The answer of `save`.
pub fn saved(value: Value) -> Result<Saved, DriverError> {
    #[derive(Deserialize)]
    struct WireFile {
        name: String,
        bytes: u64,
        sha256: String,
    }
    #[derive(Deserialize)]
    struct WireSaved {
        id: String,
        boot: u32,
        bytes: u64,
        files: Vec<WireFile>,
    }
    let wire: WireSaved = shaped(value, "save")?;
    if !is_target_checkpoint_id(&wire.id) {
        return Err(DriverError::malformed("a save point id that is not one"));
    }
    if wire.files.is_empty() || wire.files.len() > SAVE_FILES_MAX {
        return Err(DriverError::malformed(
            "a save point with no files or with too many",
        ));
    }
    let mut total = 0u64;
    let mut files: Vec<SavedFile> = Vec::with_capacity(wire.files.len());
    for file in wire.files {
        if !is_save_file_name(&file.name) || files.iter().any(|seen| seen.name == file.name) {
            return Err(DriverError::malformed(
                "a save point file with a name it may not have",
            ));
        }
        if !is_sha256(&file.sha256) {
            return Err(DriverError::malformed("a file digest that is not one"));
        }
        total = total
            .checked_add(file.bytes)
            .ok_or_else(|| DriverError::malformed("file sizes that do not add up"))?;
        files.push(SavedFile {
            name: file.name,
            bytes: file.bytes,
            sha256: file.sha256,
        });
    }
    if total != wire.bytes {
        return Err(DriverError::malformed("file sizes that do not add up"));
    }
    Ok(Saved {
        id: wire.id,
        boot: boot(wire.boot)?,
        bytes: wire.bytes,
        files,
    })
}

/// The answer of `load` for the save point `id`.
pub fn loaded(value: Value, id: &str) -> Result<Loaded, DriverError> {
    #[derive(Deserialize)]
    struct WireLoaded {
        id: String,
        files: u32,
        bytes: u64,
    }
    let wire: WireLoaded = shaped(value, "load")?;
    if wire.id != id {
        return Err(DriverError::malformed(
            "a save point other than the one asked for",
        ));
    }
    if wire.files == 0 || wire.files as usize > SAVE_FILES_MAX {
        return Err(DriverError::malformed(
            "a save point with no files or with too many",
        ));
    }
    Ok(Loaded {
        id: wire.id,
        files: wire.files,
        bytes: wire.bytes,
    })
}

/// What `diff` prints: the length and digest of the report it wrote.
#[derive(Debug, PartialEq, Eq)]
pub struct DiffHeader {
    pub bytes: u64,
    pub sha256: String,
}

/// The answer of `diff`.
pub fn diff_header(value: Value) -> Result<DiffHeader, DriverError> {
    #[derive(Deserialize)]
    struct WireDiff {
        bytes: u64,
        sha256: String,
    }
    let wire: WireDiff = shaped(value, "diff")?;
    if wire.bytes == 0 || wire.bytes > DIFF_REPORT_MAX {
        return Err(DriverError::malformed(
            "a comparison report that is empty or larger than it may be",
        ));
    }
    if !is_sha256(&wire.sha256) {
        return Err(DriverError::malformed("a report digest that is not one"));
    }
    Ok(DiffHeader {
        bytes: wire.bytes,
        sha256: wire.sha256,
    })
}

/// The report `diff` wrote, for the comparison of `from` with `to`.
///
/// Rebuilt field by field: what is not part of the documented shape is
/// dropped, texts are cut and cleaned. The `report` of each partition is the
/// comparison program's own output and is passed on as data; nothing in it
/// is used as a path or looked at by the host.
pub fn diff_report(bytes: &[u8], from: &str, to: Option<&str>) -> Result<Value, DriverError> {
    #[derive(Deserialize)]
    struct WirePartition {
        number: u32,
        start_sector: u64,
        filesystem: String,
        system: bool,
        report: serde_json::Map<String, Value>,
    }
    #[derive(Deserialize)]
    struct WireDisk {
        disk: String,
        partitions: Vec<WirePartition>,
    }
    #[derive(Deserialize)]
    struct WireSkipped {
        disk: String,
        partition: Option<u32>,
        reason: String,
    }
    #[derive(Deserialize)]
    struct WireReport {
        version: u32,
        from: String,
        to: Option<String>,
        firmware_vars: Option<String>,
        disks: Vec<WireDisk>,
        skipped: Vec<WireSkipped>,
        #[serde(default)]
        timings_ms: std::collections::BTreeMap<String, f64>,
    }
    let wire: WireReport = serde_json::from_slice(bytes)
        .map_err(|_| DriverError::malformed("the comparison report has the wrong shape"))?;
    if wire.version != 1 {
        return Err(DriverError::malformed(
            "a comparison report of another version",
        ));
    }
    if wire.from != from || wire.to.as_deref() != to {
        return Err(DriverError::malformed(
            "a comparison of other save points than the ones asked for",
        ));
    }
    if !matches!(
        wire.firmware_vars.as_deref(),
        None | Some("same" | "changed")
    ) {
        return Err(DriverError::malformed(
            "a word about the firmware variables that is not one of the agreed ones",
        ));
    }
    if wire.disks.len() > 1 + BLANK_DISKS_MAX as usize || wire.skipped.len() > SKIPPED_MAX {
        return Err(DriverError::malformed(
            "a comparison report with more entries than it may have",
        ));
    }
    let bad_disk = || DriverError::malformed("a disk with a name it may not have");
    let bad_partition = || DriverError::malformed("a partition number out of range");
    let mut names: Vec<&str> = Vec::new();
    let mut disks = Vec::with_capacity(wire.disks.len());
    for disk in &wire.disks {
        if !is_disk_name(&disk.disk) || names.contains(&disk.disk.as_str()) {
            return Err(bad_disk());
        }
        names.push(&disk.disk);
        if disk.partitions.len() > PARTITIONS_MAX {
            return Err(DriverError::malformed(
                "a comparison report with more entries than it may have",
            ));
        }
        let mut partitions = Vec::with_capacity(disk.partitions.len());
        for partition in &disk.partitions {
            if partition.number as usize > PARTITIONS_MAX {
                return Err(bad_partition());
            }
            if !matches!(partition.filesystem.as_str(), "ext4" | "xfs" | "vfat") {
                return Err(DriverError::malformed(
                    "a filesystem the comparison does not mount",
                ));
            }
            partitions.push(serde_json::json!({
                "number": partition.number,
                "start_sector": partition.start_sector,
                "filesystem": partition.filesystem,
                "system": partition.system,
                "report": partition.report,
            }));
        }
        disks.push(serde_json::json!({"disk": disk.disk, "partitions": partitions}));
    }
    let mut skipped = Vec::with_capacity(wire.skipped.len());
    for entry in &wire.skipped {
        if !is_disk_name(&entry.disk) {
            return Err(bad_disk());
        }
        if entry
            .partition
            .is_some_and(|number| number as usize > PARTITIONS_MAX)
        {
            return Err(bad_partition());
        }
        skipped.push(serde_json::json!({
            "disk": entry.disk,
            "partition": entry.partition,
            "reason": clean_chars(&entry.reason, REASON_MAX_CHARS),
        }));
    }
    let mut timings = serde_json::Map::new();
    for (name, value) in &wire.timings_ms {
        let plain = !name.is_empty()
            && name.len() <= 32
            && name
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte == b'_');
        if plain && value.is_finite() && *value >= 0.0 && timings.len() < 16 {
            timings.insert(name.clone(), serde_json::json!(value));
        }
    }
    Ok(serde_json::json!({
        "version": 1,
        "from": from,
        "to": to,
        "firmware_vars": wire.firmware_vars,
        "disks": disks,
        "skipped": skipped,
        "timings_ms": timings,
    }))
}

#[cfg(test)]
mod saves_tests {
    use super::*;
    use serde_json::json;

    fn sha() -> String {
        "b".repeat(64)
    }

    fn save_value() -> Value {
        json!({"id": "t3", "boot": 2, "bytes": 30, "files": [
            {"name": "overlay.qcow2", "bytes": 10, "sha256": sha()},
            {"name": "disk-1.qcow2", "bytes": 12, "sha256": sha()},
            {"name": "vars.fd", "bytes": 8, "sha256": sha()},
        ]})
    }

    #[test]
    fn a_save_is_checked_name_by_name_and_has_to_add_up() {
        let saved = saved(save_value()).unwrap();
        assert_eq!(saved.id, "t3");
        assert_eq!(saved.boot, 2);
        assert_eq!(saved.bytes, 30);
        assert_eq!(saved.files.len(), 3);
        assert_eq!(saved.files[1].name, "disk-1.qcow2");

        for (pointer, bad) in [
            ("/id", json!("t03")),
            ("/id", json!("../t1")),
            ("/boot", json!(0)),
            ("/bytes", json!(31)),
            ("/files", json!([])),
            ("/files/0/name", json!("../overlay.qcow2")),
            ("/files/0/name", json!("state.json")),
            ("/files/1/name", json!("disk-0.qcow2")),
            ("/files/1/name", json!("disk-01.qcow2")),
            ("/files/1/name", json!("disk-33.qcow2")),
            ("/files/1/name", json!("overlay.qcow2")),
            ("/files/2/sha256", json!("B".repeat(64))),
            ("/files/2/bytes", json!(-1)),
        ] {
            let mut value = save_value();
            *value.pointer_mut(pointer).unwrap() = bad.clone();
            assert!(saved_is_refused(value), "{pointer} = {bad} was accepted");
        }
        let mut many = save_value();
        many["files"] = Value::Array(
            (1..=35)
                .map(|k| json!({"name": format!("disk-{}.qcow2", k % 32 + 1), "bytes": 0, "sha256": sha()}))
                .collect(),
        );
        assert!(saved_is_refused(many));
    }

    fn saved_is_refused(value: Value) -> bool {
        matches!(saved(value), Err(error) if error.kind == DriverErrorKind::Malformed)
    }

    #[test]
    fn a_load_has_to_be_of_the_save_point_asked_for() {
        let loaded = loaded(json!({"id": "t2", "files": 2, "bytes": 99}), "t2").unwrap();
        assert_eq!((loaded.files, loaded.bytes), (2, 99));
        assert!(super::loaded(json!({"id": "t1", "files": 2, "bytes": 99}), "t2").is_err());
        assert!(super::loaded(json!({"id": "t2", "files": 0, "bytes": 0}), "t2").is_err());
        assert!(super::loaded(json!({"id": "t2", "files": 35, "bytes": 0}), "t2").is_err());
        assert!(super::loaded(json!({"id": "t2", "bytes": 0}), "t2").is_err());
    }

    #[test]
    fn a_diff_header_has_a_bound_and_a_digest() {
        assert!(
            diff_header(json!({"bytes": 2, "sha256": sha(), "compared": 1, "skipped": 0})).is_ok()
        );
        assert!(diff_header(json!({"bytes": 0, "sha256": sha()})).is_err());
        assert!(diff_header(json!({"bytes": DIFF_REPORT_MAX + 1, "sha256": sha()})).is_err());
        assert!(diff_header(json!({"bytes": 2, "sha256": "x"})).is_err());
    }

    fn report_value() -> Value {
        json!({
            "version": 1, "from": "t1", "to": null, "firmware_vars": "same",
            "disks": [{"disk": "main", "partitions": [
                {"number": 1, "start_sector": 262144, "filesystem": "ext4", "system": true,
                 "report": {"files": {"added": [{"path": "/home/u/a.txt"}], "removed": [], "modified": []},
                            "skipped": []},
                 "extra": "dropped"},
                {"number": 15, "start_sector": 2048, "filesystem": "vfat", "system": false,
                 "report": {}}]}],
            "skipped": [{"disk": "main", "partition": 14, "reason": "no filesystem\u{1b}[31m here"},
                        {"disk": "disk-2", "partition": null, "reason": "could not be attached"}],
            "timings_ms": {"expose": 310.5, "total": 1400, "Bad Key": 1, "negative": -1},
            "not_part_of_it": true
        })
    }

    fn report(value: &Value, from: &str, to: Option<&str>) -> Result<Value, DriverError> {
        diff_report(&serde_json::to_vec(value).unwrap(), from, to)
    }

    #[test]
    fn a_report_is_rebuilt_from_the_documented_fields_only() {
        let rebuilt = report(&report_value(), "t1", None).unwrap();
        assert_eq!(rebuilt["version"], 1);
        assert_eq!(rebuilt["from"], "t1");
        assert!(rebuilt["to"].is_null());
        assert_eq!(rebuilt["firmware_vars"], "same");
        assert!(rebuilt.get("not_part_of_it").is_none());
        let first = &rebuilt["disks"][0]["partitions"][0];
        assert!(first.get("extra").is_none());
        assert_eq!(first["filesystem"], "ext4");
        assert_eq!(first["system"], true);
        assert_eq!(
            first["report"]["files"]["added"][0]["path"],
            "/home/u/a.txt"
        );
        let reason = rebuilt["skipped"][0]["reason"].as_str().unwrap();
        assert!(!reason.contains('\u{1b}'), "{reason:?}");
        assert!(rebuilt["skipped"][1]["partition"].is_null());
        let timings = rebuilt["timings_ms"].as_object().unwrap();
        assert_eq!(timings.len(), 2, "{timings:?}");
        assert_eq!(timings["expose"], 310.5);
    }

    #[test]
    fn a_report_that_is_not_the_documented_shape_is_refused() {
        // Of other save points than the ones asked for.
        assert!(report(&report_value(), "t2", None).is_err());
        assert!(report(&report_value(), "t1", Some("t2")).is_err());
        let mut to = report_value();
        to["to"] = json!("t2");
        assert!(report(&to, "t1", Some("t2")).is_ok());
        assert!(report(&to, "t1", None).is_err());

        for (pointer, bad) in [
            ("/version", json!(2)),
            ("/firmware_vars", json!("maybe")),
            ("/disks/0/disk", json!("../main")),
            ("/disks/0/disk", json!("disk-0")),
            ("/disks/0/partitions/0/number", json!(129)),
            ("/disks/0/partitions/0/filesystem", json!("btrfs")),
            ("/disks/0/partitions/0/system", json!("yes")),
            ("/disks/0/partitions/0/report", json!([1, 2])),
            ("/skipped/0/disk", json!("/dev/sda")),
            ("/skipped/0/partition", json!(4096)),
            ("/skipped", json!("none")),
            ("/disks", json!({})),
        ] {
            let mut value = report_value();
            *value.pointer_mut(pointer).unwrap() = bad.clone();
            assert!(
                report(&value, "t1", None).is_err(),
                "{pointer} = {bad} was accepted"
            );
        }
        let mut twice = report_value();
        let disk = twice["disks"][0].clone();
        twice["disks"].as_array_mut().unwrap().push(disk);
        assert!(report(&twice, "t1", None).is_err());
        assert!(diff_report(b"[]", "t1", None).is_err());
        assert!(diff_report(b"not json", "t1", None).is_err());
    }
}
