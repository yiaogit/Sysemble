//! Libraries that are loaded before those a program asks for, and places where
//! they are looked for first: `ld.so(8)`. Whoever can put a file there has a
//! part in every program that is started so.

use super::shell::{self, Variables};
use super::systemd::{environment, of_the_manager, words, Given, Unit};
use super::Reader;

/// The file the loader reads itself, for every program.
const PRELOAD: &str = "/etc/ld.so.preload";
/// The variables it listens to.
const VARIABLES: &[&str] = &["LD_PRELOAD", "LD_AUDIT", "LD_LIBRARY_PATH"];

const ALL: &str = "every program";
const ALL_UNITS: &str = "everything systemd starts";
const LOGINS: &str = "whoever is logged in";

/// One of these that something on the disk sets.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct InFront {
    /// The file that says so.
    pub by: Vec<u8>,
    variable: &'static str,
    value: Vec<u8>,
    /// For whose programs.
    pub of: &'static str,
    /// The directory it is started in, when that is known.
    pub from: Option<Vec<u8>>,
}

impl InFront {
    /// Whether it names directories, and not libraries.
    pub fn is_a_place(&self) -> bool {
        self.variable == "LD_LIBRARY_PATH"
    }

    /// What it names, one by one. An empty part among directories is the one
    /// somebody happens to be in.
    pub fn parts(&self) -> Vec<&[u8]> {
        let place = self.is_a_place();
        let parts = self.value.split(|b| match place {
            true => b":;".contains(b),
            false => *b == b':' || b.is_ascii_whitespace(),
        });
        // As a whole it is as good as none.
        let none = self.value.is_empty();
        parts
            .filter(|part| !none && (place || !part.is_empty()))
            .collect()
    }
}

fn known(variable: &[u8]) -> Option<&'static str> {
    let mut all = VARIABLES.iter().copied();
    all.find(|own| own.as_bytes() == variable)
}

