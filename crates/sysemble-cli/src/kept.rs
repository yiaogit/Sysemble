//! `audit --draft FILE` and `--findings FILE`: the declaration that was
//! drafted from a disk, and every single finding, as files of the person's.
//! This command line writes them; the runtime never hears of the files.

use std::io::Write as _;
use std::path::Path;

use serde_json::Value;
use sysemble_runtime::audit::declaration::draft_text;

use crate::error::CliError;
use crate::registry_cli::WriteTo;

/// Whether the file can be written when the look is done: said before it
/// begins. It never takes the place of a file that is there.
pub fn may_be_written(file: &WriteTo) -> Result<(), CliError> {
    let WriteTo { field, path } = file;
    let place = Path::new(path);
    if place.symlink_metadata().is_ok() {
        return Err(CliError::invalid(format!(
            "`{path}` is already there, and is not overwritten"
        ))
        .with_next(format!(
            "choose another name for --{field}, or remove the file first"
        )));
    }
    let parent = place
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    if place.file_name().is_none() || !parent.is_dir() {
        return Err(CliError::invalid(format!(
            "`--{field} {path}`: there is no directory `{}` to write the file to",
            parent.display()
        )));
    }
    Ok(())
}

/// Write what `result` has for the file, and say what was done. Without it
/// there is no file.
pub fn write(file: &WriteTo, result: &Value) -> Result<String, CliError> {
    let WriteTo { field, path } = file;
    let what = &result[*field];
    if what.is_null() {
        return Ok(format!(
            "{field}: none came back, so `{path}` was not written"
        ));
    }
    let failed = |why: String| CliError::internal(format!("cannot write `{path}`: {why}"));
    let (text, said) = match (*field, what.as_str()) {
        ("draft", _) => {
            let image = result["image"].as_str().unwrap_or("?");
            let text = drafted(image, what).map_err(failed)?;
            let said = "; read it and strike out what should not be on the disk before you use it";
            (text, said.to_string())
        }
        (_, Some(text)) => {
            let lines = text.lines().count();
            (text.to_string(), format!(", {lines} lines"))
        }
        _ => return Err(failed("what came back is no text".to_string())),
    };
    let mut place = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|error| failed(error.to_string()))?;
    place
        .write_all(text.as_bytes())
        .and_then(|()| place.flush())
        .map_err(|error| {
            let _ = std::fs::remove_file(path);
            failed(error.to_string())
        })?;
    Ok(format!("{field}: written to {path}{said}"))
}

/// The declaration drafted from the disk `image`, with what it is above it.
fn drafted(image: &str, draft: &Value) -> Result<String, String> {
    let draft = serde_json::from_value(draft.clone())
        .map_err(|error| format!("the draft is not a declaration: {error}"))?;
    let heading = sysemble_api::i18n::fill(
        crate::lang::current(),
        "从盘 {image} 上写出的草稿：它照着盘上已有的东西写，所以在这块盘上什么也查不出来。\
         要由人读过，把不该有的删掉，再拿来用。",
        &[("image", &image)],
    );
    draft_text(&draft, &heading)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn file(field: &'static str, path: &Path) -> WriteTo {
        WriteTo {
            field,
            path: path.display().to_string(),
        }
    }

    #[test]
    fn a_draft_says_what_it_is_and_takes_no_files_place() {
        let dir = std::env::temp_dir().join(format!("sysemble-kept-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("system.yaml");
        let draft = file("draft", &path);
        may_be_written(&draft).unwrap();
        let mut result = json!({
            "image": "out/disk.raw", "findings": "{\"rule\":\"a\"}\n{\"rule\":\"b\"}\n",
            "draft": {"apiVersion": "sysemble.dev/system/v1", "name": "Fieldbox", "ports": [23]},
        });
        let said = write(&draft, &result).unwrap();
        assert!(said.starts_with("draft: written to "), "{said}");
        assert!(said.contains("; read it and strike out"), "{said}");
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(
            text.starts_with("# Drafted from the disk out/disk.raw: "),
            "{text}"
        );
        let system = sysemble_runtime::audit::declaration::read(text.as_bytes()).unwrap();
        assert_eq!(system.name, "Fieldbox");

        // Said before the look, and not done after it either.
        let refused = may_be_written(&draft).unwrap_err();
        assert_eq!(refused.exit_code(), 64);
        assert!(refused.message().contains("already there"), "{refused}");
        write(&draft, &result).unwrap_err();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
        for nowhere in [dir.join("none/system.yaml"), "..".into()] {
            let refused = may_be_written(&file("findings", &nowhere));
            assert!(refused.is_err(), "{}", nowhere.display());
        }

        // The list of findings goes into its file as it came.
        let list = file("findings", &dir.join("all.jsonl"));
        let said = write(&list, &result).unwrap();
        assert!(said.ends_with("all.jsonl, 2 lines"), "{said}");
        let kept = std::fs::read_to_string(&list.path).unwrap();
        assert_eq!(kept, result["findings"].as_str().unwrap());
        result["findings"] = Value::Null;
        let none = file("findings", &dir.join("none.jsonl"));
        assert!(write(&none, &result).unwrap().contains("none came back"));
        assert!(!Path::new(&none.path).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
