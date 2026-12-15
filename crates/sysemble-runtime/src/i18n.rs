//! The language the runtime answers the current request in.
//!
//! The dispatcher sets it from the request's `client.lang` for as long as the
//! request is being handled on this thread ([`answer_in`]); the text a
//! handler writes for people (notes, summaries, review findings, keep
//! reasons) goes through [`tr`] and [`fill`]. A request that states no
//! language, and any work outside a request, is answered in
//! [`Lang::UNSTATED`] (Chinese), as before protocol 8. Codes, fields and
//! values never depend on it.

use std::cell::Cell;
use std::fmt::Display;

use sysemble_api::Lang;

thread_local! {
    static ANSWER: Cell<Option<Lang>> = const { Cell::new(None) };
}

/// Puts the previous language back when dropped.
#[must_use = "the language holds only while the guard lives"]
pub struct AnswerGuard(Option<Lang>);

impl Drop for AnswerGuard {
    fn drop(&mut self) {
        ANSWER.with(|answer| answer.set(self.0));
    }
}

/// Answer in `lang` on this thread until the guard is dropped.
pub fn answer_in(lang: Lang) -> AnswerGuard {
    AnswerGuard(ANSWER.with(|answer| answer.replace(Some(lang))))
}

/// The language of the request being handled on this thread.
pub fn current() -> Lang {
    ANSWER.with(Cell::get).unwrap_or(Lang::UNSTATED)
}

/// `source` in the current request's language.
pub fn tr(source: &str) -> &str {
    sysemble_api::i18n::tr(current(), source)
}

/// `source` in the current request's language, with `{name}` placeholders
/// filled from `vars`.
pub fn fill(source: &str, vars: &[(&str, &dyn Display)]) -> String {
    sysemble_api::i18n::fill(current(), source, vars)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_language_holds_while_the_guard_lives_and_nests() {
        assert_eq!(current(), Lang::Zh, "unstated");
        {
            let _outer = answer_in(Lang::En);
            assert_eq!(current(), Lang::En);
            {
                let _inner = answer_in(Lang::Zh);
                assert_eq!(current(), Lang::Zh);
            }
            assert_eq!(current(), Lang::En);
        }
        assert_eq!(current(), Lang::Zh);
    }

    #[test]
    fn another_thread_does_not_inherit_it() {
        let _guard = answer_in(Lang::En);
        let other = std::thread::spawn(current).join().unwrap();
        assert_eq!(other, Lang::Zh);
    }
}
