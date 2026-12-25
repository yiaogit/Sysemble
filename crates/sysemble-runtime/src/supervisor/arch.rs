//! Which processor the machines beside the emulator have: the host's own.
//!
//! Images of both architectures have the same names and versions (design
//! 0037 §7), so a wrong one is found by what it says of itself, before it
//! fails to start.

use sysemble_api::{ApiError, Arch, ErrorCode, TargetDefinition};

use super::Supervisor;
use crate::target::service::parse_definition_on;

/// The architecture `name` stands for: an image has Debian's names, a
/// definition and Rust the processor's own.
pub(crate) fn named(name: &str) -> Option<Arch> {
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

/// Why an image that says `image` of itself is of no use on a host of
/// `host`. One that says nothing, or nothing known, is not judged.
pub(crate) fn wrong_image(image: Option<&str>, host: Option<Arch>) -> Option<String> {
    let (image, host) = (named(image?)?, host?);
    (image != host).then(|| {
        format!(
            "it is an image for {} hosts, and this one is {}",
            image.as_str(),
            host.as_str()
        )
    })
}

/// Which of the architectures a verdict from elsewhere names is not the
/// host's: `written` in its definition, `recorded` in its evidence, which
/// says it also when the definition leaves it out.
fn elsewhere(written: Option<Arch>, recorded: Option<Arch>, here: Arch) -> Option<Arch> {
    [recorded, written]
        .into_iter()
        .flatten()
        .find(|arch| *arch != here)
}

impl Supervisor {
    /// What a machine beside the emulator runs on, for the evidence: this
    /// host's processor, whatever the definition says or leaves out.
    pub(super) fn arch_beside(&self, target: &TargetDefinition) -> Arch {
        self.config.arch.or(target.arch).unwrap_or(Arch::Aarch64)
    }

    /// The definition of a target that is to be made, or judged, here. One
    /// beside the workspace has this host's processor or is refused, before
    /// anything is touched.
    pub(super) fn definition_for_here(&self, text: &[u8]) -> Result<TargetDefinition, ApiError> {
        parse_definition_on(text, self.config.arch)
    }

    /// A workspace is what the host's own processor runs, so its definition
    /// says that or nothing.
    pub(super) fn refuse_other_arch(&self, target: &TargetDefinition) -> Result<(), ApiError> {
        match (self.config.arch, target.arch) {
            (Some(here), Some(other)) if target.is_workspace() && other != here => {
                Err(ApiError::invalid(format!(
                    "arch: the workspace is `{}`, and its definition says `{}`",
                    here.as_str(),
                    other.as_str()
                ))
                .with_next(format!("write `arch: {}` or leave it out", here.as_str())))
            }
            _ => Ok(()),
        }
    }

    /// The same for a verdict from elsewhere, which nobody can rewrite.
    /// `recorded` is what its evidence says the machine was.
    pub(super) fn refuse_replay_of_other_arch(
        &self,
        target: &TargetDefinition,
        recorded: &serde_json::Value,
    ) -> Result<(), ApiError> {
        let Some(here) = self.config.arch else {
            return Ok(());
        };
        if !(target.is_workspace() || target.is_peer()) {
            return Ok(());
        }
        let recorded = recorded.as_str().and_then(named);
        match elsewhere(target.arch, recorded, here) {
            Some(other) => Err(ApiError::new(
                ErrorCode::SysembleHostUnsupported,
                format!(
                    "the verdict was given on a machine with {}, and this host runs only {} ones; nothing was run",
                    other.as_str(),
                    here.as_str()
                ),
            )
            .with_next(format!("replay it on a {} host", other.as_str()))),
            None => Ok(()),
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
            assert_eq!(named(arch.as_str()), Some(arch));
        }
    }

    #[test]
    fn the_evidence_says_where_a_verdict_was_given_when_its_definition_does_not() {
        let (mac, linux) = (Arch::Aarch64, Arch::X86_64);
        assert_eq!(elsewhere(None, Some(mac), linux), Some(mac));
        assert_eq!(elsewhere(Some(mac), None, linux), Some(mac));
        assert_eq!(elsewhere(Some(mac), Some(linux), linux), Some(mac));
        assert_eq!(elsewhere(None, Some(linux), linux), None);
        assert_eq!(elsewhere(Some(linux), Some(linux), linux), None);
        assert_eq!(elsewhere(None, None, linux), None);
    }
}
