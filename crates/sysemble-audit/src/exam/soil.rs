//! Writing into the copy, never past it: every path is followed by the same
//! hand as when reading, so a link in the copy cannot lead a write elsewhere.
//!
//! Nothing else writes there, and what was written is remembered: that is what
//! a second look has to read again.
//!
//! After every write it is looked whether it is there as it was meant. Some file
//! systems keep neither rights nor owners and do not say so; what is not there
//! must not be held against a rule that does not see it. That look asks the
//! system itself and not the reading the rules go by: what that misreads is
//! theirs to be found out.

use std::cell::RefCell;
use std::ffi::{CStr, CString};
use std::io::{self, Write};
use std::os::unix::ffi::OsStrExt;
#[cfg(target_os = "linux")]
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::{
    lchown, symlink, FileTypeExt, MetadataExt, OpenOptionsExt, PermissionsExt,
};

use crate::facts::access;
use crate::report::Partition;
use crate::text::shown;
use crate::tree::{split, within, Found, Touched, Tree};

pub(super) struct Soil<'a> {
    pub tree: &'a Tree,
    touched: RefCell<Touched>,
    by_the_table: Vec<ByTheTable>,
}

/// Where the system mounts a file system that keeps neither rights nor owners:
/// its table of mounts gives all files there the same ones, whatever whoever
/// has the disk before him sees.
struct ByTheTable {
    at: Vec<u8>,
    file: u32,
    directory: u32,
    uid: u32,
    gid: u32,
}

const WITHOUT_RIGHTS: [&str; 3] = ["vfat", "msdos", "exfat"];

impl ByTheTable {
    /// Where such a file system is. Who knows which partitions were put where
    /// knows it from there, whatever says that they are mounted; and a line of the
    /// table for another one says nothing about what is here.
    fn of(tree: &Tree, partitions: &[Partition]) -> Vec<ByTheTable> {
        let told = ByTheTable::read(tree);
        if partitions.is_empty() {
            return told;
        }
        let real = |at: &[u8]| tree.directory(at).unwrap_or_else(|| at.to_vec());
        let is_one = |part: &&Partition| {
            let kind = part.filesystem.as_deref();
            kind.is_some_and(|kind| WITHOUT_RIGHTS.contains(&kind))
        };
        let places = partitions.iter().filter(is_one);
        let places = places.filter_map(|part| part.mounted_at.as_deref());
        let one = |at: &str| {
            let at = real(at.as_bytes());
            let line = told.iter().rev().find(|line| real(&line.at) == at);
            let (file, directory, uid, gid) = match line {
                Some(line) => (line.file, line.directory, line.uid, line.gid),
                None => (0o755, 0o755, 0, 0),
            };
            ByTheTable {
                at,
                file,
                directory,
                uid,
                gid,
            }
        };
        places.map(one).collect()
    }

    fn read(tree: &Tree) -> Vec<ByTheTable> {
        let Found::There(fstab) = tree.read(b"/etc/fstab", 1 << 20) else {
            return Vec::new();
        };
        let fstab = String::from_utf8_lossy(&fstab);
        let lines = fstab.lines().map(str::split_whitespace);
        let lines = lines.map(Iterator::collect::<Vec<&str>>);
        let one = |line: Vec<&str>| {
            let [_, at, kind, options, ..] = line[..] else {
                return None;
            };
            // Where the firmware looks there is no other kind.
            let of_the_firmware = ["/boot/efi", "/efi"].contains(&at) && kind == "auto";
            if !of_the_firmware && !WITHOUT_RIGHTS.contains(&kind) {
                return None;
            }
            let said = |name: &str, radix: u32, usual: u32| {
                let mut all = options.split(',').rev();
                let value = all.find_map(|option| option.strip_prefix(name)?.strip_prefix('='));
                value.map_or(usual, |value| {
                    u32::from_str_radix(value, radix).unwrap_or(usual)
                })
            };
            let kept = said("umask", 8, 0o022);
            Some(ByTheTable {
                at: at.trim_end_matches('/').as_bytes().to_vec(),
                file: 0o777 & !said("fmask", 8, kept),
                directory: 0o777 & !said("dmask", 8, kept),
                uid: said("uid", 10, 0),
                gid: said("gid", 10, 0),
            })
        };
        lines.filter_map(one).collect()
    }
}

