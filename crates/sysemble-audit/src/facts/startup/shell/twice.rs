//! What a script does again and again, word for word.
//!
//! A function that is called in a hundred places has a hundred times the same
//! commands, and whoever looks at a system's start would look at each of them.
//! Of those that are the same in all, with why they may not be run and with all
//! that they are joined to, the first and the last one are kept: the first one
//! shows that something is done and what comes after it, the last one what is
//! left in the end.

use std::collections::{HashMap, HashSet};

use super::{Command, Joint};

/// Commands as they belong together.
enum Node {
    One(Box<Command>),
    List(Vec<Item>),
    /// What it puts out is a word of the command behind it: `$(…)`.
    Word(Vec<Item>),
}

struct Item {
    /// What it reads from the one in front of it, or what that one goes to.
    joint: Option<Joint>,
    node: Node,
}

/// Puts what stands in brackets into one of these.
fn items(commands: Vec<Command>) -> Vec<Item> {
    // The lists that are open, each with how it is joined and whether it is a
    // word.
    let mut open: Vec<(Option<Joint>, bool, Vec<Item>)> = vec![(None, false, Vec::new())];
    let close = |open: &mut Vec<(Option<Joint>, bool, Vec<Item>)>| {
        if let Some((joint, is_word, own)) = open.pop() {
            let node = if is_word {
                Node::Word(own)
            } else {
                Node::List(own)
            };
            if let Some(outer) = open.last_mut() {
                outer.2.push(Item { joint, node });
            }
        }
    };
    for mut command in commands {
        let before = std::mem::take(&mut command.before);
        let after = std::mem::take(&mut command.after);
        let mut joint = None;
        for one in before {
            match one {
                Joint::Pipe | Joint::Into => joint = Some(one),
                Joint::List | Joint::Word => {
                    open.push((joint.take(), one == Joint::Word, Vec::new()));
                }
            }
        }
        let node = Node::One(Box::new(command));
        open.last_mut().unwrap().2.push(Item { joint, node });
        for _ in after {
            if open.len() > 1 {
                close(&mut open);
            }
        }
    }
    while open.len() > 1 {
        close(&mut open);
    }
    open.pop().unwrap_or_default().2
}

/// The parts that stand by themselves: a command, or a pipe with all that is in
/// it. A list whose text nobody reads is taken apart, and so is one whose text
/// is only a word.
fn parts(all: Vec<Item>, found: &mut Vec<Vec<Command>>) {
    let mut chain: Vec<Item> = Vec::new();
    for item in all {
        if let Node::Word(own) = item.node {
            parts(own, found);
            continue;
        }
        if item.joint.is_none() {
            say(std::mem::take(&mut chain), found);
        }
        chain.push(item);
    }
    say(chain, found);
}

/// One of them.
fn say(chain: Vec<Item>, found: &mut Vec<Vec<Command>>) {
    let is_alone = chain.len() == 1;
    let mut part = Vec::new();
    for item in chain {
        match item.node {
            Node::List(own) if is_alone => return parts(own, found),
            node => write(Item { node, ..item }, &mut part, found),
        }
    }
    found.extend((!part.is_empty()).then_some(part));
}

/// The commands of something that is joined, with its joints: but for those that
/// make a word of it.
fn write(item: Item, part: &mut Vec<Command>, found: &mut Vec<Vec<Command>>) {
    let begin = part.len();
    match item.node {
        Node::One(command) => part.push(*command),
        Node::Word(own) => return parts(own, found),
        Node::List(own) => {
            own.into_iter().for_each(|item| write(item, part, found));
            if begin < part.len() {
                part[begin].before.insert(0, Joint::List);
                part.last_mut().unwrap().after.push(Joint::List);
            }
        }
    }
    if let Some((joint, first)) = item.joint.zip(part.get_mut(begin)) {
        first.before.insert(0, joint);
    }
}

/// The same commands without those that are said twice before and behind them.
pub(crate) fn first_and_last(commands: Vec<Command>) -> Vec<Command> {
    let mut found = Vec::new();
    parts(items(commands), &mut found);
    // Which commands are one pipe says a number: the same in every one of them.
    let mut most = 0;
    let mut numbers = Vec::with_capacity(found.len());
    for part in &mut found {
        let least = part.iter().map(|command| command.pipe).min().unwrap_or(0);
        part.iter_mut().for_each(|command| command.pipe -= least);
        numbers.push(most);
        most += 1 + part.iter().map(|command| command.pipe).max().unwrap_or(0);
    }
    let mut last: HashMap<&[Command], usize> = HashMap::with_capacity(found.len());
    for (index, part) in found.iter().enumerate() {
        last.insert(part, index);
    }
    let mut seen: HashSet<&[Command]> = HashSet::with_capacity(last.len());
    let is_kept = found.iter().enumerate().map(|(index, part)| {
        let is_the_last = last.get(&part[..]) == Some(&index);
        seen.insert(part) || is_the_last
    });
    let is_kept: Vec<bool> = is_kept.collect();
    let kept = found.into_iter().zip(numbers).zip(is_kept);
    let kept = kept.filter(|(_, is_kept)| *is_kept);
    let kept = kept.flat_map(|((part, number), _)| {
        part.into_iter().map(move |command| Command {
            pipe: command.pipe + number,
            ..command
        })
    });
    kept.collect()
}

