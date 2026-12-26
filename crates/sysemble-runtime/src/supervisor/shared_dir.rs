//! The directory of the host that a workspace gets as `/work`: which one a
//! request means, and which ones are never given away.

use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use sysemble_api::ApiError;

use crate::i18n::{fill, tr};

/// The directory a request names. A path that is not absolute is meant from
/// where the client is: from where the runtime is, `.` would be `/` for the
/// app, and the whole disk would be shared with the workspace.
pub(super) fn asked(repo: Option<&str>, cwd: &str) -> Result<Option<PathBuf>, ApiError> {
    let Some(asked) = repo.map(Path::new) else {
        return Ok(None);
    };
    if asked.is_absolute() {
        return Ok(Some(asked.to_path_buf()));
    }
    let from = Path::new(cwd);
    if !from.is_absolute() {
        return Err(ApiError::invalid(format!(
            "repo: `{}` is a relative path, and the request does not say where from",
            asked.display()
        )));
    }
    let path = from.join(asked);
    // Without `.` and `..`: the workspace is named after it.
    fs::canonicalize(&path).map(Some).map_err(|error| {
        ApiError::invalid(format!("repo: cannot use `{}`: {error}", path.display()))
    })
}

/// Whether two paths lead to the same directory. Not told by their names:
/// macOS shows one directory at two places without a link between them.
pub(super) fn same(one: &Path, other: &Path) -> bool {
    match (fs::metadata(one), fs::metadata(other)) {
        (Ok(one), Ok(other)) => one.dev() == other.dev() && one.ino() == other.ino(),
        _ => one == other,
    }
}

/// Refuse a directory that holds more than a project: the home of the user,
/// and everything above it. There is no switch for this. `homes` are the
/// places that are known as the user's home.
pub(super) fn refuse_more_than_a_project(path: &Path, homes: &[PathBuf]) -> Result<(), ApiError> {
    const NEVER: [&str; 4] = ["/", "/home", "/Users", "/System/Volumes/Data"];
    let real: Vec<PathBuf> = homes
        .iter()
        .map(|home| fs::canonicalize(home).unwrap_or_else(|_| home.clone()))
        .collect();
    let too_much = NEVER.iter().any(|never| same(path, Path::new(never)))
        || homes
            .iter()
            .chain(&real)
            .flat_map(|home| home.ancestors())
            .filter(|above| above.is_absolute())
            .any(|above| same(path, above));
    if !too_much {
        return Ok(());
    }
    Err(ApiError::invalid(fill(
        "repo：`{path}` 不能共享给工位，这会把不属于这个项目的东西也交给工位",
        &[("path", &path.display())],
    ))
    .with_next(tr(
        "用 `--repo` 指到项目自己的目录；不要共享目录就用 `--repo-mode none`",
    )))
}

/// Where the user's home is: as the environment says, and as the system does.
pub(super) fn user_homes() -> Vec<PathBuf> {
    let mut homes: Vec<PathBuf> = std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|home| home.is_absolute())
        .into_iter()
        .collect();
    if let Some(home) = home_of_this_user() {
        if !homes.contains(&home) {
            homes.push(home);
        }
    }
    homes
}

fn home_of_this_user() -> Option<PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    // SAFETY: an all-zero `passwd` is a valid value to be written over.
    let mut entry: libc::passwd = unsafe { std::mem::zeroed() };
    let mut found = std::ptr::null_mut();
    let mut buffer = vec![0 as libc::c_char; 16 * 1024];
    // SAFETY: every pointer is to memory of the size that is given, and lives
    // until the strings in `entry`, which point into `buffer`, were copied.
    let status = unsafe {
        libc::getpwuid_r(
            libc::getuid(),
            &mut entry,
            buffer.as_mut_ptr(),
            buffer.len(),
            &mut found,
        )
    };
    if status != 0 || found.is_null() || entry.pw_dir.is_null() {
        return None;
    }
    // SAFETY: `pw_dir` is a NUL-terminated string in `buffer`.
    let home = unsafe { std::ffi::CStr::from_ptr(entry.pw_dir) };
    let home = PathBuf::from(std::ffi::OsStr::from_bytes(home.to_bytes()));
    home.is_absolute().then_some(home)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            let path = std::env::temp_dir()
                .join(format!("sysemble-shared-dir-{}-{tag}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Self(fs::canonicalize(path).unwrap())
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_home_and_what_is_above_it_is_never_given_away() {
        let place = TempDir::new("homes");
        let home = place.0.join("people/ana");
        let project = home.join("work/project");
        fs::create_dir_all(&project).unwrap();
        fs::create_dir_all(place.0.join("people/ben/project")).unwrap();
        std::os::unix::fs::symlink(&home, place.0.join("a-link")).unwrap();
        let homes = [home.clone()];
        let refused = |path: &Path| refuse_more_than_a_project(path, &homes).is_err();
        for path in [
            home.clone(),
            home.join("work/.."),
            place.0.join("people"),
            place.0.clone(),
            place.0.join("a-link"),
            PathBuf::from("/"),
            PathBuf::from("/tmp/.."),
        ] {
            assert!(refused(&path), "{}", path.display());
        }
        for path in [
            project.clone(),
            home.join("work"),
            place.0.join("people/ben/project"),
            place.0.join("people/gone"),
        ] {
            assert!(!refused(&path), "{}", path.display());
        }
        // A home that is itself reached by a link.
        let linked = [place.0.join("a-link")];
        assert!(refuse_more_than_a_project(&home, &linked).is_err());
        assert!(refuse_more_than_a_project(&place.0.join("people"), &linked).is_err());
        assert!(refuse_more_than_a_project(&project, &linked).is_ok());
        // Without a home there is still the root.
        assert!(refuse_more_than_a_project(Path::new("/"), &[]).is_err());
    }

    #[test]
    fn the_refusal_says_why_in_the_language_of_the_request() {
        let error = refuse_more_than_a_project(Path::new("/"), &[]).unwrap_err();
        assert!(
            error.message.contains("不属于这个项目的东西也交给工位"),
            "{}",
            error.message
        );
        let _en = crate::i18n::answer_in(sysemble_api::Lang::En);
        let error = refuse_more_than_a_project(Path::new("/"), &[]).unwrap_err();
        assert!(
            error.message.contains("not part of the project"),
            "{}",
            error.message
        );
    }

    #[test]
    fn this_user_has_a_home() {
        let homes = user_homes();
        assert!(!homes.is_empty());
        assert!(homes.iter().all(|home| home.is_absolute()));
    }
}
