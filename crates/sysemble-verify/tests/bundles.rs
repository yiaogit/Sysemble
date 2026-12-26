//! A good bundle, and every way of tampering with one. The bundles are made
//! here by hand, from the format's description alone (design 0032 §2).

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::{json, Value};
use sysemble_verify::{check, listing, row_hash, sha256_hex, Lang};

struct Bundle(PathBuf);

impl Drop for Bundle {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

const CHECK: &str = "apiVersion: sysemble.dev/check/v1\n";

fn row(seq: u64, prev: &str, method: &str, job: Option<&str>, extra: Value) -> Value {
    let mut row = json!({
        "seq": seq, "ts": "2026-12-24T10:00:00.000Z", "session": "s", "actor": "agent",
        "method": method, "target": "dev", "params_sha256": "0".repeat(64),
        "summary": "", "result": "ok", "duration_ms": 1, "job": job, "prev": prev,
    });
    for (name, value) in extra.as_object().unwrap() {
        row[name] = value.clone();
    }
    let fields: BTreeMap<String, Value> = serde_json::from_value(row.clone()).unwrap();
    row["hash"] = json!(row_hash(&fields));
    row
}

impl Bundle {
    /// A temporary directory that holds the bundle in `out` and whatever
    /// else a test needs beside it.
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "sysemble-verify-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = fs::remove_dir_all(&root);
        let bundle = Bundle(root);
        let step = json!({
            "index": 1, "kind": "assert", "verdict": "fail", "reason": null,
            "detail": "the output is \"2.0\"", "started_at": "2026-12-24T10:00:01.000Z",
            "finished_at": "2026-12-24T10:00:02.000Z", "exit_code": 0,
        });
        let mut sealed_step = step.clone();
        sealed_step["params"] = json!({"exec": "cat /etc/version"});
        let sealed = json!({
            "id": "e2", "created_at": "2026-12-24T10:00:03.000Z", "job": "jabcdefghij",
            "workspace": "dev",
            "inputs": {
                "files": [{"role": "image", "path": "out/disk.img", "sha256": "1".repeat(64), "size": 3}],
                "check_file": "checks/version.yaml", "check_sha256": sha256_hex(CHECK.as_bytes()),
                "target_sha256": "2".repeat(64), "runtime_version": "0.0.1",
            },
            "environment": "virtualized",
            "origin": {"workspace": "dev", "checkpoint": "c3", "stage": null},
            "verdict": "fail", "reason": null,
            "tally": {"pass": 0, "fail": 1, "inconclusive": 0},
            "runs": [{"run": 1, "verdict": "fail", "reason": null, "steps": [sealed_step]}],
            "limitations": [],
        });
        bundle.write("evidence/manifest.json", &sealed.to_string());
        bundle.write("evidence/check.yaml", CHECK);
        bundle.write("evidence/steps/1/stdout", "2.0\n");
        let mut told = step;
        told["target"] = Value::Null;
        told["files"] = json!(["evidence/steps/1/stdout"]);
        bundle.write(
            "verdict.json",
            &json!({
                "format": "sysemble.dev/evidence-bundle/v1", "evidence": "e2",
                "job": "jabcdefghij", "created_at": "2026-12-24T10:00:03.000Z",
                "runtime_version": "0.0.1", "verdict": "fail", "reason": null,
                "tally": {"pass": 0, "fail": 1, "inconclusive": 0},
                "machine": {
                    "workspace": "dev", "checkpoint": "c3", "stage": null,
                    "environment": "virtualized", "base_image": null, "base_image_sha256": null,
                    "images": sealed["inputs"]["files"],
                },
                "check": {
                    "path": "checks/version.yaml", "sha256": sha256_hex(CHECK.as_bytes()),
                    "file": "evidence/check.yaml", "file_sha256": sha256_hex(CHECK.as_bytes()),
                    "masked": false,
                },
                "runs": [{"run": 1, "verdict": "fail", "reason": null, "steps": [told]}],
                "comparison": null, "limitations": [], "registered": {},
                "a_later_field": "is ignored",
            })
            .to_string(),
        );
        bundle.write("report.html", "<!DOCTYPE html>\n");
        bundle.chain();
        bundle.list();
        bundle
    }

    fn dir(&self) -> PathBuf {
        self.0.join("out")
    }

