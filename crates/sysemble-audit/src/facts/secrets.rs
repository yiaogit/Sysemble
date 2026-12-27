//! What every copy of an image would share and must not: private keys, what a
//! machine is known by, and what somebody typed.

use super::kernel::UBOOT;
use super::search::Word;
use crate::text::from_base64;
use crate::tree::{split, within, Meta};

fn position(bytes: &[u8], what: &[u8]) -> Option<usize> {
    bytes.windows(what.len()).position(|window| window == what)
}

/// The kind of private key in a file, or in a part of one; `first` says that
/// it is the part it begins with. A text that only speaks of keys has the
/// heading too, but no key below it.
pub(crate) fn private_key(path: &[u8], bytes: &[u8], first: bool) -> Option<&'static str> {
    if let Some(kind) = pem(bytes) {
        return Some(kind);
    }
    if pem_in_base64(bytes) {
        return Some("a private key (written in base64)");
    }
    const AGE: Word = Word::new(b"AGE-SECRET-KEY-1");
    let mut from = 0;
    while let Some(at) = AGE.find(bytes, from) {
        from = at + 16;
        let letters = bytes[from..].iter();
        if letters.take_while(|b| b.is_ascii_alphanumeric()).count() >= 40 {
            return Some("a private key (age)");
        }
    }
    let (directory, name) = split(path);
    let ends = |end: &[u8]| name.ends_with(end);
    // Each program that sets WireGuard up has a name of its own for it. One of them
    // takes every file in its directory: a file there can still be another one's.
    let connections = directory.ends_with(b"/system-connections");
    let is_yaml = ends(b".yaml") || ends(b".yml");
    let by_whom: [(bool, &[&[u8]]); 4] = [
        (ends(b".conf") || ends(b".netdev"), &[b"PrivateKey"]),
        (ends(b".nmconnection") || connections, &[b"private-key"]),
        (
            is_yaml && position(bytes, b"wireguard").is_some(),
            &[b"key", b"private"],
        ),
        // OpenWrt's.
        (path == b"/etc/config/network", &[b"private_key"]),
    ];
    let named = by_whom.iter().filter(|(is_its_own, _)| *is_its_own);
    let named: Vec<&[u8]> = named.flat_map(|(_, names)| names.iter().copied()).collect();
    // By itself such a line looks like a public one: `wg genkey > privatekey`.
    let is_called_one = position(name, b"priv").is_some() || ends(b".key");
    let is_alone = first && directory == b"/etc/wireguard" && is_called_one;
    if !named.is_empty() && wireguard(bytes, &named) || is_alone && is_one_of_wireguard(bytes) {
        return Some("a private key (WireGuard)");
    }
    let json = ends(b".json") || ends(b".jwk") || ends(b".jwks");
    if json && jwk(bytes) {
        return Some("a private key (JWK)");
    }
    // The mark of a wrapped private key among the parts of a PKCS #12 file.
    const WRAPPED: Word = Word::new(&[
        0x06, 0x0b, 0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x0c, 0x0a, 0x01, 0x02,
    ]);
    let is_one = ends(b".p12") || ends(b".pfx") || first && begins_like_pkcs12(bytes);
    if is_one && WRAPPED.is_in(bytes) {
        return Some("a private key (PKCS #12)");
    }
    if !first {
        return None;
    }
    if let Some(kind) = in_a_store_of_java(bytes) {
        return Some(kind);
    }
    if bytes.starts_with(b"PuTTY-User-Key-File-") {
        return Some("a private SSH key (PuTTY)");
    }
    if bytes.starts_with(b"== ed25519v1-secret: type0 ==") && bytes.len() > 64 {
        return Some("a private key (Tor)");
    }
    if name.starts_with(b"dropbear_") && ends(b"_host_key") && bytes.len() > 32 {
        return Some("the private key of an SSH server (Dropbear)");
    }
    if directory.ends_with(b"/private-keys-v1.d") && ends(b".key") {
        let has = |word: &[u8]| position(bytes, word).is_some();
        // The key itself is on a card, and here is only which one.
        if has(b"shadowed-private-key") {
            return None;
        }
        return Some(match has(b"protected-private-key") {
            true => "a private key behind a password (GnuPG)",
            false => "a private key (GnuPG)",
        });
    }
    if ends(b".keytab") && bytes.starts_with(&[5, 2]) && bytes.len() > 16 {
        return Some("the key of a Kerberos service");
    }
    let der = [&b".key"[..], b".der", b".priv", b".pk8"];
    let found = der.iter().any(|end| ends(end)) && der_key(bytes);
    found.then_some("a private key (DER)")
}

/// A sequence that begins with the version 3 and another sequence. Java makes
/// its stores so today, and calls them `.keystore`, `.jks` or anything.
fn begins_like_pkcs12(bytes: &[u8]) -> bool {
    let inside = match bytes {
        [0x30, 0x83, _, _, _, inside @ ..] | [0x30, 0x82, _, _, inside @ ..] => inside,
        [0x30, 0x81, _, inside @ ..] | [0x30, 0x80, inside @ ..] => inside,
        _ => return false,
    };
    inside.starts_with(&[0x02, 0x01, 0x03, 0x30])
}

