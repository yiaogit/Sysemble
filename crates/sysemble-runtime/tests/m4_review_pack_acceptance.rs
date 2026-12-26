//! Review packs and the eight rules through the socket (M4 contract Q6,
//! revision 2; Q15 item 7). Verdicts are real ones on the stand-in stack
//! (fake helper, scripted verifier, stand-in target), so the evidence the
//! rules read is what a verdict writes.

mod support;
mod val_support;

use std::fs;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};
use support::*;
use sysemble_runtime::target::FakeTarget;
use val_support::ValExecutor;

const TARGET: &str = "apiVersion: sysemble.dev/target/v1\nimage: out/disk.img\narch: x86_64\nmemory_mb: 256\naccess:\n  ssh:\n    user: root\n    password: test-only-password\n";

const TWO_ASSERTS: &str = "apiVersion: sysemble.dev/check/v1\ntarget: target.yaml\nsteps:\n  - boot: {}\n  - assert: {exec: \"cat /etc/version\", expect_stdout: \"1.0\"}\n  - assert: {exec: \"cat /etc/version\", expect_stdout: \"1.0\"}\n";
const ONE_ASSERT: &str = "apiVersion: sysemble.dev/check/v1\ntarget: target.yaml\nsteps:\n  - boot: {}\n  - assert: {exec: \"cat /etc/version\", expect_stdout: \"1.0\"}\n";

const IMAGE: &[u8] = b"not a real disk image, but the same bytes every time\n";

struct Bench {
    runtime: sysemble_runtime::RuntimeHandle,
    fixture: Fixture,
    _driver: Arc<FakeTarget>,
    client: Client,
}

impl Bench {
    fn new(tag: &str, diff_json: &str) -> Self {
        let fixture = Fixture::new(tag);
        val_support::write_runtime_key(fixture.home.path());
        let driver = Arc::new(FakeTarget::new());
        let executor = ValExecutor::new(diff_json);
        let mut config = fixture.config().with_target_driver(driver.clone());
        config.executor = executor;
        let runtime = fixture.start_with(config, true, false, None);
        let client = Client::new(runtime.socket_path());
        let waited = client.up("dev", &fixture.repo, json!({}));
        assert_eq!(waited["result"]["state"], "succeeded", "{waited}");
        fs::create_dir_all(fixture.repo.join("out")).unwrap();
        fs::write(fixture.repo.join("out/disk.img"), IMAGE).unwrap();
        fs::write(fixture.repo.join("target.yaml"), TARGET).unwrap();
        driver.set_command("cat /etc/version", b"1.0\n", b"", 0, Duration::ZERO);
        driver.set_work_file("/work/out/disk.img", IMAGE);
        Bench {
            fixture,
            runtime,
            _driver: driver,
            client,
        }
    }

    /// A verdict with `check` as `checks/boot.yaml`; the node it made.
    fn verdict(&self, check: &str) -> String {
        fs::create_dir_all(self.fixture.repo.join("checks")).unwrap();
        fs::write(self.fixture.repo.join("checks/boot.yaml"), check).unwrap();
        let started = self.client.call_as(
            "verify.run",
            json!({"env": "dev", "file": "checks/boot.yaml"}),
            "agent",
        );
        let job = started["result"]["job"]
            .as_str()
            .unwrap_or_else(|| panic!("verify.run did not start: {started}"))
            .to_string();
        let waited = self.client.wait_job(&job, 60);
        assert_eq!(waited["result"]["state"], "succeeded", "{waited}");
        let evidence = waited["result"]["result"]["evidence"]
            .as_str()
            .unwrap_or_else(|| panic!("no evidence: {waited}"))
            .to_string();
        let manifest: Value = serde_json::from_slice(
            &fs::read(
                self.fixture
                    .home
                    .path()
                    .join("evidence")
                    .join(&evidence)
                    .join("manifest.json"),
            )
            .unwrap(),
        )
        .unwrap();
        // From M4 on, the evidence names the definition's file, and so does
        // its row in the list (revision 4).
        assert_eq!(manifest["inputs"]["check_file"], "checks/boot.yaml");
        let listed = self
            .client
            .call_as("evidence.list", json!({"job": job}), "agent");
        assert_eq!(
            listed["result"]["evidence"][0]["check_file"], "checks/boot.yaml",
            "{listed}"
        );
        manifest["origin"]["checkpoint"]
            .as_str()
            .unwrap()
            .to_string()
    }