    fn write(&self, name: &str, text: &str) {
        let path = self.dir().join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn json(&self, name: &str) -> Value {
        serde_json::from_slice(&fs::read(self.dir().join(name)).unwrap()).unwrap()
    }

    /// Change a JSON file and bring the manifest up to date, as someone who
    /// covers his tracks would.
    fn edit(&self, name: &str, change: impl FnOnce(&mut Value)) {
        let mut value = self.json(name);
        change(&mut value);
        self.write(name, &value.to_string());
        self.list();
    }

    fn files(&self) -> BTreeMap<String, String> {
        fn walk(root: &Path, dir: &Path, found: &mut BTreeMap<String, String>) {
            for entry in fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    walk(root, &path, found);
                } else {
                    let name = path.strip_prefix(root).unwrap().to_str().unwrap();
                    found.insert(name.to_string(), sha256_hex(&fs::read(&path).unwrap()));
                }
            }
        }
        let mut found = BTreeMap::new();
        walk(&self.dir(), &self.dir(), &mut found);
        found
    }

    /// Four rows: the one before, the request, someone else's, the seal.
    fn chain(&self) {
        let inside: BTreeMap<String, String> = self
            .files()
            .into_iter()
            .filter_map(|(path, sha256)| {
                Some((path.strip_prefix("evidence/")?.to_string(), sha256))
            })
            .collect();
        let digest = sha256_hex(listing(&inside).as_bytes());
        let withheld = |row: &Value| json!({"seq": row["seq"], "prev": row["prev"], "hash": row["hash"], "withheld": true});
        let hash = |row: &Value| row["hash"].as_str().unwrap().to_string();
        let before = row(7, &"9".repeat(64), "env.exec", None, json!({}));
        let asked = row(
            8,
            &hash(&before),
            "verify.run",
            Some("jabcdefghij"),
            json!({}),
        );
        let other = row(
            9,
            &hash(&asked),
            "env.exec",
            None,
            json!({"summary": "exec: not yours"}),
        );
        let seal = row(
            10,
            &hash(&other),
            "evidence.seal",
            Some("jabcdefghij"),
            json!({"target": "e2", "params_sha256": digest}),
        );
        let text: String = [withheld(&before), asked, withheld(&other), seal.clone()]
            .iter()
            .map(|row| format!("{row}\n"))
            .collect();
        self.write("history.jsonl", &text);
        let mut verdict = self.json("verdict.json");
        verdict["registered"] =
            json!({"seq": 10, "at": seal["ts"], "digest": digest, "hash": seal["hash"]});
        self.write("verdict.json", &verdict.to_string());
    }

    fn list(&self) {
        let mut files = self.files();
        files.retain(|name, _| !name.starts_with("MANIFEST") && name != "SIGNERS");
        self.write("MANIFEST.sha256", &listing(&files));
    }

    fn problems(&self) -> Vec<&'static str> {
        let report = check(&self.dir(), None);
        assert_eq!(report.holds(), report.problems().is_empty());
        report.problems()
    }

    /// A throwaway key `name` beside the bundle; its public half.
    fn key(&self, name: &str) -> String {
        let made = Command::new("ssh-keygen")
            .args(["-q", "-t", "ed25519", "-N", "", "-C", "", "-f"])
            .arg(self.0.join(name))
            .status()
            .unwrap();
        assert!(made.success());
        let text = fs::read_to_string(self.0.join(format!("{name}.pub"))).unwrap();
        text.trim().to_string()
    }

    fn sign(&self, name: &str) {
        let manifest = self.dir().join("MANIFEST.sha256");
        let _ = fs::remove_file(self.dir().join("MANIFEST.sha256.sig"));
        let signed = Command::new("ssh-keygen")
            .args(["-q", "-Y", "sign", "-n", "sysemble-evidence", "-f"])
            .arg(self.0.join(name))
            .arg(manifest)
            .output()
            .unwrap();
        assert!(signed.status.success(), "{signed:?}");
    }

    fn signers(&self, place: &str, who: &str, public: &str) -> PathBuf {
        let path = self.0.join(place);
        let line = format!("{who} namespaces=\"sysemble-evidence\" {public}\n");
        fs::write(&path, line).unwrap();
        path
    }
}

fn no_ssh_keygen() -> bool {
    let absent = Command::new("ssh-keygen").arg("-?").output().is_err();
    if absent {
        eprintln!("skipped: ssh-keygen is not installed here");
    }
    absent
}

