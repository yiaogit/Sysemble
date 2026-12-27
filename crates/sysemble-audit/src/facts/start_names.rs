//! Commands that name the files with the accounts, and what they do to these is
//! not known.
//!
//! Which program changes a file nobody can list. So it is the other way round:
//! whatever a start script runs and names one of these files, or the directory
//! they lie in, counts as something that can change them, unless it stands in
//! the table below. A program that names nothing of the kind stays outside:
//! what it does stands on no disk.

use super::start_accounts::{is_known, own_word, MARK};
use super::startup::shell;
use crate::text::{fits, has_pattern};
use crate::tree::name;

/// What a command names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Named {
    /// One of the files, by its name in `/etc`.
    File(&'static str),
    /// `/etc`, or the root with all that is below it.
    All,
}

/// In `/etc`.
const FILES: &[&str] = &["passwd", "shadow", "group", "gshadow", "subuid", "subgid"];

/// Commands that leave the text of a file as it is that they are given, each
/// with the options by which they do not. A star stands for more letters. From
/// the manuals of the GNU programs, of BusyBox and of the shells.
#[rustfmt::skip]
const HARMLESS: &[(&str, &[&str])] = &[
    // ---- They read, and write what they have to say to where that goes.
    ("cat", &[]), ("tac", &[]), ("nl", &[]), ("head", &[]), ("tail", &[]), ("less", &[]), ("more", &[]), ("zcat", &[]),
    ("grep", &[]), ("egrep", &[]), ("fgrep", &[]), ("zgrep", &[]), ("cut", &[]), ("tr", &[]), ("wc", &[]), ("sort", &["-o*", "--output*"]),
    ("paste", &[]), ("join", &[]), ("comm", &[]), ("diff", &[]), ("cmp", &[]), ("awk", INPLACE), ("gawk", INPLACE), ("mawk", INPLACE), ("nawk", INPLACE),
    ("md5sum", &[]), ("sha1sum", &[]), ("sha256sum", &[]), ("sha512sum", &[]), ("b2sum", &[]), ("dd", &[]), ("perl", &[]), ("cksum", &[]), ("sum", &[]),
    ("od", &[]), ("hexdump", &[]), ("strings", &[]), ("file", &["-C", "--compile"]), ("stat", &[]), ("ls", &[]), ("tree", &["-o"]),
    ("du", &[]), ("df", &[]), ("find", FINDS), ("getent", &[]), ("id", &[]), ("groups", &[]), ("who", &[]), ("whoami", &[]), ("last", &[]),
    ("test", &[]), ("[", &[]), ("[[", &[]), ("expr", &[]), ("readlink", &[]), ("realpath", &[]), ("basename", &[]), ("dirname", &[]), ("pwd", &[]),
    ("findmnt", &[]), ("mountpoint", &[]), ("lsof", &[]), ("fuser", &["-k"]), ("lsattr", &[]), ("getfacl", &[]), ("getfattr", &[]),
    ("inotifywait", &["-o*"]), ("inotifywatch", &[]), ("logger", &[]), ("envsubst", &[]), ("read", &[]), ("mapfile", &[]),
    ("compgen", &[]), ("complete", &[]), ("whiptail", &[]), ("dialog", &[]),
    // ---- Words of the shell; what `eval` and the like are told is read as commands.
    ("echo", &[]), ("printf", &[]), (":", &[]), ("true", &[]), ("false", &[]), ("exit", &[]), ("return", &[]), ("shift", &[]), ("set", &[]), ("unset", &[]),
    ("export", &[]), ("local", &[]), ("readonly", &[]), ("declare", &[]), ("typeset", &[]), ("alias", &[]), ("type", &[]), ("which", &[]), ("command", &[]),
    ("cd", &[]), ("pushd", &[]), ("popd", &[]), (".", &[]), ("source", &[]), ("eval", &[]), ("trap", &[]), ("case", &[]), ("umask", &[]), ("sleep", &[]),
    // ---- They change who may do what with a file, or when it was changed.
    ("chmod", &[]), ("chown", &[]), ("chgrp", &[]), ("chattr", &[]), ("chcon", &[]), ("restorecon", &[]), ("setfiles", &[]), ("fixfiles", &[]),
    ("setfacl", &[]), ("setfattr", &[]), ("touch", &[]), ("sync", &[]),
    // ---- They make a directory, or take away an empty one.
    ("mkdir", &[]), ("rmdir", &[]), ("umount", &[]),
    // ---- They write to a place of their own.
    ("ldconfig", &[]), ("depmod", &[]), ("systemd-tmpfiles", &[]), ("systemd-hwdb", &[]), ("systemd-machine-id-setup", &[]), ("run-parts", &[]),
    // ---- What they are told is done on another machine.
    ("ssh", &[]),
    // ---- OpenWrt: lines of its settings, and what a service sees and may not change.
    ("config", &[]), ("option", &[]), ("list", &[]), ("procd_add_jail_mount", &[]),
];

