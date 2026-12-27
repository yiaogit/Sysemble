//! The ground of the exam: every name on the disk, listed by the exam itself.
//!
//! Were it to ask the rules which directories there are, one that they have
//! lost could never be drawn, and nobody would find out.

use std::collections::HashMap;
use std::os::unix::ffi::OsStringExt;

use sha2::{Digest, Sha256};

use super::lists::{
    ALSO_IN_USR, NAMED_AFTER_THEIR_SOURCE, NOT_KEPT, OF_ONE_MACHINE, OF_PEOPLE, OF_SERVICES,
    OF_THE_SYSTEM, OTHER_SYSTEMS, TABLE,
};
use crate::tree::{join, name, split, within, Meta, Tree};

/// With more names there is no exam: the machine that looks has little memory,
/// and every look at a copy needs a list of its own.
const NAMES_MAX: usize = 1_000_000;

#[derive(Clone)]
pub(super) struct Directory {
    pub path: Vec<u8>,
    /// What the lists of the exam call it, where that is not its path: `/srv/a`
    /// is `/var/srv/a` where `/srv` is a link.
    other_name: Option<Vec<u8>>,
    /// Something further down goes by the name of a link: of all that is in here,
    /// the system uses what links lead to.
    pub is_led_through: bool,
    pub meta: Meta,
    /// How many names are in it.
    pub holds: usize,
    /// Everybody can get into it.
    pub open: bool,
}

impl Directory {
    pub fn called(&self) -> &[u8] {
        self.other_name.as_deref().unwrap_or(&self.path)
    }
}

/// Where the places of the lists really are, for those that are links, with the
/// names they have there.
fn led_to(tree: &Tree) -> Vec<(Vec<u8>, &'static str)> {
    let lists = TABLE.iter().flat_map(|list| list.places).copied();
    let places: Vec<&str> = lists.chain([OF_ONE_MACHINE]).collect();
    let is_a_place = |path: &[u8]| places.iter().any(|place| place.as_bytes() == path);
    let links = places.iter().filter(|place| !ALSO_IN_USR.contains(place));
    let links = links.filter_map(|place| {
        let real = tree.directory(place.as_bytes())?;
        // What is in a list by that name as well is what this one says.
        (!is_a_place(&real) && real != b"/").then_some((real, *place))
    });
    links.collect()
}

