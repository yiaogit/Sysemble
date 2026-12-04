//! `target.input` (design 0009 §6): keys and text to the keyboard, text to
//! the serial port.
//!
//! Sent is not received (contract L6). A receipt says how much went out;
//! what the system under test made of it is for the caller to look at.

use sysemble_api::{ApiError, ErrorCode, InputSink, TargetInputResult};

use crate::target::driver::{DriverError, DriverErrorKind, KEYS_PER_CALL};
use crate::target::keys::{self, Press, MAX_KEY_NAMES, MAX_TEXT_CHARACTERS};
use crate::target::service::{common, Target};
use crate::target::store::TargetRecord;

/// The most bytes handed to the serial port in one driver call. A call
/// returns when the target has taken them all, so small batches keep every
/// call far inside its time limit.
pub const SERIAL_BATCH_BYTES: usize = 4096;

fn invalid(message: impl Into<String>) -> ApiError {
    ApiError::new(ErrorCode::SysembleInvalidArgument, message)
}

/// The presses for a list of key names. A name that is not one is refused
/// with its place in the list (the parameter check has seen them already;
/// this is the backstop).
fn presses_for_names(names: &[String]) -> Result<Vec<Press>, ApiError> {
    if names.len() > MAX_KEY_NAMES {
        return Err(invalid(format!(
            "{} keys are more than one call sends; the most is {MAX_KEY_NAMES}",
            names.len()
        ))
        .with_next("send them in several calls"));
    }
    names
        .iter()
        .enumerate()
        .map(|(index, name)| {
            keys::press_for_name(name)
                .ok_or_else(|| invalid(format!("key {} (`{name}`) is not a key name", index + 1)))
        })
        .collect()
}

/// The presses that type `text`.
fn presses_for_typing(text: &str) -> Result<Vec<Press>, ApiError> {
    let characters = text.chars().count();
    if characters > MAX_TEXT_CHARACTERS {
        return Err(invalid(format!(
            "{characters} characters are more than one call types; the most is {MAX_TEXT_CHARACTERS}"
        ))
        .with_next("type it in several calls, or send it to the serial port"));
    }
    keys::presses_for_text(text).map_err(|untypable| {
        invalid(format!(
            "character {} of the text ({:?}) is not on a US keyboard; nothing was typed",
            untypable.position, untypable.character
        ))
        .with_next("only printable ASCII, tab and line ends can be typed; other text can go to the serial port: --to serial")
    })
}

