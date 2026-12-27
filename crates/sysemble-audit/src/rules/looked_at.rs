//! How many things each rule goes through. "Nothing found" is worth something
//! only with that beside it.

use super::files::is_the_systems_own;
use super::origin;
use crate::elf::Class;
use crate::facts::contents::Content;
use crate::facts::Facts;
use crate::report::LookedAt;

/// `None` for a table: there the rows say it.
pub(super) fn looked_at(id: &str, facts: &Facts) -> Option<LookedAt> {
    let entries = &facts.walk.entries;
    let accounts = facts.accounts.all().len();
    let programs = || {
        let programs = facts.contents.programs.iter();
        programs.filter(|(_, content)| match content {
            Content::Elf(elf) => matches!(elf.class, Class::Fixed | Class::Anywhere),
            _ => false,
        })
    };
    let (count, one, many) = match id {
        "accounts-as-declared"
        | "one-root-account"
        | "no-empty-password"
        | "password-login-as-declared"
        | "login-keys-as-declared" => (accounts, "account", "accounts"),
        "password-hash-strong" => (
            accounts + facts.accounts.all_groups().len(),
            "account or group",
            "accounts and groups",
        ),
        "account-files-protected" => (
            super::accounts::files_there(facts),
            "account file",
            "account files",
        ),
        "privileged-programs-accounted-for" => {
            let starts = entries.iter().filter(|entry| entry.meta.starts());
            (
                starts.count(),
                "file that can be started",
                "files that can be started",
            )
        }
        "no-file-anyone-can-change" | "no-secrets-on-disk" => {
            let files = entries.iter().filter(|entry| entry.meta.is_file());
            (files.count(), "file", "files")
        }
        "shared-directories-safe" => {
            let directories = entries.iter().filter(|entry| entry.meta.is_directory());
            (directories.count(), "directory", "directories")
        }
        "system-files-owned-by-root" => {
            let own = entries
                .iter()
                .filter(|entry| is_the_systems_own(facts.tree, &entry.path));
            (own.count(), "file or directory", "files and directories")
        }
        "every-owner-exists" | "no-stray-device-files" => {
            (entries.len(), "file or directory", "files and directories")
        }
        "every-file-has-an-origin" => (origin::how_many(facts), "file", "files"),
        "programs-can-start" => {
            let all = facts.contents.programs.iter();
            let starts = all.filter(|(index, _)| entries[*index].meta.starts());
            (starts.count(), "program", "programs")
        }
        "programs-fit-the-machine" | "programs-hardened" | "library-paths-safe" => (
            programs().count(),
            "program or library",
            "programs and libraries",
        ),
        "init-can-start" => {
            let first = usize::from(facts.startup.first.runs.is_some());
            (first, "program", "programs")
        }
        "no-remote-shell-at-boot" => {
            let all = facts.startup.started.len() + facts.startup.scripts.len();
            let first = usize::from(facts.startup.first.runs.is_some());
            (all + first, "program or script", "programs and scripts")
        }
        "kernel-has-its-modules" => (facts.kernels.kernels.len(), "kernel", "kernels"),
        "fstab-points-at-this-disk" => (facts.mounts.mounts.len(), "mount", "mounts"),
        _ => return None,
    };
    Some(LookedAt {
        count: count as u64,
        of: if count == 1 { one } else { many }.to_string(),
    })
}