/// The older stores of Java, JKS and JCEKS: a mark, a version, how many entries
/// there are, and for each what it is, its name and when it was made. Those that
/// only say whom the system trusts have nothing but certificates in them.
fn in_a_store_of_java(bytes: &[u8]) -> Option<&'static str> {
    let part = |at: usize, length: usize| bytes.get(at..at.checked_add(length)?);
    let long = |at: usize| Some(u32::from_be_bytes(part(at, 4)?.try_into().ok()?));
    // A text or a certificate says first how long it is.
    let behind_text = |at: usize| {
        let length = u16::from_be_bytes(part(at, 2)?.try_into().ok()?);
        Some(at + 2 + usize::from(length))
    };
    let behind = |at: usize| (at + 4).checked_add(long(at)? as usize);
    if !matches!(long(0)?, 0xfeed_feed | 0xcece_cece) || !matches!(long(4)?, 1 | 2) {
        return None;
    }
    let mut at = 12;
    for _ in 0..long(8)? {
        match long(at)? {
            1 => return Some("a private key (in a store of Java)"),
            3 => return Some("a secret key (in a store of Java)"),
            2 => {}
            _ => return None,
        }
        at = behind_text(at + 4)? + 8;
        if long(4)? == 2 {
            at = behind_text(at)?;
        }
        at = behind(at)?;
    }
    None
}

/// `-----BEGIN … PRIVATE KEY-----` with a key below it.
fn pem(bytes: &[u8]) -> Option<&'static str> {
    const BEGIN: Word = Word::new(b"-----BEGIN ");
    let mut from = 0;
    while let Some(at) = BEGIN.find(bytes, from) {
        let start = at + 11;
        from = start;
        let rest = &bytes[start..];
        let line = &rest[..rest.len().min(48)];
        let Some(end) = position(line, b"-----") else {
            continue;
        };
        let kind = &line[..end];
        if !kind.ends_with(b"PRIVATE KEY") && !kind.ends_with(b"PRIVATE KEY BLOCK") {
            continue;
        }
        let below = &rest[end + 5..];
        let Some(letters) = key_follows(below) else {
            continue;
        };
        if !is_one(kind, below, letters) {
            continue;
        }
        return Some(match kind {
            b"OPENSSH PRIVATE KEY" if is_locked_by_ssh(below) => {
                "a private SSH key behind a password"
            }
            b"OPENSSH PRIVATE KEY" => "a private SSH key",
            b"PGP PRIVATE KEY BLOCK" => "a private key (OpenPGP)",
            b"ENCRYPTED PRIVATE KEY" => "a private key behind a password",
            _ if is_locked_by_openssl(below) => "a private key behind a password",
            _ => "a private key",
        });
    }
    None
}

/// No key is longer than this, with all that is written around it.
const LONG: usize = 24 * 1024;

/// Whether the letters below the heading are a key of this kind: they begin as
/// one does, and go on as far as it says itself. A page that shows what somebody
/// gets back has the heading as well, and other letters below it: a certificate,
/// a key with a word written over it, or the first line of one and `[...]`.
fn is_one(kind: &[u8], below: &[u8], first: &[u8]) -> bool {
    let is_locked = is_locked_by_openssl(below);
    let of_ssh = kind == b"OPENSSH PRIVATE KEY";
    let begins = from_base64(first);
    let begins_like_one = match kind {
        _ if of_ssh => begins.starts_with(SSH_MARK),
        b"ENCRYPTED PRIVATE KEY" => inside_of(&begins).is_some_and(|its| its[..1] == [0x30]),
        b"PRIVATE KEY" | b"RSA PRIVATE KEY" | b"EC PRIVATE KEY" | b"DSA PRIVATE KEY" => {
            is_locked || der_key(&begins)
        }
        // Nobody can say how one of these begins, or where it ends.
        _ => return true,
    };
    if !begins_like_one {
        return false;
    }
    let below = &below[..below.len().min(LONG)];
    let Some(letters) = letters_to_the_end(below) else {
        // It can go on where this part of the file ends.
        return below.len() < LONG;
    };
    let bytes = from_base64(&letters);
    match is_locked {
        _ if of_ssh => is_all_of_ssh(&bytes),
        // The smallest one there is has more, and which one it is nobody sees.
        true => bytes.len() >= 96,
        false => is_all_of_der(&bytes),
    }
}

/// The letters of a key up to the end that is written below it, without what
/// stands between them: line ends, quotes, the signs of a comment, and words that
/// are too short to be a line of it.
fn letters_to_the_end(below: &[u8]) -> Option<Vec<u8>> {
    const SHORT: usize = 16;
    let mut rest = &below[..position(below, b"-----END")?];
    let mut all = Vec::new();
    while !rest.is_empty() {
        let letters = letters_at(rest);
        if letters >= SHORT {
            all.extend_from_slice(&rest[..letters]);
        }
        // A line end can be written as two letters.
        let is_end = rest.starts_with(b"\\n") || rest.starts_with(b"\\r");
        rest = &rest[letters.max(1 + usize::from(is_end))..];
    }
    Some(all)
}

/// So much can be missing where the last line of a key is a short one.
const LAST_LINE: usize = 12;

/// What `ssh-keygen` writes says of each part how long it is: the cipher, what
/// makes a key of a password and how, the public halves, the private ones.
fn is_all_of_ssh(bytes: &[u8]) -> bool {
    let long = |at: usize| {
        let four = bytes.get(at..at.checked_add(4)?)?;
        Some(u32::from_be_bytes(four.try_into().ok()?) as usize)
    };
    let behind = |at: usize| at.checked_add(4)?.checked_add(long(at)?);
    let whole = || {
        let at = behind(behind(behind(SSH_MARK.len())?)?)?;
        let keys = long(at)?.min(1000);
        (0..=keys).try_fold(at + 4, |at, _| behind(at))
    };
    whole().is_some_and(|end| end <= bytes.len() + LAST_LINE)
}

