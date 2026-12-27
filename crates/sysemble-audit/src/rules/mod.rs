//! The rules, one function for each. A rule reads the facts and says what it
//! found; here that becomes a result.

pub(crate) mod accounts;
mod as_told;
pub(crate) mod disks;
pub(crate) mod drivers;
pub(crate) mod files;
pub(crate) mod kernel;
pub(crate) mod kernel_build;
mod looked_at;
pub(crate) mod mounted;
pub(crate) mod origin;
pub(crate) mod programs;
mod ranges;
pub(crate) mod runtime;
pub(crate) mod sensitive;
pub(crate) mod ssh;
pub(crate) mod startup;
pub(crate) mod table;
#[cfg(test)]
pub(crate) mod tests;

use self::table::Row;
use crate::catalogue::{Needs, Rule, RULES};
use crate::facts::startup::Holds;
use crate::facts::Facts;
use crate::report::{Finding, Outcome, RuleResult};
use crate::system::SystemDeclaration;
use crate::text::{cut, cut_name, sentence};
use crate::{FINDINGS_MAX, NOTE_MAX};

/// Of the findings of one rule no more are kept in memory: on a disk that
/// everybody can write to there are millions, and no list has room for them.
const KEPT_MAX: usize = 100_000;

/// What a rule says of a system.
#[derive(Debug)]
pub(crate) struct Verdict {
    pub outcome: Outcome,
    pub findings: Vec<Finding>,
    /// Why it could not be answered, or only for a part of the system.
    missing: Vec<String>,
    pub note: Vec<String>,
    pub held: Vec<&'static str>,
    pub unanswered: Vec<&'static str>,
}

impl Verdict {
    fn without_findings(outcome: Outcome) -> Verdict {
        Verdict {
            outcome,
            findings: Vec::new(),
            missing: Vec::new(),
            note: Vec::new(),
            held: Vec::new(),
            unanswered: Vec::new(),
        }
    }

    /// Nothing found is a pass.
    pub fn of(findings: Vec<Finding>) -> Verdict {
        let outcome = match findings.is_empty() {
            true => Outcome::Pass,
            false => Outcome::Fail,
        };
        Verdict {
            findings,
            ..Verdict::without_findings(outcome)
        }
    }

    pub fn not_applicable(why: impl Into<String>) -> Verdict {
        Verdict::without_findings(Outcome::NotApplicable).noting(why)
    }

    pub fn not_answered(why: &str) -> Verdict {
        Verdict::without_findings(Outcome::NotAnswered).in_part(why)
    }

    pub fn noting(mut self, note: impl Into<String>) -> Verdict {
        let note = note.into();
        if !note.is_empty() {
            self.note.push(note);
        }
        self
    }

    /// Part of what the rule is about could not be looked at: without a
    /// finding it is no pass, and nobody knows that there is nothing. Nor is
    /// it known then that a row of a table holds.
    pub fn in_part(mut self, why: &str) -> Verdict {
        if self.outcome != Outcome::Fail {
            self.outcome = Outcome::NotAnswered;
        }
        self.unanswered.append(&mut self.held);
        let why = sentence(why);
        if !self.missing.contains(&why) {
            self.missing.push(why);
        }
        self
    }

    /// The same for all that was not seen of what the rule goes by.
    pub fn without(self, unseen: &[String]) -> Verdict {
        match unseen {
            [] => self,
            [only] => self.in_part(only),
            [first, more @ ..] => {
                let verdict = self.in_part(first);
                verdict.in_part(&format!("and {} more like this", more.len()))
            }
        }
    }
}

pub(crate) fn finding(what: impl Into<String>, why: impl Into<String>) -> Finding {
    Finding {
        what: cut_name(what.into()),
        why: cut(why.into()),
        accepted: None,
        row: None,
        severity: None,
        references: Vec::new(),
        below: 0,
    }
}

/// Hold the system against every rule of the catalogue.
pub(crate) fn all(facts: &Facts) -> Vec<RuleResult> {
    let answers: Vec<(&Rule, Verdict)> = RULES
        .iter()
        .map(|rule| (rule, answered(rule, facts)))
        .collect();
    // Only now all of them have come upon what cannot be read.
    let answers = answers.into_iter();
    answers
        .map(|(rule, verdict)| told(rule, verdict, facts))
        .collect()
}