#[test]
fn a_good_bundle_holds_and_says_so_in_three_languages() {
    let bundle = Bundle::new();
    let report = check(&bundle.dir(), None);
    assert!(report.holds(), "{}", report.render(Lang::En));
    let english = report.render(Lang::En);
    assert!(
        english.contains("evidence e2, stated verdict: failed"),
        "{english}"
    );
    assert!(english.contains("4 rows; 2 of them"), "{english}");
    assert!(english.contains("not signed"), "{english}");
    assert!(report.render(Lang::Zh).contains("全部成立"));
    assert!(report.render(Lang::Es).contains("Todo se cumple"));
    // Looking at the folder in a file manager breaks nothing.
    bundle.write(".DS_Store", "x");
    assert!(bundle.problems().is_empty());
}

#[test]
fn a_changed_a_removed_and_an_added_file_are_found() {
    let bundle = Bundle::new();
    bundle.write("evidence/steps/1/stdout", "1.0\n");
    assert_eq!(bundle.problems(), ["files.changed"]);
    let bundle = Bundle::new();
    fs::remove_file(bundle.dir().join("evidence/steps/1/stdout")).unwrap();
    assert_eq!(bundle.problems(), ["files.missing"]);
    let bundle = Bundle::new();
    bundle.write("evidence/steps/1/stderr", "");
    assert_eq!(bundle.problems(), ["files.unlisted"]);
    // A link is not a file of a bundle.
    let bundle = Bundle::new();
    std::os::unix::fs::symlink("/etc/hosts", bundle.dir().join("extra")).unwrap();
    assert_eq!(bundle.problems(), ["files.unreadable"]);
}

#[test]
fn a_tampered_file_is_found_although_the_manifest_was_made_again() {
    let bundle = Bundle::new();
    bundle.write("evidence/steps/1/stdout", "1.0\n");
    bundle.list();
    assert_eq!(bundle.problems(), ["history.other_evidence"]);
}

#[test]
fn a_broken_chain_is_found_wherever_it_is_broken() {
    let lines = |bundle: &Bundle| -> Vec<Value> {
        fs::read_to_string(bundle.dir().join("history.jsonl"))
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    };
    let put = |bundle: &Bundle, rows: &[Value]| {
        let text: String = rows.iter().map(|row| format!("{row}\n")).collect();
        bundle.write("history.jsonl", &text);
        bundle.list();
    };
    // The content of a row.
    let bundle = Bundle::new();
    let mut rows = lines(&bundle);
    rows[1]["actor"] = json!("user");
    put(&bundle, &rows);
    assert_eq!(bundle.problems(), ["history.changed"]);
    // A row taken out.
    let bundle = Bundle::new();
    let mut rows = lines(&bundle);
    rows.remove(2);
    put(&bundle, &rows);
    assert_eq!(bundle.problems(), ["history.broken"]);
    // A row whose hash was made again: the next one gives it away.
    let bundle = Bundle::new();
    let mut rows = lines(&bundle);
    rows[1]["actor"] = json!("user");
    let fields: BTreeMap<String, Value> = serde_json::from_value(rows[1].clone()).unwrap();
    rows[1]["hash"] = json!(row_hash(&fields));
    put(&bundle, &rows);
    assert_eq!(bundle.problems(), ["history.broken"]);
    // The registration cut off, and hidden behind "withheld".
    let bundle = Bundle::new();
    let mut rows = lines(&bundle);
    rows.pop();
    put(&bundle, &rows);
    assert_eq!(bundle.problems(), ["history.not_registered"]);
    let bundle = Bundle::new();
    let mut rows = lines(&bundle);
    rows[3]["withheld"] = json!(true);
    put(&bundle, &rows);
    assert!(bundle.problems().contains(&"history.bad_row"));
    // Nothing at all.
    let bundle = Bundle::new();
    put(&bundle, &[]);
    assert_eq!(bundle.problems(), ["history.absent"]);
}