/// Numbers, texts and lists in a list, one behind the other up to its end: each
/// says how long it is.
fn is_all_of_der(bytes: &[u8]) -> bool {
    /// Where what stands here begins, and where it ends.
    fn its(bytes: &[u8], at: usize) -> Option<(usize, usize)> {
        let length = usize::from(*bytes.get(at + 1)?);
        let from = at + 2;
        if length < 0x80 {
            return Some((from, from + length));
        }
        let more = length & 0x7f;
        let digits = bytes.get(from..from + more)?;
        let length = digits
            .iter()
            .take(5)
            .fold(0, |all, digit| all << 8 | usize::from(*digit));
        (1..=4)
            .contains(&more)
            .then_some((from + more, from + more + length))
    }
    let Some((mut at, end)) = its(bytes, 0).filter(|_| bytes[0] == 0x30) else {
        return false;
    };
    if end > bytes.len() + LAST_LINE {
        return false;
    }
    while at < end.min(bytes.len()) {
        let is_known = matches!(bytes[at], 0x02 | 0x04 | 0x30 | 0xa0 | 0xa1 | 0x81);
        match its(bytes, at) {
            Some((_, next)) if is_known && next <= end => at = next,
            // The last few letters are not there.
            None if is_known => return true,
            _ => return false,
        }
    }
    true
}

/// What an SSH key begins with.
const SSH_MARK: &[u8] = b"openssh-key-v1\0";

/// Whether an SSH key is kept with a cipher: behind its mark, `openssh-key-v1`,
/// stands how that is called, and `none` for a key that is open to read.
fn is_locked_by_ssh(below: &[u8]) -> bool {
    // Both with 64 letters, as far as no letter hangs on what comes next.
    const MARK: &[u8] = b"b3BlbnNzaC1rZXktdjEAAAAA";
    const NONE: &[u8] = b"BG5vbm";
    let behind = behind_a_line_end(below).strip_prefix(MARK);
    behind.is_some_and(|behind| !behind.starts_with(NONE))
}

/// The older form says so in a line above the key.
fn is_locked_by_openssl(below: &[u8]) -> bool {
    let head = &below[..below.len().min(64)];
    position(head, b"Proc-Type: 4,ENCRYPTED").is_some()
}

/// How many letters of a key stand at the beginning.
fn letters_at(rest: &[u8]) -> usize {
    let is_one = |b: &&u8| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'=');
    rest.iter().take_while(is_one).count()
}

/// What can stand in front of a line of a key: the end of the last one in JSON
/// and in source code, with quotes, and the signs of a comment. The first one that
/// fits is the one that it is.
const BETWEEN: [&[u8]; 10] = [
    b"\\n", b"\\r", b"\"", b"'", b"\\", b"+", b"#", b"//", b"*", b">",
];

/// What stands behind the end of a line and what is in front of the next one.
fn behind_a_line_end(mut rest: &[u8]) -> &[u8] {
    loop {
        rest = rest.trim_ascii_start();
        match BETWEEN.iter().find_map(|sign| rest.strip_prefix(*sign)) {
            Some(behind) => rest = behind,
            None => return rest,
        }
    }
}

/// The first line of the letters of a key, where these come next, after line
/// ends and lines such as `Proc-Type: 4,ENCRYPTED`. Nobody writes more of
/// these, or longer ones. A text that shows how a key looks has a line of it,
/// and then three dots.
fn key_follows(mut rest: &[u8]) -> Option<&[u8]> {
    const LINES: usize = 64;
    const LONG: usize = 1024;
    const AND_SO_ON: [&[u8]; 2] = [b"...", "\u{2026}".as_bytes()];
    for _ in 0..LINES {
        rest = behind_a_line_end(rest);
        let letters = letters_at(rest);
        if letters >= 32 {
            let first = &rest[..letters];
            for _ in 0..4 * LINES {
                match letters_at(rest) {
                    0 => break,
                    letters => rest = behind_a_line_end(&rest[letters..]),
                }
            }
            let goes_on = AND_SO_ON.iter().any(|dots| rest.starts_with(dots));
            return (!goes_on).then_some(first);
        }
        let line = &rest[..rest.len().min(LONG)];
        let end = line.iter().position(|b| *b == b'\n');
        // In JSON a line ends with the two letters.
        let written = position(line, b"\\n");
        let end = match (end, written) {
            (Some(end), Some(written)) => end.min(written),
            (end, written) => end.or(written).unwrap_or(line.len()),
        };
        if !line[..end].contains(&b':') {
            return None;
        }
        rest = &rest[end..];
    }
    None
}

/// A key that is written with 64 letters as a whole, with its heading, the way
/// settings keep files: `client-key-data: LS0tLS1CRUdJTi…`. A certificate can
/// come before it.
fn pem_in_base64(bytes: &[u8]) -> bool {
    // `-----BEGIN `, as far as no letter hangs on what comes next.
    const BEGIN: Word = Word::new(b"LS0tLS1CRUdJTi");
    /// Nobody keeps more in one.
    const LONG: usize = 64 * 1024;
    let mut from = 0;
    while let Some(at) = BEGIN.find(bytes, from) {
        let mut rest = &bytes[at..bytes.len().min(at + LONG)];
        let mut letters = Vec::new();
        while let Some((letter, more)) = rest.split_first() {
            rest = match letter {
                // A line end written as two letters.
                b'\\' if matches!(more.first(), Some(b'n' | b'r')) => &more[1..],
                b'+' | b'/' => more,
                _ if letter.is_ascii_alphanumeric() || letter.is_ascii_whitespace() => more,
                _ => break,
            };
            letters.push(*letter);
        }
        if pem(&from_base64(&letters)).is_some() {
            return true;
        }
        from = at + letters.len().max(BEGIN.len());
    }
    false
}

