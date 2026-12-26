//! What programs that look after the network do once they run. No file with
//! settings of the kernel speaks of it, and they start after all of these were
//! read.

use super::conf;
use super::kernel_line::is_no;
use super::startup::Started;
use super::Facts;
use crate::text::shown;
use crate::tree::{name, split, Found};

const FILE_MAX: u64 = 1024 * 1024;

/// Whether the kernel passes on packets because one of these programs has it do
/// so.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Passes {
    /// None that is known here does.
    No,
    Yes,
    /// Nobody can say, and why.
    Unknown(String),
}

/// One that is called like this and starts with the system: whatever happens,
/// or where there is none like that, only in some cases.
fn runs<'f>(facts: &'f Facts, called: &[&str]) -> Option<&'f Started> {
    let is_one = |word: &Vec<u8>| called.iter().any(|one| name(word) == one.as_bytes());
    let started = facts.startup.started.iter();
    let own = started.filter(|one| one.when.on_the_way_up() && one.words.iter().any(is_one));
    own.min_by_key(|one| one.only.is_some())
}

/// For IPv4, or for IPv6.
pub(crate) fn passes_on(facts: &Facts, ipv6: bool) -> Passes {
    let both = [docker(facts, ipv6), libvirt(facts, ipv6)];
    let own = both.into_iter().flatten();
    let Some(one) = own.min_by_key(|one| one.only.is_some()) else {
        return networkd(facts, ipv6);
    };
    one.only.as_ref().map_or(Passes::Yes, |only| {
        Passes::Unknown(format!(
            "`{}` starts a program that has the kernel pass on packets, {only}",
            shown(&one.by)
        ))
    })
}

/// `dockerd` does so for the network it makes when it starts, unless it is told
/// not to. With nftables for its firewall it leaves that to others:
/// docs.docker.com, "Packet filtering and firewalls".
fn docker<'f>(facts: &'f Facts, ipv6: bool) -> Option<&'f Started> {
    let one = runs(facts, &["dockerd"])?;
    let told: serde_json::Value = match facts.tree.read(b"/etc/docker/daemon.json", FILE_MAX) {
        Found::There(bytes) => serde_json::from_slice(&bytes).unwrap_or_default(),
        _ => serde_json::Value::Null,
    };
    let words: Vec<String> = one.words.iter().map(|word| shown(word)).collect();
    // `--bridge=none`, `--bridge none`, `"bridge": "none"`
    let says = |option: &str, value: &str| {
        let (name, whole) = (format!("--{option}"), format!("--{option}={value}"));
        let in_the_file = &told[option];
        words.contains(&whole)
            || words.windows(2).any(|two| two == [&name[..], value])
            || in_the_file.as_str() == Some(value)
            || in_the_file
                .as_bool()
                .is_some_and(|is| is.to_string() == value)
    };
    let does_not = says("ip-forward", "false")
        || says("firewall-backend", "nftables")
        || says("bridge", "none");
    let for_ipv6 = says("ipv6", "true") || words.iter().any(|word| word == "--ipv6");
    (!does_not && (!ipv6 || for_ipv6)).then_some(one)
}

/// libvirt does so for each of its networks that leads outside by way of this
/// machine. For those that are set up at the start a link lies here.
fn libvirt<'f>(facts: &'f Facts, ipv6: bool) -> Option<&'f Started> {
    const NETWORKS: &[u8] = b"/etc/libvirt/qemu/networks/autostart/*.xml";
    let one = runs(facts, &["libvirtd", "virtnetworkd"])?;
    let leads_outside = |tag: &String| {
        let way = tag.split_once("mode=").map(|(_, way)| way);
        let way = way.map(|way| way.trim_start_matches(['\'', '"']));
        way.is_none_or(|way| {
            ["nat", "route", "open"]
                .iter()
                .any(|one| way.starts_with(one))
        })
    };
    let files = facts.tree.glob(NETWORKS, &mut Vec::new());
    let is_there = files.iter().any(|path| {
        let bytes = facts.tree.says(path, FILE_MAX, &mut Vec::new());
        let text = String::from_utf8_lossy(&bytes.unwrap_or_default()).into_owned();
        // `<ip family='ipv6' address=…>`
        let of_this_kind = |tag: &String| tag.contains("ipv6") == ipv6;
        tags(&text, "forward").iter().any(leads_outside)
            && tags(&text, "ip").iter().any(of_this_kind)
    });
    is_there.then_some(one)
}

/// What stands in the tags of this name: ` mode='nat'` in `<forward mode='nat'>`.
fn tags(text: &str, called: &str) -> Vec<String> {
    let mut parts = text.split("<!--");
    let first = parts.next().into_iter();
    let others = parts.filter_map(|part| part.split_once("-->").map(|(_, rest)| rest));
    let tags = first.chain(others).flat_map(|part| part.split('<').skip(1));
    let its = tags.filter_map(|tag| tag.split('>').next()?.strip_prefix(called));
    let its = its.filter(|rest| !rest.starts_with(|c: char| c.is_alphanumeric()));
    its.map(str::to_string).collect()
}

