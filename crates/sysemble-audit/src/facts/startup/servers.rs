//! Servers that start a program of somebody's own when there is a login, a
//! mail or a message: how each one's settings say so.

use super::hooks::{plain_lines, without_line_ends};
use super::shell::Variables;
use super::systemd::words;
use super::{How, Reader};
use crate::tree::name;

/// `auth optional pam_exec.so quiet type=auth /usr/bin/x`: `pam_exec(8)`. The
/// `pam_motd.so` of Debian runs scripts for what it says, unless it is told
/// `noupdate`.
pub(super) fn logins(reader: &mut Reader<'_>, how: How) {
    let about_itself = |word: &Vec<u8>| {
        let plain = [
            &b"debug"[..],
            b"expose_authtok",
            b"stdout",
            b"quiet",
            b"quiet_log",
            b"seteuid",
        ];
        plain.contains(&&word[..]) || word.starts_with(b"type=") || word.starts_with(b"log=")
    };
    let mut greets = false;
    for (path, bytes) in reader.texts(&["/etc/pam.d/*", "/usr/lib/pam.d/*", "/etc/pam.conf"]) {
        for (index, line) in plain_lines(&without_line_ends(&bytes)).enumerate() {
            let all = words(line);
            greets |= all.iter().any(|word| name(word) == b"pam_motd.so")
                && !all.iter().any(|word| word == b"noupdate");
            let all = all.into_iter();
            let behind = all.skip_while(|word| name(word) != b"pam_exec.so").skip(1);
            let command: Vec<Vec<u8>> = behind.skip_while(about_itself).collect();
            if !command.is_empty() {
                reader.words(&path, command, index, how);
            }
        }
    }
    if greets {
        reader.run_all(&["/etc/update-motd.d/*"], how);
    }
}

pub(super) const ALIASES: &[&str] = &[
    "/etc/aliases",
    "/etc/mail/aliases",
    "/etc/postfix/aliases",
    "/etc/smtpd/aliases",
];

/// `x: root, "|/usr/bin/y -z"`: `aliases(5)`. The server gives such a program
/// the rights of somebody else.
pub(super) fn mails(reader: &mut Reader<'_>, how: How) {
    let how = How {
        as_root: false,
        ..how
    };
    for (path, bytes) in reader.texts(ALIASES) {
        for line in plain_lines(&bytes) {
            let head = line.iter().position(|b| *b == b':');
            let head = head.filter(|at| !line[..*at].contains(&b'|'));
            let line = &line[head.map_or(0, |at| at + 1)..];
            for (index, part) in line.split(|b| *b == b'"').enumerate() {
                // Only in quotes a comma is one of the command.
                let ends = |b: &u8| *b == b',' && index % 2 == 0;
                for one in part.split(ends).map(<[u8]>::trim_ascii) {
                    if let Some(command) = one.strip_prefix(b"|") {
                        reader.line(&path, command, how, &mut Variables::at_the_root(), 0);
                    }
                }
            }
        }
    }
}

pub(super) const LOGS: &[&str] = &[
    "/etc/rsyslog.conf",
    "/etc/rsyslog.d/*.conf",
    "/etc/syslog-ng/syslog-ng.conf",
    "/etc/syslog-ng/conf.d/*.conf",
];

/// `action(type="omprog" binary="/usr/bin/x -y")` and `*.* ^/usr/bin/x;form` of
/// rsyslog, `destination d { program("/usr/bin/x"); };` of syslog-ng.
pub(super) fn logs(reader: &mut Reader<'_>, how: How) {
    for (path, bytes) in reader.texts(LOGS) {
        for line in plain_lines(&bytes) {
            let mut commands: Vec<&[u8]> = Vec::new();
            let parts: Vec<&[u8]> = line.split(|b| *b == b'"').collect();
            for [key, value] in parts.as_chunks::<2>().0 {
                let key = key.trim_ascii_end();
                let key = key.strip_suffix(b"=").or(key.strip_suffix(b"("));
                let key = key.unwrap_or_default().trim_ascii_end();
                // Without a path it is a pattern for the name of whoever writes.
                let starts = key.ends_with(b"program") && value.contains(&b'/');
                if starts || key.ends_with(b"binary") {
                    commands.push(value);
                }
            }
            let last = line.split(u8::is_ascii_whitespace).next_back();
            if let Some(program) = last.and_then(|last| last.strip_prefix(b"^")) {
                commands.extend(program.split(|b| *b == b';').next());
            }
            for command in commands {
                reader.line(&path, command, how, &mut Variables::at_the_root(), 0);
            }
        }
    }
}
