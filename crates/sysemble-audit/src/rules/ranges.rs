//! Accounts that can take on root's number by a range of numbers they may use
//! (`facts/ranges.rs`).

use std::collections::HashMap;

use super::files::gives;
use super::finding;
use crate::facts::accounts::{switch, Account};
use crate::facts::kernel::release;
use crate::facts::ranges::{asked_from, with_zero, WithZero};
use crate::facts::sysctl::dotted;
use crate::facts::Facts;
use crate::report::Finding;
use crate::text::listed;
use crate::tree::name;

/// What there is to say of them.
#[derive(Default)]
pub(super) struct Ranges {
    pub findings: Vec<Finding>,
    pub notes: Vec<String>,
    /// Why nobody can say who has which.
    pub unseen: Vec<String>,
}

pub(super) fn with_roots_number(facts: &Facts) -> Ranges {
    let mut found = Ranges::default();
    let files = [("/etc/subuid", "newuidmap"), ("/etc/subgid", "newgidmap")];
    for (file, program) in files {
        let mut unseen = Vec::new();
        let given = with_zero(facts.tree, file, &mut unseen);
        let from = asked_elsewhere(facts);
        if given.is_empty() && unseen.is_empty() && from.is_none() {
            continue;
        }
        let known = Known::of(facts);
        let others = given.iter().filter(|one| !known.is_root(&one.owner));
        // Nothing goes by a range where nobody can hand it out.
        let Some((by, unless)) = hands_out(facts, program) else {
            let owners: Vec<&String> = others.map(|one| &one.owner).collect();
            if !owners.is_empty() {
                found.notes.push(format!(
                    "`{file}` has the number 0 in a range of {}, and there is no `{program}` that \
                     has the right to hand it out.",
                    listed(&owners, 3)
                ));
            }
            continue;
        };
        if let Some(from) = from {
            found.unseen.push(format!(
                "`{}` has `{from}` say who may use which other numbers, and that is not on this \
                 disk",
                switch(facts.tree)
            ));
            continue;
        }
        found.unseen.extend(unseen);
        let of = |one: &WithZero| {
            let (what, nobody) = known.called(&one.owner);
            let range = match (program, one.all) {
                (_, true) => {
                    "a range that begins with 0 and has 0 numbers in it. The programs for that \
                     take it for all numbers there are, before 4.20 of `shadow`"
                }
                ("newuidmap", _) => {
                    "a range of numbers that begins with 0, and that is the number of root"
                }
                _ => "a range of groups that begins with 0, and that is the group of root",
            };
            let then = match program {
                "newuidmap" => "it is root whenever it wants to be",
                _ => "it is in that group and in the others of the range whenever it wants to be",
            };
            let why = format!("`{file}` gives it {range}: with `{by}` {then}{unless}.{nobody}");
            finding(what, why)
        };
        found.findings.extend(others.map(of));
    }
    found
}

/// Who there is, now and once the start has run, by name and by number.
struct Known<'a> {
    names: HashMap<&'a str, &'a Account>,
    numbers: HashMap<u32, &'a Account>,
}

impl Known<'_> {
    fn of<'a>(facts: &'a Facts) -> Known<'a> {
        let later = facts.accounts.after.iter();
        let later = later.flat_map(|after| after.accounts.all());
        let mut known = Known {
            names: HashMap::new(),
            numbers: HashMap::new(),
        };
        for account in facts.accounts.all().iter().chain(later) {
            known.names.entry(&account.name).or_insert(account);
            known.numbers.entry(account.uid).or_insert(account);
        }
        known
    }

    fn is_root(&self, owner: &str) -> bool {
        let named = self.names.get(owner);
        matches!(owner, "root" | "0") || named.is_some_and(|account| account.uid == 0)
    }

    /// What to call the owner of a range, who can be a name or a number, and
    /// what is to say where there is no such account.
    fn called(&self, owner: &str) -> (String, &'static str) {
        // The programs hold the text against it: `01000` is no number of anybody.
        let number = owner.parse::<u32>().ok();
        let number = number.filter(|number| number.to_string() == owner);
        let by_number = number.and_then(|number| self.numbers.get(&number));
        match (self.names.get(owner).or(by_number), number) {
            (Some(account), _) => (account.name.clone(), ""),
            (None, Some(_)) => (
                format!("number {owner}"),
                " No account has this number yet: the next one that has gets this as well.",
            ),
            (None, None) => (
                owner.to_string(),
                " No account is called so yet: the next one that is gets this as well.",
            ),
        }
    }
}

/// Who has the ranges in the place of the files. Without the library for that
/// the programs go back to these.
fn asked_elsewhere(facts: &Facts) -> Option<String> {
    let from = asked_from(facts.tree)?;
    let library = format!("libsubid_{from}.so");
    let mut all = facts.elves();
    let there = all.any(|(path, ..)| name(path) == library.as_bytes());
    there.then_some(from)
}

/// The program that hands out such numbers, where it has the right to give away
/// 0, and what that still hangs on.
fn hands_out(facts: &Facts, program: &str) -> Option<(String, String)> {
    let but = without_namespaces(facts);
    let but = but.map(|what| format!(". All that keeps it from that is {what}"));
    let but = but.unwrap_or_default();
    if program == "newgidmap" {
        return Some((gives(facts, program, &["cap_setgid"])?, but));
    }
    if let Some(by) = gives(facts, program, &["cap_setuid", "cap_setfcap"]) {
        return Some((by, but));
    }
    let by = gives(facts, program, &["cap_setuid"])?;
    // For root's own number the kernel asks for the second right as well, since
    // 5.12: files that are given capabilities with it have them outside too.
    let kernels = facts.kernels.kernels.iter();
    let versions: Vec<_> = kernels
        .map(|kernel| release(kernel.version.as_deref()?))
        .collect();
    let older = |version: &Option<(u32, u32)>| version.is_some_and(|one| one < (5, 12));
    if versions.iter().any(older) {
        return Some((by, but));
    }
    let not_known = versions.is_empty() || versions.contains(&None);
    let unless = ", unless the kernel is 5.12 or newer: that one asks for `cap_setfcap` as well";
    not_known.then(|| (by, format!("{unless}{but}")))
}

/// What keeps everybody but root from making the namespace that a range is for.
fn without_namespaces(facts: &Facts) -> Option<String> {
    // The kernels of Debian, and of those who took it over, have the second.
    let keys = [
        "user/max_user_namespaces",
        "kernel/unprivileged_userns_clone",
    ];
    let off = keys.iter().find_map(|key| {
        let (value, by) = facts.sysctl.value(key)?;
        (value == "0").then(|| format!("`{} = 0` in `{by}`", dotted(key)))
    });
    let configs = facts.kernels.in_use();
    let known = !configs.is_empty() && facts.kernels.without_config().is_empty();
    let none = known && configs.iter().all(|one| !one.is("CONFIG_USER_NS", "y"));
    let built = none.then(|| "that the kernel is built without `CONFIG_USER_NS`".to_string());
    off.or(built)
}
