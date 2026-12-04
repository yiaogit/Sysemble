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

  function connect(name) {
    const snap = (scenarios[name] || scenarios.busy)();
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
