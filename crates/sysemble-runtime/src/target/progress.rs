//! Handing what is seen of a target to the judgment of boot stages (design
//! 0010 §4, §5).
//!
//! Nothing here watches a target. Stages are noticed when somebody looks:
//! whenever serial output is fetched, the new lines are tried against the
//! rules; whenever the screen is read, so are its lines. The serial log is
//! kept whole, so a serial rule is never missed, only noticed late; what was
//! on the screen while nobody looked is gone.

use sysemble_api::{ApiError, TextSource, UiLine};

use super::look::Look;
use super::recognize::Recognizer;
use super::screen::{ui_lines, LastReading};
use super::service::Target;
use super::store::TargetRecord;
use super::text::serial_text;
use crate::oplog::now_timestamp;
use crate::stages::{built_in, Progress};

/// The most serial bytes without a line break that are tried again from
/// their start. A line longer than this is taken up somewhere inside it
/// next time: rules look at the start of a line only anyway.
pub const SCAN_TAIL_MAX: usize = 64 * 1024;

/// Where trying resumes after `raw` — serial bytes from the place it resumed
/// at last — has been tried: behind the last line break, so that a line
/// still being written is tried again once more of it is there.
fn resume_after(raw: &[u8]) -> usize {
    let behind_last_break = raw
        .iter()
        .rposition(|byte| *byte == b'\n')
        .map_or(0, |at| at + 1);
    behind_last_break.max(raw.len().saturating_sub(SCAN_TAIL_MAX))
}

impl Target<'_> {
    /// Try the serial output kept since the last time against the rules.
    /// Says whether a stage was learnt. The caller saves the record.
    pub(super) fn note_serial(&self, record: &mut TargetRecord) -> bool {
        let Ok(rules) = built_in() else {
            return false;
        };
        if record.serial.boot != record.boot {
            return false;
        }
        let from = record.serial.scanned;
        let Ok(raw) = self.store.read_serial(record.boot, from) else {
            return false;
        };
        if raw.is_empty() {
            return false;
        }
        let changed = Progress {
            stages: &mut record.stages,
            families: &mut record.families,
        }
        .lines(
            rules,
            TextSource::Serial,
            &serial_text(&raw),
            &now_timestamp(),
        );
        record.serial.scanned = from + resume_after(&raw) as u64;
        changed
    }

    /// Try lines read off the screen against the rules. Says whether a stage
    /// was learnt. The caller saves the record.
    pub(super) fn note_screen<'l>(
        &self,
        record: &mut TargetRecord,
        source: TextSource,
        lines: impl Iterator<Item = &'l str>,
    ) -> bool {
        let Ok(rules) = built_in() else {
            return false;
        };
        let at = now_timestamp();
        let mut progress = Progress {
            stages: &mut record.stages,
            families: &mut record.families,
        };
        let mut changed = false;
        for line in lines {
            changed |= progress.line(rules, source, line, &at);
        }
        changed
    }

    /// The lines of a look (as [`ui_lines`] gives them), with the ones read
    /// off a picture tried against the rules on the way. Those of a text
    /// screen were tried when the look was taken.
    pub(super) fn reading(
        &self,
        record: &mut TargetRecord,
        seen: &Look,
        recognizer: &dyn Recognizer,
        last: &LastReading,
    ) -> Result<(TextSource, Vec<UiLine>, u32, Option<String>), ApiError> {
        let read = ui_lines(seen, recognizer, last, self.store.dir());
        if read.0 == TextSource::Ocr
            && self.note_screen(
                record,
                TextSource::Ocr,
                read.1.iter().map(|l| l.text.as_str()),
            )
        {
            self.save(record)?;
        }
        Ok(read)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trying_resumes_behind_the_last_line_break() {
        assert_eq!(resume_after(b""), 0);
        assert_eq!(resume_after(b"no break yet"), 0);
        assert_eq!(resume_after(b"one\ntwo\nthr"), 8);
        assert_eq!(resume_after(b"one\n"), 4);
        // A line that never ends is not tried from its start for ever.
        let endless = vec![b'x'; SCAN_TAIL_MAX + 10];
        assert_eq!(resume_after(&endless), 10);
        let mut broken_early = b"a\n".to_vec();
        broken_early.extend(vec![b'x'; SCAN_TAIL_MAX + 10]);
        assert_eq!(resume_after(&broken_early), 12);
    }
}
