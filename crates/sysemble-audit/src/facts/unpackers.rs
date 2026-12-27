//! Programs that put files somewhere whose names they are not told: what is in
//! an archive, or at an address.
//!
//! Where these end up goes by their options. `tar -x` fills the directory that
//! it is in, `tar -t` only says what it would put there, `cpio -i --to-stdout`
//! puts everything out, and with `unsquashfs -d /x` it is another directory.

/// The options of one, by its letters and by the longer names.
struct Unpacker {
    name: &'static str,
    /// Without one of these it unpacks nothing; `None` where it always does.
    needs: Option<Options>,
    /// With one of these nothing is put anywhere, or in a file that is named.
    not_with: Options,
    /// Behind one of these stands the directory.
    into: Options,
    /// Letters with a word of their own behind them: what comes next is no
    /// option.
    with_a_word: &'static [u8],
}

type Options = (&'static [u8], &'static [&'static str]);

const TAR: Unpacker = Unpacker {
    name: "tar",
    needs: Some((b"x", &["--extract", "--get"])),
    not_with: (b"tO", &["--list", "--to-stdout"]),
    into: (b"C", &["--directory", "--cd"]),
    with_a_word: b"fCbTXIKNVgHL",
};

/// From their manuals, and BusyBox's own help.
const ALL: &[Unpacker] = &[
    TAR,
    Unpacker {
        name: "bsdtar",
        ..TAR
    },
    Unpacker {
        name: "cpio",
        needs: Some((b"i", &["--extract"])),
        not_with: (b"t", &["--list", "--to-stdout"]),
        into: (b"D", &["--directory"]),
        with_a_word: b"EFHIMORCWD",
    },
    Unpacker {
        name: "unsquashfs",
        needs: None,
        #[rustfmt::skip]
        not_with: (b"", &[
            "-l", "-ll", "-lln", "-lls", "-lc", "-llc", "-s", "-stat", "-cat", "-h", "-help", "-version",
            "-mkfs-time", "-fstime",
        ]),
        into: (b"", &["-d", "-dest"]),
        with_a_word: b"",
    },
    Unpacker {
        name: "unzip",
        needs: None,
        not_with: (b"lptvzZ", &[]),
        into: (b"d", &[]),
        with_a_word: b"dxP",
    },
    Unpacker {
        name: "patch",
        needs: None,
        not_with: (b"ov", &["--output", "--dry-run", "--version"]),
        into: (b"d", &["--directory"]),
        with_a_word: b"dpioBDFVYzr",
    },
    Unpacker {
        name: "wget",
        needs: None,
        not_with: (
            b"OVh",
            &["--output-document", "--spider", "--version", "--help"],
        ),
        into: (b"P", &["--directory-prefix"]),
        with_a_word: b"OPoaiBtTwQeUlADIXR",
    },
    Unpacker {
        name: "curl",
        needs: Some((b"O", &["--remote-name", "--remote-name-all"])),
        not_with: (b"", &[]),
        into: (b"", &["--output-dir"]),
        with_a_word: b"AbcCdDeEFhHKmoPQrtTuUwxXyYz",
    },
    Unpacker {
        name: "tftp",
        needs: Some((b"g", &["--get"])),
        not_with: (b"l", &[]),
        into: (b"", &[]),
        with_a_word: b"lrb",
    },
];

/// The directory that such a program fills.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Fills<'w> {
    None,
    /// The one it is in.
    Here,
    /// The one it is told, as it is written.
    Told(&'w [u8]),
}

/// `words` are those behind the name of the program.
pub(super) fn fills<'w>(program: &[u8], words: &[&'w [u8]]) -> Fills<'w> {
    let Some(one) = ALL.iter().find(|one| one.name.as_bytes() == program) else {
        return Fills::None;
    };
    let mut acts = one.needs.is_none();
    let mut into = None;
    // The first word of `tar` needs no sign in front of its letters.
    let is_bare = one.with_a_word == TAR.with_a_word;
    for (index, word) in words.iter().enumerate() {
        let sign = word.iter().position(|b| *b == b'=');
        let (key, value) = match sign {
            Some(at) => (&word[..at], Some(&word[at + 1..])),
            None => (*word, None),
        };
        let is = |options: &Options| options.1.iter().any(|name| name.as_bytes() == key);
        let next = || words.get(index + 1).copied();
        if one.needs.as_ref().is_some_and(is) {
            acts = true;
            continue;
        }
        if is(&one.not_with) {
            return Fills::None;
        }
        if is(&one.into) {
            into = value.or_else(next);
            continue;
        }
        let letters = match word.strip_prefix(b"-") {
            Some(letters) if !letters.starts_with(b"-") => letters,
            None if is_bare && index == 0 => word,
            _ => continue,
        };
        for (at, letter) in letters.iter().enumerate() {
            acts |= one.needs.is_some_and(|(own, _)| own.contains(letter));
            if one.not_with.0.contains(letter) {
                return Fills::None;
            }
            if one.into.0.contains(letter) {
                let rest = Some(&letters[at + 1..]).filter(|rest| !rest.is_empty());
                into = rest.or_else(next);
            }
            if one.with_a_word.contains(letter) {
                break;
            }
        }
    }
    match into {
        _ if !acts => Fills::None,
        Some(into) => Fills::Told(into),
        None => Fills::Here,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_unpacked_gets_where_the_options_say() {
        for (line, fills_it) in [
            ("tar xzf /x.tgz", Fills::Here),
            ("tar -xzf /x.tgz", Fills::Here),
            ("tar -xf /x.tar -C /srv", Fills::Told(b"/srv")),
            ("tar -C/srv -xf /x.tar", Fills::Told(b"/srv")),
            (
                "tar --extract --file=/x --directory=/srv",
                Fills::Told(b"/srv"),
            ),
            ("tar --directory /srv --get -f /x", Fills::Told(b"/srv")),
            // What it is told is no option: `-f` has the file behind it.
            ("tar -xf/tmp/xOt.tar", Fills::Here),
            ("tar tzf /x.tgz", Fills::None),
            ("tar -xOf /x.tgz etc/passwd", Fills::None),
            ("tar -x --to-stdout -f /x", Fills::None),
            ("tar -czf /x.tgz /etc", Fills::None),
            ("tar -cf - -C /etc .", Fills::None),
            ("cpio -idm", Fills::Here),
            ("cpio -i -d -H newc", Fills::Here),
            ("cpio --extract --make-directories", Fills::Here),
            ("cpio -idmD /srv", Fills::Told(b"/srv")),
            ("cpio -id -Htar", Fills::Here),
            (
                "cpio --extract --verbose --quiet --to-stdout -- a.img",
                Fills::None,
            ),
            ("cpio --extract --verbose --quiet --list", Fills::None),
            ("cpio -it", Fills::None),
            ("cpio -o -H newc", Fills::None),
            ("cpio -pdm /srv", Fills::None),
            ("unsquashfs /x.img", Fills::Here),
            ("unsquashfs -f -d /srv /x.img", Fills::Told(b"/srv")),
            ("unsquashfs -ll /x.img", Fills::None),
            ("unzip -qo /x.zip", Fills::Here),
            ("unzip -qo /x.zip -d /srv", Fills::Told(b"/srv")),
            ("unzip -p /x.zip a", Fills::None),
            ("patch -p1", Fills::Here),
            ("patch -d /srv -p1", Fills::Told(b"/srv")),
            ("wget http://a/b", Fills::Here),
            ("wget -q -P /srv http://a/b", Fills::Told(b"/srv")),
            ("wget -qO- http://a/b", Fills::None),
            ("wget --quiet --output-document - http://a/b", Fills::None),
            ("curl -fsSL http://a/b", Fills::None),
            ("curl -fsSLO http://a/b", Fills::Here),
            ("curl -fsSL -o /srv/b http://a/b", Fills::None),
            (
                "curl --remote-name --output-dir /srv http://a/b",
                Fills::Told(b"/srv"),
            ),
            ("tftp -g -r b a", Fills::Here),
            ("tftp -g -l /srv/b -r b a", Fills::None),
            ("dd if=/x of=/y", Fills::None),
            ("mkdir -p /srv", Fills::None),
        ] {
            let mut words = line.split(' ').map(str::as_bytes);
            let program = words.next().unwrap();
            let words: Vec<&[u8]> = words.collect();
            assert_eq!(fills(program, &words), fills_it, "{line}");
        }
    }
}