/// `gawk -i inplace`
const INPLACE: &[&str] = &["-i*", "--include*", "inplace"];
/// By these `find` does something itself, or has something done.
const FINDS: &[&str] = &["-delete", "-exec*", "-ok*", "-fprint*", "-fls"];

/// Shells: what they are told with `-c` is read as commands.
const SHELLS: &[&str] = &[
    "sh", "ash", "bash", "dash", "ksh", "mksh", "zsh", "busybox", "su", "runuser",
];

fn is_listed(word: &[u8], list: &[&str]) -> bool {
    list.iter().any(|known| match known.strip_suffix('*') {
        Some(begin) => word.starts_with(begin.as_bytes()),
        None => word == known.as_bytes(),
    })
}

pub(super) fn is_a_shell(program: &[u8]) -> bool {
    SHELLS.iter().any(|shell| shell.as_bytes() == program)
}

/// Without what says nothing: `/etc//passwd`, `/etc/./passwd`, `/etc/`.
pub(super) fn plain(path: &[u8]) -> Vec<u8> {
    let (mut parts, mut inside, mut now): (Vec<Vec<u8>>, bool, Vec<u8>) = Default::default();
    for byte in path.iter().chain(b"/") {
        inside ^= *byte == MARK;
        if *byte != b'/' || inside {
            now.push(*byte);
            continue;
        }
        match std::mem::take(&mut now) {
            part if part.is_empty() || part == b"." => {}
            part if part == b".." => _ = parts.pop(),
            part => parts.push(part),
        }
    }
    [b"/", &parts.join(&b'/')[..]].concat()
}

/// A word as a path of this system. What does not begin at the root is below
/// the directory the script went to. Behind something that is not known it stays
/// as it is: `${ROOT}/etc` is `/etc` only where that has nothing in it.
pub(super) fn path_of(word: &[u8], went: Option<&[u8]>) -> Option<Vec<u8>> {
    if let Some((mark, rest)) = behind_a_mark(word) {
        // `$dir/$x` can be anywhere, and says nothing of this place.
        let whole = [&[MARK], mark, &[MARK], &plain(rest)[..]].concat();
        return is_known(rest).then_some(whole);
    }
    let mut own = word;
    while let Some(rest) = own.strip_prefix(b"./") {
        own = rest;
    }
    match word.first()? {
        b'/' => Some(plain(word)),
        b'-' => None,
        // `$file`: whether it begins at the root is open.
        &MARK if word.contains(&b'/') => None,
        // `./$file`: a script begins there whatever it is about.
        _ if own.starts_with(&[MARK]) && went == Some(b"/") => None,
        _ => Some(plain(&[went?, b"/", word].concat())),
    }
}

/// `$ROOT` and `/etc` in `$ROOT/etc`.
fn behind_a_mark(word: &[u8]) -> Option<(&[u8], &[u8])> {
    let rest = word.strip_prefix(&[MARK])?;
    let end = rest.iter().position(|b| *b == MARK)?;
    let (mark, rest) = (&rest[..end], &rest[end + 1..]);
    rest.starts_with(b"/").then_some((mark, rest))
}

/// The path of this system that one can be whose beginning is not known. A
/// directory that was only made for this is another place.
pub(super) fn can_be_here(path: &[u8]) -> Option<&[u8]> {
    let (mark, rest) = behind_a_mark(path)?;
    (!is_new(mark)).then_some(rest)
}

