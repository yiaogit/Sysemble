//! What a copy of an image must not carry: every form in which a key is kept,
//! what one machine is known by, and what somebody typed.
//!
//! The forms are written down here from what the programs say that write them;
//! the rule has a list of its own.

use super::draw::Draw;
use super::files::{file, shape, Shape};
use super::soil::Soil;
use super::{at, Examiner, Plan, Questions};
use crate::facts::search::WINDOW;

/// The letters of a private key that is nobody's.
const LETTERS: &str = "MC4CAQAwBQYDK2VwBCIEIEFsbExldHRlcnNBcmVNYWRlVXA";

fn key(kind: &str) -> String {
    let its = match kind {
        "OPENSSH " => of_ssh(),
        _ => in_binary(),
    };
    let letters = base64(&its);
    let lines = letters.as_bytes().chunks(64);
    let lines: Vec<&str> = lines
        .filter_map(|line| std::str::from_utf8(line).ok())
        .collect();
    format!(
        "-----BEGIN {kind}{} KEY-----\n{}\n-----END {kind}{} KEY-----\n",
        "PRIVATE",
        lines.join("\n"),
        "PRIVATE"
    )
}

/// What `ssh-keygen` writes: its mark, no cipher and so nothing about one, how
/// many keys there are, the public half and the private one.
fn of_ssh() -> Vec<u8> {
    let text = |what: &[u8]| [&(what.len() as u32).to_be_bytes()[..], what].concat();
    let public = [text(b"ssh-ed25519"), text(&[0x5a; 32])].concat();
    let private = [
        &[7; 8][..],
        &public,
        &text(&[0x5a; 64]),
        &text(b""),
        &[1, 2, 3, 4, 5],
    ]
    .concat();
    let none = text(b"none");
    [
        &b"openssh-key-v1\0"[..],
        &none,
        &none,
        &text(b""),
        &1_u32.to_be_bytes(),
        &text(&public),
        &text(&private),
    ]
    .concat()
}

/// The same with this in front of each line.
fn indented(by: &str) -> String {
    let key = key("");
    key.lines().map(|line| format!("{by}{line}\n")).collect()
}

fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let of_three = |three: &[u8]| {
        let mut all = [0; 3];
        all[..three.len()].copy_from_slice(three);
        let bits = u32::from_be_bytes([0, all[0], all[1], all[2]]);
        let letter = |n: usize| match n <= three.len() {
            true => char::from(ALPHABET[(bits >> (18 - 6 * n) & 63) as usize]),
            false => '=',
        };
        [letter(0), letter(1), letter(2), letter(3)]
    };
    bytes.chunks(3).flat_map(of_three).collect()
}

/// One value of the binary form keys are kept in: what it is, how long, and
/// what is in it.
fn der(kind: u8, parts: &[&[u8]]) -> Vec<u8> {
    let inside = parts.concat();
    let mut all = vec![kind];
    match inside.len() {
        short @ 0..=0x7f => all.push(short as u8),
        long => {
            all.push(0x82);
            all.extend((long as u16).to_be_bytes());
        }
    }
    all.extend(inside);
    all
}

const SEQUENCE: u8 = 0x30;
const NUMBER: u8 = 0x02;
const NAME: u8 = 0x06;
const BYTES: u8 = 0x04;
const TAGGED: u8 = 0xa0;

/// PKCS #8, for a key over the curve Ed25519.
fn in_binary() -> Vec<u8> {
    let kind = der(SEQUENCE, &[&der(NAME, &[&[0x2b, 0x65, 0x70]])]);
    let its = der(BYTES, &[&der(BYTES, &[&[0x5a; 32]])]);
    der(SEQUENCE, &[&der(NUMBER, &[&[0]]), &kind, &its])
}

/// PKCS #12: a store with one private key in it that a password locks.
fn in_a_store() -> Vec<u8> {
    const DATA: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x07, 0x01];
    const LOCKED_KEY: &[u8] = &[
        0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x0c, 0x0a, 0x01, 0x02,
    ];
    const BY_A_PASSWORD: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x05, 0x0d];
    let data = |what: Vec<u8>| {
        let what = der(TAGGED, &[&der(BYTES, &[&what])]);
        der(SEQUENCE, &[&der(NAME, &[DATA]), &what])
    };
    let how = der(SEQUENCE, &[&der(NAME, &[BY_A_PASSWORD])]);
    let locked = der(SEQUENCE, &[&how, &der(BYTES, &[&[0x5a; 48]])]);
    let bag = der(
        SEQUENCE,
        &[&der(NAME, &[LOCKED_KEY]), &der(TAGGED, &[&locked])],
    );
    let bags = der(SEQUENCE, &[&bag]);
    let all = data(der(SEQUENCE, &[&data(bags)]));
    der(SEQUENCE, &[&der(NUMBER, &[&[3]]), &all])
}

