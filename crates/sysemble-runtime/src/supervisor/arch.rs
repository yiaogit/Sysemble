//! Which processor the machines beside the emulator have: the host's own.
//!
//! Images of both architectures have the same names and versions (design
//! 0037 §7), so a wrong one is found by what it says of itself, before it
//! fails to start.

use sysemble_api::{ApiError, Arch, ErrorCode, TargetDefinition};

use super::Supervisor;

/// The architecture `name` stands for: an image has Debian's names, a
/// definition and Rust the processor's own.
pub(super) fn named(name: &str) -> Option<Arch> {
    match name {
        "arm64" | "aarch64" => Some(Arch::Aarch64),
        "amd64" | "x86_64" => Some(Arch::X86_64),
        _ => None,
    }
}

/// That of this host; `None` on one that runs no workspaces.
pub(super) fn of_this_host() -> Option<Arch> {
    named(std::env::consts::ARCH)
}

/// As a definition writes it.
pub(super) fn written(arch: Arch) -> &'static str {
    match arch {
        Arch::Aarch64 => "aarch64",
        Arch::X86_64 => "x86_64",
    }
}

/// Why an image that says `image` of itself is of no use on a host of
/// `host`. One that says nothing, or nothing known, is not judged.
pub(super) fn wrong_image(image: Option<&str>, host: Option<Arch>) -> Option<String> {
    let (image, host) = (named(image?)?, host?);
    (image != host).then(|| {
        format!(
            "it is an image for {} hosts, and this one is {}",
            written(image),
            written(host)
        )
    })
}

impl Supervisor {
    /// A workspace is what the host's own processor runs, so its definition
    /// has to say so.
    pub(super) fn refuse_other_arch(&self, target: &TargetDefinition) -> Result<(), ApiError> {
        match self.config.arch {
            Some(here) if target.is_workspace() && target.arch != here => {
                Err(ApiError::invalid(format!(
                    "arch: the workspace is `{}`, and its definition says `{}`",
                    written(here),
                    written(target.arch)
                ))
                .with_next(format!("write `arch: {}`", written(here))))
            }
            _ => Ok(()),
        }
    }

    /// The same for a verdict from elsewhere, which nobody can rewrite.
    pub(super) fn refuse_replay_of_other_arch(
        &self,
        target: &TargetDefinition,
    ) -> Result<(), ApiError> {
        match self.config.arch {
            Some(here)
                if (target.is_workspace() || target.is_peer()) && target.arch != here =>
            {
                Err(ApiError::new(
                    ErrorCode::SysembleHostUnsupported,
                    format!(
                        "the verdict was given on a machine with {}, and this host runs only {} ones; nothing was run",
                        written(target.arch),
                        written(here)
                    ),
                )
                .with_next(format!("replay it on a {} host", written(target.arch))))
            }
            _ => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_image_is_judged_by_what_it_says_of_itself_and_only_then() {
        let host = Some(Arch::X86_64);
        for fine in [Some("amd64"), Some("x86_64"), Some("riscv64"), None] {
            assert_eq!(wrong_image(fine, host), None, "{fine:?}");
        }
        for wrong in ["arm64", "aarch64"] {
            assert!(wrong_image(Some(wrong), host).is_some(), "{wrong}");
            assert_eq!(wrong_image(Some(wrong), None), None, "{wrong}");
        }
        for arch in [Arch::Aarch64, Arch::X86_64] {
            assert_eq!(named(written(arch)), Some(arch));
        }
    }
}
