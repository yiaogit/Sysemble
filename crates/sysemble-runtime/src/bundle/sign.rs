//! `evidence.sign`: the customer's own signature on an exported bundle
//! (design 0032 §6).
//!
//! The runtime never opens a private key. It reads the public key, asks the
//! user, and has the user's `ssh-keygen` sign the manifest: with an agent,
//! a hardware key, or a key file that only `ssh-keygen` reads. What is
//! approved is fixed when it is asked for — the manifest's digest and the
//! key's fingerprint are part of the held request — so neither can be
//! exchanged while the request waits.

use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use sysemble_api::{ApiError, ErrorCode, EvidenceSignParams, EvidenceSignResult};
use sysemble_verify as bundle;

use crate::oplog::{Oplog, QueryFilters};

pub(crate) const EXPORT_METHOD: &str = "evidence.export";
pub(crate) const SIGN_METHOD: &str = "evidence.sign";

/// How long the signature may take: someone may have to touch a key or
/// type its passphrase.
const SIGN_TIMEOUT: Duration = Duration::from_secs(120);

/// A public key file is a line.
const PUBLIC_KEY_MAX_BYTES: u64 = 64 * 1024;

/// A request to sign with everything it depends on settled: what is held
/// for approval, and what is carried out once approved.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Order {
    pub dir: String,
    pub key: String,
    pub identity: String,
    pub evidence: String,
    pub manifest_sha256: String,
    pub key_fingerprint: String,
}

impl Order {
    /// The sentence that the person who approves reads. Nothing in it is
    /// the caller's wording.
    pub fn summary(&self) -> String {
        format!(
            "sign the exported bundle of evidence {} (manifest SHA-256 {}) with key {}",
            self.evidence, self.manifest_sha256, self.key_fingerprint
        )
    }
}

/// What the row of a finished export says, after the method's own words;
/// signing looks for it.
pub(crate) fn export_mark(manifest_sha256: &str) -> String {
    format!("manifest={manifest_sha256}")
}

struct PublicKey {
    /// `ssh-ed25519 AAAA…`, as it goes into the list of signers.
    line: String,
    comment: String,
    fingerprint: String,
}

fn parse_public_key(text: &str) -> Option<PublicKey> {
    let mut parts = text.lines().next()?.split_ascii_whitespace();
    let (kind, encoded) = (parts.next()?, parts.next()?);
    let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '@' | '_');
    if !kind.chars().all(plain) {
        return None;
    }
    // The key's own first field repeats its kind.
    let blob = sysemble_api::base64_decode(encoded).ok()?;
    let length = u32::from_be_bytes(blob.get(..4)?.try_into().ok()?) as usize;
    if blob.get(4..4usize.checked_add(length)?)? != kind.as_bytes() {
        return None;
    }
    let digest = sysemble_api::base64_encode(&Sha256::digest(&blob));
    Some(PublicKey {
        line: format!("{kind} {encoded}"),
        comment: parts.collect::<Vec<_>>().join(" "),
        fingerprint: format!("SHA256:{}", digest.trim_end_matches('=')),
    })
}

/// The public half of `key`: the file itself when it is a `.pub`, else the
/// `.pub` beside it. A file without that ending is never opened: it may be
/// a private key.
fn read_public_key(key: &Path) -> Result<PublicKey, ApiError> {
    let file = if key.extension().is_some_and(|ending| ending == "pub") {
        key.to_path_buf()
    } else {
        let mut name = key.as_os_str().to_os_string();
        name.push(".pub");
        PathBuf::from(name)
    };
    let missing = || {
        ApiError::invalid(format!(
            "key: the public key {} cannot be read",
            file.display()
        ))
        .with_next("give the `.pub` file, or a key file that has its `.pub` beside it")
    };
    let metadata = fs::metadata(&file).map_err(|_| missing())?;
    if !metadata.is_file() || metadata.len() > PUBLIC_KEY_MAX_BYTES {
        return Err(missing());
    }
    let text = fs::read_to_string(&file).map_err(|_| missing())?;
    parse_public_key(&text).ok_or_else(|| {
        ApiError::invalid(format!(
            "key: {} is not an OpenSSH public key",
            file.display()
        ))
    })
}

/// One name for a list of signers: a single word without the characters
/// that mean something there.
fn is_identity(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 200
        && !name.starts_with('-')
        && name.chars().all(|c| {
            c.is_ascii_graphic() && !matches!(c, '"' | '\'' | ',' | '*' | '?' | '!' | '#' | '\\')
        })
}

fn absolute(cwd: &Path, path: &str, field: &str) -> Result<PathBuf, ApiError> {
    let path = cwd.join(path);
    if path.is_absolute() {
        Ok(path)
    } else {
        Err(ApiError::invalid(format!(
            "{field}: a relative path needs the caller's directory; give an absolute one"
        )))
    }
}

