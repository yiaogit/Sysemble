//! Whether this user can run machines on KVM. `serve` refuses without it,
//! `probe` reports it, both in the same words.

use std::fs::File;
use std::io;
use std::os::fd::AsRawFd;
use std::path::Path;

const DEVICE: &str = "/dev/kvm";
const GET_API_VERSION: libc::c_ulong = 0xAE00;
/// The one version there has been since 2007; anything else is not KVM.
const API_VERSION: i32 = 12;

/// Why KVM cannot be used, in a full sentence.
///
/// `SYSEMBLE_VM_TEST_KVM` names a file that only has to open for reading and
/// writing: the tests with a pretend QEMU also run where there is no KVM.
pub fn problem() -> Option<String> {
    match std::env::var_os("SYSEMBLE_VM_TEST_KVM").filter(|named| !named.is_empty()) {
        Some(named) => open(Path::new(&named)).err(),
        None => problem_with(Path::new(DEVICE)),
    }
}

pub fn problem_with(device: &Path) -> Option<String> {
    let name = device.display();
    let device = match open(device) {
        Ok(device) => device,
        Err(problem) => return Some(problem),
    };
    // SAFETY: the descriptor is open; the request takes no argument.
    let version = unsafe { libc::ioctl(device.as_raw_fd(), GET_API_VERSION as _, 0) };
    if version < 0 {
        let error = io::Error::last_os_error();
        return Some(format!("{name} does not answer like KVM: {error}."));
    }
    (version != API_VERSION)
        .then(|| format!("{name} has KVM API version {version}; version {API_VERSION} is needed."))
}

fn open(device: &Path) -> Result<File, String> {
    let opened = File::options().read(true).write(true).open(device);
    opened.map_err(|error| {
        let hint = match error.kind() {
            io::ErrorKind::NotFound => {
                "virtualization may be off in the firmware, or the kvm module not loaded"
            }
            io::ErrorKind::PermissionDenied => {
                "this user needs access to it, usually as a member of the group `kvm`"
            }
            _ => "KVM is needed to run a machine",
        };
        format!("cannot open {}: {error}; {hint}.", device.display())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_device_is_named() {
        let problem = problem_with(Path::new("/nonexistent/kvm")).expect("a problem");
        assert!(
            problem.contains("cannot open /nonexistent/kvm"),
            "{problem}"
        );
        assert!(problem.contains("the kvm module"), "{problem}");
    }

    #[test]
    fn a_device_that_is_not_kvm_is_told_apart() {
        let problem = problem_with(Path::new("/dev/null")).expect("a problem");
        assert!(problem.contains("does not answer like KVM"), "{problem}");
    }
}
