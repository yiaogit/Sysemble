//! What a system makes when it starts for the first time: accounts and settings
//! that no `/etc/passwd` and no `sshd_config` has yet. What is written on the
//! disk is known, a name and what the account may do; what comes from outside,
//! a password or a key, is not.

use std::collections::BTreeSet;

use super::hooks::is_a_way;
use super::systemd::written;
use super::yaml::Node;
use super::{How, Reader};
use crate::facts::accounts::Accounts;
use crate::facts::new_accounts::{homes_are_open, in_groups};
use crate::text::{cut_name, listed, shown};
use crate::tree::{name, Found};

/// Something that is made at the first start, and the file that says so.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FirstStart {
    pub by: Vec<u8>,
    /// Who makes it: `cloud-init`, `ignition`, `systemd`.
    pub with: &'static str,
    /// It is not sure that it comes to this: cloud-init looks for data for this
    /// machine first, and nobody finds that on the disk.
    pub perhaps: bool,
    pub makes: Makes,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Makes {
    Account(NewAccount),
    /// For an account that may be there already.
    PasswordOf(String, Password),
    KeyOf(String),
    /// `ssh_pwauth`: the SSH server is told to take passwords, or not to.
    SshPasswords(bool),
    /// `disable_root: false`: root gets the keys of the first account, too.
    RootOverSsh,
    /// Whoever sits at the console is asked for root's password.
    RootAsked,
}