/// Hold it against one of them.
pub(crate) fn one(rule: &Rule, facts: &Facts) -> RuleResult {
    told(rule, answered(rule, facts), facts)
}

/// Whether a rule says of itself that it asks nothing here.
fn asks_nothing(rule: &Rule, facts: &Facts) -> bool {
    rule.needs == Needs::Declaration && facts.look.system.is_none()
}

fn answered(rule: &Rule, facts: &Facts) -> Verdict {
    let verdict = answer(rule.id, facts);
    // Whatever a rule looks for could be in what nobody saw.
    if asks_nothing(rule, facts) {
        verdict
    } else if !facts.startup.another.is_empty() {
        verdict.without(&facts.startup.another)
    } else if facts.walk.files == 0 {
        verdict.in_part("not one file was seen on the disk")
    } else if facts.walk.damaged {
        verdict.without(&facts.walk.unseen)
    } else {
        verdict
    }
}

fn told(rule: &Rule, verdict: Verdict, facts: &Facts) -> RuleResult {
    // What the disk gave an error for may be what any rule looked for, whichever
    // of them came upon it.
    let verdict = match asks_nothing(rule, facts) {
        true => verdict,
        false => verdict.without(&facts.tree.faults()),
    };
    let looked_at = looked_at::looked_at(rule.id, facts);
    // Nothing found where there was nothing: that is no pass.
    let none = looked_at.as_ref().is_some_and(|looked| looked.count == 0);
    let verdict = match verdict.outcome == Outcome::Pass && none {
        true => verdict.in_part("nothing of what it is about is among the system's files"),
        false => verdict,
    };
    let result = RuleResult {
        looked_at,
        ..finish(rule, verdict, facts.look.system)
    };
    #[cfg(test)]
    let result = facts.tree.given.on_the_way(result);
    result
}

fn answer(id: &str, facts: &Facts) -> Verdict {
    match id {
        "accounts-as-declared" => accounts::as_declared(facts),
        "one-root-account" => accounts::one_root(facts),
        "no-empty-password" => accounts::no_empty_password(facts),
        "password-login-as-declared" => accounts::password_login(facts),
        "password-hash-strong" => accounts::slow_hash(facts),
        "account-files-protected" => accounts::files_protected(facts),
        "login-keys-as-declared" => accounts::login_keys(facts),
        "privileged-programs-accounted-for" => files::privileged(facts),
        "no-file-anyone-can-change" => files::open_files(facts),
        "shared-directories-safe" => files::shared_directories(facts),
        "system-files-owned-by-root" => files::owned_by_root(facts),
        "every-owner-exists" => files::owners_exist(facts),
        "sensitive-files-protected" => sensitive::protected(facts),
        "no-stray-device-files" => files::device_files(facts),
        "no-secrets-on-disk" => files::secrets(facts),
        "every-file-has-an-origin" => origin::every_file(facts),
        "programs-can-start" => programs::can_start(facts),
        "programs-fit-the-machine" => programs::fit_the_machine(facts),
        "programs-hardened" => programs::hardened(facts),
        "library-paths-safe" => programs::library_paths(facts),
        "init-can-start" => startup::first_program(facts),
        "no-remote-shell-at-boot" => startup::no_remote_shell(facts),
        "ssh-server-settings" => ssh::settings(facts),
        "kernel-has-its-modules" => kernel::has_its_modules(facts),
        "kernel-settings" => kernel_build::settings(facts),
        "kernel-runtime-settings" => {
            runtime::settings(facts).without(&facts.startup.closed(Holds::Settings))
        }
        "unneeded-drivers-kept-out" => drivers::kept_out(facts),
        "fstab-points-at-this-disk" => {
            disks::fstab(facts).without(&facts.startup.closed(Holds::Mounts))
        }
        "mounts-restricted" => {
            mounted::restricted(facts).without(&facts.startup.closed(Holds::Mounts))
        }
        // A test sees to it that there is none.
        other => Verdict::not_answered(&format!("the rule `{other}` is not written")),
    }
}

/// The rows of a rule that is a table.
pub(crate) fn rows(id: &str) -> Vec<&'static Row> {
    match id {
        "ssh-server-settings" => ssh::TABLE.iter().map(|one| &one.row).collect(),
        "kernel-settings" => kernel_build::TABLE.iter().map(|one| &one.row).collect(),
        "unneeded-drivers-kept-out" => drivers::TABLE.iter().map(|one| &one.row).collect(),
        "kernel-runtime-settings" => runtime::TABLE.iter().map(|one| &one.row).collect(),
        "mounts-restricted" => mounted::TABLE.iter().map(|one| &one.row).collect(),
        "sensitive-files-protected" => sensitive::TABLE.iter().map(|one| &one.row).collect(),
        _ => Vec::new(),
    }
}

