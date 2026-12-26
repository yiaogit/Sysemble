//! Exports from a real evidence directory and a real operation log, with
//! the answers of the methods that other packages bring written by hand in
//! their agreed shapes.

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::json;
use sysemble_api::{
    Actor, EvidenceEnvironment, EvidenceInputs, EvidenceManifest, EvidenceOrigin, InputFile,
    InputRole, Reason, RunRecord, Sealed, StepKind, StepRecord, Tally, Verdict,
};

use super::*;
use crate::oplog::OplogEntry;

mod audit_tests;
mod inventory_tests;

const CHECK: &str = "apiVersion: sysemble.dev/check/v1\ntarget: target.yaml\nsecurity_baseline: {id: ssh-no-root-login, title: \"Root cannot log in\", level: warning}\nsteps:\n  - boot: {}\n  - assert: {exec: \"cat /etc/version\", expect_stdout: \"1.0\"}\n";
const UNMARKED: &str =
    "apiVersion: sysemble.dev/check/v1\ntarget: target.yaml\nsteps:\n  - boot: {}\n";

struct Home {
    root: PathBuf,
    home: PathBuf,
    store: EvidenceStore,
    oplog: Oplog,
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::process::Command::new("chmod")
            .args(["-R", "u+w"])
            .arg(&self.root)
            .status();
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn step(index: u32, kind: StepKind, params: Value, verdict: Verdict) -> StepRecord {
    StepRecord {
        index,
        kind,
        params,
        verdict,
        reason: (verdict == Verdict::Inconclusive).then_some(Reason::NoAccess),
        detail: (verdict != Verdict::Pass).then(|| "found <b>\"2.0\"</b> & more\u{7}".to_string()),
        started_at: Some(format!("2026-12-24T10:00:0{index}.000Z")),
        finished_at: Some(format!("2026-12-24T10:00:0{index}.250Z")),
        source: None,
        frames: Vec::new(),
        serial_range: None,
        exit_code: None,
        target: None,
        fault: None,
        probe: None,
        sbom: None,
        audit: None,
    }
}

fn usual(verdict: Verdict) -> Vec<StepRecord> {
    vec![
        step(1, StepKind::Boot, json!({}), Verdict::Pass),
        step(
            2,
            StepKind::Assert,
            json!({"exec": "cat /etc/version", "expect_stdout": "1.0"}),
            verdict,
        ),
    ]
}

impl Home {
    fn new() -> Home {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "sysemble-bundle-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = fs::remove_dir_all(&root);
        let home = root.join("home");
        Home {
            store: EvidenceStore::open(home.join("evidence")).unwrap(),
            oplog: Oplog::open(home.join("oplog")).unwrap(),
            root,
            home,
        }
    }

    fn row(&self, method: &str, summary: &str, job: Option<&str>) {
        self.oplog
            .append(OplogEntry {
                session: "s".to_string(),
                actor: Actor::Agent,
                method: method.to_string(),
                target: "dev".to_string(),
                params_sha256: "0".repeat(64),
                summary: summary.to_string(),
                result: "ok".to_string(),
                duration_ms: 1,
                job: job.map(str::to_string),
            })
            .unwrap();
    }

    /// Seal one verdict with these steps, among other people's rows.
    fn seal(&self, job: &str, check: &str, steps: Vec<StepRecord>) -> String {
        self.seal_with(job, check, steps, &[])
    }

