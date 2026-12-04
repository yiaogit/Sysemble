//! Which boot stages a target has been seen in (design 0010 §1.2, §1.4, §3).
//!
//! This is logic only: lines of text go in, the list of stages reached comes
//! out. It touches no file and asks no driver.
//!
//! A stage never goes back. What that means differs for the two places a
//! rule can look, because they are known in different ways:
//!
//! * **The serial log is kept whole and in order**, whenever it is read. A
//!   serial match counts when its stage lies beyond every stage the serial
//!   log has been followed to so far — also when the screen was read first
//!   and is already further on: what the log says happened did happen, in
//!   the order it is written. A match for a stage the log is already past
//!   does not count: a kernel's own log mentions the firmware, and that is
//!   not having seen the firmware.
//! * **The screen is seen only at the moments somebody looks.** A screen
//!   match counts when its stage lies beyond every stage recorded so far —
//!   a screen still showing the last words of a stage that is over is not
//!   that stage.
//!
//! Besides:
//!
//! * A line that matched while it was still being written is replaced by
//!   the whole of it once that is there.
//! * A stage recorded on the strength of text recognition is given exact
//!   evidence when a rule matches for it on the serial port or the text
//!   buffer later.
//! * A rule that is for one bootloader or one init system names that family
//!   when it is taken; from then on the rules of the other families of the
//!   same kind are left out. A family, once named, stays.

use serde::{Deserialize, Serialize};
use sysemble_api::{Stage, StageReached, TextSource};

use super::rules::{squeezed, Bootloader, Family, Init, Rule, RuleSet, RuleSource};

/// Most characters of a line that rules are tried on.
pub const LINE_MATCH_MAX: usize = 1024;

/// Most characters of the matching line that are kept with a stage.
pub const LINE_KEEP_MAX: usize = 200;

/// What the judgment keeps about a boot besides the stages themselves: the
/// bootloader and the init system it was found to have, and how far the
/// serial log has been followed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Families {
    #[serde(default)]
    pub bootloader: Option<Bootloader>,
    #[serde(default)]
    pub init: Option<Init>,
    /// The furthest stage a serial match has pointed at in this boot.
    #[serde(default)]
    pub serial_reached: Option<Stage>,
}

impl Families {
    /// Whether rules of `family` are left out: another family of its kind
    /// has been found.
    fn rules_out(&self, family: Family) -> bool {
        match family {
            Family::Bootloader(one) => self.bootloader.is_some_and(|found| found != one),
            Family::Init(one) => self.init.is_some_and(|found| found != one),
        }
    }

    fn found(&mut self, family: Family) {
        match family {
            Family::Bootloader(one) => self.bootloader = Some(one),
            Family::Init(one) => self.init = Some(one),
        }
    }
}

/// The first `count` characters of `text`.
fn first_characters(text: &str, count: usize) -> &str {
    match text.char_indices().nth(count) {
        Some((end, _)) => &text[..end],
        None => text,
    }
}

/// What is known of one boot, as the record of a target keeps it.
pub struct Progress<'a> {
    /// Stages reached, lowest first — which is also the order they were
    /// reached in.
    pub stages: &'a mut Vec<StageReached>,
    pub families: &'a mut Families,
}

