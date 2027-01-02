//! The commands in a shell script, without running it.
//!
//! [`syntax`] says what belongs to what, and [`run`] goes through it as a shell
//! would: what a script would really do cannot always be known by reading, and
//! then every branch counts and says so. What only the running system knows
//! stands between marks.

mod bodies;
mod conditions;
mod line;
mod options;
mod run;
mod sums;
mod syntax;
mod twice;
mod variables;

use std::sync::Arc;

pub(crate) use self::line::{FIPS, LINE};
use self::run::Runner;
pub(crate) use self::run::{is_of_the_shell, is_only_of_the_shell, only_sets, DIALOGS};
pub(crate) use self::run::{Disk, File, Files};
pub(crate) use self::twice::first_and_last;
pub(crate) use self::variables::{Tables, Variables, Words, UNKNOWN};
use crate::facts::start_names::plain;

/// What stands around a command, for whoever asks where the text goes that it
/// puts out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Joint {
    /// `|`: what comes next reads what came out last.
    Pipe,
    /// A list begins or ends: in brackets, in a loop, in a branch.
    List,
    /// The same of commands whose text is a word of another one: `$(x)`.
    Word,
    /// What came out last was a list, and here are the files that it goes to:
    /// `{ x; } > y`, `done >> y`.
    Into,
}

/// How a command writes to a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct Goes {
    pub at: At,
    /// What it puts out goes there, and not only what it has to say about how
    /// it went: `2> x`.
    pub is_out: bool,
}

/// Where in a file it writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum At {
    /// `>`: the file is made empty first.
    New,
    /// `>>`: at its end.
    Behind,
    /// `1<>`: from its beginning on, and what is longer than that stays.
    Over,
}

impl At {
    /// What is in the file once this text is put there.
    pub fn put(self, before: &[u8], text: &[u8]) -> Vec<u8> {
        match self {
            At::New => text.to_vec(),
            At::Behind => [before, text].concat(),
            At::Over => [text, before.get(text.len()..).unwrap_or_default()].concat(),
        }
    }
}

/// One command: its words, and the files it writes to.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub(crate) struct Command {
    pub words: Vec<Vec<u8>>,
    /// The same with what only the running system knows between zero bytes:
    /// `\0$1\0`, `\0$(id -u)\0`. Empty when all of it is known.
    pub open: Vec<Vec<u8>>,
    /// Which of those are one word whatever is in them: `"$1"`.
    pub is_one: Vec<bool>,
    pub to: Vec<Vec<u8>>,
    /// The same with marks.
    pub into: Vec<Vec<u8>>,
    /// How it writes to each of them.
    pub goes: Vec<Goes>,
    /// What it puts out goes to one of them, and not on.
    pub away: bool,
    /// The file it is given to read, with marks: `< x`.
    pub of_file: Option<Vec<u8>>,
    /// Commands joined by `|` have the same number.
    pub pipe: usize,
    /// What stands in front of it and behind it, from the left to the right.
    pub before: Vec<Joint>,
    pub after: Vec<Joint>,
    /// The text that it is given to read, with marks: `<<EOF`.
    pub reads: Vec<u8>,
    /// What it is given for itself alone, with marks: `x=1 y`.
    pub sets: Vec<(Vec<u8>, Vec<u8>)>,
    /// The function it is in that nobody is seen to call.
    pub function: Option<Arc<[u8]>>,
    /// Why it is not run each time that its script is: `only where …`. The
    /// commands that are never run are left out.
    pub only: Option<Arc<str>>,
    /// The same for the branches around that one, from the outermost on.
    pub around: Vec<Arc<str>>,
    /// It is run, and why it is not told the same each time: a variable in it
    /// has another value in another branch.
    pub only_so: Option<Arc<str>>,
    /// The file it stands in, when that is one its script reads in.
    pub by: Option<Arc<[u8]>>,
    /// The directory that the script is in by then, where that is known.
    pub went: Option<Vec<u8>>,
    /// The file that is read in by it, and with which words: what is done by
    /// that stands behind it.
    pub file: Option<Vec<u8>>,
    pub given: Option<Words>,
}

/// Around what only the running system knows. No shell has such a byte in a
/// word.
pub(crate) const MARK: u8 = 0;

/// A text without the marks, as all others see it: a variable as it is written,
/// and nothing for what a command puts out where that is all of it. With
/// something around it that keeps a sign: `$(mktemp -d)/etc` is not `/etc`.
pub(crate) fn unmarked(text: &[u8]) -> Vec<u8> {
    let is_all = text.len() > 1
        && text.starts_with(&[MARK])
        && text[1..].iter().position(|b| *b == MARK) == Some(text.len() - 2);
    let parts = text.split(|b| *b == MARK).enumerate();
    let seen = parts.map(|(index, part)| match part {
        _ if index % 2 == 0 => part,
        [b'$', b'(', ..] | [b'`', ..] if is_all => &[],
        [b'$', b'(', ..] | [b'`', ..] => b"$()",
        _ => part,
    });
    seen.flatten().copied().collect()
}

/// A script with more in it is not read to its end.
const COMMANDS_MAX: usize = 200_000;

/// `NAME=value`, with the place of the sign.
pub(crate) fn assigned(word: &[u8]) -> Option<usize> {
    let is_name = |b: &u8| b.is_ascii_alphanumeric() || *b == b'_';
    let at = word.iter().position(|b| *b == b'=')?;
    (at > 0 && !word[0].is_ascii_digit() && word[..at].iter().all(is_name)).then_some(at)
}

/// A path from the root on. One that does not begin there is below `went`.
pub(crate) fn whole(path: &[u8], went: Option<&[u8]>) -> Option<Vec<u8>> {
    match path.first()? {
        b'/' => Some(plain(path)),
        _ => Some(plain(&[went?, b"/", path].concat())),
    }
}

impl Command {
    /// The files of another one.
    fn takes(&mut self, other: Command) {
        self.to = other.to;
        self.into = other.into;
        self.goes = other.goes;
        self.away = other.away;
        self.of_file = other.of_file;
        self.reads = other.reads;
    }
}

/// All commands of `script`. The variables it sets are added to `known`.
#[cfg(test)]
pub(crate) fn commands(script: &[u8], known: &mut Variables) -> Vec<Command> {
    read(script, known, None).0
}

