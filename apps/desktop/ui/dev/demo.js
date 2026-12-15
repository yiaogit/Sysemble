// Development fixture: sample snapshots for reviewing the window in a plain
// browser (`index.html?demo=<scenario>`). The app never loads this file; it is
// requested only when the Tauri bridge is missing and `?demo=` is present.
//
// The shapes follow `DashboardSnapshot` in src-tauri/src/host/dashboard.rs,
// filled only as far as the window reads them; names and ids are made up.
// Scenarios: busy, calm, empty, setup, trouble, quit, many, flaky, down, rules,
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
        image: "sysemble-vm:0.5.0",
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
          { kind: "base_image", path: "~/Library/Application Support/Sysemble/images/0.5.0", found: true, source: "home", detail: "" },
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
        image: { status: "ready", phase: "ready", percent: 100, version: "0.5.0", path: null, error: null, reused: true },
        provision: {
          cli_link: { status: "unchanged", path: "~/.local/bin/sysemble", target: "", message: "" },
          skills: [{ id: "agent", target: "", status: "unchanged", version: "1", message: "" }],
          path_hint: null,
          error: null,
        },
      },
    };
  }

  // A pretend workspace desktop (design 0024): a panel, a window and a
  // clock that moves, so the small view has something that changes.
  function pretendDesk() {
    const WIDTH = 1280;
    const HEIGHT = 800;
    const canvas = document.createElement("canvas");
    canvas.width = WIDTH;
    canvas.height = HEIGHT;
    const ctx = canvas.getContext("2d");
    function draw(stamp) {
      ctx.fillStyle = "#2b4a6f";
      ctx.fillRect(0, 0, WIDTH, HEIGHT);
      ctx.fillStyle = "#1d1f23";
      ctx.fillRect(0, 0, WIDTH, 28);
      ctx.fillStyle = "#e6e6e6";
      ctx.font = "14px sans-serif";
      ctx.fillText("Applications", 12, 19);
      ctx.fillText(stamp, WIDTH - 80, 19);
      ctx.fillStyle = "#f4f4f4";
      ctx.fillRect(160, 120, 760, 460);
      ctx.fillStyle = "#3a3d44";
      ctx.fillRect(160, 120, 760, 30);
      ctx.fillStyle = "#e6e6e6";
      ctx.fillText("Terminal - dev@sysemble-vm: /work", 172, 140);
      ctx.fillStyle = "#222";
      ctx.font = "15px monospace";
      ctx.fillText("dev@sysemble-vm:/work$ make check", 176, 180);
      ctx.fillText("checking 14 items ... ok", 176, 202);
    }
    return {
      frame(known) {
        // The clock shows ten-second steps: most reads find the same picture.
        const now = new Date();
        const stamp = `${String(now.getHours()).padStart(2, "0")}:${String(now.getMinutes()).padStart(2, "0")}:${String(Math.floor(now.getSeconds() / 10) * 10).padStart(2, "0")}`;
        const frame = { digest: `desk-${stamp}`, width: WIDTH, height: HEIGHT, taken_at: now.toISOString() };
        if (known === frame.digest) return { ok: true, data: { unchanged: true, frame }, error: null };
        draw(stamp);
        return { ok: true, data: { frame, width: WIDTH, height: HEIGHT, scale: 1, png_base64: canvas.toDataURL("image/png").split(",")[1] }, error: null };
      },
    };
  }

  const scenarios = {
    busy() {
      const snap = base();
      snap.stations = [station("dev", "ready", "user"), station("test", "stopped", "agent")];
      // `dev` has a display of its own (design 0024).
      snap.stations[0].status.display = { width: 1280, height: 800, window_open: false };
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
      nodes[1].review = { review: "r1", state: "confirmed", note: "the installer path looks right", decided_at: ago(50) };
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

  const notices = { approvals: true, failures: true };
  // Credentials (design 0016): names, kinds, hosts, where attached; never a value.
  const credentials = [
    { name: "gh", kind: "token", hosts: ["github.com"], attached_to: ["dev"], added_at: ago(60 * 26) },
    { name: "deploy", kind: "ssh", hosts: ["git.example.test"], attached_to: [], added_at: ago(60 * 3) },
  ];
  // Evidence for the Evidence page: a verdict with a baseline (e5, its
  // baseline checks e6 and e7), three matrix cells (e8–e10, one not started)
  // and two bisection steps (e11, e12).
  const IMG = "4f2a".repeat(16);
  const CHK = "1".repeat(64);
  const DEMO_EVIDENCE = [
    { id: "e5", created_at: ago(239), workspace: "web", verdict: "pass", reason: null, job: "jverify0001", check_file: "checks/install.yaml", problem: null, check: CHK, image: IMG },
    { id: "e6", created_at: ago(238), workspace: "web", verdict: "pass", reason: null, job: "jverify0001", check_file: null, problem: null, check: "6".repeat(64), image: IMG, label: { baseline: { job: "jverify0001", name: "minimal", check: "login" } } },
    { id: "e7", created_at: ago(237), workspace: "web", verdict: "fail", reason: null, job: "jverify0001", check_file: null, problem: null, check: "7".repeat(64), image: IMG, label: { baseline: { job: "jverify0001", name: "minimal", check: "listeners" } } },
    { id: "e8", created_at: ago(61), workspace: "dev", verdict: "pass", reason: null, job: "jmatrix0002", check_file: "checks/boot.yaml", problem: null, check: CHK, image: IMG, label: { matrix: { job: "jmatrix0002", cell: 1, cells: 3, values: { "web.memory_mb": 512 } } } },
    { id: "e9", created_at: ago(60), workspace: "dev", verdict: "fail", reason: null, job: "jmatrix0002", check_file: "checks/boot.yaml", problem: null, check: CHK, image: IMG, label: { matrix: { job: "jmatrix0002", cell: 2, cells: 3, values: { "web.memory_mb": 256 } } } },
    { id: "e11", created_at: ago(20), workspace: "web", verdict: "pass", reason: null, job: "jbisect0003", check_file: "checks/boot.yaml", problem: null, check: CHK, image: "9".repeat(64), label: { bisect: { job: "jbisect0003", commit: "a1b2c3d4e5f6a7b8", commit_source: "workspace" } } },
    { id: "e12", created_at: ago(11), workspace: "web", verdict: "fail", reason: null, job: "jbisect0003", check_file: "checks/boot.yaml", problem: null, check: CHK, image: "8".repeat(64), label: { bisect: { job: "jbisect0003", commit: "f6e5d4c3b2a1f0e9", commit_source: "workspace" } } },
  ];
  const DEMO_JOBS = {
    jverify0001: { verdict: "pass", reason: null, runs: [], cells: [], evidence: "e5", baseline: { name: "minimal", checks: [], deviations: [] } },
    jmatrix0002: {
      verdict: "fail", reason: null, runs: [], evidence: null,
      cells: [
        { cell: 1, settings: [{ target: "web", field: "memory_mb", value: 512 }], verdict: "pass", reason: null, evidence: "e8", not_started: null },
        { cell: 2, settings: [{ target: "web", field: "memory_mb", value: 256 }], verdict: "fail", reason: null, evidence: "e9", not_started: null },
        { cell: 3, settings: [{ target: "web", field: "memory_mb", value: 128 }], verdict: "inconclusive", reason: null, evidence: null, not_started: "budget" },
      ],
    },
    jbisect0003: {
      status: "found", first_bad: "f6e5d4c3b2a1f0e9", last_good: "a1b2c3d4e5f6a7b8", remaining: [], candidates: 5, leftover: null,
      steps: [
        { commit: "0badc0de0badc0de", subject: "Bump the parser", build_exit: 2, verdict: null, reason: null, class: "skipped", evidence: null },
        { commit: "a1b2c3d4e5f6a7b8", subject: "Tidy the boot script", build_exit: 0, verdict: "pass", reason: null, class: "good", evidence: "e11" },
        { commit: "f6e5d4c3b2a1f0e9", subject: "Start the service earlier", build_exit: 0, verdict: "fail", reason: null, class: "bad", evidence: "e12" },
      ],
    },
  };
  const DEMO_BASELINE = {
    job: "jverify0001", own_verdict: "pass", overall: "fail",
    checks: [
      { name: "login", verdict: "pass", reason: null, evidence: "e6" },
      { name: "listeners", verdict: "fail", reason: null, evidence: "e7" },
      { name: "world-writable", verdict: "inconclusive", reason: "baseline_target_missing", evidence: null },
    ],
    deviations: [
      { id: "listeners:1", check: "listeners", step: 1, verdict: "fail", reason: null, waiver: { reason: "port 8080 is the service under test", note: null, approved_at: ago(200) } },
      { id: "world-writable:0", check: "world-writable", step: 0, verdict: "inconclusive", reason: "baseline_target_missing", waiver: null },
    ],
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
      { job: "jcred000001", gate: "credential", method: "credential.attach", env: "web", summary: "attach credential gh (token, for github.com) to workspace web", requested_at: ago(6), expires_at: new Date(Date.now() + 23 * 3600000).toISOString(), state: "waiting", decided_at: null, note: null, auth: null },
      { job: "jwaive00001", gate: "waiver", method: "baseline.waive", env: "web", summary: "waive a deviation from a baseline (workspace web)", requested_at: ago(3), expires_at: new Date(Date.now() + 23 * 3600000).toISOString(), state: "waiting", decided_at: null, note: null, auth: null },
    ],
    reviews: [{ review: "r1", env: "web", node: "c7", requested_at: ago(9), agent_note: "the installer finishes now", state: "waiting", decided_at: null, note: null }],
    rules_changed_outside: false,
    errors: [],
  };

  // A pretend target screen (designs 0022 and 0023): a terminal that shows
  // what was typed and where the pointer is, read the slow way as pictures
  // and the fast way as pieces.
  function pretendScreen() {
    const WIDTH = 720;
    const HEIGHT = 400;
    const canvas = document.createElement("canvas");
    canvas.width = WIDTH;
    canvas.height = HEIGHT;
    const ctx = canvas.getContext("2d", { willReadFrequently: true });
    const state = { lines: ["Debian GNU/Linux 12 target tty1", "", "target login: "], pointer: null, shift: false, serial: 1, open: null, delivered: null, opened: 0, wake: null };
    const LETTERS = { Space: " ", Minus: "-", Equal: "=", Comma: ",", Period: ".", Slash: "/", Semicolon: ";" };
    function draw() {
      ctx.fillStyle = "#000";
      ctx.fillRect(0, 0, WIDTH, HEIGHT);
      ctx.fillStyle = "#c8c8c8";
      ctx.font = "16px monospace";
      ctx.textBaseline = "top";
      state.lines.slice(-24).forEach((line, row) => ctx.fillText(line, 4, 4 + row * 16));
      if (state.pointer) {
        ctx.fillStyle = state.pointer.buttons ? "#ff5252" : "#4fc3f7";
        ctx.fillRect(state.pointer.x - 3, state.pointer.y - 3, 7, 7);
      }
    }
    function changed() {
      state.serial += 1;
      draw();
      if (state.wake) state.wake();
    }
    function type(text) {
      for (const char of text) {
        if (char === "\n") state.lines.push("$ ");
        else if (char === "\b") state.lines[state.lines.length - 1] = state.lines[state.lines.length - 1].slice(0, -1);
        else state.lines[state.lines.length - 1] += char;
      }
      changed();
    }
    function packet(kind, full, body) {
      const bytes = new Uint8Array(20 + body.length);
      const head = new DataView(bytes.buffer);
      head.setUint8(0, kind);
      head.setUint8(1, full ? 1 : 0);
      head.setUint32(4, state.serial, true);
      if (kind === 1) {
        [WIDTH, HEIGHT, 0, 0, WIDTH, HEIGHT].forEach((value, index) => head.setUint16(8 + index * 2, value, true));
      }
      bytes.set(body, 20);
      return bytes.buffer;
    }
    draw();
    return {
      state,
      frame(known) {
        const frame = { digest: `demo-${state.serial}`, width: WIDTH, height: HEIGHT, taken_at: new Date().toISOString() };
        if (known === frame.digest) return { ok: true, data: { unchanged: true, frame }, error: null };
        return { ok: true, data: { frame, png_base64: canvas.toDataURL("image/png").split(",")[1] }, error: null };
      },
      input(input) {
        if (input.text) type(input.text);
        for (const key of input.keys || []) type(key === "enter" ? "\n" : key === "backspace" ? "\b" : `<${key}>`);
        for (const action of input.pointer || []) {
          const at = /^(?:move|click):(\d+),(\d+)/.exec(action);
          if (at) state.pointer = { x: Number(at[1]), y: Number(at[2]), buttons: action.startsWith("click") ? 1 : 0 };
        }
        if ((input.pointer || []).length) changed();
        return { ok: true, data: { sent: 1, to: input.pointer ? "pointer" : "keyboard", screen: { width: WIDTH, height: HEIGHT } }, error: null };
      },
      open() {
        state.opened += 1;
        state.open = state.opened;
        state.delivered = null;
        return { ok: true, data: { id: state.open, width: WIDTH, height: HEIGHT }, error: null };
      },
      async poll(id, known, waitMs) {
        const closed = () => packet(2, false, new TextEncoder().encode("the display closed"));
        if (id !== state.open) return closed();
        if (known !== null && known === state.delivered && known === state.serial) {
          await new Promise((resolve) => {
            state.wake = resolve;
            setTimeout(resolve, waitMs);
          });
          state.wake = null;
          if (id !== state.open) return closed();
          if (known === state.serial) return packet(0, false, new Uint8Array(0));
        }
        state.delivered = state.serial;
        return packet(1, true, ctx.getImageData(0, 0, WIDTH, HEIGHT).data);
      },
      touch(id, touches) {
        if (id !== state.open) return { ok: false, data: null, error: { method: "target.display", code: "SYSEMBLE_INVALID_ARGUMENT", message: "the display is not open", retryable: false, next: null } };
        for (const touch of touches) {
          if (touch.kind === "key") {
            if (touch.code.startsWith("Shift")) state.shift = touch.down;
            else if (touch.down) {
              const letter = /^Key([A-Z])$/.exec(touch.code);
              const digit = /^Digit([0-9])$/.exec(touch.code);
              if (letter) type(state.shift ? letter[1] : letter[1].toLowerCase());
              else if (digit) type(digit[1]);
              else if (touch.code === "Enter") type("\n");
              else if (touch.code === "Backspace") type("\b");
              else if (LETTERS[touch.code]) type(LETTERS[touch.code]);
            }
          } else if (touch.kind === "pointer") {
            state.pointer = { x: touch.x, y: touch.y, buttons: touch.buttons };
            changed();
          } else if (touch.kind === "wheel") type(touch.lines > 0 ? "<wheel down>" : "<wheel up>");
        }
        return { ok: true, data: { sent: touches.length }, error: null };
      },
      close() {
        const was = state.open !== null;
        state.open = null;
        if (state.wake) state.wake();
        return { ok: true, data: { closed: was }, error: null };
      },
    };
  }

  function connect(name) {
    // `?demo=rules`: the approval rules were changed outside the app.
    if (name === "rules") {
      waiting.rules_changed_outside = true;
      rules.source = "changed_outside";
    }
    const snap = (scenarios[name] || scenarios.busy)();
    const forest = trees(name);
    let reads = 0;
    const find = (env) => snap.stations.find((view) => view.list.name === env);
    const screen = pretendScreen();
    const desk = pretendDesk();
    return async (command, args) => {
      // The workspace's own display (design 0024): only one that has it.
      if (command === "env_frame") {
        const view = find(args.env);
        if (view && view.status && view.status.display && view.list.state === "ready") return desk.frame(args.known);
        return { ok: false, data: null, error: { method: "env.frame", code: "SYSEMBLE_INVALID_ARGUMENT", message: `workspace \`${args.env}\` has no display: it was started without \`display\``, retryable: false, next: null } };
      }
      // The target's screen: the slow way (design 0022) and the fast one
      // (design 0023). `?demo=…&fast=off`: the fast path does not open.
      if (command === "target_frame") return screen.frame(args.known);
      if (command === "target_input") return screen.input(args.input || {});
      if (command === "display_open") {
        if (new URLSearchParams(location.search).get("fast") === "off") {
          return { ok: false, data: null, error: { method: "target.display", code: "SYSEMBLE_GUEST_UNREACHABLE", message: "the display did not answer", retryable: true, next: null } };
        }
        return screen.open();
      }
      if (command === "display_poll") return screen.poll(args.id, args.known, args.waitMs);
      if (command === "display_touch") return screen.touch(args.id, args.touches);
      if (command === "display_close") return screen.close();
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
          screen.close();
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
        return { ok: true, data: { targets: [{ name: "main", state: "running", memory_mb: 1024, networks: [], made_by: "agent", display: true, pointer: true }] }, error: null };
      }
      if (command === "read_method" && args.method === "target.status") {
        return { ok: true, data: { backend: "emulated" }, error: null };
      }
      if (command === "read_method" && args.method === "job.logs") {
        const lines = Array.from({ length: 30 }, (_, n) => `[${String(n).padStart(2, "0")}] compiling unit ${n} of 30`);
        return { ok: true, data: { job: args.job, stdout: lines.join("\n") + "\n", stderr: "" }, error: null };
      }
      if (command === "read_method" && args.method === "history.verify") {
        return { ok: true, data: { ok: true, files: 1, lines: 1284, first_break: null }, error: null };
      }
      if (command === "read_method" && args.method === "evidence.list") {
        const p = args.params;
        const rows = DEMO_EVIDENCE.filter(
          (row) =>
            (!p.verdict || row.verdict === p.verdict) &&
            (!p.workspace || row.workspace === p.workspace) &&
            (!p.job || row.job === p.job) &&
            (!p.check || row.check === p.check) &&
            (!p.image || row.image === p.image),
        ).map(({ check, image, label, ...row }) => row);
        return { ok: true, data: { evidence: rows }, error: null };
      }
      if (command === "read_method" && args.method === "evidence.get") {
        const row = DEMO_EVIDENCE.find((one) => one.id === args.params.id) || DEMO_EVIDENCE[0];
        const manifest = {
          id: row.id, created_at: row.created_at, job: row.job, workspace: row.workspace,
          inputs: { files: [{ role: "image", path: "out/disk.img", sha256: row.image, size: 1024 }], check_sha256: row.check, check_file: row.check_file || undefined, target_sha256: "2".repeat(64), base_image: "sysemble-vm:0.5.0", base_image_sha256: "3".repeat(64), runtime_version: "0.0.1", emulator: { version: "9", machine: "virt", accel: "hvf", arch: "aarch64" } },
          environment: "simulated", protection: "sealed", origin: { workspace: row.workspace, checkpoint: "c5", stage: null },
          verdict: row.verdict, reason: row.reason, tally: { pass: row.verdict === "pass" ? 1 : 0, fail: row.verdict === "fail" ? 1 : 0, inconclusive: row.verdict === "inconclusive" ? 1 : 0 },
          runs: [{ run: 1, verdict: row.verdict, reason: row.reason, steps: [
            { index: 1, kind: "boot", params: {}, verdict: "pass", reason: null, detail: "reached login after 21 s" },
            { index: 2, kind: "assert", params: {}, verdict: row.verdict === "fail" ? "fail" : "pass", reason: null, detail: row.verdict === "fail" ? "the output is \"2.0\", expected \"1.0\"" : null },
          ] }],
          limitations: [], previous: null,
          ...(row.label || {}),
        };
        return { ok: true, data: { manifest, files: [{ path: "frames/3.png", size: 1, sha256: "0".repeat(64) }, { path: "serial/boot-1", size: 1, sha256: "0".repeat(64) }], digest: "0".repeat(64), dir: "/demo" }, error: null };
      }
      if (command === "read_method" && args.method === "job.status") {
        const result = DEMO_JOBS[args.params.job];
        if (!result) return { ok: false, data: null, error: { method: "job.status", code: "SYSEMBLE_NOT_FOUND", message: `job ${args.params.job} does not exist`, retryable: false, next: null } };
        return { ok: true, data: { job: args.params.job, kind: "verify.run", state: "succeeded", env: "dev", created_at: ago(60), started_at: ago(60), finished_at: ago(55), exit_code: null, result, error: null, logs: {} }, error: null };
      }
      if (command === "read_method" && args.method === "baseline.result") {
        return { ok: true, data: JSON.parse(JSON.stringify(DEMO_BASELINE)), error: null };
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
      if (command === "read_method" && args.method === "credential.list") {
        return { ok: true, data: { credentials: JSON.parse(JSON.stringify(credentials)) }, error: null };
      }
      // `?demo=owner-fails`: the device owner check does not pass.
      if (command === "credential_add") {
        if (name === "owner-fails") return { outcome: "not_sent", owner: "cancelled" };
        const { draft } = args;
        if (credentials.some((entry) => entry.name === draft.name)) {
          return { outcome: "refused", error: { method: "credential.add", code: "SYSEMBLE_INVALID_ARGUMENT", message: `a credential named \`${draft.name}\` exists already`, retryable: false, next: null } };
        }
        credentials.push({ name: draft.name, kind: draft.kind, hosts: [...draft.hosts].sort(), attached_to: [], added_at: new Date().toISOString() });
        return { outcome: "done", answer: { name: draft.name, kind: draft.kind, hosts: draft.hosts } };
      }
      if (command === "credential_rm") {
        const at = credentials.findIndex((entry) => entry.name === args.name);
        const removed = at >= 0 ? credentials.splice(at, 1)[0] : null;
        return { outcome: "done", answer: { name: args.name, detached_from: removed ? removed.attached_to : [] } };
      }
      if (command === "credential_detach") {
        const entry = credentials.find((one) => one.name === args.name);
        if (entry) entry.attached_to = entry.attached_to.filter((env) => env !== args.env);
        return { ok: true, data: { env: args.env, name: args.name, attached: false }, error: null };
      }
      if (command === "notices_get") return { ...notices };
      if (command === "notices_save") {
        notices.approvals = Boolean(args.approvals);
        notices.failures = Boolean(args.failures);
        return { ok: true, data: { ...notices }, error: null };
      }
      if (command === "gates_save") {
        const loosened = ["rm", "network", "credential"].some((gate) => rules.gates[gate] && !args.gates[gate]);
        if (loosened) return { outcome: "not_sent", owner: "unavailable" };
        rules.gates = { ...rules.gates, ...args.gates };
        rules.approval_timeout_s = args.approvalTimeoutS;
        rules.source = "ok";
        waiting.rules_changed_outside = false;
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