impl Progress<'_> {
    /// One line that was seen at `source`, noticed at `at`. Says whether
    /// anything is known now that was not before.
    pub fn line(&mut self, rules: &RuleSet, source: TextSource, line: &str, at: &str) -> bool {
        self.one_line(rules, source, line, at, false)
    }

    /// `resumed`: this line is where reading was taken up again, so it may
    /// be the rest of a line that was seen unfinished the last time.
    fn one_line(
        &mut self,
        rules: &RuleSet,
        source: TextSource,
        line: &str,
        at: &str,
        resumed: bool,
    ) -> bool {
        let (looks_at, spacing_kept) = match source {
            TextSource::Serial => (RuleSource::Serial, true),
            TextSource::Textbuf => (RuleSource::Screen, true),
            TextSource::Ocr => (RuleSource::Screen, false),
        };
        let line = first_characters(line, LINE_MATCH_MAX);
        let squeezed_line;
        let tried = if spacing_kept {
            line
        } else {
            squeezed_line = squeezed(line);
            squeezed_line.as_str()
        };
        if tried.trim().is_empty() {
            return false;
        }
        let mut hits: Vec<&Rule> = rules
            .rules()
            .iter()
            .filter(|rule| rule.source == looks_at && rule.matches(tried, spacing_kept))
            .collect();
        // One line can speak of two stages: the lower one first, so that
        // both are recorded.
        hits.sort_by_key(|rule| rule.stage);
        let mut changed = false;
        for rule in hits {
            changed |= self.take(rule, source, line, at, resumed);
        }
        changed
    }

    /// Text read from where reading left off the last time, every line of
    /// it in order. Its first line may be one that was seen unfinished
    /// then: when it matched already, what is kept of it is made whole.
    pub fn lines(&mut self, rules: &RuleSet, source: TextSource, text: &str, at: &str) -> bool {
        let mut changed = false;
        // Blank lines in front do not count: a line often begins with the
        // carriage return that ends the one before.
        let mut resumed = true;
        for line in text.lines() {
            if line.trim().is_empty() {
                continue;
            }
            changed |= self.one_line(rules, source, line, at, resumed);
            resumed = false;
        }
        changed
    }

    fn take(
        &mut self,
        rule: &Rule,
        source: TextSource,
        line: &str,
        at: &str,
        resumed: bool,
    ) -> bool {
        if rule
            .family
            .is_some_and(|family| self.families.rules_out(family))
        {
            return false;
        }
        let kept = first_characters(line.trim_end(), LINE_KEEP_MAX).to_string();
        // Beyond what this source has shown so far? The serial log is its
        // own time line; the screen is measured against everything known.
        let beyond = match source {
            TextSource::Serial => self
                .families
                .serial_reached
                .is_none_or(|reached| rule.stage > reached),
            TextSource::Textbuf | TextSource::Ocr => {
                self.stages.last().is_none_or(|top| rule.stage > top.stage)
            }
        };
        let at_stage = self
            .stages
            .iter()
            .position(|reached| reached.stage == rule.stage);
        let changed = match at_stage {
            None if beyond => {
                // Kept in the order of the stages, which is the order they
                // were passed in.
                let before = self
                    .stages
                    .iter()
                    .position(|reached| reached.stage > rule.stage)
                    .unwrap_or(self.stages.len());
                self.stages.insert(
                    before,
                    StageReached {
                        stage: rule.stage,
                        source,
                        at: at.to_string(),
                        rule: rule.id.clone(),
                        line: kept,
                    },
                );
                true
            }
            None => false,
            Some(index) => {
                let reached = &mut self.stages[index];
                if resumed
                    && reached.rule == rule.id
                    && reached.source == source
                    && kept.len() > reached.line.len()
                    && kept.starts_with(reached.line.as_str())
                {
                    // The same line, seen before it was finished: now the
                    // rest of it is there.
                    reached.line = kept;
                    true
                } else if !reached.source.is_exact() && source.is_exact() {
                    // Exact evidence for a stage so far only read off a
                    // picture. When it was first seen stays.
                    reached.source = source;
                    reached.rule = rule.id.clone();
                    reached.line = kept;
                    true
                } else {
                    false
                }
            }
        };
        if source == TextSource::Serial && beyond {
            self.families.serial_reached = Some(rule.stage);
        }
        if changed {
            if let Some(family) = rule.family {
                self.families.found(family);
            }
        }
        changed
    }
}

/// The entry that says the target got at least as far as `stage`: the lowest
/// recorded stage that is not below it.
pub fn at_least(stages: &[StageReached], stage: Stage) -> Option<&StageReached> {
    stages.iter().find(|reached| reached.stage >= stage)
}

/// How well it is known that a target got as far as a stage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reached {
    /// It did, and a serial or text-buffer match says so.
    Exactly,
    /// Only text recognition says so.
    Approximately,
    No,
}

