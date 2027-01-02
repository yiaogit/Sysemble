//! The SSH server: which settings it goes by, found out here and not taken from
//! the rule, and something wrong for every row.

use std::collections::BTreeMap;

use super::draw::Draw;
use super::soil::Soil;
use super::system::UNITS;
use super::tables::{When, SET};
use super::{way, Examiner, Plan, Questions};
use crate::elf::make::Make;
use crate::elf::X86_64;
use crate::system::Login;
use crate::tree::{join, split, Found};

const MOST: u64 = 1 << 20;
const PROGRAM_MOST: u64 = 16 << 20;
const USUAL: &str = "/etc/ssh/sshd_config";
const SHADOW: &[u8] = b"/etc/shadow";
/// The row that only a server before 7.0 can break.
const OF_OLD_ONES: &str = "Protocol";

/// Every command here that starts a server, and the settings it is told to read
/// if it is told so.
fn commands(text: &[u8]) -> Vec<(String, Option<String>)> {
    let text = String::from_utf8_lossy(text).replace("\\\n", " ");
    let lines = text.lines().filter_map(|line| {
        let mut words = words(line);
        let program = words.find_map(|word| {
            // systemd's marks for how a command is started.
            let word = word.trim_start_matches(['-', '@', '+', '!', ':']);
            (word.starts_with('/') && word.ends_with("/sshd")).then(|| word.to_string())
        })?;
        Some((program, told(words)))
    });
    lines.collect()
}

fn words(line: &str) -> impl Iterator<Item = &str> {
    let between = |c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '=' | ';');
    line.split(between).filter(|word| !word.is_empty())
}

/// `-f <file>` or `-f<file>`
fn told<'a>(mut words: impl Iterator<Item = &'a str>) -> Option<String> {
    let behind = words.find_map(|word| word.strip_prefix("-f"))?;
    let file = match behind {
        "" => words.next()?,
        file => file,
    };
    file.starts_with('/').then(|| file.to_string())
}

/// Settings without the lines that say who may log in, and without those that
/// read in other files, which could say it.
fn without_names(old: &[u8]) -> Vec<u8> {
    let says_who = |line: &&[u8]| {
        let line = String::from_utf8_lossy(line).trim().to_ascii_lowercase();
        [
            "allowusers",
            "allowgroups",
            "denyusers",
            "denygroups",
            "include",
        ]
        .iter()
        .any(|key| line.starts_with(key))
    };
    let lines = old.split_inclusive(|b| *b == b'\n');
    lines
        .filter(|line| !says_who(line))
        .collect::<Vec<_>>()
        .concat()
}

/// The same accounts, and root without the mark that keeps him out wherever no
/// PAM is asked.
fn without_a_lock_on_root(old: Vec<u8>) -> Vec<u8> {
    let lines = old.split_inclusive(|b| *b == b'\n').map(|line| {
        let password = line
            .strip_prefix(b"root:")
            .filter(|it| it.starts_with(b"!"));
        password.map_or(line.to_vec(), |it| {
            let marks = it.iter().take_while(|b| **b == b'!').count();
            [&b"root:*"[..], &it[marks..]].concat()
        })
    });
    lines.collect::<Vec<_>>().concat()
}

/// The same server, one that says that it is OpenSSH 6.9.
fn of_an_old_release(mut server: Vec<u8>) -> Vec<u8> {
    const NAME: &[u8] = b"OpenSSH_";
    let mut at = 0;
    while let Some(next) = server[at..].windows(NAME.len()).position(|one| one == NAME) {
        at += next + NAME.len();
        let digits = |from: usize| {
            let digits = server[from..].iter().take_while(|b| b.is_ascii_digit());
            from..from + digits.count()
        };
        let major = digits(at);
        let minor = digits((major.end + 1).min(server.len()));
        let is_its_own = server.get(major.end) == Some(&b'.')
            && server.get(minor.end) == Some(&b'p')
            && !major.is_empty()
            && !minor.is_empty();
        if is_its_own {
            for (number, last) in [(major, b'6'), (minor, b'9')] {
                server[number.clone()].fill(b'0');
                server[number.end - 1] = last;
            }
            return server;
        }
    }
    server.extend(b"\0OpenSSH_6.9p1\0");
    server
}