#[test]
fn a_verdict_that_says_something_else_than_the_evidence_is_found() {
    type Change = fn(&mut Value);
    let changes: [Change; 8] = [
        |v| v["verdict"] = json!("pass"),
        |v| v["runs"][0]["steps"][0]["verdict"] = json!("pass"),
        |v| v["machine"]["checkpoint"] = json!("c9"),
        |v| v["machine"]["images"] = json!([]),
        |v| v["check"]["file_sha256"] = json!("0"),
        |v| v["tally"]["fail"] = json!(0),
        |v| v["runs"] = json!([]),
        |v| {
            v["comparison"] = json!({"role": "head", "effect": "caused",
                "base": {"evidence": "e1", "result": "fail"},
                "head": {"evidence": "e2", "result": "pass"}})
        },
    ];
    for (number, change) in changes.into_iter().enumerate() {
        let bundle = Bundle::new();
        bundle.edit("verdict.json", change);
        assert_eq!(bundle.problems(), ["verdict.differs"], "{number}");
    }
    let bundle = Bundle::new();
    bundle.edit("verdict.json", |v| v["evidence"] = json!("e1"));
    assert_eq!(
        bundle.problems(),
        ["history.not_registered", "verdict.differs"]
    );
    let bundle = Bundle::new();
    bundle.edit("verdict.json", |v| v["registered"]["seq"] = json!(3));
    assert_eq!(bundle.problems(), ["history.other_row"]);
    let bundle = Bundle::new();
    bundle.edit("verdict.json", |v| v["format"] = json!("x/v2"));
    assert_eq!(bundle.problems(), ["verdict.format"]);
}

#[test]
fn the_check_file_and_the_claims_belong_to_the_evidence() {
    // Another check file, everything else made to fit: the evidence still
    // says which one was run.
    let bundle = Bundle::new();
    let other = "apiVersion: other\n";
    bundle.write("evidence/check.yaml", other);
    bundle.edit("verdict.json", |v| {
        v["check"]["file_sha256"] = json!(sha256_hex(other.as_bytes()));
        v["check"]["masked"] = json!(true);
    });
    bundle.chain();
    bundle.list();
    assert_eq!(bundle.problems(), ["verdict.other_check"]);

    let claims = |evidence: &str, result: &str| {
        json!({"format": "sysemble.dev/evidence-claims/v1", "evidence": "e2", "claims": [
            {"id": "k1", "text": "t", "head": {"evidence": evidence, "result": result}, "baseline": null}
        ]})
        .to_string()
    };
    for (evidence, result, good) in [
        ("e2", "fail", true),
        ("e2", "pass", false),
        ("e9", "fail", false),
    ] {
        let bundle = Bundle::new();
        bundle.write("claims.json", &claims(evidence, result));
        bundle.list();
        assert_eq!(bundle.problems().is_empty(), good, "{evidence} {result}");
    }
}

#[test]
fn a_checker_machine_is_mentioned_exactly_when_there_was_one() {
    let image = json!({"name": "sysemble-checker", "version": "1", "sha256": "5".repeat(64)});
    let bundle = Bundle::new();
    bundle.write(
        "evidence/checker/checker.json",
        &json!({"version": 1, "image": image, "broken": null}).to_string(),
    );
    bundle.chain();
    bundle.list();
    assert_eq!(bundle.problems(), ["verdict.differs"]);
    bundle.edit(
        "verdict.json",
        |v| {
            v["machine"]["checker"] =
                json!({"image": image, "broken": null, "file": "evidence/checker/checker.json"})
        },
    );
    assert!(bundle.problems().is_empty());
    let bundle = Bundle::new();
    bundle.edit("verdict.json", |v| {
        v["machine"]["checker"] = json!({"image": image})
    });
    assert_eq!(bundle.problems(), ["verdict.differs"]);
}

#[test]
fn a_manifest_that_is_none_is_refused() {
    let sha = "0".repeat(64);
    for text in [
        String::new(),
        "nonsense\n".to_string(),
        format!("{sha}  ../../etc/passwd\n"),
        format!("{sha}  /etc/passwd\n"),
        format!("{sha}  b\n{sha}  a\n"),
        format!("{sha}  a\n{sha}  a\n"),
        format!("{sha}  MANIFEST.sha256.sig\n"),
        format!("{sha}  a"),
    ] {
        let bundle = Bundle::new();
        bundle.write("MANIFEST.sha256", &text);
        assert!(
            bundle.problems().contains(&"files.bad_manifest"),
            "{text:?}"
        );
    }
    let bundle = Bundle::new();
    fs::remove_file(bundle.dir().join("MANIFEST.sha256")).unwrap();
    assert!(bundle.problems().contains(&"files.no_manifest"));
}