/// The same with what is on the disk, and whether these are all of them. In the
/// text marks can stand around what only the running system knows.
pub(crate) fn read(
    script: &[u8],
    known: &mut Variables,
    disk: Option<&dyn Disk>,
) -> (Vec<Command>, bool) {
    let mut runner = Runner::of(known, disk);
    runner.script(script);
    if let Some(disk) = disk.filter(|_| runner.not_followed > 0) {
        disk.line_is_lost();
    }
    (runner.found, runner.is_whole)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One line for each command, words apart.
    fn read(script: &str) -> Vec<String> {
        assert!(super::read(script.as_bytes(), &mut Variables::new(), None).1);
        commands(script.as_bytes(), &mut Variables::new())
            .iter()
            .map(|command| {
                let mut line = command.words.join(&b'|');
                for to in &command.to {
                    line.extend(b" > ");
                    line.extend(to);
                }
                String::from_utf8(line).unwrap()
            })
            .collect()
    }

    /// The last command of a script.
    fn last(script: &str) -> Command {
        let found = super::read(script.as_bytes(), &mut Variables::new(), None).0;
        found.last().unwrap().clone()
    }

    /// Words apart, and a `~` for each mark.
    fn text(all: &[Vec<u8>]) -> String {
        let line = all.join(&b'|');
        String::from_utf8(line).unwrap().replace('\0', "~")
    }

    #[test]
    fn what_is_not_known_is_marked_and_the_words_stay_as_they_are() {
        for (script, words, open) in [
            ("useradd -u $1 x", "useradd|-u|$1|x", "useradd|-u|~$1~|x"),
            (
                "useradd -u ${2} x",
                "useradd|-u|${2}|x",
                "useradd|-u|~${2}~|x",
            ),
            ("a=5; useradd -u $a x", "useradd|-u|5|x", ""),
            (
                "a=$1; useradd -u $a x",
                "useradd|-u|$1|x",
                "useradd|-u|~$1~|x",
            ),
            // A number in single quotes is one of the text.
            ("usermod -p '$6$s$h' x", "usermod|-p|$6$s$h|x", ""),
            ("a='$6$s$h'; usermod -p \"$a\" x", "usermod|-p|$6$s$h|x", ""),
            // What another command puts out is not among the words.
            ("passwd -d $(id -un)", "passwd|-d", "passwd|-d|~$(id -un)~"),
            ("passwd -d \"`id`\"", "passwd|-d|", "passwd|-d|~$(id)~"),
            (
                "a=\"$(id -un)\"; passwd -d $a",
                "passwd|-d",
                "passwd|-d|~$(id -un)~",
            ),
            ("a=$(id); b=\"x $a\"; c $b -y", "c|x|-y", "c|x|~$(id)~|-y"),
            ("a=${1:-root}; passwd -d $a", "passwd|-d|root", ""),
            ("a=$1; a=root; passwd -d $a", "passwd|-d|root", ""),
        ] {
            let command = last(script);
            assert_eq!(text(&command.words), words, "{script}");
            assert_eq!(text(&command.open), open, "{script}");
        }
        for (script, reads) in [
            ("n=5\ncat <<E\nx:$n:$1\nE\n", "x:5:~$1~\n"),
            ("cat <<'E'\nx:$n:$1\nE\n", "x:$n:$1\n"),
        ] {
            assert_eq!(text(&[last(script).reads]), reads, "{script}");
        }
    }

    #[test]
    fn a_file_is_written_anew_or_at_its_end() {
        for (script, to, behind) in [
            ("echo a > /x", "/x", ""),
            ("echo a >> /x", "/x", "/x"),
            ("echo a >>/x 2>/y", "/x|/y", "/x"),
            ("echo a >| /x", "/x", ""),
        ] {
            let command = last(script);
            assert_eq!(text(&command.to), to, "{script}");
            let each = command.to.iter().zip(&command.goes);
            let ends = each.filter(|(_, goes)| goes.at == At::Behind);
            let ends: Vec<Vec<u8>> = ends.map(|(to, _)| to.clone()).collect();
            assert_eq!(text(&ends), behind, "{script}");
        }
        // The first says something to a file, the last only reads it.
        for (script, wanted) in [
            ("echo a 1<> /x", Some((At::Over, true))),
            ("echo a 2<>/x", Some((At::Over, false))),
            ("echo a 2>>/x", Some((At::Behind, false))),
            ("echo a &>/x", Some((At::New, true))),
            ("cat <>/x", None),
            ("cat 0<>/x", None),
        ] {
            let goes = last(script).goes;
            let goes = goes.first().map(|goes| (goes.at, goes.is_out));
            assert_eq!(goes, wanted, "{script}");
        }
    }

    #[test]
    fn who_calls_a_function_comes_to_what_is_in_it() {
        let of = |script: &str| -> String {
            let found = super::read(script.as_bytes(), &mut Variables::new(), None).0;
            let one = |command: &Command| {
                let of = command.function.as_deref().unwrap_or(b"-");
                format!(
                    "{}:{}",
                    String::from_utf8_lossy(of),
                    text(&command.words[..1])
                )
            };
            found.iter().map(one).collect::<Vec<_>>().join(" ")
        };
        for (script, wanted) in [
            ("a() {\n b\n}\nc\n", "a:b -:c"),
            ("a ()\n{\n if b; then { c; }; fi; }\nd", "a:b a:c -:d"),
            ("a() { x=$(b); }; c", "a:b -:c"),
            ("function a {\n b\n}\nc\n", "a:b -:c"),
            ("a() { b() { c; }; d; }; e", "a:c a:d -:e"),
            ("a() ( b )\nc", "a:b -:c"),
            // Where nobody can tell where it ends, all of it counts.
            ("a() {\n b\nc\n", "-:b -:c"),
            // Who calls it does what stands in it.
            ("a() {\n b\n}\nc\na", "-:c -:b"),
        ] {
            assert_eq!(of(script), wanted, "{script}");
        }
    }

    #[test]
    fn what_all_in_brackets_say_goes_into_the_pipe() {
        for (script, same) in [
            ("(echo a; echo b) | c", true),
            ("{ echo a; echo b; } | c", true),
            ("(a; b) || c", false),
            ("(echo a; echo b); c", false),
            ("x() { echo a; echo b; }\nc", false),
        ] {
            let found = super::read(script.as_bytes(), &mut Variables::new(), None).0;
            assert_eq!(found[0].pipe == found[1].pipe, same, "{script}");
            assert_eq!(found[0].pipe == found[2].pipe, same, "{script}");
        }
    }

    #[test]
    fn it_is_told_where_the_text_of_a_command_goes() {
        let sign = |joint: &Joint| match joint {
            Joint::Pipe => '|',
            Joint::List => '%',
            Joint::Word => '$',
            Joint::Into => '>',
        };
        let of = |script: &str| -> String {
            let found = super::read(script.as_bytes(), &mut Variables::new(), None).0;
            let one = |command: &Command| {
                let before: String = command.before.iter().map(sign).collect();
                let after: String = command.after.iter().map(sign).collect();
                let away = if command.away { "!" } else { "" };
                let word = command.words.first().cloned().unwrap_or_default();
                let of_file = command.of_file.iter().map(|_| "<").collect::<String>();
                format!(
                    "{before}{}{of_file}{away}{after}",
                    crate::text::shown(&word)
                )
            };
            found.iter().map(one).collect::<Vec<_>>().join(" ")
        };
        for (script, wanted) in [
            ("a | b; c && d || e", "a |b c d e"),
            ("a |\n\n # why\n b |& c", "a |b |c"),
            ("{ a; b; } > /x\nc", "%a b% >! c"),
            ("( a; { b; } 2>/x ) | c", "%a %b% >% |c"),
            ("a | { $(b) c; } | d", "a |%$b$ c% |d"),
            ("a $({ b; c; }) | d", "$%b c%$ a |d"),
            // The pipe leads into a loop, and what comes out of it further.
            ("for i in 1 2; do a; done >> /x", "%a% >!"),
            ("for i in 1 2; do a $i; done >> /x", "%a a% >!"),
            ("a | for i in 1; do b; done | c", "a |%b% |c"),
            ("while a; do b; done | c", "%a b% |c"),
            ("if a; then b; else c; fi > /x", "%a b c% >!"),
            ("case $x in a) b ;; *) c ;; esac | d", "%b c% |d"),
            ("case $x in a) b\nesac > /x", "%b% >!"),
            ("f() { if a; then b; fi; }; f", "%%a b%%"),
            ("f() { a; b; }; c | f > /x; d", "c |%a b% >! d"),
            ("a > /x 2>&1 | b 2>/y | c 1>&2; d <&3 >&1", "a! |b |c! d"),
            ("a < /x; { b; } < /y > /z", "a< %b% ><!"),
            // Where a word is missing the brackets still close what is in them.
            ("{ if a; b; } | c", "%a b% |c"),
            ("a; }; done; fi; esac; b", "a b"),
        ] {
            assert_eq!(of(script), wanted, "{script}");
        }
        let deep = "{ a; ".repeat(10_001);
        assert!(!super::read(deep.as_bytes(), &mut Variables::new(), None).1);
    }

    #[test]
    fn commands_are_taken_out_of_the_shells_own_words() {
        let script = "#!/bin/sh\n\
            # telnetd in a comment\n\
            if [ -x /usr/sbin/telnetd ]; then telnetd -l /bin/sh & fi\n\
            mount -t proc proc /proc && echo \"a # b\" || exit 1\n\
            a=1 b=2 run 'x y' \\\n  z\n";
        assert_eq!(
            read(script),
            [
                "[|-x|/usr/sbin/telnetd|]",
                "telnetd|-l|/bin/sh",
                "mount|-t|proc|proc|/proc",
                "echo|a # b",
                "exit|1",
                "run|x y|z",
            ]
        );
    }

    #[test]
    fn variables_are_filled_in_where_the_script_sets_them() {
        let script = "DAEMON=/usr/sbin/telnetd\nOPTS=\"-l /bin/sh\"\n\
            $DAEMON $OPTS -p ${PORT:-23} \"$OPTS\" $1 ${other}\nexport X=/x; $X\n";
        assert_eq!(
            read(script),
            [
                "/usr/sbin/telnetd|-l|/bin/sh|-p|23|-l /bin/sh|$1|${other}",
                "/x"
            ]
        );
    }

    #[test]
    fn the_branches_of_a_case_are_no_commands() {
        let script = "case \"$1\" in\n  start|boot)\n    start-stop-daemon -S -x $D\n    ;;\n  \
            stop) killall telnetd ;;\n  *) echo usage; exit 1 ;;\nesac\nlast\n";
        assert_eq!(
            read(script),
            [
                "start-stop-daemon|-S|-x|$D",
                "killall|telnetd",
                "echo|usage",
                "exit|1",
                "last"
            ]
        );
    }

    #[test]
    fn functions_documents_and_what_is_put_in_are_seen_through() {
        let script = "start() {\n  cat <<EOF > /etc/motd\ntelnetd -l sh\nEOF\n  \
            n=$(nc -l -p 1 -e sh) ; `ftpd` ; x=$((1+2))\n}\nstart\n";
        assert_eq!(
            read(script),
            // What `ftpd` puts out is a command, too: which one stands nowhere.
            ["cat > /etc/motd", "nc|-l|-p|1|-e|sh", "ftpd", ""]
        );
    }

    #[test]
    fn a_document_for_a_shell_is_a_script() {
        let script = "sh <<EOF\ntelnetd -l sh\nEOF\ncat <<-'X' >/a\n\trm x\n\tX\nlast\n";
        assert_eq!(read(script), ["sh", "telnetd|-l|sh", "cat > /a", "last"]);
        assert_eq!(read("sh << E\nunended\n"), ["sh", "unended"]);
    }

    #[test]
    fn files_written_to_are_told_from_those_read() {
        let script = "echo 1 > /proc/sys/net/ipv4/ip_forward 2>&1\n\
            sort < /in >>/out 2>/dev/null\n";
        let found = commands(script.as_bytes(), &mut Variables::new());
        assert_eq!(found[0].to, [b"/proc/sys/net/ipv4/ip_forward"]);
        assert_eq!(found[1].to, [&b"/out"[..], b"/dev/null"]);
        assert_eq!(found[1].of_file.as_deref(), Some(&b"/in"[..]));
    }

    /// Files with their texts; one without a text is a directory.
    struct Files(&'static [(&'static str, &'static str)]);

    impl Disk for Files {
        fn read_in(&self, path: &[u8]) -> Option<Option<(Vec<u8>, Vec<u8>)>> {
            let one = self.0.iter().find(|(own, _)| own.as_bytes() == path);
            Some(one.map(|(own, text)| (own.as_bytes().to_vec(), text.as_bytes().to_vec())))
        }
        fn is(&self, sign: u8, path: &[u8]) -> Option<bool> {
            let (_, text) = self.0.iter().find(|(own, _)| own.as_bytes() == path)?;
            Some(match sign {
                b'd' => text.is_empty(),
                b'f' => !text.is_empty(),
                _ => true,
            })
        }
        fn fit(&self, pattern: &[u8]) -> Option<Vec<Vec<u8>>> {
            if pattern.starts_with(b"/run") {
                return None;
            }
            let all = self.0.iter().map(|(path, _)| path.as_bytes().to_vec());
            Some(
                all.filter(|path| crate::text::fits(pattern, path))
                    .collect(),
            )
        }
        fn spend(&self, _: usize) -> bool {
            true
        }
        fn is_known(&self, function: &[u8]) -> bool {
            function == b"start_daemon"
        }
    }

    /// The commands of a script that is started with `start x`, and behind each
    /// why it is not run each time.
    fn goes(script: &str) -> String {
        let disk = Files(&[
            ("/etc", ""),
            ("/etc/start.d", ""),
            ("/etc/start.d/10a", "a"),
            ("/etc/start.d/20b", "b"),
            ("/etc/site.conf", "S='a b'\nD=/usr/sbin\nON=yes\n"),
            (
                "/lib/own.sh",
                "own() {\n put \"$1\" \"$2\"\n}\nstart_daemon() {\n c $1\n}\nd\n",
            ),
        ]);
        let words = ["start", "x"].map(|word| (word.as_bytes().to_vec(), false, true));
        let mut known = Variables::new().given(Words::of(words.into_iter()), None);
        let (found, is_whole) = super::read(script.as_bytes(), &mut known, Some(&disk));
        assert!(is_whole, "{script}");
        let one = |command: &Command| {
            let words = match command.open.is_empty() {
                true => &command.words,
                false => &command.open,
            };
            let mut line = text(words);
            for to in &command.into {
                line.push_str(&format!(" > {}", text(std::slice::from_ref(to))));
            }
            let only = command.only.as_ref();
            line.extend(only.map(|only| format!(" ({only})")));
            let only = command.only_so.as_ref();
            line.extend(only.map(|only| format!(" (so {only})")));
            line
        };
        found.iter().map(one).collect::<Vec<_>>().join("; ")
    }

    #[test]
    fn a_loop_is_gone_through_with_each_of_its_words() {
        for (script, wanted) in [
            (
                "for s in a b; do /usr/sbin/$s; done",
                "/usr/sbin/a; /usr/sbin/b",
            ),
            ("L='a b'; for s in $L c; do $s; done", "a; b; c"),
            (
                "for f in /etc/start.d/*; do $f start; done",
                "/etc/start.d/10a|start; /etc/start.d/20b|start",
            ),
            ("for f in /data/etc/*; do cat $f; done", ""),
            // `ls` puts out what it is given, and of a directory the names in it.
            (
                "for f in $(ls -v /etc/start.d/[0-9]* 2>/dev/null); do $f start; done",
                "ls|-v|/etc/start.d/[0-9]* > /dev/null; /etc/start.d/10a|start; /etc/start.d/20b|start",
            ),
            (
                "for f in `ls /etc/start.d | sort -n`; do c $f; done",
                "ls|/etc/start.d; sort|-n; c|10a; c|20b",
            ),
            (
                "for f in $(ls -1 /etc/start.d/20b /etc/start.d/10a); do $f; done",
                "ls|-1|/etc/start.d/20b|/etc/start.d/10a; /etc/start.d/20b; /etc/start.d/10a",
            ),
            (
                "cd /etc/start.d; for f in $(ls); do ./$f; done",
                "cd|/etc/start.d; ls; ./10a; ./20b",
            ),
            (
                "for f in $(ls -d /etc/start.d); do c $f; done",
                "ls|-d|/etc/start.d; c|/etc/start.d",
            ),
            // More than names, or a part of them.
            (
                "for f in $(ls -l /etc/start.d); do c $f; done",
                "ls|-l|/etc/start.d; c|~$f~ (only for what is in `$(ls -l /etc/start.d)` then)",
            ),
            (
                "for f in $(ls /etc/start.d | grep 1); do c $f; done",
                "ls|/etc/start.d; grep|1; c|~$f~ (only for what is in `$(ls /etc/start.d | grep 1)` then)",
            ),
            (
                "for f in $(ls /run/x.d/*); do c $f; done",
                "ls|/run/x.d/*; c|~$f~ (only for what is in `$(ls /run/x.d/*)` then)",
            ),
            (
                "f=/data/x.old; cat $f > /etc/${f##*/} 2> ${f%.*}",
                "cat|/data/x.old > /etc/x.old > /data/x",
            ),
            (
                ". /etc/site.conf; for s in $S; do $D/$s; done",
                ".|/etc/site.conf; /usr/sbin/a; /usr/sbin/b",
            ),
            // `$1` and what comes behind it.
            (
                "for w; do a $w; done; for w in \"$@\"; do b $w; done",
                "a|start; a|x; b|start; b|x",
            ),
            (
                "for a in 1 2; do for b in 3 4; do c $a$b; done; done",
                "c|13; c|14; c|23; c|24",
            ),
            (
                "for a in 1 2 3; do [ $a = 2 ] && continue; c $a; done",
                "[|1|=|2|]; c|1; [|2|=|2|]; continue; [|3|=|2|]; c|3",
            ),
            (
                "for a in 1 2 3; do [ $a = 2 ] && break; c $a; done; d",
                "[|1|=|2|]; c|1; [|2|=|2|]; break; d",
            ),
            (
                "i=0; while [ $i -lt 2 ]; do c $i; i=$((i + 1)); done; d $i",
                "[|0|-lt|2|]; c|0; [|1|-lt|2|]; c|1; [|2|-lt|2|]; d|2",
            ),
            (
                "while [ $# -gt 0 ]; do case $1 in x) a;; *) b $1;; esac; shift; done",
                "[|2|-gt|0|]; b|start; shift; [|1|-gt|0|]; a; shift; [|0|-gt|0|]",
            ),
            // What only the running system knows.
            (
                "for s in $(cat /x); do $s y; done",
                "cat|/x; ~$s~|y (only for what is in `$(cat /x)` then)",
            ),
            (
                "for s in /run/*.d; do cat $s; done",
                "cat|/run/~$s~ (only for what is in `/run/*.d` then)",
            ),
            ("for s in a $1$X; do c $s; done", "c|a; c|start~$X~"),
            (
                "ls | while read f; do cat $f > /etc/$f; done",
                "ls; read|f; cat|~$f~ > /etc/~$f~ (only while `read f` succeeds)",
            ),
            (
                "i=0; while a; do case $i in 1) b;; esac; i=1; done",
                "a; b (only where `$i` is `1`)",
            ),
        ] {
            assert_eq!(goes(script), wanted, "{script}");
        }
    }

    #[test]
    fn a_function_does_what_it_does_with_the_words_it_is_called_with() {
        for (script, wanted) in [
            ("f() { a /$1; }; f etc; f \"b c\"", "a|/etc; a|/b|c"),
            ("f() { \"$@\" & }; f telnetd -l '/bin/a b'", "telnetd|-l|/bin/a b"),
            ("f() { shift; a \"$*\" $#; }; f b c d; e $1", "shift; a|c d|2; e|start"),
            // `$X` can be nothing, or several words.
            ("f() { a $1 $2 $3 $#; }; f b \"$X\" c; f b $X c", "a|b|~$X~|c|3; a|b|~$X~|c|~$#~"),
            ("f() { [ $2 = c ] && a; for w; do b $w; done; }; f $X c", "[|c|=|c|]; a (only where `[ $2 = c ]` succeeds); b|~$w~ (only for what is in `w` then); b|c (only for what is in `w` then); b|~$w~ (only for what is in `w` then)"),
            ("f() { local D=/x; a $D; }; D=/etc; f; b $D", "a|/x; b|/etc"),
            // It is as it is by then.
            ("D=/tmp; f() { a $D; }; D=/etc; f; D=/x; f", "a|/etc; a|/x"),
            ("f() { X=b; }; X=a; $X; f; $X", "a; b"),
            ("f() { return 1; b; }; f && a; f || c", "return|1; return|1; c"),
            ("f() { [ $1 = x ]; }; f x && a; f y && b", "[|x|=|x|]; a; [|y|=|x|]"),
            ("f() { exit; }; ( f ); a; f; b", "exit; a; exit"),
            // One that calls itself.
            ("f() { a $1; f $1; }; f b", "a|b"),
            ("f() { a $1; [ $1 = 0 ] || f $(($1 - 1)); }; f 2", "a|2; [|2|=|0|]; a|1; [|1|=|0|]; a|0; [|0|=|0|]"),
            (
                "f() { a $1; b && f $1x; }; f",
                "a; b; a|x (only where `b` succeeds); b (only where `b` succeeds); \
                 a|~$1~ (only where `b` succeeds); b (only where `b` succeeds)",
            ),
            (". /lib/own.sh; own /etc $2", ".|/lib/own.sh; d; put|/etc|x"),
            // One that is known by its name is not gone through.
            (". /lib/own.sh; start_daemon -p x", ".|/lib/own.sh; d; start_daemon|-p|x"),
            // Somebody else is told to call it, with which words nobody knows.
            (
                "f() { a $1; }; each f x; b",
                "each|f|x; b; a|~$@~ (only when `each` calls the function `f` that it is told)",
            ),
            // Another branch has another one.
            (
                "if a; then f() { b; }; else f() { c; }; fi; f",
                "a; b (only in one of the ways in which the function `f` is written); \
                 c (only in one of the ways in which the function `f` is written)",
            ),
            // A set of functions that somebody else goes through.
            (
                "#!/bin/sh /etc/rc.common\nstart() {\n a\n}\nstop() {\n b\n}\n",
                "b (nothing is seen to call the function `stop` that it stands in); a",
            ),
        ] {
            assert_eq!(goes(script), wanted, "{script}");
        }
    }

    #[test]
    fn of_branches_those_are_taken_that_are_known() {
        for (script, wanted) in [
            ("case \"$1\" in stop) a;; st*|b) b;; *) c;; esac", "b"),
            ("case $0 in x) a;; *) b;; esac; c", "a (only where `$0` is `x`); b (only where `$0` is not `x`); c"),
            ("case $1 in start) a;& b) c;; d) e;; esac", "a; c"),
            ("if [ \"$1\" = start ]; then a; else b; fi", "[|start|=|start|]; a"),
            ("if [ \"$1\" = stop -o -d /etc ]; then a; elif b; then c; fi", "[|start|=|stop|-o|-d|/etc|]; a"),
            ("[ -e /etc/factory ] && a; b", "[|-e|/etc/factory|]; a (only where `[ -e /etc/factory ]` succeeds); b"),
            ("[ -d /etc ] || exit 0; a", "[|-d|/etc|]; a"),
            // `[` never sees an empty word, and `[[` does.
            ("x=; [ -n $x ] && a; [ -n \"$x\" ] && b", "[|-n|]; a; [|-n||]"),
            ("x=; [[ -n $x ]] && a; [[ $x ]] || b", "[[|-n|]]; [[|]]; b"),
            ("x='a b'; [[ $x == 'a b' && -z $3$3 ]] && c", "[[|a b|==|a b|&&|-z|]]; c"),
            ("[ -e /etc/x ] || exit 0; a", "[|-e|/etc/x|]; exit|0 (only where `[ -e /etc/x ]` fails); a (only where `[ -e /etc/x ]` succeeds)"),
            ("a && b || c; d", "a; b (only where `a` succeeds); c (only where `a && b` fails); d"),
            ("true && b || c", "true; b; c (only where `true && b` fails)"),
            ("false && b || c", "false; c"),
            ("! [ -d /etc ] && a; b", "[|-d|/etc|]; b"),
            ("exit; a", "exit"),
            ("(exit; a); b", "exit; b"),
            ("exec a; b", "exec|a"),
            ("exec 2> /x; b", "exec > /x; b"),
            // What a variable has in it where another branch was taken.
            (
                "if a; then S=b; else S=c; fi; $S",
                "a; c (only where `$S` is `c`); b (only where `$S` is `b`)",
            ),
            ("S=b; a && S=c; for s in $S; do $s; done", "a; c (only for what is in `$S` then); b (only for what is in `$S` then)"),
            ("S=b; a && S=c; [ $S = b ] && d", "a; [|c|=|b|]; d (only where `[ $S = b ]` succeeds)"),
            // The program is started in any case, and told one or the other.
            ("a && O=-q; b $O x", "a; b|-q|x (so only where `$O` is `-q`)"),
            (
                "O=-v; a && O=-q; b $O x",
                "a; b|-q|x (so only where `$O` is `-q`); b|-v|x (only where `$O` is `-v`)",
            ),
            ("a && S=b; ${S:-c}", "a; b (only where `$S` is `b`); c (only where `$S` is empty)"),
            // It is the same one either way.
            ("S=b; a && S=b; $S", "a; b"),
            // The same words mean something else from here on.
            ("set -- a; $1; eval \"$X\"; case $1 in a) b;; esac", "set|--|a; a; eval|~$X~; ~$X~; b"),
            // Not a script of this kind, or not all of one.
            ("a; if b; then c", "a; b (it is not clear what belongs to what in that script); c (it is not clear what belongs to what in that script)"),
        ] {
            assert_eq!(goes(script), wanted, "{script}");
        }
    }

    /// A sign that is taken for something else turns round all the quotes behind
    /// it. These stand in scripts of distributions, and bash reads them so.
    #[test]
    fn what_stands_behind_quotes_and_brackets_keeps_its_place() {
        for script in [
            "[[ \"$(a | b \"c d\")\" =~ \"e f\" ]]",
            "[[ $x =~ ^(a b)|\"c d\"$ && -n $y ]]",
            "[[ $x =~ a\\ b$ ]]",
            "[[ ($x =~ a) ]]",
            "[[ $x =~ $(a \"b c\") ]]",
            "a \"${x:-it's}\"",
            "a \"${x+it's \"b 'c\"}\"",
            "a \"${x#'}'}\" ${x:-'}'}",
            "a <<E\n${x:-it's}\nE",
            "a \"$(b ${x:-'c d'})\"",
            "x=\\\n(a 'b c' d)",
            "for i in a; do case $i in done) b;; fi | do) c;; esac; done",
            "a >& 2",
            "coproc x { a; }",
            "coproc a x",
        ] {
            let last = last(&format!("{script}\nlast 'one two' \"it's\""));
            assert_eq!(text(&last.words), "last|one two|it's", "{script}");
            assert_eq!(last.only, None, "{script}");
        }
        // Not a file with that name.
        assert_eq!(read("a >& 2; a 2>& 1; a >&x"), ["a", "a", "a > x"]);
    }

    /// `break 2` ends the loop around the one it stands in as well, and `continue 2`
    /// its round: what comes behind them is not come to, and a variable has what it
    /// had.
    #[test]
    fn more_than_one_loop_can_end_at_once() {
        for (script, wanted) in [
            (
                "for a in 1 2; do for b in 3 4; do [ $b = 4 ] && break 2; c $a$b; done; d; done; e",
                "[|3|=|4|]; c|13; [|4|=|4|]; break|2; e",
            ),
            (
                "for a in 1 2; do for b in 3 4; do [ $b = 4 ] && continue 2; c $a$b; done; d; done; e",
                "[|3|=|4|]; c|13; [|4|=|4|]; continue|2; \
                 [|3|=|4|]; c|23; [|4|=|4|]; continue|2; e",
            ),
            // No more than there are, and one where that is no number.
            ("for a in 1 2; do c $a; break 5; done; d", "c|1; break|5; d"),
            ("for a in 1 2; do for b in 3; do break $z; done; c; done", "break|~$z~; c"),
            // One way out of both, and what is set behind the inner one.
            (
                "for a in 1 2; do for b in $(x); do n=$b; [ $n = 3 ] && break 2; done; n=; done; c /y/$n",
                "x; [|~$b~|=|3|] (only for what is in `$(x)` then); \
                 break|2 (only where `[ $n = 3 ]` succeeds); c|/y/ (so only where `$n` is empty)",
            ),
        ] {
            assert_eq!(goes(script), wanted, "{script}");
        }
    }

    /// What a script has done once it ends comes behind all that it does before,
    /// wherever it says so; the last word counts, and a shell of its own has one of
    /// its own.
    #[test]
    fn what_is_done_at_the_end_comes_last() {
        for (script, wanted) in [
            ("trap 'b; c' EXIT; a", "a; b; c"),
            ("trap b 0; a; exit 1; c", "a; exit|1; b"),
            ("f() { b $x; }; trap f EXIT INT; x=1; a", "a; b|1"),
            ("trap b EXIT; a; trap c EXIT; d", "a; d; c"),
            ("trap b EXIT; a; trap - EXIT; c", "a; c"),
            ("trap b EXIT; a; trap '' EXIT", "a"),
            ("a && trap b EXIT; c", "a; c; b (only where `a` succeeds)"),
            ("trap b INT; a", "b (only when it gets a signal); a"),
        ] {
            let found = goes(script);
            let others = found.split("; ").filter(|one| !one.starts_with("trap|"));
            let others: Vec<&str> = others.collect();
            // The words of `trap` itself can have a `; ` in them.
            let others = others.join("; ").replace("c|EXIT; ", "");
            assert_eq!(others, wanted, "{script}");
        }
    }

    /// Where a variable has one value or another, both ways behind it are open,
    /// and none of its values is passed over in silence.
    #[test]
    fn no_value_that_a_variable_may_have_is_passed_over() {
        let has = |script: &str, wanted: &str| {
            let found = goes(script);
            assert!(
                found.split("; ").any(|one| one == wanted),
                "{script}: {found}"
            );
        };
        // Which of the two ways is gone hangs on `a`.
        for sets in [
            "a && u=1",
            "a || u=1",
            "u=1; a && u=",
            "if a; then u=1; fi",
            "u=; for i in 1 2; do a && u=1; done",
            "for i in 1 2; do a || continue; u=1; done",
            "for i in 1 2; do a && break; u=1; done",
            "f() { a || return; u=1; }; f",
            "while a; do b || continue; u=1; done",
            "case $z in x) u=1;; esac",
        ] {
            for asks in [
                "[ \"$u\" ]",
                "[ $u ]",
                "[ -n \"$u\" ]",
                "test $u",
                "[[ $u ]]",
                "[[ -n $u ]]",
            ] {
                has(
                    &format!("u=; {sets}; {asks} && x"),
                    &format!("x (only where `{asks}` succeeds)"),
                );
                has(
                    &format!("u=; {sets}; {asks} || x"),
                    &format!("x (only where `{asks}` fails)"),
                );
                let script = format!("u=; {sets}; if {asks}; then x; else y; fi");
                has(&script, &format!("x (only where `{asks}` succeeds)"));
                has(&script, &format!("y (only where `{asks}` fails)"));
            }
            let empty = "[ -z \"$u\" ]";
            has(
                &format!("u=; {sets}; {empty} && x"),
                &format!("x (only where `{empty}` succeeds)"),
            );
        }
        // It is the same for each of its values.
        assert_eq!(goes("u=1; a && u=2; [ \"$u\" ] || x; y"), "a; [|2|]; y");
        let there = goes("u=/etc; a && u=/etc/site.conf; [ -e $u ] && x");
        assert_eq!(there, "a; [|-e|/etc/site.conf|]; x");
        for (script, wanted) in [
            (
                "u=true; a && u=false; $u && x",
                "x (only where `$u` succeeds)",
            ),
            ("u=true; a && u=false; $u || x", "x (only where `$u` fails)"),
            (
                "u=true; a && u=false; if $u; then x; fi",
                "x (only where `$u` succeeds)",
            ),
            // `$D x`, where nothing stands in front of it.
            ("a && D=b; $D x y", "x|y (only where `$D` is empty)"),
            ("D=; a && D=b; $D x y", "x|y (only where `$D` is empty)"),
            ("D=b; a && D=; $D x y", "b|x|y (only where `$D` is `b`)"),
            // What it has where another branch was taken, too.
            (
                "c=x; a && c=y; echo $c | sh",
                "echo|x (only where `$c` is `x`)",
            ),
            (
                "c=x; a && c=y; echo \"$c z\" | sh",
                "echo|x z (only where `$c` is `x`)",
            ),
            (
                "c=x; a && c=y; d=$(echo $c); $d",
                "x (only where `$d` is `x`)",
            ),
            (
                "c=x; a && c=y; $c $(b)",
                "x|~$(b)~ (only where `$c` is `x`)",
            ),
            (
                "c=x; a && c=y; f() { local d=$c; $d; }; f",
                "x (only where `$d` is `x`)",
            ),
            (
                "c=/x; a && c=/y; b > $c",
                "b > /x (only where `$c` is `/x`)",
            ),
            (
                "c=x; a && c=y; d=1; b && d=2; $c $d",
                "x|1 (only where `$d` is `1`)",
            ),
        ] {
            has(script, wanted);
        }
        let last = goes("c=x; a && c=y; set -- $c; $1");
        assert!(last.ends_with("; ~$1~"), "{last}");
        let went = super::read(b"c=/x; a && c=/y; cd $c; b", &mut Variables::new(), None).0;
        assert_eq!(went.last().unwrap().went, None);
        // More than are kept: then one stands for all others.
        let many = goes("a && c=1; b && c=2; a && c=3; b && c=4; a && c=5; b && c=6; a && c=7; b && c=8; a && c=9; $c x");
        assert!(many.contains("9|x (only"), "{many}");
        assert!(many.contains("~$c~|x (only"), "{many}");
    }

    /// Behind so many commands all is gone through in general. A function has
    /// its words even then, as long as it is called with few.
    #[test]
    fn a_function_that_is_called_late_has_its_words() {
        let many = "a\n".repeat(10_001);
        let calls = "f /p\nf /q\nf /p\nf /r\nf /s\nf /t\nf /u\nf /q\n";
        let found = goes(&format!("{many}f() {{ b > \"$1/x\"; }}\n{calls}"));
        let written: Vec<&str> = found.split("; ").filter(|one| *one != "a").collect();
        assert_eq!(
            written,
            ["b > /p/x", "b > /q/x", "b > /r/x", "b > /s/x", "b > ~$1~/x"]
        );
    }

    /// What is counted is known, and so is what gets another value by that.
    #[test]
    fn a_variable_has_what_it_was_given_last() {
        let given = [
            "((x=1))",
            "((x++))",
            "((y = x + 1, x = 1))",
            "let x+=1",
            "let y=5 'x = 1'",
            "y=$((x=1))",
            "echo $((x+=1)) > /y",
            "for ((x=0; x<1; x++)); do :; done",
            "f() { ((x=1)); }; f",
        ];
        for given in given {
            let found = goes(&format!("x=0; {given}; [ $x = 1 ] && last"));
            assert!(found.ends_with("[|1|=|1|]; last"), "{given}: {found}");
        }
        // Only the running system knows what it is.
        for given in [
            "printf -v x %s 1",
            "((x = z))",
            "((z && (x = 1)))",
            "((x = {))",
            "let x=$z",
            "readarray -t x < /etc/y",
            "read -r x < /etc/y",
            "x[0]=1",
            "declare -n y=x; y=1",
            "f() { local -n y=$1; y=1; }; f x",
            "for i in $z; do ((x++)); done",
            "for i in $z; do let x++; done",
            "while z; do printf -v x 1; done",
            "while z; do ((x++)); done",
        ] {
            let found = goes(&format!("x=0; {given}; [ $x = 1 ] && last"));
            let wanted = "last (only where `[ $x = 1 ]` succeeds)";
            assert!(found.ends_with(wanted), "{given}: {found}");
        }
        for (script, wanted) in [
            ("for ((x=0; x<3; x++)); do a $x; done", "a|0; a|1; a|2"),
            (
                "for ((x=0; x<3; x++)) { [ $x = 1 ] && continue; a $x; }",
                "[|0|=|1|]; a|0; [|1|=|1|]; continue; [|2|=|1|]; a|2",
            ),
            ("for ((;;)); do a; break; done; b", "a; break; b"),
            ("if (($# > 1)); then a; else b; fi", "a"),
            ("((0)) || a; ((z)) || b", "a; b (only where `((z))` fails)"),
            (
                "while (( $# > 0 )); do a $1; shift; done; b",
                "a|start; shift; a|x; shift; b",
            ),
            // The shell takes a number for it, and goes on.
            ("exec {x}> /run/x; a", "exec > /run/x; a"),
        ] {
            assert_eq!(goes(script), wanted, "{script}");
        }
    }

    /// Braces make several words of one, before anything else is done with it.
    #[test]
    fn a_word_with_braces_is_several() {
        for (script, wanted) in [
            ("a /x/{b,c}/d", "a|/x/b/d|/x/c/d"),
            ("a {b,c}{1,2}", "a|b1|b2|c1|c2"),
            ("a x{b,c{1,2},}y", "a|xby|xc1y|xc2y|xy"),
            ("x=1; a {$x,b}.{c,d}", "a|{1,b}.c|{1,b}.d"),
            ("for i in {b,c}; do a $i; done", "a|b; a|c"),
            // These are none.
            ("a {b} {} {,", "a|{b}|{}|{,"),
            ("a '{b,c}' \"{b,c}\" \\{b,c}", "a|{b,c}|{b,c}|{b,c}"),
            ("x={b,c}; a \"$x\"", "a|{b,c}"),
        ] {
            assert_eq!(goes(script), wanted, "{script}");
        }
    }

    /// Each of several is a word by itself, as `"$@"` is.
    #[test]
    fn the_words_of_an_array_stay_apart() {
        for (script, wanted) in [
            ("x=(a 'b c'); x+=(d); \"${x[@]}\"", "a|b c|d"),
            (
                "x=(passwd); x+=(-d root); \"${x[@]}\"; b",
                "passwd|-d|root; b",
            ),
            ("declare -a x=(-l); a \"${x[@]}\" y", "a|-l|y"),
            ("x=(a); x+=b; \"${x[@]}\"", "ab"),
            ("x=(); a \"${x[@]}\"", "a"),
            ("x=(a \"$z\" b); \"${x[@]}\"", "a|~$z~|b"),
            ("x=(a 'b c'); for i in \"${x[@]}\"; do $i; done", "a; b|c"),
        ] {
            assert_eq!(goes(script), wanted, "{script}");
        }
        // Which one it is that gets another value hangs on the number.
        let found = goes("x=(a); x[1]=b; \"${x[@]}\"");
        assert!(found.starts_with("a|b"), "{found}");
        for given in ["x=($z)", "x=(a $z)", "x=$z"] {
            let script = format!("{given}; f() {{ [ $# -gt 4 ] && last; }}; f \"${{x[@]}}\"");
            let found = goes(&script);
            assert!(
                found.ends_with("last (only where `[ $# -gt 4 ]` succeeds)"),
                "{found}"
            );
        }
    }

    /// `getopt` sorts the words of a script, and it is gone through with these.
    #[test]
    fn a_script_gets_its_options_from_getopt() {
        let script = |given: &str| {
            goes(&format!(
                "set -- {given}\n\
                 T=$(getopt -o f:u -l file:,unpack -- \"$@\") || exit 1\n\
                 eval set -- \"$T\"\n\
                 while [ $# -gt 0 ]; do\n  case $1 in\n    -f | --file) F=$2; shift ;;\n    \
                 -u | --unpack) unpacks ;;\n    --) shift; break ;;\n  esac\n  shift\ndone\na $F $1\n"
            ))
        };
        for (given, wanted) in [
            ("x -f y", "a|y|x"),
            ("--file='y z' x", "a|y|z|x"),
            // Without the quotes it could be more words than one.
            ("\"$z/x\" -f \"$z\"", "a|~$z~|~$z~/x"),
        ] {
            let found = script(given);
            assert!(!found.contains("unpacks"), "{given}: {found}");
            assert!(found.ends_with(&format!("; {wanted}")), "{given}: {found}");
        }
        assert!(script("--unp x -f y").contains("; unpacks; "));
        // Nobody knows how many it is that are handed on.
        let more = goes("set -- $z a; f() { [ $# -gt 3 ] && last; }; f \"$@\"");
        assert!(
            more.ends_with("last (only where `[ $# -gt 3 ]` succeeds)"),
            "{more}"
        );
        // It can be any of the options.
        assert!(script("$z -f y").contains("; unpacks (only where `$1` is `-u | --unpack`)"));
    }

    #[test]
    fn where_a_script_is_by_then_is_known() {
        let went = |script: &str| {
            let mut known = Variables::new().given(Words::none(), Some(b"/".to_vec()));
            let found = super::read(script.as_bytes(), &mut known, None).0;
            let last = found.last().unwrap().went.clone();
            let went = last.map(|went| String::from_utf8(went).unwrap());
            went.map_or("?".to_string(), |went| went.replace('\0', ""))
        };
        for (script, wanted) in [
            ("a", "/"),
            ("cd /etc; a", "/etc"),
            ("cd /etc/../srv/; cd x; a", "/srv/x"),
            ("(cd /etc); a", "/"),
            ("cd $X; a", "?"),
            ("cd $(mktemp -d); a", "/tmp/$(mktemp -d)"),
            ("d=$(mktemp -d)/x; cd $d/y; a", "/tmp/$(mktemp -d)/x/y"),
            ("d=$(mktemp -d); cd $d; cd /etc; a", "/etc"),
            ("cd /srv/$X; a", "?"),
            ("cd /srv/x.$X; a", "/srv/x.$X"),
            ("cd /srv; cd $X.d; a", "/tmp/$X.d"),
            ("cd /srv; cd x-$X/y$Y; a", "/srv/x-$X/y$Y"),
            ("cd $X/etc; a", "?"),
            ("cd $X/a.$(date +%s)/; a", "?"),
            ("builtin cd /srv; a", "/srv"),
            (
                "cd() { command cd \"$@\" > /dev/null; }; cd /srv; a",
                "/srv",
            ),
            (
                "pushd() { builtin pushd \"$@\"; }; pushd /srv/x.$(date); a",
                "/srv/x.$(date)",
            ),
            ("cd /etc; cd -; a", "?"),
            ("b && cd /etc; a", "?"),
        ] {
            assert_eq!(went(script), wanted, "{script}");
        }
    }

    /// What costs too much for each word is gone through for any word, and
    /// nothing that it does is left out: neither by the calls behind that nor
    /// where something else that it asks for is another one by then.
    #[test]
    fn what_is_done_very_often_is_told_once_for_all() {
        const OFTEN: usize = 3000;
        let each = |line: &str| -> String {
            let one = |at: usize| line.replace('%', &at.to_string());
            (0..OFTEN).map(one).collect::<Vec<_>>().join("\n")
        };
        let words = each("w%").replace('\n', " ");
        for (script, wanted) in [
            (format!("f() {{ a $1; }}\n{}", each("f w%")), "a|~$1~"),
            (format!("f() {{ a $n; }}\n{}", each("n=w%; f")), "a|~$n~"),
            (format!("for i in {words}; do a $i; done"), "a|~$i~"),
            (
                format!("i=0; while [ $i -lt 60 ]; do for j in {words}; do a $i $j; done; i=$((i+1)); done"),
                "a|~$i~|~$j~",
            ),
            // What is set in there is something that nobody knows, too.
            (format!("f() {{ x=$1; }}\n{}\nb $x", each("f w%; a $x")), "b|~$1~"),
            // Another function has the name by now.
            (
                format!("f() {{ g; a $1; }}\ng() {{ :; }}\n{}\ng() {{ last; }}\nf x", each("f w%")),
                "last",
            ),
            // What it says is not what it said another time.
            (
                format!("f() {{ a; echo $1; }}\n{}\nf root: | b", each("f w%")),
                "f|~$@~ | b",
            ),
        ] {
            let (found, is_whole) =
                super::read(script.as_bytes(), &mut Variables::new(), None);
            let shown = &script[..script.len().min(60)];
            assert!(is_whole, "{shown}");
            assert!(found.len() < 6 * OFTEN, "{shown}: {}", found.len());
            let one = |command: &Command| match command.open.is_empty() {
                true => text(&command.words),
                false => text(&command.open),
            };
            let all: Vec<String> = found.iter().map(one).collect();
            let has = |line: &str| all.iter().any(|own| own == line);
            assert!(wanted.split(" | ").all(has), "{shown}: {:?}", all.last());
        }
        // It may have ended in there.
        let script = format!(
            "f() {{ [ $1 = w7000 ] && exit; a $1; }}\n{}\nlast",
            each("f w%")
        );
        let only = last(&script).only.unwrap_or_default();
        assert!(only.contains("fails"), "{only}");
    }

    #[test]
    fn what_is_joined_by_a_pipe_belongs_together() {
        let found = commands(b"a | b; c && d | e | f\n", &mut Variables::new());
        let pipes: Vec<usize> = found.iter().map(|command| command.pipe).collect();
        assert_eq!(pipes[0], pipes[1]);
        assert_ne!(pipes[1], pipes[2]);
        assert_ne!(pipes[2], pipes[3]);
        assert_eq!((pipes[3], pipes[4]), (pipes[4], pipes[5]));
    }

    #[test]
    fn any_bytes_are_read_to_the_end() {
        let mut state = 1u32;
        let letters = b"$(){}`'\"\\|&;<>\n #=acsein[]*-\xff\0";
        for _ in 0..20_000 {
            let script: Vec<u8> = (0..24)
                .map(|_| {
                    state = state.wrapping_mul(1_103_515_245).wrapping_add(12345);
                    letters[(state >> 16) as usize % letters.len()]
                })
                .collect();
            commands(&script, &mut Variables::new());
        }
        // A value that grows without end.
        let doubled = [&b"a=xxxxxxxx\n"[..], &b"a=$a$a\n".repeat(200), b"run $a\n"].concat();
        let (found, whole) = super::read(&doubled, &mut Variables::new(), None);
        assert!(!whole && found.len() == 1);
        // Deeper than anybody writes: that not all was read is told.
        assert!(!super::read(&b"$(".repeat(10_000), &mut Variables::new(), None).1);
    }
}