    fn seal_with(
        &self,
        job: &str,
        check: &str,
        steps: Vec<StepRecord>,
        extra: &[(&str, String)],
    ) -> String {
        self.row("env.exec", "exec: before-it hush-1", None);
        self.row("verify.run", "run: check.yaml", Some(job));
        self.row("env.exec", "exec: meanwhile hush-2", None);
        let staging = self.store.staging(job).unwrap();
        staging.write("check.yaml", check.as_bytes()).unwrap();
        staging
            .write("target.yaml", b"image: out/disk.img\n")
            .unwrap();
        staging.write("steps/2/stdout", b"2.0\n").unwrap();
        staging.write("frames/1.png", b"a picture").unwrap();
        for (path, text) in extra {
            staging.write(path, text.as_bytes()).unwrap();
        }
        let worst = |verdict| steps.iter().any(|step| step.verdict == verdict);
        let verdict = if worst(Verdict::Fail) {
            Verdict::Fail
        } else if worst(Verdict::Inconclusive) || steps.len() < 2 {
            Verdict::Inconclusive
        } else {
            Verdict::Pass
        };
        let reason = (verdict == Verdict::Inconclusive).then(|| {
            steps
                .iter()
                .find_map(|step| step.reason)
                .unwrap_or(Reason::NoAssert)
        });
        staging
            .seal(&self.store, &self.oplog, |id, previous| EvidenceManifest {
                id,
                created_at: "2026-12-24T10:00:09.000Z".to_string(),
                job: job.to_string(),
                workspace: "dev".to_string(),
                inputs: EvidenceInputs {
                    files: vec![InputFile {
                        role: InputRole::Image,
                        path: "out/disk.img".to_string(),
                        sha256: "4".repeat(64),
                        size: 9,
                    }],
                    check_sha256: bundle::sha256_hex(check.as_bytes()),
                    check_file: Some("checks/version.yaml".to_string()),
                    target_sha256: "2".repeat(64),
                    base_image: None,
                    base_image_sha256: None,
                    runtime_version: "0.0.1".to_string(),
                    emulator: None,
                },
                environment: EvidenceEnvironment::Virtualized,
                protection: Sealed::Sealed,
                origin: Some(EvidenceOrigin {
                    workspace: "dev".to_string(),
                    checkpoint: Some("c3".to_string()),
                    stage: None,
                }),
                verdict,
                reason,
                tally: Tally {
                    pass: u32::from(verdict == Verdict::Pass),
                    fail: u32::from(verdict == Verdict::Fail),
                    inconclusive: u32::from(verdict == Verdict::Inconclusive),
                },
                runs: vec![RunRecord {
                    run: 1,
                    verdict,
                    reason,
                    steps,
                }],
                limitations: Vec::new(),
                previous,
                targets: Vec::new(),
                networks: Vec::new(),
                matrix: None,
                bisect: None,
                baseline: None,
                machine: None,
            })
            .unwrap()
            .id
    }

    fn export_with(
        &self,
        params: Value,
        masker: Option<Arc<Masker>>,
        ask: &Ask<'_>,
    ) -> Result<EvidenceExportResult, ApiError> {
        export(
            &Sources {
                home: &self.home,
                store: &self.store,
                oplog: &self.oplog,
                masker,
                ask,
            },
            &serde_json::from_value(params).unwrap(),
            &self.root,
            ReportLang::En,
        )
    }

    fn export(&self, params: Value) -> Result<EvidenceExportResult, ApiError> {
        self.export_with(params, None, &|_, _| None)
    }

    fn read(&self, path: &str) -> String {
        fs::read_to_string(self.root.join(path)).unwrap()
    }