#[cfg(test)]
mod tests {
    use super::super::{read, Variables};
    use super::*;

    fn all(script: &str) -> Vec<Command> {
        read(script.as_bytes(), &mut Variables::new(), None).0
    }

    /// The words of each command that is left, and in front of it the number of
    /// the pipe that it is in, counted from the first one.
    fn left(script: &str) -> Vec<String> {
        let mut numbers: Vec<usize> = Vec::new();
        let line = |command: Command| {
            let at = numbers.iter().position(|own| *own == command.pipe);
            let at = at.unwrap_or_else(|| {
                numbers.push(command.pipe);
                numbers.len() - 1
            });
            let to: Vec<String> = command
                .to
                .iter()
                .map(|to| format!(" > {}", String::from_utf8_lossy(to)))
                .collect();
            let words = String::from_utf8_lossy(&command.words.join(&b' ')).into_owned();
            format!("{at}: {words}{}", to.concat())
        };
        first_and_last(all(script)).into_iter().map(line).collect()
    }

    #[test]
    fn of_what_is_said_often_the_first_and_the_last_are_left() {
        let five = "a\n".repeat(5);
        assert_eq!(left(&five), ["0: a", "1: a"]);
        assert_eq!(left("a"), ["0: a"]);
        assert_eq!(left("a\nb\na\nb\na\nb"), ["0: a", "1: b", "2: a", "3: b"]);
        // What is there in the end is what it was: `f` has a 1 in it.
        assert_eq!(
            left("echo 1 > f\necho 2 > f\necho 1 > f\necho 2 > f\necho 1 > f"),
            [
                "0: echo 1 > f",
                "1: echo 2 > f",
                "2: echo 2 > f",
                "3: echo 1 > f"
            ]
        );
        // Another reason, another file or another place is another command.
        for script in [
            "a\nb && a\nc && a",
            "a > x\na > y\na > z",
            "cd /x; a; cd /y; a; cd /z; a",
        ] {
            let own = left(script);
            let of_a = own.iter().filter(|line| line.contains(": a")).count();
            assert_eq!(of_a, 3, "{script}: {own:?}");
        }
    }

    /// What reads from another one stays with it, whatever else is the same.
    #[test]
    fn a_pipe_is_left_whole_or_not_at_all() {
        let four = |line: &str| format!("{line}\n").repeat(4);
        assert_eq!(left(&four("a | b")), ["0: a", "0: b", "1: a", "1: b"]);
        assert_eq!(
            left("x | sh\na\ny | sh\na\nx | sh\na\nx | sh"),
            ["0: x", "0: sh", "1: a", "2: y", "2: sh", "3: a", "4: x", "4: sh"]
        );
        // `a` alone comes four times, but not each time by itself.
        let script = "a\na\na | b\n{ a; c; } | b\na";
        assert_eq!(left(script).len(), 7, "{:?}", left(script));
        let script = four("{ a; a; a; b; } | sh");
        assert_eq!(left(&script).len(), 10);
        let script = four("{ a; a; a; } > /etc/x");
        let own = left(&script);
        assert_eq!(
            own.iter().filter(|line| line.ends_with(": a")).count(),
            6,
            "{own:?}"
        );
        assert!(own.last().unwrap().ends_with("> /etc/x"), "{own:?}");
        // What is only a word of one of them stands by itself, in front of them.
        let script = four("a | b $(c)");
        assert_eq!(
            left(&script),
            ["0: c", "1: a", "1: b", "2: c", "3: a", "3: b"]
        );
    }

    /// A list whose text nobody reads says no more than its commands.
    #[test]
    fn lists_are_taken_apart() {
        let body = "f() { a; b; }\n";
        assert_eq!(
            left(&format!("{body}{}", "f\n".repeat(9))),
            ["0: a", "1: b", "2: a", "3: b"]
        );
        let loops = "for i in 1 2 3 4 5; do a; done\nfor i in 1 2 3; do a; done\n";
        assert_eq!(left(loops), ["0: a", "1: a"]);
        // The brackets go, and those of what is still read stay.
        let own = first_and_last(all("{ a; { b; }; }\n{ c; d; } | e"));
        let joints: Vec<(usize, usize)> = own
            .iter()
            .map(|command| (command.before.len(), command.after.len()))
            .collect();
        assert_eq!(joints, [(0, 0), (0, 0), (1, 0), (0, 1), (1, 0)]);
    }
}
