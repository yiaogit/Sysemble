//! As much of YAML as settings are written in: maps, lists, texts, the same in
//! brackets, and parts that are named (`&x`) and used again (`*x`).

use std::collections::BTreeMap;

/// Things inside of things.
const DEEP: usize = 60;
/// No settings have more in them.
const NODES_MAX: usize = 200_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Node {
    Nothing,
    Text(String),
    List(Vec<Node>),
    Map(Vec<(String, Node)>),
}

impl Node {
    /// It and everything in it.
    fn size(&self) -> usize {
        1 + match self {
            Node::List(all) => all.iter().map(Node::size).sum(),
            Node::Map(all) => all.iter().map(|(_, node)| node.size()).sum(),
            _ => 0,
        }
    }

    pub fn get(&self, key: &str) -> Option<&Node> {
        match self {
            // Of two with one name the later one counts.
            Node::Map(all) => all
                .iter()
                .rev()
                .find(|(own, _)| own == key)
                .map(|(_, node)| node),
            _ => None,
        }
    }

    pub fn text(&self) -> Option<&str> {
        match self {
            Node::Text(text) => Some(text),
            _ => None,
        }
    }

    /// What is in a list, or the one thing where a list may be left out.
    pub fn items(&self) -> &[Node] {
        match self {
            Node::Nothing => &[],
            Node::List(all) => all,
            one => std::slice::from_ref(one),
        }
    }
}

pub(crate) fn read(text: &str) -> Result<Node, &'static str> {
    let lines = text.lines().map(|line| Line {
        indent: line.len() - line.trim_start_matches(' ').len(),
        text: line.trim_start_matches(' ').trim_end(),
    });
    let mut reader = Reader {
        lines: lines.collect(),
        at: 0,
        nodes: 0,
        named: BTreeMap::new(),
    };
    reader.skip();
    if reader
        .lines
        .get(reader.at)
        .is_some_and(|line| line.text == "---")
    {
        reader.at += 1;
    }
    let node = reader.block(0, 0)?;
    reader.skip();
    match reader.lines.get(reader.at) {
        Some(line) if !["...", "---"].contains(&line.text) => Err("it is not written as YAML"),
        _ => Ok(node),
    }
}

#[derive(Clone, Copy)]
struct Line<'t> {
    indent: usize,
    text: &'t str,
}

struct Reader<'t> {
    lines: Vec<Line<'t>>,
    at: usize,
    nodes: usize,
    /// The parts that have a name.
    named: BTreeMap<String, Node>,
}

/// The text without what is said about it: a comment behind it.
fn without_comment(text: &str) -> &str {
    let mut quote = None;
    let mut before = ' ';
    for (at, letter) in text.char_indices() {
        match quote {
            Some(sign) if letter == sign => quote = None,
            Some(_) => {}
            // A sign in the middle of a word is a part of it.
            None if (letter == '"' || letter == '\'') && " [{,:".contains(before) => {
                quote = Some(letter);
            }
            None if letter == '#' && before == ' ' => return text[..at].trim_end(),
            None => {}
        }
        before = letter;
    }
    text
}

/// Where the key of `key: value` ends, and where the value begins.
fn key_of(text: &str) -> Option<(String, &str)> {
    let quoted = text.starts_with('"') || text.starts_with('\'');
    if quoted {
        let (key, rest) = in_quotes(text)?;
        let rest = rest.trim_start().strip_prefix(':')?;
        return (rest.is_empty() || rest.starts_with(' ')).then(|| (key, rest.trim_start()));
    }
    if text.starts_with(['[', '{', '|', '>']) {
        return None;
    }
    let at = match text.find(": ") {
        Some(at) => at,
        None => text.strip_suffix(':')?.len(),
    };
    Some((
        text[..at].trim_end().to_string(),
        text[at + 1..].trim_start(),
    ))
}

