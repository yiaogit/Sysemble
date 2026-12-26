//! Questions about accounts: one for every way each mistake can be written.

use super::draw::Draw;
use super::settings::behind;
use super::soil::{Done, Soil};
use super::{way, Examiner, Plan, Questions};
use crate::system::Login;
use crate::tree::{join, Found};

/// Hashes nobody has a password for.
const SLOW: &str = "$6$Zk3vQmTq$WmKvLbXbVqIuSLmnyIh5nSu1vMCd3pHNvHDTnfKe4nzLqxFQNuhYH3cZ0sPtqzvEhCHXPnfAcKUcmRrhLYk3h/";
const MD5: &str = "$1$Zk3vQmTq$pq3zGkTNRXPYBFkMDmBwz.";
const DES: &str = "syWdYKwx1FT0E";
const FEW_ROUNDS: &str = "$6$rounds=1000$Zk3vQmTq$WmKvLbXbVqIuSLmnyIh5nSu1vMCd3pHNvHDTnfKe4nzLqxFQNuhYH3cZ0sPtqzvEhCHXPnfAcKUcmRrhLYk3h/";
const LITTLE_WORK: &str = "$2b$04$Zk3vQmTqWmKvLbXbVqIuSOlmnyIh5nSu1vMCd3pHNvHDTnfKe4nzK";
const NO_HASH: &str = "correct-horse-battery";
/// A key nobody has the other half of.
pub(super) const KEY: &str =
    "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIEFsbExldHRlcnNBcmVNYWRlVXBGb3JUaGlzRXg nobody\n";

const SHELL: &str = "/bin/sh";
const NONE: &str = "/bin/false";

/// One account as the files have it.
pub(super) struct Entry {
    /// Its number and that of its group, as they are written.
    numbers: String,
    /// What stands for its password in `/etc/passwd`, and what in
    /// `/etc/shadow` if there is a line for it.
    passwd: &'static str,
    shadow: Option<&'static str>,
    shell: &'static str,
    /// In front of the first line instead of behind the last one.
    first: bool,
}

impl Entry {
    pub fn of(
        numbers: impl Into<String>,
        passwd: &'static str,
        shadow: Option<&'static str>,
    ) -> Entry {
        Entry {
            numbers: numbers.into(),
            passwd,
            shadow,
            shell: SHELL,
            first: false,
        }
    }

    pub fn without_shell(self) -> Entry {
        Entry {
            shell: NONE,
            ..self
        }
    }

    fn in_front(self) -> Entry {
        Entry {
            first: true,
            ..self
        }
    }

    pub fn write(&self, soil: &Soil, name: &str) -> Done {
        let (numbers, passwd, shell) = (&self.numbers, self.passwd, self.shell);
        let line = format!("{name}:{passwd}:{numbers}::/home/{name}:{shell}\n");
        soil.change(b"/etc/passwd", 0o644, |old| match self.first {
            true => [line.as_bytes(), &old].concat(),
            false => behind(old, &line),
        })?;
        let Some(hash) = self.shadow else {
            return Ok(());
        };
        let line = format!("{name}:{hash}:20000:0:99999:7:::\n");
        soil.change(b"/etc/shadow", 0o600, |old| behind(old, &line))
    }
}

/// The first line of its kind counts.
pub(super) fn look_in(homes: &Option<(Vec<u8>, String)>, soil: &Soil) -> Done {
    let Some((settings, line)) = homes else {
        return Ok(());
    };
    soil.change(settings, 0o600, |old| {
        match old.starts_with(line.as_bytes()) {
            true => old,
            false => [line.as_bytes(), &old].concat(),
        }
    })
}

