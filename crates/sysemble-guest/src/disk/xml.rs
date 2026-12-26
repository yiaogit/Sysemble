//! As much of XML as OpenSCAP's results need: elements, attributes, text.
//!
//! What is read was written by a program of this machine, and it quotes a
//! disk that came from somebody else. So nothing here takes anything on
//! trust: what is not well formed ends the reading with an error.

use std::borrow::Cow;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Piece<'a> {
    /// The start of an element, by its name without a prefix.
    Open(Tag<'a>),
    /// The end of one; also after an [`Open`](Piece::Open) that is `<a/>`.
    Close(&'a str),
    Text(Cow<'a, str>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tag<'a> {
    pub name: &'a str,
    attributes: &'a str,
}

pub struct Pieces<'a> {
    left: &'a str,
    /// The end of `<a/>`, still to be given.
    end: Option<&'a str>,
}

impl<'a> Pieces<'a> {
    pub fn of(text: &'a str) -> Pieces<'a> {
        Pieces {
            left: text,
            end: None,
        }
    }

    pub fn next(&mut self) -> Result<Option<Piece<'a>>, String> {
        if let Some(name) = self.end.take() {
            return Ok(Some(Piece::Close(name)));
        }
        loop {
            if self.left.is_empty() {
                return Ok(None);
            }
            if !self.left.starts_with('<') {
                let end = self.left.find('<').unwrap_or(self.left.len());
                let (text, left) = self.left.split_at(end);
                self.left = left;
                return Ok(Some(Piece::Text(plain(text))));
            }
            if let Some(rest) = self.left.strip_prefix("<![CDATA[") {
                let (text, left) = rest.split_once("]]>").ok_or("a CDATA has no end")?;
                self.left = left;
                return Ok(Some(Piece::Text(Cow::Borrowed(text))));
            }
            let skipped = [("<!--", "-->"), ("<?", "?>"), ("<!", ">")]
                .iter()
                .find_map(|(start, end)| self.left.strip_prefix(start).map(|rest| (rest, *end)));
            if let Some((rest, end)) = skipped {
                self.left = rest.split_once(end).ok_or("a comment has no end")?.1;
                continue;
            }
            let end = end_of_tag(self.left).ok_or("an element has no end")?;
            let (tag, left) = (&self.left[1..end], &self.left[end + 1..]);
            self.left = left;
            if let Some(name) = tag.strip_prefix('/') {
                return Ok(Some(Piece::Close(local(name.trim()))));
            }
            let (tag, closed) = match tag.strip_suffix('/') {
                Some(tag) => (tag, true),
                None => (tag, false),
            };
            let (name, attributes) = tag
                .split_once(|c: char| c.is_ascii_whitespace())
                .unwrap_or((tag, ""));
            let name = local(name);
            if closed {
                self.end = Some(name);
            }
            return Ok(Some(Piece::Open(Tag { name, attributes })));
        }
    }
}

/// Where the `>` of the element at the start is; one inside quotes is not it.
fn end_of_tag(text: &str) -> Option<usize> {
    let mut quote = None;
    for (at, byte) in text.bytes().enumerate() {
        match (quote, byte) {
            (None, b'"' | b'\'') => quote = Some(byte),
            (None, b'>') => return Some(at),
            (Some(open), _) if open == byte => quote = None,
            _ => {}
        }
    }
    None
}

fn local(name: &str) -> &str {
    name.rsplit(':').next().unwrap_or(name)
}

impl<'a> Tag<'a> {
    /// The attribute called `name`, without a prefix.
    pub fn attribute(&self, name: &str) -> Option<Cow<'a, str>> {
        let mut left = self.attributes.trim_start();
        while let Some((key, rest)) = left.split_once('=') {
            let rest = rest.trim_start();
            let quote = rest.chars().next().filter(|c| matches!(c, '"' | '\''))?;
            let (value, after) = rest[1..].split_once(quote)?;
            if local(key.trim()) == name {
                return Some(plain(value));
            }
            left = after.trim_start();
        }
        None
    }
}

/// Text with its references (`&lt;`, `&#10;`) put in.
fn plain(text: &str) -> Cow<'_, str> {
    if !text.contains('&') {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len());
    let mut left = text;
    while let Some(at) = left.find('&') {
        out.push_str(&left[..at]);
        left = &left[at..];
        let Some(end) = left.find(';').filter(|end| *end <= 10) else {
            out.push('&');
            left = &left[1..];
            continue;
        };
        let number = |digits: &str, base| {
            u32::from_str_radix(digits, base)
                .ok()
                .and_then(char::from_u32)
        };
        let meant = match &left[1..end] {
            "lt" => Some('<'),
            "gt" => Some('>'),
            "amp" => Some('&'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            name => match name.strip_prefix('#') {
                Some(digits) => match digits.strip_prefix('x') {
                    Some(digits) => number(digits, 16),
                    None => number(digits, 10),
                },
                None => None,
            },
        };
        match meant {
            Some(meant) => out.push(meant),
            None => out.push_str(&left[..=end]),
        }
        left = &left[end + 1..];
    }
    out.push_str(left);
    Cow::Owned(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &str) -> Result<Vec<String>, String> {
        let mut pieces = Pieces::of(text);
        let mut out = Vec::new();
        while let Some(piece) = pieces.next()? {
            out.push(match piece {
                Piece::Open(tag) => format!(
                    "<{} {}",
                    tag.name,
                    tag.attribute("id").unwrap_or(Cow::Borrowed("-"))
                ),
                Piece::Close(name) => format!("/{name}"),
                Piece::Text(text) => text.to_string(),
            });
        }
        Ok(out)
    }

    #[test]
    fn elements_attributes_and_text_come_out_plain() {
        let text = concat!(
            "<?xml version=\"1.0\"?><!DOCTYPE x><!-- <no/> -->",
            "<a:b xmlns:a='u' a:id=\"1 &gt; 0 > &#x41;\"><c id='2'/>x &amp;&lt;y&gt; &unknown; & z",
            "<![CDATA[<raw> &amp;]]></a:b>"
        );
        assert_eq!(
            read(text).unwrap(),
            [
                "<b 1 > 0 > A",
                "<c 2",
                "/c",
                "x &<y> &unknown; & z",
                "<raw> &amp;",
                "/b"
            ]
        );
    }

    #[test]
    fn what_ends_too_early_is_an_error_and_never_a_panic() {
        for text in [
            "<a",
            "<a b=\"",
            "<!-- x",
            "<![CDATA[x",
            "<?x",
            "x<a href='>'",
        ] {
            assert!(read(text).is_err(), "{text}");
        }
        let whole = "<a id=\"é&#233;\"><b x='1'/>ü &amp; &#xFFFFFFFF; </a>";
        for end in (0..whole.len()).filter(|end| whole.is_char_boundary(*end)) {
            let _ = read(&whole[..end]);
        }
        let mut pieces = Pieces::of("<a id>x</a>");
        let Some(Piece::Open(tag)) = pieces.next().unwrap() else {
            panic!("an element comes first");
        };
        assert_eq!(tag.attribute("id"), None);
    }
}
