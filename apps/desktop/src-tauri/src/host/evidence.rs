//! One file of a piece of evidence, for the Evidence page (design 0020 §6):
//! the last frame as an image, the end of a serial log as text.
//!
//! Only files the runtime lists for that evidence are read, from the
//! directory it names; a link or anything that is not a plain file is not.

use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use serde::Serialize;
use serde_json::json;
use sysemble_api::{is_evidence_id, EvidenceGetResult};

use super::dashboard::{InProcessCaller, UiError};

/// The largest picture shown.
pub const IMAGE_MAX_BYTES: u64 = 4 * 1024 * 1024;
/// How much of the end of a text file is shown.
pub const TEXT_TAIL_BYTES: u64 = 64 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct EvidenceFileView {
    pub path: String,
    /// `image` (a `data:` URL in `data`) or `text`.
    pub kind: String,
    pub data: String,
    /// Only the end of the file is in `data`.
    pub truncated: bool,
}

fn refuse(message: impl Into<String>) -> UiError {
    UiError::internal("evidence_file", message)
}

pub fn evidence_file(
    caller: &dyn InProcessCaller,
    id: &str,
    path: &str,
) -> Result<EvidenceFileView, UiError> {
    if !is_evidence_id(id) {
        return Err(refuse(format!("`{id}` is not an evidence id")));
    }
    let relative = Path::new(path);
    if relative.is_absolute()
        || relative
            .components()
            .any(|part| !matches!(part, std::path::Component::Normal(_)))
    {
        return Err(refuse(format!(
            "`{path}` is not a path inside the evidence"
        )));
    }
    let got = caller
        .call_in_process("evidence.get", json!({ "id": id }))
        .map_err(|error| UiError::from_api("evidence.get", error))?;
    let got: EvidenceGetResult =
        serde_json::from_value(got).map_err(|error| refuse(error.to_string()))?;
    let Some(listed) = got.files.iter().find(|file| file.path == path) else {
        return Err(refuse(format!("evidence {id} has no file `{path}`")));
    };
    let full = Path::new(&got.dir).join(&listed.path);
    let metadata = fs::symlink_metadata(&full).map_err(|error| refuse(error.to_string()))?;
    if !metadata.is_file() {
        return Err(refuse(format!("`{path}` is not a plain file")));
    }
    let image = path.ends_with(".png");
    if image {
        if metadata.len() > IMAGE_MAX_BYTES {
            return Err(refuse(format!("`{path}` is too large to show")));
        }
        let bytes = fs::read(&full).map_err(|error| refuse(error.to_string()))?;
        return Ok(EvidenceFileView {
            path: path.to_string(),
            kind: "image".to_string(),
            data: format!("data:image/png;base64,{}", base64(&bytes)),
            truncated: false,
        });
    }
    let mut file = fs::File::open(&full).map_err(|error| refuse(error.to_string()))?;
    let truncated = metadata.len() > TEXT_TAIL_BYTES;
    if truncated {
        file.seek(SeekFrom::End(-(TEXT_TAIL_BYTES as i64)))
            .map_err(|error| refuse(error.to_string()))?;
    }
    let mut bytes = Vec::new();
    file.take(TEXT_TAIL_BYTES)
        .read_to_end(&mut bytes)
        .map_err(|error| refuse(error.to_string()))?;
    Ok(EvidenceFileView {
        path: path.to_string(),
        kind: "text".to_string(),
        data: String::from_utf8_lossy(&bytes).into_owned(),
        truncated,
    })
}