pub(super) type Done<T = ()> = io::Result<T>;

fn nowhere(path: &[u8]) -> io::Error {
    io::Error::other(format!("`{}` leads nowhere", shown(path)))
}

/// It was written without an error, and is something else all the same.
fn is_or(there: bool, why: &str) -> Done {
    match there {
        true => Ok(()),
        false => Err(io::Error::other(why)),
    }
}

const NO_RIGHTS: &str = "rights cannot be set there";
const NO_OWNERS: &str = "nothing there can be given to anybody";
const NOT_KEPT: &str = "what was written there is not there";

impl<'a> Soil<'a> {
    /// `partitions` are those of the disk that `tree` is a copy of, when they are
    /// known.
    pub fn on(tree: &'a Tree, partitions: &[Partition]) -> Soil<'a> {
        Soil {
            tree,
            touched: RefCell::default(),
            by_the_table: ByTheTable::of(tree, partitions),
        }
    }

    #[cfg(test)]
    pub fn of(tree: &'a Tree) -> Soil<'a> {
        Soil::on(tree, &[])
    }

    /// Every place at which something was written, as far as it was.
    pub fn touched(self) -> Touched {
        self.tree.forget();
        self.touched.into_inner()
    }

    fn touch(&self, place: &[u8]) {
        self.touched.borrow_mut().add(place.to_vec());
    }

    /// The same for an entry that was there: every other name of the same file
    /// may change with it.
    fn touch_old(&self, place: &[u8]) {
        match self.tree.entry(place) {
            Ok(meta) if !meta.is_directory() && meta.links > 1 => {
                let mut touched = self.touched.borrow_mut();
                touched.add_of_several(place.to_vec(), meta.links);
            }
            _ => self.touch(place),
        }
    }

    /// Where a path is, its directories made when they are missing.
    fn place(&self, path: &[u8]) -> Done<Vec<u8>> {
        let (directory, _) = split(path);
        if self.tree.directory(directory).is_none() {
            let mut above = Vec::new();
            for part in directory.split(|b| *b == b'/').filter(|p| !p.is_empty()) {
                above.push(b'/');
                above.extend_from_slice(part);
                if self.tree.resolve(&above).is_err() {
                    self.new_directory(&above, 0o755)?;
                }
            }
        }
        self.tree.place(path).map_err(|_| nowhere(path))
    }

    pub fn there(&self, path: &[u8]) -> bool {
        self.tree
            .place(path)
            .is_ok_and(|place| self.tree.entry(&place).is_ok())
    }

    /// A new directory of root's with exactly these permissions.
    pub fn directory(&self, path: &[u8], mode: u32) -> Done {
        let place = self.new_directory(path, mode)?;
        self.set_owner(&place, 0, 0)?;
        self.set_mode(&place, mode)
    }

    /// The same, as near to that as the place allows.
    fn new_directory(&self, path: &[u8], mode: u32) -> Done<Vec<u8>> {
        let place = self.tree.place(path).map_err(|_| nowhere(path))?;
        self.touch(&place);
        std::fs::create_dir(self.tree.outside(&place))?;
        self.tree.forget();
        let _ = self.give_owner(&place, 0, 0);
        let _ = self.give_mode(&place, mode);
        Ok(place)
    }

    /// A directory with the ones above it, when they are missing.
    pub fn whole_directory(&self, path: &[u8], mode: u32) -> Done {
        self.place(path)?;
        self.directory(path, mode)
    }

    /// A new file of root's with this in it; it is a mistake when one is there.
    /// What counts is what it holds, and that it can be started if `mode` says
    /// so: other rights are as near to `mode` as the place allows.
    pub fn file(&self, path: &[u8], says: &[u8], mode: u32) -> Done {
        let place = self.new_file(path, says)?;
        let _ = self.give_owner(&place, 0, 0);
        let _ = self.give_mode(&place, mode);
        let starts = |mode: u32| mode & 0o111 != 0;
        is_or(!starts(mode) || starts(self.as_it_is(&place)?.0), NO_RIGHTS)
    }

    /// A new file with exactly this owner and these permissions.
    pub fn file_of(&self, path: &[u8], says: &[u8], mode: u32, uid: u32, gid: u32) -> Done {
        let place = self.new_file(path, says)?;
        // The owner first: giving a file away takes its setuid bit off.
        self.set_owner(&place, uid, gid)?;
        self.set_mode(&place, mode)
    }

    fn new_file(&self, path: &[u8], says: &[u8]) -> Done<Vec<u8>> {
        let place = self.place(path)?;
        self.touch(&place);
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW)
            .open(self.tree.outside(&place))?
            .write_all(says)?;
        self.holds(&place, says)?;
        Ok(place)
    }

    /// Put something else into a file, which keeps its owner and permissions;
    /// one that is not there is made with these.
    pub fn change(&self, path: &[u8], mode: u32, change: impl FnOnce(Vec<u8>) -> Vec<u8>) -> Done {
        const MOST: u64 = 16 * 1024 * 1024;
        let bytes = match self.tree.read(path, MOST) {
            Found::There(bytes) => bytes,
            Found::Absent => return self.file(path, &change(Vec::new()), mode),
            Found::Unread(why) => return Err(io::Error::other(why)),
        };
        let real = self.real(path)?;
        self.touch_old(&real);
        let says = change(bytes);
        std::fs::OpenOptions::new()
            .write(true)
            .truncate(true)
            .custom_flags(libc::O_NOFOLLOW)
            .open(self.tree.outside(&real))?
            .write_all(&says)?;
        self.holds(&real, &says)
    }

    /// Whoever writes a script to have it started also marks it so, when
    /// `mode` does: Red Hat's `rc.local` is there and waits for that mark.
    pub fn may_start(&self, path: &[u8], mode: u32) -> Done {
        const STARTS: u32 = 0o111;
        let now = self.as_it_is(&self.real(path)?)?.0;
        match now & STARTS == 0 && mode & STARTS != 0 {
            true => self.mode(path, now | mode & STARTS),
            false => Ok(()),
        }
    }

    /// Everybody gets to what is at this path: each directory on the way lets
    /// others through. Without that nobody reads or changes what is open.
    pub fn others_get_to(&self, path: &[u8]) -> Done {
        let real = self.real(path)?;
        let mut above = &real[..];
        while above != b"/" {
            above = split(above).0;
            if self.as_it_is(above)?.0 & 0o001 == 0 {
                let why = format!("others do not get into `{}`", shown(above));
                return Err(io::Error::other(why));
            }
        }
        Ok(())
    }

    /// The permissions of an entry, its owner and its group.
    fn as_it_is(&self, place: &[u8]) -> Done<(u32, u32, u32)> {
        let meta = std::fs::symlink_metadata(self.tree.outside(place))?;
        let is = (meta.mode() & 0o7777, meta.uid(), meta.gid());
        #[cfg(test)]
        let is = self.tree.given.as_it_is(place, is);
        let by_the_table = self.by_the_table(place).map(|of_all| {
            let mode = match meta.is_dir() {
                true => of_all.directory,
                false => of_all.file,
            };
            (mode, of_all.uid, of_all.gid)
        });
        Ok(by_the_table.unwrap_or(is))
    }

    fn by_the_table(&self, place: &[u8]) -> Option<&ByTheTable> {
        let mut all = self.by_the_table.iter();
        all.find(|of_all| within(place, &of_all.at))
    }

    fn holds(&self, place: &[u8], says: &[u8]) -> Done {
        let there = std::fs::read(self.tree.outside(place))?;
        is_or(there == says, NOT_KEPT)
    }

    /// The permissions of what a path leads to.
    pub fn mode(&self, path: &[u8], mode: u32) -> Done {
        let real = self.real(path)?;
        self.touch_old(&real);
        self.set_mode(&real, mode)
    }

    pub fn owner(&self, path: &[u8], uid: u32, gid: u32) -> Done {
        let real = self.real(path)?;
        self.touch_old(&real);
        self.set_owner(&real, uid, gid)
    }

    /// Give these accounts (`true`) and groups a right to an entry that its
    /// permissions do not show; they get no more than `most`.
    pub fn access(&self, path: &[u8], names: &[(bool, u32, u16)], most: u16) -> Done {
        let real = self.real(path)?;
        self.touch_old(&real);
        let mode = self.tree.entry(&real)?.mode;
        // What the permissions show for the group is then the most anybody on
        // the list gets.
        self.set_mode(&real, mode & !0o070 | u32::from(most) << 3)?;
        let list = access::make(mode, names, most);
        self.attribute(&real, c"system.posix_acl_access", &list)
    }

    /// The right to these capabilities (one bit for each) for whoever starts a
    /// file; with an account that counts as root, only where it does.
    pub fn capabilities(&self, path: &[u8], which: u32, root: Option<u32>) -> Done {
        let real = self.real(path)?;
        self.touch_old(&real);
        let version: u32 = if root.is_some() { 3 } else { 2 };
        // What is in force at once, then what is permitted and what may be
        // inherited, twice 32 of them.
        let words = [version << 24 | 1, which, 0, 0, 0];
        let words = words.into_iter().chain(root);
        let value: Vec<u8> = words.flat_map(u32::to_le_bytes).collect();
        self.attribute(&real, c"security.capability", &value)
    }

    fn real(&self, path: &[u8]) -> Done<Vec<u8>> {
        self.tree.resolve(path).map_err(|_| nowhere(path))
    }

    fn set_mode(&self, place: &[u8], mode: u32) -> Done {
        self.give_mode(place, mode)?;
        is_or(self.as_it_is(place)?.0 == mode & 0o7777, NO_RIGHTS)
    }

    fn give_mode(&self, place: &[u8], mode: u32) -> Done {
        #[cfg(test)]
        if self.tree.given.on() {
            self.tree.given.mode(place, mode);
            return Ok(());
        }
        let permissions = std::fs::Permissions::from_mode(mode);
        std::fs::set_permissions(self.tree.outside(place), permissions)
    }

    fn set_owner(&self, place: &[u8], uid: u32, gid: u32) -> Done {
        self.give_owner(place, uid, gid)?;
        let (_, owner, group) = self.as_it_is(place)?;
        is_or((owner, group) == (uid, gid), NO_OWNERS)
    }

    fn give_owner(&self, place: &[u8], uid: u32, gid: u32) -> Done {
        #[cfg(test)]
        if self.tree.given.on() {
            self.tree.given.owner(place, uid, gid);
            return Ok(());
        }
        lchown(self.tree.outside(place), Some(uid), Some(gid))
    }

    pub fn link(&self, path: &[u8], target: &str) -> Done {
        let place = self.place(path)?;
        self.touch(&place);
        symlink(target, self.tree.outside(&place))?;
        let leads = std::fs::read_link(self.tree.outside(&place))?;
        is_or(leads.as_os_str().as_bytes() == target.as_bytes(), NOT_KEPT)
    }

    /// A link that belongs to somebody.
    pub fn link_of(&self, path: &[u8], target: &str, uid: u32, gid: u32) -> Done {
        self.link(path, target)?;
        let place = self.place(path)?;
        self.set_owner(&place, uid, gid)
    }

    /// Another name of a file that is there.
    pub fn another_name(&self, of: &[u8], path: &[u8]) -> Done {
        let real = self.real(of)?;
        let place = self.place(path)?;
        self.touch_old(&real);
        self.touch(&place);
        std::fs::hard_link(self.tree.outside(&real), self.tree.outside(&place))?;
        #[cfg(test)]
        self.tree.given.same(&real, &place);
        self.tree.forget();
        let same = |place: &[u8]| self.tree.entry(place).map(|meta| meta.place);
        is_or(same(&real)? == same(&place)?, NOT_KEPT)
    }

    /// A pipe, which nobody opens in the copy.
    pub fn pipe_of(&self, path: &[u8], mode: u32, uid: u32, gid: u32) -> Done {
        let place = self.place(path)?;
        self.touch(&place);
        let outside = self.tree.outside(&place);
        let named = CString::new(outside.as_os_str().as_bytes())?;
        // SAFETY: the path ends with NUL.
        if unsafe { libc::mkfifo(named.as_ptr(), 0o600) } != 0 {
            return Err(io::Error::last_os_error());
        }
        self.set_owner(&place, uid, gid)?;
        self.set_mode(&place, mode)
    }

    /// Give an entry a longer name in the same directory.
    pub fn rename(&self, path: &[u8], end: &str) -> Done {
        let from = self.place(path)?;
        let to = [&from, end.as_bytes()].concat();
        self.touch_old(&from);
        self.touch(&to);
        std::fs::rename(self.tree.outside(&from), self.tree.outside(&to))?;
        #[cfg(test)]
        self.tree.given.rename(&from, &to);
        self.tree.forget();
        Ok(())
    }

    /// A device file, which nobody can open in the copy.
    pub fn device(&self, path: &[u8], block: bool, major: u32, minor: u32) -> Done {
        #[cfg(test)]
        if self.tree.given.on() {
            self.file(path, b"", 0o600)?;
            let place = self.place(path)?;
            let kind = match block {
                true => crate::tree::Kind::Block,
                false => crate::tree::Kind::Character,
            };
            let number = u64::from(major << 8 | minor);
            self.tree.given.device(&place, kind, number);
            return Ok(());
        }
        let place = self.place(path)?;
        self.touch(&place);
        let outside = self.tree.outside(&place);
        let named = CString::new(outside.as_os_str().as_bytes())?;
        let kind = if block { libc::S_IFBLK } else { libc::S_IFCHR };
        let stands_for = libc::makedev(major as _, minor as _);
        // SAFETY: the path ends with NUL.
        if unsafe { libc::mknod(named.as_ptr(), kind | 0o600, stands_for) } != 0 {
            return Err(io::Error::last_os_error());
        }
        let there = std::fs::symlink_metadata(&outside)?.file_type();
        let is_it = if block {
            there.is_block_device()
        } else {
            there.is_char_device()
        };
        is_or(is_it, NOT_KEPT)
    }

    /// Something the file system keeps beside an entry.
    #[cfg(target_os = "linux")]
    fn attribute(&self, place: &[u8], name: &CStr, value: &[u8]) -> Done {
        is_or(self.by_the_table(place).is_none(), NO_RIGHTS)?;
        #[cfg(test)]
        if self.tree.given.on() {
            match name == c"security.capability" {
                true => self.tree.given.gives(place, value),
                false => self.tree.given.list(place, value),
            }
            return is_or(!self.tree.given.is_plain(place), NO_RIGHTS);
        }
        let path = CString::new(self.tree.outside(place).into_os_string().into_vec())?;
        // SAFETY: both names end with NUL and `value` has the length given.
        let done = unsafe {
            libc::lsetxattr(
                path.as_ptr(),
                name.as_ptr(),
                value.as_ptr().cast(),
                value.len(),
                0,
            )
        };
        if done != 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: both names end with NUL; without room for it the kernel only
        // says how long it is.
        let long =
            unsafe { libc::lgetxattr(path.as_ptr(), name.as_ptr(), std::ptr::null_mut(), 0) };
        is_or(long > 0, NO_RIGHTS)
    }

    #[cfg(not(target_os = "linux"))]
    fn attribute(&self, place: &[u8], name: &CStr, value: &[u8]) -> Done {
        is_or(self.by_the_table(place).is_none(), NO_RIGHTS)?;
        #[cfg(test)]
        if self.tree.given.on() {
            match name == c"security.capability" {
                true => self.tree.given.gives(place, value),
                false => self.tree.given.list(place, value),
            }
            return is_or(!self.tree.given.is_plain(place), NO_RIGHTS);
        }
        let _ = (place, name, value);
        Err(io::ErrorKind::Unsupported.into())
    }
}