#[test]
fn signatures_are_checked_against_the_readers_own_list() {
    if no_ssh_keygen() {
        return;
    }
    let bundle = Bundle::new();
    let (mine, other) = (bundle.key("mine"), bundle.key("other"));
    bundle.sign("mine");
    // A signature and nobody to check it against.
    assert_eq!(bundle.problems(), ["signature.no_signers"]);
    bundle.signers("out/SIGNERS", "lab@example.invalid", &mine);
    let report = check(&bundle.dir(), None);
    assert!(report.holds(), "{}", report.render(Lang::En));
    let said = report.render(Lang::En);
    assert!(
        said.contains("good signature by lab@example.invalid"),
        "{said}"
    );
    assert!(
        said.contains("the name comes from the bundle itself"),
        "{said}"
    );
    let own = bundle.signers("own", "the-lab", &mine);
    let report = check(&bundle.dir(), Some(&own));
    assert!(report.holds());
    let said = report.render(Lang::En);
    assert!(said.contains("good signature by the-lab"), "{said}");
    assert!(!said.contains("comes from the bundle"), "{said}");

    // Signed by another key, with a list in the bundle that fits it.
    bundle.sign("other");
    assert_eq!(bundle.problems(), ["signature.bad"]);
    bundle.signers("out/SIGNERS", "lab@example.invalid", &other);
    assert!(check(&bundle.dir(), None).holds());
    assert_eq!(
        check(&bundle.dir(), Some(&own)).problems(),
        ["signature.bad"]
    );

    // A manifest edited after signing.
    let bundle = Bundle::new();
    let mine = bundle.key("mine");
    let own = bundle.signers("own", "the-lab", &mine);
    bundle.sign("mine");
    bundle.write("report.html", "<!DOCTYPE html>edited\n");
    bundle.list();
    assert_eq!(
        check(&bundle.dir(), Some(&own)).problems(),
        ["signature.bad"]
    );
    // The signature taken away.
    fs::remove_file(bundle.dir().join("MANIFEST.sha256.sig")).unwrap();
    assert_eq!(
        check(&bundle.dir(), Some(&own)).problems(),
        ["signature.missing"]
    );
    bundle.signers("out/SIGNERS", "the-lab", &mine);
    assert_eq!(bundle.problems(), ["signature.missing"]);
}

#[test]
fn the_program_answers_with_its_exit_code() {
    let run = |args: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_sysemble-verify"))
            .args(args)
            .output()
            .unwrap();
        (
            output.status.code(),
            String::from_utf8_lossy(&output.stdout).into_owned(),
        )
    };
    let bundle = Bundle::new();
    let dir = bundle.dir();
    let dir = dir.to_str().unwrap();
    let (code, said) = run(&[dir, "--lang", "es"]);
    assert_eq!(code, Some(0));
    assert!(said.contains("Todo se cumple"), "{said}");
    bundle.write("evidence/steps/1/stdout", "1.0\n");
    let (code, said) = run(&[dir, "--lang=en"]);
    assert_eq!(code, Some(1));
    assert!(
        said.contains("evidence/steps/1/stdout is not the file"),
        "{said}"
    );
    assert_eq!(run(&["/nonexistent/bundle"]).0, Some(1));
    assert_eq!(run(&[]).0, Some(2));
    assert_eq!(run(&[dir, "--lang", "fr"]).0, Some(2));
    assert_eq!(run(&[dir, "--wat"]).0, Some(2));
    assert_eq!(run(&["--help"]).0, Some(0));
}

#[test]
fn stock_tools_read_the_manifest() {
    let bundle = Bundle::new();
    let Ok(output) = Command::new("shasum")
        .args(["-a", "256", "-c", "MANIFEST.sha256"])
        .current_dir(bundle.dir())
        .output()
    else {
        eprintln!("skipped: shasum is not installed here");
        return;
    };
    assert!(output.status.success(), "{output:?}");
}