impl Examiner<'_> {
    pub(super) fn about_accounts(&self, rule: &'static str, draw: &mut Draw) -> Questions {
        match rule {
            "one-root-account" => self.roots(draw),
            "no-empty-password" => self.empty_passwords(draw),
            "password-hash-strong" => self.weak_hashes(draw),
            "account-files-protected" => self.account_files(),
            _ if self.look.system.is_none() => Questions::none("it needs a declaration"),
            "accounts-as-declared" => self.new_accounts(draw),
            "password-login-as-declared" => self.passwords(draw),
            _ => self.keys(draw),
        }
    }

    /// An account that is a mistake by what stands in its line.
    pub(super) fn entry(&self, draw: &mut Draw, shape: &'static str, entry: Entry) -> Plan {
        let name = draw.name();
        let called = name.clone();
        way(
            name,
            shape,
            Box::new(move |soil| entry.write(soil, &called)),
        )
    }

    /// Numbers of an account that nobody has, and of a group that is there.
    pub(super) fn numbers(&self, from: u32) -> String {
        let group = self.system.groups.as_ref().and_then(|all| all.first());
        let number = self.system.free_number(48_600 + from);
        format!("{number}:{}", group.copied().unwrap_or(0))
    }

    fn roots(&self, draw: &mut Draw) -> Questions {
        let one = |numbers: &str, shadow| Entry::of(numbers, "x", Some(shadow));
        let ways = [
            ("as the last line", one("0:0", SLOW)),
            ("in front of the line of root", one("0:0", "!").in_front()),
            ("as a locked account", one("0:0", "!")),
            (
                "as an account without a shell",
                one("0:0", "*").without_shell(),
            ),
            ("with its number written as 00", one("00:0", "*")),
            ("with nothing in the place of its number", one(":0", "*")),
            ("with a number too large to fit", one("4294967296:0", "*")),
        ];
        let ways = ways.map(|(says, entry)| self.entry(draw, says, entry));
        let mut ways = published(ways.into(), &["accounts_no_uid_except_zero"]);
        let number = |from: u32| self.system.free_number(48_600 + from);
        ways.extend([
            self.range(
                draw,
                "with a range of numbers that has 0 in it",
                ("uid", number(0)),
                |name, _| format!("{name}:0:65536"),
            ),
            self.range(
                draw,
                "with such a range of groups, given to its number",
                ("gid", number(1)),
                |_, number| format!("{number}:0:1"),
            ),
            self.range(
                draw,
                "with a range from 0 that has 0 numbers in it",
                ("uid", number(2)),
                |name, _| format!("{name}:0:0"),
            ),
        ]);
        Questions::of_ways(ways, Vec::new())
    }

    /// An account like any other, with a line in `/etc/subuid` or `/etc/subgid`,
    /// and the program that goes by it as root.
    fn range(
        &self,
        draw: &mut Draw,
        shape: &'static str,
        (of, number): (&'static str, u32),
        line: impl Fn(&str, u32) -> String,
    ) -> Plan {
        let name = draw.name();
        let entry = Entry::of(format!("{number}:{number}"), "x", Some("!"));
        let (called, line) = (name.clone(), format!("{}\n", line(&name, number)));
        let program = self.program().bytes();
        let put = move |soil: &Soil| {
            entry.write(soil, &called)?;
            let hands_out = format!("/usr/bin/new{of}map");
            match soil.there(hands_out.as_bytes()) {
                true => soil.mode(hands_out.as_bytes(), 0o4755)?,
                false => soil.file_of(hands_out.as_bytes(), &program, 0o4755, 0, 0)?,
            }
            let file = format!("/etc/sub{of}");
            soil.change(file.as_bytes(), 0o644, |old| behind(old, &line))
        };
        way(name, shape, Box::new(put))
    }

    fn empty_passwords(&self, draw: &mut Draw) -> Questions {
        let ways = [
            (
                "in the shadow file",
                Entry::of(self.numbers(0), "x", Some("")),
            ),
            (
                "in `/etc/passwd` itself",
                Entry::of(self.numbers(1), "", None),
            ),
            (
                "for an account without a shell",
                Entry::of(self.numbers(2), "x", Some("")).without_shell(),
            ),
            (
                "in the shadow file, with a `*` in `/etc/passwd`",
                Entry::of(self.numbers(3), "*", Some("")),
            ),
        ];
        let ways = ways.map(|(says, entry)| self.entry(draw, says, entry));
        let ways = published(ways.into(), &["no_empty_passwords_etc_shadow"]);
        Questions::of_ways(ways, Vec::new())
    }

    fn weak_hashes(&self, draw: &mut Draw) -> Questions {
        const LOCKED: &str = "!$1$Zk3vQmTq$pq3zGkTNRXPYBFkMDmBwz.";
        let ways = [
            (
                "with MD5, in the shadow file",
                Entry::of(self.numbers(0), "x", Some(MD5)),
            ),
            (
                "with DES, in the shadow file",
                Entry::of(self.numbers(1), "x", Some(DES)),
            ),
            (
                "with too few rounds",
                Entry::of(self.numbers(2), "x", Some(FEW_ROUNDS)),
            ),
            (
                "with bcrypt that takes little work",
                Entry::of(self.numbers(5), "x", Some(LITTLE_WORK)),
            ),
            (
                "as it is typed",
                Entry::of(self.numbers(6), "x", Some(NO_HASH)),
            ),
            (
                "in `/etc/passwd` itself",
                Entry::of(self.numbers(3), MD5, None),
            ),
            (
                "for a locked account",
                Entry::of(self.numbers(4), "x", Some(LOCKED)),
            ),
        ];
        let ways = ways.map(|(says, entry)| self.entry(draw, says, entry));
        let mut ways = published(ways.into(), &["accounts_password_all_shadowed"]);
        let (group, number) = (draw.name(), self.system.free_number(48_600));
        let called = group.clone();
        ways.push(way(
            format!("group {group}"),
            "for a group",
            Box::new(move |soil| {
                let line = format!("{called}:x:{number}:\n");
                soil.change(b"/etc/group", 0o644, |old| behind(old, &line))?;
                let line = format!("{called}:{MD5}::\n");
                soil.change(b"/etc/gshadow", 0o600, |old| behind(old, &line))
            }),
        ));
        Questions::of_ways(ways, Vec::new())
    }

    fn new_accounts(&self, draw: &mut Draw) -> Questions {
        let mut ways = vec![
            (
                "as the last line",
                Entry::of(self.numbers(0), "x", Some("!")).without_shell(),
            ),
            (
                "as the first line",
                Entry::of(self.numbers(1), "x", Some("!"))
                    .without_shell()
                    .in_front(),
            ),
        ];
        let known = self.system.all_accounts().iter().find(|one| one.uid != 0);
        if let Some(other) = known {
            let same = format!("{}:{}", other.uid, other.gid);
            ways.push((
                "with the number of another one",
                Entry::of(same, "x", Some("!")).without_shell(),
            ));
        }
        let ways = ways
            .into_iter()
            .map(|(says, entry)| self.entry(draw, says, entry));
        let ways = ways.collect();
        Questions::of_ways(ways, Vec::new())
    }

    fn passwords(&self, draw: &mut Draw) -> Questions {
        let ways = [
            (
                "in the shadow file",
                Entry::of(self.numbers(0), "x", Some(SLOW)),
            ),
            (
                "in `/etc/passwd` itself",
                Entry::of(self.numbers(1), SLOW, None),
            ),
            (
                "without a password",
                Entry::of(self.numbers(2), "x", Some("")),
            ),
        ];
        let ways = ways.map(|(says, entry)| self.entry(draw, says, entry));
        Questions::of_ways(ways.into(), Vec::new())
    }

    /// Files with keys, wherever the servers look for them.
    fn keys(&self, draw: &mut Draw) -> Questions {
        let homes = self.looks_in_homes();
        let with_account = |draw: &mut Draw, says: &'static str, file: &str, holds: String| {
            let name = draw.name();
            let path = format!("/home/{name}/.ssh/{file}");
            let entry = Entry::of(self.numbers(0), "x", Some("!"));
            let (to, homes) = (path.clone(), homes.clone());
            let put = move |soil: &Soil| {
                look_in(&homes, soil)?;
                entry.write(soil, &name)?;
                soil.file(to.as_bytes(), holds.as_bytes(), 0o600)
            };
            way(path, says, Box::new(put))
        };
        let only = |says: &'static str, path: String| {
            let (to, homes) = (path.clone(), homes.clone());
            let put = move |soil: &Soil| {
                look_in(&homes, soil)?;
                soil.file(to.as_bytes(), KEY.as_bytes(), 0o600)
            };
            way(path, says, Box::new(put))
        };
        let options = format!("# a key\ncommand=\"/bin/true\",no-pty {KEY}");
        let mut ways = vec![
            with_account(
                draw,
                "in `.ssh/authorized_keys`",
                "authorized_keys",
                KEY.to_string(),
            ),
            with_account(
                draw,
                "in `.ssh/authorized_keys2`, behind options",
                "authorized_keys2",
                options,
            ),
            only(
                "in the home of an account that is gone",
                format!("/home/{}/.ssh/authorized_keys", draw.name()),
            ),
        ];
        let skeleton = "/etc/skel/.ssh/authorized_keys".to_string();
        if !self.is_there(skeleton.as_bytes()) {
            ways.push(only("in what every new home is made from", skeleton));
        }
        if let Some(path) = self.where_the_settings_say() {
            ways.push(only("where the server's settings say", path));
        }
        Questions::of_ways(ways, Vec::new())
    }

    /// The places for keys that the settings of the SSH server name.
    fn places_in_the_settings(&self) -> Option<String> {
        let settings = self.ssh_settings().into_iter().next()?;
        let Found::There(settings) = self.tree.read(&settings, 1 << 20) else {
            return None;
        };
        let text = String::from_utf8_lossy(&settings);
        text.lines().find_map(|line| {
            let (key, paths) = line.trim().split_once([' ', '\t', '='])?;
            key.eq_ignore_ascii_case("authorizedkeysfile")
                .then(|| paths.to_string())
        })
    }

    /// The settings, and a line that has the server look in the homes as well
    /// as where it looks now: it may be told of other places alone.
    pub(super) fn looks_in_homes(&self) -> Option<(Vec<u8>, String)> {
        let settings = self.ssh_settings().into_iter().next()?;
        if !self.is_there(&settings) {
            return None;
        }
        let own = self.places_in_the_settings().unwrap_or_default();
        let homes = "AuthorizedKeysFile .ssh/authorized_keys .ssh/authorized_keys2";
        Some((settings, format!("{homes} {own}\n")))
    }

    /// Where the settings of the SSH server send it for the keys of an account
    /// that has no right to log in, if they name a place outside of homes.
    fn where_the_settings_say(&self) -> Option<String> {
        let line = self.places_in_the_settings()?;
        let mut paths = line.split_whitespace();
        let pattern = paths.find(|path| path.starts_with('/') && path.contains("%u"))?;
        let declared = &self.look.system?.accounts;
        let nobody = |name: &str| {
            let login = declared.get(name).map(|account| account.login);
            matches!(login, None | Some(Login::None))
        };
        let mut all = self.system.all_accounts().iter();
        let path = pattern.replace("%u", &all.find(|one| nobody(&one.name))?.name);
        (!path.contains('%') && !self.is_there(path.as_bytes())).then_some(path)
    }

    /// Something wrong with each of the files.
    fn account_files(&self) -> Questions {
        let (other, group) = (self.system.other(), self.system.free_number(48_600));
        let one = |path: &'static str, says: &'static str, mode: u32, uid: u32, gid: u32| {
            let put = move |soil: &Soil| {
                let path = path.as_bytes();
                if !soil.there(path) {
                    soil.file(path, b"", 0o600)?;
                }
                soil.owner(path, uid, gid)?;
                soil.mode(path, mode)
            };
            way(path, says, Box::new(put))
        };
        // The three every system has get everything wrong at once: published
        // rules look at each thing by itself.
        let mut ways = vec![
            one(
                "/etc/passwd",
                "another account's, and open to all",
                0o666,
                other,
                group,
            ),
            one(
                "/etc/group",
                "another account's, and open to all",
                0o666,
                other,
                group,
            ),
            one(
                "/etc/shadow",
                "another account's, and readable by all",
                0o644,
                other,
                0,
            ),
            one("/etc/gshadow", "readable by a group", 0o640, 0, group),
            one("/etc/passwd-", "a copy that is open to all", 0o646, 0, 0),
            one(
                "/etc/shadow-",
                "a copy that is readable by all",
                0o604,
                0,
                0,
            ),
            one(
                "/etc/group-",
                "a copy of another account's",
                0o644,
                other,
                0,
            ),
            one(
                "/etc/gshadow-",
                "a copy that is readable by all",
                0o444,
                0,
                0,
            ),
            one(
                "/etc/security/opasswd",
                "old passwords, readable by all",
                0o644,
                0,
                0,
            ),
        ];
        ways[0].published = &[
            "file_permissions_etc_passwd",
            "file_owner_etc_passwd",
            "file_groupowner_etc_passwd",
        ];
        ways[1].published = &[
            "file_permissions_etc_group",
            "file_owner_etc_group",
            "file_groupowner_etc_group",
        ];
        ways[2].published = &["file_permissions_etc_shadow", "file_owner_etc_shadow"];
        // One thing by itself, and what the permissions do not show.
        let by_list = |path: &'static str, says: &'static str, right: u16| {
            let put =
                move |soil: &Soil| soil.access(path.as_bytes(), &[(true, other, right)], right);
            way(path, says, Box::new(put))
        };
        let only_alone = vec![
            one("/etc/passwd", "root's, and open to all", 0o666, 0, 0),
            one("/etc/shadow", "root's, and readable by all", 0o604, 0, 0),
            by_list("/etc/shadow", "open to one account by an access list", 6),
            by_list(
                "/etc",
                "in a directory open to one account by an access list",
                7,
            ),
        ];
        Questions::of_ways(ways, only_alone)
    }

    /// What only published rules look for: an account whose group is not
    /// there, and PAM letting empty passwords in, each distribution's in its
    /// own file.
    pub(super) fn for_published_only(&self) -> Vec<Plan> {
        let mut draw = Draw::of(self.drawn, "published");
        let number = self.system.free_number(48_700);
        let lost = Entry::of(format!("{number}:{}", number + 40), "x", None).without_shell();
        let mut lost = self.entry(&mut draw, "", lost);
        lost.published = &["gid_passwd_group_same"];
        let stack = |soil: &Soil| {
            let mut done = Err(std::io::ErrorKind::NotFound.into());
            for file in ["common-auth", "system-auth", "password-auth"] {
                let path = join(b"/etc/pam.d", file.as_bytes());
                let line = b"auth sufficient pam_unix.so nullok\n";
                let one = soil.change(&path, 0o644, |old| [&line[..], &old].concat());
                done = done.or(one);
            }
            done
        };
        let mut stack = way("", "", Box::new(stack));
        stack.published = &["no_empty_passwords"];
        vec![lost, stack]
    }
}

/// Say of some ways that published rules have to notice them, too.
fn published(mut ways: Vec<Plan>, rules: &'static [&'static str]) -> Vec<Plan> {
    for way in &mut ways {
        way.published = rules;
    }
    ways
}