    fn json(&self, path: &str) -> Value {
        serde_json::from_str(&self.read(path)).unwrap()
    }
}

#[test]
fn a_bundle_has_the_described_files_and_passes_the_readers_check() {
    let home = Home::new();
    let id = home.seal("jabcdefghij", CHECK, usual(Verdict::Fail));
    home.row("env.exec", "exec: after-it", None);
    let done = home.export(json!({"id": id, "out": "out"})).unwrap();
    let names: Vec<&str> = done.files.iter().map(|file| file.path.as_str()).collect();
    assert_eq!(
        names,
        [
            "MANIFEST.sha256",
            "evidence/check.yaml",
            "evidence/frames/1.png",
            "evidence/manifest.json",
            "evidence/steps/2/stdout",
            "evidence/target.yaml",
            "history.jsonl",
            "report.html",
            "verdict.json",
        ]
    );
    assert_eq!(home.read("out/evidence/check.yaml"), CHECK);
    assert_eq!(
        done.manifest_sha256.unwrap(),
        bundle::sha256_hex(home.read("out/MANIFEST.sha256").as_bytes())
    );
    let report = bundle::check(&home.root.join("out"), None);
    assert!(report.holds(), "{}", report.render(bundle::Lang::En));

    let verdict = home.json("out/verdict.json");
    assert_eq!(verdict["format"], bundle::FORMAT);
    assert_eq!(verdict["machine"]["checkpoint"], "c3");
    assert_eq!(verdict["check"]["confirmed"], Value::Null);
    assert_eq!(
        verdict["check"]["security_baseline"]["id"],
        "ssh-no-root-login"
    );
    assert_eq!(verdict["comparison"], Value::Null);
    assert_eq!(verdict["started_at"], "2026-12-24T10:00:01.000Z");
    assert_eq!(verdict["finished_at"], "2026-12-24T10:00:02.250Z");
    assert_eq!(
        verdict["runs"][0]["steps"][1]["files"],
        json!(["evidence/steps/2/stdout"])
    );

    // The rows of the verdict whole, everyone else's by their hashes, and
    // nothing after the registration.
    let history = home.read("out/history.jsonl");
    let rows: Vec<Value> = history
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(rows.len(), 4);
    assert_eq!(rows[0]["withheld"], true);
    assert_eq!(rows[1]["method"], "verify.run");
    assert_eq!(rows[2]["withheld"], true);
    assert_eq!(rows[3]["method"], "evidence.seal");
    assert!(!history.contains("hush"), "{history}");

    // The copies are the reader's own to move and delete.
    use std::os::unix::fs::PermissionsExt;
    let mode = fs::metadata(home.root.join("out/evidence/check.yaml"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o200, 0o200);
    // And the runtime's records are as they were.
    home.store.verify(&home.oplog, None).unwrap();
}

#[test]
fn an_export_goes_only_where_nothing_is() {
    let home = Home::new();
    let id = home.seal("jabcdefghij", CHECK, usual(Verdict::Pass));
    let refused = |out: &str, needle: &str| {
        let error = home.export(json!({"id": id, "out": out})).unwrap_err();
        assert_eq!(error.code, ErrorCode::SysembleInvalidArgument, "{out}");
        assert!(error.message.contains(needle), "{out}: {}", error.message);
    };
    refused("home/evidence/out", "inside the runtime's own directory");
    refused("home", "inside the runtime's own directory");
    refused("x/../home/out", "without `..`");
    // Nor through a link.
    std::os::unix::fs::symlink(&home.home, home.root.join("link")).unwrap();
    refused("link/out", "inside the runtime's own directory");
    fs::create_dir(home.root.join("full")).unwrap();
    fs::write(home.root.join("full/mine"), "x").unwrap();
    refused("full", "not empty");
    refused("full/mine", "not a directory");
    assert_eq!(home.read("full/mine"), "x");
    // An empty directory and one that is not there yet are both fine, and
    // no half-written directory stays behind.
    fs::create_dir(home.root.join("empty")).unwrap();
    home.export(json!({"id": id, "out": "empty"})).unwrap();
    home.export(json!({"id": id, "out": "a/b/c"})).unwrap();
    let left: Vec<_> = fs::read_dir(&home.root)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with('.'))
        .collect();
    assert!(left.is_empty(), "{left:?}");

    let missing = home.export(json!({"id": "e9", "out": "o9"})).unwrap_err();
    assert_eq!(missing.code, ErrorCode::SysembleNotFound);
}

#[test]
fn evidence_that_changed_or_holds_a_secret_does_not_leave() {
    let home = Home::new();
    let id = home.seal("jabcdefghij", CHECK, usual(Verdict::Pass));
    // A credential attached after the seal, whose value a command printed.
    let masker = Arc::new(Masker::new());
    masker.set(&[("gh".to_string(), b"2.0".to_vec())]);
    for format in ["bundle", "junit"] {
        // JUnit repeats a step's note, which would have the value in it.
        let mut steps = usual(Verdict::Fail);
        steps[1].detail = Some("the output is 2.0".to_string());
        let id = home.seal(&format!("jsecret{format}"), CHECK, steps);
        let error = home
            .export_with(
                json!({"id": id, "out": "out", "format": format}),
                Some(Arc::clone(&masker)),
                &|_, _| None,
            )
            .unwrap_err();
        assert_eq!(error.code, ErrorCode::SysembleProtected, "{format}");
        assert!(!error.message.contains("2.0"), "{}", error.message);
        assert!(!home.root.join("out").exists());
    }

    let copy = home.store.dir_of(&id).join("steps/2/stdout");
    let _ = std::process::Command::new("chmod")
        .args(["u+w"])
        .arg(&copy)
        .status();
    fs::write(&copy, "1.0\n").unwrap();
    let error = home.export(json!({"id": id, "out": "out"})).unwrap_err();
    assert_eq!(error.code, ErrorCode::SysembleIntegrity);
    assert!(!home.root.join("out").exists());
}

#[test]
fn a_verdict_with_a_checker_machine_says_so() {
    let home = Home::new();
    let extra = [
        (
            "checker/checker.json",
            json!({"version": 1, "broken": "it <stopped>",
                "image": {"name": "sysemble-checker", "version": "1", "sha256": "5".repeat(64)}})
            .to_string(),
        ),
        ("checker/console.log", "Booting\n".to_string()),
        ("steps/2/checker.json", "{}\n".to_string()),
    ];
    let id = home.seal_with("jchecker001", CHECK, usual(Verdict::Pass), &extra);
    home.export(json!({"id": id, "out": "out"})).unwrap();
    assert!(bundle::check(&home.root.join("out"), None).holds());
    assert_eq!(home.read("out/evidence/checker/console.log"), "Booting\n");
    let verdict = home.json("out/verdict.json");
    assert_eq!(
        verdict["machine"]["checker"]["image"]["name"],
        "sysemble-checker"
    );
    assert_eq!(
        verdict["runs"][0]["steps"][1]["files"],
        json!(["evidence/steps/2/checker.json", "evidence/steps/2/stdout"])
    );
    let page = home.read("out/report.html");
    assert!(page.contains("Its only network card led to one other machine"));
    assert!(page.contains("it &lt;stopped&gt;"));
    assert!(!page.contains("without a network card"));
}

#[test]
fn claims_a_confirmation_and_the_pair_are_taken_when_they_are_there() {
    let home = Home::new();
    let before = home.seal("jcompare001", CHECK, usual(Verdict::Fail));
    let after = home.seal("jcompare001", CHECK, usual(Verdict::Pass));
    let sha256 = bundle::sha256_hex(CHECK.as_bytes());
    let ask = |method: &str, params: Value| match method {
        "claim.list" => {
            assert_eq!(params, json!({"env": "dev"}));
            Some(json!({"claims": [
                {"id": "k1", "text": "The version is <1.0>", "by": "agent", "effect": "caused",
                 "sensitive": true, "check_confirmed": true,
                 "head": {"evidence": after, "result": "pass"},
                 "baseline": {"evidence": before, "result": "fail"}},
                {"id": "k2", "text": "about something else", "by": "agent", "effect": "refuted",
                 "head": {"evidence": "e99", "result": "fail"}, "baseline": null},
            ], "counts": {}}))
        }
        "check.status" => {
            assert_eq!(params["path"], "checks/version.yaml");
            // Edited since, but this content was confirmed.
            Some(
                json!({"sha256": "x", "confirmed": false, "confirmed_sha256": sha256,
                "confirmed_at": "2026-12-24T09:00:00.000Z", "changed_since_confirmed": true}),
            )
        }
        "job.status" => Some(json!({"kind": "verify.compare", "result": {
            "base": {"evidence": before, "result": "fail"},
            "head": {"evidence": after, "result": "pass"}, "effect": "caused"}})),
        _ => None,
    };
    for (id, role) in [(&before, "base"), (&after, "head")] {
        home.export_with(json!({"id": id, "out": id}), None, &ask)
            .unwrap();
        let verdict = home.json(&format!("{id}/verdict.json"));
        assert_eq!(verdict["comparison"]["role"], role);
        assert_eq!(verdict["comparison"]["effect"], "caused");
        assert_eq!(verdict["check"]["confirmed"], true);
        assert_eq!(verdict["check"]["confirmed_at"], "2026-12-24T09:00:00.000Z");
        let claims = home.json(&format!("{id}/claims.json"));
        assert_eq!(claims["claims"].as_array().unwrap().len(), 1);
        assert!(bundle::check(&home.root.join(id), None).holds());
        let page = home.read(&format!("{id}/report.html"));
        assert!(page.contains("The version is &lt;1.0&gt;"));
        assert!(page.contains("the work made the difference"));
        assert!(page.contains("read and accepted this exact check file"));
    }
    // Without the job's record the claim gives the same pair; a confirmed
    // digest of another content confirms nothing.
    let ask = |method: &str, params: Value| match method {
        "job.status" => None,
        "check.status" => Some(json!({"confirmed": true, "confirmed_sha256": "0"})),
        _ => ask(method, params),
    };
    home.export_with(json!({"id": after, "out": "again"}), None, &ask)
        .unwrap();
    let verdict = home.json("again/verdict.json");
    assert_eq!(verdict["comparison"]["role"], "head");
    assert_eq!(verdict["check"]["confirmed"], false);
}

/// The tags of a piece of markup, checked to be nested and closed.
fn elements(text: &str, empty: &[&str]) -> Vec<String> {
    let mut open: Vec<String> = Vec::new();
    let mut seen = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find('<') {
        assert!(!rest[..start].contains('>'), "a stray `>`");
        let end = start + rest[start..].find('>').expect("a tag that ends");
        let tag = &rest[start + 1..end];
        rest = &rest[end + 1..];
        if tag.starts_with('?') || tag.starts_with('!') {
            continue;
        }
        if let Some(name) = tag.strip_prefix('/') {
            assert_eq!(open.pop().as_deref(), Some(name));
            continue;
        }
        assert_eq!(tag.matches('"').count() % 2, 0, "{tag}");
        let name = tag.split([' ', '/']).next().unwrap().to_string();
        if !tag.ends_with('/') && !empty.contains(&name.as_str()) {
            open.push(name.clone());
        }
        seen.push(name);
    }
    assert!(open.is_empty(), "never closed: {open:?}");
    seen
}

#[test]
fn a_look_from_outside_is_told_as_one_in_each_language() {
    let home = Home::new();
    let look = |index, probe: Value| {
        step(
            index,
            StepKind::Assert,
            json!({"probe": probe}),
            Verdict::Pass,
        )
    };
    let steps = vec![
        look(1, json!({"tcp": 443, "expect": "open"})),
        look(2, json!({"tcp": 23, "expect": "closed"})),
        look(3, json!({"tcp": 80, "expect": "closed", "or_silent": true})),
        look(4, json!({"ssh_password": "refused"})),
        look(5, json!({"tcp_only": [22, 8080]})),
        look(6, json!({"tcp_only": []})),
    ];
    let id = home.seal("jlooksabcde", CHECK, steps);
    for (lang, sentences) in [
        (
            "en",
            [
                "port 443.",
                "port 23 must refuse",
                "80 must refuse",
                "or not answer it",
                "no login with a password",
                "only these may take a connection: 22, 8080.",
                "none may take a connection",
            ],
        ),
        (
            "zh",
            [
                "连上 TCP 端口 443",
                "端口 23 必须被拒绝。",
                "端口 80 必须被拒绝，",
                "或者没有回应",
                "不能有口令",
                "只有这些可以开着：22, 8080。",
                "一个都不许开着",
            ],
        ),
        (
            "es",
            [
                "puerto TCP 443.",
                "puerto TCP 23 debe rechazar",
                "puerto TCP 80",
                "o no responder",
                "acceso con contraseña",
                "solo estos pueden aceptar una conexión: 22, 8080.",
                "ninguno puede aceptar una conexión",
            ],
        ),
    ] {
        home.export(json!({"id": id, "out": lang, "lang": lang}))
            .unwrap();
        let page = home.read(&format!("{lang}/report.html"));
        for sentence in sentences {
            assert!(page.contains(sentence), "{lang}: {sentence}");
        }
        assert!(!page.contains("step.assert"), "{lang}");
    }
}

#[test]
fn the_report_is_one_harmless_page_in_each_language() {
    let home = Home::new();
    let mut steps = usual(Verdict::Fail);
    steps.push(step(
        3,
        StepKind::Input,
        json!({"type": "hunter2-typed"}),
        Verdict::Inconclusive,
    ));
    let id = home.seal("jabcdefghij", CHECK, steps);
    for (lang, title, how) in [
        (
            "en",
            "Verification report, evidence e1",
            "How to check this yourself",
        ),
        ("zh", "验证报告，证据 e1", "怎样自己核对"),
        (
            "es",
            "Informe de verificación, evidencia e1",
            "Cómo comprobarlo usted mismo",
        ),
    ] {
        home.export(json!({"id": id, "out": lang, "lang": lang}))
            .unwrap();
        let page = home.read(&format!("{lang}/report.html"));
        assert!(page.contains(title) && page.contains(how), "{lang}");
        let without_style = {
            let (head, rest) = page.split_once("<style>").unwrap();
            format!("{head}<style>{}", &rest[rest.find("</style>").unwrap()..])
        };
        let tags = elements(&without_style, &["meta", "br"]);
        for banned in ["script", "img", "link", "iframe", "a", "form"] {
            assert!(!tags.iter().any(|tag| tag == banned), "{lang} {banned}");
        }
        for banned in ["http://", "https://", "url(", "@import", "<b>", "\u{7}"] {
            assert!(!page.contains(banned), "{lang} {banned}");
        }
        assert!(page.contains("found &lt;b&gt;&quot;2.0&quot;&lt;/b&gt; &amp; more"));
        // How much was typed, not what.
        assert!(!page.contains("hunter2") && page.contains("13"), "{lang}");
        assert!(page.contains(&bundle::sha256_hex(CHECK.as_bytes())));
        assert!(page.contains("ssh-keygen -Y verify") && page.contains("shasum -a 256 -c"));
        // No sentence was left out of a catalog.
        for key in [
            "step.",
            "outcome.",
            "reason.",
            "meaning.",
            "{text}",
            "{evidence}",
        ] {
            assert!(!page.contains(key), "{lang}: {key}");
        }
    }
    // The request's own language when none is given.
    home.export(json!({"id": id, "out": "default"})).unwrap();
    assert!(home.read("default/report.html").contains("lang=\"en\""));
}

#[test]
fn the_reports_catalogs_have_the_same_sentences_and_every_word_the_code_makes() {
    let places = |text: &str| -> BTreeSet<String> {
        text.split('{')
            .skip(1)
            .filter_map(|part| part.split_once('}').map(|(name, _)| name.to_string()))
            .collect()
    };
    let english = words::catalog(ReportLang::En);
    for lang in [ReportLang::Zh, ReportLang::Es] {
        let other = words::catalog(lang);
        assert!(english.keys().eq(other.keys()), "{lang:?}");
        for (key, text) in english {
            assert_eq!(places(text), places(&other[key]), "{lang:?} {key}");
        }
    }
    let reasons = [
        Reason::ApproximateOnly,
        Reason::NoAccess,
        Reason::TargetExited,
        Reason::ToolError,
        Reason::VerifierMemory,
        Reason::Cancelled,
        Reason::NotRun,
        Reason::NoAssert,
        Reason::FaultNotApplied,
        Reason::BaselineTargetMissing,
        Reason::NoInventory,
        Reason::NotRead,
    ];
    for key in reasons
        .iter()
        .map(|reason| format!("reason.{}", words::wire(reason)))
        .chain(["simulated", "virtualized"].map(|name| format!("machine.{name}")))
        .chain(["pass", "fail", "inconclusive"].map(|name| format!("outcome.{name}")))
        .chain(["pass", "fail", "inconclusive"].map(|name| format!("meaning.{name}")))
    {
        assert!(english.contains_key(&key), "{key}");
    }
}

fn attribute(tag: &str, name: &str) -> String {
    let start = tag.find(&format!(" {name}=\"")).expect(name) + name.len() + 3;
    tag[start..start + tag[start..].find('"').unwrap()].to_string()
}

#[test]
fn junit_has_one_suite_and_a_case_for_each_step() {
    let home = Home::new();
    let mut steps = usual(Verdict::Fail);
    steps.push(step(3, StepKind::Boot, json!({}), Verdict::Inconclusive));
    let id = home.seal("jabcdefghij", UNMARKED, steps);
    let done = home
        .export(json!({"id": id, "out": "out", "format": "junit"}))
        .unwrap();
    assert_eq!(done.manifest_sha256, None);
    assert_eq!(done.files.len(), 1);
    let text = home.read("out/junit.xml");
    let tags = elements(&text, &[]);
    let count = |name: &str| tags.iter().filter(|tag| *tag == name).count();
    assert_eq!(tags[..3], ["testsuites", "testsuite", "properties"]);
    assert_eq!((count("testsuite"), count("testcase")), (1, 3));
    assert_eq!((count("failure"), count("skipped")), (1, 1));
    let suite = &text[text.find("<testsuite ").unwrap()..];
    for (name, value) in [
        ("name", "checks/version.yaml"),
        ("tests", "3"),
        ("failures", "1"),
        ("errors", "0"),
        ("skipped", "1"),
        ("time", "0.750"),
        ("timestamp", "2026-12-24T10:00:01.000Z"),
    ] {
        assert_eq!(attribute(suite, name), value, "{name}");
    }
    assert!(text.contains("name=\"step 2: assert exec\" time=\"0.250\""));
    assert!(text.contains("<skipped message=\"no_access: found &lt;b&gt;"));
    assert!(text.contains("<property name=\"sysemble.evidence\" value=\"e1\"/>"));
    assert!(text.contains("<property name=\"sysemble.workspace\" value=\"dev\"/>"));
    assert!(!text.contains('\u{7}'));

    // A check that asserts nothing passed every step and shows nothing: it
    // must not read as a green suite.
    let id = home.seal("jnothing001", UNMARKED, usual(Verdict::Pass)[..1].to_vec());
    home.export(json!({"id": id, "out": "none", "format": "junit"}))
        .unwrap();
    let text = home.read("none/junit.xml");
    assert!(text.contains("name=\"verdict\"") && text.contains("<skipped message=\"no_assert\"/>"));
    elements(&text, &[]);
}

/// The parts of SARIF 2.1.0 that a reader of these files relies on.
fn assert_sarif(log: &Value) {
    assert_eq!(log["version"], "2.1.0");
    for run in log["runs"].as_array().expect("runs") {
        let driver = &run["tool"]["driver"];
        assert!(driver["name"].is_string());
        let rules = driver["rules"].as_array().expect("rules");
        for rule in rules {
            assert!(rule["id"].is_string() && rule["shortDescription"]["text"].is_string());
        }
        for result in run["results"].as_array().expect("results") {
            let index = result["ruleIndex"].as_u64().unwrap() as usize;
            assert_eq!(rules[index]["id"], result["ruleId"]);
            assert!(result["message"]["text"].is_string());
            let level = result["level"].as_str().unwrap();
            assert!(["none", "note", "warning", "error"].contains(&level));
            assert_eq!(result["kind"], "fail");
            for location in result["locations"].as_array().unwrap() {
                let logical = &location["logicalLocations"][0];
                assert!(logical["name"].is_string() && logical["fullyQualifiedName"].is_string());
            }
        }
        for invocation in run["invocations"].as_array().expect("invocations") {
            assert!(invocation["executionSuccessful"].is_boolean());
            for said in invocation["toolExecutionNotifications"].as_array().unwrap() {
                assert!(said["message"]["text"].is_string());
            }
        }
    }
}

#[test]
fn sarif_reports_the_failed_steps_of_a_marked_check_only() {
    let home = Home::new();
    let sarif = |id: &str, out: &str| {
        home.export(json!({"id": id, "out": out, "format": "sarif"}))?;
        let log = home.json(&format!("{out}/results.sarif"));
        assert_sarif(&log);
        Ok::<Value, ApiError>(log["runs"][0].clone())
    };
    let plain = home.seal("jplain00001", UNMARKED, usual(Verdict::Fail));
    let error = sarif(&plain, "plain").unwrap_err();
    assert_eq!(error.code, ErrorCode::SysembleInvalidArgument);
    assert!(error.next.unwrap().contains("security_baseline"));

    let mut steps = usual(Verdict::Fail);
    steps.push(step(
        3,
        StepKind::Assert,
        json!({"file_sha256": {"path": "/etc/ssh/sshd_config", "sha256": "0"}}),
        Verdict::Fail,
    ));
    let failed = home.seal("jfailed0001", CHECK, steps);
    let run = sarif(&failed, "failed").unwrap();
    let results = run["results"].as_array().unwrap();
    assert_eq!(results.len(), 2);
    assert_eq!(results[0]["ruleId"], "ssh-no-root-login");
    assert_eq!(results[0]["level"], "warning");
    let name = |result: &Value| {
        result["locations"][0]["logicalLocations"][0]["fullyQualifiedName"].clone()
    };
    assert_eq!(name(&results[0]), "dev:c3");
    assert_eq!(name(&results[1]), "dev:c3/etc/ssh/sshd_config");
    assert_eq!(run["invocations"][0]["executionSuccessful"], true);

    let passed = home.seal("jpassed0001", CHECK, usual(Verdict::Pass));
    let run = sarif(&passed, "passed").unwrap();
    assert_eq!(run["results"], json!([]));
    assert_eq!(run["invocations"][0]["executionSuccessful"], true);

    // No conclusion is no result, and not a clean run either.
    let open = home.seal("jopen000001", CHECK, usual(Verdict::Inconclusive));
    let run = sarif(&open, "open").unwrap();
    assert_eq!(run["results"], json!([]));
    assert_eq!(run["invocations"][0]["executionSuccessful"], false);
}
