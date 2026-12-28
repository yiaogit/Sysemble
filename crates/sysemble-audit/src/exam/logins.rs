//! More about accounts: what a line of them can look like besides, the files a
//! C library is sent to besides `/etc/passwd`, and every place in which a server
//! finds a key that lets somebody in.

use super::accounts::{look_in, Entry, KEY};
use super::draw::Draw;
use super::settings::behind;
use super::soil::Soil;
use super::system::whom_to_ask;
use super::{way, Examiner, Plan};
use crate::system::Login;
use crate::tree::{join, Found};

/// Hashes nobody has a password for, of kinds that are tried out quickly but
/// for the last.
const OF_WINDOWS: &str = "$3$$8846f7eaee8fb117ad06bdd830b7586c";
const SHA_1: &str = "$sha1$40000$jtNX3nZ2$U0LZFAW4JN8CBq1C9yJm1WzmJiJu";
const LONGER_DES: &str = "_J9..rasm3I3.7IOQ/Rk";
const FEW_ROUNDS: &str = "$5$rounds=1000$Zk3vQmTq$1CRk6RG3AJfJ7rs1Xc7FVEhY4P5mzX80taMhCN.bU9.";
const MD5: &str = "$1$Zk3vQmTq$pq3zGkTNRXPYBFkMDmBwz.";
const MD5_OF_SOLARIS: &str = "$md5$Zk3vQmTq$WmKvLbXbVqIuSLmnyIh5n0";
const TWICE_DES: &str = "syWdYKwx1FT0EWmKvLbXbVq.";
const DES: &str = "syWdYKwx1FT0E";
const YESCRYPT: &str = "$y$j9T$Zk3vQmTqWmKvLbXbVqIuS/$ZjMkyeu0YDPu81/9q5RtKvHb/iVWgYzG64pGQGjltG1";

/// The word in `nsswitch.conf` by which the C library also asks files of the
/// same form in another place, and which place that is.
const SECOND_FILES: &[(&str, &str, &str)] = &[
    (
        "altfiles",
        "/usr/lib",
        "in the files of a system whose `/usr` is only read",
    ),
    (
        "extrausers",
        "/var/lib/extrausers",
        "in the second set of files below `/var`",
    ),
];
const IN_ITS_OWN_FILE: &str = "in a file of its own below `/etc/tcb`";

/// Those that go together into one copy, and those that are alone in one.
type Both = (Vec<Plan>, Vec<Plan>);

