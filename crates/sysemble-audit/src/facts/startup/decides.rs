//! What decides on what root runs at boot, besides the programs and the scripts
//! themselves: the file an interpreter is given to run, the files that say what
//! is started, and those a service gets its settings from. Whoever can change
//! one of them has his own commands run as root.

use std::collections::BTreeSet;

use super::shell::whole;
use super::systemd::Unit;
use super::{is_wrapped, stat_below, Reader, Started, Startup};
use crate::tree::{name, Tree};

/// How a file decides on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Decides {
    /// It says what root starts.
    Says,
    /// A service that root starts gets its settings from it.
    Sets,
}

/// A program that runs what is in a file it is told.
struct Interpreter {
    /// What it is called; a version behind it does not matter: `python3.12`.
    called: &'static [&'static str],
    /// Options with a word of their own behind them.
    with_a_word: &'static [&'static str],
    /// Options that name the file.
    names_it: &'static [&'static str],
    /// The first word that is no option names it too.
    first_word: bool,
    /// Letters of an option that has the code itself, or the name of a module.
    is_code: &'static [u8],
    /// Words in front of the file that say what is to be done.
    verbs: &'static [&'static str],
}

const fn interpreter(
    called: &'static [&'static str],
    with_a_word: &'static [&'static str],
    is_code: &'static [u8],
) -> Interpreter {
    Interpreter {
        called,
        with_a_word,
        names_it: &[],
        first_word: true,
        is_code,
        verbs: &[],
    }
}

impl Interpreter {
    const fn or_by(mut self, options: &'static [&'static str]) -> Interpreter {
        self.names_it = options;
        self
    }

    const fn only_by(mut self, options: &'static [&'static str]) -> Interpreter {
        (self.names_it, self.first_word) = (options, false);
        self
    }

    const fn told_to(mut self, verbs: &'static [&'static str]) -> Interpreter {
        self.verbs = verbs;
        self
    }
}

/// By the manuals of these programs.
#[rustfmt::skip]
const INTERPRETERS: &[Interpreter] = &[
    interpreter(&["python", "pypy", "micropython"], &["-W", "-X"], b"cm"),
    interpreter(&["perl"], &["-I"], b"eE"),
    interpreter(&["ruby", "jruby"], &["-I", "-r", "-C"], b"e"),
    interpreter(&["node", "nodejs"], &["-r", "--require", "--import"], b"ep"),
    interpreter(&["bun", "deno"], &["-r", "--config"], b"e").told_to(&["run"]),
    interpreter(&["php"], &["-c", "-d", "-z", "-t", "-S"], b"rBRE").or_by(&["-f"]),
    interpreter(&["lua", "luajit", "texlua"], &["-l"], b"e"),
    interpreter(&["tclsh", "wish"], &["-encoding"], b""),
    interpreter(&["expect"], &["-c"], b"").or_by(&["-f"]),
    interpreter(&["Rscript", "guile", "escript", "gjs", "groovy", "julia", "mono"], &[], b"e"),
    interpreter(&["dotnet"], &["--depsfile", "--runtimeconfig"], b"").told_to(&["exec"]),
    interpreter(&["java"], &["-cp", "-classpath", "--class-path", "-p", "--module-path"], b"")
        .only_by(&["-jar", "-cp", "-classpath", "--class-path"]),
    interpreter(&["awk", "gawk", "mawk", "nawk"], &["-v", "-F"], b"").only_by(&["-f", "--file"]),
    interpreter(&["make", "gmake"], &["-j"], b"").only_by(&["-f", "--file", "-C", "--directory"]),
];

/// A shell is given one in the same way. What it does by that is read where the
/// scripts are.
const SHELL: Interpreter = interpreter(
    &["sh", "ash", "bash", "dash", "ksh", "mksh", "zsh"],
    &["-o", "+o", "-O", "+O", "--rcfile", "--init-file"],
    b"cs",
);

/// Those that keep a program running in a place of its own, in front of it.
const KEEPERS: &[&str] = &["screen", "tmux", "xterm", "daemonize", "daemon", "forever"];

impl Interpreter {
    fn of(called: &[u8]) -> Option<&'static Interpreter> {
        INTERPRETERS.iter().find(|one| one.is_called(called))
    }

    /// The same with the shells.
    fn or_a_shell(called: &[u8]) -> Option<&'static Interpreter> {
        Interpreter::of(called).or(Some(&SHELL).filter(|shell| shell.is_called(called)))
    }

    fn is_called(&self, called: &[u8]) -> bool {
        self.called.iter().any(|known| {
            let version = called.strip_prefix(known.as_bytes());
            version.is_some_and(|rest| rest.iter().all(|b| b.is_ascii_digit() || *b == b'.'))
        })
    }

    /// The files it is told to run, by the words behind its name.
    fn told<'a>(&self, words: &'a [Vec<u8>]) -> Vec<&'a [u8]> {
        let is = |word: &[u8], options: &[&str]| options.iter().any(|one| one.as_bytes() == word);
        let mut found: Vec<&[u8]> = Vec::new();
        let mut rest = words.iter().map(Vec::as_slice);
        while let Some(word) = rest.next() {
            if is(word, self.names_it) {
                // Places for classes, one behind the other.
                found.extend(
                    rest.next()
                        .into_iter()
                        .flat_map(|w| w.split(|b| *b == b':')),
                );
            } else if is(word, self.with_a_word) {
                rest.next();
            } else if word.starts_with(b"-") && word.len() > 1 {
                let letters = &word[1..];
                let long = letters.starts_with(b"-") || letters.len() > 4;
                if !long && letters.iter().any(|b| self.is_code.contains(b)) {
                    return found;
                }
            } else if !is(word, self.verbs) {
                if self.first_word && found.is_empty() {
                    found.push(word);
                }
                return found;
            }
        }
        found
    }
}

