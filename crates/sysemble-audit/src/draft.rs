//! A declaration written from what is on the disk.
//!
//! It says what is there, not what should be: with it the system passes the
//! rules that ask for a declaration, and whoever made the system reads it line
//! by line and takes out what does not belong. What is wrong in itself stays
//! wrong, and nothing is ever put under `accept`.

use std::collections::{BTreeMap, BTreeSet};

use crate::elf;
use crate::facts::Facts;
use crate::rules::{accounts, files, origin};
use crate::system::{
    Account, Arch, Component, Login, SystemDeclaration, LIST_MAX, SYSTEM_API_VERSION,
};
use crate::text::shown;
use crate::tree::{name, split};

/// The version of a component nobody has named yet.
const UNKNOWN: &str = "unknown";

pub(crate) fn draft(facts: &Facts) -> SystemDeclaration {
    let system = facts.system();
    let mut draft = SystemDeclaration {
        api_version: SYSTEM_API_VERSION.to_string(),
        name: system.id.unwrap_or_else(|| "unnamed".to_string()),
        version: system.version_id,
        arch: facts.machine.and_then(|(machine, _)| match machine {
            elf::X86_64 => Some(Arch::X86_64),
            elf::AARCH64 => Some(Arch::Aarch64),
            elf::ARM => Some(Arch::Armv7),
            elf::RISCV => Some(Arch::Riscv64),
            _ => None,
        }),
        root_partition: None,
        components: Vec::new(),
        accounts: accounts_of(facts),
        // Which ports are open is not on the disk.
        ports: BTreeSet::new(),
        privileged: files::privileged_programs(facts),
        shared_directories: files::open_directories(facts),
        // Keys on the disk are for somebody to look at.
        secrets: BTreeSet::new(),
        accept: Vec::new(),
    };
    draft.components = if facts.packages.read.is_empty() {
        guessed(facts)
    } else {
        packages(facts)
    };
    kept_valid(draft)
}

fn accounts_of(facts: &Facts) -> BTreeMap<String, Account> {
    let with_keys = accounts::with_keys(facts);
    let mut found = BTreeMap::new();
    for account in facts.accounts.all() {
        let login = if facts.accounts.opens(account) {
            Login::Password
        } else if with_keys.contains(&account.name) {
            Login::Key
        } else {
            Login::None
        };
        found.entry(account.name.clone()).or_insert(Account {
            uid: account.uid,
            login,
        });
    }
    found
}

/// One for each package; which files are its own the database says.
fn packages(facts: &Facts) -> Vec<Component> {
    let mut found: BTreeMap<(String, String), Component> = BTreeMap::new();
    for package in facts.packages.read.iter().flat_map(|(_, all)| all) {
        let version = match package.version.is_empty() {
            true => UNKNOWN.to_string(),
            false => package.version.clone(),
        };
        found
            .entry((package.name.clone(), version.clone()))
            .or_insert_with(|| component(&package.name, &version, Vec::new()));
    }
    let mut components: Vec<Component> = found.into_values().take(LIST_MAX).collect();
    // What was put there by hand.
    let room = LIST_MAX - components.len();
    components.extend(guessed(facts).into_iter().take(room));
    components
}

fn component(name: &str, version: &str, files: Vec<String>) -> Component {
    Component {
        name: name.to_string(),
        version: version.to_string(),
        license: None,
        source: None,
        files,
    }
}

/// Files nobody accounts for, put together by the directory they are in. The
/// name is a guess, and the version is for somebody to find out.
fn guessed(facts: &Facts) -> Vec<Component> {
    let mut found: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for path in origin::without_origin(facts) {
        let plain = path.trim_end_matches('/');
        let called = shown(name(plain.as_bytes()));
        let directory = shown(name(split(plain.as_bytes()).0));
        // `/usr/lib/fonts/.cache` belongs to `fonts`, `/bin/busybox` is
        // BusyBox, and `/bin/` is what is in it.
        const HOLD_ALL: &[&str] = &["", "bin", "sbin", "lib", "lib64", "libexec", "boot", "opt"];
        let guess = if path.ends_with('/') {
            only_program(facts, plain).unwrap_or(called)
        } else if HOLD_ALL.contains(&directory.as_str()) {
            called
        } else {
            directory
        };
        found.entry(guess).or_default().push(path);
    }
    found
        .into_iter()
        .map(|(name, files)| component(&name, UNKNOWN, files))
        .collect()
}

/// The name of the one file a directory has besides links: that of BusyBox,
/// where all the others lead to it.
fn only_program(facts: &Facts, directory: &str) -> Option<String> {
    let mut only = None;
    for called in facts.tree.list(directory.as_bytes()) {
        let path = crate::tree::join(directory.as_bytes(), &called);
        if facts.tree.entry(&path).is_ok_and(|meta| meta.is_file()) {
            if only.is_some() {
                return None;
            }
            only = Some(shown(&called));
        }
    }
    only
}

/// Without what a declaration cannot say, such as a name with a line end in
/// it: a file nobody can declare stays a finding.
fn kept_valid(mut draft: SystemDeclaration) -> SystemDeclaration {
    let alone = |change: &dyn Fn(&mut SystemDeclaration)| {
        let mut one = SystemDeclaration {
            api_version: SYSTEM_API_VERSION.to_string(),
            name: "x".to_string(),
            version: None,
            arch: None,
            root_partition: None,
            components: Vec::new(),
            accounts: BTreeMap::new(),
            ports: BTreeSet::new(),
            privileged: BTreeSet::new(),
            shared_directories: BTreeSet::new(),
            secrets: BTreeSet::new(),
            accept: Vec::new(),
        };
        change(&mut one);
        one.problems().is_empty()
    };
    let plain = |path: &String| {
        alone(&|one| {
            one.privileged.insert(path.clone());
        })
    };
    draft.privileged.retain(|path| plain(path));
    draft.shared_directories.retain(|path| plain(path));
    draft.accounts.retain(|name, account| {
        alone(&|one| {
            one.accounts.insert(name.clone(), account.clone());
        })
    });
    for component in &mut draft.components {
        component.files.retain(|file| {
            // A `*` in a name would mean something else.
            !file.contains('*') && plain(&file.trim_end_matches('/').to_string())
        });
        component.files.truncate(LIST_MAX);
    }
    // One that names no file is one of the package database's, or empty now.
    draft
        .components
        .retain(|one| one.version != UNKNOWN || !one.files.is_empty());
    while draft.privileged.len() > LIST_MAX {
        draft.privileged.pop_last();
    }
    while draft.shared_directories.len() > LIST_MAX {
        draft.shared_directories.pop_last();
    }
    while draft.accounts.len() > LIST_MAX {
        draft.accounts.pop_last();
    }
    draft.components.truncate(LIST_MAX);
    draft
}
