//! Typing the text of the user's clipboard into the machine (MV contract
//! 2.8): what can be typed, what the user is asked, and one run of it, key by
//! key. The rules and the words are the macOS helper's (`Typing.swift`).
//!
//! The text goes into no event, no log line and no message.

use std::collections::VecDeque;
use std::time::Duration;

use sysemble_api::Lang;

use super::keys;

/// After newlines were made one character each.
pub const LIMIT: usize = 600;
/// How much of the text the question shows.
const PREVIEW: usize = 80;
/// Between two keys going down or up. QEMU hands one on every ten
/// milliseconds and keeps the others waiting; when too many wait it loses some,
/// and a release that is lost is a key that repeats (LX19).
pub const PACE: Duration = Duration::from_millis(10);

/// Why nothing is typed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    NoText,
    TooLong,
    /// The first character without a key, counted from one.
    NoKey(usize),
    /// The machine is paused.
    NotRunning,
}

/// A text that can be typed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Text(Vec<char>);

/// Look at what is on the clipboard; nothing is on it when a file is.
pub fn check(clipboard: Option<&str>) -> Result<Text, Refusal> {
    let raw = clipboard
        .filter(|text| !text.is_empty())
        .ok_or(Refusal::NoText)?;
    let mut characters = Vec::new();
    let mut after_return = false;
    for character in raw.chars() {
        if std::mem::replace(&mut after_return, character == '\r') && character == '\n' {
            continue;
        }
        let character = if character == '\r' { '\n' } else { character };
        // A huge clipboard costs no more than a small one.
        if characters.len() > LIMIT {
            break;
        }
        if keys::of_character(character).is_none() {
            return Err(Refusal::NoKey(characters.len() + 1));
        }
        characters.push(character);
    }
    if characters.len() > LIMIT {
        return Err(Refusal::TooLong);
    }
    Ok(Text(characters))
}

impl Text {
    /// Every line is run by whatever reads it.
    pub fn needs_a_yes(&self) -> bool {
        self.0.contains(&'\n')
    }

    /// A newline at the very end begins no other line.
    fn lines(&self) -> usize {
        let newlines = self.0.iter().filter(|sign| **sign == '\n').count();
        newlines + usize::from(self.0.last() != Some(&'\n'))
    }

    fn preview(&self) -> String {
        let shown = self.0.iter().take(PREVIEW).map(|sign| match sign {
            '\n' => '⏎',
            '\t' => '⇥',
            sign => *sign,
        });
        let more = (self.0.len() > PREVIEW).then_some('…');
        shown.chain(more).collect()
    }
}

/// Something the user is told, or asked when there is something to say yes to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sheet {
    pub message: String,
    pub detail: String,
    pub yes: Option<&'static str>,
    pub no: &'static str,
}

fn say(lang: Lang, zh: &'static str, en: &'static str) -> &'static str {
    match lang {
        Lang::Zh => zh,
        Lang::En => en,
    }
}

pub fn refusal(refusal: Refusal, lang: Lang) -> Sheet {
    let nothing = say(lang, "没有敲入任何内容。", "Nothing was typed. ");
    let (message, detail) = match refusal {
        Refusal::NoText => (
            say(
                lang,
                "剪贴板里没有文字",
                "There is no text on the clipboard.",
            ),
            say(
                lang,
                "复制的文件或图片不算文字。",
                "A copied file or picture is not text.",
            )
            .to_owned(),
        ),
        Refusal::TooLong => (
            say(lang, "文字太长", "The text is too long."),
            match lang {
                Lang::Zh => format!("一次最多敲入 {LIMIT} 个字符。"),
                Lang::En => format!("At most {LIMIT} characters can be typed at a time."),
            },
        ),
        Refusal::NoKey(position) => (
            say(
                lang,
                "文字里有不能敲入的字符",
                "The text has a character that cannot be typed.",
            ),
            match lang {
                Lang::Zh => format!(
                    "第一个在第 {position} 个字符。\
                     只能敲入美式键盘上的字母、数字、符号，以及空格、制表和换行。"
                ),
                Lang::En => format!(
                    "The first one is character {position}. Only the letters, digits and signs \
                     of a US keyboard, spaces, tabs and newlines can be typed."
                ),
            },
        ),
        Refusal::NotRunning => (
            say(lang, "这台机器没有在运行", "The machine is not running."),
            say(lang, "先让机器继续运行。", "Resume the machine first.").to_owned(),
        ),
    };
    Sheet {
        message: message.to_owned(),
        detail: format!("{nothing}{detail}"),
        yes: None,
        no: say(lang, "好", "OK"),
    }
}

pub fn question(text: &Text, lang: Lang) -> Sheet {
    let (lines, preview) = (text.lines(), text.preview());
    match lang {
        Lang::Zh => Sheet {
            message: format!("这段文字有 {lines} 行"),
            detail: format!("每一行会像按了回车一样被执行。\n\n开头 {PREVIEW} 个字符：\n{preview}"),
            yes: Some("敲入"),
            no: "取消",
        },
        Lang::En => Sheet {
            message: match lines {
                1 => "The text has 1 line.".to_owned(),
                lines => format!("The text has {lines} lines."),
            },
            detail: format!(
                "Each line will be run as if Return were pressed.\n\n\
                 The first {PREVIEW} characters:\n{preview}"
            ),
            yes: Some("Type"),
            no: "Cancel",
        },
    }
}