/// `PrivateKey = <44 letters>`, or by another of these names, and in quotes.
fn wireguard(bytes: &[u8], named: &[&[u8]]) -> bool {
    const LENGTH: usize = 44;
    let is_letter = |b: &u8| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/');
    let of_a_name = |b: &u8| b.is_ascii_alphabetic() || matches!(b, b'-' | b'_');
    bytes.split(|b| *b == b'\n').any(|line| {
        let ends = |b: &u8| !b.is_ascii_whitespace() && !b"\"'},".contains(b);
        let line = &line[..line.iter().rposition(ends).map_or(0, |last| last + 1)];
        let Some((before, key)) = line.len().checked_sub(LENGTH).map(|at| line.split_at(at)) else {
            return false;
        };
        let end = before
            .iter()
            .rposition(of_a_name)
            .map_or(0, |last| last + 1);
        let name = &before[..end];
        let begin = name
            .iter()
            .rposition(|b| !of_a_name(b))
            .map_or(0, |at| at + 1);
        end < before.len()
            && key.ends_with(b"=")
            && key[..LENGTH - 1].iter().all(is_letter)
            && named
                .iter()
                .any(|one| name[begin..].eq_ignore_ascii_case(one))
    })
}

/// A whole file with nothing but 32 bytes in it, written with 64 letters.
fn is_one_of_wireguard(bytes: &[u8]) -> bool {
    let line = bytes.trim_ascii();
    let is_letter = |b: &u8| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/');
    line.len() == 44 && line.ends_with(b"=") && line[..43].iter().all(is_letter)
}