/// A directory whose name only the running system knows, and which is none of the
/// system's all the same: `$(mktemp -d)/x`, or one of a name that is put
/// together, `$dir/build.$$`.
pub(super) fn is_of_its_own(path: &[u8]) -> bool {
    let (mut inside, mut has_letters, mut is_put_together) = (false, false, false);
    for byte in path {
        match byte {
            &MARK => {
                inside = !inside;
                is_put_together = true;
            }
            b'/' if !inside => (has_letters, is_put_together) = (false, false),
            _ if !inside => has_letters = true,
            _ => {}
        }
    }
    (has_letters && is_put_together) || (path.starts_with(&[MARK]) && is_new(path))
}

/// Whether what is not known in this is a directory that was only made then.
/// `$(mktemp -d)/x`
pub(super) fn is_new(path: &[u8]) -> bool {
    let mark = path.strip_prefix(&[MARK]).unwrap_or(path);
    let mark = mark.split(|b| *b == MARK).next().unwrap_or_default();
    mark.windows(6).any(|part| part == b"mktemp")
}

/// What a path is, or all that it can be.
pub(super) fn named(path: &[u8]) -> Option<Named> {
    if path.starts_with(&[MARK]) {
        // What a command puts out is mostly something, and `x/etc` is a common
        // name: only one of the files themselves is told by it.
        let is_output = path[1..].starts_with(b"$(") || path[1..].starts_with(b"`");
        let found = named(can_be_here(path)?);
        return found.filter(|found| !is_output || *found != Named::All);
    }
    let is_one = |part: &[u8]| {
        let mut all = FILES.iter();
        let fits = |known: &&&str| match has_pattern(part) {
            true => fits(part, known.as_bytes()),
            false => part == known.as_bytes(),
        };
        all.find(fits).map(|known| Named::File(known))
    };
    // A part of which nothing is known: `/$d`, `/etc/$f`.
    let is_any = |part: &[u8]| {
        part.starts_with(&[MARK])
            && part.ends_with(&[MARK])
            && part.iter().filter(|b| **b == MARK).count() == 2
    };
    let rest = path.strip_prefix(b"/")?;
    // What stands between marks is no part of the path: `/$(cat /run/x)`.
    let mut inside = false;
    let end = rest.iter().position(|b| {
        inside ^= *b == MARK;
        *b == b'/' && !inside
    });
    let (first, more) = match end {
        Some(at) => (&rest[..at], Some(&rest[at + 1..])),
        None => (rest, None),
    };
    if first != b"etc" && !is_any(first) {
        return None;
    }
    match more {
        None => Some(Named::All),
        Some(more) if more == b"*" || is_any(more) => (first == b"etc").then_some(Named::All),
        Some(more) => is_one(more),
    }
}

/// The path of one of the files in the middle of a text: in a program of its
/// own that a command is told, `python3 -c 'open("/etc/passwd", "a")'`.
fn in_a_text(word: &[u8]) -> Option<Named> {
    let is_of_a_name = |b: &u8| b.is_ascii_alphanumeric() || b"-_.".contains(b);
    let has = |known: &&&str| {
        let path = [b"/etc/", known.as_bytes()].concat();
        // What stands in the place of a command was looked at by itself.
        let parts: Vec<&[u8]> = word.split(|b| *b == MARK).collect();
        parts.iter().enumerate().step_by(2).any(|(index, part)| {
            let mut all = part.windows(path.len()).enumerate();
            all.any(|(at, one)| {
                let begins = match at.checked_sub(1).map(|before| &part[before]) {
                    Some(before) => !is_of_a_name(before) && *before != b'/',
                    // Behind `$x` it can be here.
                    None => index == 0 || !is_new(parts[index - 1]),
                };
                let next = part.get(at + path.len());
                one == path && begins && !next.is_some_and(is_of_a_name)
            })
        })
    };
    FILES.iter().find(has).map(|known| Named::File(known))
}

/// Whether an option is one that says where something is put.
fn is_of_a_place(option: &[u8]) -> bool {
    let has = |part: &str| option.windows(part.len()).any(|own| own == part.as_bytes());
    match option.strip_prefix(b"--") {
        Some(_) => ["dir", "root", "dest", "prefix", "target", "output"]
            .into_iter()
            .any(has),
        None => [&b"-C"[..], b"-d", b"-D", b"-R"].contains(&option),
    }
}