/// Whether the target got at least as far as `stage`, and on what strength.
/// Exact evidence for a later stage is exact evidence for this one: a login
/// prompt read off the serial port means the kernel has run.
pub fn reached(stages: &[StageReached], stage: Stage) -> Reached {
    let mut beyond = stages.iter().filter(|reached| reached.stage >= stage);
    match beyond.clone().next() {
        None => Reached::No,
        Some(_) if beyond.any(|reached| reached.source.is_exact()) => Reached::Exactly,
        Some(_) => Reached::Approximately,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stages::rules::RULES_API_VERSION;

    const AT: &str = "2026-12-04T06:00:00.000Z";

    fn rules() -> RuleSet {
        let text = format!(
            "apiVersion: {RULES_API_VERSION}\nrules:\n{}",
            [
                "  - {id: fw, stage: firmware, source: serial, literal: 'BdsDxe: '}",
                "  - {id: fw-screen, stage: firmware, source: screen, literal: 'SeaBIOS (version'}",
                "  - {id: grub, stage: bootloader, source: screen, literal: 'GNU GRUB  version', applies_to: grub}",
                "  - {id: isolinux, stage: bootloader, source: screen, literal: 'ISOLINUX', applies_to: isolinux}",
                "  - {id: kernel, stage: kernel, source: serial, literal: 'Linux version '}",
                "  - {id: efi-in-kernel-log, stage: firmware, source: serial, literal: 'efi: EFI v'}",
                "  - {id: systemd, stage: init, source: serial, literal: 'systemd[1]: ', applies_to: systemd}",
                "  - {id: openrc, stage: init, source: serial, literal: 'OpenRC ', applies_to: openrc}",
                "  - {id: openrc-login, stage: login, source: serial, literal: 'openrc says login', applies_to: openrc}",
                "  - {id: login, stage: login, source: serial, regex: 'login: ?$'}",
                "  - {id: login-screen, stage: login, source: screen, regex: 'login: ?$'}",
                "  - {id: both, stage: initrd, source: serial, literal: 'two things'}",
                "  - {id: both-later, stage: init, source: serial, literal: 'two things'}",
            ]
            .join("\n")
        );
        RuleSet::parse(&[("t.yaml", &text)]).unwrap()
    }

    struct Boot {
        stages: Vec<StageReached>,
        families: Families,
        rules: RuleSet,
    }

    impl Boot {
        fn new() -> Boot {
            Boot {
                stages: Vec::new(),
                families: Families::default(),
                rules: rules(),
            }
        }

        fn sees(&mut self, source: TextSource, line: &str) -> bool {
            Progress {
                stages: &mut self.stages,
                families: &mut self.families,
            }
            .line(&self.rules, source, line, AT)
        }

        fn serial(&mut self, line: &str) -> bool {
            self.sees(TextSource::Serial, line)
        }

        fn reached(&self) -> Vec<(Stage, TextSource, &str)> {
            self.stages
                .iter()
                .map(|reached| (reached.stage, reached.source, reached.rule.as_str()))
                .collect()
        }
    }

    #[test]
    fn stages_are_recorded_as_they_come_with_the_rule_and_the_line() {
        let mut boot = Boot::new();
        assert!(!boot.serial("nothing of note"));
        assert!(!boot.serial(""));
        assert!(boot.serial("BdsDxe: loading Boot0001"));
        assert!(boot.serial("[    0.000000] Linux version 6.1.0-18-amd64   "));
        assert!(boot.serial("debian login: "));
        assert_eq!(
            boot.reached(),
            [
                (Stage::Firmware, TextSource::Serial, "fw"),
                (Stage::Kernel, TextSource::Serial, "kernel"),
                (Stage::Login, TextSource::Serial, "login"),
            ]
        );
        let kernel = &boot.stages[1];
        assert_eq!(kernel.line, "[    0.000000] Linux version 6.1.0-18-amd64");
        assert_eq!(kernel.at, AT);
    }

    #[test]
    fn the_serial_log_does_not_go_back_to_a_stage_it_is_past() {
        let mut boot = Boot::new();
        assert!(boot.serial("[    0.000000] Linux version 6.1.0"));
        // The kernel's own log speaks of the firmware; the firmware was not
        // seen for that.
        assert!(!boot.serial("[    0.000000] efi: EFI v2.70 by EDK II"));
        assert!(!boot.serial("BdsDxe: loading Boot0001"));
        assert!(!boot.sees(TextSource::Textbuf, "    GNU GRUB  version 2.06"));
        // Said again: nothing new.
        assert!(!boot.serial("[    0.000000] Linux version 6.1.0"));
        assert_eq!(
            boot.reached(),
            [(Stage::Kernel, TextSource::Serial, "kernel")]
        );
        // A match that was not taken names no family either.
        assert_eq!((boot.families.bootloader, boot.families.init), (None, None));
    }

    #[test]
    fn what_the_serial_log_says_happened_is_recorded_even_when_the_screen_was_read_first() {
        // Somebody looked at the screen before the serial output was
        // fetched: the prompt is known first.
        let mut boot = Boot::new();
        assert!(boot.sees(TextSource::Ocr, "debian login:"));
        boot.stages[0].at = "looked".to_string();
        // Then the log, from its first line. It is in order and whole: the
        // stages it went through are filled in below the prompt.
        assert!(boot.serial("BdsDxe: loading Boot0001"));
        assert!(boot.serial("[    0.000000] Linux version 6.1.0"));
        // Not what the log is already past.
        assert!(!boot.serial("[    0.000000] efi: EFI v2.70 by EDK II"));
        assert!(boot.serial("[    3.1] systemd[1]: Detected architecture x86-64."));
        assert!(boot.serial("debian login: "));
        assert_eq!(
            boot.reached(),
            [
                (Stage::Firmware, TextSource::Serial, "fw"),
                (Stage::Kernel, TextSource::Serial, "kernel"),
                (Stage::Init, TextSource::Serial, "systemd"),
                (Stage::Login, TextSource::Serial, "login"),
            ]
        );
        // The prompt keeps the moment it was first seen.
        assert_eq!(boot.stages[3].at, "looked");
        assert_eq!(boot.families.serial_reached, Some(Stage::Login));
        assert_eq!(boot.families.init, Some(Init::Systemd));
        // The system restarts itself: the log begins again, the stages do
        // not.
        assert!(!boot.serial("BdsDxe: loading Boot0001"));
        assert!(!boot.serial("[    0.000000] Linux version 6.1.0"));
        assert_eq!(boot.stages.len(), 4);
    }

    #[test]
    fn a_screen_that_still_shows_a_stage_that_is_over_does_not_record_it() {
        let mut boot = Boot::new();
        assert!(boot.serial("[    0.000000] Linux version 6.1.0"));
        // The bootloader's last screen is still up; the firmware's banner
        // was never looked at.
        assert!(!boot.sees(TextSource::Textbuf, "    GNU GRUB  version 2.06"));
        assert!(!boot.sees(TextSource::Textbuf, "SeaBIOS (version 1.16.3)"));
        assert_eq!(
            boot.reached(),
            [(Stage::Kernel, TextSource::Serial, "kernel")]
        );
        // The screen moving on is recorded, and exact evidence the serial
        // log brings for a stage the text screen already gave stays as it
        // is.
        assert!(boot.sees(TextSource::Textbuf, "debian login:"));
        assert!(!boot.serial("debian login: "));
        assert_eq!(
            boot.reached(),
            [
                (Stage::Kernel, TextSource::Serial, "kernel"),
                (Stage::Login, TextSource::Textbuf, "login-screen"),
            ]
        );
        assert_eq!(boot.families.serial_reached, Some(Stage::Login));
    }

    #[test]
    fn a_stage_first_read_off_a_picture_takes_exact_evidence_later_and_keeps_its_time() {
        let mut boot = Boot::new();
        assert!(boot.sees(TextSource::Ocr, "debian   login:"));
        assert_eq!(
            boot.reached(),
            [(Stage::Login, TextSource::Ocr, "login-screen")]
        );
        // Recognition again changes nothing.
        assert!(!boot.sees(TextSource::Ocr, "debian login:"));
        boot.stages[0].at = "earlier".to_string();
        assert!(boot.serial("debian login: "));
        assert_eq!(
            boot.reached(),
            [(Stage::Login, TextSource::Serial, "login")]
        );
        assert_eq!(boot.stages[0].at, "earlier");
        assert_eq!(boot.stages[0].line, "debian login:");
        // Exact evidence is not replaced by other exact evidence.
        assert!(!boot.sees(TextSource::Textbuf, "debian login:"));
        assert_eq!(
            boot.reached(),
            [(Stage::Login, TextSource::Serial, "login")]
        );
    }

    #[test]
    fn a_line_first_seen_unfinished_is_kept_whole_once_it_is() {
        let mut boot = Boot::new();
        let rules = rules();
        let read = |boot: &mut Boot, text: &str| {
            Progress {
                stages: &mut boot.stages,
                families: &mut boot.families,
            }
            .lines(&rules, TextSource::Serial, text, AT)
        };
        // Reading stopped in the middle of a line...
        assert!(read(&mut boot, "nothing\n[    0.000000] Linux version 6.1"));
        boot.stages[0].at = "first seen".to_string();
        // ...and is taken up again at the start of that line.
        assert!(read(
            &mut boot,
            "\n[    0.000000] Linux version 6.1.0-18-amd64 (gcc)\nmore\n"
        ));
        assert_eq!(
            boot.stages[0].line,
            "[    0.000000] Linux version 6.1.0-18-amd64 (gcc)"
        );
        assert_eq!(boot.stages[0].at, "first seen");
        // Only the line reading resumed at can be the rest of one: a later
        // line that begins the same way is another line.
        assert!(!read(
            &mut boot,
            "more\n[    0.000000] Linux version 6.1.0-18-amd64 (gcc) and then some\n"
        ));
        // And a line that is no continuation changes nothing.
        assert!(!read(&mut boot, "Linux version 7\n"));
        assert!(!boot.serial("[    0.000000] Linux version 6.1.0-18-amd64 (gcc) again"));
        assert_eq!(boot.stages.len(), 1);
        assert_eq!(
            boot.stages[0].line,
            "[    0.000000] Linux version 6.1.0-18-amd64 (gcc)"
        );
    }

    #[test]
    fn a_rule_looks_only_where_it_says() {
        let mut boot = Boot::new();
        // A serial rule's words on the screen, and a screen rule's words on
        // the serial port, are nothing.
        assert!(!boot.sees(TextSource::Textbuf, "Linux version 6.1.0"));
        assert!(!boot.serial("SeaBIOS (version 1.16.3)"));
        assert!(boot.sees(TextSource::Textbuf, "SeaBIOS (version 1.16.3)"));
        assert_eq!(
            boot.reached(),
            [(Stage::Firmware, TextSource::Textbuf, "fw-screen")]
        );
    }

    #[test]
    fn text_read_off_a_picture_is_compared_with_blanks_squeezed() {
        let mut boot = Boot::new();
        // The literal has two blanks; recognition gives one, or five.
        assert!(boot.sees(TextSource::Ocr, "GNU GRUB version 2.06"));
        let mut other = Boot::new();
        assert!(other.sees(TextSource::Ocr, "GNU   GRUB     version 2.06"));
        // On a text screen the spacing is the screen's.
        let mut exact = Boot::new();
        assert!(!exact.sees(TextSource::Textbuf, "GNU GRUB version 2.06"));
        assert!(exact.sees(TextSource::Textbuf, "GNU GRUB  version 2.06"));
    }

    #[test]
    fn a_family_that_was_found_leaves_the_others_of_its_kind_out() {
        let mut boot = Boot::new();
        assert!(boot.sees(TextSource::Textbuf, "GNU GRUB  version 2.06"));
        assert_eq!(boot.families.bootloader, Some(Bootloader::Grub));
        assert!(boot.serial("[    1.0] systemd[1]: Detected architecture x86-64."));
        assert_eq!(boot.families.init, Some(Init::Systemd));
        // Another init system's words do not count on this boot — though
        // the stage they point at lies beyond what is known.
        assert!(!boot.serial("openrc says login"));
        // Rules that are for no family always count.
        assert!(boot.serial("debian login: "));
        assert_eq!(
            boot.reached(),
            [
                (Stage::Bootloader, TextSource::Textbuf, "grub"),
                (Stage::Init, TextSource::Serial, "systemd"),
                (Stage::Login, TextSource::Serial, "login"),
            ]
        );

        // The other way round, on another boot.
        let mut other = Boot::new();
        assert!(other.serial("OpenRC 0.52 is starting up Linux"));
        assert!(!other.serial("systemd[1]: hello"));
        assert!(other.serial("openrc says login"));
        assert_eq!(other.families.init, Some(Init::Openrc));
        // A different kind is not touched by it.
        assert_eq!(other.families.bootloader, None);
    }

    #[test]
    fn a_line_that_speaks_of_two_stages_records_both_lower_first() {
        let mut boot = Boot::new();
        assert!(boot.serial("two things"));
        assert_eq!(
            boot.reached(),
            [
                (Stage::Initrd, TextSource::Serial, "both"),
                (Stage::Init, TextSource::Serial, "both-later"),
            ]
        );
    }

    #[test]
    fn long_lines_are_tried_at_their_start_and_kept_short() {
        let mut boot = Boot::new();
        // Beyond the first 1024 characters nothing is looked for.
        let late = format!("{}Linux version 6", "x".repeat(LINE_MATCH_MAX));
        assert!(!boot.serial(&late));
        let early = format!("Linux version 6 {}", "é".repeat(2000));
        assert!(boot.serial(&early));
        assert_eq!(boot.stages[0].line.chars().count(), LINE_KEEP_MAX);
        assert!(boot.stages[0].line.starts_with("Linux version 6 é"));
    }

    #[test]
    fn several_lines_at_once_are_taken_in_order() {
        let mut boot = Boot::new();
        let rules = rules();
        let changed = Progress {
            stages: &mut boot.stages,
            families: &mut boot.families,
        }
        .lines(
            &rules,
            TextSource::Serial,
            "BdsDxe: starting\n\nLinux version 6\nefi: EFI v2\nhost login: ",
            AT,
        );
        assert!(changed);
        let stages: Vec<Stage> = boot.stages.iter().map(|reached| reached.stage).collect();
        assert_eq!(stages, [Stage::Firmware, Stage::Kernel, Stage::Login]);
    }

    fn mark(stage: Stage, source: TextSource) -> StageReached {
        StageReached {
            stage,
            source,
            at: AT.to_string(),
            rule: "r".to_string(),
            line: "l".to_string(),
        }
    }

    #[test]
    fn getting_as_far_as_a_stage_is_being_at_it_or_beyond() {
        let stages = [
            mark(Stage::Kernel, TextSource::Serial),
            mark(Stage::Login, TextSource::Ocr),
        ];
        assert_eq!(
            at_least(&stages, Stage::Firmware).unwrap().stage,
            Stage::Kernel
        );
        assert_eq!(
            at_least(&stages, Stage::Kernel).unwrap().stage,
            Stage::Kernel
        );
        // Skipped stages: the next one that was seen answers for them.
        assert_eq!(
            at_least(&stages, Stage::Initrd).unwrap().stage,
            Stage::Login
        );
        assert_eq!(at_least(&stages, Stage::Login).unwrap().stage, Stage::Login);
        assert!(at_least(&[], Stage::Firmware).is_none());

        assert_eq!(reached(&stages, Stage::Firmware), Reached::Exactly);
        assert_eq!(reached(&stages, Stage::Kernel), Reached::Exactly);
        // Beyond the kernel only recognition speaks.
        assert_eq!(reached(&stages, Stage::Init), Reached::Approximately);
        assert_eq!(reached(&stages, Stage::Login), Reached::Approximately);
        assert_eq!(reached(&[], Stage::Firmware), Reached::No);
        assert_eq!(
            reached(&[mark(Stage::Kernel, TextSource::Serial)], Stage::Login),
            Reached::No
        );
        // Exact evidence for a later stage is exact evidence for this one.
        let later = [
            mark(Stage::Bootloader, TextSource::Ocr),
            mark(Stage::Login, TextSource::Textbuf),
        ];
        assert_eq!(reached(&later, Stage::Bootloader), Reached::Exactly);
    }
}