impl Examiner<'_> {
    pub(super) fn more_about_accounts(&self, rule: &'static str, draw: &mut Draw) -> Both {
        let declared = self.look.system.is_some();
        match rule {
            "one-root-account" => {
                let alone = self.without_an_end(draw, "0:0");
                (self.in_second_files(draw, "0:0", "!"), vec![alone])
            }
            "no-empty-password" => self.more_empty_passwords(draw),
            "password-hash-strong" => (self.more_weak_hashes(draw), Vec::new()),
            "account-files-protected" => self.more_about_their_files(draw),
            "accounts-as-declared" if declared => self.more_accounts(draw),
            "password-login-as-declared" if declared => (self.more_passwords(draw), Vec::new()),
            "login-keys-as-declared" if declared => {
                (self.more_keys(draw), self.keys_by_the_settings(draw))
            }
            _ => Default::default(),
        }
    }

    /// Whether the C library asks this source for accounts.
    fn asks(&self, source: &str) -> bool {
        let text = whom_to_ask(self.tree);
        let mut lines = text.lines().filter_map(|line| line.split_once(':'));
        lines.any(|(what, sources)| {
            ["passwd", "shadow"].contains(&what.trim())
                && sources.split_whitespace().any(|one| one == source)
        })
    }

    /// An account in each second set of files that is asked: its numbers, and
    /// what is kept as its password.
    fn in_second_files(&self, draw: &mut Draw, numbers: &str, hash: &'static str) -> Vec<Plan> {
        let mut plans = Vec::new();
        for (source, place, says) in SECOND_FILES {
            if !self.asks(source) {
                continue;
            }
            let name = draw.name();
            let account = format!("{name}:x:{numbers}::/:/bin/sh\n");
            let secret = format!("{name}:{hash}:20000:0:99999:7:::\n");
            let put = move |soil: &Soil| {
                let (accounts, secrets) = (format!("{place}/passwd"), format!("{place}/shadow"));
                soil.change(accounts.as_bytes(), 0o644, |old| behind(old, &account))?;
                soil.change(secrets.as_bytes(), 0o600, |old| behind(old, &secret))
            };
            plans.push(way(name, says, Box::new(put)));
        }
        if self.asks("tcb") {
            let (name, entry) = (draw.name(), Entry::of(numbers, "x", None));
            let secret = format!("{name}:{hash}:20000:0:99999:7:::\n");
            let called = name.clone();
            let put = move |soil: &Soil| {
                entry.write(soil, &called)?;
                let path = format!("/etc/tcb/{called}/shadow");
                soil.file(path.as_bytes(), secret.as_bytes(), 0o600)
            };
            plans.push(way(name, IN_ITS_OWN_FILE, Box::new(put)));
        }
        plans
    }

    /// The last line of all, and the file ends without ending it.
    fn without_an_end(&self, draw: &mut Draw, numbers: &str) -> Plan {
        let name = draw.name();
        let line = format!("{name}:x:{numbers}::/:/usr/sbin/nologin");
        let put = move |soil: &Soil| soil.change(b"/etc/passwd", 0o644, |old| behind(old, &line));
        way(name, "as a last line that has no end", Box::new(put))
    }

    fn more_accounts(&self, draw: &mut Draw) -> Both {
        let mut many = self.in_second_files(draw, &self.numbers(10), "!");
        let name = draw.name();
        let lines = format!("nothing\n\n{name}:x:{}::/:/bin/sh\n", self.numbers(11));
        let put = move |soil: &Soil| soil.change(b"/etc/passwd", 0o644, |old| behind(old, &lines));
        many.push(way(name, "behind a line that is none", Box::new(put)));
        let mut alone = vec![self.without_an_end(draw, &self.numbers(12))];
        let declared = self.look.system.map(|system| &system.accounts);
        let is_declared = |name: &str| declared.is_some_and(|all| all.contains_key(name));
        let mut all = self.system.all_accounts().iter();
        if let Some(known) = all.find(|one| one.uid != 0 && is_declared(&one.name)) {
            let (name, number) = (known.name.clone(), known.uid);
            let another = self.system.free_number(48_630);
            let (begins, called) = (format!("{name}:"), name.clone());
            // Zeros in front of a number are no part of it.
            let (is, will_be) = (format!(":{number}:"), format!(":00{another}:"));
            let put = move |soil: &Soil| {
                soil.change(b"/etc/passwd", 0o644, |old| {
                    let old = String::from_utf8_lossy(&old).into_owned();
                    let changed = |line: &str| match line.starts_with(&begins) {
                        true => line.replacen(&is, &will_be, 1) + "\n",
                        false => format!("{line}\n"),
                    };
                    old.lines().map(changed).collect::<String>().into_bytes()
                })
            };
            let says = "with another number than it should have";
            alone.push(way(called, says, Box::new(put)));
            let line = format!("{name}:x:{another}:{another}::/:/bin/sh\n");
            let put =
                move |soil: &Soil| soil.change(b"/etc/passwd", 0o644, |old| behind(old, &line));
            let says = "as a second line for a name that is there";
            alone.push(way(name, says, Box::new(put)));
        }
        (many, alone)
    }

    /// An account whose lines in the shadow file are these.
    fn written_so(
        &self,
        draw: &mut Draw,
        says: &'static str,
        from: u32,
        lines: impl Fn(&str) -> String,
    ) -> Plan {
        let (name, entry) = (draw.name(), Entry::of(self.numbers(from), "x", None));
        let (called, lines) = (name.clone(), lines(&name));
        let put = move |soil: &Soil| {
            entry.write(soil, &called)?;
            soil.change(b"/etc/shadow", 0o600, |old| behind(old, &lines))
        };
        way(name, says, Box::new(put))
    }

    fn more_empty_passwords(&self, draw: &mut Draw) -> Both {
        let mut many = vec![
            self.written_so(draw, "in a line of a name and colons", 12, |name| {
                format!("{name}::::::::\n")
            }),
            self.written_so(draw, "in the first of two lines", 13, |name| {
                format!("{name}::20000::::::\n{name}:!:20000::::::\n")
            }),
        ];
        many.extend(self.in_second_files(draw, &self.numbers(14), ""));
        // As some routers come.
        let root = |soil: &Soil| {
            soil.change(b"/etc/shadow", 0o600, |old| {
                let old = String::from_utf8_lossy(&old).into_owned();
                let others = old.lines().filter(|line| !line.starts_with("root:"));
                let others: String = others.map(|line| format!("{line}\n")).collect();
                format!("root::20000:0:99999:7:::\n{others}").into_bytes()
            })
        };
        (many, vec![way("root", "of root itself", Box::new(root))])
    }

    fn more_passwords(&self, draw: &mut Draw) -> Vec<Plan> {
        let service = Entry::of(self.numbers(10), "x", Some(YESCRYPT)).without_shell();
        let old = Entry::of(self.numbers(11), "x", Some(DES));
        let mut many = vec![
            self.entry(draw, "of an account without a shell", service),
            self.entry(draw, "with a hash of the oldest kind", old),
            self.written_so(draw, "in the first of two lines", 12, |name| {
                format!("{name}:{YESCRYPT}:20000::::::\n{name}:!:20000::::::\n")
            }),
        ];
        many.extend(self.in_second_files(draw, &self.numbers(13), YESCRYPT));
        many
    }

    fn more_weak_hashes(&self, draw: &mut Draw) -> Vec<Plan> {
        let kinds = [
            ("with the hash of Windows", OF_WINDOWS),
            ("with SHA-1", SHA_1),
            ("with the longer kind of DES", LONGER_DES),
            ("with SHA-256 and too few rounds", FEW_ROUNDS),
            ("with the MD5 of Solaris", MD5_OF_SOLARIS),
            ("with DES for each half of the password", TWICE_DES),
        ];
        let kinds = kinds.into_iter().zip(10..).map(|((says, hash), from)| {
            self.entry(draw, says, Entry::of(self.numbers(from), "x", Some(hash)))
        });
        let mut many: Vec<Plan> = kinds.collect();
        many.extend(self.in_second_files(draw, &self.numbers(16), MD5));
        let (group, number) = (draw.name(), self.system.free_number(48_631));
        let line = format!("{group}:{MD5}:{number}:\n");
        let put = move |soil: &Soil| soil.change(b"/etc/group", 0o644, |old| behind(old, &line));
        let says = "for a group, in `/etc/group` itself";
        many.push(way(format!("group {group}"), says, Box::new(put)));
        many
    }

    fn more_about_their_files(&self, draw: &mut Draw) -> Both {
        let other = self.system.other();
        let mut many = Vec::new();
        for (source, place, _) in SECOND_FILES {
            if !self.asks(source) {
                continue;
            }
            let path = format!("{place}/shadow");
            let (to, line) = (
                path.clone(),
                format!("{}:{YESCRYPT}:20000::::::\n", draw.name()),
            );
            let put = move |soil: &Soil| {
                soil.change(to.as_bytes(), 0o600, |old| behind(old, &line))?;
                soil.owner(to.as_bytes(), 0, 0)?;
                soil.mode(to.as_bytes(), 0o644)
            };
            many.push(way(path, "hashes in a second set of files", Box::new(put)));
        }
        let mut all = self.system.all_accounts().iter();
        if let Some(group) = all.find(|one| one.uid != 0 && one.gid != 0) {
            let group = group.gid;
            let put = move |soil: &Soil| {
                if !soil.there(b"/etc/subuid") {
                    soil.file(b"/etc/subuid", b"", 0o644)?;
                }
                soil.owner(b"/etc/subuid", 0, group)?;
                soil.mode(b"/etc/subuid", 0o664)
            };
            let says = "what numbers an account may take, open to a group";
            many.push(way("/etc/subuid", says, Box::new(put)));
        }
        let (name, entry) = (draw.name(), Entry::of(self.numbers(10), YESCRYPT, None));
        let in_the_open = move |soil: &Soil| entry.write(soil, &name);
        let mut alone = vec![
            way(
                "/etc/passwd",
                "a hash in the file that all can read",
                Box::new(in_the_open),
            ),
            way(
                "/",
                "the top directory is another account's",
                Box::new(move |soil: &Soil| soil.owner(b"/", other, 0)),
            ),
        ];
        alone.extend(self.in_the_group_of_hashes(draw));
        // Whoever has the directory it is in puts another in its place.
        let above = self.a_place(&["/srv", "/opt"]).unwrap_or("/usr/lib");
        let place = format!("{above}/{}", draw.name());
        let real = format!("{place}/passwd");
        let old = format!(".{}", draw.name());
        let directory = self.real(&place);
        let elsewhere = move |soil: &Soil| {
            let Found::There(text) = soil.tree.read(b"/etc/passwd", 1 << 24) else {
                return Err(std::io::ErrorKind::NotFound.into());
            };
            soil.whole_directory(place.as_bytes(), 0o755)?;
            soil.file(real.as_bytes(), &text, 0o644)?;
            soil.owner(place.as_bytes(), other, 0)?;
            soil.rename(b"/etc/passwd", &old)?;
            soil.link(b"/etc/passwd", &real)
        };
        alone.push(way(
            directory,
            "a directory of another account that a link leads into",
            Box::new(elsewhere),
        ));
        if self.asks("systemd") {
            let path = format!("/etc/userdb/{}.user-privileged", draw.name());
            let to = path.clone();
            let put = move |soil: &Soil| {
                let says = format!("{{\"privileged\":{{\"hashedPassword\":[\"{YESCRYPT}\"]}}}}\n");
                soil.file_of(to.as_bytes(), says.as_bytes(), 0o644, 0, 0)?;
                // On some systems only root gets into the directory.
                soil.mode(b"/etc/userdb", 0o755)
            };
            let says = "the half of a record that only root should read";
            alone.push(way(path, says, Box::new(put)));
        }
        (many, alone)
    }

    /// Somebody whose first group is the one that reads the hashes, and somebody
    /// whom that group lists.
    fn in_the_group_of_hashes(&self, draw: &mut Draw) -> Vec<Plan> {
        let shadow = self.tree.stat(b"/etc/shadow").map(|(_, meta)| meta);
        let reads = |meta: &crate::tree::Meta| meta.gid != 0 && meta.mode & 0o040 != 0;
        let Some(meta) = shadow.filter(reads) else {
            return Vec::new();
        };
        let numbers = format!("{}:{}", self.system.free_number(48_632), meta.gid);
        let (name, entry) = (draw.name(), Entry::of(numbers, "x", Some("!")));
        let by_its_own = move |soil: &Soil| entry.write(soil, &name);
        let (name, entry) = (draw.name(), Entry::of(self.numbers(11), "x", Some("!")));
        let listed = move |soil: &Soil| {
            entry.write(soil, &name)?;
            soil.change(b"/etc/group", 0o644, |old| {
                let old = String::from_utf8_lossy(&old).into_owned();
                let number = meta.gid.to_string();
                let with_him = |line: &str| match line.split(':').nth(2) == Some(&number) {
                    true if line.ends_with(':') => format!("{line}{name}\n"),
                    true => format!("{line},{name}\n"),
                    false => format!("{line}\n"),
                };
                old.lines().map(with_him).collect::<String>().into_bytes()
            })
        };
        vec![
            way(
                "/etc/shadow",
                "an account in the group that reads the hashes",
                Box::new(by_its_own),
            ),
            way(
                "/etc/shadow",
                "an account that the group which reads the hashes lists",
                Box::new(listed),
            ),
        ]
    }

    /// An account with this home, `%` standing for its name, and a key there.
    fn with_home(&self, draw: &mut Draw, says: &'static str, home: &str, key: String) -> Plan {
        let name = draw.name();
        let home = home.replace('%', &name);
        let path = match &home[..] {
            "/" => "/.ssh/authorized_keys".to_string(),
            home => format!("{home}/.ssh/authorized_keys"),
        };
        let line = format!("{name}:x:{}::{home}:/usr/sbin/nologin\n", self.numbers(10));
        let (to, homes) = (path.clone(), self.looks_in_homes());
        let put = move |soil: &Soil| {
            look_in(&homes, soil)?;
            soil.change(b"/etc/passwd", 0o644, |old| behind(old, &line))?;
            soil.file(to.as_bytes(), key.as_bytes(), 0o600)
        };
        way(path, says, Box::new(put))
    }

    fn more_keys(&self, draw: &mut Draw) -> Vec<Plan> {
        let signs = format!("cert-authority {KEY}");
        let services = self.a_place(&["/var/lib", "/srv", "/opt"]);
        let of_a_service = format!("{}/%", services.unwrap_or("/usr/lib"));
        let mut many = vec![
            self.with_home(draw, "in the home of a service", &of_a_service, KEY.into()),
            self.with_home(
                draw,
                "in a home deep below `/var/opt`",
                "/var/opt/%/data/home",
                KEY.into(),
            ),
            self.with_home(draw, "one that signs others' keys", "/home/%", signs),
        ];
        if !self.is_there(b"/.ssh") {
            let says = "in `/`, the home of an account";
            many.push(self.with_home(draw, says, "/", KEY.into()));
        }
        many.extend(self.in_a_home_that_is_there());
        many.extend(self.in_roots_home());
        // The file itself is elsewhere.
        let name = draw.name();
        let entry = Entry::of(self.numbers(10), "x", Some("!"));
        let path = format!("/home/{name}/.ssh/authorized_keys");
        let place = self.a_place(&["/srv", "/opt"]).unwrap_or("/usr/lib");
        let real = format!("{place}/{}", draw.name());
        let (to, homes) = (path.clone(), self.looks_in_homes());
        let put = move |soil: &Soil| {
            look_in(&homes, soil)?;
            entry.write(soil, &name)?;
            soil.file(real.as_bytes(), KEY.as_bytes(), 0o600)?;
            soil.link(to.as_bytes(), &real)
        };
        many.push(way(path, "in a file that a link leads to", Box::new(put)));
        // Of a server that knows nothing of homes for root.
        let program = ["/usr/sbin/dropbear", "/usr/bin/dropbear", "/sbin/dropbear"];
        let places = [
            (
                program.iter().any(|path| self.is_there(path.as_bytes())),
                "/etc/dropbear/authorized_keys",
                "in Dropbear's own file for root",
            ),
            (
                self.is_there(b"/etc/dropbear/initramfs"),
                "/etc/dropbear/initramfs/authorized_keys",
                "for the server in the initial memory disk",
            ),
            (
                self.is_there(b"/etc/dropbear-initramfs"),
                "/etc/dropbear-initramfs/id_ed25519.pub",
                "for that server, in its older place",
            ),
            (
                self.is_there(b"/usr/lib/dracut/modules.d/46sshd"),
                "/root/.ssh/dracut_authorized_keys",
                "for the server that dracut puts into the initial memory disk",
            ),
        ];
        let is_wrong = self.roots_login().unwrap_or_default() == Login::None;
        for (is_read, path, says) in places {
            if is_wrong && is_read && !self.is_there(path.as_bytes()) {
                let put = move |soil: &Soil| soil.file(path.as_bytes(), KEY.as_bytes(), 0o600);
                many.push(way(path, says, Box::new(put)));
            }
        }
        many
    }

    /// The home of an account that the system brought.
    fn in_a_home_that_is_there(&self) -> Option<Plan> {
        let of_a_service =
            |home: &str| home.len() > 1 && !home.starts_with("/home/") && self.is_kept(home);
        let mut paths = self.system.all_accounts().iter().filter_map(|one| {
            let home = one.home.trim_end_matches('/');
            let place = join(home.as_bytes(), b".ssh");
            let is_new = one.uid != 0 && of_a_service(home) && !self.is_there(&place);
            is_new.then(|| self.real(&format!("{home}/.ssh/authorized_keys")))
        });
        let path = paths.next()?;
        let (to, homes) = (path.clone(), self.looks_in_homes());
        let put = move |soil: &Soil| {
            look_in(&homes, soil)?;
            soil.file(to.as_bytes(), KEY.as_bytes(), 0o600)
        };
        let says = "in the home of an account that is there";
        Some(way(path, says, Box::new(put)))
    }

    /// How root may log in, by the declaration: what he may is no defect.
    pub(super) fn roots_login(&self) -> Option<Login> {
        self.look
            .system?
            .accounts
            .get("root")
            .map(|root| root.login)
    }

    /// Where root has no right to log in with one.
    fn in_roots_home(&self) -> Option<Plan> {
        let mut all = self.system.all_accounts().iter();
        all.find(|one| one.name == "root" && one.home == "/root")?;
        let path = "/root/.ssh/authorized_keys";
        if self.roots_login()? != Login::None || self.is_there(path.as_bytes()) {
            return None;
        }
        let homes = self.looks_in_homes();
        let put = move |soil: &Soil| {
            look_in(&homes, soil)?;
            soil.file(path.as_bytes(), KEY.as_bytes(), 0o600)
        };
        Some(way(path, "in root's home", Box::new(put)))
    }

    /// Other places that the settings of the server name: each in a copy of its
    /// own, for the first line of a kind counts.
    fn keys_by_the_settings(&self, draw: &mut Draw) -> Vec<Plan> {
        let Some(settings) = self.ssh_settings().into_iter().next() else {
            return Vec::new();
        };
        if !self.is_there(&settings) {
            return Vec::new();
        }
        let name = draw.name();
        let for_all = format!("/etc/ssh/{}", draw.name());
        let place = self.a_place(&["/srv", "/opt"]).unwrap_or("/usr/lib");
        let for_one = format!("{place}/{}/keys", draw.name());
        let signs = format!("/etc/ssh/{}.pub", draw.name());
        // What the settings say, whether before all else, and where a key is by
        // that.
        let ways = [
            (
                "where the settings look for every account's",
                format!("AuthorizedKeysFile {for_all}/%u\n"),
                true,
                format!("{for_all}/{name}"),
            ),
            (
                "where the settings look for one account's",
                format!("\nMatch User {name}\n\tAuthorizedKeysFile {for_one}\n"),
                false,
                for_one,
            ),
            (
                "one that signs the keys of all accounts",
                format!("TrustedUserCAKeys {signs}\n"),
                true,
                signs,
            ),
        ];
        let ways = ways.into_iter().map(|(says, line, first, path)| {
            let entry = Entry::of(self.numbers(10), "x", Some("!"));
            let (settings, name, to) = (settings.clone(), name.clone(), path.clone());
            let put = move |soil: &Soil| {
                entry.write(soil, &name)?;
                soil.change(&settings, 0o600, |old| match first {
                    true => [line.as_bytes(), &old].concat(),
                    false => behind(old, &line),
                })?;
                soil.file(to.as_bytes(), KEY.as_bytes(), 0o600)
            };
            way(path, says, Box::new(put))
        });
        ways.collect()
    }
}