/// Standard base64 with padding.
fn base64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        out.push(TABLE[(n >> 18) as usize & 63] as char);
        out.push(TABLE[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            TABLE[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;
    use sysemble_api::ApiError;

    struct Store {
        dir: std::path::PathBuf,
        files: Vec<&'static str>,
    }

    impl InProcessCaller for Store {
        fn call_in_process(&self, method: &str, params: Value) -> Result<Value, ApiError> {
            assert_eq!(method, "evidence.get");
            assert_eq!(params["id"], "e3");
            let manifest = serde_json::from_str::<Value>(include_str!(
                "../../tests/fixtures/evidence-manifest.json"
            ))
            .unwrap();
            Ok(json!({
                "manifest": manifest,
                "files": self.files.iter().map(|path| json!({"path": path, "size": 0, "sha256": "0".repeat(64)})).collect::<Vec<_>>(),
                "digest": "0".repeat(64),
                "dir": self.dir.display().to_string(),
            }))
        }
    }

    #[test]
    fn base64_is_the_standard_one() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
    }

    #[test]
    fn only_listed_plain_files_are_read() {
        let dir = std::env::temp_dir().join(format!("sysemble-ev-{}", std::process::id()));
        fs::create_dir_all(dir.join("frames")).unwrap();
        fs::create_dir_all(dir.join("serial")).unwrap();
        fs::write(dir.join("frames/1.png"), b"\x89PNG").unwrap();
        fs::write(
            dir.join("serial/boot-1"),
            "x".repeat(TEXT_TAIL_BYTES as usize + 10) + "END",
        )
        .unwrap();
        let _ = std::os::unix::fs::symlink("/etc/hostname", dir.join("link.png"));
        let store = Store {
            dir: dir.clone(),
            files: vec!["frames/1.png", "serial/boot-1", "link.png"],
        };
        let image = evidence_file(&store, "e3", "frames/1.png").unwrap();
        assert_eq!(image.kind, "image");
        assert_eq!(image.data, "data:image/png;base64,iVBORw==");
        let text = evidence_file(&store, "e3", "serial/boot-1").unwrap();
        assert!(text.truncated);
        assert!(text.data.ends_with("END"));
        assert_eq!(text.data.len() as u64, TEXT_TAIL_BYTES);
        assert!(evidence_file(&store, "e3", "link.png").is_err());
        assert!(evidence_file(&store, "e3", "manifest.json").is_err());
        assert!(evidence_file(&store, "../e3", "frames/1.png").is_err());
        for path in [
            "/etc/hostname",
            "../e3/frames/1.png",
            "frames/../frames/1.png",
        ] {
            assert!(evidence_file(&store, "e3", path).is_err(), "{path}");
        }
        let _ = fs::remove_dir_all(&dir);
    }

    /// The path check stands on its own: even when the runtime's listing
    /// names a path that leaves the evidence (a damaged or forged manifest),
    /// and a file is really there, nothing is read.
    #[test]
    fn a_listed_path_that_leaves_the_evidence_is_refused() {
        let root = std::env::temp_dir().join(format!("sysemble-ev-out-{}", std::process::id()));
        let dir = root.join("e3");
        fs::create_dir_all(dir.join("frames")).unwrap();
        fs::write(root.join("secret.png"), b"\x89PNG").unwrap();
        fs::write(dir.join("frames/1.png"), b"\x89PNG").unwrap();
        let absolute: &'static str = Box::leak(
            root.join("secret.png")
                .display()
                .to_string()
                .into_boxed_str(),
        );
        let store = Store {
            dir: dir.clone(),
            files: vec![
                "../secret.png",
                absolute,
                "frames/../../secret.png",
                "./frames/1.png",
            ],
        };
        for path in [
            "../secret.png",
            absolute,
            "frames/../../secret.png",
            "./frames/1.png",
        ] {
            let error = evidence_file(&store, "e3", path).expect_err(path);
            assert!(
                error.message.contains("is not a path inside the evidence"),
                "{path}: refused for another reason: {}",
                error.message
            );
        }
        // The same file under its plain name is read.
        assert!(evidence_file(
            &Store {
                dir: dir.clone(),
                files: vec!["frames/1.png"],
            },
            "e3",
            "frames/1.png"
        )
        .is_ok());
        let _ = fs::remove_dir_all(&root);
    }
}