/// What the rules for sudo or doas that are written with an account let it do.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum AsRoot {
    #[default]
    Nothing,
    /// Some commands.
    Some,
    /// Everything, and it is asked for its password.
    Asked,
    NotAsked,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Password {
    /// None is written, and nobody can log in with one unless it comes from
    /// outside.
    #[default]
    None,
    /// A hash of it is on the disk.
    Hash,
    /// It is on the disk as it is typed.
    Plain,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct NewAccount {
    pub name: String,
    /// It is on the disk already, and only gets what the settings say of it.
    pub is_there: bool,
    /// Those it is put into.
    pub groups: Vec<String>,
    pub as_root: AsRoot,
    pub password: Password,
    /// The files with keys for SSH that let somebody in as it, and how many are
    /// in each.
    pub keys: Vec<(Vec<u8>, usize)>,
    /// Files besides the one that names it in which something of this stands.
    pub others: BTreeSet<Vec<u8>>,
    /// Everybody can read what is in the home it gets, by the settings of the
    /// program that makes it.
    pub open_home: bool,
}

impl NewAccount {
    /// Something of it is in this file as well; `by` is the one that names it.
    fn is_in(&mut self, file: &[u8], by: &[u8]) {
        if file != by {
            self.others.insert(file.to_vec());
        }
    }

    fn has_keys(&mut self, keys: Option<(&[u8], &Node)>, by: &[u8]) {
        let Some((file, keys)) = keys.filter(|(_, keys)| !keys.items().is_empty()) else {
            return;
        };
        self.keys.push((file.to_vec(), keys.items().len()));
        self.is_in(file, by);
    }

    /// Where all of this stands; `by` is the file that names it.
    fn files(&self, by: String) -> String {
        let others = self.others.iter().map(|file| shown(file));
        let files: Vec<String> = [by].into_iter().chain(others).collect();
        listed(&files, 3)
    }
}

impl FirstStart {
    /// The sentence for whoever reads the report.
    pub fn says(&self) -> String {
        let (with, by) = (self.with, shown(&self.by));
        let when = match self.perhaps {
            true => "when it finds data for this machine at the first start",
            false => "at the first start",
        };
        match &self.makes {
            Makes::Account(account) if account.is_there => {
                let root = match account.as_root {
                    AsRoot::Nothing => "",
                    AsRoot::Some => ", which may then do some things as root",
                    AsRoot::Asked => ", which may then do everything as root with its password",
                    AsRoot::NotAsked => {
                        ", which may then do everything as root without being asked for a password"
                    }
                };
                let password = match account.password {
                    Password::None => "no password",
                    Password::Hash => "the hash of a password",
                    Password::Plain => "a password as it is typed",
                };
                let keys = match account.keys.iter().map(|(_, keys)| keys).sum() {
                    0usize => "no key",
                    1 => "one key",
                    _ => "several keys",
                };
                let groups = match &account.groups[..] {
                    [] => String::new(),
                    [one] => format!(" and puts it into the group `{one}`"),
                    several => format!(" and puts it into the groups {}", listed(several, 6)),
                };
                format!(
                    "{with} changes the account `{}`, which is there already,{groups} {when} \
                     ({}){root}. Its settings have {password} for it and {keys}; what comes from \
                     outside is not known",
                    account.name,
                    account.files(by)
                )
            }
            Makes::Account(account) => {
                let root = match account.as_root {
                    AsRoot::Nothing => "",
                    AsRoot::Some => ", which may do some things as root",
                    AsRoot::Asked => ", which may do everything as root with its password",
                    AsRoot::NotAsked => {
                        ", which may do everything as root without being asked for a password"
                    }
                };
                let password = match account.password {
                    Password::None => "No password for it is on the disk",
                    Password::Hash => "The hash of its password is on the disk",
                    Password::Plain => "Its password is on the disk as it is typed",
                };
                let keys = match account.keys.iter().map(|(_, keys)| keys).sum() {
                    0usize => "no key is",
                    1 => "one key is",
                    _ => "several keys are",
                };
                let groups = match in_groups(&account.groups) {
                    none if none.is_empty() => none,
                    some => format!("{some},"),
                };
                let home = match account.open_home {
                    true => {
                        ". Everybody gets into the home that is made for it (`/etc/login.defs`)"
                    }
                    false => "",
                };
                format!(
                    "{with} makes the account `{}`{groups} {when} ({}){root}{home}. {password}, \
                     and {keys}; what comes from outside is not known",
                    account.name,
                    account.files(by)
                )
            }
            Makes::PasswordOf(whose, password) => {
                let password = match password {
                    Password::None => "it is not on the disk",
                    Password::Hash => "its hash is on the disk",
                    Password::Plain => "it is on the disk as it is typed",
                };
                format!("{with} sets the password of `{whose}` {when} (`{by}`): {password}")
            }
            Makes::KeyOf(whose) => {
                format!("{with} lets `{whose}` log in over SSH with a key {when} (`{by}`)")
            }
            Makes::SshPasswords(true) => {
                format!("{with} tells the SSH server to take passwords {when} (`{by}`)")
            }
            Makes::SshPasswords(false) => {
                format!("{with} tells the SSH server to take no passwords {when} (`{by}`)")
            }
            Makes::RootOverSsh => {
                format!("{with} lets root log in over SSH with the keys that come from outside, {when} (`{by}`)")
            }
            Makes::RootAsked => format!(
                "{with} asks whoever is at the console for the password of root {when} (`{by}`)"
            ),
        }
    }
}

/// `true`, `yes`, `on`: YAML has all of them.
fn is_yes(node: Option<&Node>) -> Option<bool> {
    let text = node.and_then(Node::text)?.to_ascii_lowercase();
    match text.as_str() {
        "true" | "yes" | "on" | "1" => Some(true),
        "false" | "no" | "off" | "0" => Some(false),
        _ => None,
    }
}

/// `a, b` or a list of names.
fn names(node: Option<&Node>) -> Vec<String> {
    let texts = node
        .map_or(&[][..], Node::items)
        .iter()
        .filter_map(Node::text);
    let each = texts.flat_map(|text| text.split(','));
    let each = each.map(|one| one.trim().to_string());
    each.filter(|one| !one.is_empty()).collect()
}

/// `ALL=(ALL) NOPASSWD:ALL`, `permit nopass x`
fn as_root<'n>(rules: impl Iterator<Item = &'n str>) -> AsRoot {
    let one = |rule: &str| {
        let rule = rule.trim().to_ascii_lowercase();
        let everything = match rule.starts_with("permit") {
            true => !rule.split_whitespace().any(|word| word == "cmd"),
            false => rule.rsplit([':', ')', ' ', '=']).next() == Some("all"),
        };
        match rule.as_str() {
            "" | "false" | "no" | "off" | "null" => AsRoot::Nothing,
            _ if !everything => AsRoot::Some,
            rule if rule.contains("nopass") => AsRoot::NotAsked,
            _ => AsRoot::Asked,
        }
    };
    let all: Vec<AsRoot> = rules.map(one).collect();
    let most = [AsRoot::NotAsked, AsRoot::Asked, AsRoot::Some];
    let has = most.into_iter().find(|most| all.contains(most));
    has.unwrap_or_default()
}