/// The same for every other link that leads to a directory. A system goes by the
/// link where what it leads to does not say itself what it is for: `/etc/nginx`
/// on the partition that is kept, `/var/lib/mysql` on a fast disk. A log is a log,
/// whatever leads to it.
fn led_to_as_well(
    tree: &Tree,
    links: &[Vec<u8>],
    is_of_another: impl Fn(&[u8]) -> bool,
    known: &[(Vec<u8>, &'static str)],
) -> Vec<(Vec<u8>, Vec<u8>)> {
    let is_in = |path: &[u8], places: &[&str]| {
        let mut places = places.iter();
        places.any(|place| within(path, place.as_bytes()))
    };
    let is_the_systems =
        |path: &[u8]| OF_THE_SYSTEM.has(path) || NAMED_AFTER_THEIR_SOURCE.has(path);
    let is_somebodys = |path: &[u8]| OF_PEOPLE.has(path) && !is_in(path, OF_SERVICES);
    // Somebody made these for himself, or they lead to another disk.
    let is_of_nobody_else = |path: &[u8]| {
        let own = [&b"/home"[..], b"/root", b"/mnt", b"/media"];
        split(path).0 != b"/home" && own.iter().any(|place| within(path, place))
    };
    let is_a_place = |path: &[u8]| {
        let mut lists = TABLE.iter().flat_map(|list| list.places);
        lists.any(|place| place.as_bytes() == path)
    };
    let mut found: Vec<(Vec<u8>, Vec<u8>)> = Vec::new();
    for link in links.iter().filter(|link| !is_of_another(link)) {
        // By the name of what it lies in.
        let above = known.iter().filter(|(real, _)| within(link, real));
        let above = above.max_by_key(|(real, _)| real.len());
        let name = above.map_or(link.clone(), |(real, name)| {
            [name.as_bytes(), &link[real.len()..]].concat()
        });
        let Some(real) = tree.directory(link) else {
            continue;
        };
        let says_nothing = !is_the_systems(&real) && !OF_PEOPLE.has(&real);
        let is_open = is_somebodys(&real) || says_nothing;
        let counts = match () {
            () if is_in(&name, NOT_KEPT) || is_in(&real, NOT_KEPT) => false,
            () if real == b"/" || within(link, &real) || is_a_place(&real) => false,
            () if is_the_systems(&name) => is_open,
            () if is_of_nobody_else(&name) => false,
            () => says_nothing && OF_PEOPLE.has(&name),
        };
        let is_known = known.iter().any(|(place, _)| *place == real);
        if counts && !is_known {
            found.push((real, name));
        }
    }
    // Of several the one of which most is asked, and of these the shortest.
    let weight = |name: &[u8]| {
        let first = match name {
            _ if within(name, b"/etc") || within(name, b"/usr/local/etc") => 1,
            _ if is_the_systems(name) => 0,
            _ if is_in(name, OF_SERVICES) => 2,
            _ => 3,
        };
        (first, name.len(), name.to_vec())
    };
    found.sort_by(|(a, one), (b, other)| (a, weight(one)).cmp(&(b, weight(other))));
    found.dedup_by(|(a, _), (b, _)| a == b);
    found
}

pub(super) struct Ground {
    /// In the order of their paths' bytes.
    pub directories: Vec<Directory>,
    /// How many entries there are in all of them.
    pub names: usize,
    /// SHA-256 over all paths, each with a zero byte behind it, in the order of
    /// their bytes: `find / -print0 | sort -z | sha256sum`, in the C locale and
    /// without what is in `/proc`, `/sys` and `/dev`.
    pub digest: [u8; 32],
    /// Files with the name of an SSH server.
    pub servers: Vec<Vec<u8>>,
    /// Directories in which one is for a service, with a `run` in it.
    pub with_services: Vec<Vec<u8>>,
}

impl Ground {
    /// `None` when there is too much for an exam.
    pub fn of(tree: &Tree) -> Option<Ground> {
        let mut paths = vec![b"/".to_vec()];
        let mut links = Vec::new();
        let mut directories = Vec::new();
        let mut ahead = vec![b"/".to_vec()];
        while let Some(path) = ahead.pop() {
            let Ok(meta) = tree.entry(&path) else {
                continue;
            };
            let before = paths.len();
            // What is in these is the kernel's and not on the disk.
            if !matches!(&path[..], b"/proc" | b"/sys" | b"/dev") {
                let inside = std::fs::read_dir(tree.outside(&path));
                for one in inside.into_iter().flatten().flatten() {
                    let inside = join(&path, &one.file_name().into_vec());
                    let kind = one.file_type();
                    if kind.as_ref().is_ok_and(|kind| kind.is_dir()) {
                        ahead.push(inside.clone());
                    }
                    if kind.is_ok_and(|kind| kind.is_symlink()) {
                        links.push(inside.clone());
                    }
                    paths.push(inside);
                }
            }
            if paths.len() > NAMES_MAX {
                return None;
            }
            directories.push(Directory {
                path,
                other_name: None,
                is_led_through: false,
                meta,
                holds: paths.len() - before,
                open: false,
            });
        }
        paths.sort_unstable();
        let mut digest = Sha256::new();
        for path in &paths {
            digest.update(path);
            digest.update([0]);
        }
        directories.sort_unstable_by(|a, b| a.path.cmp(&b.path));
        let mut open: HashMap<Vec<u8>, bool> = HashMap::new();
        let led_to = led_to(tree);
        // Each with a `usr` of its own: a link there means something else.
        let insides = paths
            .iter()
            .filter(|path| name(path) == b"usr" && path.len() > 4);
        let insides: Vec<&[u8]> = insides.map(|path| split(path).0).collect();
        let is_of_another = |link: &[u8]| {
            let mut insides = insides.iter();
            insides.any(|root| within(link, root)) || OTHER_SYSTEMS.has(split(link).0)
        };
        let more = led_to_as_well(tree, &links, is_of_another, &led_to);
        let own = led_to.into_iter();
        let own = own.map(|(real, name)| (real, name.as_bytes().to_vec()));
        let led_to: Vec<(Vec<u8>, Vec<u8>)> = own.chain(more).collect();
        for one in &mut directories {
            let mut below = led_to.iter().filter(|(real, _)| *real != one.path);
            one.is_led_through = below.any(|(real, _)| within(real, &one.path));
            let links = led_to.iter().filter(|(real, _)| within(&one.path, real));
            let deepest = links.max_by_key(|(real, _)| real.len());
            one.other_name =
                deepest.map(|(real, name)| [&name[..], &one.path[real.len()..]].concat());
            // The one above comes before what is in it.
            let above = one.path == b"/" || open.get(split(&one.path).0) == Some(&true);
            one.open = above && one.meta.mode & 0o001 != 0;
            open.insert(one.path.clone(), one.open);
        }
        let services = paths.iter().filter(|path| name(path) == b"run");
        let mut with_services: Vec<Vec<u8>> = services
            .map(|run| split(split(run).0).0.to_vec())
            .filter(|place| place != b"/")
            .collect();
        with_services.dedup();
        let names = paths.len();
        paths.retain(|path| name(path) == b"sshd");
        Some(Ground {
            directories,
            names,
            digest: digest.finalize().into(),
            servers: paths,
            with_services,
        })
    }

    pub fn directory(&self, path: &[u8]) -> Option<&Directory> {
        let find = |one: &Directory| one.path[..].cmp(path);
        let index = self.directories.binary_search_by(find).ok()?;
        self.directories.get(index)
    }

    /// Directories that are the same one under several names, as a bind mount
    /// makes them: what is put into one is in the others, too.
    pub fn twins(&self) -> Vec<Vec<&[u8]>> {
        let mut same: HashMap<(u64, u64), Vec<&[u8]>> = HashMap::new();
        for one in &self.directories {
            same.entry(one.meta.place).or_default().push(&one.path);
        }
        let mut twins: Vec<Vec<&[u8]>> = same.into_values().filter(|all| all.len() > 1).collect();
        twins.sort_unstable();
        twins
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::little::Little;
    use crate::text::shown;

    #[test]
    fn it_lists_what_is_there_and_who_gets_in() {
        let little = Little::new();
        little
            .dir("/usr/lib/a", 0o755)
            .dir("/root/x", 0o755)
            .mode("/root", 0o700)
            .file("/proc/1/x", 0o644, "")
            .file("/usr/sbin/sshd", 0o755, "")
            .link("/bin", "usr/lib");
        let ground = Ground::of(&little.tree).unwrap();
        let paths: Vec<String> = ground.directories.iter().map(|d| shown(&d.path)).collect();
        let all = [
            "/",
            "/proc",
            "/root",
            "/root/x",
            "/usr",
            "/usr/lib",
            "/usr/lib/a",
            "/usr/sbin",
        ];
        assert_eq!(paths, all);
        let closed: Vec<&str> = ground
            .directories
            .iter()
            .zip(all)
            .filter(|(one, _)| !one.open)
            .map(|(_, path)| path)
            .collect();
        assert_eq!(closed, ["/root", "/root/x"]);
        assert_eq!(ground.directory(b"/").unwrap().holds, 4);
        assert_eq!(ground.servers, [b"/usr/sbin/sshd"]);
        assert!(ground.twins().is_empty());
    }

    /// What a list says of `/opt` counts wherever that is. `/lib` and `/lib64`
    /// can both be `/usr/lib`, which has a name of its own: the modules of the
    /// kernels in it are not at `/lib64/modules`, where no list has them.
    #[test]
    fn a_directory_has_the_name_that_a_link_gives_it() {
        let little = Little::new();
        little
            .dir("/usr/lib/modules/6.1", 0o755)
            .dir("/var/opt/a", 0o755)
            .dir("/var/usrlocal/lib", 0o755)
            .dir("/var/srv", 0o755)
            .dir("/big/www/b", 0o755)
            .link("/lib", "usr/lib")
            .link("/lib64", "usr/lib")
            .link("/opt", "var/opt")
            .link("/srv", "/big/www")
            .link("/usr/local", "../var/usrlocal");
        little
            .dir("/persist/etc/nginx/a", 0o755)
            .dir("/var/etc/ssh", 0o755)
            .dir("/var/log/httpd", 0o755)
            .dir("/fast/db/a", 0o755)
            .dir("/fast/mine", 0o755)
            .dir("/home/a", 0o755)
            .link("/etc/nginx", "/persist/etc/nginx")
            .link("/etc/ssh", "../var/etc/ssh")
            .link("/etc/httpd/logs", "/var/log/httpd")
            .link("/var/lib/db", "/fast/db")
            .link("/home/a/mine", "/fast/mine");
        let ground = Ground::of(&little.tree).unwrap();
        for (path, called) in [
            ("/persist/etc/nginx/a", "/etc/nginx/a"),
            ("/var/etc/ssh", "/etc/ssh"),
            ("/var/log/httpd", "/var/log/httpd"),
            ("/fast/db/a", "/var/lib/db/a"),
            // What somebody made for himself says nothing of what is there.
            ("/fast/mine", "/fast/mine"),
            ("/usr/lib/modules/6.1", "/usr/lib/modules/6.1"),
            ("/var/opt/a", "/opt/a"),
            ("/var/usrlocal/lib", "/usr/local/lib"),
            // Called like one, and none leads there.
            ("/var/srv", "/var/srv"),
            ("/big/www/b", "/srv/b"),
            ("/big", "/big"),
        ] {
            let one = ground.directory(path.as_bytes()).unwrap();
            assert_eq!(shown(one.called()), called);
        }
    }

    /// The same number with other tools:
    /// `printf '/\0/a\0/a-b\0/a/c\0' | sha256sum`
    #[test]
    fn the_names_can_be_summed_up_by_anybody() {
        let little = Little::new();
        little.file("/a/c", 0o644, "").file("/a-b", 0o644, "");
        let digest = Ground::of(&little.tree).unwrap().digest;
        let hex: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
        assert_eq!(
            hex,
            "f88d6d354d47601808aa5eadcfe1c916b762aaec17f3109ba7f7573bfe667709"
        );
    }
}
