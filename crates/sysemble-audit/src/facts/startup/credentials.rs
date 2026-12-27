//! Texts that are kept in files, or stand on the kernel's line, for a service
//! that asks for them by name: `systemd.system-credentials(7)`,
//! `ImportCredential=` and its relatives in `systemd.exec(5)`.

use super::first_start::{FirstStart, Makes, Password};
use super::systemd::Unit;
use super::{hooks, How, Reader, Startup, Variables};
use crate::text::{fits, from_base64, shown};

/// With `.encrypted` behind them for those only the system itself can read.
const PLACES: &[&str] = &[
    "/etc/credstore",
    "/usr/local/lib/credstore",
    "/usr/lib/credstore",
];

/// What systemd's part in the firmware hands to the first program, where the
/// partition that it starts from is mounted. The first program takes only
/// encrypted ones from there.
const FOR_THE_START: &[&str] = &[
    "/boot/loader/credentials/*.cred",
    "/boot/efi/loader/credentials/*.cred",
    "/efi/loader/credentials/*.cred",
    "/boot/EFI/Linux/*.efi.extra.d/*.cred",
    "/boot/efi/EFI/Linux/*.efi.extra.d/*.cred",
    "/efi/EFI/Linux/*.efi.extra.d/*.cred",
];

/// What something for the start can hold that was not read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Holds {
    /// For the kernel, once it runs.
    Settings,
    Mounts,
    Accounts,
}

/// A credential for the start of which nobody knows here what it says.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Closed {
    path: Vec<u8>,
    name: Vec<u8>,
}

impl Closed {
    /// `man systemd.system-credentials`. A unit can do everything.
    fn holds(&self, what: Holds) -> bool {
        match (&self.name[..], what) {
            (b"sysctl.extra", Holds::Settings) => true,
            (b"fstab.extra", Holds::Mounts) => true,
            (b"sysusers.extra", Holds::Accounts) => true,
            // A line of it can write to `/proc/sys`.
            (b"tmpfiles.extra", Holds::Settings | Holds::Accounts) => true,
            (name, Holds::Accounts) if is_an_account(name) => true,
            (name, _) => is_a_unit(name) || is_a_rule(name),
        }
    }
}

impl Startup {
    /// Why nobody can tell from this disk alone what of this kind there is.
    pub fn closed(&self, what: Holds) -> Vec<String> {
        let holds = self.closed.iter().filter(|one| one.holds(what));
        let says = |one: &Closed| {
            format!(
                "`{}` is for the start, and what it says there was not read",
                shown(&one.path)
            )
        };
        holds.map(says).collect()
    }
}

/// Whether it is a unit, or a file for one: systemd's own generator writes
/// these.
fn is_a_unit(name: &[u8]) -> bool {
    let begins = [&b"systemd.extra-unit."[..], b"systemd.unit-dropin."];
    begins.iter().any(|begins| name.starts_with(begins))
}

/// Rules of udev, which start commands.
fn is_a_rule(name: &[u8]) -> bool {
    name.starts_with(b"udev.rules.")
}

/// Records of users and of groups: `systemd-userdbd.service(8)` and
/// `systemd-homed-firstboot.service(8)`.
fn is_an_account(name: &[u8]) -> bool {
    let begins = [&b"userdb."[..], b"home.create.", b"home.register."];
    begins.iter().any(|begins| name.starts_with(begins))
}

/// One a unit asks for, and where it says itself what that is.
enum Asked {
    /// Every one whose name fits.
    Kept(Vec<u8>),
    /// Its name and the file it is in.
    In(Vec<u8>, Vec<u8>),
    /// The same for one that is encrypted.
    Closed(Vec<u8>, Vec<u8>),
    /// Its name and the text, which may be encrypted.
    Is(Vec<u8>, Option<Vec<u8>>),
}

/// The file one is in, its name, and its text unless that is encrypted.
type Kept = (Vec<u8>, Vec<u8>, Option<Vec<u8>>);

fn asked(unit: &Unit) -> Vec<Asked> {
    let mut found = Vec::new();
    let both = |line: &[u8]| {
        let sign = line.iter().position(|b| *b == b':')?;
        Some((line[..sign].to_vec(), line[sign + 1..].to_vec()))
    };
    for line in unit.all("Service", "ImportCredential") {
        found.push(Asked::Kept(line.to_vec()));
    }
    for line in unit.all("Service", "LoadCredential") {
        found.push(match both(line) {
            Some((name, path)) if path.starts_with(b"/") => Asked::In(name, path),
            Some((name, _)) => Asked::Kept(name),
            None => Asked::Kept(line.to_vec()),
        });
    }
    for line in unit.all("Service", "SetCredential") {
        found.extend(both(line).map(|(name, text)| Asked::Is(name, Some(text))));
    }
    for line in unit.all("Service", "SetCredentialEncrypted") {
        found.extend(both(line).map(|(name, _)| Asked::Is(name, None)));
    }
    for line in unit.all("Service", "LoadCredentialEncrypted") {
        found.push(match both(line) {
            Some((name, path)) if path.starts_with(b"/") => Asked::Closed(name, path),
            Some((name, _)) => Asked::Kept(name),
            None => Asked::Kept(line.to_vec()),
        });
    }
    found
}

