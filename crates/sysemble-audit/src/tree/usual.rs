//! Directories that say by their names whose or what something is: `/home`,
//! `/opt`, `/usr/local`. Any of them can be a link. Where `/usr` is made as a
//! whole, what belongs to one machine lies below `/var`, and most of them lead
//! there; elsewhere a large disk has them, or `/usr/home`. What is on the disk
//! is known here by where it really is, and the lists of the rules have the
//! names.

use std::borrow::Cow;
use std::sync::Arc;

use super::{within, Tree};

/// All that a list of a rule has and that can be a link by itself. Directories
/// that only have two names, such as `/lib` for `/usr/lib`, are in the lists by
/// both. `/var/opt` is not among them: where `/opt` leads there, what is in it is
/// what `/opt` is for.
const USUAL: &[&str] = &[
    "/boot",
    "/boot/EFI",
    "/boot/efi",
    "/boot/grub",
    "/boot/grub2",
    "/boot/loader",
    "/data",
    "/efi",
    "/etc",
    "/home",
    "/lib/apk/db",
    "/media",
    "/mnt",
    "/opt",
    "/root",
    "/srv",
    "/tmp",
    "/usr/lib/apk/db",
    "/usr/lib/opkg",
    "/usr/lib/sysimage/rpm",
    "/usr/local",
    "/usr/local/etc",
    "/usr/share/rpm",
    "/var",
    "/var/backups",
    "/var/db/pkg",
    "/var/db/xbps",
    "/var/lib",
    "/var/lib/containerd",
    "/var/lib/containers",
    "/var/lib/docker",
    "/var/lib/dpkg",
    "/var/lib/extrausers",
    "/var/lib/flatpak",
    "/var/lib/incus",
    "/var/lib/lxc",
    "/var/lib/lxd",
    "/var/lib/machines",
    "/var/lib/opkg",
    "/var/lib/pacman",
    "/var/lib/rpm",
    "/var/spool",
    "/var/spool/cron",
    "/var/tmp",
];

/// Whether [`Tree::called`] gives what lies in this place its name, or nobody
/// needs one: the others are in the lists by all the names they have, or what is
/// in them is looked for by its name.
#[cfg(test)]
fn is_known(place: &str) -> bool {
    let whole = [
        "/bin",
        "/sbin",
        "/lib32",
        "/lib64",
        "/libx32",
        "/lost+found",
    ];
    let with_all = [
        "/etc", "/usr", "/lib", "/run", "/nix", "/gnu", "/dev", "/proc", "/sys",
    ];
    let mut with_all = with_all.iter().map(|one| one.as_bytes());
    let is_local = within(place.as_bytes(), b"/usr/local");
    USUAL.contains(&place)
        || whole.contains(&place)
        || !is_local && with_all.any(|one| within(place.as_bytes(), one))
}

#[cfg(test)]
fn assert_known(places: &[&str]) {
    use std::collections::BTreeSet;
    use std::sync::Mutex;
    // Each list only once: it is asked about for every file there is.
    static ASKED: Mutex<BTreeSet<(usize, usize)>> = Mutex::new(BTreeSet::new());
    let list = (places.as_ptr() as usize, places.len());
    if ASKED.lock().unwrap().insert(list) {
        let unknown: Vec<_> = places.iter().filter(|place| !is_known(place)).collect();
        assert!(
            unknown.is_empty(),
            "they can be links, and nobody looks: {unknown:?}"
        );
    }
}

/// Where the links among them lead, and their names; what is deepest is first.
pub(super) type Links = Arc<Vec<(Vec<u8>, &'static str)>>;

impl Tree {
    /// The name by which the lists of the rules know something that is on the
    /// disk: `/home/a` for `/var/home/a`, where `/home` leads to `/var/home`.
    pub fn called<'p>(&self, real: &'p [u8]) -> Cow<'p, [u8]> {
        let links = self.usual();
        match links.iter().find(|(to, _)| within(real, to)) {
            Some((to, name)) => Cow::Owned([name.as_bytes(), &real[to.len()..]].concat()),
            None => Cow::Borrowed(real),
        }
    }

    /// Whether something on the disk is in one of the places of a list.
    pub fn is_in(&self, real: &[u8], places: &[&str]) -> bool {
        #[cfg(test)]
        assert_known(places);
        let called = self.called(real);
        places.iter().any(|place| within(&called, place.as_bytes()))
    }

    fn usual(&self) -> Links {
        // What is asked for it is to be noted each time.
        let known = |links: &Option<Links>| links.clone().filter(|_| !self.is_noting());
        if let Some(links) = self.links.lock().ok().and_then(|links| known(&links)) {
            return links;
        }
        let found = USUAL.iter().filter_map(|name| {
            let real = self.directory(name.as_bytes())?;
            // One that is another of them is that, whatever leads there as well:
            // `/var` is `/tmp` on a router.
            let is_one = USUAL.iter().any(|other| other.as_bytes() == real);
            (!is_one && real != b"/").then_some((real, *name))
        });
        let mut found: Vec<(Vec<u8>, &'static str)> = found.collect();
        found.sort_by_key(|(real, _)| std::cmp::Reverse(real.len()));
        let found = Arc::new(found);
        if let Ok(mut links) = self.links.lock() {
            *links = Some(Arc::clone(&found));
        }
        found
    }
}