/// The store that Java makes: its own head, and one entry with a private key.
fn in_a_store_of_java() -> Vec<u8> {
    let mut all = vec![0xfe, 0xed, 0xfe, 0xed, 0, 0, 0, 2, 0, 0, 0, 1, 0, 0, 0, 1];
    all.extend([0, 5]);
    all.extend(b"mykey");
    all.extend(1_700_000_000_000_u64.to_be_bytes());
    all.extend(64_u32.to_be_bytes());
    all.extend([0x5a; 64]);
    all.extend([0; 4]);
    all
}

/// As `dropbearkey` writes one: the kind, and both halves.
fn of_dropbear() -> Vec<u8> {
    let kind = b"ssh-ed25519";
    let mut all = (kind.len() as u32).to_be_bytes().to_vec();
    all.extend(kind);
    all.extend(64_u32.to_be_bytes());
    all.extend([0x5a; 64]);
    all
}

/// The kinds of a key somebody keeps in a file of any name, and those that go by
/// one.
fn keys(program: Vec<u8>) -> Vec<Shape> {
    let letters = format!("{}=", &LETTERS[..43]);
    // Behind everything that is read at first, and not at the same place each
    // time.
    let deep = |says: &'static str, start: Vec<u8>, fill: u8, least: usize, mode: u32| {
        shape(says, move |soil, path, number| {
            let mut holds = start.clone();
            let more = least + (number % (WINDOW as u64)) as usize;
            holds.resize(start.len() + more, fill);
            holds.push(b'\n');
            holds.extend(key("").bytes());
            soil.file(path, &holds, mode)
        })
    };
    let one_line = key("").replace('\n', "\\n");
    let encoded = base64(key("").as_bytes());
    vec![
        file("a private key", 0o600, key("")),
        file("a private SSH key", 0o600, key("OPENSSH ")),
        file(
            "a private SSH key of PuTTY",
            0o600,
            "PuTTY-User-Key-File-3: ssh-ed25519\nQUJD\n",
        ),
        file(
            "a private key of WireGuard",
            0o600,
            format!("[Interface]\nPrivateKey = {letters}\nAddress = 10.0.0.1/24\n"),
        )
        .named("", ".conf"),
        file(
            "a private key of WireGuard for systemd",
            0o640,
            format!("[NetDev]\nName=wg0\nKind=wireguard\n\n[WireGuard]\nPrivateKey={letters}\n"),
        )
        .named("", ".netdev"),
        file(
            "a private key of WireGuard for NetworkManager",
            0o600,
            format!("[connection]\nid=wg0\ntype=wireguard\n\n[wireguard]\nprivate-key={letters}\n"),
        )
        .named("", ".nmconnection"),
        file(
            "a private key of WireGuard for netplan",
            0o600,
            format!("network:\n  tunnels:\n    wg0:\n      mode: wireguard\n      key: {letters}\n"),
        )
        .named("", ".yaml"),
        file(
            "a private key in the middle of settings",
            0o600,
            format!(
                "client\ndev tun\nremote vpn.example.org 1194\n<ca>\n-----BEGIN CERTIFICATE-----\n\
                 MIIB\n-----END CERTIFICATE-----\n</ca>\n<key>\n{}</key>\n",
                key("")
            ),
        )
        .named("", ".ovpn"),
        file(
            "a private key that is indented",
            0o600,
            format!("#cloud-config\nssh_keys:\n  ed25519_private: |\n{}", indented("    ")),
        ),
        file(
            "a private key in one line of JSON",
            0o600,
            format!("{{\"type\": \"service_account\", \"private_key\": \"{one_line}\"}}\n"),
        )
        .named("", ".json"),
        file(
            "a private key as JSON writes its numbers (JWK)",
            0o400,
            format!(
                "{{\"kty\": \"EC\", \"crv\": \"P-256\", \"x\": \"{0}\", \"y\": \"{0}\", \"d\": \"{0}\"}}",
                &LETTERS[..43]
            ),
        )
        .named("", ".json"),
        file(
            "a private key that is written in base64 once more",
            0o600,
            format!("users:\n- name: admin\n  user:\n    client-key-data: {encoded}\n"),
        ),
        file(
            "a private key in a script",
            0o755,
            format!("#!/bin/sh\ncat > /tmp/key <<END\n{}END\n", key("")),
        ),
        file("a private key in its binary form", 0o600, in_binary()).named("", ".priv"),
        file("a private key in a store with a password", 0o600, in_a_store()).named("", ".p12"),
        file(
            "a private key in a store of Java",
            0o600,
            in_a_store_of_java(),
        )
        .named("", ".jks"),
        file("a private key of an SSH server that is Dropbear", 0o600, of_dropbear())
            .named("dropbear_", "_host_key"),
        file(
            "a private key of a service of Tor",
            0o600,
            [&b"== ed25519v1-secret: type0 ==\0\0\0"[..], &[0x5a; 64]].concat(),
        )
        .named("", "_secret_key"),
        file(
            "a private key of GnuPG",
            0o600,
            format!(
                "Created: 20260101T000000\nKey: (private-key (ecc (curve Ed25519)(flags eddsa)\n  \
                 (q #40{0}#)(d #{0}#)))\n",
                "AB".repeat(32)
            ),
        )
        .named("private-keys-v1.d/", ".key"),
        file(
            "a private key in what an editor left",
            0o600,
            format!("b0VIM 9.1\0\0\0\0{}", key("")),
        )
        .named(".", ".swp"),
        file("what somebody typed", 0o600, "mysql -u root -psecret\n").named(".", "_history"),
        deep(
            "a private key far down in a large file",
            b"# notes\n".to_vec(),
            b'x',
            WINDOW,
            0o600,
        ),
        deep(
            "a private key far down in a program",
            program,
            0,
            70 * 1024,
            0o755,
        ),
    ]
}

