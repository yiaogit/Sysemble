//! The questions, word for word. They read and write nothing, they are the
//! same in every verdict, and nothing of a check file goes into them.
//!
//! A query's output can be longer than one command may answer, so there are
//! two kinds of command: the survey says which package managers keep a
//! database here and the SHA-256 of what each lists; a page is one piece of
//! such a list. The pieces count only when together they have the digest.

use std::collections::BTreeMap;

use super::parse::{self, Found};

/// One page of a list, in bytes: with what a login shell may print around
/// it, well inside the 64 KiB one command may answer.
pub const PAGE_BYTES: usize = 48_000;
/// About three megabytes: some fifty thousand packages.
pub const PAGES_MAX: usize = 64;
const OS_RELEASE_MAX: usize = 16_384;

const MARK: &str = "sysemble-inventory-begin";
const EXIT: &str = "sysemble-inventory-exit";
const NO_DIGEST: &str = "sysemble-inventory-no-sha256sum";

/// Where the system to ask is, for a test that has a small one in a
/// directory. In a target: the root, and the directories of the system's
/// own programs before whatever the login has.
pub struct Place {
    pub root: String,
    pub path: String,
}

impl Default for Place {
    fn default() -> Self {
        Place {
            root: String::new(),
            path: "/usr/sbin:/usr/bin:/sbin:/bin".to_string(),
        }
    }
}

pub struct Manager {
    pub name: &'static str,
    /// The program that reads the database.
    pub tool: &'static str,
    /// The question as a person would type it, for the record.
    pub query: &'static str,
    /// Shell: succeeds when there is a database. `@` is the root.
    database: &'static str,
    /// Shell: the question. No single quotes: the whole is put in them.
    ask: &'static str,
    pub parse: fn(&[u8]) -> Result<Found, String>,
}

pub static MANAGERS: &[Manager] = &[
    Manager {
        name: "dpkg",
        tool: "dpkg-query",
        query: r"dpkg-query -W -f '${Package}\t${Version}\t${Architecture}\t${Status}\n'",
        database: "[ -s @/var/lib/dpkg/status ]",
        ask: r#"dpkg-query -W -f "\${Package}\t\${Version}\t\${Architecture}\t\${Status}\n""#,
        parse: parse::dpkg,
    },
    Manager {
        name: "rpm",
        tool: "rpm",
        query: r"rpm -qa --qf '%{NAME}\t%{EPOCH}\t%{VERSION}-%{RELEASE}\t%{ARCH}\n'",
        // The database has moved, and has had three formats.
        database: r#"( for d in "$(rpm --eval "%{_dbpath}" 2>/dev/null)" @/usr/lib/sysimage/rpm @/var/lib/rpm; do for f in rpmdb.sqlite Packages.db Packages; do if [ -n "$d" ] && [ -s "$d/$f" ]; then exit 0; fi; done; done; exit 1 )"#,
        ask: r#"rpm -qa --qf "%{NAME}\t%{EPOCH}\t%{VERSION}-%{RELEASE}\t%{ARCH}\n""#,
        parse: parse::rpm,
    },
    Manager {
        name: "pacman",
        tool: "pacman",
        query: "pacman -Q",
        database: "[ -s @/var/lib/pacman/local/ALPM_DB_VERSION ]",
        ask: "pacman -Q",
        parse: parse::pacman,
    },
    // `apk info -v` leaves the architecture out; the database it reads is
    // plain text and has it.
    Manager {
        name: "apk",
        tool: "sed",
        query: "sed -n -e '/^[PVA]:/p' -e '/^$/p' /lib/apk/db/installed",
        database: "{ [ -s @/lib/apk/db/installed ] || [ -s @/usr/lib/apk/db/installed ]; }",
        ask: r#"{ f=@/lib/apk/db/installed; [ -s "$f" ] || f=@/usr/lib/apk/db/installed; sed -n -e "/^[PVA]:/p" -e "/^\$/p" "$f"; }"#,
        parse: parse::apk,
    },
];

fn in_shell(place: &Place, script: &str) -> String {
    let script = format!(
        "PATH={}:$PATH; LC_ALL=C; export PATH LC_ALL; echo {MARK}; {}",
        place.path,
        script.replace('@', &place.root)
    );
    debug_assert!(!script.contains(['\'', '\n']));
    format!("/bin/sh -c '{script}'")
}