/// An account by its fields, as cloud-init has them in `users`, each with the
/// file it is in. `by` is the file that names the account.
fn account<'n>(
    called: &str,
    by: &[u8],
    of: impl Fn(&str) -> Option<(&'n [u8], &'n Node)>,
) -> NewAccount {
    let written = |key: &str| {
        let (file, node) = of(key)?;
        node.text().filter(|text| !text.is_empty()).map(|_| file)
    };
    let mut one = NewAccount {
        name: cut_name(called.to_string()),
        groups: names(of("groups").map(|(_, node)| node)),
        ..NewAccount::default()
    };
    let rules: Vec<_> = ["sudo", "doas"].into_iter().filter_map(&of).collect();
    let words = rules.iter().flat_map(|(_, node)| node.items());
    one.as_root = as_root(words.filter_map(Node::text));
    if one.as_root != AsRoot::Nothing {
        rules.iter().for_each(|(file, _)| one.is_in(file, by));
    }
    // Without a word about it nobody can log in with a password.
    let locked = is_yes(of("lock_passwd").map(|(_, node)| node)) != Some(false);
    let hash = || written("hashed_passwd").or_else(|| written("passwd"));
    let password = match written("plain_text_passwd") {
        Some(file) => Some((Password::Plain, file)),
        None => hash().map(|file| (Password::Hash, file)),
    };
    if let Some((password, file)) = password.filter(|_| !locked) {
        one.password = password;
        one.is_in(file, by);
    }
    one.has_keys(of("ssh_authorized_keys"), by);
    one
}

/// Files with settings for cloud-init, the one that counts most first: of a key
/// that stands in several of them the first is taken, and maps are laid over
/// each other.
pub(super) struct Settings(pub Vec<(Vec<u8>, Node)>);

impl Settings {
    fn get(&self, keys: &[&str]) -> Option<(&[u8], &Node)> {
        self.0.iter().find_map(|(file, node)| {
            let found = keys.iter().try_fold(node, |node, key| node.get(key))?;
            Some((&file[..], found))
        })
    }

    /// The accounts, each with the file that says so.
    fn accounts(&self) -> Vec<(Vec<u8>, NewAccount)> {
        let mut found = Vec::new();
        let (place, users) = match self.get(&["users"]) {
            Some((place, users)) => (place, users.items()),
            None => (&[][..], &[][..]),
        };
        let called = |entry: &Node| {
            let name = entry.get("name").and_then(Node::text);
            name.or(entry.text()).unwrap_or_default().to_string()
        };
        for entry in users {
            for name in called(entry).split(',').map(str::trim) {
                if !name.is_empty() && name != "default" {
                    let of = |key: &str| Some((place, entry.get(key)?));
                    found.push((place.to_vec(), account(name, place, of)));
                }
            }
        }
        // The default one: only when it is asked for, or by the older `user`.
        let default = users
            .iter()
            .find(|entry| called(entry).split(',').any(|one| one == "default"));
        let older = self.get(&["user"]);
        if default.is_none() && older.is_none() {
            return found;
        }
        let own = |key: &str| {
            let first = default
                .filter(|_| key != "name")
                .and_then(|entry| Some((place, entry.get(key)?)));
            let first = first.or_else(|| {
                let (file, node) = older?;
                Some((file, node.get(key)?))
            });
            first.or_else(|| self.get(&["system_info", "default_user", key]))
        };
        let named = older.and_then(|(file, node)| Some((file, node.text()?)));
        let named = named.or_else(|| {
            let (file, node) = own("name")?;
            Some((file, node.text()?))
        });
        if let Some((by, name)) = named {
            let mut one = account(name, by, own);
            one.has_keys(self.get(&["ssh_authorized_keys"]), by);
            if let Some((file, _)) = self.get(&["password"]) {
                one.password = Password::Plain;
                one.is_in(file, by);
            }
            found.push((by.to_vec(), one));
        }
        found
    }
}

