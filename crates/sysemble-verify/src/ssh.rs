//! The two questions asked of `ssh-keygen -Y`: whose signature this is, and
//! whether it is good. No private key is involved.

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

use crate::NAMESPACE;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SshError {
    /// `ssh-keygen` could not be run.
    Unavailable(String),
    /// It ran and said no.
    Refused(String),
}

fn run(command: &mut Command, input: &[u8]) -> Result<String, SshError> {
    let unavailable = |error: std::io::Error| SshError::Unavailable(error.to_string());
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(unavailable)?;
    if let Some(mut stdin) = child.stdin.take() {
        // It may have refused already and closed its end: its answer counts.
        let _ = stdin.write_all(input);
    }
    let output = child.wait_with_output().map_err(unavailable)?;
    if output.status.success() {
        return Ok(String::from_utf8_lossy(&output.stdout).into_owned());
    }
    let said = String::from_utf8_lossy(&output.stderr);
    Err(SshError::Refused(
        said.lines()
            .find(|line| !line.trim().is_empty())
            .unwrap_or("no matching signer")
            .trim()
            .chars()
            .take(200)
            .collect(),
    ))
}

/// The name under which the signature's key stands in `signers`.
pub fn find_principal(signature: &Path, signers: &Path) -> Result<String, SshError> {
    let said = run(
        Command::new("ssh-keygen")
            .args(["-Y", "find-principals", "-s"])
            .arg(signature)
            .arg("-f")
            .arg(signers),
        &[],
    )?;
    said.lines()
        .next()
        .and_then(|line| line.split(',').next())
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_string)
        .ok_or_else(|| SshError::Refused("no matching signer".to_string()))
}

/// Whether `signature` is `who`'s over `message` in our namespace.
pub fn verify_signature(
    message: &[u8],
    signature: &Path,
    signers: &Path,
    who: &str,
) -> Result<(), SshError> {
    run(
        Command::new("ssh-keygen")
            .args(["-Y", "verify", "-n", NAMESPACE, "-I", who, "-f"])
            .arg(signers)
            .arg("-s")
            .arg(signature),
        message,
    )
    .map(|_| ())
}