/// The bundle in `dir`, when it holds, is unsigned, and is one that this
/// runtime exported: the evidence it is about and its manifest.
fn bundle_to_sign(oplog: &Oplog, dir: &Path) -> Result<(String, Vec<u8>), ApiError> {
    let there = |name: &str| fs::symlink_metadata(dir.join(name)).is_ok();
    if !there(bundle::MANIFEST_FILE) {
        return Err(ApiError::new(
            ErrorCode::SysembleNotFound,
            format!("{} is not an exported evidence bundle", dir.display()),
        )
        .with_next("export one first: sysemble evidence export <id> --out <dir>"));
    }
    if there(bundle::SIGNATURE_FILE) || there(bundle::SIGNERS_FILE) {
        return Err(ApiError::invalid(format!(
            "the bundle is signed already; remove {} and {} to sign it again",
            bundle::SIGNATURE_FILE,
            bundle::SIGNERS_FILE
        )));
    }
    let report = bundle::check(dir, None);
    let (true, Some(evidence)) = (report.holds(), report.evidence.clone()) else {
        return Err(ApiError::new(
            ErrorCode::SysembleIntegrity,
            format!(
                "the bundle does not hold together, so it is not signed: {}",
                report.render(bundle::Lang::En).replace('\n', " ").trim()
            ),
        ));
    };
    let manifest = fs::read(dir.join(bundle::MANIFEST_FILE))
        .map_err(|error| ApiError::internal(format!("the manifest cannot be read: {error}")))?;
    // The check above says that the files fit together; only the history
    // says that they are what this runtime wrote. The report and the claims
    // are not repeated anywhere else.
    let mark = export_mark(&bundle::sha256_hex(&manifest));
    let exported = oplog
        .query(&QueryFilters {
            env: Some(evidence.clone()),
            method: Some(EXPORT_METHOD.to_string()),
            result: Some(true),
            ..QueryFilters::default()
        })
        .map_err(|error| ApiError::internal(format!("cannot read the operation log: {error}")))?
        .records
        .iter()
        .any(|record| record.summary.ends_with(&mark));
    if !exported {
        return Err(ApiError::new(
            ErrorCode::SysembleProtected,
            "this runtime did not export the bundle as it is now, so it is not signed",
        )
        .with_next(format!(
            "export it again: sysemble evidence export {evidence} --out <dir>"
        )));
    }
    Ok((evidence, manifest))
}

/// Every check that can be made before asking, and the order to ask for.
pub(crate) fn plan(
    oplog: &Oplog,
    params: &EvidenceSignParams,
    cwd: &Path,
) -> Result<Order, ApiError> {
    let dir = absolute(cwd, &params.dir, "dir")?;
    let key = absolute(cwd, &params.key, "key")?;
    let public = read_public_key(&key)?;
    let identity = match &params.identity {
        Some(name) if is_identity(name) => name.clone(),
        Some(_) => {
            return Err(ApiError::invalid(
                "identity: one word of plain characters, without quotes, commas or wildcards",
            ))
        }
        None if is_identity(&public.comment) => public.comment.clone(),
        None => {
            return Err(ApiError::invalid(
                "identity: the public key has no comment that can serve as a name; give one",
            ))
        }
    };
    let (evidence, manifest) = bundle_to_sign(oplog, &dir)?;
    Ok(Order {
        dir: dir.to_string_lossy().into_owned(),
        key: key.to_string_lossy().into_owned(),
        identity,
        evidence,
        manifest_sha256: bundle::sha256_hex(&manifest),
        key_fingerprint: public.fingerprint,
    })
}

/// Carry out an approved order. Everything is looked at again: what was
/// approved is this manifest and this key.
pub(crate) fn carry_out(
    home: &Path,
    oplog: &Oplog,
    order: &Order,
    cancelled: &dyn Fn() -> bool,
) -> Result<EvidenceSignResult, ApiError> {
    let dir = Path::new(&order.dir);
    let key = Path::new(&order.key);
    let public = read_public_key(key)?;
    let changed = |what: &str| {
        ApiError::new(
            ErrorCode::SysembleIntegrity,
            format!("{what} is not the one that was approved, so nothing was signed"),
        )
    };
    if public.fingerprint != order.key_fingerprint {
        return Err(changed("the key"));
    }
    let (evidence, manifest) = bundle_to_sign(oplog, dir)?;
    if evidence != order.evidence || bundle::sha256_hex(&manifest) != order.manifest_sha256 {
        return Err(changed("the bundle"));
    }
    // The bytes that were looked at are the ones that are signed: they go to
    // `ssh-keygen` through its standard input, not by the file's name.
    let signature = sign(key, &manifest, cancelled)?;
    let signers = format!(
        "{} namespaces=\"{}\" {}\n",
        order.identity,
        bundle::NAMESPACE,
        public.line
    );
    let place = Private::new(home)?;
    let (signature_file, signers_file) = (
        place.write("signature", &signature)?,
        place.write("signers", signers.as_bytes())?,
    );
    bundle::verify_signature(&manifest, &signature_file, &signers_file, &order.identity).map_err(
        |error| {
            ApiError::new(
                ErrorCode::SysembleIntegrity,
                format!(
                    "the signature that was made does not verify, so it was not kept: {error:?}"
                ),
            )
        },
    )?;
    let written = |name: &str, bytes: &[u8]| -> Result<String, ApiError> {
        let path = dir.join(name);
        // Never through a link and never over something.
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .and_then(|mut file| file.write_all(bytes))
            .map_err(|error| ApiError::internal(format!("{name} could not be written: {error}")))?;
        Ok(path.to_string_lossy().into_owned())
    };
    let signers_path = written(bundle::SIGNERS_FILE, signers.as_bytes())?;
    let signature_path = written(bundle::SIGNATURE_FILE, &signature).inspect_err(|_| {
        let _ = fs::remove_file(dir.join(bundle::SIGNERS_FILE));
    })?;
    Ok(EvidenceSignResult {
        evidence,
        dir: order.dir.clone(),
        manifest_sha256: order.manifest_sha256.clone(),
        signature: signature_path,
        signers: signers_path,
        identity: order.identity.clone(),
        key_fingerprint: order.key_fingerprint.clone(),
    })
}