/// The release of systemd from which on `systemd-networkd` sets each network by
/// itself, and reads the messages of routers itself: `systemd.network(5)`.
const SINCE: u32 = 256;

/// Before that a line about one network had it switched on for all of them.
/// Since then only its own settings do, and what is said for one network is for
/// that one.
fn networkd(facts: &Facts, ipv6: bool) -> Passes {
    let (own, ours) = match ipv6 {
        true => ("IPv6Forwarding", "ipv6"),
        false => ("IPv4Forwarding", "ipv4"),
    };
    if runs(facts, &["systemd-networkd"]).is_none() {
        return Passes::No;
    }
    if conf::release(facts.tree).is_some_and(|release| release >= SINCE) {
        let of_all = conf::last(facts.tree, "networkd.conf", own);
        return match of_all.is_some_and(|(value, _)| conf::is_yes(&value)) {
            true => Passes::Yes,
            false => Passes::No,
        };
    }
    let means_it = |value: &str| conf::is_yes(value) || value == "both" || value == ours;
    let files = conf::networks(facts.tree).into_iter();
    let lines =
        files.flat_map(|file| conf::lines_of(facts.tree, &file, &["IPForward", "IPMasquerade"]));
    let mut lines = lines.filter(|(_, value, _)| means_it(value));
    lines.next().map_or(Passes::No, |(key, value, by)| {
        Passes::Unknown(format!(
            "with `{key}={value}` in `{by}` the kernel passes on packets as soon as there is such \
             a network, and whether there is one is not known"
        ))
    })
}

/// Why the system may go by messages that tell it to send its IPv6 packets
/// elsewhere although the kernel does not: `systemd-networkd` reads them itself,
/// unless the file of a network says no to that.
pub(crate) fn follows_redirects(facts: &Facts) -> Option<String> {
    const KEYS: [&str; 2] = ["UseRedirect", "IPv6AcceptRA"];
    runs(facts, &["systemd-networkd"])?;
    conf::release(facts.tree).filter(|release| *release >= SINCE)?;
    let files = conf::networks(facts.tree);
    let is_beside = |one: &[u8], file: &[u8]| {
        let place = name(split(one).0);
        one == file || place.strip_suffix(b".d") == Some(name(file))
    };
    let says_no = |file: &Vec<u8>| {
        let its = files.iter().filter(|one| is_beside(one, file));
        let mut lines = its.flat_map(|one| conf::lines_of(facts.tree, one, &KEYS));
        lines.any(|(_, value, _)| is_no(&value))
    };
    let networks = files.iter().filter(|file| file.ends_with(b".network"));
    let networks: Vec<&Vec<u8>> = networks.collect();
    let says = "since its release 256 `systemd-networkd` itself goes by such messages for IPv6, \
                whatever the kernel is told, unless the file of a network says `UseRedirect=no`; \
                not every network here has one that does";
    let all_say_no = !networks.is_empty() && networks.into_iter().all(says_no);
    (!all_say_no).then(|| says.to_string())
}

/// Where the rules of firewalls are.
const RULES: &[&str] = &[
    "/etc/nftables.conf",
    "/etc/nftables/*",
    "/etc/nftables.d/*",
    "/etc/sysconfig/nftables.conf",
    "/etc/iptables/*",
    "/etc/sysconfig/iptables",
    "/etc/ufw/*.rules",
    "/etc/firewalld/direct.xml",
    "/etc/shorewall/interfaces",
];

/// What else looks at who sent a packet, and why nobody can say whether that is
/// enough: a line of `systemd-networkd` for a network, or a rule of a firewall.
pub(crate) fn looks_at_senders(facts: &Facts) -> Option<String> {
    let tree = facts.tree;
    let files = conf::networks(tree).into_iter();
    let files = files.filter(|_| runs(facts, &["systemd-networkd"]).is_some());
    let lines = files.flat_map(|file| conf::lines_of(tree, &file, &["IPv4ReversePathFilter"]));
    let mut lines = lines.filter(|(_, value, _)| value == "strict" || value == "loose");
    if let Some((key, value, by)) = lines.next() {
        return Some(format!(
            "`{by}` says `{key}={value}` for the networks it is about, and whether there are \
             others is not known"
        ));
    }
    let files = RULES.iter();
    let mut files = files.flat_map(|place| tree.glob(place.as_bytes(), &mut Vec::new()));
    let file = files.find(|path| {
        let bytes = tree.says(path, FILE_MAX, &mut Vec::new());
        let text = String::from_utf8_lossy(&bytes.unwrap_or_default()).into_owned();
        let mut lines = text.lines().filter(|line| !line.trim().starts_with('#'));
        // `-m rpfilter --invert`, `fib saddr . iif oif missing`
        lines.any(|line| line.contains("rpfilter") || line.contains("fib saddr"))
    })?;
    Some(format!(
        "`{}` has a rule for a firewall about packets that no answer could reach, and whether it \
         is in force is not known",
        shown(&file)
    ))
}
