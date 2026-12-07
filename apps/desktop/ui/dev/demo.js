// Development fixture: sample snapshots for reviewing the window in a plain
// browser (`index.html?demo=<scenario>`). The app never loads this file; it is
// requested only when the Tauri bridge is missing and `?demo=` is present.
//
// The shapes follow `DashboardSnapshot` in src-tauri/src/host/dashboard.rs,
// filled only as far as the window reads them; names and ids are made up.
// Scenarios: busy, calm, empty, setup, trouble, quit, many, flaky, down,
// starting.
(() => {
  "use strict";

  const ago = (minutes) => new Date(Date.now() - minutes * 60000).toISOString();

  function station(name, state, owner, extra) {
    const live = state !== "stopped" && state !== "failed";
    return {
      list: { name, state, address: live ? "192.168.64.7" : null, owner, session: "s-demo01", memory_mb: live ? 2048 : 0 },
      status: {
        name,
        id: `ws-${name}-7f3a`,
        state,
        ready: state === "ready",
        address: live ? "192.168.64.7" : null,
        owner,
        session: "s-demo01",
        created_at: ago(300),
        cpus: 2,
        memory_mb: 2048,
        image: "sysemble-vm:0.4.1",
        channels: { repo: "rw", network: "off", credentials: "none" },
        repo: { host: "/Users/demo/project", guest: "/work", access: "rw", host_uid: 501, host_gid: 20 },
        helper: { paused: false },
        warnings: [],
      },
      status_error: null,
      ...(extra || {}),
    };
  }

  let seq = 100;
  function record(minutes, actor, method, target, result) {
    seq += 1;
    return { seq, ts: ago(minutes), session: "s-demo01", actor, method, target, params_sha256: "", summary: "", result: result || "ok", duration_ms: 240, job: null, prev: "", hash: "" };
  }

  function base() {
    return {
      runtime: {
        ready: true,
        socket: "~/Library/Application Support/Sysemble/run/api.sock",
        home: "~/Library/Application Support/Sysemble",
        app_version: "0.0.1",
        background: false,
        started_ms: 3600000,
        components: [
          { kind: "helper", path: "/Applications/Sysemble.app/Contents/Helpers/sysemble-vm", found: true, source: "bundle", detail: "" },
          { kind: "base_image", path: "~/Library/Application Support/Sysemble/images/0.4.1", found: true, source: "home", detail: "" },
          { kind: "guest_tool", path: "/Applications/Sysemble.app/Contents/Resources/sysemble-guest", found: true, source: "bundle", detail: "" },
        ],
        missing: [],
      },
      stations: [],
      station_warnings: [],
      jobs: [],
      history: [],
      errors: [],
      quit: { state: "running", plan: null },
      setup: {
        bundle: null,
        image: { status: "ready", phase: "ready", percent: 100, version: "0.4.1", path: null, error: null, reused: true },
        provision: {
          cli_link: { status: "unchanged", path: "~/.local/bin/sysemble", target: "", message: "" },
          skills: [{ id: "agent", target: "", status: "unchanged", version: "1", message: "" }],
          path_hint: null,
          error: null,
        },
      },
    };
  }

  const scenarios = {
    busy() {
      const snap = base();
      snap.stations = [station("dev", "ready", "user"), station("test", "stopped", "agent")];
      snap.jobs = [
        { job: "jb3k9x2m4q1", kind: "env.exec --detach", state: "failed", env: "dev", created_at: ago(45) },
        { job: "jb3k9x2m4q0", kind: "env.exec --detach", state: "succeeded", env: "dev", created_at: ago(70) },
      ];
      snap.history = [
        record(1500, "agent", "env.run", "test"),
        record(1445, "agent", "env.down", "test"),
        record(80, "agent", "env.up", "dev"),
        record(62, "agent", "env.restore", "dev"),
        record(48, "agent", "env.checkpoint", "dev"),
        record(45, "agent", "env.run", "dev", "SYSEMBLE_JOB_FAILED"),
        record(40, "user", "env.takeover", "dev"),
        record(38, "agent", "env.exec", "dev", "SYSEMBLE_USER_IN_CONTROL"),
      ];
      return snap;
    },
    calm() {
      const snap = base();
      snap.stations = [station("dev", "ready", "agent"), station("test", "stopped", "agent")];
      snap.jobs = [
        { job: "jb3k9x2m4q2", kind: "env.exec --detach", state: "running", env: "dev", created_at: ago(6) },
        { job: "jb3k9x2m4q0", kind: "env.exec --detach", state: "succeeded", env: "dev", created_at: ago(70) },
      ];
      snap.history = [record(80, "agent", "env.up", "dev"), record(48, "agent", "env.checkpoint", "dev"), record(6, "agent", "env.run", "dev")];
      return snap;
    },
    empty() {
      return base();
    },
    setup() {
      const snap = base();
      snap.setup.image = { status: "installing", phase: "installing", percent: 60, version: null, path: null, error: null, reused: false };
      snap.setup.provision.cli_link.status = "created";
      snap.setup.provision.path_hint = 'export PATH="$HOME/.local/bin:$PATH"';
      return snap;
    },
    trouble() {
      const snap = base();
      const helper = snap.runtime.components[0];
      helper.found = false;
      helper.detail = "not found in the app bundle or the data folder";
      snap.runtime.missing = [helper];
      snap.stations = [
        station("dev", "failed", "agent", {
          status: null,
          status_error: { method: "env.status", code: "SYSEMBLE_VM_FAILED", message: "the virtual machine exited unexpectedly", retryable: false, next: null },
        }),
      ];
      snap.errors = [{ method: "env.status", code: "SYSEMBLE_VM_FAILED", message: "the virtual machine exited unexpectedly", retryable: false, next: null }];
      snap.history = [record(30, "agent", "env.up", "dev"), record(4, "system", "env.down", "dev", "SYSEMBLE_VM_FAILED")];
      return snap;
    },
    many() {
      const snap = scenarios.calm();
      // Listed by id, as the runtime does; the ages are deliberately not in
      // that order.
      for (let index = 0; index < 9; index += 1) {
        snap.jobs.push({ job: `jbmany0000${index}`, kind: "env.exec --detach", state: "failed", env: "dev", created_at: ago(10 + ((index * 4) % 9)) });
      }
      return snap;
    },
    flaky() {
      return scenarios.calm();
    },
    down() {
      return base();
    },
    starting() {
      const snap = base();
      snap.runtime.ready = false;
      return snap;
    },
    quit() {
      const snap = scenarios.calm();
      snap.quit = { state: "confirming", plan: { needs_confirmation: true, running_envs: ["dev"], running_jobs: ["jb3k9x2m4q2"], message: "" } };
      return snap;
    },
  };

  // Trees for the Progress view, shaped like `TreesView` in dashboard.rs.
  function treeNode(id, parent, minutes, extra) {
    const [workspace, checkpoint] = id.split(":");
    return {
      id,
      workspace,
      checkpoint,
      parent,
      kind: "manual",
      stage: null,
      label: null,
      created_at: ago(minutes),
      repo_commit: "4d2760d1c0ffee00000000000000000000000000",
      repo_dirty: false,
      evidence: [],
      current_of: [],
      ...(extra || {}),
    };
  }

  function trees(name) {
    if (name === "empty" || name === "setup" || name === "starting") return { trees: [], left_out: 0, errors: [] };
    const milestone = (stage) => ({ kind: "milestone", stage });
    const auto = (verdicts) => ({ kind: "auto", label: "before a verdict", evidence: verdicts });
    // dev: a long line with milestones and verdicts; exp parted from the
    // kernel milestone, failed once, and is where it stopped.
    const dev = [
      treeNode("dev:c1", null, 600, milestone("base-ready")),
      treeNode("dev:c2", "dev:c1", 560, { label: "toolchain unpacked" }),
      treeNode("dev:c3", "dev:c2", 500, milestone("kernel-built")),
      treeNode("dev:c4", "dev:c3", 420),
      treeNode("dev:c5", "dev:c4", 400, auto([{ id: "e1", verdict: "fail" }])),
      treeNode("dev:c6", "dev:c5", 330, { repo_dirty: true, label: "fixed the initramfs hook" }),
      treeNode("dev:c7", "dev:c6", 300, auto([{ id: "e3", verdict: "inconclusive" }, { id: "e4", verdict: "pass" }])),
      treeNode("dev:c8", "dev:c7", 240, milestone("boots-to-login")),
      treeNode("dev:c9", "dev:c8", 90, { repo_dirty: true }),
      treeNode("dev:c10", "dev:c9", 12, { ...auto([{ id: "e6", verdict: "pass" }]), current_of: ["dev"] }),
      treeNode("exp:c1", "dev:c3", 380, { label: "try the 6.12 config" }),
      treeNode("exp:c2", "exp:c1", 350, { ...auto([{ id: "e2", verdict: "fail" }]), current_of: ["exp"] }),
    ];
    const first = {
      env: "dev",
      nodes: dev.slice().sort((a, b) => a.created_at.localeCompare(b.created_at)),
      workspaces: [
        { name: "dev", state: "ready", origin: null, position: "dev:c10" },
        { name: "exp", state: "stopped", origin: "dev:c3", position: "exp:c2" },
      ],
    };
    const old = {
      env: "probe",
      nodes: [
        treeNode("probe:c1", null, 3000, { ...auto([{ id: "e0", verdict: "pass" }]), current_of: ["probe"] }),
      ],
      workspaces: [{ name: "probe", state: "archived", origin: null, position: "probe:c1" }],
    };
    const all = [first, old];
    if (name === "many") {
      for (let n = 1; n <= 4; n += 1) {
        all.push({
          env: `run-${n}`,
          nodes: [treeNode(`run-${n}:c1`, null, 4000 + n * 60, auto([{ id: `e${10 + n}`, verdict: n === 2 ? "fail" : "pass" }]))],
          workspaces: [{ name: `run-${n}`, state: "archived", origin: null, position: `run-${n}:c1` }],
        });
      }
      return { trees: all, left_out: 3, errors: [] };
    }
    if (name === "trouble") {
      return { trees: all, left_out: 0, errors: [{ method: "env.tree", code: "SYSEMBLE_INTERNAL", message: "cannot read checkpoints", retryable: false, next: null }] };
    }
    // M4: confirmation marks on two nodes (design 0020 §4).
    const nodes = all.flatMap((tree) => tree.nodes || []);
    if (nodes.length > 2) {
      nodes[1].review = { review: "r1", state: "confirmed", note: null, decided_at: ago(50) };
      nodes[nodes.length - 1].review = { review: "r2", state: "waiting", note: null, decided_at: null };
    }
    return { trees: all, left_out: 0, errors: [] };
  }

  const PACK = {
    node: { env: "web", checkpoint: "c7" },
    review: "r1",
    agent_note: { text: "the installer finishes now", from: "agent_note" },
    base: { node: { env: "web", checkpoint: "c4" }, is: "confirmed" },
    between: [
      { seq: 41, ts: ago(30), actor: "agent", method: "env.exec", target: "web", result: "ok" },
      { seq: 44, ts: ago(12), actor: "agent", method: "verify.run", target: "web", result: "ok" },
      { seq: 45, ts: ago(9), actor: "agent", method: "review.request", target: "web", result: "ok" },
    ],
    between_omitted: 0,
    between_note: null,
    node_side: {
      node: { env: "web", checkpoint: "c7" }, kind: "auto", stage: null, label: null, created_at: ago(12),
      repo_commit: "3f2a9c1d00000000000000000000000000000000", repo_dirty: true,
      verdicts: [{ evidence: "e9", created_at: ago(11), verdict: "pass", reason: null, tally: { pass: 1, fail: 0, inconclusive: 0 }, check_file: { text: "checks/install.yaml", from: "check_file" }, check_sha256: "b".repeat(64), asserts: 1 }],
      unreadable: [],
    },
    base_side: {
      node: { env: "web", checkpoint: "c4" }, kind: "milestone", stage: "base", label: null, created_at: ago(240),
      repo_commit: "1a2b3c4d00000000000000000000000000000000", repo_dirty: false,
      verdicts: [{ evidence: "e5", created_at: ago(239), verdict: "pass", reason: null, tally: { pass: 1, fail: 0, inconclusive: 0 }, check_file: { text: "checks/install.yaml", from: "check_file" }, check_sha256: "a".repeat(64), asserts: 3 }],
      unreadable: [],
    },
    checks: [],
    rules: [
      { rule: "fewer-asserts", hit: true, hits: [{ detail: "断言 1 步，比较的节点用同一份检验时是 3 步（e9 对 e5）", about: { text: "checks/install.yaml", from: "check_file" } }], not_compared: [] },
      { rule: "check-changed", hit: true, hits: [{ detail: "检验定义的摘要不同（e9 对 e5）", about: { text: "checks/install.yaml", from: "check_file" } }], not_compared: [] },
      { rule: "dirty-repo", hit: true, hits: [{ detail: "打这个节点时仓库有未提交的改动", about: null }], not_compared: [] },
    ],
    statement: "命中了 3 条规则：fewer-asserts、check-changed、dirty-repo",
  };

  const rules = {
    gates: { rm: true, network: false, credential: true, waiver: true, release: true },
    approval_timeout_s: 86400,
    source: "ok",
    saved_with: null,
  };

  const waiting = {
    approvals: [
      { job: "jnet0000001", gate: "network", method: "env.up", env: "web", summary: "start workspace web with its network on", requested_at: ago(14), expires_at: new Date(Date.now() + 22 * 3600000).toISOString(), state: "waiting", decided_at: null, note: null, auth: null },
      { job: "jwaive00001", gate: "waiver", method: "baseline.waive", env: "web", summary: "waive a deviation from a baseline (workspace web)", requested_at: ago(3), expires_at: new Date(Date.now() + 23 * 3600000).toISOString(), state: "waiting", decided_at: null, note: null, auth: null },
    ],
    reviews: [{ review: "r1", env: "web", node: "c7", requested_at: ago(9), agent_note: "the installer finishes now", state: "waiting", decided_at: null, note: null }],
    errors: [],
  };

  function connect(name) {
    const snap = (scenarios[name] || scenarios.busy)();
    const forest = trees(name);
    let reads = 0;
    const find = (env) => snap.stations.find((view) => view.list.name === env);
    return async (command, args) => {
      if (command === "runtime_snapshot") {
        reads += 1;
        // `?demo=flaky`: every read after the first fails, to review the stale note.
        if (name === "flaky" && reads > 1) throw { code: "SYSEMBLE_INTERNAL", message: "snapshot task failed" };
        // `?demo=down`: no read ever succeeds.
        if (name === "down") throw { code: "SYSEMBLE_INTERNAL", message: "snapshot task failed" };
        return JSON.parse(JSON.stringify(snap));
      }
      if (command === "tree_snapshot") return JSON.parse(JSON.stringify(forest));
      if (command === "station_action") {
        const view = find(args.env);
        if (!view) return { ok: false, data: null, error: { method: "env.status", code: "SYSEMBLE_NOT_FOUND", message: "no such workspace", retryable: false, next: null } };
        if (args.action === "takeover") {
          view.list.owner = "user";
          snap.history.push(record(0, "user", "env.takeover", args.env));
        } else if (args.action === "handback") {
          view.list.owner = "agent";
          snap.history.push(record(0, "user", "env.handback", args.env));
        } else if (args.action === "down") {
          view.list.state = "stopped";
          view.list.owner = "agent";
          snap.history.push(record(0, "user", "env.down", args.env));
        }
        return { ok: true, data: {}, error: null };
      }
      // M4 (design 0020): what waits for a decision, the review pack.
      if (command === "pending_snapshot") return JSON.parse(JSON.stringify(waiting));
      if (command === "approval_decide") {
        const item = waiting.approvals.find((approval) => approval.job === args.job);
        if (item && args.approve && (item.gate === "waiver" || item.gate === "release")) {
          return { outcome: "not_sent", owner: "unavailable" };
        }
        waiting.approvals = waiting.approvals.filter((approval) => approval.job !== args.job);
        return { outcome: "done", answer: { job: args.job, state: args.approve ? "running" : "failed" } };
      }
      if (command === "review_decide") {
        waiting.reviews = waiting.reviews.filter((review) => review.review !== args.review);
        return { outcome: "done", answer: { review: args.review, state: args.confirm ? "confirmed" : "rejected" } };
      }
      if (command === "read_method" && args.method === "target.list") {
        return { ok: true, data: { targets: [{ name: "main", state: "running", memory_mb: 1024, networks: [], made_by: "agent" }] }, error: null };
      }
      if (command === "read_method" && args.method === "job.logs") {
        const lines = Array.from({ length: 30 }, (_, n) => `[${String(n).padStart(2, "0")}] compiling unit ${n} of 30`);
        return { ok: true, data: { job: args.job, stdout: lines.join("\n") + "\n", stderr: "" }, error: null };
      }
      if (command === "read_method" && args.method === "history.verify") {
        return { ok: true, data: { ok: true, files: 1, lines: 1284, first_break: null }, error: null };
      }
      if (command === "read_method" && args.method === "evidence.list") {
        const all = [
          { id: "e5", created_at: ago(239), workspace: "web", verdict: "pass", reason: null, job: "jverify0001", problem: null },
          { id: "e8", created_at: ago(60), workspace: "dev", verdict: "fail", reason: null, job: "jverify0002", problem: null },
          { id: "e9", created_at: ago(11), workspace: "web", verdict: "inconclusive", reason: "approximate_only", job: "jverify0003", problem: null },
        ];
        const rows = all.filter((row) => (!args.params.verdict || row.verdict === args.params.verdict) && (!args.params.workspace || row.workspace === args.params.workspace));
        return { ok: true, data: { evidence: rows }, error: null };
      }
      if (command === "read_method" && args.method === "evidence.get") {
        const manifest = {
          id: args.params.id, created_at: ago(60), job: "jverify0002", workspace: "dev",
          inputs: { files: [{ role: "image", path: "out/disk.img", sha256: "4f2a".repeat(16), size: 1024 }], check_sha256: "1".repeat(64), check_file: "checks/boot.yaml", target_sha256: "2".repeat(64), base_image: "sysemble-vm:0.4.1", base_image_sha256: "3".repeat(64), runtime_version: "0.0.1", emulator: { version: "9", machine: "virt", accel: "hvf", arch: "aarch64" } },
          environment: "simulated", protection: "sealed", origin: { workspace: "dev", checkpoint: "c5", stage: null },
          verdict: "fail", reason: null, tally: { pass: 0, fail: 1, inconclusive: 0 },
          runs: [{ run: 1, verdict: "fail", reason: null, steps: [
            { index: 1, kind: "boot", params: {}, verdict: "pass", reason: null, detail: "reached login after 21 s" },
            { index: 2, kind: "assert", params: {}, verdict: "fail", reason: null, detail: "the output is \"2.0\", expected \"1.0\"" },
          ] }],
          limitations: [], previous: null,
        };
        return { ok: true, data: { manifest, files: [{ path: "frames/3.png", size: 1, sha256: "0".repeat(64) }, { path: "serial/boot-1", size: 1, sha256: "0".repeat(64) }], digest: "0".repeat(64), dir: "/demo" }, error: null };
      }
      if (command === "evidence_file") {
        if (args.path.endsWith(".png")) {
          const canvas = document.createElement("canvas");
          canvas.width = 320;
          canvas.height = 120;
          const draw = canvas.getContext("2d");
          draw.fillStyle = "#000";
          draw.fillRect(0, 0, 320, 120);
          draw.fillStyle = "#ccc";
          draw.font = "14px monospace";
          draw.fillText("Debian GNU/Linux 12 demo ttyS0", 10, 30);
          draw.fillText("demo login: _", 10, 54);
          return { ok: true, data: { path: args.path, kind: "image", data: canvas.toDataURL(), truncated: false }, error: null };
        }
        return { ok: true, data: { path: args.path, kind: "text", data: "[    0.000000] Booting Linux\n[    2.140000] systemd[1]: Reached target Login Prompts.\ndemo login: ", truncated: false }, error: null };
      }
      if (command === "read_method" && args.method === "evidence.verify") {
        return { ok: true, data: { checked: [args.params.id] }, error: null };
      }
      if (command === "read_method" && args.method === "gate.get") {
        return { ok: true, data: JSON.parse(JSON.stringify(rules)), error: null };
      }
      if (command === "gates_save") {
        const loosened = ["rm", "network", "credential"].some((gate) => rules.gates[gate] && !args.gates[gate]);
        if (loosened) return { outcome: "not_sent", owner: "unavailable" };
        rules.gates = { ...rules.gates, ...args.gates };
        rules.approval_timeout_s = args.approvalTimeoutS;
        return { outcome: "done", answer: rules };
      }
      if (command === "read_method" && args.method === "review.pack") {
        return { ok: true, data: { pack: JSON.parse(JSON.stringify(PACK)) }, error: null };
      }
      if (command === "set_language") return null;
      if (command === "job_cancel") {
        const job = snap.jobs.find((item) => item.job === args.job);
        if (job) job.state = "cancelled";
        return { ok: true, data: {}, error: null };
      }
      if (command === "request_quit") {
        snap.quit = { state: "confirming", plan: { needs_confirmation: true, running_envs: snap.stations.filter((view) => view.list.state === "ready").map((view) => view.list.name), running_jobs: [], message: "" } };
        return snap.quit;
      }
      if (command === "cancel_quit") {
        snap.quit = { state: "running", plan: null };
        return true;
      }
      if (command === "confirm_quit") {
        snap.quit = { state: "quitting", plan: null };
        return true;
      }
      throw new Error(`demo: unknown command ${command}`);
    };
  }

  window.SysembleDemo = { connect, scenarios: Object.keys(scenarios) };
})();