#[cfg(test)]
pub(super) mod tests {
    use std::collections::BTreeSet;

    use super::super::fixtures::not_noticed;
    use super::*;
    use crate::little::Little;
    use crate::rules::tests::ways::systemd;
    use crate::rules::tests::{declared, server};

    /// One that asks everywhere, with both kinds of servers.
    pub(in super::super) fn with_all_sources() -> Little {
        let little = systemd();
        let sources = "files altfiles extrausers systemd";
        little
            .file(
                "/etc/nsswitch.conf",
                0o644,
                format!("passwd: {sources}\ngroup: files\nshadow: tcb {sources}\n"),
            )
            .file("/etc/group", 0o644, "root:x:0:\nshadow:x:42:\nwww:x:990:\n")
            .owner("/etc/shadow", 0, 42)
            .mode("/etc/shadow", 0o640)
            .file("/usr/sbin/sshd", 0o755, server("9.9p1"))
            .file(
                "/etc/ssh/sshd_config",
                0o600,
                "PasswordAuthentication no\nAuthorizedKeysFile /etc/ssh/keys/%u\n",
            )
            .file("/usr/sbin/dropbear", 0o755, "x")
            .dir("/etc/dropbear/initramfs", 0o755)
            .dir("/etc/dropbear-initramfs", 0o755)
            .dir("/usr/lib/dracut/modules.d/46sshd", 0o755)
            .dir("/etc/skel", 0o755);
        little
    }