    fn pack(&self, params: Value) -> Value {
        self.client.call_as("review.pack", params, "agent")
    }

    fn confirm(&self, node: &str) {
        let asked = self.client.call_as(
            "review.request",
            json!({"env": "dev", "node": node}),
            "agent",
        );
        let id = asked["result"]["review"].as_str().unwrap().to_string();
        let decided = self.client.call_as(
            "review.decide",
            json!({"review": id, "decision": "confirm"}),
            "user",
        );
        assert!(decided.get("error").is_none(), "{decided}");
    }
}

fn rule<'a>(pack: &'a Value, id: &str) -> &'a Value {
    pack["rules"]
        .as_array()
        .unwrap()
        .iter()
        .find(|rule| rule["rule"] == id)
        .unwrap_or_else(|| panic!("no rule {id} in {pack}"))
}

fn hit(pack: &Value) -> Vec<String> {
    pack["rules"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|rule| rule["hit"] == true)
        .map(|rule| rule["rule"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn a_pack_compares_with_the_last_confirmed_node_and_names_what_hit() {
    let bench = Bench::new("m4a-pack", "");
    let first = bench.verdict(TWO_ASSERTS);
    bench.confirm(&first);
    let second = bench.verdict(ONE_ASSERT);
    assert_ne!(first, second);

    let answer = bench.pack(json!({"env": "dev", "node": second}));
    let pack = &answer["result"]["pack"];
    assert_eq!(
        pack["node"],
        json!({"env": "dev", "checkpoint": second}),
        "{answer}"
    );
    assert_eq!(
        pack["base"],
        json!({"node": {"env": "dev", "checkpoint": first}, "is": "confirmed"})
    );
    // What was done in between: the second verdict, and nothing before the
    // confirmed node.
    let methods: Vec<&str> = pack["between"]
        .as_array()
        .unwrap()
        .iter()
        .map(|op| op["method"].as_str().unwrap())
        .collect();
    // After the first verdict (its own record counts with its node): the
    // request about it and the second verdict. Not `env.up`, not the first
    // `verify.run`; records about other objects (the evidence, the
    // decision) are not about these workspaces.
    assert_eq!(methods, ["review.request", "verify.run"]);
    for op in pack["between"].as_array().unwrap() {
        assert_eq!(op["target"], "dev");
        assert!(
            op.get("summary").is_none() && op.get("output").is_none(),
            "{op}"
        );
    }
    // Both sides' verdicts, the pairing by name.
    assert_eq!(pack["node_side"]["verdicts"][0]["verdict"], "pass");
    assert_eq!(
        pack["node_side"]["verdicts"][0]["check_file"],
        json!({"text": "checks/boot.yaml", "from": "check_file"})
    );
    assert_eq!(pack["base_side"]["verdicts"][0]["asserts"], 2);
    assert_eq!(pack["checks"][0]["same_definition"], false);
    assert_eq!(pack["checks"][0]["node_asserts"], 1);
    assert_eq!(pack["checks"][0]["base_asserts"], 2);
    // The rules: fewer asserts and another definition; nothing else hit.
    assert_eq!(hit(pack), ["fewer-asserts", "check-changed"]);
    assert_eq!(
        rule(pack, "fewer-asserts")["hits"][0]["about"],
        json!({"text": "checks/boot.yaml", "from": "check_file"})
    );
    assert_eq!(
        pack["statement"],
        "命中了 2 条规则：fewer-asserts、check-changed"
    );
    // No repository: whether it had changes is not known, and said so.
    assert_eq!(rule(pack, "dirty-repo")["hit"], false);
    assert_eq!(
        rule(pack, "dirty-repo")["not_compared"]
            .as_array()
            .unwrap()
            .len(),
        1
    );

    // The first node is the start of its line: nothing to compare with.
    let start = bench.pack(json!({"env": "dev", "node": first}));
    let pack = &start["result"]["pack"];
    assert_eq!(pack["base"], Value::Null, "{start}");
    assert!(hit(pack).is_empty(), "{start}");
    assert_eq!(pack["statement"], "这些规则都没有命中，不代表没有问题");
    assert!(rule(pack, "check-changed")["not_compared"][0]["detail"]
        .as_str()
        .unwrap()
        .contains("线的起点"));

    // The image the verdict took is changed afterwards.
    let mut longer = IMAGE.to_vec();
    longer.extend_from_slice(b"more");
    fs::write(bench.fixture.repo.join("out/disk.img"), &longer).unwrap();
    let again = bench.pack(json!({"env": "dev", "node": second}));
    let moved = rule(&again["result"]["pack"], "image-moved");
    assert_eq!(moved["hit"], true, "{again}");
    assert_eq!(
        moved["hits"][0]["about"],
        json!({"text": "out/disk.img", "from": "input_path"})
    );
    // A link in its place is not followed, even to a file that would pass:
    // the same bytes, last changed long before the verdict.
    let elsewhere = bench.fixture.home.path().join("elsewhere");
    fs::create_dir_all(&elsewhere).unwrap();
    fs::write(elsewhere.join("disk.img"), IMAGE).unwrap();
    fs::File::options()
        .write(true)
        .open(elsewhere.join("disk.img"))
        .unwrap()
        .set_modified(std::time::UNIX_EPOCH + Duration::from_secs(946_684_800))
        .unwrap();
    fs::remove_file(bench.fixture.repo.join("out/disk.img")).unwrap();
    std::os::unix::fs::symlink(
        elsewhere.join("disk.img"),
        bench.fixture.repo.join("out/disk.img"),
    )
    .unwrap();
    let linked = bench.pack(json!({"env": "dev", "node": second}));
    assert!(
        rule(&linked["result"]["pack"], "image-moved")["hits"][0]["detail"]
            .as_str()
            .unwrap()
            .contains("没有这个文件"),
        "{linked}"
    );
    // So is a directory on the way that became a link.
    fs::remove_file(bench.fixture.repo.join("out/disk.img")).unwrap();
    fs::remove_dir(bench.fixture.repo.join("out")).unwrap();
    std::os::unix::fs::symlink(&elsewhere, bench.fixture.repo.join("out")).unwrap();
    let through = bench.pack(json!({"env": "dev", "node": second}));
    assert_eq!(
        rule(&through["result"]["pack"], "image-moved")["hit"],
        true,
        "{through}"
    );

    // Asked by a request: the same node, with the agent's words marked.
    let asked = bench.client.call_as(
        "review.request",
        json!({"env": "dev", "node": second, "note": "one assert is enough"}),
        "agent",
    );
    let id = asked["result"]["review"].as_str().unwrap();
    let by_request = bench.pack(json!({"review": id}));
    let pack = &by_request["result"]["pack"];
    assert_eq!(pack["review"], id);
    assert_eq!(
        pack["agent_note"],
        json!({"text": "one assert is enough", "from": "agent_note"})
    );
    assert_eq!(pack["node"]["checkpoint"], second);
}

#[test]
fn which_node_is_asked_for_and_the_pack_is_read_only() {
    let bench = Bench::new("m4a-pack-which", "");
    let made = bench
        .client
        .call_as("env.checkpoint", json!({"env": "dev"}), "agent");
    let node = made["result"]["checkpoint"].as_str().unwrap().to_string();
    for params in [json!({}), json!({"review": "r1", "node": node})] {
        let answer = bench.pack(params.clone());
        assert_eq!(
            error_code(&answer),
            "SYSEMBLE_INVALID_ARGUMENT",
            "{params}: {answer}"
        );
    }
    assert_eq!(
        error_code(&bench.pack(json!({"env": "dev", "node": "c99"}))),
        "SYSEMBLE_NOT_FOUND"
    );
    assert_eq!(
        error_code(&bench.pack(json!({"review": "r9"}))),
        "SYSEMBLE_NOT_FOUND"
    );
    // With a request, a workspace given must be the request's own.
    let asked = bench.client.call_as(
        "review.request",
        json!({"env": "dev", "node": node}),
        "agent",
    );
    let id = asked["result"]["review"].as_str().unwrap().to_string();
    assert!(bench.pack(json!({"review": id, "env": "dev"}))["result"].is_object());
    assert_eq!(
        error_code(&bench.pack(json!({"review": id, "env": "other"}))),
        "SYSEMBLE_INVALID_ARGUMENT"
    );

    // A node with no verdict, first of its line.
    let history_before = bench.client.call("history.query", json!({}))["result"]["records"]
        .as_array()
        .unwrap()
        .len();
    let answer = bench.pack(json!({"node": node}));
    let pack = &answer["result"]["pack"];
    assert_eq!(pack["node"]["env"], "dev", "{answer}");
    assert_eq!(hit(pack), ["no-verdict"]);
    assert_eq!(pack["statement"], "命中了 1 条规则：no-verdict");
    // Read-only: nothing was recorded.
    let history_after = bench.client.call("history.query", json!({}))["result"]["records"]
        .as_array()
        .unwrap()
        .len();
    assert_eq!(history_before, history_after);
}

#[test]
fn review_diff_compares_the_two_nodes_disks_in_a_job() {
    let bench = Bench::new("m4a-pack-diff", &val_support::sample_diff_json());
    let checkpoint = |client: &Client| {
        client.call_as("env.checkpoint", json!({"env": "dev"}), "agent")["result"]["checkpoint"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let first = checkpoint(&bench.client);
    bench.confirm(&first);
    let second = checkpoint(&bench.client);

    let started = bench.client.call_as(
        "review.diff",
        json!({"env": "dev", "node": second}),
        "agent",
    );
    let job = started["result"]["job"]
        .as_str()
        .unwrap_or_else(|| panic!("review.diff did not start: {started}"))
        .to_string();
    let waited = bench.client.wait_job(&job, 30);
    assert_eq!(waited["result"]["state"], "succeeded", "{waited}");
    let pack = &waited["result"]["result"]["pack"];
    assert_eq!(pack["base"]["node"]["checkpoint"], first);
    assert_eq!(pack["diff"]["files"]["added"][0]["path"], "/etc/new.conf");
    assert_eq!(
        pack["diff"]["baseline"],
        json!({"kind": "checkpoint", "env": "dev", "checkpoint": first})
    );
    // The first of its line is compared with the base image.
    let started =
        bench
            .client
            .call_as("review.diff", json!({"env": "dev", "node": first}), "agent");
    let job = started["result"]["job"].as_str().unwrap().to_string();
    let waited = bench.client.wait_job(&job, 30);
    assert_eq!(waited["result"]["state"], "succeeded", "{waited}");
    assert_eq!(
        waited["result"]["result"]["pack"]["diff"]["baseline"]["kind"],
        "base_image"
    );
    // `review.pack` never has a diff.
    let plain = bench.pack(json!({"env": "dev", "node": second}));
    assert!(plain["result"]["pack"].get("diff").is_none(), "{plain}");
}

// ---------------------------------------------------------------------------
// Each rule, hit and not hit, through `review.pack` (Q15 item 7). The
// verdicts here are written the way a verdict writes them and registered
// the way it registers them, so that each case is exactly the one wanted.
// ---------------------------------------------------------------------------

use sysemble_api::{
    Arch, EmulatorInfo, EvidenceEnvironment, EvidenceInputs, EvidenceManifest, EvidenceOrigin,
    InputFile, InputRole, Reason, RunRecord, Sealed, StepKind, StepRecord, Tally, TextSource,
    Verdict,
};

struct Made<'a> {
    file: &'a str,
    sha: &'a str,
    asserts: usize,
    runs: Vec<Verdict>,
    /// (kind, verdict, source) of each step of each run.
    steps: Vec<(StepKind, Verdict, Option<TextSource>)>,
    image: Option<(&'a str, u64)>,
}

impl Made<'_> {
    fn quiet() -> Made<'static> {
        Made {
            file: "checks/boot.yaml",
            sha: "a",
            asserts: 2,
            runs: vec![Verdict::Pass],
            steps: vec![
                (StepKind::Boot, Verdict::Pass, None),
                (StepKind::Assert, Verdict::Pass, Some(TextSource::Serial)),
            ],
            image: None,
        }
    }
}

impl Bench {
    /// A checkpoint of `dev`, as an agent makes one.
    fn checkpoint(&self) -> String {
        let made = self
            .client
            .call_as("env.checkpoint", json!({"env": "dev"}), "agent");
        made["result"]["checkpoint"].as_str().unwrap().to_string()
    }

    /// Evidence `id` about `dev:node`, written and registered.
    fn evidence(&self, id: &str, node: &str, made: Made<'_>) {
        let dir = self.fixture.home.path().join("evidence").join(id);
        fs::create_dir_all(&dir).unwrap();
        let mut check = String::from(
            "apiVersion: sysemble.dev/check/v1\ntarget: target.yaml\nsteps:\n  - boot: {}\n",
        );
        for _ in 0..made.asserts {
            check.push_str("  - assert: {exec: \"true\"}\n");
        }
        fs::write(dir.join("check.yaml"), check).unwrap();
        let runs: Vec<RunRecord> = made
            .runs
            .iter()
            .enumerate()
            .map(|(index, verdict)| RunRecord {
                run: index as u32 + 1,
                verdict: *verdict,
                reason: (*verdict == Verdict::Inconclusive).then_some(Reason::ToolError),
                steps: made
                    .steps
                    .iter()
                    .enumerate()
                    .map(|(step, (kind, verdict, source))| StepRecord {
                        index: step as u32 + 1,
                        kind: *kind,
                        params: json!({}),
                        verdict: *verdict,
                        reason: None,
                        detail: None,
                        started_at: None,
                        finished_at: None,
                        source: *source,
                        frames: Vec::new(),
                        serial_range: None,
                        exit_code: None,
                        target: None,
                        fault: None,
                        probe: None,
                        sbom: None,
                        audit: None,
                    })
                    .collect(),
            })
            .collect();
        let tally = Tally::of(&made.runs);
        let manifest = EvidenceManifest {
            id: id.to_string(),
            created_at: sysemble_runtime::oplog::now_timestamp(),
            job: "jabcdefghij".to_string(),
            workspace: "dev".to_string(),
            inputs: EvidenceInputs {
                files: made
                    .image
                    .iter()
                    .map(|(path, size)| InputFile {
                        role: InputRole::Image,
                        path: path.to_string(),
                        sha256: "0".repeat(64),
                        size: *size,
                    })
                    .collect(),
                check_sha256: made.sha.to_string(),
                check_file: Some(made.file.to_string()),
                target_sha256: "2".repeat(64),
                base_image: Some("sysemble-vm:0.5.0".to_string()),
                base_image_sha256: Some("3".repeat(64)),
                runtime_version: "0.0.1".to_string(),
                emulator: Some(EmulatorInfo {
                    version: "9".to_string(),
                    machine: "q35".to_string(),
                    accel: "tcg".to_string(),
                    arch: Arch::X86_64,
                }),
            },
            environment: EvidenceEnvironment::Simulated,
            protection: Sealed::Sealed,
            origin: Some(EvidenceOrigin {
                workspace: "dev".to_string(),
                checkpoint: Some(node.to_string()),
                stage: None,
            }),
            verdict: tally.verdict(),
            reason: None,
            tally,
            runs,
            limitations: Vec::new(),
            previous: None,
            targets: Vec::new(),
            networks: Vec::new(),
            matrix: None,
            bisect: None,
            baseline: None,
            machine: None,
        };
        fs::write(
            dir.join("manifest.json"),
            serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();
        use sysemble_runtime::oplog::OplogEntry;
        self.runtime
            .runtime()
            .oplog()
            .append(OplogEntry {
                session: "system".to_string(),
                actor: sysemble_api::Actor::System,
                method: sysemble_api::EVIDENCE_SEAL_METHOD.to_string(),
                target: id.to_string(),
                params_sha256: "0".repeat(64),
                summary: "verdict workspace=dev".to_string(),
                result: "ok".to_string(),
                duration_ms: 0,
                job: Some("jabcdefghij".to_string()),
            })
            .unwrap();
    }
}

#[test]
fn every_rule_hits_and_misses_through_the_pack() {
    let bench = Bench::new("m4a-pack-rules", "");
    let base = bench.checkpoint();
    bench.evidence("e1", &base, Made::quiet());
    bench.confirm(&base);

    // Each case: a new node on the same line (the base stays the confirmed
    // one), one verdict, and the rules that must hit — no more, no fewer.
    let mut number = 1;
    let mut case = |made: Option<Made<'_>>, dirty: bool, wanted: &[&str]| {
        let node = bench.checkpoint();
        if dirty {
            let path = bench
                .fixture
                .home
                .path()
                .join("workspaces/dev/checkpoints")
                .join(&node)
                .join("meta.json");
            let mut meta: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
            meta["repo"] = json!({"commit": null, "dirty": true});
            fs::write(&path, serde_json::to_vec(&meta).unwrap()).unwrap();
        }
        if let Some(made) = made {
            number += 1;
            bench.evidence(&format!("e{number}"), &node, made);
        }
        let answer = bench.pack(json!({"env": "dev", "node": node}));
        let pack = &answer["result"]["pack"];
        assert_eq!(pack["base"]["node"]["checkpoint"], base, "{node}: {answer}");
        assert_eq!(hit(pack), wanted, "{node}: {answer}");
        let statement = pack["statement"].as_str().unwrap();
        if wanted.is_empty() {
            assert_eq!(statement, "这些规则都没有命中，不代表没有问题");
        } else {
            assert_eq!(
                statement,
                format!("命中了 {} 条规则：{}", wanted.len(), wanted.join("、"))
            );
        }
    };

    case(Some(Made::quiet()), false, &[]);
    case(None, false, &["no-verdict"]);
    case(
        Some(Made {
            runs: vec![Verdict::Inconclusive],
            steps: vec![(StepKind::Boot, Verdict::Inconclusive, None)],
            ..Made::quiet()
        }),
        false,
        &["inconclusive"],
    );
    case(
        Some(Made {
            runs: vec![Verdict::Pass, Verdict::Fail],
            ..Made::quiet()
        }),
        false,
        &["unstable"],
    );
    case(
        Some(Made {
            file: "checks/screen.yaml",
            asserts: 0,
            steps: vec![
                (StepKind::Boot, Verdict::Pass, None),
                (StepKind::Wait, Verdict::Pass, Some(TextSource::Ocr)),
            ],
            ..Made::quiet()
        }),
        false,
        &["approx-only"],
    );
    case(
        Some(Made {
            sha: "b",
            asserts: 1,
            ..Made::quiet()
        }),
        false,
        &["fewer-asserts", "check-changed"],
    );
    case(
        Some(Made {
            sha: "c",
            asserts: 3,
            ..Made::quiet()
        }),
        false,
        &["check-changed"],
    );
    case(Some(Made::quiet()), true, &["dirty-repo"]);
    case(
        Some(Made {
            image: Some(("out/disk.img", IMAGE.len() as u64 + 1)),
            ..Made::quiet()
        }),
        false,
        &["image-moved"],
    );
    case(
        Some(Made {
            image: Some(("out/disk.img", IMAGE.len() as u64)),
            ..Made::quiet()
        }),
        false,
        &[],
    );
}