pub(crate) fn is_an_interpreter(called: &[u8]) -> bool {
    Interpreter::of(called).is_some()
}

impl Startup {
    /// What interpreters are given to run runs, and by root where root starts
    /// them; then what says so decides on it.
    pub(super) fn decided(&mut self, tree: &Tree) {
        let (mut runs, mut says) = (Vec::new(), BTreeSet::new());
        for one in &self.started {
            let by = &one.by[..];
            if one.as_root {
                says.insert(by);
            }
            // Where the script is by then, or the unit starts it.
            let from = self.started_in.get(by).map(Vec::as_slice);
            let from = one.went.as_deref().or(from);
            for file in one.given_to_run() {
                let path = whole(file, from);
                let file = path.and_then(|path| stat_below(tree, &one.root, &path));
                let file = file.filter(|(_, meta)| meta.is_file());
                runs.extend(file.map(|(real, _)| (real, one.as_root)));
            }
        }
        let by_root = runs.iter().filter(|(_, as_root)| *as_root);
        self.by_root.extend(by_root.map(|(real, _)| real.clone()));
        self.given.extend(runs.into_iter().map(|(real, _)| real));
        let says = says.into_iter().filter_map(|by| tree.stat(by));
        for (path, _) in says.filter(|(_, meta)| meta.is_file()) {
            self.decides.entry(path).or_insert(Decides::Says);
        }
    }
}

impl Started {
    /// The files that this command gives to an interpreter.
    fn given_to_run(&self) -> Vec<&[u8]> {
        // One that is not on the disk runs nothing.
        let Some(program) = self.program.as_deref().map(name) else {
            return Vec::new();
        };
        let kept = KEEPERS.iter().any(|one| one.as_bytes() == program);
        if !kept && Interpreter::or_a_shell(program).is_none() {
            let mut own = self.words.iter().filter(|word| !is_wrapped(word));
            // Called by a link to it: `node -> nodejs-22`.
            if own
                .next()
                .and_then(|word| Interpreter::or_a_shell(name(word)))
                .is_none()
            {
                return Vec::new();
            }
        }
        let mut words = self.words.iter().enumerate();
        let found = words.find_map(|(at, word)| Some((at, Interpreter::or_a_shell(name(word))?)));
        found.map_or_else(Vec::new, |(at, one)| one.told(&self.words[at + 1..]))
    }
}

impl Reader<'_> {
    /// What stands around the commands of a unit that root starts.
    pub(super) fn around(&mut self, unit: &Unit) {
        let place = unit.started_in();
        for file in unit.files() {
            self.found.started_in.insert(file.to_vec(), place.clone());
            self.decides(file, Decides::Says);
        }
        for path in unit.files_of_settings() {
            for file in self.glob(&path) {
                self.decides(&file, Decides::Sets);
            }
        }
    }

    fn decides(&mut self, path: &[u8], how: Decides) {
        if let Some((real, meta)) = self.tree.stat(path) {
            if meta.is_file() {
                self.found.decides.entry(real).or_insert(how);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_interpreter_runs_the_file_it_is_told() {
        for (line, wanted) in [
            ("python3 /srv/a.py", &["/srv/a.py"][..]),
            ("python3.12 -u -X dev /srv/a.py --all x", &["/srv/a.py"]),
            ("/usr/bin/python a.py", &["a.py"]),
            ("python3 -m http.server", &[]),
            ("python3 -um http.server", &[]),
            ("python3 -c 'import x' /srv/a.py", &[]),
            ("perl -w /srv/a.pl", &["/srv/a.pl"]),
            ("perl -ne 'print' /srv/a.txt", &[]),
            (
                "node --max-old-space-size=99 -r x /srv/a.js",
                &["/srv/a.js"],
            ),
            ("deno run --allow-all /srv/a.ts", &["/srv/a.ts"]),
            ("php -f /srv/a.php", &["/srv/a.php"]),
            ("java -Xmx1g -jar /srv/a.jar --port 1", &["/srv/a.jar"]),
            (
                "java -cp /srv/a.jar:/srv/b.jar x.Main",
                &["/srv/a.jar", "/srv/b.jar"],
            ),
            ("java x.Main", &[]),
            ("awk '{print $1}' /srv/in", &[]),
            ("make -C /srv/x all", &["/srv/x"]),
            ("dotnet /srv/a.dll", &["/srv/a.dll"]),
            ("awk -f /srv/a.awk /srv/in", &["/srv/a.awk"]),
            ("python-config /srv/a", &[]),
            ("expect -f /srv/a.exp", &["/srv/a.exp"]),
        ] {
            let words: Vec<Vec<u8>> = super::super::systemd::words(line.as_bytes());
            let called = Interpreter::of(name(&words[0]));
            let found = called.map_or_else(Vec::new, |one| one.told(&words[1..]));
            let wanted: Vec<&[u8]> = wanted.iter().map(|path| path.as_bytes()).collect();
            assert_eq!(found, wanted, "{line}");
        }
    }
}