#[test]
fn the_disk_that_was_judged_is_named_and_cannot_be_stated_otherwise() {
    let bundle = Bundle::new();
    let sha256 = "7".repeat(64);
    // In the statement and not in the evidence.
    bundle.edit("verdict.json", |verdict| {
        verdict["machine"]["checkpoint_sha256"] = json!(sha256)
    });
    assert_eq!(bundle.problems(), ["verdict.differs"]);
    bundle.edit("evidence/manifest.json", |manifest| {
        manifest["machine"] = json!({"checkpoint_sha256": sha256})
    });
    bundle.chain();
    bundle.list();
    let report = check(&bundle.dir(), None);
    assert!(report.holds(), "{report:?}");
    for lang in Lang::ALL {
        assert!(report.render(lang).contains(&sha256), "{lang:?}");
    }
    bundle.edit("verdict.json", |verdict| {
        verdict["machine"]["checkpoint_sha256"] = json!("8".repeat(64))
    });
    assert_eq!(bundle.problems(), ["verdict.differs"]);
}

/// The inventory of installed software (design 0036) is a file like any
/// other, and the one that its step recorded.
#[test]
fn a_software_inventory_is_the_file_its_step_recorded() {
    const INVENTORY: &str = "{\"bomFormat\": \"CycloneDX\", \"components\": []}\n";
    let bundle = Bundle::new();
    let record = json!({"file": "sbom.cdx.json", "sha256": sha256_hex(INVENTORY.as_bytes()),
        "components": 0, "via": "checker"});
    let on_both = |record: &Value| {
        for name in ["evidence/manifest.json", "verdict.json"] {
            bundle.edit(name, |v| v["runs"][0]["steps"][0]["sbom"] = record.clone());
        }
        bundle.chain();
        bundle.list();
    };
    bundle.write("evidence/sbom.cdx.json", INVENTORY);
    on_both(&record);
    assert!(bundle.problems().is_empty(), "{:?}", bundle.problems());

    // Changed with everything around it made to match, but for the record.
    bundle.write("evidence/sbom.cdx.json", "{}\n");
    bundle.chain();
    bundle.list();
    assert_eq!(bundle.problems(), ["verdict.differs"]);
    // Unless the seal says that it masked a credential in it.
    let said = json!([
        "sbom.cdx.json: an attached credential's value appeared in it and was masked (1 place)"
    ]);
    for name in ["evidence/manifest.json", "verdict.json"] {
        bundle.edit(name, |v| v["limitations"] = said.clone());
    }
    bundle.chain();
    bundle.list();
    assert!(bundle.problems().is_empty(), "{:?}", bundle.problems());

    // The verdict tells of another one than the evidence has.
    bundle.edit("verdict.json", |v| {
        v["runs"][0]["steps"][0]["sbom"]["components"] = json!(7)
    });
    assert_eq!(bundle.problems(), ["verdict.differs"]);

    // Recorded, and not there.
    let bundle = Bundle::new();
    for name in ["evidence/manifest.json", "verdict.json"] {
        bundle.edit(name, |v| v["runs"][0]["steps"][0]["sbom"] = record.clone());
    }
    bundle.chain();
    bundle.list();
    assert_eq!(bundle.problems(), ["verdict.absent"]);
}

/// The report on a system's disk (AU contract item 16) is held to the same:
/// the file is the one the step recorded, and what the record says of it is
/// what the evidence says.
#[test]
fn a_report_on_a_disk_is_the_file_its_step_recorded() {
    const REPORT: &str = "{\"version\": 1, \"rules\": []}\n";
    let bundle = Bundle::new();
    let record = json!({"file": "audit.json", "sha256": sha256_hex(REPORT.as_bytes()),
        "counts": {"pass": 20, "fail": 1}, "declared": null, "root": 2});
    let on_both = |record: &Value| {
        for name in ["evidence/manifest.json", "verdict.json"] {
            bundle.edit(name, |v| v["runs"][0]["steps"][0]["audit"] = record.clone());
        }
        bundle.chain();
        bundle.list();
    };
    bundle.write("evidence/audit.json", REPORT);
    on_both(&record);
    assert!(bundle.problems().is_empty(), "{:?}", bundle.problems());

    bundle.write("evidence/audit.json", "{}\n");
    bundle.chain();
    bundle.list();
    assert_eq!(bundle.problems(), ["verdict.differs"]);

    // The file is right, and the verdict tells of fewer rules that failed.
    bundle.write("evidence/audit.json", REPORT);
    bundle.chain();
    bundle.edit("verdict.json", |v| {
        v["runs"][0]["steps"][0]["audit"]["counts"]["fail"] = json!(0)
    });
    assert_eq!(bundle.problems(), ["verdict.differs"]);
}
