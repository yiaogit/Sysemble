//! The ground of the exam: every name on the disk, listed by the exam itself.
//!
//! Were it to ask the rules which directories there are, one that they have
//! lost could never be drawn, and nobody would find out.

use std::collections::HashMap;
use std::os::unix::ffi::OsStringExt;

use sha2::{Digest, Sha256};

use super::lists::{OF_ONE_MACHINE, TABLE};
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
    let links = places.iter().filter_map(|place| {
        let real = tree.directory(place.as_bytes())?;
        // What is in a list by that name as well is what this one says.
        (!is_a_place(&real) && real != b"/").then_some((real, *place))
    });
    links.collect()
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
                    if one.file_type().is_ok_and(|kind| kind.is_dir()) {
                        ahead.push(inside.clone());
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
        for one in &mut directories {
            let links = led_to.iter().filter(|(real, _)| within(&one.path, real));
            let deepest = links.max_by_key(|(real, _)| real.len());
            one.other_name =
                deepest.map(|(real, name)| [name.as_bytes(), &one.path[real.len()..]].concat());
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
