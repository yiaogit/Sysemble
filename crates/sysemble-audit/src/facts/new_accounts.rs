//! The accounts that commands of the start make, for whoever reads the report:
//! what makes them, in which groups they are then, and whether everybody gets
//! into the homes that are made for them. What cloud-init makes is said by
//! `startup/first_start.rs`.

use std::collections::{BTreeMap, BTreeSet};

use super::accounts::{Account, Accounts};
use super::loader::command;
use crate::text::listed;
use crate::tree::{name, Found, Tree};

/// What an account is made for, and how its home is.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Way {
    /// Services run as it, and nobody logs in.
    pub for_a_service: bool,
    /// Everybody gets into the home that is made for it.
    pub open_home: bool,
}

impl Way {
    /// By the line that it has, where nothing else tells.
    fn of(account: &Account) -> Way {
        let shell = name(&account.shell);
        Way {
            for_a_service: account.uid < 1000 || matches!(shell, b"nologin" | b"false"),
            open_home: false,
        }
    }
}

#[derive(Debug)]
struct New {
    /// ``When the system starts, `/etc/rc.local` ``
    by: String,
    /// On what it hangs whether that is done.
    but: String,
    groups: Vec<String>,
    way: Way,
}

/// All of them by their names.
#[derive(Debug, Default)]
pub(super) struct NewAccounts(BTreeMap<String, New>);

impl NewAccounts {
    /// Put those to it that are there after a command, and were not there on the
    /// disk.
    pub fn after(
        &mut self,
        (disk, later): (&Accounts, &Accounts),
        (by, but): (&str, &str),
        ways: &BTreeMap<Vec<u8>, Way>,
    ) {
        let known: BTreeSet<&str> = disk.all().iter().map(|one| &one.name[..]).collect();
        let new = later.all().iter();
        for account in new.filter(|one| !known.contains(&one.name[..])) {
            let own = &account.name;
            let groups = later.all_groups().iter();
            let groups = groups.filter(|group| group.members.contains(own) && group.name != *own);
            let groups: Vec<String> = groups.map(|group| group.name.clone()).collect();
            let way = ways.get(own.as_bytes()).copied();
            let one = self.0.entry(own.clone()).or_insert_with(|| New {
                by: by.to_string(),
                but: but.to_string(),
                groups: Vec::new(),
                way: way.unwrap_or_else(|| Way::of(account)),
            });
            // Another command puts it into one more, and one that hangs on
            // something makes the group first.
            if groups.len() > one.groups.len() {
                one.groups = groups;
            }
        }
    }

    pub fn say(&self) -> impl Iterator<Item = String> + '_ {
        let of_people = |(_, one): &(&String, &New)| {
            !one.way.for_a_service || !one.groups.is_empty() || one.way.open_home
        };
        self.0.iter().filter(of_people).map(|(whose, one)| {
            let New {
                by, but, groups, ..
            } = one;
            let home = match one.way.open_home {
                true => ". Everybody gets into the home that is made for it",
                false => "",
            };
            format!(
                "{by} makes the account `{whose}`{}{but}{home}",
                in_groups(groups)
            )
        })
    }
}

/// ``, in the groups `adm` and `sudo` ``
pub(super) fn in_groups(groups: &[String]) -> String {
    match groups {
        [] => String::new(),
        [one] => format!(", in the group `{one}`"),
        several => format!(", in the groups {}", listed(several, 6)),
    }
}

/// Whether everybody gets into the homes that `useradd` makes: `HOME_MODE`, or
/// else what `UMASK` leaves (`useradd(8)`, `login.defs(5)`). Without the file, or
/// where another program makes them, it is not known.
pub(super) fn homes_are_open(tree: &Tree) -> bool {
    let Some(settings) = settings(tree, b"/etc/login.defs") else {
        return false;
    };
    let value = |key: &[u8]| {
        let value = last_of(&settings, key)?;
        u32::from_str_radix(std::str::from_utf8(&value).ok()?, 8).ok()
    };
    let mode = value(b"HOME_MODE").unwrap_or(0o777 & !value(b"UMASK").unwrap_or(0o022));
    command(tree, b"useradd").is_some() && mode & 0o005 != 0
}

/// Whether `useradd` makes a home when it is not told to: `CREATE_HOME`.
pub(super) fn makes_homes(tree: &Tree) -> bool {
    let settings = settings(tree, b"/etc/login.defs");
    let says = settings.and_then(|settings| last_of(&settings, b"CREATE_HOME"));
    says.is_some_and(|says| says == b"yes")
}

/// The same for `adduser`. BusyBox's gives each home the mode 2755. Debian's
/// goes by its own settings, and what it does without them hangs on its version.
/// Red Hat's is `useradd`.
pub(super) fn adduser_opens_homes(tree: &Tree) -> bool {
    let Some(real) = command(tree, b"adduser") else {
        return false;
    };
    match name(&real) {
        own if own.starts_with(b"busybox") => true,
        b"useradd" => homes_are_open(tree),
        _ => {
            let settings = settings(tree, b"/etc/adduser.conf").unwrap_or_default();
            let mode = last_of(&settings, b"DIR_MODE=").and_then(|value| {
                let value = value.strip_prefix(b"\"").unwrap_or(&value);
                let value = value.strip_suffix(b"\"").unwrap_or(value);
                u32::from_str_radix(std::str::from_utf8(value).ok()?, 8).ok()
            });
            mode.is_some_and(|mode| mode & 0o005 != 0)
        }
    }
}

fn settings(tree: &Tree, path: &[u8]) -> Option<Vec<u8>> {
    match tree.read(path, 1 << 20) {
        Found::There(bytes) => Some(bytes),
        _ => None,
    }
}

/// What the last line that begins with a key says behind it: `UMASK 022`,
/// `DIR_MODE=0700`.
fn last_of(settings: &[u8], key: &[u8]) -> Option<Vec<u8>> {
    let lines = settings.split(|b| *b == b'\n').map(<[u8]>::trim_ascii);
    let mut values = lines.filter_map(|line| {
        let value = line.strip_prefix(key)?;
        let is_whole = key.ends_with(b"=") || value.first()?.is_ascii_whitespace();
        is_whole.then(|| value.trim_ascii().to_vec())
    });
    values.next_back()
}