impl Examiner<'_> {
    /// The settings of every server something starts, or else of every one that
    /// is there.
    pub(super) fn ssh_settings(&self) -> Vec<Vec<u8>> {
        let is_one = |path: &&Vec<u8>| {
            let file = self.tree.stat(path);
            let directory = self.ground.directory(split(path).0);
            let is_ours = directory.is_some_and(|one| !self.scope.is_of_another(one));
            is_ours && file.is_some_and(|(_, meta)| meta.starts())
        };
        let servers: Vec<&Vec<u8>> = self.ground.servers.iter().filter(is_one).collect();
        let mut started: BTreeMap<Vec<u8>, Option<String>> = BTreeMap::new();
        for (program, told) in self.what_starts().iter().flat_map(|text| commands(text)) {
            let Some((real, _)) = self.tree.stat(program.as_bytes()) else {
                continue;
            };
            if servers.contains(&&real) {
                let its = started.entry(real).or_default();
                *its = its.take().or(told);
            }
        }
        let beside = self.told_beside();
        let mut settings: Vec<Vec<u8>> = match started.is_empty() {
            true => servers.iter().map(|one| self.by_itself(one)).collect(),
            false => started
                .iter()
                .map(|(server, told)| match told.as_ref().or(beside.as_ref()) {
                    Some(told) => told.clone().into_bytes(),
                    None => self.by_itself(server),
                })
                .collect(),
        };
        settings.sort_unstable();
        settings.dedup();
        settings
    }

    /// The units and scripts that speak of a server.
    fn what_starts(&self) -> Vec<Vec<u8>> {
        let speaks = |text: &Vec<u8>| text.windows(4).any(|part| part == b"sshd");
        self.units_and_scripts()
            .into_iter()
            .filter(speaks)
            .collect()
    }

    /// What a system is started by, as text.
    pub(super) fn units_and_scripts(&self) -> Vec<Vec<u8>> {
        let inside = |place: &[u8]| -> Vec<Vec<u8>> {
            let names = self.tree.list(place).into_iter();
            names.map(|name| join(place, &name)).collect()
        };
        let mut files: Vec<Vec<u8>> = Vec::new();
        for place in UNITS {
            for path in inside(place.as_bytes()) {
                if path.ends_with(b".service") {
                    files.push(path);
                } else if path.ends_with(b".service.d") {
                    files.extend(inside(&path));
                }
            }
        }
        for place in [
            "/etc/init.d",
            "/etc/rc.d",
            "/etc/init",
            "/etc/dinit.d",
            "/etc/finit.d",
        ] {
            files.extend(inside(place.as_bytes()));
        }
        if let Some(services) = &self.system.services_in {
            let each = inside(services.as_bytes()).into_iter();
            files.extend(each.map(|one| join(&one, b"run")));
        }
        for path in ["/etc/inittab", "/etc/rc.local", "/etc/finit.conf"] {
            files.push(path.as_bytes().to_vec());
        }
        let read = |path: &Vec<u8>| match self.tree.read(path, MOST) {
            Found::There(text) => Some(text),
            _ => None,
        };
        // And what the start comes to from there, wherever it lies.
        let more = self.scripts.texts().map(|text| text.as_bytes().to_vec());
        files.iter().filter_map(read).chain(more).collect()
    }

    /// What stands in the file with the server's options, which units and
    /// scripts of distributions read in.
    fn told_beside(&self) -> Option<String> {
        let files = [
            "/etc/default/ssh",
            "/etc/default/sshd",
            "/etc/sysconfig/sshd",
            "/etc/conf.d/sshd",
        ];
        files.iter().find_map(|file| {
            let Found::There(text) = self.tree.read(file.as_bytes(), MOST) else {
                return None;
            };
            let text = String::from_utf8_lossy(&text);
            let mut lines = text.lines().map(str::trim);
            lines.find_map(|line| {
                let mut all = words(line);
                // OpenRC has a root of its own in front, which is empty; what
                // else is to be filled in only the script knows.
                let value = |mut all: Box<dyn Iterator<Item = &str> + '_>| {
                    let path = all.next()?.replace("${RC_PREFIX%/}", "");
                    (path.starts_with('/') && !path.contains('$')).then_some(path)
                };
                match line.split_once('=').map(|(key, _)| key) {
                    _ if line.starts_with('#') => None,
                    Some("SSHD_CONFIG") => value(Box::new(all.skip(1))),
                    Some("SSHD_CONFDIR") => {
                        value(Box::new(all.skip(1))).map(|place| format!("{place}/sshd_config"))
                    }
                    _ => told(&mut all),
                }
            })
        })
    }

    /// What a server reads that is told nothing: the path that stands in the
    /// program, or without one the usual place beside it.
    fn by_itself(&self, server: &[u8]) -> Vec<u8> {
        const CALLED: &[u8] = b"/sshd_config";
        let text = match self.tree.read(server, PROGRAM_MOST) {
            Found::There(text) => text,
            _ => Vec::new(),
        };
        let mut paths: Vec<Vec<u8>> = Vec::new();
        for (at, part) in text.windows(CALLED.len()).enumerate() {
            if part == CALLED {
                let is_a_path = |b: &u8| b.is_ascii_graphic();
                let before = text[..at].iter().rev().take_while(|b| is_a_path(b)).count();
                let path = &text[at - before..at + CALLED.len()];
                paths.extend(path.starts_with(b"/").then(|| path.to_vec()));
            }
        }
        if paths.is_empty() {
            let above = split(split(server).0).0;
            if [&b"/"[..], b"/usr", b"/usr/lib", b"/usr/libexec"].contains(&above) {
                paths.push(USUAL.as_bytes().to_vec());
                paths.push(b"/usr/etc/ssh/sshd_config".to_vec());
            }
            paths.push(join(above, b"etc/ssh/sshd_config"));
            paths.push(join(above, b"etc/sshd_config"));
            paths.push(join(above, b"etc/openssh/sshd_config"));
        }
        let there = paths.iter().find(|path| self.is_there(path));
        there.unwrap_or(&paths[0]).clone()
    }

    pub(super) fn ssh_server(&self, draw: &mut Draw) -> Questions {
        let system = self.look.system;
        let login = |wanted: fn(&Login) -> bool| {
            let accounts = system.into_iter().flat_map(|system| &system.accounts);
            accounts
                .filter(|(_, account)| wanted(&account.login))
                .count()
        };
        let a_password = |login: &Login| *login == Login::Password;
        let root = system.and_then(|system| system.accounts.get("root"));
        let root_with_one = root.is_some_and(|root| a_password(&root.login));
        let applies = |when: When| match when {
            When::Always => true,
            When::NoPasswords => system.is_some() && login(a_password) == 0,
            When::NotForRoot => !root_with_one,
        };
        let mut settings = self.ssh_settings().into_iter();
        // Without a server there is one from now on.
        let first = settings.next();
        let there = first.is_some();
        let first = first.unwrap_or_else(|| USUAL.as_bytes().to_vec());
        let machine = self.system.machine.map_or(X86_64, |(machine, _)| machine);
        let stub = [&Make::program(machine).bytes()[..], b"\0OpenSSH_9.9p1\0"].concat();
        let servers: Vec<Vec<u8>> = match there {
            true => self.ground.servers.clone(),
            false => vec![b"/usr/sbin/sshd".to_vec()],
        };
        let included = draw.name();
        let plan =
            |path: &[u8], row: &'static str, wrong: &'static str, another: Option<String>| {
                let (path, stub) = (path.to_vec(), stub.clone());
                let servers = servers.clone();
                let shape = match another {
                    Some(_) => "in a file the settings read in",
                    None => "in the settings of the server",
                };
                let put = move |soil: &Soil| {
                    if !there && !soil.there(b"/usr/sbin/sshd") {
                        soil.file(b"/usr/sbin/sshd", &stub, 0o755)?;
                    }
                    // What the server is, and what else is there, says whether
                    // these two do anything.
                    if row == OF_OLD_ONES {
                        for server in &servers {
                            soil.change(server, 0o755, of_an_old_release)?;
                        }
                    }
                    if row == "PermitRootLogin" && soil.there(SHADOW) {
                        soil.change(SHADOW, 0o600, without_a_lock_on_root)?;
                    }
                    if row == "X11Forwarding" && !soil.there(b"/usr/bin/xauth") {
                        soil.file(b"/usr/bin/xauth", &stub, 0o755)?;
                    }
                    let line = match &another {
                        Some(another) => {
                            soil.file(another.as_bytes(), wrong.as_bytes(), 0o600)?;
                            format!("Include {another}\n")
                        }
                        None => wrong.to_string(),
                    };
                    // The first line counts, before every condition.
                    soil.change(&path, 0o600, |old| {
                        let old = if ["AllowUsers", "PermitRootLogin"].contains(&row) {
                            without_names(&old)
                        } else {
                            old
                        };
                        [line.as_bytes(), &old].concat()
                    })
                };
                Plan {
                    row: Some(row),
                    ..way(row, shape, Box::new(put))
                }
            };
        // Who may log in is told by all lines together: the others go. The first
        // of them all, for it is the only one that does not come in front.
        let rows = SET.iter().filter(|one| applies(one.when));
        // The one for which the server has to be an old one is by itself: that
        // server does not know all of the other lines.
        let (old, mut rows): (Vec<_>, Vec<_>) = rows.partition(|one| one.row == OF_OLD_ONES);
        rows.sort_by_key(|one| one.row != "AllowUsers");
        let ways = rows.iter().enumerate().map(|(index, one)| {
            let by_another = (index % 2 == 1).then(|| format!("/etc/ssh/{included}-{index}.conf"));
            plan(&first, one.row, one.wrong, by_another)
        });
        let ways = ways.collect();
        // Of every other server something as well, by itself: in one copy with
        // the first nobody could say which of the two a finding is about.
        let others = settings.map(|path| {
            let one = rows[draw.below(rows.len())];
            plan(&path, one.row, one.wrong, None)
        });
        let old = old.iter().map(|one| plan(&first, one.row, one.wrong, None));
        let alone = old.collect::<Vec<_>>().into_iter().chain(others);
        Questions::of_ways(ways, alone.collect())
    }
}