/// A key as JSON has it: what kind it is, and the number that only its owner
/// knows. Without that one it is a public key.
fn jwk(bytes: &[u8]) -> bool {
    const KIND: Word = Word::new(b"\"kty\"");
    const NUMBER: Word = Word::new(b"\"d\"");
    let mut from = 0;
    while let Some(at) = NUMBER.find(bytes, from) {
        from = at + NUMBER.len();
        let rest = bytes[from..].trim_ascii_start();
        let rest = rest
            .strip_prefix(b":")
            .unwrap_or_default()
            .trim_ascii_start();
        let letters = rest.strip_prefix(b"\"").unwrap_or_default().iter();
        let letters = letters.take_while(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'));
        if letters.count() >= 40 && KIND.is_in(bytes) {
            return true;
        }
    }
    false
}

/// What is in a sequence, the first of all things in the binary form of a key.
fn inside_of(bytes: &[u8]) -> Option<&[u8]> {
    let inside = match bytes {
        [0x30, 0x82, _, _, inside @ ..] | [0x30, 0x81, _, inside @ ..] => inside,
        [0x30, length, inside @ ..] if *length < 0x80 => inside,
        _ => return None,
    };
    (!inside.is_empty()).then_some(inside)
}

/// A sequence that begins with a version, as private keys do and certificates
/// and public keys do not.
fn der_key(bytes: &[u8]) -> bool {
    // Version 0, then the kind of key or its first number; version 1 for one
    // over a curve, and for one that has its public half with it.
    matches!(
        inside_of(bytes),
        Some([0x02, 0x01, 0x00, 0x30 | 0x02, ..] | [0x02, 0x01, 0x01, 0x04 | 0x30 | 0x02, ..])
    )
}

/// Where it is, what it means for a copy, and whether what is in the file is one.
type Identity = (&'static str, &'static str, fn(&[u8]) -> bool);

/// What a machine is known by, or draws its secrets from. An image has an empty
/// file there, or one that says how to make it at the first start.
pub(crate) const IDENTITIES: &[Identity] = &[
    ("/etc/machine-id", NUMBER, is_machine_number),
    ("/var/lib/dbus/machine-id", NUMBER, is_machine_number),
    ("/etc/hostid", NUMBER, is_there),
    ("/var/lib/systemd/random-seed", SEED, is_there),
    ("/var/lib/urandom/random-seed", SEED, is_there),
    ("/var/lib/seedrng/seed.credit", SEED, is_there),
    ("/var/lib/seedrng/seed.no-credit", SEED, is_there),
    ("/etc/urandom.seed", SEED, is_there),
    (
        "/var/lib/systemd/credential.secret",
        "The key this machine locks its secrets with: every copy of the image would have the same one.",
        is_there,
    ),
    (
        "/var/lib/NetworkManager/secret_key",
        "The key this machine makes its network addresses from: every copy of the image would have the same one.",
        is_there,
    ),
    ("/etc/nvme/hostid", TO_STORAGE, is_machine_number),
    ("/etc/nvme/hostnqn", TO_STORAGE, |says| {
        let at = position(says, b"uuid:");
        at.is_some_and(|at| is_machine_number(&says[at + 5..]))
    }),
    ("/etc/iscsi/initiatorname.iscsi", TO_STORAGE, |says| {
        let value = |line: &[u8]| {
            let value = line.trim_ascii_start().strip_prefix(b"InitiatorName=");
            value.is_some_and(|value| !value.trim_ascii().is_empty())
        };
        says.split(|b| *b == b'\n').any(value)
    }),
    ("/var/lib/dhcpcd/duid", TO_THE_NETWORK, is_there),
    ("/etc/dhcpcd.duid", TO_THE_NETWORK, is_there),
    (
        "/etc/udev/rules.d/70-persistent-net.rules",
        "The network card of one machine by its address: on every copy of the image the card is \
         another one, and does not get the name that the settings of the network go by.",
        names_a_card,
    ),
];

const NUMBER: &str =
    "The number this machine is known by: every copy of the image would have the same one.";
const SEED: &str = "The stored start of its random numbers: every copy of the image would begin \
                    with the same one.";
const TO_STORAGE: &str = "The name by which this machine asks for disks over the network: every \
                          copy of the image would ask for the same ones.";
const TO_THE_NETWORK: &str = "The number by which this machine asks for its addresses: every copy \
                              of the image would ask for the same ones.";

fn is_there(says: &[u8]) -> bool {
    !says.is_empty()
}

/// `ATTR{address}=="52:54:00:12:34:56"`
fn names_a_card(says: &[u8]) -> bool {
    const BY_ADDRESS: &[u8] = b"ATTR{address}==\"";
    let is_address = |text: &[u8]| {
        let mut parts = text.split(|b| *b == b':');
        let is_byte = |part: &[u8]| part.len() == 2 && part.iter().all(u8::is_ascii_hexdigit);
        parts.by_ref().take(6).filter(|part| is_byte(part)).count() == 6 && parts.next().is_none()
    };
    let lines = says.split(|b| *b == b'\n').map(<[u8]>::trim_ascii);
    let mut lines = lines.filter(|line| !line.starts_with(b"#"));
    lines.any(|line| {
        let value = position(line, BY_ADDRESS).map(|at| &line[at + BY_ADDRESS.len()..]);
        value
            .and_then(|value| value.get(..17))
            .is_some_and(is_address)
    })
}

/// A machine number that stands for one: an image has an empty file or
/// `uninitialized` in it, and gets its number at the first start.
pub(crate) fn is_machine_number(bytes: &[u8]) -> bool {
    let text = bytes.trim_ascii();
    text.len() >= 32 && text.iter().all(|b| b.is_ascii_hexdigit() || *b == b'-')
}

/// A file a program keeps what was typed in.
pub(crate) fn is_history(path: &[u8], meta: &Meta) -> bool {
    // By a name that says so with a dot in front, or without one in a directory
    // that a home has for such things.
    const DOTTED: &[&[u8]] = &[
        b".lesshst",
        b".viminfo",
        b".histfile",
        b".zhistory",
        b".history",
    ];
    const PLACES: &[&[u8]] = &[
        b"/.local/state/",
        b"/.local/share/",
        b"/.config/",
        b"/.nano/",
    ];
    const KEPT: &[&[u8]] = &[
        b"history",
        b"history.db",
        b"history.sqlite3",
        b"history.txt",
        b"lesshst",
        b"main.shada",
        b"viminfo",
    ];
    let (_, name) = split(path);
    let ends = |ends: &[&[u8]]| ends.iter().any(|end| name.ends_with(end));
    let dotted = name.starts_with(b".") && ends(&[b"_history", b"-history"]);
    let in_a_home = || PLACES.iter().any(|place| position(path, place).is_some());
    let kept = KEPT.contains(&name) || ends(&[b"_history", b"_history.txt"]);
    meta.is_file()
        && meta.size > 0
        && (DOTTED.contains(&name) || name == b"fish_history" || dotted || kept && in_a_home())
}

/// Whether what a file begins with says that it is compressed: nobody finds a
/// key in it by reading. In a program it stands as it is.
pub(crate) fn is_packed(head: &[u8]) -> bool {
    [
        &[0x1f, 0x8b][..],
        b"\xfd7zXZ\0",
        &[0x28, 0xb5, 0x2f, 0xfd],
        b"BZh",
        &[0x04, 0x22, 0x4d, 0x18],
        &[0x02, 0x21, 0x4c, 0x18],
        &[0x1f, 0x9d],
        b"LZIP",
        b"\x89LZO\0",
        b"\x89PNG",
        &[0xff, 0xd8, 0xff],
    ]
    .iter()
    .any(|start| head.starts_with(start))
        || is_lzma(head)
}

/// Whether something is packed together in a file, and what is in it can be
/// compressed: a zip or a jar, a squashfs, an initial memory disk, which often
/// begins with something for the processor that is not.
pub(crate) fn is_an_archive(head: &[u8]) -> bool {
    let starts = [
        &b"PK\x03\x04"[..],
        b"hsqs",
        b"7z\xbc\xaf\x27\x1c",
        b"070701",
        b"070702",
        // Packages: Debian's, and those of rpm.
        b"!<arch>\ndebian-binary",
        &[0xed, 0xab, 0xee, 0xdb],
        b"ANDROID!",
        b"QFI\xfb",
    ];
    if starts.iter().any(|start| head.starts_with(start)) {
        return true;
    }
    // A kernel that the firmware starts, with its initial memory disk in it.
    let is_for_the_firmware = head.starts_with(b"MZ");
    if is_for_the_firmware && position(head, b".initrd\0").is_some() {
        return true;
    }
    // What U-Boot starts has a head of its own in front.
    let below = head.strip_prefix(UBOOT).and_then(|head| head.get(60..));
    below.is_some_and(|below| is_an_archive(below) || is_packed(below) || is_lzma(below))
}

/// What packs with nothing else than LZMA has no word of its own in front: how
/// it was packed, how much it may keep in mind, and how long it was.
fn is_lzma(head: &[u8]) -> bool {
    let Some((front, long)) = head
        .split_first_chunk::<5>()
        .filter(|(one, _)| one[0] == 0x5d)
    else {
        return false;
    };
    let kept = u32::from_le_bytes([front[1], front[2], front[3], front[4]]);
    // One bit of it, or two beside each other.
    let is_round = kept >= 4096 && (kept >> kept.trailing_zeros()) | 2 == 3;
    let long = long
        .first_chunk::<8>()
        .map(|eight| u64::from_le_bytes(*eight));
    is_round && long.is_some_and(|long| long == u64::MAX || long < 1 << 40)
}

/// Whether somebody's public key for OpenPGP is what a file begins with: a packet
/// for one, its length, and the version. It is a large number, which looks like
/// something encrypted, and is there to be given away.
pub(crate) fn is_a_public_key(head: &[u8]) -> bool {
    matches!(head, [0x98, _, 4 | 6, ..] | [0x99, _, _, 4 | 6, ..])
}

/// How much is looked at to say what a part of a file looks like.
pub(crate) const PART: usize = 2048;

/// Whether each byte is as common as any other here, as in nothing that people
/// or programs write: this was compressed or encrypted, whatever it begins with.
/// By the sum of squares that tells chance from choice: it is about 255 by
/// chance, some more for what is packed badly, and thousands for text, tables and
/// programs.
pub(crate) fn is_like_noise(part: &[u8]) -> bool {
    const MOST: usize = 450;
    if part.len() < PART / 2 {
        return false;
    }
    let mut count = [0usize; 256];
    for byte in part {
        count[usize::from(*byte)] += 1;
    }
    let squares: usize = count.iter().map(|count| count * count).sum();
    squares * 256 / part.len() < MOST + part.len()
}

/// Whether a file is there to be read by people, with examples among it.
pub(crate) fn is_documentation(path: &[u8]) -> bool {
    [
        "/usr/share/doc",
        "/usr/share/man",
        "/usr/share/info",
        "/usr/share/help",
        "/usr/share/gtk-doc",
        "/usr/share/examples",
        "/usr/local/share/doc",
        "/usr/local/share/man",
    ]
    .iter()
    .any(|place| within(path, place.as_bytes()))
}

/// Whether a file is there to try something out with, by a word in the name of its
/// place: `SelfTest/test_rsa.py`, `tests/key.pem`, `testdata`.
pub(crate) fn is_for_tests(path: &[u8]) -> bool {
    const WORDS: &[&[u8]] = &[
        b"test",
        b"tests",
        b"testing",
        b"testdata",
        b"selftest",
        b"selftests",
    ];
    let mut words: Vec<Vec<u8>> = vec![Vec::new()];
    let mut before = b'/';
    for byte in path {
        // `SelfTest` is two words.
        if !byte.is_ascii_alphabetic() || byte.is_ascii_uppercase() && before.is_ascii_lowercase() {
            words.push(Vec::new());
        }
        if byte.is_ascii_alphabetic() {
            words.last_mut().unwrap().push(byte.to_ascii_lowercase());
        }
        before = *byte;
    }
    words.iter().any(|word| WORDS.contains(&&word[..]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_word_in_the_name_says_that_it_is_for_tests() {
        for path in [
            "/usr/lib/python3/dist-packages/x/SelfTest/rsa.py",
            "/usr/lib/python3/dist-packages/x/test_rsa.py",
            "/usr/share/x/tests/key.pem",
            "/usr/share/x/testdata/key.pem",
        ] {
            assert!(is_for_tests(path.as_bytes()), "{path}");
        }
        for path in [
            "/usr/share/latest/key.pem",
            "/usr/lib/contest.py",
            "/usr/lib/attestation",
        ] {
            assert!(!is_for_tests(path.as_bytes()), "{path}");
        }
    }

    /// Written in two parts, so that nothing takes this file for a key.
    fn pem(kind: &str, below: &str) -> Vec<u8> {
        format!(
            "-----BEGIN {kind}{} KEY-----\n{below}\n-----END\n",
            " PRIVATE"
        )
        .replace("BEGIN  ", "BEGIN ")
        .into_bytes()
    }

    fn known(path: &[u8], bytes: &[u8]) -> Option<&'static str> {
        private_key(path, bytes, true)
    }

    /// Letters of nobody's key: `AllLettersAreMadeUpHereForATest!`.
    const KEY: &str = "MC4CAQAwBQYDK2VwBCIEIEFsbExldHRlcnNBcmVNYWRlVXBIZXJlRm9yQVRlc3Qh";

    /// What `ssh-keygen` writes, with this cipher.
    fn of_ssh(cipher: &str) -> String {
        let text = |what: &[u8]| [&(what.len() as u32).to_be_bytes()[..], what].concat();
        let parts = [
            SSH_MARK.to_vec(),
            text(cipher.as_bytes()),
            text(b"none"),
            text(b""),
            1u32.to_be_bytes().to_vec(),
            text(&[7; 51]),
            text(&[9; 136]),
        ];
        crate::rules::tests::in_base64(&parts.concat())
    }

    /// A list of numbers, as keys of RSA are.
    fn of_rsa() -> String {
        let number = |length: usize| [&[2, 0x81, length as u8][..], &vec![0x5a; length]].concat();
        let inside = [&[2, 1, 0][..], &number(200), &[2, 3, 1, 0, 1], &number(200)].concat();
        let head = [&[0x30, 0x82][..], &(inside.len() as u16).to_be_bytes()].concat();
        crate::rules::tests::in_base64(&[head, inside].concat())
    }

    /// In lines of 64 letters.
    fn lines(letters: &str) -> Vec<&str> {
        let lines = letters.as_bytes().chunks(64);
        lines
            .map(|line| std::str::from_utf8(line).unwrap())
            .collect()
    }

    #[test]
    fn a_key_is_known_by_what_is_below_the_heading() {
        let rsa = lines(&of_rsa()).join("\n");
        for (kind, below, says) in [
            ("", KEY.to_string(), "a private key"),
            ("RSA", rsa.clone(), "a private key"),
            (
                "RSA",
                format!("Proc-Type: 4,ENCRYPTED\nDEK-Info: AES-128-CBC,0123\n\n{rsa}"),
                "a private key behind a password",
            ),
            // What `ssh-keygen` makes without a password, and with one.
            ("OPENSSH", of_ssh("none"), "a private SSH key"),
            (
                "OPENSSH",
                of_ssh("aes256-ctr"),
                "a private SSH key behind a password",
            ),
        ] {
            assert_eq!(known(b"/x", &pem(kind, &below)), Some(says), "{kind}");
            // In JSON, and in source code, line by line.
            for end in ["\\n", "\\n\"\n  \"", "\n# ", "\r\n"] {
                let written = String::from_utf8(pem(kind, &below)).unwrap();
                let written = written.replace('\n', end);
                assert!(known(b"/x", written.as_bytes()).is_some(), "{written}");
            }
        }
        let mut behind = b"-----BEGIN CERTIFICATE-----\nMIIB\n-----END CERTIFICATE-----\n".to_vec();
        assert_eq!(known(b"/x.pem", &behind), None);
        behind.extend(pem("", KEY));
        assert!(known(b"/x.pem", &behind).is_some());
        let with_heads = format!("Proc-Type: 4,ENCRYPTED\\nDEK-Info: AES-128-CBC,01\\n\\n{rsa}");
        assert!(known(b"/x.json", &pem("RSA", &with_heads)).is_some());
        // Below the heading is a certificate, or a word is written over a key.
        for (kind, below) in [
            (
                "RSA",
                "MIICiTCCAfICCQD6m7oRw0uXOjANBgkqhkiG9w0BAQUFADCBiDELMAkGA1UE",
            ),
            (
                "RSA",
                "EXAMPLETCCAfICCQD6m7oRw0uXOjANBgkqhkiG9w0BAQUFADCBiDELMAkGA1U",
            ),
            (
                "",
                "EXAMPLEAAKCAQEAqKvL8xkZEXAMPLEzJt0zL8xkZqKvL8xkZEXAMPLEzJt0zA",
            ),
            ("OPENSSH", KEY),
        ] {
            assert_eq!(known(b"/x.rst", &pem(kind, below)), None, "{kind}: {below}");
        }
        // One that has its public half with it.
        let both = "MFMCAQEwBQYDK2VwBCIEIEFsbExldHRlcnNBcmVNYWRlVXBIZXJlRm9yQVRlc3QhoSMDIQBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUA==";
        assert!(known(b"/x", &pem("", both)).is_some());
        // A program that looks for keys is none.
        assert_eq!(known(b"/x.py", &pem("", "\") in text:")), None);
        // The end of this part of a file can be in the middle of one.
        let whole = pem("RSA", &rsa);
        assert!(known(b"/x", &whole[..120]).is_some());
    }

    /// A page that shows how a key looks has the first line of one, or two, and
    /// some sign that more would come.
    #[test]
    fn the_beginning_of_a_key_is_none() {
        for (kind, letters) in [
            ("RSA", of_rsa()),
            ("", of_rsa()),
            ("OPENSSH", of_ssh("none")),
        ] {
            let lines = lines(&letters);
            for goes_on in [
                "...",
                "    ...",
                "\u{2026}",
                "[...]",
                "<snip>",
                "x",
                "(more lines)",
                "",
                "xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx",
            ] {
                for some in [1, 2] {
                    let below = format!("{}\n{goes_on}", lines[..some].join("\n"));
                    assert_eq!(known(b"/x.md", &pem(kind, &below)), None, "{kind}: {below}");
                }
            }
        }
    }

    #[test]
    fn other_forms_are_known_by_their_names_and_marks() {
        let wireguard = format!("[Interface]\nPrivateKey = {}=\n", "a".repeat(43));
        assert!(known(b"/etc/wireguard/wg0.conf", wireguard.as_bytes()).is_some());
        assert!(known(b"/etc/other", wireguard.as_bytes()).is_none());
        let alone = format!("{}=\n", "a".repeat(43));
        assert!(known(b"/etc/wireguard/privatekey", alone.as_bytes()).is_some());
        assert!(known(b"/etc/wireguard/publickey", alone.as_bytes()).is_none());
        let router = format!(
            "config interface 'wg0'\n\toption private_key '{}='\n",
            "a".repeat(43)
        );
        assert!(known(b"/etc/config/network", router.as_bytes()).is_some());
        let key = [0x30, 0x82, 4, 0xbd, 2, 1, 0, 0x30, 0x0d, 6, 9];
        let certificate = [0x30, 0x82, 4, 0xbd, 0x30, 0x82, 3, 0xa5, 0xa0, 3, 2];
        assert!(known(b"/x/MOK.priv", &key).is_some());
        assert!(known(b"/x/MOK.der", &certificate).is_none());
        assert!(known(
            b"/etc/krb5.keytab",
            &[5, 2, 0, 0, 0, 0x4e, 0, 2, 0, 1, 1, 1, 1, 1, 1, 1, 1]
        )
        .is_some());
    }

    /// Whatever a file begins with: what was compressed or encrypted looks like
    /// chance, and nothing that people or programs write does.
    #[test]
    fn what_is_packed_looks_like_chance() {
        let mut state = 0x1234_5678_9abc_def1_u64;
        let mut chance = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 24) as u8
        };
        let noise: Vec<u8> = (0..PART).map(|_| chance()).collect();
        assert!(is_like_noise(&noise) && is_like_noise(&noise[..PART / 2]));
        // Too little to say it.
        assert!(!is_like_noise(&noise[..PART / 4]));
        let text: Vec<u8> = b"What people write has some letters more often. ".repeat(50);
        let base64: Vec<u8> = noise
            .iter()
            .map(|b| b"ABCDEFGHabcdefgh01234567+/"[*b as usize % 26])
            .collect();
        let numbers: Vec<u8> = (0..PART as u32 / 4)
            .flat_map(|n| (n * 37).to_le_bytes())
            .collect();
        for plain in [
            &text[..PART],
            &base64,
            &numbers,
            &[0; PART][..],
            &[0xff; PART],
        ] {
            assert!(!is_like_noise(plain));
        }
        // LZMA alone says how it was packed; a text can begin with the same sign.
        let head = |kept: u32, long: u64| {
            [
                &[0x5d][..],
                &kept.to_le_bytes(),
                &long.to_le_bytes(),
                &[0; 9],
            ]
            .concat()
        };
        assert!(is_packed(&head(1 << 23, u64::MAX)) && is_packed(&head(3 << 20, 70_000)));
        assert!(!is_packed(&head(12345, 70_000)) && !is_packed(&head(1 << 23, 1 << 50)));
        assert!(!is_packed(b"]\n[x]\na = 1\nb = 2\n"));
        // A kernel for the firmware, with and without a memory disk of its own.
        let kernel = |part: &[u8]| [b"MZ", &[0; 200][..], part, &[0; 40]].concat();
        assert!(is_an_archive(&kernel(b".initrd\0")) && !is_an_archive(&kernel(b".text\0\0\0")));
    }

    /// The stores that Java's `keytool` makes, entry by entry.
    #[test]
    fn a_store_of_java_has_a_key_when_one_of_its_entries_is_one() {
        const JKS: u32 = 0xfeed_feed;
        const JCEKS: u32 = 0xcece_cece;
        let text = |says: &str| [&(says.len() as u16).to_be_bytes()[..], says.as_bytes()].concat();
        let blob =
            |length: usize| [&(length as u32).to_be_bytes()[..], &vec![0x5a; length]].concat();
        let store = |mark: u32, version: u32, kinds: &[u32]| {
            let head = [mark, version, kinds.len() as u32].map(u32::to_be_bytes);
            let mut all = head.concat();
            for kind in kinds {
                all.extend(kind.to_be_bytes());
                all.extend(text("a name"));
                all.extend(1_700_000_000_000_u64.to_be_bytes());
                if *kind == 1 {
                    all.extend(blob(300));
                    all.extend(1_u32.to_be_bytes());
                }
                if version == 2 {
                    all.extend(text("X.509"));
                }
                all.extend(blob(700));
            }
            all.extend([7; 20]);
            all
        };
        for (mark, version, kinds, says) in [
            (JKS, 2, &[1][..], true),
            (JKS, 1, &[2, 2, 1], true),
            (JCEKS, 2, &[2, 1], true),
            // A key for a cipher.
            (JCEKS, 2, &[2, 3], true),
            (JKS, 2, &[2, 2, 2], false),
            (JCEKS, 1, &[2], false),
            (JKS, 2, &[], false),
            (0xfeed_face, 2, &[1], false),
        ] {
            let bytes = store(mark, version, kinds);
            assert_eq!(known(b"/x", &bytes).is_some(), says, "{mark:x} {kinds:?}");
            // Cut off where a certificate is.
            assert!(says || known(b"/x", &bytes[..bytes.len().min(400)]).is_none());
        }
        // The other form there is, under any name.
        let wrapped = [
            0x06, 0x0b, 0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x0c, 0x0a, 0x01, 0x02,
        ];
        let begins = [0x30, 0x82, 4, 0x16, 2, 1, 3, 0x30, 0x82, 3, 0xc0];
        let whole = [&begins[..], &wrapped].concat();
        assert!(known(b"/opt/x/.keystore", &whole).is_some());
        assert!(known(b"/opt/x/.keystore", &begins).is_none());
        assert!(known(b"/usr/lib/libx.so", &wrapped).is_none());
    }

    #[test]
    fn a_key_is_found_in_any_part_of_a_file() {
        let key = "MC4CAQAwBQYDK2VwBCIEIExampleExampleExampleExample";
        assert!(private_key(b"/x", &pem("", key), false).is_some());
        let putty = b"PuTTY-User-Key-File-3: ssh-rsa";
        assert!(private_key(b"/x", putty, true).is_some());
        assert!(private_key(b"/x", putty, false).is_none());
        let text = format!("AGE-SECRET-KEY-1 or AGE-SECRET-KEY-1{}", "Q".repeat(58));
        assert!(private_key(b"/x", text.as_bytes(), false).is_some());
        assert!(is_packed(&[0x1f, 0x8b, 8]) && is_packed(b"\xfd7zXZ\0\0"));
        assert!(!is_packed(b"\x7fELF\x02") && !is_packed(b"text") && !is_packed(b""));
        assert!(is_an_archive(b"PK\x03\x04") && !is_an_archive(b"PKG") && !is_an_archive(b""));
    }

    #[test]
    fn a_key_of_gnupg_says_whether_it_has_a_password() {
        let path = b"/root/.gnupg/private-keys-v1.d/AB.key";
        for (says, is) in [
            (&b"(11:private-key(3:rsa"[..], Some("a private key (GnuPG)")),
            (
                b"Key: (protected-private-key (rsa",
                Some("a private key behind a password (GnuPG)"),
            ),
            (b"(20:shadowed-private-key(3:rsa", None),
        ] {
            assert_eq!(known(path, says), is);
        }
    }

    #[test]
    fn an_empty_machine_number_is_none() {
        assert!(is_machine_number(b"0123456789abcdef0123456789abcdef\n"));
        assert!(!is_machine_number(b""));
        assert!(!is_machine_number(b"uninitialized\n"));
    }
}