/// What the words behind a program name. `went` is where the script went to.
pub(super) fn by_words(words: &[Vec<u8>], went: Option<&[u8]>) -> Vec<Named> {
    let mut found = Vec::new();
    for (index, word) in words.iter().enumerate() {
        // `--dest=x` has its value already.
        let before = index.checked_sub(1).map_or(&b""[..], |at| &words[at]);
        let before = if before.contains(&b'=') { b"" } else { before };
        let sign = word.iter().position(|b| *b == b'=');
        let (key, value) = sign.map_or((&b""[..], None), |at| (&word[..at], Some(&word[at + 1..])));
        // `-o/etc/passwd`
        let is_joined = word.starts_with(b"-") && word.get(2) == Some(&b'/');
        let joined = is_joined.then(|| word.split_at(2));
        for (option, value) in [
            (before, Some(&word[..])),
            // `--file=/etc/passwd`, `of=/etc/passwd`
            (key, value),
            joined.map_or((&b""[..], None), |(key, value)| (key, Some(value))),
        ] {
            let Some(value) = value.filter(|value| !value.is_empty()) else {
                continue;
            };
            // The root is the place of many a command; behind such an option it
            // is where something is put: `-C /`.
            let is_root = [&b"/"[..], b"/."].contains(&value) && is_of_a_place(option);
            let path = path_of(value, went);
            found.extend(is_root.then_some(Named::All));
            found.extend(path.and_then(|path| named(&path)));
        }
        found.extend(in_a_text(word));
    }
    found.sort();
    found.dedup();
    found
}

/// Whether a command cannot change a file that it names: it stands in the
/// table, and is not told to.
pub(super) fn is_harmless(program: &[u8], words: &[Vec<u8>]) -> bool {
    if is_a_shell(program) {
        // Without a text it is told to read a script, which may do anything.
        return words
            .iter()
            .any(|word| word == b"-c" || (word.starts_with(b"-") && word.ends_with(b"c")));
    }
    if shell::is_only_of_the_shell(program) {
        return true;
    }
    let Some((_, writes)) = HARMLESS
        .iter()
        .find(|(known, _)| known.as_bytes() == program)
    else {
        return false;
    };
    if program == b"find" {
        return !finds(words);
    }
    if program == b"dd" {
        // `if=` is only read.
        let out: Vec<Vec<u8>> = words
            .iter()
            .filter(|word| word.starts_with(b"of="))
            .cloned()
            .collect();
        return by_words(&out, None).is_empty();
    }
    if program == b"perl" && words.iter().any(|word| in_place(word)) {
        return false;
    }
    // A program for awk can write to any file it names.
    let tells = (program.ends_with(b"awk") || program == b"perl")
        && words
            .iter()
            .any(|word| in_a_text(word).is_some() && !word.starts_with(b"/"));
    !tells && !words.iter().any(|word| is_listed(word, writes))
}

/// `perl -pi.old -e x`: the letters that can stand before this one.
fn in_place(word: &[u8]) -> bool {
    let letters = word.strip_prefix(b"-").unwrap_or_default();
    let mut rest = letters.iter().skip_while(|b| b"pnlwas0".contains(b));
    rest.next() == Some(&b'i')
}

