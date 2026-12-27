//! What is started later by something that starts at boot: at a time by cron,
//! anacron and at, when a file changes by incron, for a connection by inetd and
//! xinetd.

use std::sync::Arc;

use super::hooks::plain_lines;
use super::shell::{Command, Variables, Words};
use super::starts::is_many_in_one;
use super::systemd::words;
use super::{Happens, How, Reader};
use crate::tree::name;

/// Programs that wait for a connection and start another one for it.
pub(super) const INETD: &[&str] = &[
    "inetd",
    "xinetd",
    "openbsd-inetd",
    "inetutils-inetd",
    "rlinetd",
];

/// `PATH=/usr/bin`, also with spaces around the sign and quotes around the
/// value.
fn setting(line: &[u8]) -> Option<(Vec<u8>, Vec<u8>)> {
    let sign = line.iter().position(|b| *b == b'=')?;
    let (key, value) = (line[..sign].trim_ascii(), line[sign + 1..].trim_ascii());
    let plain = |b: &u8| b.is_ascii_alphanumeric() || *b == b'_';
    let named = !key.is_empty() && !key[0].is_ascii_digit() && key.iter().all(plain);
    named.then(|| (key.to_vec(), words(value).join(&b' ')))
}

impl Reader<'_> {
    pub(super) fn cron(&mut self, how: How) {
        for (pattern, with_user) in [
            ("/etc/crontab", true),
            ("/etc/cron.d/*", true),
            // Debian keeps those of accounts in a directory below the one
            // others keep them in.
            ("/var/spool/cron/crontabs/*", false),
            ("/var/spool/cron/*", false),
            ("/var/cron/tabs/*", false),
            ("/etc/crontabs/*", false),
        ] {
            for (path, bytes) in self.texts(&[pattern]) {
                let mut known = Variables::new();
                for line in plain_lines(&bytes) {
                    if let Some((key, value)) = setting(line) {
                        self.put_in_front(&path, &key, &value, "its jobs", None);
                        known.insert(key, value);
                    } else if let Some((command, root)) = at_a_time(line, with_user) {
                        let how = How {
                            as_root: root && (with_user || path.ends_with(b"/root")),
                            when: match line.starts_with(b"@reboot") {
                                true => Happens::default(),
                                false => how.when,
                            },
                            ..how
                        };
                        // Each job has a shell of its own, in the home of
                        // whose job it is.
                        let home = known.get(b"HOME").cloned();
                        let home = home.unwrap_or(b"/root".to_vec());
                        let home = how.as_root.then_some(home);
                        let mut known = known.clone().given(Words::none(), home);
                        self.line(&path, command, how, &mut known, 0);
                    }
                }
            }
        }
        for often in ["hourly", "daily", "weekly", "monthly", "yearly"] {
            self.run_all(&[&format!("/etc/cron.{often}/*")], how);
        }
        self.run_all(&["/etc/periodic/*/*"], how);
    }

    /// `7 10 cron.weekly run-parts /etc/cron.weekly`
    pub(super) fn anacron(&mut self, how: How) {
        for (path, bytes) in self.texts(&["/etc/anacrontab"]) {
            let mut known = Variables::new();
            for line in plain_lines(&bytes) {
                if let Some((key, value)) = setting(line) {
                    known.insert(key, value);
                    continue;
                }
                let mut rest = line;
                for _ in 0..3 {
                    let end = rest.iter().position(u8::is_ascii_whitespace);
                    rest = rest[end.unwrap_or(rest.len())..].trim_ascii_start();
                }
                let known = known.clone();
                let mut known = known.given(Words::none(), Some(b"/".to_vec()));
                self.line(&path, rest, how, &mut known, 0);
            }
        }
    }

    /// A job is a script; whose it is stands in its first lines.
    pub(super) fn at_jobs(&mut self, how: How) {
        let places = [
            "/var/spool/cron/atjobs/*",
            "/var/spool/at/*",
            "/var/spool/atjobs/*",
        ];
        for (path, bytes) in self.texts(&places) {
            let mut head = bytes.split(|b| *b == b'\n').take(4);
            let theirs = head.any(|line| {
                line.starts_with(b"# atrun ") && !line.windows(6).any(|part| part == b"uid=0 ")
            });
            let how = How {
                as_root: !theirs,
                ..how
            };
            self.line(&path, &bytes, how, &mut Variables::new(), 0);
        }
    }

    /// `/etc IN_MODIFY /usr/bin/x $@/$#`
    pub(super) fn incron(&mut self, how: How) {
        for (path, bytes) in self.texts(&["/etc/incron.d/*", "/var/spool/incron/*"]) {
            let how = How {
                as_root: path.starts_with(b"/etc/") || path.ends_with(b"/root"),
                ..how
            };
            for (index, line) in plain_lines(&bytes).enumerate() {
                let mut all = words(line);
                all.drain(..all.len().min(2));
                self.words(&path, all, index, how);
            }
        }
    }

    pub(super) fn inetd(&mut self, how: How) {
        self.lines_of_inetd(how);
        self.xinetd(how);
    }

    /// `telnet stream tcp nowait root /usr/sbin/telnetd telnetd -l /bin/sh`
    fn lines_of_inetd(&mut self, how: How) {
        for (path, bytes) in self.texts(&["/etc/inetd.conf", "/etc/inetd.d/*"]) {
            for (index, line) in bytes.split(|b| *b == b'\n').enumerate() {
                let words: Vec<Vec<u8>> = line
                    .split(|b| b.is_ascii_whitespace())
                    .filter(|word| !word.is_empty())
                    .map(<[u8]>::to_vec)
                    .collect();
                // `#<off># telnet …` is switched off by Debian's tools.
                if words.len() < 6 || words[0].starts_with(b"#") {
                    continue;
                }
                let mut command = vec![words[5].clone()];
                // What it is told that it is called says nothing new, but to
                // those that start another one or are many in one.
                let server = name(&words[5]);
                let several = server == b"tcpd" || is_many_in_one(server);
                command.extend(words.iter().skip(if several { 6 } else { 7 }).cloned());
                self.for_a_connection(&path, command, index, &words[4], how);
            }
        }
    }

    fn for_a_connection(
        &mut self,
        by: &[u8],
        words: Vec<Vec<u8>>,
        index: usize,
        user: &[u8],
        how: How,
    ) {
        let command = Command {
            words,
            pipe: index,
            went: Some(b"/".to_vec()),
            ..Command::default()
        };
        let how = How {
            as_root: user == b"root" || user.starts_with(b"root.") || user.starts_with(b"root:"),
            ..how
        };
        let command = Arc::new(command);
        self.command(by, &command, how, &mut Variables::at_the_root(), 0);
    }

    /// `service telnet { server = /usr/sbin/in.telnetd  disable = no }`
    fn xinetd(&mut self, how: How) {
        for (path, bytes) in self.texts(&["/etc/xinetd.conf", "/etc/xinetd.d/*"]) {
            let (mut server, mut arguments, mut user, mut off) =
                (None, Vec::new(), Vec::new(), false);
            for (index, line) in bytes
                .split(|b| *b == b'\n')
                .map(<[u8]>::trim_ascii)
                .enumerate()
            {
                if line.starts_with(b"}") {
                    if let Some(server) = server.take().filter(|_| !off) {
                        let mut words = vec![server];
                        words.append(&mut arguments);
                        self.for_a_connection(&path, words, index, &user, how);
                    }
                    (arguments, user, off) = (Vec::new(), Vec::new(), false);
                    continue;
                }
                let Some(sign) = line.iter().position(|b| *b == b'=') else {
                    continue;
                };
                let key = line[..sign].trim_ascii();
                let key = key.strip_suffix(b"+").unwrap_or(key).trim_ascii();
                let value = line[sign + 1..].trim_ascii();
                match key {
                    b"server" => server = Some(value.to_vec()),
                    b"server_args" => arguments = words(value),
                    b"user" => user = value.to_vec(),
                    b"disable" => off = value == b"yes",
                    _ => {}
                }
            }
        }
    }
}

/// The command of a line of cron's, and whether root runs it.
fn at_a_time(line: &[u8], with_user: bool) -> Option<(&[u8], bool)> {
    let mut rest = line;
    let mut word = || {
        let end = rest.iter().position(u8::is_ascii_whitespace)?;
        let (word, after) = rest.split_at(end);
        rest = after.trim_ascii_start();
        Some(word)
    };
    if !word()?.starts_with(b"@") {
        for _ in 0..4 {
            word()?;
        }
    }
    let root = !with_user || word()? == b"root";
    // What comes behind a `%` is given to the command to read.
    let end = rest.iter().position(|b| *b == b'%').unwrap_or(rest.len());
    Some((&rest[..end], root))
}
