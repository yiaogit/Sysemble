//! What stands where a password's hash belongs.

use super::search::Word;

/// How a hash was made, and whether trying out a guess takes long.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Hash {
    pub made_with: String,
    pub slow: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Kept {
    /// Nothing at all: no password is asked for, or the empty one is right.
    Empty,
    /// No password fits. With the hash that would, were the mark in front of
    /// it taken away.
    Locked(Option<Hash>),
    Works(Hash),
    /// No hash of a kind that is known here. `crypt` never answers with such a
    /// text, so no login takes it; somebody may have written the password
    /// itself. What stands there is told to nobody.
    NoHash,
}

/// What stands there without a mark for "no password": the first leads to the
/// shadow file, and some systems have it in that one too.
const NONE: &[&[u8]] = &[b"x", b"NP"];

impl Kept {
    /// Somebody can get in with a password, or without one.
    pub fn opens(&self) -> bool {
        matches!(self, Kept::Empty | Kept::Works(_))
    }

    pub fn hash(&self) -> Option<&Hash> {
        match self {
            Kept::Works(hash) | Kept::Locked(Some(hash)) => Some(hash),
            _ => None,
        }
    }

    pub fn read(field: &[u8]) -> Kept {
        if field.is_empty() {
            return Kept::Empty;
        }
        // `passwd -l` puts a `!` in front and keeps the hash.
        let marks = field
            .iter()
            .take_while(|b| matches!(b, b'!' | b'*'))
            .count();
        // What systemd writes for root until somebody sets a password; it has as
        // many letters as a hash of old.
        if field == b"!unprovisioned" {
            return Kept::Locked(None);
        }
        match (hash(&field[marks..]), marks) {
            (Some(hash), 0) => Kept::Works(hash),
            (None, 0) if !NONE.contains(&field) => Kept::NoHash,
            // Behind a mark tools write words of their own.
            (hash, _) => Kept::Locked(hash),
        }
    }
}

/// The kinds, and what counts as slow, are those of the public manual pages
/// crypt(5) and crypt_gensalt(3) of libxcrypt.
///
/// Where a method lets one choose how much work a guess is, the line is the
/// least that `crypt_gensalt` takes by itself: 5000 rounds of the SHA-2 kinds
/// and of SM3, a cost of 5 for bcrypt. Whoever has less asked for less. Both are
/// the same amount of work, near enough: a line at the cost of 10 that OWASP
/// asks of new bcrypt hashes would refuse some that are harder to try out than
/// the SHA-512 that passes.
///
/// How much work yescrypt and scrypt are is written in a form of their own, and
/// is not read here: the least that `crypt_gensalt` makes of them fills 1 and
/// 32 MiB of memory for each guess.
fn hash(text: &[u8]) -> Option<Hash> {
    let made = |made_with: &str, slow: bool| {
        Some(Hash {
            made_with: made_with.to_string(),
            slow,
        })
    };
    let letters = |text: &[u8]| {
        text.iter()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'/'))
    };
    let Some(rest) = text.strip_prefix(b"$") else {
        // Before there were marks for the kind of hash.
        return match text.len() {
            13 if letters(text) => made("DES", false),
            20 if text[0] == b'_' && letters(&text[1..]) => made("DES", false),
            _ => None,
        };
    };
    let mut parts = rest.split(|b| *b == b'$');
    let id = parts.next()?;
    let next = parts.next()?;
    if next.is_empty() && parts.next().is_none() {
        return None;
    }
    let sha = |name: &str| {
        // 5000 rounds unless it says otherwise.
        let rounds = next
            .strip_prefix(b"rounds=")
            .and_then(|n| std::str::from_utf8(n).ok()?.parse::<u64>().ok());
        match rounds {
            Some(rounds) if rounds < 5000 => {
                made(&format!("only {rounds} rounds of {name}"), false)
            }
            _ => made(name, true),
        }
    };
    match id {
        b"y" => made("yescrypt", true),
        b"gy" => made("gost-yescrypt", true),
        b"sm3y" => made("sm3-yescrypt", true),
        b"7" => made("scrypt", true),
        b"2" | b"2a" | b"2b" | b"2x" | b"2y" => {
            // The number of rounds, as a power of two.
            let cost: u32 = std::str::from_utf8(next).ok()?.parse().ok()?;
            match cost < 5 {
                true => made(&format!("bcrypt at a cost of only {cost}"), false),
                false => made("bcrypt", true),
            }
        }
        b"argon2i" | b"argon2d" | b"argon2id" => made("Argon2", true),
        b"6" => sha("SHA-512"),
        b"5" => sha("SHA-256"),
        b"sm3" => sha("SM3"),
        b"1" | b"apr1" => made("MD5", false),
        b"3" => made("the hash of Windows NT", false),
        b"sha1" => made("SHA-1", false),
        _ if id.starts_with(b"md5") => made("MD5", false),
        // A password can begin like this too.
        _ => None,
    }
}