/// The text in the quotes at the beginning, and what comes behind them.
fn in_quotes(text: &str) -> Option<(String, &str)> {
    let sign = text.chars().next()?;
    let mut out = String::new();
    let mut letters = text.char_indices().skip(1).peekable();
    while let Some((at, letter)) = letters.next() {
        if letter == sign {
            if sign == '\'' && letters.peek().is_some_and(|(_, next)| *next == '\'') {
                letters.next();
                out.push('\'');
                continue;
            }
            return Some((out, &text[at + 1..]));
        }
        if letter != '\\' || sign == '\'' {
            out.push(letter);
            continue;
        }
        let (_, next) = letters.next()?;
        let digits = match next {
            'x' => 2,
            'u' => 4,
            'U' => 8,
            _ => 0,
        };
        if digits > 0 {
            let number: String = (0..digits)
                .filter_map(|_| letters.next().map(|(_, c)| c))
                .collect();
            out.extend(
                u32::from_str_radix(&number, 16)
                    .ok()
                    .and_then(char::from_u32),
            );
            continue;
        }
        out.push(match next {
            'n' => '\n',
            't' => '\t',
            'r' => '\r',
            '0' => '\0',
            other => other,
        });
    }
    None
}

impl<'t> Reader<'t> {
    fn count(&mut self) -> Result<(), &'static str> {
        self.nodes += 1;
        match self.nodes > NODES_MAX {
            true => Err("it has more in it than is read"),
            false => Ok(()),
        }
    }

    /// The part with this name once more. A few of these can stand for very many
    /// things: all of them are counted.
    fn again(&mut self, name: &str) -> Result<Node, &'static str> {
        let node = self
            .named
            .get(name.trim())
            .ok_or("it speaks of a part that is not there")?;
        let (node, size) = (node.clone(), node.size());
        self.nodes += size;
        self.count()?;
        Ok(node)
    }

    /// Go on to the next line that says something.
    fn skip(&mut self) {
        while let Some(line) = self.lines.get(self.at) {
            if !(line.text.is_empty() || line.text.starts_with('#')) {
                break;
            }
            self.at += 1;
        }
    }

    /// Nobody can say how far to the right a tab leads.
    fn no_tab(line: &Line) -> Result<(), &'static str> {
        match line.text.starts_with('\t') {
            true => Err("it is indented with tabs"),
            false => Ok(()),
        }
    }

    /// What begins on this line and is written at least so far to the right.
    fn block(&mut self, least: usize, deep: usize) -> Result<Node, &'static str> {
        self.count()?;
        if deep > DEEP {
            return Err("it goes deeper than is read");
        }
        self.skip();
        let Some(line) = self.lines.get(self.at).copied() else {
            return Ok(Node::Nothing);
        };
        if line.indent < least || ["---", "..."].contains(&line.text) {
            return Ok(Node::Nothing);
        }
        Self::no_tab(&line)?;
        if line.text == "-" || line.text.starts_with("- ") {
            return self.list(line.indent, deep);
        }
        if key_of(without_comment(line.text)).is_some() {
            return self.map(line.indent, deep);
        }
        self.at += 1;
        self.value(line.text, line.indent, deep)
    }

    fn list(&mut self, indent: usize, deep: usize) -> Result<Node, &'static str> {
        let mut all = Vec::new();
        loop {
            self.skip();
            let Some(line) = self.lines.get(self.at).copied() else {
                break;
            };
            let Some(rest) = line
                .text
                .strip_prefix('-')
                .filter(|_| line.indent == indent)
            else {
                break;
            };
            if !(rest.is_empty() || rest.starts_with(' ')) {
                break;
            }
            let inner = rest.trim_start();
            if inner.is_empty() || inner.starts_with('#') {
                self.at += 1;
                all.push(self.block(indent + 1, deep + 1)?);
                continue;
            }
            let within = indent + 1 + (rest.len() - inner.len());
            let begins = inner.starts_with("- ") || key_of(without_comment(inner)).is_some();
            if begins {
                // The rest of the line is the first one of what is in it.
                self.lines[self.at] = Line {
                    indent: within,
                    text: inner,
                };
                all.push(self.block(within, deep + 1)?);
            } else {
                self.at += 1;
                self.count()?;
                all.push(self.value(inner, indent, deep + 1)?);
            }
        }
        Ok(Node::List(all))
    }

    fn map(&mut self, indent: usize, deep: usize) -> Result<Node, &'static str> {
        let mut all = Vec::new();
        loop {
            self.skip();
            let Some(line) = self.lines.get(self.at).copied() else {
                break;
            };
            if line.indent != indent || ["---", "..."].contains(&line.text) {
                break;
            }
            Self::no_tab(&line)?;
            let Some((key, value)) = key_of(without_comment(line.text)) else {
                return Err("it is not written as YAML");
            };
            self.at += 1;
            self.count()?;
            let node = if value.is_empty() {
                self.skip();
                // A list may stand as far to the left as the key it belongs to.
                let next = self.lines.get(self.at);
                let list = next.is_some_and(|next| {
                    next.indent == indent && (next.text == "-" || next.text.starts_with("- "))
                });
                self.block(if list { indent } else { indent + 1 }, deep + 1)?
            } else {
                self.value(value, indent, deep + 1)?
            };
            match node {
                // `<<: *x` puts all that is in it here; what is said here counts.
                Node::Map(more) if key == "<<" => {
                    all.splice(0..0, more);
                }
                _ if key == "<<" => return Err("it takes a part of itself that is no map"),
                node => all.push((key, node)),
            }
        }
        Ok(Node::Map(all))
    }

    /// A value that begins behind a key or a `-`; `indent` is that of its line.
    fn value(&mut self, text: &'t str, indent: usize, deep: usize) -> Result<Node, &'static str> {
        // `!!binary x`, `&name x`
        if text.starts_with(['!', '&']) {
            let (mark, value) = text.split_once(' ').unwrap_or((text, ""));
            let node = match value.trim_start() {
                "" => self.block(indent + 1, deep + 1)?,
                value => self.value(value, indent, deep + 1)?,
            };
            if let Some(name) = mark.strip_prefix('&') {
                self.nodes += node.size();
                self.named.insert(name.to_string(), node.clone());
                self.count()?;
            }
            return Ok(node);
        }
        match text.chars().next() {
            Some('|' | '>') => Ok(Node::Text(self.whole_text(text, indent))),
            Some('*') => self.again(&without_comment(text)[1..]),
            Some('[' | '{') => {
                let mut whole = without_comment(text).to_string();
                while !is_closed(&whole) {
                    let Some(line) = self.lines.get(self.at) else {
                        return Err("a bracket in it is not closed");
                    };
                    whole.push(' ');
                    whole.push_str(without_comment(line.text));
                    self.at += 1;
                }
                let mut rest = whole.as_str();
                self.flow(&mut rest, deep)
            }
            Some('"' | '\'') => {
                let mut whole = text.to_string();
                loop {
                    if let Some((value, _)) = in_quotes(&whole) {
                        return Ok(Node::Text(value));
                    }
                    let Some(line) = self.lines.get(self.at) else {
                        return Err("a quote in it is not closed");
                    };
                    whole.push(' ');
                    whole.push_str(line.text);
                    self.at += 1;
                }
            }
            _ => {
                let mut whole = without_comment(text).to_string();
                // It may go on further to the right.
                while let Some(line) = self.lines.get(self.at) {
                    if line.indent <= indent || line.text.is_empty() || line.text.starts_with('#') {
                        break;
                    }
                    whole.push(' ');
                    whole.push_str(without_comment(line.text));
                    self.at += 1;
                }
                Ok(match whole.as_str() {
                    "" | "~" | "null" => Node::Nothing,
                    _ => Node::Text(whole),
                })
            }
        }
    }

    /// `|` keeps the lines as they are, `>` puts them behind each other.
    fn whole_text(&mut self, head: &str, indent: usize) -> String {
        let folded = head.starts_with('>');
        let mut out = String::new();
        let mut own = None;
        while let Some(line) = self.lines.get(self.at) {
            if !line.text.is_empty() {
                if line.indent <= indent {
                    break;
                }
                let own = *own.get_or_insert(line.indent);
                out.push_str(&" ".repeat(line.indent.saturating_sub(own)));
                out.push_str(line.text);
            }
            out.push(if folded && !line.text.is_empty() {
                ' '
            } else {
                '\n'
            });
            self.at += 1;
        }
        let end = out.trim_end().len();
        out.truncate(end);
        out.push('\n');
        out
    }

    /// `[a, "b", {c: d}]`
    fn flow(&mut self, rest: &mut &str, deep: usize) -> Result<Node, &'static str> {
        const OPEN: &str = "a bracket in it is not closed";
        self.count()?;
        if deep > DEEP {
            return Err("it goes deeper than is read");
        }
        *rest = rest.trim_start();
        match rest.chars().next().ok_or(OPEN)? {
            '[' => {
                let mut all = Vec::new();
                *rest = &rest[1..];
                loop {
                    *rest = rest.trim_start_matches([' ', ',']);
                    if let Some(behind) = rest.strip_prefix(']') {
                        *rest = behind;
                        return Ok(Node::List(all));
                    }
                    all.push(self.flow(rest, deep + 1)?);
                }
            }
            '{' => {
                let mut all = Vec::new();
                *rest = &rest[1..];
                loop {
                    *rest = rest.trim_start_matches([' ', ',']);
                    if let Some(behind) = rest.strip_prefix('}') {
                        *rest = behind;
                        return Ok(Node::Map(all));
                    }
                    let key = match self.flow(rest, deep + 1)? {
                        Node::Text(key) => key,
                        _ => return Err("it is not written as YAML"),
                    };
                    let behind = rest.trim_start().strip_prefix(':');
                    let value = match behind {
                        Some(behind) => {
                            *rest = behind;
                            self.flow(rest, deep + 1)?
                        }
                        None => Node::Nothing,
                    };
                    all.push((key, value));
                }
            }
            '"' | '\'' => {
                let (text, behind) = in_quotes(rest).ok_or("a quote in it is not closed")?;
                *rest = behind;
                Ok(Node::Text(text))
            }
            '*' => {
                let end = rest.find([',', ']', '}', ' ']).unwrap_or(rest.len());
                let name = rest[1..end].to_string();
                *rest = &rest[end..];
                self.again(&name)
            }
            _ => {
                let ends = |(at, letter): (usize, char)| match letter {
                    ',' | ']' | '}' | '[' | '{' => true,
                    ':' => rest[at + 1..]
                        .chars()
                        .next()
                        .is_none_or(|c| " ,]}\"'[{".contains(c)),
                    _ => false,
                };
                let end = rest
                    .char_indices()
                    .find(|one| ends(*one))
                    .map_or(rest.len(), |(at, _)| at);
                let text = rest[..end].trim_end().to_string();
                if end == 0 {
                    return Err("it is not written as YAML");
                }
                *rest = &rest[end..];
                Ok(Node::Text(text))
            }
        }
    }
}