impl Target<'_> {
    /// What a driver error means in the middle of sending input.
    fn input_failed(&self, record: &mut TargetRecord, error: DriverError) -> ApiError {
        match error.kind {
            DriverErrorKind::NotFound => {
                self.forget();
                self.no_target()
            }
            DriverErrorKind::NotRunning => self.exited(record),
            _ => common(error),
        }
    }

    /// `target.input`. `still_wanted` is asked between batches; when it says
    /// no (the caller has gone), nothing more is sent.
    pub fn input(
        &self,
        text: Option<&str>,
        key_names: &[String],
        to: InputSink,
        still_wanted: &dyn Fn() -> bool,
    ) -> Result<TargetInputResult, ApiError> {
        match (text, key_names.is_empty(), to) {
            (Some(_), false, _) | (None, true, _) => {
                Err(invalid("give exactly one of `text` and `keys`"))
            }
            (None, false, InputSink::Serial) => Err(invalid(
                "keys cannot be sent to the serial port; send text instead",
            )),
            (Some(text), true, InputSink::Serial) => {
                self.write_serial(text.as_bytes(), still_wanted)
            }
            (Some(text), true, InputSink::Keyboard) => {
                self.press(presses_for_typing(text)?, still_wanted)
            }
            (None, false, InputSink::Keyboard) => {
                self.press(presses_for_names(key_names)?, still_wanted)
            }
        }
    }

    fn press(
        &self,
        presses: Vec<Press>,
        still_wanted: &dyn Fn() -> bool,
    ) -> Result<TargetInputResult, ApiError> {
        // Everything was checked before the first key goes out; and a
        // target without a keyboard is refused before the driver is asked.
        let mut record = self.with_screen()?;
        let mut sent: u32 = 0;
        for batch in presses.chunks(KEYS_PER_CALL) {
            if !still_wanted() {
                break;
            }
            match self.driver.keys(&record.instance, batch) {
                Ok(count) => sent += count,
                Err(error)
                    if matches!(
                        error.kind,
                        DriverErrorKind::Invalid | DriverErrorKind::Usage
                    ) =>
                {
                    // A key the emulator does not know. It should not get
                    // here; what went out before it cannot be taken back.
                    sent += error.sent.unwrap_or(0);
                    return Err(invalid(format!(
                        "the emulator refused a key: {}; {sent} key press(es) had already been sent",
                        error.message
                    )));
                }
                Err(error) => return Err(self.input_failed(&mut record, error)),
            }
        }
        Ok(TargetInputResult {
            sent,
            to: InputSink::Keyboard,
        })
    }

    fn write_serial(
        &self,
        bytes: &[u8],
        still_wanted: &dyn Fn() -> bool,
    ) -> Result<TargetInputResult, ApiError> {
        let mut record = self.running()?;
        let mut sent: u64 = 0;
        for batch in bytes.chunks(SERIAL_BATCH_BYTES) {
            if !still_wanted() {
                break;
            }
            match self.driver.serial_write(&record.instance, batch) {
                Ok(count) => sent += count,
                Err(error) if error.kind == DriverErrorKind::Timeout => {
                    let taken = sent + u64::from(error.sent.unwrap_or(0));
                    let queued = (sent + batch.len() as u64).saturating_sub(taken);
                    let unsent = bytes.len() as u64 - sent - batch.len() as u64;
                    return Err(ApiError::new(
                        ErrorCode::SysembleTimeout,
                        format!(
                            "the target stopped taking bytes from its serial port: {taken} of {} byte(s) were taken, {queued} are queued and will still arrive when it reads again, {unsent} were not sent",
                            bytes.len()
                        ),
                    )
                    .with_next(
                        "do not send the same text again as it is: what is queued is not lost. Look at what the target is doing: sysemble target serial",
                    ));
                }
                Err(error) => return Err(self.input_failed(&mut record, error)),
            }
        }
        Ok(TargetInputResult {
            sent: u32::try_from(sent).unwrap_or(u32::MAX),
            to: InputSink::Serial,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::target::fake::FakeTarget;
    use crate::target::launch::in_workspace;
    use crate::target::store::TargetStore;
    use std::cell::Cell;
    use std::path::PathBuf;

    const WITH_DISPLAY: &str =
        "apiVersion: sysemble.dev/target/v1\nimage: out/disk.img\narch: x86_64\n";
    const WITHOUT_DISPLAY: &str =
        "apiVersion: sysemble.dev/target/v1\nimage: out/disk.img\narch: x86_64\ndisplay: false\n";

    struct Bench {
        root: PathBuf,
        driver: FakeTarget,
    }

    impl Bench {
        fn new(tag: &str, definition: &str) -> Bench {
            let root = std::env::temp_dir().join(format!(
                "sysemble-target-input-{tag}-{}-{:?}",
                std::process::id(),
                std::thread::current().id()
            ));
            let _ = std::fs::remove_dir_all(&root);
            let bench = Bench {
                root,
                driver: FakeTarget::new(),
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

        fn type_text(&self, text: &str) -> Result<TargetInputResult, ApiError> {
            self.target()
                .input(Some(text), &[], InputSink::Keyboard, &|| true)
        }

        fn keys(&self, names: &[&str]) -> Result<TargetInputResult, ApiError> {
            let names: Vec<String> = names.iter().map(|name| (*name).to_string()).collect();
            self.target()
                .input(None, &names, InputSink::Keyboard, &|| true)
        }

        fn to_serial(&self, text: &str) -> Result<TargetInputResult, ApiError> {
            self.target()
                .input(Some(text), &[], InputSink::Serial, &|| true)
        }

        fn key_calls(&self) -> usize {
            self.driver
                .calls()
                .iter()
                .filter(|call| call.as_str() == "keys")
                .count()
        }
    }

    impl Drop for Bench {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    fn press(keys: &[&str]) -> Vec<String> {
        keys.iter().map(|key| (*key).to_string()).collect()
    }

    #[test]
    fn key_names_and_text_reach_the_keyboard_as_presses() {
        let bench = Bench::new("keys", WITH_DISPLAY);
        let receipt = bench.keys(&["ctrl-alt-del", "enter", "f2"]).expect("keys");
        assert_eq!((receipt.sent, receipt.to), (3, InputSink::Keyboard));
        let receipt = bench.type_text("Ls\n").expect("type");
        assert_eq!(receipt.sent, 3);
        assert_eq!(
            bench.driver.keys_received(),
            vec![
                press(&["ctrl", "alt", "delete"]),
                press(&["ret"]),
                press(&["f2"]),
                press(&["shift", "l"]),
                press(&["s"]),
                press(&["ret"]),
            ]
        );
    }

    #[test]
    fn many_presses_go_out_in_batches_in_order_and_all_are_counted() {
        let bench = Bench::new("batches", WITH_DISPLAY);
        let text: String = (0..100)
            .map(|n| char::from(b'a' + (n % 26) as u8))
            .collect();
        let receipt = bench.type_text(&text).expect("type");
        assert_eq!(receipt.sent, 100);
        // 32 + 32 + 32 + 4.
        assert_eq!(bench.key_calls(), 4);
        let typed: String = bench
            .driver
            .keys_received()
            .iter()
            .map(|press| press[0].clone())
            .collect();
        assert_eq!(typed, text);
    }

    #[test]
    fn text_that_cannot_be_typed_or_is_too_long_sends_nothing() {
        let bench = Bench::new("untypable", WITH_DISPLAY);
        // The character that cannot be typed is the last of many: nothing
        // before it may have gone out, whatever the message says.
        let mostly_fine = format!("{}\u{e9}", "abc".repeat(30));
        let error = bench.type_text(&mostly_fine).unwrap_err();
        assert_eq!(error.code, ErrorCode::SysembleInvalidArgument);
        assert!(error.message.contains("character 91"), "{}", error.message);
        assert!(error.message.contains("nothing was typed"));
        assert!(error.next.as_deref().unwrap_or("").contains("--to serial"));
        assert_eq!(bench.key_calls(), 0, "the driver was asked to press keys");
        assert!(bench.driver.keys_received().is_empty());
        let long = "x".repeat(MAX_TEXT_CHARACTERS + 1);
        let error = bench.type_text(&long).unwrap_err();
        assert_eq!(error.code, ErrorCode::SysembleInvalidArgument);
        assert!(error.message.contains("4097"), "{}", error.message);
        assert_eq!(bench.key_calls(), 0, "the driver was asked to press keys");
        assert!(bench.driver.keys_received().is_empty());
        // Exactly the most is fine.
        assert_eq!(
            bench
                .type_text(&"x".repeat(MAX_TEXT_CHARACTERS))
                .expect("type")
                .sent,
            MAX_TEXT_CHARACTERS as u32
        );
        let before = bench.key_calls();
        let many: Vec<&str> = vec!["a"; MAX_KEY_NAMES + 1];
        assert_eq!(
            bench.keys(&many).unwrap_err().code,
            ErrorCode::SysembleInvalidArgument
        );
        let error = bench.keys(&["enter", "return"]).unwrap_err();
        assert_eq!(error.code, ErrorCode::SysembleInvalidArgument);
        assert!(error.message.contains("key 2"), "{}", error.message);
        assert_eq!(bench.key_calls(), before, "something was sent");
        // A bad name after good ones: the good ones did not go out either.
        let received = bench.driver.keys_received().len();
        assert!(bench.keys(&["a", "b", "c", "no-such"]).is_err());
        assert_eq!(bench.driver.keys_received().len(), received);
    }

    #[test]
    fn exactly_one_of_text_and_keys_and_no_keys_to_the_serial_port() {
        let bench = Bench::new("shape", WITH_DISPLAY);
        let name = vec!["enter".to_string()];
        let target = bench.target();
        for result in [
            target.input(None, &[], InputSink::Keyboard, &|| true),
            target.input(Some("x"), &name, InputSink::Keyboard, &|| true),
            target.input(None, &name, InputSink::Serial, &|| true),
            target.input(Some("x"), &name, InputSink::Serial, &|| true),
        ] {
            assert_eq!(result.unwrap_err().code, ErrorCode::SysembleInvalidArgument);
        }
        assert!(bench.driver.keys_received().is_empty());
        assert!(bench.driver.serial_received().is_empty());
        // Empty text is text: nothing to send, and that is a success.
        assert_eq!(bench.type_text("").expect("type").sent, 0);
        assert_eq!(bench.to_serial("").expect("serial").sent, 0);
    }

    #[test]
    fn text_to_the_serial_port_goes_as_its_bytes_in_batches() {
        let bench = Bench::new("serial", WITH_DISPLAY);
        // Not typable on a keyboard, but bytes are bytes; and line ends are
        // left as they are written.
        let receipt = bench.to_serial("caf\u{e9}\r\n\u{1b}[A").expect("serial");
        assert_eq!((receipt.sent, receipt.to), (10, InputSink::Serial));
        assert_eq!(
            bench.driver.serial_received(),
            "caf\u{e9}\r\n\u{1b}[A".as_bytes()
        );
        let long = "0123456789".repeat(1000);
        let before = bench.driver.calls().len();
        assert_eq!(bench.to_serial(&long).expect("serial").sent, 10_000);
        let calls = &bench.driver.calls()[before..];
        // One look at the target, then 4096 + 4096 + 1808.
        assert_eq!(
            calls.iter().filter(|call| *call == "serial-write").count(),
            3,
            "{calls:?}"
        );
        assert!(bench.driver.serial_received().ends_with(long.as_bytes()));
    }

    #[test]
    fn a_target_without_a_display_has_no_keyboard_but_has_a_serial_port() {
        let bench = Bench::new("no-display", WITHOUT_DISPLAY);
        let before = bench.driver.calls().len();
        let error = bench.type_text("x").unwrap_err();
        assert_eq!(error.code, ErrorCode::SysembleInvalidArgument);
        assert!(
            error.message.contains("display: false"),
            "{}",
            error.message
        );
        assert_eq!(
            bench.keys(&["enter"]).unwrap_err().code,
            ErrorCode::SysembleInvalidArgument
        );
        assert_eq!(bench.driver.calls().len(), before, "the driver was asked");
        assert_eq!(bench.to_serial("ok\r").expect("serial").sent, 3);
    }

    #[test]
    fn no_target_and_a_stopped_one_have_their_answers_for_both_ways_in() {
        let bench = Bench::new("stopped", WITH_DISPLAY);
        bench.driver.print_serial(b"last words\r\n");
        bench.driver.exit_by_itself(7);
        for error in [
            bench.type_text("x").unwrap_err(),
            bench.to_serial("x").unwrap_err(),
        ] {
            assert_eq!(error.code, ErrorCode::SysembleTargetExited);
            assert!(error.message.contains("exit code 7"), "{}", error.message);
            assert!(error.message.contains("last words"), "{}", error.message);
        }
        bench.target().down(false).expect("down");
        for error in [
            bench.type_text("x").unwrap_err(),
            bench.to_serial("x").unwrap_err(),
        ] {
            assert_eq!(error.code, ErrorCode::SysembleNotFound);
        }
    }

    #[test]
    fn a_caller_that_has_gone_stops_the_sending_between_batches() {
        let bench = Bench::new("gone", WITH_DISPLAY);
        let asked = Cell::new(0);
        // There for the first batch, gone before the second.
        let still_wanted = || {
            asked.set(asked.get() + 1);
            asked.get() <= 1
        };
        let text = "a".repeat(100);
        let receipt = bench
            .target()
            .input(Some(&text), &[], InputSink::Keyboard, &still_wanted)
            .expect("what was sent");
        assert_eq!(receipt.sent, KEYS_PER_CALL as u32);
        assert_eq!(bench.driver.keys_received().len(), KEYS_PER_CALL);
        // The same for the serial port.
        asked.set(0);
        let long = "b".repeat(SERIAL_BATCH_BYTES * 3);
        let receipt = bench
            .target()
            .input(Some(&long), &[], InputSink::Serial, &still_wanted)
            .expect("what was sent");
        assert_eq!(receipt.sent, SERIAL_BATCH_BYTES as u32);
        // Gone from the start: nothing at all.
        let receipt = bench
            .target()
            .input(Some("zzz"), &[], InputSink::Keyboard, &|| false)
            .expect("nothing sent");
        assert_eq!(receipt.sent, 0);
        assert_eq!(bench.driver.keys_received().len(), KEYS_PER_CALL);
    }

    #[test]
    fn a_serial_port_that_stops_taking_bytes_is_a_timeout_that_says_where_things_stand() {
        let bench = Bench::new("stalled", WITH_DISPLAY);
        // Room for one batch and 100 bytes of the next.
        bench.driver.stall_serial_after(SERIAL_BATCH_BYTES + 100);
        let text = "c".repeat(SERIAL_BATCH_BYTES * 3);
        let before = bench.driver.calls().len();
        let error = bench.to_serial(&text).unwrap_err();
        assert_eq!(error.code, ErrorCode::SysembleTimeout);
        let taken = SERIAL_BATCH_BYTES + 100;
        let queued = SERIAL_BATCH_BYTES - 100;
        for part in [
            format!("{taken} of {} byte(s) were taken", text.len()),
            format!("{queued} are queued"),
            format!("{SERIAL_BATCH_BYTES} were not sent"),
        ] {
            assert!(error.message.contains(&part), "{part}: {}", error.message);
        }
        assert!(error
            .next
            .as_deref()
            .unwrap_or("")
            .contains("do not send the same text again"));
        // The third batch was never tried.
        let calls = &bench.driver.calls()[before..];
        assert_eq!(
            calls.iter().filter(|call| *call == "serial-write").count(),
            2
        );
    }

    #[test]
    fn a_key_the_emulator_refuses_says_how_many_went_out_before_it() {
        // Key names never produce such a key; this is the backstop for a
        // table and an emulator that disagree.
        let bench = Bench::new("refused", WITH_DISPLAY);
        let mut presses: Vec<Press> = (0..40).map(|_| press(&["a"])).collect();
        presses[35] = press(&["no-such-key"]);
        let error = bench.target().press(presses, &|| true).unwrap_err();
        assert_eq!(error.code, ErrorCode::SysembleInvalidArgument);
        // 32 in the first batch, 3 of the second.
        assert!(
            error
                .message
                .contains("35 key press(es) had already been sent"),
            "{}",
            error.message
        );
        assert_eq!(bench.driver.keys_received().len(), 35);
    }

    #[test]
    fn a_busy_driver_is_busy() {
        let bench = Bench::new("busy", WITH_DISPLAY);
        bench.driver.set_busy(true);
        assert_eq!(
            bench.type_text("x").unwrap_err().code,
            ErrorCode::SysembleBusy
        );
        assert_eq!(
            bench.to_serial("x").unwrap_err().code,
            ErrorCode::SysembleBusy
        );
    }
}