/// Whether `find` does something to files that can be among these.
fn finds(words: &[Vec<u8>]) -> bool {
    // `-name '*.old'` leaves them out, but for `! -name`.
    let mut names = words.windows(2).enumerate().filter(|(at, two)| {
        let before = at.checked_sub(1).map(|at| &words[at][..]);
        [&b"-name"[..], b"-iname"].contains(&&two[0][..]) && !matches!(before, Some(b"!" | b"-not"))
    });
    let any = |two: &[Vec<u8>]| {
        !is_known(&two[1]) || FILES.iter().any(|file| fits(&two[1], file.as_bytes()))
    };
    let (mut has_names, mut is_one) = (false, false);
    for (_, two) in names.by_ref() {
        has_names = true;
        is_one |= any(two);
    }
    if has_names && !is_one {
        return false;
    }
    let mut rest = words;
    while let Some(at) = rest.iter().position(|word| is_listed(word, FINDS)) {
        let does = &rest[at + 1..];
        let end = does
            .iter()
            .position(|word| word == b";" || word == b"+")
            .unwrap_or(does.len());
        let inner = &does[..end];
        let own = own_word(inner, |_| false);
        if !own.is_some_and(|own| is_harmless(name(&inner[own]), &inner[own + 1..])) {
            return true;
        }
        rest = &does[end..];
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(line: &str) -> Vec<Vec<u8>> {
        // `~` stands for a mark.
        let each = line.split(' ').map(|word| word.replace('~', "\0"));
        each.map(String::into_bytes).collect()
    }

    #[test]
    fn a_command_that_names_the_files_is_told_from_others() {
        for (line, went, wanted) in [
            ("-O /etc/shadow", None, vec![Named::File("shadow")]),
            (
                "--output=/etc//passwd -s",
                None,
                vec![Named::File("passwd")],
            ),
            ("-d /etc x", None, vec![Named::All]),
            ("-d / x", None, vec![Named::All]),
            ("-C/ x", None, vec![Named::All]),
            ("--directory=/ x", None, vec![Named::All]),
            ("x /", None, vec![]),
            ("/data/~$d~ /~$d~", None, vec![Named::All]),
            ("/data/~$d~/x", None, vec![]),
            ("/etc/~$f~", None, vec![Named::All]),
            ("/~$d~/group", None, vec![Named::File("group")]),
            ("~$ROOT~/etc/passwd", None, vec![Named::File("passwd")]),
            ("~$HOME~/~$x~ ~$1~/", None, vec![]),
            ("~$(cat</x)~/etc/passwd", None, vec![Named::File("passwd")]),
            ("~$(cat</x)~/etc ~$ROOT~/srv", None, vec![]),
            ("~$ROOT~/etc/", None, vec![Named::All]),
            ("~$(mktemp</x)~/etc/ ~$(mktemp</x)~/~$f~", None, vec![]),
            ("--dest=org.x / y", None, vec![]),
            ("--root=/ y", None, vec![Named::All]),
            ("-v / y", None, vec![]),
            ("-W ~$(cut</etc/passwd)~", None, vec![]),
            ("~$file~", None, vec![]),
            ("passwd", None, vec![]),
            ("passwd", Some("/etc"), vec![Named::File("passwd")]),
            ("../etc/passwd", Some("/srv"), vec![Named::File("passwd")]),
            ("etc", Some("/"), vec![Named::All]),
            ("~$f~", Some("/etc"), vec![Named::All]),
            ("~$f~ /~$f~", Some("/"), vec![Named::All]),
            ("~$f~ x", Some("/"), vec![]),
            ("--verify ./~$f~ ././~$f~", Some("/"), vec![]),
            ("--verify ./~$f~", Some("/etc"), vec![Named::All]),
            ("./etc/~$f~", Some("/"), vec![Named::All]),
            ("/etc/pass*", None, vec![Named::File("passwd")]),
            ("/etc/*", None, vec![Named::All]),
            (
                "/etc/passwd.d /etc/default/passwd /etc/passwdqc.conf",
                None,
                vec![],
            ),
            ("open('/etc/passwd','a')", None, vec![Named::File("passwd")]),
            ("open('/mnt/etc/passwd','a')", None, vec![]),
            (
                "open('~$X~/etc/passwd','a')",
                None,
                vec![Named::File("passwd")],
            ),
            ("open('~$(mktemp)~/etc/passwd','a')", None, vec![]),
            ("/etc/subuid", None, vec![Named::File("subuid")]),
        ] {
            let found = by_words(&words(line), went.map(str::as_bytes));
            assert_eq!(found, wanted, "{line}");
        }
    }

    #[test]
    fn what_is_harmless_is_so_only_without_some_words() {
        for (line, wanted) in [
            ("grep -q root /etc/passwd", true),
            ("sort /etc/passwd", true),
            ("sort -o /etc/passwd /etc/passwd", false),
            ("awk -F: {print} /etc/passwd", true),
            ("awk {print>\"/etc/passwd\"} /x", false),
            ("gawk -i inplace x /etc/passwd", false),
            ("sh -c x", true),
            ("sh -ec x", true),
            ("sh /opt/x /etc", false),
            ("python3 -c x", false),
            ("find /etc -name shadow", true),
            ("find /etc -name shadow -exec sed -i x {} ;", false),
            ("find /etc -name shadow -exec grep x {} ;", true),
            ("find /etc -name *.old -delete", true),
            ("find /etc -type f -delete", false),
            ("find /etc ! -name *.old -delete", false),
            ("find /etc -name *.old -o -name sh* -exec rm {} +", false),
            ("find /etc -name ~$x~ -delete", false),
        ] {
            let all = words(line);
            assert_eq!(is_harmless(&all[0], &all[1..]), wanted, "{line}");
        }
    }
}