impl Reader<'_> {
    /// Those that change what is started or who can log in.
    pub(super) fn credentials(&mut self) {
        let mut found: Vec<Kept> = Vec::new();
        let mut wanted: Vec<Vec<u8>> = Vec::new();
        let units = self.found.units.found.values();
        let units: Vec<(Vec<u8>, Vec<Asked>)> =
            units.map(|unit| (unit.path.clone(), asked(unit))).collect();
        for (by, all) in units {
            for one in all {
                match one {
                    Asked::Kept(pattern) => wanted.push(pattern),
                    Asked::Is(name, text) => found.push((by.clone(), name, text)),
                    Asked::In(name, path) => {
                        let text = self.says(&path).unwrap_or_default();
                        found.push((path, name, Some(text)));
                    }
                    Asked::Closed(name, path) => {
                        let there = self.tree.stat(&path).is_some();
                        found.extend(there.then_some((path, name, None)));
                    }
                }
            }
        }
        for (place, end) in PLACES
            .iter()
            .flat_map(|place| [(place, ""), (place, ".encrypted")])
        {
            let place = format!("{place}{end}");
            for file in self.tree.list(place.as_bytes()) {
                if wanted.iter().any(|pattern| fits(pattern, &file)) {
                    let path = [place.as_bytes(), b"/", &file].concat();
                    let text = end.is_empty().then(|| self.says(&path).unwrap_or_default());
                    found.push((path, file, text));
                }
            }
        }
        for path in FOR_THE_START {
            for path in self.glob(path.as_bytes()) {
                let own = path.rsplit(|b| *b == b'/').next().unwrap_or_default();
                let own = own.strip_suffix(b".cred").unwrap_or(own).to_vec();
                found.push((path, own, None));
            }
        }
        for word in self.found.kernel_line.words() {
            let plain = word.text.strip_prefix("systemd.set_credential=");
            let coded = word.text.strip_prefix("systemd.set_credential_binary=");
            if let Some((name, text)) = plain.or(coded).and_then(|text| text.split_once(':')) {
                let asked = wanted.iter().any(|pattern| fits(pattern, name.as_bytes()));
                // This one is for a generator, and no unit asks for it.
                if asked || name == "fstab.extra" || is_a_unit(name.as_bytes()) {
                    let text = match plain {
                        Some(_) => text.as_bytes().to_vec(),
                        None => from_base64(text.as_bytes()),
                    };
                    let by = word.by.clone().into_bytes();
                    found.push((by, name.as_bytes().to_vec(), Some(text)));
                }
            }
        }
        for (by, name, text) in found {
            self.credential(&by, &name, text.as_deref());
        }
    }

    fn credential(&mut self, by: &[u8], name: &[u8], text: Option<&[u8]>) {
        let root = || "root".to_string();
        let starts = match name {
            b"agetty.autologin" => self.knows("agetty", name),
            b"login.noauth" => self.knows("login", name),
            _ => name.ends_with(b".extra") || is_a_unit(name) || is_a_rule(name),
        };
        let is_read = text.is_some() && (name == b"sysctl.extra" || is_a_rule(name));
        if !is_read && (starts || is_an_account(name)) {
            self.found.closed.insert(Closed {
                path: by.to_vec(),
                name: name.to_vec(),
            });
        }
        if starts && text.is_none() {
            self.not_read(
                by,
                "is encrypted, and what is started or made by it was not read",
            );
            return;
        }
        let text = text.unwrap_or_default();
        let makes = match name {
            b"agetty.autologin" if starts => {
                self.logs_in(by, text.trim_ascii(), How::root());
                return;
            }
            b"login.noauth" if starts => {
                if matches!(text.trim_ascii(), b"1" | b"yes" | b"true" | b"on") {
                    self.logs_in(by, b"root", How::root());
                }
                return;
            }
            b"sysctl.extra" => {
                hooks::settings_in(self, by, text, How::root());
                self.found
                    .told_the_kernel
                    .push((by.to_vec(), text.to_vec()));
                return;
            }
            _ if is_a_rule(name) => {
                self.rules_of_udev(by, text, How::root().when(hooks::DEVICE));
                return;
            }
            b"tmpfiles.extra" | b"sysusers.extra" | b"fstab.extra" => {
                self.not_read(
                    by,
                    "has lines for files, accounts or mounts of the start, and these were not read",
                );
                return;
            }
            _ if is_a_unit(name) => {
                self.not_read(by, "has a unit for the start in it, and that was not read");
                return;
            }
            b"passwd.plaintext-password.root" => Makes::PasswordOf(root(), Password::Plain),
            b"passwd.hashed-password.root" => Makes::PasswordOf(root(), Password::Hash),
            b"ssh.authorized_keys.root" => Makes::KeyOf(root()),
            _ => return,
        };
        self.at_the_first_start(FirstStart {
            by: by.to_vec(),
            with: "systemd",
            perhaps: false,
            makes,
        });
    }

    /// Only the newer ones of these programs ask for it, and then its name
    /// stands in them.
    fn knows(&mut self, program: &str, asked: &[u8]) -> bool {
        const MOST: u64 = 16 * 1024 * 1024;
        let path = self.program(program.as_bytes(), &Variables::new());
        let bytes = path.and_then(|path| self.tree.says(&path, MOST, &mut Vec::new()));
        bytes
            .unwrap_or_default()
            .windows(asked.len())
            .any(|window| window == asked)
    }
}