/// What a manager lists, and how the program ended, as one stream: an end
/// that was cut off is noticed.
fn listing(manager: &Manager) -> String {
    format!("{{ {}; echo \"{EXIT} $?\"; }} 2>/dev/null", manager.ask)
}

/// Which package managers are here and what each lists, by its digest; and
/// os-release.
pub fn survey(place: &Place) -> String {
    let mut script =
        format!("command -v sha256sum >/dev/null 2>&1 || {{ echo {NO_DIGEST}; exit 1; }}; ");
    for manager in MANAGERS {
        script.push_str(&format!(
            "if {}; then if command -v {} >/dev/null 2>&1; then printf \"source {} there \"; {} | sha256sum; else echo \"source {} no-tool\"; fi; else echo \"source {} absent\"; fi; ",
            manager.database,
            manager.tool,
            manager.name,
            listing(manager),
            manager.name,
            manager.name
        ));
    }
    script.push_str(&format!(
        "for f in @/etc/os-release @/usr/lib/os-release; do if [ -r \"$f\" ]; then echo \"os-release there\"; head -c {OS_RELEASE_MAX} \"$f\"; exit 0; fi; done; echo \"os-release absent\""
    ));
    in_shell(place, &script)
}

/// Page `page`, from 0, of what `manager` lists.
pub fn page(place: &Place, manager: &Manager, page: usize) -> String {
    in_shell(
        place,
        &format!(
            "{} | tail -c +{} 2>/dev/null | head -c {PAGE_BYTES}",
            listing(manager),
            page * PAGE_BYTES + 1
        ),
    )
}

/// What a query printed. A login shell may print something first.
pub fn after_the_mark(stdout: &[u8]) -> Result<&[u8], String> {
    let mark = format!("{MARK}\n").into_bytes();
    stdout
        .windows(mark.len())
        .position(|part| part == mark)
        .map(|at| &stdout[at + mark.len()..])
        .ok_or_else(|| "the query did not run in this system".to_string())
}

/// A manager's list without the line that says how the program ended.
pub fn before_the_exit(output: &[u8]) -> Result<(&[u8], i32), String> {
    let cut_off = || "a list did not come to its end".to_string();
    let body = output.strip_suffix(b"\n").ok_or_else(cut_off)?;
    let start = body
        .iter()
        .rposition(|byte| *byte == b'\n')
        .map_or(0, |at| at + 1);
    let code = std::str::from_utf8(&body[start..])
        .ok()
        .and_then(|line| line.strip_prefix(EXIT))
        .and_then(|code| code.trim().parse().ok())
        .ok_or_else(cut_off)?;
    Ok((&output[..start], code))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Presence {
    /// It lists something with this digest.
    There(String),
    /// Its database is there, and the program to read it is not.
    NoTool,
    Absent,
}

#[derive(Debug)]
pub struct Survey {
    pub presence: BTreeMap<String, Presence>,
    pub os_release: Option<Vec<u8>>,
}

pub fn read_survey(text: &[u8]) -> Result<Survey, String> {
    let odd = || "the survey of the system's package managers cannot be read".to_string();
    let mut presence = BTreeMap::new();
    let mut rest = text;
    loop {
        let end = rest
            .iter()
            .position(|byte| *byte == b'\n')
            .ok_or_else(odd)?;
        let line = std::str::from_utf8(&rest[..end]).map_err(|_| odd())?;
        rest = &rest[end + 1..];
        let words: Vec<&str> = line.split_whitespace().collect();
        match words[..] {
            [NO_DIGEST] => return Err(
                "this system has no sha256sum, so what is read of it cannot be shown to be whole"
                    .to_string(),
            ),
            // The digest, and the `-` that stands for the input.
            ["source", name, "there", digest, "-"]
                if digest.len() == 64 && digest.bytes().all(|b| b.is_ascii_hexdigit()) =>
            {
                presence.insert(name.to_string(), Presence::There(digest.to_string()));
            }
            ["source", name, "no-tool"] => {
                presence.insert(name.to_string(), Presence::NoTool);
            }
            ["source", name, "absent"] => {
                presence.insert(name.to_string(), Presence::Absent);
            }
            ["os-release", there] => {
                if MANAGERS
                    .iter()
                    .any(|manager| !presence.contains_key(manager.name))
                {
                    return Err(odd());
                }
                return Ok(Survey {
                    presence,
                    os_release: (there == "there").then(|| rest.to_vec()),
                });
            }
            _ => return Err(odd()),
        }
    }
}
