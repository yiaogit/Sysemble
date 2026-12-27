//! What is started for accounts: by a systemd of their own, and by the shell of
//! somebody who is logged in without being asked for a password.

use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Arc;

use super::hooks::LOGIN;
use super::shell::{Variables, Words, MARK};
use super::systemd::{Units, Walk};
use super::{Happens, How, LoggedIn, Reader};
use crate::text::shown;
use crate::tree::join;

/// Programs that give somebody a shell of his own.
const SHELLS: &[&str] = &["sshd", "dropbear", "login", "agetty", "getty", "mingetty"];

/// What the shells read then: for everybody, and for root.
const PROFILES: &[&str] = &[
    "/etc/profile",
    "/etc/bash.bashrc",
    "/etc/bashrc",
    "/etc/zsh/z*",
    "/etc/zshenv",
    "/etc/zprofile",
    "/etc/zshrc",
    "/etc/csh.*",
    "/etc/fish/config.fish",
    "/etc/fish/conf.d/*.fish",
    "/root/.profile",
    "/root/.bash_profile",
    "/root/.bash_login",
    "/root/.bashrc",
    "/root/.zshenv",
    "/root/.zprofile",
    "/root/.zshrc",
    "/root/.zlogin",
    "/root/.login",
    "/root/.cshrc",
];

/// The home of each account, and whether it is root's number.
pub(super) type Homes = BTreeMap<Vec<u8>, (bool, Vec<u8>)>;

impl Reader<'_> {
    fn account(&mut self, user: &[u8]) -> Option<(bool, Vec<u8>)> {
        if self.accounts.is_none() {
            let mut homes = Homes::new();
            let bytes = self.says(b"/etc/passwd").unwrap_or_default();
            for line in bytes.split(|b| *b == b'\n') {
                let fields: Vec<&[u8]> = line.split(|b| *b == b':').collect();
                if let [name, _, number, _, _, home, ..] = fields[..] {
                    // Of two lines for one name the first counts.
                    let own = homes.entry(name.to_vec());
                    own.or_insert_with(|| (number == b"0", home.to_vec()));
                }
            }
            self.accounts = Some(Rc::new(homes));
        }
        let own = self.accounts.as_ref()?.get(user).cloned();
        own.or_else(|| (user == b"root").then(|| (true, b"/root".to_vec())))
    }

    /// Units a user's own systemd starts: for those who linger with the system,
    /// for everybody as soon as he logs in.
    pub(super) fn units_of_users(&mut self) {
        /// The units of all of them together, and as much as so many for each.
        const MOST: usize = 20_000;
        const EACH: usize = 10;
        let mut read = 0;
        for user in self.tree.list(b"/var/lib/systemd/linger") {
            if read > MOST {
                let says = "names more accounts with units of their own than are read";
                self.not_read(b"/var/lib/systemd/linger", says);
                break;
            }
            let Some((root, home)) = self.account(&user) else {
                let says =
                    "lets somebody's units start with the system who is not in `/etc/passwd`";
                self.not_read(&join(b"/var/lib/systemd/linger", &user), says);
                continue;
            };
            read += EACH + self.units_of(Some((&user, &home)), root, Happens::default());
        }
        self.units_of(None, false, Happens::when(LOGIN));
    }

    /// Gives back how many there are.
    fn units_of(&mut self, whose: Option<(&[u8], &[u8])>, root: bool, when: Happens) -> usize {
        let Some(units) = Units::of_user(self.tree, whose) else {
            return 0;
        };
        let mut walk = Walk::default();
        walk.ask(b"default.target".to_vec(), when);
        let all = walk.go_on(&units);
        for unit in &all {
            self.unit(&units, unit, None, Some(root));
        }
        self.found.unseen.extend(units.unseen.take());
        all.len()
    }

    /// Somebody is logged in by itself, as this file says.
    pub(super) fn logs_in(&mut self, by: &[u8], user: &[u8], how: How) {
        self.found.logs_in.insert(LoggedIn {
            by: by.to_vec(),
            user: user.to_vec(),
            only: how.only.map(|only| Arc::clone(&self.only[only.0])),
        });
        self.profile_of(user, how);
    }

    /// What the shell of somebody reads who is logged in by itself.
    pub(super) fn profile_of(&mut self, user: &[u8], how: How) {
        /// So many accounts are looked at when it can be any of them.
        const ANYBODY: usize = 1000;
        if user.contains(&b'$') || user.contains(&MARK) {
            // `agetty --autologin $USER`, written by a script that asks who.
            let _ = self.account(b"root");
            let all = self.accounts.clone().unwrap_or_default();
            for user in all
                .keys()
                .filter(|user| !user.contains(&b'$'))
                .take(ANYBODY)
            {
                self.profile_of(user, how);
            }
            return;
        }
        let Some((root, home)) = self.account(user) else {
            let says = format!("`{}` is logged in by itself and is no account", shown(user));
            crate::tree::tell(&mut self.found.unseen, says);
            return;
        };
        let how = How {
            as_root: root,
            ..how
        };
        let mut known = Variables::new().given(Words::none(), Some(home.clone()));
        known.insert(b"HOME".to_vec(), home.clone());
        let own = [
            &b".bash_profile"[..],
            b".bash_login",
            b".profile",
            b".zprofile",
            b".login",
        ];
        let own = own.map(|file| join(&home, file));
        let all = [&b"/etc/profile"[..], b"/etc/zprofile", b"/etc/zsh/zprofile"];
        for path in all.into_iter().chain(own.iter().map(Vec::as_slice)) {
            self.script(path, how, &known, 0);
        }
    }
    /// What a login reads that somebody has to be let in for. After all that
    /// starts by itself, which may have read the same.
    pub(super) fn profiles_of_logins(&mut self) {
        let called = |program: &&str| self.called.contains(program.as_bytes());
        // Of a first program that is not known nobody can say what it starts.
        let is_known = self.found.first_is_unknown().is_none();
        if is_known && !SHELLS.iter().any(called) {
            return;
        }
        let before = (self.found.scripts.clone(), self.found.by_root.clone());
        for path in self.files(PROFILES) {
            self.script_for_a_shell(&path, How::root().when(LOGIN), &Variables::new(), 0);
        }
        // They are nothing that the system runs: no package accounts for some of
        // them on systems that are as they should be.
        (self.found.scripts, self.found.by_root) = before;
    }
}