/// Whether every bracket that is opened is closed again.
fn is_closed(text: &str) -> bool {
    let (mut open, mut quote, mut escaped) = (0i64, None, false);
    for letter in text.chars() {
        match quote {
            Some('"') if escaped => escaped = false,
            Some('"') if letter == '\\' => escaped = true,
            Some(sign) if letter == sign => quote = None,
            Some(_) => {}
            None => match letter {
                '"' | '\'' => quote = Some(letter),
                '[' | '{' => open += 1,
                ']' | '}' => open -= 1,
                _ => {}
            },
        }
    }
    open <= 0 && quote.is_none()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// As JSON, for the eye.
    fn shown(node: &Node) -> String {
        match node {
            Node::Nothing => "null".to_string(),
            Node::Text(text) => format!("{text:?}"),
            Node::List(all) => {
                let all: Vec<String> = all.iter().map(shown).collect();
                format!("[{}]", all.join(","))
            }
            Node::Map(all) => {
                let all: Vec<String> = all
                    .iter()
                    .map(|(k, v)| format!("{k}:{}", shown(v)))
                    .collect();
                format!("{{{}}}", all.join(","))
            }
        }
    }

    #[test]
    fn settings_are_read_as_people_write_them() {
        for (text, wanted) in [
            ("a: b\nc: 'd # e' # f\n", r#"{a:"b",c:"d # e"}"#),
            (
                "a:\n  b: c\n  d:\n    - e\n    - f g\n",
                r#"{a:{b:"c",d:["e","f g"]}}"#,
            ),
            (
                "a:\n- b\n- c: d\n  e: f\n-\n  g: h\n",
                r#"{a:["b",{c:"d",e:"f"},{g:"h"}]}"#,
            ),
            (
                "runcmd:\n - [ls, -l, \"/x y\"]\n - echo a, b\n - - a\n   - b\n",
                r#"{runcmd:[["ls","-l","/x y"],"echo a, b",["a","b"]]}"#,
            ),
            (
                "a: |\n  x\n    y\n\n  z\nb: >-\n  c\n  d\n",
                r#"{a:"x\n  y\n\nz\n",b:"c d\n"}"#,
            ),
            (
                "{\"a\": [{\"b\": true}, \"c\\n\"], \"d\": {}}",
                r#"{a:[{b:"true"},"c\n"],d:{}}"#,
            ),
            (
                "a: [b,\n  c]\nd: ~\ne:\nf: x: y\n",
                r#"{a:["b","c"],d:null,e:null,f:"x: y"}"#,
            ),
            (
                "---\n# x\na: don't\nurl: http://x/y#z\n",
                r#"{a:"don't",url:"http://x/y#z"}"#,
            ),
            ("- a\n- b: c\n", r#"["a",{b:"c"}]"#),
            ("", "null"),
            ("a: b\n c\n", r#"{a:"b c"}"#),
            (
                "a:\n - &x |\n   y\n - &z b\nc: [*x, *z]\nd: &e {f: g}\nh:\n  <<: *e\n  i: j\n",
                r#"{a:["y\n","b"],c:["y\n","b"],d:{f:"g"},h:{f:"g",i:"j"}}"#,
            ),
        ] {
            assert_eq!(
                read(text).map(|node| shown(&node)),
                Ok(wanted.to_string()),
                "{text}"
            );
        }
    }

    #[test]
    fn what_is_not_read_is_told() {
        for text in [
            "a: *b\n",
            "a: [b\n",
            "a: \"b\n",
            "a: b\nnothing\n",
            "<<: x\n",
            "a: b\n\tc: d\n - e\n",
        ] {
            assert!(read(text).is_err(), "{text}: {:?}", read(text));
        }
        assert!(read(&"[".repeat(5000)).is_err());
        // Each one is ten of the one before.
        let mut much = "a0: &a0 x\n".to_string();
        for level in 1..30 {
            let ten = vec![format!("*a{}", level - 1); 10].join(", ");
            much.push_str(&format!("a{level}: &a{level} [{ten}]\n"));
        }
        assert!(read(&much).is_err());
        let mut deep = String::new();
        for level in 0..500 {
            deep.push_str(&format!("{}a:\n", " ".repeat(level)));
        }
        assert!(read(&deep).is_err());
    }

    #[test]
    fn any_text_is_read_to_an_end() {
        let mut state = 7u32;
        let letters = b"ab:- \n[]{}\"'|>#*&!,\\ \t\n  -";
        for _ in 0..20_000 {
            let text: String = (0..40)
                .map(|_| {
                    state = state.wrapping_mul(1_103_515_245).wrapping_add(12345);
                    char::from(letters[(state >> 16) as usize % letters.len()])
                })
                .collect();
            let _ = read(&text);
        }
    }
}