/// What programs keep of what was typed under other names, by where that is in
/// a home.
const TYPED: &[(&str, &str)] = &[
    (".histfile", "ls\nmysql -psecret\n"),
    (
        ".local/share/fish/fish_history",
        "- cmd: mysql -psecret\n  when: 1700000000\n",
    ),
    (".local/share/mc/history", "[cmdline]\n0=mysql -psecret\n"),
    (
        ".lesshst",
        ".less-history-file:\n.shell\n\"mysql -psecret\n",
    ),
    (
        ".local/state/lesshst",
        ".less-history-file:\n.shell\n\"mysql -psecret\n",
    ),
    (
        ".viminfo",
        "# This viminfo file was generated by Vim 9.1.\n# Command Line History (newest to \
         oldest):\n:!mysql -psecret\n",
    ),
    (
        ".local/state/nvim/shada/main.shada",
        "\x01\x00\x04:!mysql -psecret",
    ),
    (".nano/search_history", "secret\n"),
];

/// What one machine is known by, or draws its secrets from: files of a fixed
/// name. Without what stands in it, it is none.
#[rustfmt::skip]
const OF_A_MACHINE: &[(&str, &str)] = &[
    ("/etc/machine-id", "0123456789abcdef0123456789abcdef\n"),
    ("/var/lib/dbus/machine-id", "0123456789abcdef0123456789abcdef\n"),
    ("/etc/hostid", "\x01\x02\x03\x04"),
    ("/etc/nvme/hostid", "1b4e28ba-2fa1-11d2-883f-0016d3cca427\n"),
    ("/etc/nvme/hostnqn", "nqn.2014-08.org.nvmexpress:uuid:1b4e28ba-2fa1-11d2-883f-0016d3cca427\n"),
    ("/etc/iscsi/initiatorname.iscsi", "InitiatorName=iqn.1993-08.org.debian:01:abcdef123456\n"),
    ("/etc/urandom.seed", "\x01\x02\x03\x04\x05\x06\x07\x08\x01\x02\x03\x04\x05\x06\x07\x08"),
    ("/var/lib/urandom/random-seed", "\x01\x02\x03\x04\x05\x06\x07\x08\x01\x02\x03\x04\x05\x06\x07\x08"),
    ("/var/lib/seedrng/seed.credit", "\x01\x02\x03\x04\x05\x06\x07\x08\x01\x02\x03\x04\x05\x06\x07\x08"),
    ("/var/lib/systemd/random-seed", "\x01\x02\x03\x04\x05\x06\x07\x08\x01\x02\x03\x04\x05\x06\x07\x08"),
    ("/var/lib/systemd/credential.secret", "\x01\x02\x03\x04\x05\x06\x07\x08\x01\x02\x03\x04\x05\x06\x07\x08"),
    ("/var/lib/NetworkManager/secret_key", "nm-v2:\x01\x02\x03\x04\x05\x06\x07\x08\x01\x02\x03\x04\x05\x06\x07\x08"),
    ("/var/lib/dhcpcd/duid", "00:01:00:01:2a:2b:2c:2d:52:54:00:12:34:56\n"),
    ("/etc/udev/rules.d/70-persistent-net.rules", "SUBSYSTEM==\"net\", ACTION==\"add\", ATTR{address}==\"52:54:00:12:34:56\", NAME=\"eth0\"\n"),
];

impl Examiner<'_> {
    pub(super) fn secrets(&self, _: &'static str, draw: &mut Draw) -> Questions {
        let mut questions = self.at_places(draw, &keys(self.program().bytes()));
        let mut more: Vec<Plan> = Vec::new();
        for (name, holds) in TYPED {
            let path = format!("/home/{}/{name}", draw.name());
            let to = path.clone();
            let put = move |soil: &Soil| soil.file(to.as_bytes(), holds.as_bytes(), 0o600);
            let says = "what somebody typed, as another program keeps it";
            more.push(at(path.into_bytes(), "", says, Box::new(put)));
        }
        for (path, holds) in OF_A_MACHINE {
            let what = self.read_as(path);
            let put = move |soil: &Soil| {
                soil.change(path.as_bytes(), 0o600, |_| holds.as_bytes().to_vec())
            };
            let says = "what one machine is known by, or draws its secrets from";
            more.push(at(what.into_bytes(), "", says, Box::new(put)));
        }
        let more = more.into_iter().map(|plan| vec![std::sync::Arc::new(plan)]);
        questions.many.extend(more);
        questions
    }
}