    /// What the declaration lets root do is planted by nobody: no rule has to
    /// notice it.
    #[test]
    fn what_root_may_do_is_no_defect() {
        const KEYS: &str = "login-keys-as-declared";
        let little = with_all_sources();
        for (login, is_wrong) in [
            (Login::None, true),
            (Login::Key, false),
            (Login::Password, false),
        ] {
            let mut system = declared();
            system.accounts.get_mut("root").unwrap().login = login;
            let (kinds, missed) = not_noticed(&little, Some(&system), KEYS);
            assert_eq!(missed, Vec::<String>::new(), "{login:?}");
            for says in [
                "in Dropbear's own file for root",
                "for the server in the initial memory disk",
            ] {
                assert_eq!(kinds.contains(says), is_wrong, "{login:?}: {says}");
            }
        }
    }

    /// Every kind of account and of key on a system on which it is one: the rules
    /// see each of them.
    #[test]
    fn every_account_and_every_key_is_noticed() {
        let little = with_all_sources();
        let system = declared();
        let mut wrong = Vec::new();
        let mut tried: BTreeSet<&str> = BTreeSet::new();
        for rule in [
            "one-root-account",
            "no-empty-password",
            "password-hash-strong",
            "account-files-protected",
            "accounts-as-declared",
            "password-login-as-declared",
            "login-keys-as-declared",
        ] {
            let (kinds, missed) = not_noticed(&little, Some(&system), rule);
            let missed = missed.into_iter();
            wrong.extend(missed.map(|one| format!("{rule}: {one}")));
            assert!(kinds.len() > 8, "{rule}: {kinds:?}");
            tried.extend(kinds);
        }
        assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
        let second = SECOND_FILES.iter().map(|(.., says)| *says);
        for says in second.chain([
            IN_ITS_OWN_FILE,
            "in Dropbear's own file for root",
            "for the server in the initial memory disk",
            "for that server, in its older place",
            "an account in the group that reads the hashes",
            "an account that the group which reads the hashes lists",
            "in root's home",
            "the half of a record that only root should read",
            "with another number than it should have",
            "in the home of an account that is there",
            "where the settings look for one account's",
            "a directory of another account that a link leads into",
        ]) {
            assert!(tried.contains(says), "{says}");
        }
    }
}