/// Whether the hash of an account or a group is in a text, in one of the forms
/// that account files have: a line of `passwd`, `shadow`, `gshadow` or
/// `opasswd`, or a record of systemd's.
pub(crate) fn kept_in(text: &[u8]) -> bool {
    text.split(|b| *b == b'\n').any(kept_in_a_line) || kept_in_a_record(text)
}

fn kept_in_a_line(line: &[u8]) -> bool {
    let fields: Vec<&[u8]> = line.trim_ascii().split(|b| *b == b':').collect();
    let number = |field: &[u8]| !field.is_empty() && field.iter().all(u8::is_ascii_digit);
    let has = |field: &[u8]| Kept::read(field).hash().is_some();
    // Before there were marks for the kind any thirteen letters were a hash.
    let marked = |field: &[u8]| field.contains(&b'$') && has(field);
    match fields[..] {
        [name, hash, changed, _, _, _, _, _, _] => {
            !name.is_empty() && (changed.is_empty() || number(changed)) && has(hash)
        }
        [name, hash, uid, gid, _, _, _] => {
            !name.is_empty() && number(uid) && number(gid) && has(hash)
        }
        [name, uid, count, old] if number(uid) && number(count) => {
            !name.is_empty() && old.split(|b| *b == b',').any(marked)
        }
        [name, hash, _, _] => !name.is_empty() && marked(hash),
        _ => false,
    }
}

/// `"hashedPassword": ["$6$…"]`
fn kept_in_a_record(text: &[u8]) -> bool {
    const NAME: Word = Word::new(b"\"hashedPassword\"");
    let mut from = 0;
    while let Some(at) = NAME.find(text, from) {
        from = at + NAME.len();
        let list = text[from..]
            .split(|b| *b == b']')
            .next()
            .unwrap_or_default();
        if list
            .split(|b| *b == b'"')
            .any(|one| Kept::read(one).hash().is_some())
        {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_stands_there_is_told_apart() {
        assert_eq!(Kept::read(b""), Kept::Empty);
        for locked in [
            "*",
            "!",
            "!!",
            "!*",
            "x",
            "*LK*",
            "NP",
            "!a word",
            "!$6$",
            "!unprovisioned",
        ] {
            assert_eq!(
                Kept::read(locked.as_bytes()),
                Kept::Locked(None),
                "{locked}"
            );
        }
        for word in ["a word", "$", "$6$", "$zz$salt$hash", "$2b$xx$salt"] {
            assert_eq!(Kept::read(word.as_bytes()), Kept::NoHash, "{word}");
        }
        for (field, made_with, slow) in [
            (
                "$y$j9T$F5Jx5fExrKuPp53xLKQ..1$X3DX6M94c7o.9agCG9G317",
                "yescrypt",
                true,
            ),
            ("$6$saltsalt$hash", "SHA-512", true),
            ("$6$rounds=656000$salt$hash", "SHA-512", true),
            (
                "$5$rounds=1000$salt$hash",
                "only 1000 rounds of SHA-256",
                false,
            ),
            ("$2b$05$abcdefghijklmnopqrstuu", "bcrypt", true),
            (
                "$2b$04$abcdefghijklmnopqrstuu",
                "bcrypt at a cost of only 4",
                false,
            ),
            ("$sm3$salt$hash", "SM3", true),
            ("$sm3y$j9T$salt$hash", "sm3-yescrypt", true),
            ("$1$salt$hash", "MD5", false),
            ("ab0123456789.", "DES", false),
            ("_J9..rasmBYk8r9AiWNc", "DES", false),
        ] {
            let Kept::Works(hash) = Kept::read(field.as_bytes()) else {
                panic!("{field} works");
            };
            assert_eq!((hash.made_with.as_str(), hash.slow), (made_with, slow));
        }
        // Locked, and still there to be tried out.
        let Kept::Locked(Some(hash)) = Kept::read(b"!$1$salt$hash") else {
            panic!("the hash is still there");
        };
        assert!(!hash.slow);
    }

    #[test]
    fn a_hash_is_known_among_the_fields_of_an_account() {
        const HASH: &str = "$6$saltsalt$hash";
        for line in [
            format!("ann:{HASH}:19000:0:99999:7:::"),
            "ann:!ab0123456789.:19000:0:99999:7:::".to_string(),
            format!("ann:{HASH}:1000:1000:Ann:/home/ann:/bin/sh"),
            format!("staff:!{HASH}::ann"),
            format!("ann:1000:2:{HASH},{HASH}"),
            format!("{{\"hashedPassword\":[\n\"\",\"{HASH}\"]}}"),
        ] {
            assert!(kept_in(format!("# x\n{line}\n").as_bytes()), "{line}");
        }
        for line in [
            "ann:*:19000:0:99999:7:::".to_string(),
            "ann:x:1000:1000:Ann:/home/ann:/bin/sh".to_string(),
            // Thirteen letters are a word here.
            "a:configuration:b:c".to_string(),
            "a:configuration:b:c:d:e:f".to_string(),
            format!("ann:{HASH}"),
            format!("{{\"hashedPassword\":[]}} {HASH}"),
        ] {
            assert!(!kept_in(line.as_bytes()), "{line}");
        }
    }
}