/// One text on its way.
#[derive(Debug)]
pub struct Run {
    left: VecDeque<(u32, bool)>,
    /// What this run holds down in the machine.
    held: Vec<u32>,
    sent: usize,
    total: usize,
}

impl Run {
    pub fn new(text: &Text) -> Self {
        let mut left = VecDeque::new();
        for sign in &text.0 {
            let Some((key, shift)) = keys::of_character(*sign) else {
                continue;
            };
            if shift {
                left.push_back((keys::SHIFT[0], true));
            }
            left.extend([(key, true), (key, false)]);
            if shift {
                left.push_back((keys::SHIFT[0], false));
            }
        }
        Self {
            left,
            held: Vec::new(),
            sent: 0,
            total: text.0.len(),
        }
    }

    /// The next key and whether it goes down; `None` at the end.
    pub fn step(&mut self) -> Option<(u32, bool)> {
        let (key, down) = self.left.pop_front()?;
        if down {
            self.held.push(key);
            self.sent += usize::from(key != keys::SHIFT[0]);
        } else {
            self.held.retain(|held| *held != key);
        }
        Some((key, down))
    }

    /// What has to come up when it is broken off, the last one first.
    pub fn held(&self) -> impl Iterator<Item = u32> + '_ {
        self.held.iter().rev().copied()
    }

    /// Characters whose key went down.
    pub fn sent(&self) -> usize {
        self.sent
    }

    pub fn progress(&self, lang: Lang) -> String {
        let (sent, total) = (self.sent, self.total);
        match lang {
            Lang::Zh => format!("正在敲入 {sent}/{total}，按任意键停止"),
            Lang::En => format!("Typing {sent}/{total}, any key stops it"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(raw: &str) -> Text {
        check(Some(raw)).expect("a text that can be typed")
    }

    #[test]
    fn what_can_be_typed_is_decided_before_the_first_key() {
        assert_eq!(check(None), Err(Refusal::NoText));
        assert_eq!(check(Some("")), Err(Refusal::NoText));
        assert_eq!(
            text("a\r\nb\rc\n\nd").0,
            "a\nb\nc\n\nd".chars().collect::<Vec<_>>()
        );
        assert_eq!(text("\r\n").0, ['\n']);
        assert_eq!(check(Some("a\r\nb\r\né")), Err(Refusal::NoKey(5)));
        assert_eq!(check(Some("你")), Err(Refusal::NoKey(1)));
        assert_eq!(text(&"x".repeat(LIMIT)).0.len(), LIMIT);
        assert_eq!(check(Some(&"x".repeat(LIMIT + 1))), Err(Refusal::TooLong));
        // Counted after two signs became one.
        assert!(check(Some(&"\r\n".repeat(LIMIT))).is_ok());
        assert_eq!(
            check(Some(&("x".repeat(LIMIT + 1) + "你"))),
            Err(Refusal::TooLong)
        );
    }

    #[test]
    fn the_question_counts_lines_and_shows_the_beginning() {
        assert!(!text("ls").needs_a_yes());
        assert!(text("ls\n").needs_a_yes());
        assert_eq!(
            question(&text("ls\n"), Lang::En).message,
            "The text has 1 line."
        );
        assert_eq!(
            question(&text("a\n\tb\nc"), Lang::Zh).message,
            "这段文字有 3 行"
        );
        let asked = question(&text(&("a\n\tb".to_owned() + &"x".repeat(100))), Lang::En);
        assert!(asked
            .detail
            .ends_with(&("a⏎⇥b".to_owned() + &"x".repeat(76) + "…")));
        assert_eq!(asked.yes, Some("Type"));
        for why in [
            Refusal::NoText,
            Refusal::TooLong,
            Refusal::NoKey(7),
            Refusal::NotRunning,
        ] {
            for lang in [Lang::Zh, Lang::En] {
                let sheet = refusal(why, lang);
                assert!(sheet.yes.is_none() && !sheet.message.is_empty());
                assert_eq!(sheet.detail.contains('7'), why == Refusal::NoKey(7));
            }
        }
    }

    #[test]
    fn a_run_presses_and_lets_go_of_every_key() {
        let mut run = Run::new(&text("aB\n"));
        let mut all = Vec::new();
        while let Some(step) = run.step() {
            all.push(step);
        }
        assert_eq!(
            all,
            [
                (0x1e, true),
                (0x1e, false),
                (0x2a, true),
                (0x30, true),
                (0x30, false),
                (0x2a, false),
                (0x1c, true),
                (0x1c, false),
            ]
        );
        assert_eq!((run.sent(), run.held().count()), (3, 0));
    }

    #[test]
    fn a_run_that_is_broken_off_knows_what_it_holds() {
        let mut run = Run::new(&text("aBc"));
        for _ in 0..4 {
            run.step();
        }
        assert_eq!(run.held().collect::<Vec<_>>(), [0x30, 0x2a]);
        assert_eq!(run.sent(), 2);
        assert_eq!(run.progress(Lang::En), "Typing 2/3, any key stops it");
    }
}