impl Reader<'_> {
    pub(super) fn put_in_front(
        &mut self,
        by: &[u8],
        variable: &[u8],
        value: &[u8],
        of: &'static str,
        from: Option<&[u8]>,
    ) {
        if let Some(variable) = known(variable).filter(|_| !self.only_perhaps) {
            self.found.in_front.insert(InFront {
                by: by.to_vec(),
                variable,
                value: value.to_vec(),
                of,
                from: from.map(<[u8]>::to_vec),
            });
        }
    }

    /// What is set for more than one service or script.
    pub(super) fn in_front_of_all(&mut self) {
        // Comments begin with `#`.
        let bytes = self.says(PRELOAD.as_bytes()).unwrap_or_default();
        let lines = bytes.split(|b| *b == b'\n');
        let lines = lines.map(|line| line.split(|b| *b == b'#').next().unwrap_or_default());
        let value = lines.collect::<Vec<_>>().join(&b' ');
        if !value.trim_ascii().is_empty() {
            self.found.in_front.insert(InFront {
                by: PRELOAD.as_bytes().to_vec(),
                variable: "",
                value,
                of: ALL,
                from: None,
            });
        }
        // `pam_env(8)` reads both when somebody logs in.
        for (path, bytes) in self.texts(&["/etc/environment"]) {
            for (key, value) in environment(&bytes) {
                let key = key.strip_prefix(b"export ").unwrap_or(&key);
                self.put_in_front(&path, key, &value, LOGINS, None);
            }
        }
        for (path, bytes) in self.texts(&["/etc/security/pam_env.conf"]) {
            for line in bytes.split(|b| *b == b'\n') {
                let mut words = words(line).into_iter();
                let variable = words.next().unwrap_or_default();
                for word in words {
                    for kind in [&b"DEFAULT="[..], b"OVERRIDE="] {
                        if let Some(value) = word.strip_prefix(kind) {
                            self.put_in_front(&path, &variable, value, LOGINS, None);
                        }
                    }
                }
            }
        }
        // `environment.d(5)`: for the systemd of an account.
        let places = ["/etc", "/run", "/usr/local/lib", "/usr/lib", "/lib"];
        let places = places.map(|place| format!("{place}/environment.d"));
        let places: Vec<&str> = places.iter().map(String::as_str).collect();
        for (path, bytes) in self.first_texts(&places, ".conf") {
            // One of them is often a link to the file above.
            let path = self.tree.resolve(&path).unwrap_or(path);
            for (key, value) in environment(&bytes) {
                self.put_in_front(&path, &key, &value, LOGINS, None);
            }
        }
        for word in self.found.kernel_line.words() {
            let own = word.text.strip_prefix("systemd.setenv=");
            let (of, setting) = match own {
                Some(setting) => (ALL_UNITS, setting),
                None => ("the first program", &word.text[..]),
            };
            if let Some((key, value)) = setting.split_once('=') {
                let (key, value) = (key.as_bytes(), value.as_bytes());
                self.put_in_front(word.by.as_bytes(), key, value, of, Some(b"/"));
            }
        }
    }

    /// What the systemd of the system gives to everything it starts:
    /// `systemd-system.conf(5)`, and `systemd.setenv=` on the kernel's line.
    pub(super) fn in_front_of_units(&mut self) -> Variables {
        let mut files = self.files(&["/etc/systemd/system.conf"]);
        let places = ["/etc", "/usr/local/lib", "/usr/lib", "/lib"];
        let places = places.map(|place| format!("{place}/systemd/system.conf.d"));
        let places = places.each_ref().map(|place| place.as_bytes());
        files.extend(self.tree.first_of_each_name(&places, b".conf"));
        let mut all = Variables::new();
        let set = |all: &mut Variables, word: &[u8]| {
            if let Some(sign) = shell::assigned(word) {
                all.insert(word[..sign].to_vec(), word[sign + 1..].to_vec());
            }
        };
        for path in files {
            let bytes = self.says(&path).unwrap_or_default();
            for value in of_the_manager(&bytes, "ManagerEnvironment") {
                for word in words(&value) {
                    self.assigned_in_front(&path, &word, ALL_UNITS, Some(b"/"));
                }
            }
            for value in of_the_manager(&bytes, "DefaultEnvironment") {
                // An empty one takes back what was said before.
                if value.is_empty() {
                    all = Variables::new();
                }
                for word in words(&value) {
                    self.assigned_in_front(&path, &word, ALL_UNITS, Some(b"/"));
                    set(&mut all, &word);
                }
            }
        }
        for word in self
            .found
            .kernel_line
            .words()
            .iter()
            .filter(|word| word.sure)
        {
            if let Some(setting) = word.text.strip_prefix("systemd.setenv=") {
                set(&mut all, setting.as_bytes());
            }
        }
        all
    }

    /// What a unit gives to what it starts.
    pub(super) fn in_front_of(&mut self, unit: &Unit, settings: &[Given]) {
        let gone = unit.taken_away();
        for (by, key, value) in settings {
            if !gone.contains(key) {
                let from = unit.started_in();
                self.put_in_front(by, key, value, "what it starts", Some(&from));
            }
        }
    }

    /// `LD_PRELOAD=x`, among the words of a command.
    pub(super) fn assigned_in_front(
        &mut self,
        by: &[u8],
        word: &[u8],
        of: &'static str,
        from: Option<&[u8]>,
    ) {
        if let Some(sign) = shell::assigned(word) {
            self.put_in_front(by, &word[..sign], &word[sign + 1..], of, from);
        }
    }

    /// What a script has set in the end, and did not get from who started it.
    pub(super) fn set_in_front(&mut self, by: &[u8], known: &Variables, given: &Variables) {
        for variable in VARIABLES {
            let own = known.get(variable.as_bytes());
            if let Some(value) = own.filter(|_| own != given.get(variable.as_bytes())) {
                let value = value.clone();
                let by = known.set_by(variable.as_bytes()).unwrap_or(by);
                self.put_in_front(
                    by,
                    variable.as_bytes(),
                    &value,
                    "what it starts",
                    Some(b"/"),
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_variable_names_is_taken_apart() {
        let parts = |variable: &'static str, value: &str| {
            let one = InFront {
                by: Vec::new(),
                variable,
                value: value.as_bytes().to_vec(),
                of: ALL,
                from: None,
            };
            let parts = one.parts().into_iter().map(crate::text::shown);
            parts.collect::<Vec<_>>()
        };
        assert_eq!(
            parts("LD_PRELOAD", "a.so /b.so:/c.so  "),
            ["a.so", "/b.so", "/c.so"]
        );
        assert_eq!(
            parts("LD_LIBRARY_PATH", "/a:;/b c:"),
            ["/a", "", "/b c", ""]
        );
        assert!(parts("LD_LIBRARY_PATH", "").is_empty());
    }
}