/// The rules of the SCAP Security Guide that a rule without rows stands for.
pub(crate) fn upstream(id: &str) -> &'static [&'static str] {
    match id {
        "one-root-account" => &["accounts_no_uid_except_zero"],
        "no-empty-password" => &["no_empty_passwords_etc_shadow"],
        "account-files-protected" => &[
            "file_groupowner_etc_passwd",
            "file_owner_etc_passwd",
            "file_permissions_etc_passwd",
            "file_groupowner_etc_group",
            "file_owner_etc_group",
            "file_permissions_etc_group",
            "file_groupowner_etc_shadow",
            "file_owner_etc_shadow",
            "file_permissions_etc_shadow",
            "file_groupowner_etc_gshadow",
            "file_owner_etc_gshadow",
            "file_permissions_etc_gshadow",
            "file_groupowner_backup_etc_passwd",
            "file_owner_backup_etc_passwd",
            "file_permissions_backup_etc_passwd",
            "file_groupowner_backup_etc_group",
            "file_owner_backup_etc_group",
            "file_permissions_backup_etc_group",
            "file_groupowner_backup_etc_shadow",
            "file_owner_backup_etc_shadow",
            "file_permissions_backup_etc_shadow",
            "file_groupowner_backup_etc_gshadow",
            "file_owner_backup_etc_gshadow",
            "file_permissions_backup_etc_gshadow",
            "file_groupowner_etc_security_opasswd",
            "file_owner_etc_security_opasswd",
            "file_permissions_etc_security_opasswd",
        ],
        "privileged-programs-accounted-for" => &[
            "file_permissions_unauthorized_suid",
            "file_permissions_unauthorized_sgid",
        ],
        "shared-directories-safe" => &["dir_perms_world_writable_sticky_bits"],
        "no-file-anyone-can-change" => &["file_permissions_unauthorized_world_writable"],
        "system-files-owned-by-root" => &[
            "file_ownership_binary_dirs",
            "dir_ownership_binary_dirs",
            "file_ownership_library_dirs",
            "dir_ownership_library_dirs",
            "dir_system_commands_root_owned",
        ],
        "every-owner-exists" => &[
            "no_files_unowned_by_user",
            "file_permissions_ungroupowned",
            "no_files_or_dirs_unowned_by_user",
            "no_files_or_dirs_ungroupowned",
        ],
        _ => &[],
    }
}

/// One after the other, and none in part but where it is too long by itself.
fn together(notes: Vec<String>) -> String {
    /// `And 12 more like these.`
    const ROOM: usize = 32;
    let mut all = String::new();
    let count = notes.len();
    for (index, note) in notes.into_iter().enumerate() {
        let note = cut(note);
        if all.len() + 1 + note.len() + ROOM > NOTE_MAX {
            all.push_str(&format!(" And {} more like these.", count - index));
            break;
        }
        if index > 0 {
            all.push(' ');
        }
        all.push_str(&note);
    }
    all
}

fn finish(rule: &Rule, verdict: Verdict, system: Option<&SystemDeclaration>) -> RuleResult {
    let mut findings = verdict.findings;
    for one in &mut findings {
        one.accepted = system
            .and_then(|system| system.accepted(rule.id, &one.what))
            .map(|because| cut(because.to_string()));
    }
    let count = findings.len();
    let accepted = findings.iter().filter(|one| one.accepted.is_some()).count() as u64;
    // Those that nobody has accepted come first.
    findings.sort_by_key(|one| one.accepted.is_some());
    let mut note = verdict.missing;
    if count > FINDINGS_MAX {
        note.push(format!("{FINDINGS_MAX} of {count} findings are listed."));
    }
    note.extend(verdict.note);
    findings.truncate(KEPT_MAX);
    RuleResult {
        count: count as u64,
        findings,
        accepted,
        note: (!note.is_empty()).then(|| together(note)),
        held: verdict.held.into_iter().map(str::to_string).collect(),
        unanswered: verdict.unanswered.into_iter().map(str::to_string).collect(),
        ..RuleResult::unexamined(rule.id, verdict.outcome)
    }
}