/// `ssh-keygen -Y sign` over `message`.
fn sign(key: &Path, message: &[u8], cancelled: &dyn Fn() -> bool) -> Result<Vec<u8>, ApiError> {
    use std::os::unix::process::CommandExt;
    let mut child = Command::new("ssh-keygen")
        .args(["-Y", "sign", "-n", bundle::NAMESPACE, "-f"])
        .arg(key)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        // Not the terminal of whoever started the runtime: a passphrase is
        // asked for by the user's own askpass program or agent.
        .process_group(0)
        .spawn()
        .map_err(|error| {
            ApiError::new(
                ErrorCode::SysembleHostUnsupported,
                format!("ssh-keygen cannot be run on this system: {error}"),
            )
        })?;
    // Each stream on its own thread: none of them can hold up the limit.
    let mut stdin = child.stdin.take();
    let message = message.to_vec();
    std::thread::spawn(move || {
        if let Some(stdin) = stdin.as_mut() {
            let _ = stdin.write_all(&message);
        }
    });
    let collect = |stream: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            if let Some(stream) = stream {
                let _ = stream.take(1 << 20).read_to_end(&mut bytes);
            }
            bytes
        })
    };
    let out = collect(
        child
            .stdout
            .take()
            .map(|s| Box::new(s) as Box<dyn Read + Send>),
    );
    let err = collect(
        child
            .stderr
            .take()
            .map(|s| Box::new(s) as Box<dyn Read + Send>),
    );
    let deadline = Instant::now() + SIGN_TIMEOUT;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if cancelled() || Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(if cancelled() {
                    ApiError::new(ErrorCode::SysembleCancelled, "the signing was cancelled")
                } else {
                    ApiError::new(
                        ErrorCode::SysembleTimeout,
                        "ssh-keygen did not sign in time; was the key touched or its passphrase given?",
                    )
                });
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            Err(error) => {
                return Err(ApiError::internal(format!(
                    "waiting for ssh-keygen failed: {error}"
                )))
            }
        }
    };
    let signature = out.join().unwrap_or_default();
    if status.success() && signature.starts_with(b"-----BEGIN SSH SIGNATURE-----") {
        return Ok(signature);
    }
    let said = String::from_utf8_lossy(&err.join().unwrap_or_default())
        .lines()
        .filter(|line| !line.starts_with("Signing data"))
        .collect::<Vec<_>>()
        .join(" ");
    Err(ApiError::invalid(format!(
        "ssh-keygen did not sign: {}",
        said.chars()
            .filter(|c| !c.is_control())
            .take(300)
            .collect::<String>()
    ))
    .with_next("is the key in the agent (ssh-add -L), or its private file beside the .pub?"))
}

/// A directory only the user can read, gone when dropped.
struct Private(PathBuf);

impl Private {
    fn new(home: &Path) -> Result<Self, ApiError> {
        use std::os::unix::fs::DirBuilderExt;
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = home.join(format!(
            ".signing-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::SeqCst)
        ));
        fs::DirBuilder::new()
            .mode(0o700)
            .create(&dir)
            .map_err(|error| ApiError::internal(format!("cannot make a directory: {error}")))?;
        Ok(Private(dir))
    }

    fn write(&self, name: &str, bytes: &[u8]) -> Result<PathBuf, ApiError> {
        let path = self.0.join(name);
        fs::write(&path, bytes)
            .map_err(|error| ApiError::internal(format!("cannot write a file: {error}")))?;
        Ok(path)
    }
}

impl Drop for Private {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// The parameters of a held request as they were settled.
pub(crate) fn order_of(params: &Value) -> Result<Order, ApiError> {
    serde_json::from_value(params.clone())
        .map_err(|error| ApiError::internal(format!("the held request cannot be read: {error}")))
}