impl Settings {
    /// `chpasswd`: a list of `name:password`, or one entry for each account.
    fn passwords(&self) -> Vec<(Vec<u8>, String, Password)> {
        let mut found = Vec::new();
        if let Some((place, list)) = self.get(&["chpasswd", "list"]) {
            let lines = list
                .items()
                .iter()
                .filter_map(Node::text)
                .flat_map(str::lines);
            for (name, password) in lines.filter_map(|line| line.trim().split_once(':')) {
                let kind = match password {
                    "R" | "RANDOM" => Password::None,
                    hash if hash.starts_with('$') => Password::Hash,
                    _ => Password::Plain,
                };
                found.push((place.to_vec(), cut_name(name.to_string()), kind));
            }
        }
        if let Some((place, users)) = self.get(&["chpasswd", "users"]) {
            for user in users.items() {
                let text = |key: &str| user.get(key).and_then(Node::text);
                let kind = match text("type") {
                    Some("text") => Password::Plain,
                    Some("RANDOM") => Password::None,
                    _ => Password::Hash,
                };
                let name = text("name").map(|name| cut_name(name.to_string()));
                found.extend(name.map(|name| (place.to_vec(), name, kind)));
            }
        }
        found
    }
}

impl Reader<'_> {
    pub(super) fn at_the_first_start(&mut self, mut one: FirstStart) {
        if let Makes::Account(account) = &mut one.makes {
            let known = Accounts::read(self.tree);
            account.is_there = known.all().iter().any(|one| one.name == account.name);
            account.open_home = !account.is_there && homes_are_open(self.tree);
            // It does not start `useradd` then, and that has the groups.
            if account.is_there && one.with == "cloud-init" {
                account.groups.clear();
            }
        }
        if !self.only_perhaps && !self.found.first_start.contains(&one) {
            self.found.first_start.push(one);
        }
    }

    /// Whether cloud-init is switched off, or was there before: then the accounts
    /// stand in `/etc/passwd`.
    pub(super) fn cloud_is_over(&mut self) -> bool {
        const DONE: &[u8] = b"/var/lib/cloud/instance/sem/config_users_groups";
        let words = self.found.kernel_line.words();
        let policy = self.says(b"/etc/cloud/ds-identify.cfg").unwrap_or_default();
        let mut policy = policy.split(|b| *b == b'\n').map(<[u8]>::trim_ascii);
        let switched_off = self.tree.stat(b"/etc/cloud/cloud-init.disabled").is_some()
            || words.iter().any(|word| word.text == "cloud-init=disabled")
            || policy.any(|line| line == b"policy: disabled");
        switched_off || self.tree.stat(DONE).is_some()
    }

    /// What cloud-init makes, by all its settings; `is_given` where it finds data
    /// for this machine on this disk.
    pub(super) fn cloud_makes(&mut self, settings: &Settings, is_given: bool) {
        if self.cloud_is_over() {
            return;
        }
        // With one source in the list that one is taken, and with data for it
        // on this disk it is found.
        let sources = names(settings.get(&["datasource_list"]).map(|(_, node)| node));
        let sources = sources
            .iter()
            .filter(|one| !one.eq_ignore_ascii_case("none"));
        let has_seed = is_given || !self.tree.list(b"/var/lib/cloud/seed").is_empty();
        let perhaps = sources.count() != 1 && !has_seed;
        let mut found: Vec<(Vec<u8>, Makes)> = Vec::new();
        let (mut accounts, passwords) = (settings.accounts(), settings.passwords());
        for (place, whose, password) in passwords {
            // One that it makes gets its password there, whatever stands beside
            // its name.
            let its = accounts.iter_mut().find(|(_, one)| one.name == whose);
            match its.filter(|_| password != Password::None) {
                Some((by, one)) => {
                    one.password = password;
                    one.is_in(&place, by);
                }
                None => found.push((place, Makes::PasswordOf(whose, password))),
            }
        }
        let accounts = accounts.into_iter();
        found.extend(accounts.map(|(place, one)| (place, Makes::Account(one))));
        if let Some((place, node)) = settings.get(&["ssh_pwauth"]) {
            let yes = is_yes(Some(node));
            found.extend(yes.map(|yes| (place.to_vec(), Makes::SshPasswords(yes))));
        }
        if let Some((place, node)) = settings.get(&["disable_root"]) {
            let open = is_yes(Some(node)) == Some(false);
            found.extend(open.then(|| (place.to_vec(), Makes::RootOverSsh)));
        }
        for (by, makes) in found {
            self.at_the_first_start(FirstStart {
                by,
                with: "cloud-init",
                perhaps,
                makes,
            });
        }
    }

    /// Ignition runs once, in the initial memory disk, and its settings are
    /// JSON.
    pub(super) fn ignition(&mut self) {
        let words = self.found.kernel_line.words();
        let marks = ["/ignition.firstboot", "/boot/ignition.firstboot"];
        let marked = marks
            .iter()
            .any(|path| self.tree.stat(path.as_bytes()).is_some());
        if !marked
            && !words
                .iter()
                .any(|word| word.text.starts_with("ignition.firstboot"))
        {
            return;
        }
        type Json = serde_json::Value;
        let list = |value: &Json| value.as_array().cloned().unwrap_or_default();
        for (path, bytes) in self.texts(&[
            "/usr/lib/ignition/*.ign",
            "/usr/lib/ignition/*.d/*.ign",
            "/usr/lib/ignition/*.d/*/*.ign",
            "/boot/ignition/*.ign",
        ]) {
            let Ok(settings) = serde_json::from_slice::<Json>(&bytes) else {
                self.not_read(&path, "is for ignition, and it is no JSON");
                continue;
            };
            for user in list(&settings["passwd"]["users"]) {
                let text = |key: &str| user[key].as_str().unwrap_or_default().to_string();
                let groups = list(&user["groups"]);
                let keys = list(&user["sshAuthorizedKeys"]).len();
                let account = NewAccount {
                    name: cut_name(text("name")),
                    is_there: false,
                    groups: groups
                        .iter()
                        .filter_map(|one| Some(one.as_str()?.to_string()))
                        .collect(),
                    as_root: AsRoot::Nothing,
                    password: match text("passwordHash").is_empty() {
                        true => Password::None,
                        false => Password::Hash,
                    },
                    keys: vec![(path.clone(), keys)],
                    others: BTreeSet::new(),
                    open_home: false,
                };
                if !account.name.is_empty() {
                    self.at_the_first_start(FirstStart {
                        by: path.clone(),
                        with: "ignition",
                        perhaps: false,
                        makes: Makes::Account(account),
                    });
                }
            }
            for unit in list(&settings["systemd"]["units"]) {
                let name = unit["name"]
                    .as_str()
                    .unwrap_or_default()
                    .as_bytes()
                    .to_vec();
                if unit["enabled"].as_bool() != Some(true) {
                    continue;
                }
                match (unit["contents"].as_str(), self.units.clone()) {
                    (Some(text), Some(units)) => {
                        let unit = written(&name, &path, text.as_bytes());
                        self.unit(&units, &unit, None, None);
                    }
                    _ => self.ask(name, How::root()),
                }
            }
            for file in list(&settings["storage"]["files"]) {
                let at = file["path"]
                    .as_str()
                    .unwrap_or_default()
                    .as_bytes()
                    .to_vec();
                if is_a_way(&at) {
                    let says = format!(
                        "writes `{}` at the first start; what is started by that was not read",
                        shown(&at)
                    );
                    self.not_read(&path, &says);
                }
            }
        }
    }

    /// What `systemd-firstboot(1)` asks for on the console.
    pub(super) fn asked_at_the_console(&mut self) {
        let first = match self.tree.read(b"/etc/machine-id", 4096) {
            Found::There(id) => id.trim_ascii() == b"uninitialized",
            Found::Absent => true,
            Found::Unread(_) => false,
        };
        let words = self.found.kernel_line.words();
        let off = ["0", "no", "off", "false"].map(|no| format!("systemd.firstboot={no}"));
        if !first || words.iter().any(|word| off.contains(&word.text)) {
            return;
        }
        let shadow = self.says(b"/etc/shadow").unwrap_or_default();
        let mut lines = shadow.split(|b| *b == b'\n');
        let root = lines.find_map(|line| line.strip_prefix(b"root:"));
        if root.is_some_and(|rest| !rest.starts_with(b"!unprovisioned:")) {
            return;
        }
        let asks = self.found.started.iter().find(|one| {
            let program = one.words.first().map(|word| name(word));
            let asks = |word: &Vec<u8>| word == b"--prompt" || word == b"--prompt-root-password";
            program == Some(b"systemd-firstboot") && one.words.iter().any(asks)
        });
        if let Some(by) = asks.map(|one| one.by.clone()) {
            self.at_the_first_start(FirstStart {
                by,
                with: "systemd-firstboot",
                perhaps: false,
                makes: Makes::RootAsked,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::facts::startup::yaml;

    fn settings(files: &[&str]) -> Settings {
        let read = |(index, text): (usize, &&str)| {
            (format!("/{index}").into_bytes(), yaml::read(text).unwrap())
        };
        Settings(files.iter().enumerate().map(read).collect())
    }

    #[test]
    fn rules_for_root() {
        for (rule, wanted) in [
            ("ALL=(ALL) NOPASSWD:ALL", AsRoot::NotAsked),
            ("ALL=(ALL) NOPASSWD: ALL", AsRoot::NotAsked),
            ("ALL=(ALL:ALL) ALL", AsRoot::Asked),
            ("ALL=(root) NOPASSWD:/usr/bin/id", AsRoot::Some),
            ("permit nopass x", AsRoot::NotAsked),
            ("permit persist x as root", AsRoot::Asked),
            ("permit nopass x cmd reboot", AsRoot::Some),
            ("false", AsRoot::Nothing),
        ] {
            assert_eq!(as_root([rule].into_iter()), wanted, "{rule}");
        }
    }

    #[test]
    fn accounts_by_the_settings_of_cloud_init() {
        let usual = "users:\n  - default\nsystem_info:\n  default_user:\n    name: ubuntu\n    \
                     lock_passwd: True\n    groups: [adm, sudo]\n    sudo: [\"ALL=(ALL) NOPASSWD:ALL\"]\n";
        let all = |files: &[&str]| -> Vec<String> {
            let one = |(by, one): (Vec<u8>, NewAccount)| {
                format!(
                    "{} {} {:?} {:?} {}",
                    shown(&by),
                    one.name,
                    one.as_root,
                    one.password,
                    one.keys.iter().map(|(_, keys)| keys).sum::<usize>()
                )
            };
            settings(files).accounts().into_iter().map(one).collect()
        };
        assert_eq!(all(&[usual]), ["/0 ubuntu NotAsked None 0"]);
        // The first file counts most, and maps are laid over each other.
        let other = "system_info: {default_user: {name: me}}\nssh_authorized_keys: [a, b]\n";
        assert_eq!(all(&[other, usual]), ["/0 me NotAsked None 2"]);
        // Each thing is in the file that has it.
        let one = &settings(&["ssh_authorized_keys: [a]\n", other, usual]).accounts()[0];
        assert_eq!((&one.0[..], &one.1.name[..]), (&b"/1"[..], "me"));
        assert_eq!(one.1.keys, [(b"/0".to_vec(), 1)]);
        let others: Vec<String> = one.1.others.iter().map(|file| shown(file)).collect();
        assert_eq!(others, ["/0", "/2"]);
        let own = "users:\n  - name: ann\n    lock_passwd: false\n    passwd: $6$x\n    \
                   ssh_authorized_keys: [k]\n  - bob, eve\n";
        assert_eq!(
            all(&[own, usual]),
            [
                "/0 ann Nothing Hash 1",
                "/0 bob Nothing None 0",
                "/0 eve Nothing None 0"
            ]
        );
        assert_eq!(
            all(&["user: me\npassword: x\n", usual]),
            ["/0 me NotAsked Plain 0"]
        );
        let read = settings(&["chpasswd: {list: \"root:x\\nann:$6$y\", users: [{name: bob, password: z, type: text}]}"]);
        let set = read
            .passwords()
            .into_iter()
            .map(|(_, name, kind)| (name, kind));
        let set: Vec<(String, Password)> = set.collect();
        let wanted = [
            ("root", Password::Plain),
            ("ann", Password::Hash),
            ("bob", Password::Plain),
        ];
        assert_eq!(set, wanted.map(|(name, kind)| (name.to_string(), kind)));
        // Nobody asks for the default one.
        assert!(all(&["system_info: {default_user: {name: x}}\n"]).is_empty());
        assert!(all(&["users: []\n", usual]).is_empty());
    }

    #[test]
    fn the_sentence_says_what_is_known_and_what_is_not() {
        let one = FirstStart {
            by: b"/etc/cloud/cloud.cfg".to_vec(),
            with: "cloud-init",
            perhaps: true,
            makes: Makes::Account(NewAccount {
                name: "ubuntu".to_string(),
                as_root: AsRoot::NotAsked,
                ..NewAccount::default()
            }),
        };
        assert_eq!(
            one.says(),
            "cloud-init makes the account `ubuntu` when it finds data for this machine at the first \
             start (`/etc/cloud/cloud.cfg`), which may do everything as root without being asked for \
             a password. No password for it is on the disk, and no key is; what comes from outside \
             is not known"
        );
    }
}
