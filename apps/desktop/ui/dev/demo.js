// Development fixture: sample snapshots for reviewing the window in a plain
// browser (`index.html?demo=<scenario>`). The app never loads this file; it is
// requested only when the Tauri bridge is missing and `?demo=` is present.
//
// The shapes follow `DashboardSnapshot` in src-tauri/src/host/dashboard.rs,
// filled only as far as the window reads them; names and ids are made up.
// Scenarios: claims, busy, calm, empty, setup, trouble, quit, many, flaky, down, rules,
// starting, peer, unconfirmed, network, suspended, installs, installs-quit,
// unfit. `&host=linux` shows any of them as on a Linux host.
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
        disk_bytes: 64 * 1024 ** 3,
        disk_used_bytes: Math.round(3.4 * 1024 ** 3),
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

  let seq = 1200;
  function record(minutes, actor, method, target, result, summary) {
    seq += 1;
    const digest = (seq * 2654435761 % 4294967296).toString(16).padStart(8, "0").repeat(8);
    return { seq, ts: ago(minutes), session: "s-demo01", actor, method, target, params_sha256: "", summary: summary || `${method.split(".")[1]}: ${target}`, result: result || "ok", duration_ms: 240, job: null, prev: "", hash: digest };
  }

  // What was recorded before the rows a scenario shows: enough for Records
  // to have more than one page.
  function past() {
    const rows = [];
    const commands = ["make -j2", "cargo test", "ls -la out", "git status --short", "qemu-img info out/disk.img"];
    for (let n = 0; n < 180; n += 1) {
      const env = ["dev", "test", "web"][n % 3];
      const kind = n % 9;
      const minutes = 9000 - n * 40;
      const row = kind === 0 ? record(minutes, "agent", "env.up", env) : kind === 5 ? record(minutes, "agent", "env.checkpoint", env, "ok", "checkpoint: before the change") : kind === 7 ? record(minutes, "agent", "verify.run", env, "ok", "run: checks/boot.yaml") : record(minutes, "agent", "env.exec", env, n % 31 === 4 ? "SYSEMBLE_TIMEOUT" : "ok", `exec: ${commands[n % commands.length]}`);
      rows.push({ ...row, seq: 900 + n });
    }
    return rows;
  }

  function base() {
    return {
      // `?host=linux`: the words of a Linux host.
      host_os: new URLSearchParams(location.search).get("host") || "macos",
      runtime: {
        ready: true,
        socket: "/Users/demo/Library/Application Support/Sysemble/run/api.sock",
        home: "/Users/demo/Library/Application Support/Sysemble",
        app_version: "0.1.0",
        background: false,
        started_ms: 3600000,
        components: [
          { kind: "helper", path: "/Applications/Sysemble.app/Contents/Helpers/sysemble-vm", found: true, source: "bundle", detail: "" },
          { kind: "base_image", path: "/Users/demo/Library/Application Support/Sysemble/images/0.5.0", found: true, source: "home", detail: "" },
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

  // Pretend installations and local images (design 0031). `full`: some of each
  // are there; otherwise none. Nothing is installed: a machine starts, stops
  // and becomes an image after a moment. A disc whose name has "missing" in it
  // is not there; `&stubborn=on`: no guest listens to the power button.
  function pretendInstalls(full, { tell, refusal, words }) {
    const GIB = 1024 ** 3;
    const sum = (digit) => digit.repeat(64);
    const screen = (open) => ({ known: true, as_of: ago(0), open, fullscreen: false, resizes: false, current_width: 1280, current_height: 800 });
    const install = (name, state, minutes, more) => ({
      name, state, created_at: ago(minutes), cpus: 2, memory_mb: 4096, disk_bytes: 20 * GIB,
      disc: { path: `/Users/demo/Downloads/${name}.iso`, file: `${name}.iso`, bytes: Math.round(0.6 * GIB), sha256: sum("d"), attached: true },
      disks: [], network: "none", boots: 1, started_at: ago(minutes), window: screen(false), ...more,
    });
    const image = (name, minutes, gib, file, digit) => ({
      name, reference: `local:${name}`, bytes: gib * GIB, sha256: sum(digit), created_at: ago(minutes), created_by: "user", iso: { file, sha256: sum("d") }, cpus: 2, memory_mb: 4096,
    });
    const installs = !full
      ? []
      : [
          install("alpine", "stopped", 190, {
            cpus: 1, memory_mb: 1024, disk_bytes: 8 * GIB, boots: 3, stopped_at: ago(12),
            disc: { path: "/Users/demo/Downloads/alpine-standard-3.22.1-aarch64.iso", file: "alpine-standard-3.22.1-aarch64.iso", bytes: Math.round(0.35 * GIB), sha256: sum("a"), attached: false },
            disks: [
              { id: "d1", kind: "blank", bytes: 8 * GIB, readonly: false },
              { id: "d3", kind: "removable", bytes: Math.round(0.25 * GIB), path: "/Users/demo/images/drivers and tools for the field laptop.img", readonly: false },
            ],
          }),
          install("deb", "running", 26, { disc: { path: "/Users/demo/Downloads/debian-13.1.0-arm64-DVD-1.iso", file: "debian-13.1.0-arm64-DVD-1.iso", bytes: Math.round(3.7 * GIB), sha256: sum("b"), attached: true } }),
          install("fedora", "finishing", 95, { disk_bytes: 32 * GIB, boots: 2, stopped_at: ago(1), progress: { done_bytes: 9 * GIB, total_bytes: 32 * GIB } }),
        ];
    const images = !full ? [] : [image("debian-12", 60 * 24 * 11, 20, "debian-12.11.0-arm64-DVD-1.iso", "1"), image("ubuntu", 60 * 30, 40, "ubuntu-24.04.3-live-server-arm64.iso", "2")];
    // One whose record cannot be read, and those whose disc is being read.
    const unreadable = !full ? [] : [{ name: "void", file: "/Users/demo/.sysemble/installs/void/install.json", why: words("EOF while parsing a value at line 1 column 0", "EOF while parsing a value at line 1 column 0") }];
    const beginning = [];
    // Reads `total` bytes for `progress` in about `ms`.
    async function reading(progress, ms) {
      for (let step = 1; step <= 10; step += 1) {
        await wait(ms / 10);
        progress.done_bytes = Math.round((progress.total_bytes * step) / 10);
      }
    }
    let made = 4;
    const wait = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
    const find = (name) => installs.find((one) => one.name === name);
    const drop = (from, one) => from.splice(from.indexOf(one), 1);
    const ok = (data) => ({ ok: true, data: JSON.parse(JSON.stringify(data)), error: null });
    // The disk is read through; then the installation is an image.
    function finishing(one) {
      one.state = "finishing";
      one.progress = one.progress || { done_bytes: 0, total_bytes: one.disk_bytes };
      return new Promise((resolve) => {
        const timer = setInterval(() => {
          one.progress.done_bytes = Math.min(one.progress.total_bytes, one.progress.done_bytes + one.progress.total_bytes / 24);
          if (one.progress.done_bytes < one.progress.total_bytes) return;
          clearInterval(timer);
          drop(installs, one);
          const done = image(one.name, 0, one.disk_bytes / GIB, one.disc.file, "3");
          images.push(done);
          resolve(done);
        }, 700);
      });
    }
    let begun = false;
    return {
      installs,
      async call(command, args) {
        if (command === "install_list") {
          for (const one of installs) one.window.as_of = ago(0);
          if (!begun) for (const one of installs.filter((each) => each.state === "finishing")) finishing(one);
          begun = true;
          return ok({ installs, beginning, unreadable });
        }
        if (command === "image_list") return ok({ images });
        const method = command.replace("_", ".");
        const { name } = args;
        const invalid = (zh, en, nextZh, nextEn) => refusal(method, "SYSEMBLE_INVALID_ARGUMENT", words(zh, en), words(nextZh, nextEn));
        if (command === "image_rm" || command === "image_grow") {
          const one = images.find((each) => each.name === name);
          if (command === "image_grow") {
            one.progress = { done_bytes: 0, total_bytes: one.bytes + args.diskGb * GIB };
            await reading(one.progress, 6000);
            delete one.progress;
          } else await wait(400);
          if (command === "image_rm") {
            drop(images, one);
            tell(`image:${name}`, method, words(`删除本机镜像 ${name}`, `delete local image ${name}`));
            return ok({ name, removed: true });
          }
          Object.assign(one, { bytes: args.diskGb * GIB, sha256: sum("4") });
          tell(`image:${name}`, method, words(`本机镜像 ${name} 扩容到 ${args.diskGb} GB，sha256 ${sum("4")}`, `grow local image ${name} to ${args.diskGb} GB, sha256 ${sum("4")}`));
          return ok(one);
        }
        const say = (zh, en) => tell(`install:${name}`, method, words(zh, en));
        if (command === "install_start") {
          if (/missing/.test(args.iso)) return invalid(`iso：\`${args.iso}\` 不在，或者到不了`, `iso: \`${args.iso}\` is not there or cannot be reached`);
          if (find(name) || images.some((one) => one.name === name)) return invalid(`名字 \`${name}\` 已经有一份本机镜像在用`, `the name \`${name}\` is already used by a local image`, "换一个名字", "use another name");
          const file = args.iso.split("/").pop();
          const bytes = Math.round(0.6 * GIB);
          const first = { name, phase: "reading_disc", since: ago(0), cpus: args.cpus || 2, memory_mb: args.memoryMb || 4096, disk_bytes: args.diskGb * GIB, disc: { path: args.iso, file, bytes }, progress: { done_bytes: 0, total_bytes: bytes } };
          beginning.push(first);
          await reading(first.progress, 6000);
          first.phase = "starting";
          await wait(1500);
          drop(beginning, first);
          const one = install(name, "running", 0, { cpus: args.cpus || 2, memory_mb: args.memoryMb || 4096, disk_bytes: args.diskGb * GIB, disc: { path: args.iso, file, bytes: Math.round(0.6 * GIB), sha256: sum("e"), attached: true } });
          installs.push(one);
          say(`开始安装 ${name}：安装盘 ${file}，盘 ${args.diskGb} GB`, `start installing ${name}: disc ${file}, disk ${args.diskGb} GB`);
          return ok(one);
        }
        const lost = unreadable.find((each) => each.name === name);
        if (lost && command === "install_abandon") {
          await wait(500);
          drop(unreadable, lost);
          say(`放弃安装 ${name}，全部删掉`, `give up installation ${name} and delete it`);
          return ok({ name, removed: true });
        }
        const one = find(name);
        if (!one) return refusal(method, "SYSEMBLE_NOT_FOUND", words(`没有叫 \`${name}\` 的安装`, `there is no installation \`${name}\``), null);
        const off = () => Object.assign(one, { state: "stopped", stopped_at: ago(0), window: screen(false) });
        const stubborn = () => refusal(method, "SYSEMBLE_BUSY", words("按了电源键，安装机 20 秒内没有关机；它还在运行", "the power button was pressed and the installation machine did not shut down within 20 seconds; it is still running"), words("在窗口里把系统关掉，或者明确要求断电（没落盘的数据会丢）", "shut the system down in its window, or ask for a power cut (what was not yet written to disk is lost)"));
        const listens = new URLSearchParams(location.search).get("stubborn") !== "on";
        if (command === "install_window") {
          await wait(600);
          one.window.open = args.action === "open";
          one.window.fullscreen = one.window.open && (typeof args.fullscreen === "boolean" ? args.fullscreen : one.window.fullscreen);
          if (args.action === "close") say(`收起安装 ${name} 的窗口`, `close the window of installation ${name}`);
          else if (args.fullscreen) say(`打开安装 ${name} 的窗口并全屏`, `open the window of installation ${name}, full screen`);
          else say(`打开安装 ${name} 的窗口`, `open the window of installation ${name}`);
          return ok({ open: one.window.open, fullscreen: one.window.fullscreen, resizes: false, width: 1280, height: 800 });
        }
        if (command === "install_stop") {
          await wait(args.force ? 400 : 2500);
          if (!args.force && !listens) return stubborn();
          off();
          if (args.force) say(`给安装机 ${name} 断电`, `cut the power of installation machine ${name}`);
          else say(`请安装机 ${name} 关机`, `ask installation machine ${name} to shut down`);
          return ok(one);
        }
        if (command === "install_resume") {
          await wait(900);
          Object.assign(one, { state: "running", boots: one.boots + 1, started_at: ago(0), stopped_at: undefined, disc: { ...one.disc, attached: args.disc } });
          if (args.disc) say(`再起安装机 ${name}，挂着安装盘`, `start installation machine ${name} again, with the disc`);
          else say(`再起安装机 ${name}，不带安装盘`, `start installation machine ${name} again, without the disc`);
          return ok(one);
        }
        if (command === "install_attach") {
          await wait(500);
          const id = `d${(made += 1)}`;
          if (args.image) {
            if (/missing/.test(args.image)) return invalid(`image：\`${args.image}\` 不在，或者到不了`, `image: \`${args.image}\` is not there or cannot be reached`);
            one.disks.push({ id, kind: "removable", bytes: Math.round(0.5 * GIB), path: args.image, readonly: args.readonly });
            const file = args.image.split("/").pop();
            if (args.readonly) say(`给安装机 ${name} 挂上 U 盘镜像 ${file}（只读）`, `attach USB stick image ${file} to installation machine ${name} (read-only)`);
            else say(`给安装机 ${name} 挂上 U 盘镜像 ${file}（可写）`, `attach USB stick image ${file} to installation machine ${name} (writable)`);
          } else {
            one.disks.push({ id, kind: "blank", bytes: args.sizeGb * GIB, readonly: false });
            say(`给安装机 ${name} 加一块 ${args.sizeGb} GB 的空盘`, `add an empty disk of ${args.sizeGb} GB to installation machine ${name}`);
          }
          return ok(one);
        }
        if (command === "install_detach") {
          await wait(300);
          one.disks = one.disks.filter((disk) => disk.id !== args.disk);
          say(`从安装机 ${name} 去掉盘 ${args.disk}`, `take disk ${args.disk} away from installation machine ${name}`);
          return ok(one);
        }
        if (command === "install_grow") {
          await wait(300);
          one.disk_bytes = args.diskGb * GIB;
          say(`安装机 ${name} 的主盘扩容到 ${args.diskGb} GB`, `grow the main disk of installation machine ${name} to ${args.diskGb} GB`);
          return ok(one);
        }
        if (command === "install_abandon") {
          await wait(500);
          drop(installs, one);
          say(`放弃安装 ${name}，全部删掉`, `give up installation ${name} and delete it`);
          return ok({ name, removed: true });
        }
        // install_finish
        await wait(1500);
        if (one.state === "running" && !listens) return stubborn();
        off();
        const done = await finishing(one);
        say(`完成安装 ${name}，存成本机镜像，sha256 ${done.sha256}`, `finish installation ${name} as a local image, sha256 ${done.sha256}`);
        return ok(done);
      },
    };
  }

  const scenarios = {
    busy() {
      const snap = base();
      snap.stations = [station("dev", "ready", "user"), station("test", "stopped", "agent")];
      // Taken over 40 minutes ago; the state before it is kept in c11.
      snap.stations[0].status.handover = { before: "c11", after: null, taken_at: ago(40), returned_at: null, discarded: false, next: null };
      // `dev` has a display of its own (design 0024).
      snap.stations[0].status.display = {
        width: 1280, height: 800, window_open: false, fullscreen: false, resizes: false,
        current_width: 1280, current_height: 800, window_known: true, window_as_of: new Date().toISOString(),
      };
      snap.jobs = [
        { job: "jb3k9x2m4q1", kind: "env.exec --detach", state: "failed", env: "dev", created_at: ago(45) },
        { job: "jb3k9x2m4q0", kind: "env.exec --detach", state: "succeeded", env: "dev", created_at: ago(70) },
      ];
      snap.history = [
        record(1500, "agent", "env.run", "test", "ok", "run: tools/smoke.sh"),
        record(1445, "agent", "env.down", "test"),
        record(300, "agent", "env.up", "dev"),
        record(95, "agent", "env.restore", "dev", "ok", "restore: c8 -> c8"),
        record(70, "agent", "env.run", "dev", "ok", "run: tools/prepare.sh"),
        record(62, "agent", "verify.run", "dev", "ok", "run: checks/boot.yaml"),
        record(48, "agent", "env.exec", "dev", "ok", "exec: make check"),
        { ...record(45, "agent", "env.run", "dev", "SYSEMBLE_JOB_FAILED", "run: tools/build.sh"), job: "jb3k9x2m4q1" },
        record(40, "user", "env.takeover", "dev", "ok", "takeover: dev -> c11"),
        record(38, "agent", "env.exec", "dev", "SYSEMBLE_USER_IN_CONTROL", "exec: make install"),
      ];
      return snap;
    },
    // `dev` in the user's hands with a peer target: both have a window.
    peer() {
      const snap = scenarios.busy();
      snap.history.push(
        { ...record(9, "user", "env.window", "dev"), session: "app", summary: "window: open" },
        { ...record(8, "user", "env.window", "dev"), session: "ui:window", summary: "typed 312 characters", duration_ms: 0 },
        { ...record(7, "user", "env.window", "dev"), session: "ui:window", summary: "window closed (close button)", duration_ms: 0 },
        { ...record(5, "user", "target.window", "dev", "SYSEMBLE_BUSY"), session: "app", summary: "window: main open fullscreen on" },
        { ...record(4, "system", "target.window", "dev"), session: "system", summary: "main: window closed (checkpoint)", duration_ms: 0 },
      );
      return snap;
    },
    // Ways in and out (design 0029): `dev` has sound and two forwards; its
    // targets are a peer that may reach out (`main`), one without a network
    // card (`sealed`) and an emulated one (`box`).
    network() {
      const snap = scenarios.peer();
      snap.stations[0].status.sound = true;
      snap.history.push(
        { ...record(58, "agent", "env.forward", "dev", "SYSEMBLE_APPROVAL_REQUIRED"), summary: "forward: add 127.0.0.1:18000 -> 8000" },
        { ...record(55, "agent", "env.forward", "dev"), summary: "forward: add 127.0.0.1:18000 -> 8000 (approved)" },
        { ...record(6, "user", "env.forward", "dev"), session: "app", summary: "forward: add 127.0.0.1:49213 -> 5432" },
        { ...record(3, "system", "target.forward", "dev"), session: "system", summary: "forward: closed main 127.0.0.1:18081 -> 443 (the machine is stopped)" },
      );
      return snap;
    },
    // Machines kept with their memory (design 0028): `dev` can be suspended,
    // its peer target `main` before it; `ops` is suspended with a peer target
    // (`router`) and an emulated one (`box`); `old` cannot go on here any more.
    // `&locked=on`: the screen of the Mac is locked. `&fail=dev`: no room for
    // the memory of that machine. `&cannot=on`: the system cannot do it.
    suspended() {
      const snap = scenarios.peer();
      const [dev, test] = snap.stations;
      const kept = (name, minutes, bytes, memory_mb, more) => {
        const view = station(name, "stopped", "user");
        view.list.suspended = true;
        Object.assign(view.status, {
          memory_mb,
          display: { ...dev.status.display },
          suspend: { suspended: true, since: ago(minutes), bytes, supported: true, resumable: true, ...more },
        });
        return view;
      };
      snap.stations = [
        dev,
        kept("old", 60 * 24 * 9, Math.round(2.1 * 1024 ** 3), 4096, { resumable: false }),
        kept("ops", 130, Math.round(1.2 * 1024 ** 3), 4096),
        test,
      ];
      const app = (row, session) => ({ ...row, session: session || "app" });
      snap.history.push(
        app(record(131, "user", "target.suspend", "ops", "ok", "suspend: router 挂起（连同内存）")),
        app(record(130, "user", "env.suspend", "ops", "ok", "suspend: suspend with its memory")),
        app(record(24, "user", "env.suspend", "dev", "ok", "suspend: 挂起（连同内存）")),
        app(record(22, "user", "env.suspend", "dev", "SYSEMBLE_BUSY", "suspend: resume")),
        app(record(21, "user", "env.suspend", "dev", "ok", "suspend: 继续运行")),
        app(record(3, "system", "target.suspend", "dev", "ok", "main: 挂起的内存丢弃了（停机）"), "system"),
      );
      return snap;
    },
    // A person installs systems from discs (design 0031): one machine runs,
    // one is stopped with disks added, one is being made into a local image;
    // two images are there. `test` is stopped: its disk can be grown.
    installs() {
      const snap = scenarios.calm();
      const own = (minutes, method, target, summary, result) => ({ ...record(minutes, "user", method, target, result || "ok", summary), session: "app" });
      snap.history.push(
        own(190, "install.start", "install:alpine", "开始安装 alpine：安装盘 alpine-standard-3.22.1-aarch64.iso，盘 8 GB"),
        own(120, "image.grow", "image:ubuntu", `grow local image ubuntu to 40 GB, sha256 ${"2".repeat(64)}`),
        own(26, "install.start", "install:deb", "start installing deb: disc debian-13.1.0-arm64-DVD-1.iso, disk 20 GB"),
        { ...own(25, "install.window", "install:deb", "typed 48 characters"), session: "ui:window" },
        own(14, "install.stop", "install:alpine", "ask installation machine alpine to shut down", "SYSEMBLE_BUSY"),
        own(12, "install.stop", "install:alpine", "cut the power of installation machine alpine"),
        own(9, "env.grow", "test", "工位主盘扩容到 64 GB"),
      );
      return snap;
    },
    // Quitting with these: a workspace, a machine whose power would be cut
    // and an image that is not done.
    "installs-quit"() {
      const snap = scenarios.installs();
      snap.quit = { state: "confirming", plan: { needs_confirmation: true, running_envs: ["dev"], running_jobs: [], running_installs: ["deb"], finishing_installs: ["fedora"], message: "" } };
      return snap;
    },
    // The same, but no helper answers: the windows' state is not confirmed.
    unconfirmed() {
      const snap = scenarios.peer();
      Object.assign(snap.stations[0].status.display, { window_open: true, window_known: false, window_as_of: ago(2) });
      return snap;
    },
    calm() {
      const snap = base();
      snap.stations = [station("dev", "ready", "agent"), station("test", "stopped", "agent")];
      snap.jobs = [
        { job: "jb3k9x2m4q2", kind: "env.exec --detach", state: "running", env: "dev", created_at: ago(6) },
        { job: "jb3k9x2m4q0", kind: "env.exec --detach", state: "succeeded", env: "dev", created_at: ago(70) },
      ];
      // Taken over once and handed back with what was changed.
      snap.stations[0].status.handover = { before: "c11", after: "c12", taken_at: ago(40), returned_at: ago(15), discarded: false, next: null };
      snap.history = [
        record(300, "agent", "env.up", "dev"),
        record(62, "agent", "verify.run", "dev", "ok", "run: checks/boot.yaml"),
        record(40, "user", "env.takeover", "dev", "ok", "takeover: dev -> c11"),
        record(15, "user", "env.handback", "dev", "ok", "handback: dev -> c12"),
        record(6, "agent", "env.run", "dev", "ok", "run: tools/build.sh"),
      ];
      return snap;
    },
    // The agent has claimed nine things about `dev` and withdrawn one (evidence chain).
    claims() {
      const snap = scenarios.calm();
      snap.jobs = snap.jobs.filter((job) => job.state !== "running");
      snap.stations[0].status.display = scenarios.busy().stations[0].status.display;
      snap.stations[0].status.claims = { caused: 2, already_true: 1, refuted: 1, regressed: 1, no_evidence: 2, unconfirmed_check: 1 };
      snap.stations[0].status.channels.network = "on";
      snap.history.push(record(5, "agent", "claim.add", "dev"), record(4, "user", "check.confirm", "dev", "ok", "confirm: checks/ssh.yaml"));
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
      snap.jobs = [{ job: "jstart00001", kind: "env.up", state: "failed", env: "dev", created_at: ago(5) }];
      return snap;
    },
    unfit() {
      const snap = base();
      const host = { kind: "host", path: "", found: false, source: "helper probe", detail: "cannot open /dev/kvm: No such file or directory (os error 2); virtualization may be off in the firmware, or the kvm module not loaded." };
      snap.runtime.components.unshift(host);
      snap.runtime.missing = [host];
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

  // Scenarios with nothing done yet: no checkpoints, evidence or requests.
  const BARE = new Set(["empty", "setup", "starting"]);

  // The answers of `env.tree`, one per tree of checkpoints.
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
    if (BARE.has(name)) return { trees: [], left_out: 0, errors: [] };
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
      treeNode("dev:c10", "dev:c9", 62, auto([{ id: "e8", verdict: "pass" }, { id: "e9", verdict: "fail" }])),
      ...(name === "calm" || name === "claims" || name === "many" || name === "quit" || name === "flaky"
        ? [
            treeNode("dev:c11", "dev:c10", 40, { kind: "handover", label: "before takeover" }),
            treeNode("dev:c12", "dev:c11", 15, { kind: "handover", label: "at handback", current_of: name === "claims" ? [] : ["dev"] }),
            // The checkpoint a probe was run on: `env.tree` does not say that
            // e35 had a defect put in on purpose.
            ...(name === "claims" ? [treeNode("dev:c13", "dev:c12", 4, { ...auto([{ id: "e34", verdict: "pass" }, { id: "e35", verdict: "fail" }]), current_of: ["dev"] })] : []),
          ]
        : [treeNode("dev:c11", "dev:c10", 40, { kind: "handover", label: "before takeover", current_of: ["dev"] })]),
      treeNode("exp:c1", "dev:c3", 380, { label: "try the 6.12 config" }),
      treeNode("exp:c2", "exp:c1", 350, { ...auto([{ id: "e2", verdict: "fail" }]), current_of: ["exp"] }),
    ];
    const first = {
      env: "dev",
      nodes: dev.slice().sort((a, b) => a.created_at.localeCompare(b.created_at)),
      workspaces: [
        { name: "dev", state: "ready", origin: null, position: "dev:c11" },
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
    // `test`, stopped: one milestone, one verdict that said nothing.
    all.push({
      env: "test",
      nodes: [
        treeNode("test:c1", null, 1490, milestone("smoke-ready")),
        treeNode("test:c2", "test:c1", 1470, { ...auto([{ id: "e13", verdict: "inconclusive" }]), current_of: ["test"] }),
      ],
      workspaces: [{ name: "test", state: "stopped", origin: null, position: "test:c2" }],
    });
    // M4: confirmation marks on two nodes (design 0020 §4).
    const nodes = all.flatMap((tree) => tree.nodes || []);
    if (nodes.length > 2) {
      nodes.find((node) => node.id === "dev:c3").review = { review: "r1", state: "confirmed", note: "the installer path looks right", decided_at: ago(50) };
      nodes.find((node) => node.id === "probe:c1").review = { review: "r2", state: "waiting", note: null, decided_at: null };
    }
    return { trees: all, left_out: 0, errors: [] };
  }

  // The runtime answers in the interface's language.
  const said = (zh, en) => (window.I18N.lang() === "zh" ? zh : en);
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
      { rule: "fewer-asserts", hit: true, hits: [{ detail: said("断言 1 步，比较的节点用同一份检验时是 3 步（e9 对 e5）", "1 assertion; the checkpoint compared with had 3 with the same check (e9 against e5)"), about: { text: "checks/install.yaml", from: "check_file" } }], not_compared: [] },
      { rule: "check-changed", hit: true, hits: [{ detail: said("检验定义的摘要不同（e9 对 e5）", "the check definition differs (e9 against e5)"), about: { text: "checks/install.yaml", from: "check_file" } }], not_compared: [] },
      { rule: "dirty-repo", hit: true, hits: [{ detail: said("打这个节点时仓库有未提交的改动", "the repository had uncommitted changes when this checkpoint was made"), about: null }], not_compared: [] },
    ],
    statement: "命中了 3 条规则：fewer-asserts、check-changed、dirty-repo",
  };

  // What `env.diff` finds after a person worked in the machine.
  const CHANGES = {
    files: {
      added: [{ path: "/etc/apt/sources.list.d/backports.list", kind: "file" }, { path: "/home/dev/notes.txt", kind: "file" }, { path: "/opt/tools", kind: "dir" }],
      removed: [{ path: "/etc/motd", kind: "file" }],
      modified: [
        { path: "/etc/ssh/sshd_config", kind: "file", content_changed: true, diff: { lines: [{ op: "-", text: "#PermitRootLogin prohibit-password" }, { op: "+", text: "PermitRootLogin no" }], omitted_lines: 0, truncated: false } },
        { path: "/usr/local/bin/build", kind: "file", content_changed: false },
      ],
    },
    packages: { status: "ok", detail: "", installed: [{ name: "ripgrep", version: "13.0.0-4", arch: "arm64" }], removed: [], changed: [{ name: "curl", from: "7.88.1-10", to: "8.5.0-2" }] },
    services: { status: "ok", detail: "", enabled: [{ manager: "systemd", scope: "system", unit: "nginx.service" }], disabled: [] },
    accounts: { status: "ok", detail: "", users_added: [], users_removed: [], users_modified: [], groups_added: [], groups_removed: [], groups_modified: [] },
    skipped: [],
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
  const plain = (id, minutes, workspace, verdict, check_file, checkpoint, reason) => ({
    id, created_at: ago(minutes), workspace, verdict, reason: reason || null, job: `jcheck${id.slice(1).padStart(4, "0")}`, check_file, problem: null, check: "5".repeat(64), image: IMG, checkpoint,
  });
  const DEMO_EVIDENCE = [
    plain("e0", 2990, "probe", "pass", "checks/probe.yaml", "c1"),
    plain("e13", 1469, "test", "inconclusive", "checks/smoke.yaml", "c2", "target_exited"),
    plain("e1", 399, "dev", "fail", "checks/boot.yaml", "c5"),
    plain("e2", 349, "exp", "fail", "checks/boot.yaml", "c2"),
    plain("e3", 299, "dev", "inconclusive", "checks/boot.yaml", "c7", "no_access"),
    plain("e4", 290, "dev", "pass", "checks/boot.yaml", "c7"),
    { id: "e5", created_at: ago(239), workspace: "web", verdict: "pass", reason: null, job: "jverify0001", check_file: "checks/install.yaml", problem: null, check: CHK, image: IMG },
    { id: "e6", created_at: ago(238), workspace: "web", verdict: "pass", reason: null, job: "jverify0001", check_file: null, problem: null, check: "6".repeat(64), image: IMG, label: { baseline: { job: "jverify0001", name: "minimal", check: "login" } } },
    { id: "e7", created_at: ago(237), workspace: "web", verdict: "fail", reason: null, job: "jverify0001", check_file: null, problem: null, check: "7".repeat(64), image: IMG, label: { baseline: { job: "jverify0001", name: "minimal", check: "listeners" } } },
    { id: "e8", created_at: ago(61), workspace: "dev", checkpoint: "c10", verdict: "pass", reason: null, job: "jmatrix0002", check_file: "checks/boot.yaml", problem: null, check: CHK, image: IMG, label: { matrix: { job: "jmatrix0002", cell: 1, cells: 3, values: { "web.memory_mb": 512 } } } },
    { id: "e9", created_at: ago(60), workspace: "dev", checkpoint: "c10", verdict: "fail", reason: null, job: "jmatrix0002", check_file: "checks/boot.yaml", problem: null, check: CHK, image: IMG, label: { matrix: { job: "jmatrix0002", cell: 2, cells: 3, values: { "web.memory_mb": 256 } } } },
    { id: "e11", created_at: ago(20), workspace: "web", verdict: "pass", reason: null, job: "jbisect0003", check_file: "checks/boot.yaml", problem: null, check: CHK, image: "9".repeat(64), label: { bisect: { job: "jbisect0003", commit: "a1b2c3d4e5f6a7b8", commit_source: "workspace" } } },
    { id: "e12", created_at: ago(11), workspace: "web", verdict: "fail", reason: null, job: "jbisect0003", check_file: "checks/boot.yaml", problem: null, check: CHK, image: "8".repeat(64), label: { bisect: { job: "jbisect0003", commit: "f6e5d4c3b2a1f0e9", commit_source: "workspace" } } },
  ];
  // `?demo=claims`: what the agent claimed about `dev`, as `claim.list` gives
  // it, and the evidence of the verdicts before the work and after it.
  const SHA = (digit) => digit.repeat(64);
  const claimed = (id, text, check, effect, base, head, extra) => ({
    id, text, check: `checks/${check}.yaml`, check_sha256: SHA(String(id.length + check.length).slice(-1)), base: "c8", by: "agent", at: ago(12), effect,
    baseline: base, head, check_confirmed: effect !== "unconfirmed_check", sensitive: null, withdrawn: false, ...(extra || {}),
  });
  const side = (evidence, result) => ({ evidence, result });
  const DEMO_CLAIMS = [
    claimed("k1", "SSH refuses password logins", "ssh", "caused", side("e20", "fail"), side("e21", "pass"), { sensitive: true }),
    claimed("k2", "The firewall drops every incoming connection except port 22", "firewall", "caused", side("e22", "fail"), side("e23", "pass")),
    claimed("k3", "Core dumps are off", "coredump", "already_true", side("e24", "pass"), side("e25", "pass"), { sensitive: true }),
    claimed("k4", "Every use of sudo is recorded by the audit service", "audit", "refuted", side("e26", "fail"), side("e27", "fail")),
    claimed("k5", "No file under /etc can be written by everyone", "etc-writable", "unconfirmed_check", side("e28", "fail"), side("e29", "pass"), { sensitive: false }),
    claimed("k6", "Security updates install themselves", "updates", "no_evidence", null, null),
    claimed("k7", "The machine still boots to its login prompt", "boot", "regressed", side("e30", "pass"), side("e31", "fail")),
    claimed("k8", "Telnet is not installed", "telnet", "no_evidence", null, null, { base: null, withdrawn: true, withdrawn_at: ago(8), withdrawn_by: "agent" }),
    claimed("k9", "The time is set from the network", "time", "no_evidence", null, side("e38", "pass"), { base: null }),
  ];
  // Which verdicts belong together, as the runtime names it with `pair`: the
  // two halves of the claims' comparisons; a comparison nobody claimed
  // anything about, which failed on both; and two probes, one that found the
  // defect and one that did not.
  const DEMO_PAIRS = new Map();
  const paired = (id, roles, first, second, extra) => {
    DEMO_PAIRS.set(first, { id, role: roles[0], other: second, ...extra });
    DEMO_PAIRS.set(second, { id, role: roles[1], other: first, ...extra });
  };
  [["e20", "e21", "caused"], ["e22", "e23", "caused"], ["e24", "e25", "already_true"], ["e26", "e27", "refuted"], ["e28", "e29", "caused"], ["e30", "e31", "regressed"], ["e32", "e33", "refuted"]].forEach(([first, second, effect], index) =>
    paired(`x${index + 1}`, ["base", "head"], first, second, { effect }),
  );
  paired("x8", ["control", "defect"], "e34", "e35", { sensitive: true });
  paired("x9", ["control", "defect"], "e36", "e37", { sensitive: false });
  // The steps of some verdicts: what the checker machine saw from outside
  // (design 0035), and software inventories (design 0036). e20 and e21 have
  // both an inventory, of e22 and e23 only the later one.
  const step = (index, kind, verdict, detail, extra) => ({ index, kind, params: {}, verdict, reason: null, detail: detail || null, started_at: ago(12), finished_at: ago(12), source: null, frames: [], serial_range: null, exit_code: null, ...(extra || {}) });
  const booted = step(1, "boot", "pass", "reached login after 21 s");
  const look = (index, verdict, probe, detail, reason) => step(index, "assert", verdict, detail || "from the checker", { reason: reason || null, params: { probe: probe.tcp ? { tcp: probe.tcp, expect: probe.seen === "open" ? "open" : "closed", ...(probe.tcp === 80 ? { or_silent: true } : {}) } : { ssh_password: "refused" } }, probe: { from: "checker", elapsed_ms: 3, ...probe } });
  const STATEMENT = "This is what the package manager of the running sealed copy reported. Files copied in by hand, the contents of containers and the packages of language package managers (pip, npm, cargo and the like) are not in it.";
  const AUDIT_STATEMENT = "This is what was on the disk as it was handed in, not what a running system does: kernel parameters, listening ports and files made at boot are not in it. What a finding says can happen follows from the disk alone; whether something else in the running system prevents it, a security module for one, is not known. Finding nothing means nothing was found by the listed rules; it does not mean that the system is secure or meets a standard, and a reference only says that a rule has to do with it. A file system made to attack the machine that reads it could forge the result.";
  const inventory = (index, components, via, sha256) => step(index, "sbom", "pass", `${components} packages`, { sbom: { file: "sbom.cdx.json", sha256, components, os: "Debian GNU/Linux 12 (bookworm)", sources: [{ name: "dpkg", packages: components, left_out: 4, query: "dpkg-query -W", output_sha256: SHA("f") }], via, statement: STATEMENT } });
  const DEMO_STEPS = {
    e20: [booted, step(2, "assert", "fail", "exit code 1, expected 0"), inventory(3, 412, "guest", SHA("1"))],
    e21: [booted, step(2, "assert", "pass"), inventory(3, 449, "guest", SHA("2"))],
    e23: [booted, step(2, "assert", "pass"), inventory(3, 449, "guest", SHA("2"))],
    e39: [
      booted,
      look(2, "pass", { seen: "open", tcp: 443, by: "syn_ack" }),
      step(8, "assert", "fail", "from outside", { params: { probe: { tcp_only: [22, 443] } }, probe: { from: "runtime", seen: "every_port", elapsed_ms: 13920, ports: { open: [22, 443, 8080], open_count: 3, closed: 65532, no_answer: 0 } } }),
      look(3, "pass", { seen: "closed", tcp: 23, by: "reset" }),
      step(10, "audit", "fail", "5 rules do not hold", {
        params: { audit: { system: "checks/examples/new-system/system.yaml" } },
        audit: {
          file: "audit.json", sha256: SHA("4"), declared: "Fieldbox 0.3", root: 1, openscap: null, statement: AUDIT_STATEMENT,
          counts: { pass: 16, fail: 5, not_applicable: 4, not_answered: 2, unexamined: 0 },
          open: [
            { id: "one-root-account", severity: "high", outcome: "fail", exam: "noticed", count: 1, accepted: 0, first: ["svc"] },
            { id: "no-empty-password", severity: "critical", outcome: "fail", exam: "noticed", count: 1, accepted: 0, first: ["root"] },
            { id: "no-file-anyone-can-change", severity: "high", outcome: "fail", exam: "noticed", count: 14, accepted: 1, first: ["/etc/inittab", "/srv/www/index.html", "/usr/share/fieldbox/a/rather/long/path/that/has/to/be/broken/somewhere/settings.conf"] },
            { id: "programs-hardened", severity: "medium", outcome: "fail", exam: "noticed", count: 2, accepted: 2, first: [] },
            { id: "kernel-settings", severity: "medium", outcome: "not_answered", exam: "not_examined", count: 0, accepted: 0, first: [] },
            { id: "library-paths-safe", severity: "high", outcome: "not_answered", exam: "missed", planted: 64, noticed: 63, count: 0, accepted: 0, first: [] },
          ],
        },
      }),
      look(4, "pass", { seen: "closed", tcp: 111, by: "icmp_3_13" }),
      look(5, "pass", { seen: "no_answer", tcp: 80, elapsed_ms: 10004 }),
      look(6, "inconclusive", { seen: "no_answer", tcp: 8080, elapsed_ms: 10002 }, "from the checker: port 8080 gave no answer within 10 s, while the machine was there; that is neither open nor refused", "no_access"),
      look(7, "fail", { seen: "methods", offered: ["publickey", "password"], elapsed_ms: 140 }, "from the checker: the SSH service offers publickey, password; it takes something typed"),
      inventory(8, 433, "checker", SHA("3")),
      step(9, "sbom", "inconclusive", "there is an rpm database and no program that reads it", { reason: "no_inventory" }),
    ],
  };
  const software = (name, version) => ({ name, version, purl: `pkg:deb/debian/${name}@${version}?arch=arm64` });
  const SOFTWARE = {
    base: { evidence: "e20", file: "sbom.cdx.json", sha256: SHA("1"), components: 412, os: "Debian GNU/Linux 12 (bookworm)" },
    head: { evidence: "e21", file: "sbom.cdx.json", sha256: SHA("2"), components: 449, os: "Debian GNU/Linux 12 (bookworm)" },
    added: [software("fail2ban", "1.0.2-2"), ...Array.from({ length: 37 }, (_, n) => software(`python3-module${String(n + 1).padStart(2, "0")}`, "3.11.2-1"))],
    removed: [software("telnetd", "0.17+2.4-2")],
    changed: [{ name: "openssh-server", from: "1:9.2p1-2", to: "1:9.2p1-2+deb12u3", arch: "arm64" }, { name: "libssl3", from: "3.0.9-1", to: "3.0.15-1~deb12u1", arch: "arm64" }],
    same: 409,
    statement: STATEMENT,
  };
  // The check files, as `check.show` gives them. The one of k5 was accepted
  // once and edited since.
  const checkText = (path) => [
    "apiVersion: sysemble.dev/check/v1",
    "target: target.yaml",
    "steps:",
    "  - boot: {}",
    `  # ${path}`,
    ...(path.includes("etc-writable")
      ? ["  - assert:", "      exec: \"! find /etc -xdev -type f -perm -0002 -not -path '/etc/local/*' | grep -q .\"", "      timeout_s: 60"]
      : ["  - assert:", "      exec: \"sshd -T | grep -qx 'passwordauthentication no'\""]),
    "",
  ].join("\n");
  const ACCEPTED_BEFORE = checkText("checks/etc-writable.yaml").replace(" -not -path '/etc/local/*'", "").replace("      timeout_s: 60\n", "");
  const claimAnswer = () => {
    const count = (effect) => DEMO_CLAIMS.filter((claim) => claim.effect === effect).length;
    return {
      claims: JSON.parse(JSON.stringify(DEMO_CLAIMS)),
      counts: { caused: count("caused"), already_true: count("already_true"), refuted: count("refuted"), regressed: count("regressed"), no_evidence: count("no_evidence"), unconfirmed_check: count("unconfirmed_check") },
    };
  };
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
    gates: { rm: true, network: false, credential: true, waiver: true, release: true, forward: true },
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
    const bare = BARE.has(name);
    const forest = trees(name).trees;
    // The snapshot holds the newest 50 rows, as the runtime's does; the rest
    // is there for `history.query`.
    const recorded = bare ? [] : past();
    const allRows = () => [...recorded, ...snap.history].sort((a, b) => a.ts.localeCompare(b.ts) || a.seq - b.seq);
    const SPAN = { "1h": 60, "24h": 1440, "7d": 10080 };
    const between = (rows, field, p) => rows.filter((row) => (!p.since || row[field] >= ago(SPAN[p.since] || 0)) && (!p.until || row[field] <= p.until));
    if (bare) {
      waiting.approvals = [];
      waiting.reviews = [];
      credentials.length = 0;
    }
    if (name === "empty") rules.gates.network = true;
    // An imported checkpoint and what was replayed on it (design 0034), and
    // the switch for working offline.
    const imported = (id, from, extra) => ({
      id, workspace: "gateway", checkpoint: from, state_sha256: SHA("c"), base_image: "sysemble-vm:0.5.0", base_image_sha256: SHA("3"), base_image_present: true,
      evidence: ["e7", "e9"], withheld: [], exported_at: ago(60 * 50), disk_bytes: Math.round(5.3 * 1024 ** 3), ...(extra || {}),
    });
    const replayed = (outcome, evidence, job, extra) => ({
      format: "sysemble.dev/replay-record/v1", outcome, evidence, verdict: outcome === "differs" ? "fail" : "pass", reason: null,
      original: { evidence: "e7", verdict: "pass", reason: null, registered_hash: SHA("d"), manifest_sha256: SHA("b"), signature: { signed: true, signer: "lin@example.test", signers: "given" } },
      state: { id: "rs-0a1b2c3d4e5f", state_sha256: SHA("c"), tied_by: "input_digests" }, check_sha256: CHK, first_difference: null,
      environment_differences: [], job, at: ago(26), ...(extra || {}),
    });
    const DIFFERS = {
      original: { evidence: "e9", verdict: "pass", reason: null, registered_hash: SHA("d"), manifest_sha256: SHA("b"), signature: { signed: true, signer: "lin@example.test", signers: "bundle" } },
      state: { id: "rs-0a1b2c3d4e5f", state_sha256: SHA("c"), tied_by: "names" },
      first_difference: { run: 1, step: 3, kind: "assert exec", field: "exit_code", original: 0, replayed: 1, may_vary: "command" },
      environment_differences: ["macOS: 15.2 there, 26.1 here", "runtime: 0.0.1 there, 0.0.2 here"],
    };
    const states = bare
      ? { states: [], replays: [] }
      : {
          states: [imported("rs-0a1b2c3d4e5f", "c7"), imported("rs-99aa88bb77cc", "c12", { base_image: "sysemble-vm:0.4.0", base_image_present: false, evidence: [], withheld: [{ role: "key", path: "keys/target_ed25519", sha256: SHA("e"), reason: "secret" }] })],
          replays: [replayed("reproduced", "e50", "jreplay0001"), replayed("differs", "e51", "jreplay0002", DIFFERS)],
        };
    if (!bare) {
      DEMO_EVIDENCE.push(
        { ...plain("e50", 26, "replay:rs-0a1b2c3d4e5f", "pass", "checks/boot.yaml", null), job: "jreplay0001" },
        { ...plain("e51", 21, "replay:rs-0a1b2c3d4e5f", "fail", "checks/ssh.yaml", null), job: "jreplay0002" },
      );
    }
    // `&offline=env`, `&offline=on`: how it was found.
    const asked = new URLSearchParams(location.search).get("offline");
    let offline = asked === "env" ? { offline: true, because: "environment", detail: "SYSEMBLE_OFFLINE is set" } : { offline: asked === "on", because: asked === "on" ? "setting" : null, detail: null };
    const results = new Map(); // what a job left, by job
    // A job that takes a moment, then leaves `result`, or ends with `error`.
    function work(kind, env, result, error, done) {
      seq += 1;
      const job = `jwork${String(seq).padStart(6, "0")}`;
      snap.jobs.push({ job, kind, state: "running", env, created_at: ago(0) });
      setTimeout(() => {
        const item = snap.jobs.find((one) => one.job === job);
        if (item.state !== "running") return;
        item.state = error ? "failed" : "succeeded";
        results.set(job, { result: error ? null : typeof result === "function" ? result(job) : result, error: error || null });
        if (done) done(job);
      }, 2500);
      return { ok: true, data: { job }, error: null };
    }
    const exported = new Map(); // the folders written, by path: the evidence in them
    if (name === "claims") {
      DEMO_EVIDENCE.push(
        plain("e32", 14.5, "dev", "fail", "checks/apparmor.yaml", "c8"),
        plain("e33", 14, "dev", "fail", "checks/apparmor.yaml", "c12"),
        plain("e34", 3.5, "dev", "pass", "checks/ssh.yaml", "c13"),
        { ...plain("e35", 3, "dev", "fail", "checks/ssh.yaml", "c13"), job: "jcheck0034" },
        plain("e36", 2.5, "dev", "pass", "checks/etc-writable.yaml", "c12"),
        { ...plain("e37", 2, "dev", "pass", "checks/etc-writable.yaml", "c12"), job: "jcheck0036" },
        plain("e38", 13, "dev", "pass", "checks/time.yaml", "c12"),
        plain("e39", 13.5, "dev", "fail", "checks/outside.yaml", "c12"),
      );
      for (const row of DEMO_EVIDENCE) {
        const about = DEMO_CLAIMS.find((claim) => claim.check === row.check_file);
        if (about && /^e3[4-8]$/.test(row.id)) row.check = about.check_sha256;
      }
      waiting.approvals.push({ job: "jsign000001", gate: "evidence_sign", method: "evidence.sign", env: null, summary: `sign the exported bundle of evidence e21 (manifest SHA-256 ${SHA("b")}) with key SHA256:3q2n7mQ0b1x9kT5cWq0uZJ4yB8dE6fG1hJ2kL3mN4pQ`, requested_at: ago(2), expires_at: new Date(Date.now() + 23 * 3600000).toISOString(), state: "waiting", decided_at: null, note: null, auth: null });
      DEMO_CLAIMS.forEach((claim, index) => {
        if (claim.withdrawn || !claim.baseline) return;
        for (const [one, minutes] of [[claim.baseline, 11 - index], [claim.head, 10.5 - index]]) {
          if (one) DEMO_EVIDENCE.push({ ...plain(one.evidence, minutes, "dev", one.result, claim.check, one === claim.head ? "c12" : "c8"), check: claim.check_sha256 });
        }
      });
    }
    let reads = 0;
    const find = (env) => snap.stations.find((view) => view.list.name === env);
    const screen = pretendScreen();
    const desk = pretendDesk();
    // The native windows (MV contract): `dev`'s own lives in its status, the
    // peer target's here. Nothing opens; only the state changes.
    const peer = name === "peer" || name === "unconfirmed" || name === "network" || name === "suspended";
    const targetWindow = {
      known: name !== "unconfirmed", as_of: ago(2), open: name === "unconfirmed", fullscreen: false, resizes: false,
      current_width: 720, current_height: 400,
    };
    // The forwards that are open, by machine ("dev" or "dev/main").
    const forwards = new Map();
    const forwardsInto = (env, target) => forwards.get(target ? `${env}/${target}` : env) || [];
    const keepForwards = (env, target, rows) => {
      forwards.set(target ? `${env}/${target}` : env, rows);
      const view = find(env);
      if (!target && view && view.status) {
        if (rows.length > 0) view.status.forwards = rows;
        else delete view.status.forwards;
      }
    };
    const forward = (env, target, host_port, guest_port, by, minutes) => ({ env, target, host: "127.0.0.1", host_port, guest_port, since: ago(minutes), by });
    if (name === "network") {
      keepForwards("dev", null, [forward("dev", null, 18000, 8000, "agent", 55), forward("dev", null, 49213, 5432, "user", 6)]);
      keepForwards("dev", "main", [forward("dev", "main", 18080, 80, "agent", 52)]);
      const held = (job, gate, method, env, summary, minutes) => ({ job, gate, method, env, summary, requested_at: ago(minutes), expires_at: new Date(Date.now() + 23 * 3600000).toISOString(), state: "waiting", decided_at: null, note: null, auth: null });
      waiting.approvals = [
        held("jfwd0000001", "forward", "env.forward", "dev", "open 127.0.0.1:18443 on this Mac to port 8443 of workspace dev", 48),
        held("jfwd0000002", "forward", "target.forward", "dev", "open a free port of 127.0.0.1 on this Mac to port 22 of target main of workspace dev", 46),
        held("jout0000001", "network", "target.up", "dev", "start target router of workspace dev with a network card that reaches out", 44),
        waiting.approvals[0],
      ];
      waiting.reviews = [];
    }
    // Port 8080 of the Mac is taken by something else.
    async function moveForward(method, args) {
      await new Promise((resolve) => setTimeout(resolve, 400));
      const target = args.name || null;
      const rows = forwardsInto(args.env, target);
      const summary = (one) => `forward: ${args.action} ${target ? `${target} ` : ""}127.0.0.1:${one.host_port} -> ${one.guest_port}`;
      if (args.action === "remove") {
        const gone = rows.find((one) => one.host_port === args.hostPort);
        if (!gone) return refusal(method, "SYSEMBLE_NOT_FOUND", said(`宿主端口 ${args.hostPort} 上没有这台机器的转发`, `there is no forward of this machine on host port ${args.hostPort}`), said("看现在开着哪些：sysemble forward list", "see which are open: sysemble forward list"));
        keepForwards(args.env, target, rows.filter((one) => one !== gone));
        snap.history.push({ ...record(0, "user", method, args.env), session: "app", summary: summary(gone) });
        return { ok: true, data: { forward: gone, changed: true }, error: null };
      }
      const same = args.hostPort && rows.find((one) => one.host_port === args.hostPort && one.guest_port === args.guestPort);
      if (same) return { ok: true, data: { forward: same, changed: false }, error: null };
      if (args.hostPort === 8080 || [...forwards.values()].flat().some((one) => one.host_port === args.hostPort)) {
        return refusal(method, "SYSEMBLE_BUSY", said(`宿主端口 ${args.hostPort} 已经被占`, `host port ${args.hostPort} is taken`), said("换一个端口，或不指定端口，由系统分配", "use another port, or name none to have one assigned"));
      }
      const made = forward(args.env, target, args.hostPort || 49300 + (seq % 600), args.guestPort, "user", 0);
      keepForwards(args.env, target, [...rows, made]);
      snap.history.push({ ...record(0, "user", method, args.env), session: "app", summary: summary(made) });
      return { ok: true, data: { forward: made, changed: true }, error: null };
    }
    // What closes a machine's forwards closes those of its targets too.
    const closeForwards = (env) => {
      for (const key of [...forwards.keys()]) if (key.split("/")[0] === env) keepForwards(env, key.split("/")[1] || null, []);
    };
    // The targets, by workspace, and what is kept of the suspended ones.
    const made = (id, display, more) => ({ name: id, state: "running", memory_mb: 1024, networks: [], made_by: "agent", display, pointer: display, ...more });
    const fleet = new Map([["dev", name === "network" ? [made("box", false), made("main", true), made("sealed", false)] : [made("main", true)]]]);
    const keptOf = new Map(); // by "workspace/target": its `suspend`
    if (name === "suspended") {
      fleet.set("ops", [made("box", true, { memory_mb: 512 }), made("router", true, { state: "stopped" })]);
      keptOf.set("ops/router", { suspended: true, since: ago(131), bytes: 41 * 1024 ** 2, supported: true, resumable: true });
      find("old").status.suspend.reason = said("存下的内存不能在这里继续，与挂起时不同的是：宿主的系统版本", "the kept memory cannot be resumed here; what differs from when it was suspended: the host's system version");
    }
    const flag = (word) => new URLSearchParams(location.search).get(word);
    const cannot = () => said("这台机器存不了内存：框架不接受它的设备组合（directory_shares）", "the memory of this machine cannot be saved: the framework does not take its devices (directory_shares)");
    // What a machine that is not suspended says of it.
    const canBeKept = (running, display) =>
      !running
        ? { suspended: false, reason: said("机器没在运行；能不能挂起，运行时才知道", "the machine is not running; whether it can be suspended is known only while it runs") }
        : !display
          ? { suspended: false, supported: false, reason: said("这台机器起机时没有显示，不能挂起", "this machine was started without a display and cannot be suspended") }
          : flag("cannot") === "on"
            ? { suspended: false, supported: false, reason: cannot() }
            : { suspended: false, supported: true };
    const settle = (view) => {
      if (view.status && !(view.status.suspend && view.status.suspend.suspended)) view.status.suspend = canBeKept(view.list.state === "ready", view.status.display);
    };
    for (const view of snap.stations) settle(view);
    async function moveMemory(method, args) {
      const view = find(args.env);
      const target = args.name ? (fleet.get(args.env) || []).find((one) => one.name === args.name) : null;
      const key = args.name ? `${args.env}/${args.name}` : null;
      const now = key ? keptOf.get(key) : view.status.suspend.suspended ? view.status.suspend : null;
      const machine = args.name || args.env;
      const tell = (zh, en) => snap.history.push({ ...record(0, "user", method, args.env), session: "app", summary: `suspend: ${args.name ? `${args.name} ` : ""}${said(zh, en)}` });
      if (view.list.owner !== "user") return refusal(method, "SYSEMBLE_INVALID_ARGUMENT", said("控制权不在用户手里，不能挂起或继续", "the user is not in control, so it cannot be suspended or resumed"), said("先接管", "take over first"));
      if (args.action === "suspend" && !args.name) {
        const running = (fleet.get(args.env) || []).filter((one) => one.state === "running" && peer && one.name !== "box").map((one) => one.name);
        if (running.length > 0) return refusal(method, "SYSEMBLE_BUSY", said(`名下的平级被测机还在运行：${running.join(", ")}`, `peer targets of it are still running: ${running.join(", ")}`), said("先挂起或停掉它们，再挂起工位", "suspend or stop them first, then suspend the workspace"));
      }
      if (args.action === "resume" && args.name && view.list.state !== "ready") return refusal(method, "SYSEMBLE_BUSY", said("被测机所在的工位没在运行", "the workspace of the target is not running"), said("先启动或继续工位，等它就绪后再继续被测机", "start or resume the workspace, then resume the target once it is ready"));
      if (!args.name && args.action !== "discard") view.list.state = view.status.state = args.action === "suspend" ? "stopping" : "starting";
      await new Promise((resolve) => setTimeout(resolve, args.action === "discard" ? 200 : 1100));
      const back = () => {
        if (!args.name) view.list.state = view.status.state = now ? "stopped" : "ready";
      };
      if (flag("locked") === "on" && args.action !== "discard") {
        back();
        return refusal(method, "SYSEMBLE_BUSY", said("这台 Mac 的屏幕锁着：保存内存、从内存继续都要用一把只在解锁时才给的钥匙", "the screen of this Mac is locked: saving memory and resuming from it both need a key that is given out only while it is unlocked"), said("解锁屏幕后再试", "unlock the screen and try again"));
      }
      if (flag("fail") === machine && args.action !== "discard") {
        back();
        return refusal(method, "SYSEMBLE_BUDGET_EXCEEDED", said("宿主的盘放不下这台机器的内存：需要 3072 MB，还有 1200 MB", "the host's disk has no room for the memory of this machine: 3072 MB needed, 1200 MB free"), said("先在宿主上腾出空间，再挂起", "free some space on the host, then suspend"));
      }
      const warnings = [];
      let suspend = canBeKept(args.action === "resume", true);
      if (args.action === "suspend") {
        suspend = { suspended: true, since: ago(0), bytes: Math.round((args.name ? 23 : 68) * 1024 ** 2), supported: true, resumable: true };
        tell("挂起（连同内存）", "suspend with its memory");
        if (args.name) keepForwards(args.env, args.name, []);
        else {
          closeForwards(args.env);
          if (credentials.some((entry) => entry.attached_to.includes(args.env))) warnings.push(said("附上的凭证已经取下，继续之后要用就重新附上", "the attached credentials were taken off; attach them again after resuming if you need them"));
          for (const entry of credentials) entry.attached_to = entry.attached_to.filter((env) => env !== args.env);
        }
        if (args.name) Object.assign(targetWindow, { open: false, fullscreen: false });
        else Object.assign(view.status.display, { window_open: false, fullscreen: false });
      } else if (args.action === "resume") tell("继续运行", "resume");
      else tell("丢弃挂起的内存", "discard the suspended memory");
      if (args.name) {
        if (suspend.suspended) keptOf.set(key, suspend);
        else keptOf.delete(key);
        target.state = args.action === "resume" ? "running" : "stopped";
      } else {
        view.list.suspended = suspend.suspended || undefined;
        view.list.state = view.status.state = args.action === "resume" ? "ready" : "stopped";
        view.status.suspend = suspend;
      }
      return { ok: true, data: { suspended: suspend.suspended, since: suspend.since, bytes: suspend.bytes, ms: 1100, warnings }, error: null };
    }
    // Stopping a workspace drops what is kept of it and of its targets.
    const dropMemory = (view) => {
      const env = view.list.name;
      const row = (method, summary) => snap.history.push({ ...record(0, "system", method, env), session: "system", summary });
      if (view.list.suspended) row("env.suspend", said("挂起的内存丢弃了（停机）", "suspended memory dropped (stop)"));
      delete view.list.suspended;
      view.status.suspend = null;
      for (const target of fleet.get(env) || []) {
        target.state = "stopped";
        if (keptOf.delete(`${env}/${target.name}`)) row("target.suspend", `${target.name}: ${said("挂起的内存丢弃了（停机）", "suspended memory dropped (stop)")}`);
      }
    };
    // The comparison after a handback: a job that takes a moment.
    async function startDiff(env, kind) {
      const job = `jdiff${String(seq).padStart(6, "0")}`;
      snap.jobs.push({ job, kind, state: "running", env, created_at: ago(0) });
      setTimeout(() => {
        snap.jobs.find((item) => item.job === job).state = "succeeded";
      }, 1500);
      return { ok: true, data: { job, from: "c11", to: "c12" }, error: null };
    }
    const edits = new Map(); // check files edited while they were read
    const taken = new Map(); // what was accepted of those
    const refusal = (method, code, message, next) => ({ ok: false, data: null, error: { method, code, message, retryable: code === "SYSEMBLE_BUSY", next } });
    async function moveWindow(method, args, state, openField) {
      const view = find(args.env);
      if (!view || view.list.owner !== "user") return refusal(method, "SYSEMBLE_INVALID_ARGUMENT", "the user is not in control, so the window cannot be operated", "take it over first");
      await new Promise((resolve) => setTimeout(resolve, 600));
      state[openField] = args.action === "open";
      if (args.action === "close") state.fullscreen = false;
      else if (typeof args.fullscreen === "boolean") state.fullscreen = args.fullscreen;
      const asked = [args.name, args.action, typeof args.fullscreen === "boolean" ? `fullscreen ${args.fullscreen ? "on" : "off"}` : null];
      snap.history.push({ ...record(0, "user", method, args.env), session: "app", summary: `window: ${asked.filter(Boolean).join(" ")}` });
      return { ok: true, data: { open: state[openField], fullscreen: state.fullscreen, resizes: false, width: state.current_width, height: state.current_height }, error: null };
    }
    const pretend = pretendInstalls(name.startsWith("installs"), {
      refusal,
      words: said,
      tell: (target, method, summary) => snap.history.push({ ...record(0, "user", method, target, "ok", summary), session: "app" }),
    });
    const failedJob = (id) => snap.jobs.some((item) => item.job === id && item.state === "failed");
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
      if (command === "target_input") {
        if (peer && targetWindow.open) {
          return refusal("target.input", "SYSEMBLE_BUSY", "the target's window is open, or is being opened or closed, so keyboard and pointer input cannot be sent from here", "operate in the window, or close the window first");
        }
        return screen.input(args.input || {});
      }
      if (command === "env_window") {
        const view = find(args.env);
        const display = view && view.status && view.status.display;
        if (!display) return refusal("env.window", "SYSEMBLE_INVALID_ARGUMENT", "this workspace has no display", "start it again with a definition that has display");
        return moveWindow("env.window", args, display, "window_open");
      }
      if (command === "env_forward") return moveForward("env.forward", args);
      if (command === "target_forward") return moveForward("target.forward", args);
      if (command === "env_suspend") return moveMemory("env.suspend", args);
      if (command === "target_suspend") return moveMemory("target.suspend", args);
      if (command === "target_window") return moveWindow("target.window", args, targetWindow, "open");
      // `image_export` and `image_import` are about other images, below.
      if (/^install_|^image_(list|rm|grow)$/.test(command)) return pretend.call(command, args || {});
      if (command === "env_grow") {
        await new Promise((resolve) => setTimeout(resolve, 400));
        const now = 64;
        if (args.diskGb <= now) return refusal("env.grow", "SYSEMBLE_INVALID_ARGUMENT", said(`盘现在是 ${now} GB，新的大小是 ${args.diskGb} GB；只能变大`, `the disk is ${now} GB and the new size ${args.diskGb} GB; it can only become larger`), said("给一个更大的数；要小的盘只能重新装", "give a larger number; a smaller disk means installing again"));
        snap.history.push({ ...record(0, "user", "env.grow", args.env, "ok", said(`工位主盘扩容到 ${args.diskGb} GB`, `workspace main disk grown to ${args.diskGb} GB`)), session: "app" });
        return { ok: true, data: { env: args.env, disk_bytes_before: now * 1024 ** 3, disk_bytes: args.diskGb * 1024 ** 3, note: said("工位起来之后，在里面运行 `sudo resize2fs /dev/vda`，文件系统才会用上多出来的部分。恢复到扩容之前的检查点，盘也回到那时的大小。", "Once the workspace is up, run `sudo resize2fs /dev/vda` in it: only then does the file system use what was added. Restoring a checkpoint from before the growth brings the disk back to its size then.") }, error: null };
      }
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
        return JSON.parse(JSON.stringify({ ...snap, history: allRows().slice(-50) }));
      }
      if (command === "read_method" && args.method === "history.query") {
        const p = args.params;
        const rows = between(allRows(), "ts", p).filter((row) => (!p.env || row.target === p.env) && (!p.method || row.method === p.method) && (!p.result || (row.result === "ok") === (p.result === "ok")));
        const records = rows.slice(-(p.limit || 100));
        return { ok: true, data: { records, matched: rows.length, returned: records.length, truncated: records.length < rows.length }, error: null };
      }
      if (command === "read_method" && args.method === "audit.rules") {
        const rule = (id, title, why) => ({ id, group: "accounts", severity: "high", needs: "nothing", title, why, references: ["NIST SP 800-53: AC-6(5)"] });
        return {
          ok: true,
          data: {
            rules: [
              rule("one-root-account", said("账户文件里，除了 root，没有账户的编号是 0", "No account in the account files but root has the number 0"), said("编号是 0 的第二个账户就是换了名字的 root。", "A second account with number 0 is root under another name.")),
              rule("no-empty-password", said("账户文件里没有口令为空的账户", "No account in the account files has an empty password"), said("登录界面只要收空口令，碰得到它的人就进得去。", "Anyone who reaches a login that takes empty passwords is in.")),
              rule("no-file-anyone-can-change", said("人人都够得着的文件里，没有一个是人人都能改的", "No file that everybody gets to can be changed by everybody"), said("启动或配置系统的东西，不能让系统里的每个程序都改得了。", "What starts or configures the system must not be open to every program on it.")),
              rule("programs-hardened", said("给这台机器用的每个程序，都按 PIE 编译并带 RELRO；没有程序或库要求能执行代码的栈", "Each program for this machine is built as PIE and with RELRO, and neither it nor a library asks for a stack for code"), said("没有这些防护，一个小错误更容易变成别人的代码。", "Without them a small mistake is easier to turn into somebody else's code.")),
              rule("kernel-settings", said("内核的构建配置符合它那张表的每一行", "The kernel is configured as every row of its table says"), said("有了它们，一整类一整类针对内核的攻击会失败，或者难得多。", "With them whole classes of attacks on the kernel fail, or get much harder.")),
            ],
          },
          error: null,
        };
      }
      if (command === "read_method" && args.method === "env.tree") {
        if (name === "trouble") return refusal("env.tree", "SYSEMBLE_INTERNAL", "cannot read checkpoints", null);
        const tree = forest.find((one) => one.workspaces.some((workspace) => workspace.name === args.params.env));
        return { ok: true, data: JSON.parse(JSON.stringify(tree || { env: args.params.env, nodes: [], workspaces: [] })), error: null };
      }
      if (command === "env_restore") {
        const view = find(args.env);
        await new Promise((resolve) => setTimeout(resolve, 600));
        for (const tree of forest) {
          for (const node of tree.nodes) node.current_of = node.current_of.filter((one) => one !== args.env).concat(node.id === `${args.env}:${args.checkpoint}` ? [args.env] : []);
        }
        for (const entry of credentials) entry.attached_to = entry.attached_to.filter((env) => env !== args.env);
        snap.history.push(record(0, "user", "env.restore", args.env, "ok", `restore: ${args.checkpoint} -> ${args.checkpoint}`));
        return { ok: true, data: { env: args.env, checkpoint: args.checkpoint, state: view.list.state, memory_preserved: false, note: "", repo_note: "" }, error: null };
      }
      if (command === "credential_attach") {
        const entry = credentials.find((one) => one.name === args.name);
        if (entry && !entry.attached_to.includes(args.env)) entry.attached_to.push(args.env);
        snap.history.push(record(0, "user", "credential.attach", args.env));
        return { ok: true, data: { env: args.env, name: args.name, attached: true }, error: null };
      }
      if (command === "review_changes") return startDiff(args.env, "review.diff");
      if (command === "station_action") {
        const view = find(args.env);
        if (!view) return { ok: false, data: null, error: { method: "env.status", code: "SYSEMBLE_NOT_FOUND", message: "no such workspace", retryable: false, next: null } };
        if (args.action === "changes") return startDiff(args.env, "env.diff");
        if (args.action === "start") {
          view.list.state = "ready";
          view.status.state = "ready";
          view.status.ready = true;
          settle(view);
          snap.jobs.push({ job: `jstart${String(seq).padStart(5, "0")}`, kind: "env.up", state: "succeeded", env: args.env, created_at: ago(0) });
          snap.history.push(record(0, "user", "env.up", args.env));
        } else if (args.action === "discard") {
          view.list.owner = "agent";
          view.status.handover = { ...view.status.handover, after: "c12", returned_at: ago(0), discarded: true };
          snap.history.push(record(0, "user", "env.handback", args.env));
        } else if (args.action === "takeover") {
          view.list.owner = "user";
          view.status.handover = { before: "c11", after: null, taken_at: ago(0), returned_at: null, discarded: false, next: null };
          snap.history.push(record(0, "user", "env.takeover", args.env, "ok", `takeover: ${args.env} -> c11`));
        } else if (args.action === "handback") {
          screen.close();
          closeForwards(args.env);
          const display = view.status && view.status.display;
          if (display) Object.assign(display, { window_open: false, fullscreen: false });
          Object.assign(targetWindow, { open: false, fullscreen: false });
          view.list.owner = "agent";
          if (view.status.handover) Object.assign(view.status.handover, { after: "c12", returned_at: ago(0), discarded: false });
          snap.history.push(record(0, "user", "env.handback", args.env));
        } else if (args.action === "down") {
          closeForwards(args.env);
          dropMemory(view);
          view.list.state = "stopped";
          view.status.state = "stopped";
          settle(view);
          for (const entry of credentials) entry.attached_to = entry.attached_to.filter((env) => env !== args.env);
          snap.history.push(record(0, "user", "env.down", args.env));
        }
        return { ok: true, data: {}, error: null };
      }
      // M4 (design 0020): what waits for a decision, the review pack.
      if (command === "pending_snapshot") return JSON.parse(JSON.stringify(waiting));
      if (command === "approval_decide") {
        const item = waiting.approvals.find((approval) => approval.job === args.job);
        if (item && args.approve && (["waiver", "release", "evidence_sign"].includes(item.gate))) {
          return { outcome: "not_sent", owner: "unavailable" };
        }
        waiting.approvals = waiting.approvals.filter((approval) => approval.job !== args.job);
        return { outcome: "done", answer: { job: args.job, state: args.approve ? "running" : "failed" } };
      }
      if (command === "review_decide") {
        waiting.reviews = waiting.reviews.filter((review) => review.review !== args.review);
        return { outcome: "done", answer: { review: args.review, state: args.confirm ? "confirmed" : "rejected" } };
      }
      if (command === "read_method" && args.method === "summary") {
        const live = snap.stations.filter((view) => view.list.state === "ready");
        return { ok: true, data: { text: said(`工位：${live.length} 台占着预算（上限 4 台），内存 ${live.length * 2048} / 9830 MiB`, `Workspaces: ${live.length} taking budget (at most 4), memory ${live.length * 2048} / 9830 MiB`) }, error: null };
      }
      // The evidence chain: only `?demo=claims` has these commands, the other
      // scenarios stand for an app that does not.
      if (name === "claims") {
        if (command === "claim_list") return { ok: true, data: args.env === "dev" ? claimAnswer() : { claims: [], counts: {} }, error: null };
        const claim = DEMO_CLAIMS.find((one) => one.check === (args && (args.path || args.check)));
        const current = args && args.path ? edits.get(args.path) || checkText(args.path) : null;
        const status = (path) => {
          const known = DEMO_CLAIMS.find((one) => one.check === path);
          const edited = !known || (known.id === "k5" && !known.check_confirmed) || edits.has(path);
          const sha256 = edits.has(path) ? SHA("9") : known ? known.check_sha256 : SHA("5");
          const confirmed = edits.has(path) ? taken.get(path) === sha256 : Boolean(known && known.check_confirmed);
          const before = Boolean(known && (edited || confirmed));
          return { sha256, confirmed, confirmed_sha256: confirmed ? sha256 : before ? SHA("e") : null, confirmed_at: before ? ago(70) : null, changed_since_confirmed: before && !confirmed };
        };
        if (command === "check_show") {
          const answer = status(args.path);
          const shown = { ...answer, content: current, confirmed_content: answer.changed_since_confirmed ? ACCEPTED_BEFORE : null };
          // `&edit=on`: somebody edits the file while it is being read.
          if (new URLSearchParams(location.search).get("edit") === "on" && !edits.has(args.path)) edits.set(args.path, current.replace("boot: {}", "boot: {}\n  - wait: {seconds: 5}"));
          return { ok: true, data: shown, error: null };
        }
        if (command === "check_status") return { ok: true, data: status(args.path), error: null };
        if (command === "check_confirm" && args.sha256 !== status(args.path).sha256) {
          return refusal("check.confirm", "SYSEMBLE_INVALID_ARGUMENT", "the file has another content than the one confirmed", "read it again");
        }
        if (command === "check_confirm") {
          taken.set(args.path, args.sha256);
          for (const one of DEMO_CLAIMS.filter((each) => each.check === args.path)) {
            one.check_confirmed = true;
            if (one.effect === "unconfirmed_check") one.effect = "caused";
          }
          snap.history.push(record(0, "user", "check.confirm", args.env, "ok", `confirm: ${args.path}`));
          return { ok: true, data: status(args.path), error: null };
        }
        if (command === "verify_compare") {
          snap.history.push(record(0, "user", "verify.compare", args.env));
          // The state before the work is judged first; which half it was is
          // known only when both are done.
          return work(
            "verify.compare",
            args.env,
            { check: args.check, check_sha256: claim.check_sha256, check_confirmed: true, base: { checkpoint: args.base, ...side("e40", "fail") }, head: { checkpoint: "c12", ...side("e41", "pass") }, effect: "caused" },
            null,
            (job) => {
              DEMO_EVIDENCE.push({ ...plain("e40", 0.2, "dev", "fail", args.check, "c8"), job }, { ...plain("e41", 0.1, "dev", "pass", args.check, "c12"), job });
              paired("x10", ["base", "head"], "e40", "e41", { effect: "caused" });
              Object.assign(claim, { baseline: side("e40", "fail"), head: side("e41", "pass"), effect: "caused" });
              snap.history.push(record(0, "system", "verify.compare", args.env));
            },
          );
        }
      }
      // What goes out and comes in (designs 0032 and 0034). Nothing is
      // written; a folder that ends in "full" is refused.
      if (command === "evidence_export") {
        await new Promise((resolve) => setTimeout(resolve, 600));
        if (/full$/.test(args.out) || exported.has(args.out)) return refusal("evidence.export", "SYSEMBLE_INVALID_ARGUMENT", `\`${args.out}\` is not empty`, "choose a folder that does not exist yet, or an empty one");
        if (args.format === "sarif") return refusal("evidence.export", "SYSEMBLE_INVALID_ARGUMENT", "the check has no `security_baseline` mark, so there is nothing to put into SARIF", "export the bundle");
        exported.set(args.out, args.id);
        snap.history.push(record(0, "user", "evidence.export", args.id));
        return { ok: true, data: { id: args.id, dir: args.out, format: args.format, files: [], manifest_sha256: args.format === "bundle" ? SHA("b") : null }, error: null };
      }
      if (command === "evidence_sign") {
        await new Promise((resolve) => setTimeout(resolve, 600));
        if (name === "owner-fails") return { outcome: "not_sent", owner: "cancelled" };
        if (!/id_ed25519\.pub$/.test(args.key)) return { outcome: "refused", error: { method: "evidence.sign", code: "SYSEMBLE_NOT_FOUND", message: `there is no file \`${args.key}\``, retryable: false, next: null } };
        const evidence = exported.get(args.dir) || "e1";
        const { data } = work("evidence.sign", null, {
          evidence, dir: args.dir, manifest_sha256: SHA("b"), signature: `${args.dir}/MANIFEST.sha256.sig`, signers: `${args.dir}/SIGNERS`,
          identity: args.identity || "demo@example.test", key_fingerprint: "SHA256:3q2n7mQ0b1x9kT5cWq0uZJ4yB8dE6fG1hJ2kL3mN4pQ",
        });
        return { outcome: "done", answer: { job: data.job, state: "queued" } };
      }
      if (command === "image_export" || command === "checkpoint_export") {
        const of = command === "image_export" ? { image: args.name || args.image } : { checkpoint: `${args.env}:${args.checkpoint}`, state_sha256: SHA("c"), withheld: [{ role: "key", path: "keys/target_ed25519", sha256: SHA("e"), reason: "secret" }] };
        const taken = /full$/.test(args.out);
        if (taken) return refusal(command.replace("_", "."), "SYSEMBLE_PROTECTED", `\`${args.out}\` exists already`, "choose another name");
        return work(command.replace("_", "."), args.env || null, { file: args.out, bytes: Math.round(1.7 * 1024 ** 3), manifest_sha256: SHA("a"), ...of });
      }
      if (command === "image_import") {
        if (/broken/.test(args.file)) return work("image.import", null, null, { code: "SYSEMBLE_INTEGRITY", message: "`disk.img` does not have the checksum the archive names", retryable: false, next: null });
        return work("image.import", null, { image: "debian:12.5.0", kind: "disk", dir: "/Users/demo/Library/Application Support/Sysemble/images/debian-12.5.0", already_there: false });
      }
      if (command === "replay_state_import") {
        const state = imported("rs-1234567890ab", "c21");
        return work("checkpoint.import", null, { state, already_there: false }, null, () => states.states.push(state));
      }
      if (command === "verify_replay") {
        const evidence = `e${60 + states.replays.length}`;
        return work("verify.replay", null, (job) => {
          const made = { ...replayed("differs", evidence, job, DIFFERS), at: ago(0) };
          states.replays.push(made);
          DEMO_EVIDENCE.push({ ...plain(evidence, 0, `replay:${args.stateId}`, "fail", "checks/ssh.yaml", null), job });
          return made;
        });
      }
      if (command === "evidence_sbom_diff") {
        if (args.base === "e20" && args.head === "e21") return { ok: true, data: JSON.parse(JSON.stringify(SOFTWARE)), error: null };
        return refusal("evidence.sbom_diff", "SYSEMBLE_NOT_FOUND", `evidence \`${args.base}\` has no software inventory`, "run a check with an `sbom` step");
      }
      if (command === "state_rm") {
        if (snap.jobs.some((job) => job.kind === "verify.replay" && job.state === "running")) return refusal("state.rm", "SYSEMBLE_BUSY", `the replay state \`${args.stateId}\` is in use`, "see which job uses it: sysemble job list");
        states.states = states.states.filter((one) => one.id !== args.stateId);
        return { ok: true, data: { state: args.stateId }, error: null };
      }
      if (command === "state_list") return { ok: true, data: JSON.parse(JSON.stringify(states)), error: null };
      if (command === "offline_get") return { ...offline };
      if (command === "offline_save") {
        offline = { offline: args.offline, because: args.offline ? "setting" : null, detail: null };
        return { ok: true, data: { ...offline }, error: null };
      }
      if (command === "read_method" && args.method === "target.list") {
        const at = find(args.params.env);
        const ready = at && at.list.state === "ready";
        // Inside a suspended workspace an emulated target is paused with it.
        const state = (target) => (ready || target.state === "stopped" ? target.state : at.list.suspended ? "paused" : "stopped");
        return { ok: true, data: { targets: (at && fleet.get(args.params.env) || []).map((target) => ({ ...target, state: state(target), ...(keptOf.has(`${args.params.env}/${target.name}`) ? { suspended: true } : {}) })) }, error: null };
      }
      if (command === "read_method" && args.method === "target.status") {
        const { env, name: asked } = args.params;
        if (!peer || asked === "box") return { ok: true, data: { backend: "emulated" }, error: null };
        const card = asked === "sealed" ? "none" : "ssh";
        const open = forwardsInto(env, asked);
        const running = (fleet.get(env) || []).some((one) => one.name === asked && one.state === "running");
        return {
          ok: true,
          data: {
            backend: "peer", window: { ...targetWindow }, suspend: { ...(keptOf.get(`${env}/${asked}`) || canBeKept(running, true)) }, ...(open.length > 0 ? { forwards: JSON.parse(JSON.stringify(open)) } : {}),
            peer: { helper_running: true, serial_seen: true, hint: null, network: { mode: card, address: null, dropped_outbound: 0, dropped_to_gateway: 0 }, ...(name === "network" && asked === "main" ? { outbound: true, sound: true } : {}) },
          },
          error: null,
        };
      }
      if (command === "read_method" && args.method === "job.logs") {
        const kind = (snap.jobs.find((item) => item.job === args.params.job) || {}).kind || "";
        if (/diff|env\.up|^(image|checkpoint|evidence)\.|replay|compare/.test(kind)) return { ok: true, data: { job: args.params.job, stdout: "", stderr: "" }, error: null };
        if (failedJob(args.params.job)) return { ok: true, data: { job: args.params.job, stdout: "[00] compiling unit 0 of 30\n[01] compiling unit 1 of 30\n", stderr: "unit 2: undefined reference to `net_init'\nmake: *** [Makefile:14: out/kernel] Error 2\n" }, error: null };
        const lines = Array.from({ length: 30 }, (_, n) => `[${String(n).padStart(2, "0")}] compiling unit ${n} of 30`);
        return { ok: true, data: { job: args.job, stdout: lines.join("\n") + "\n", stderr: "" }, error: null };
      }
      if (command === "read_method" && args.method === "history.verify") {
        return { ok: true, data: { ok: true, files: 1, lines: 1284, first_break: null }, error: null };
      }
      if (command === "read_method" && args.method === "evidence.list") {
        const p = args.params;
        const rows = (bare ? [] : DEMO_EVIDENCE.slice().sort((a, b) => a.created_at.localeCompare(b.created_at))).filter(
          (row) =>
            (!p.verdict || row.verdict === p.verdict) &&
            (!p.workspace || row.workspace === p.workspace) &&
            (!p.job || row.job === p.job) &&
            (!p.check || row.check === p.check) &&
            (!p.image || row.image === p.image),
        ).map(({ check, image, label, checkpoint, ...row }) => (name === "claims" && DEMO_PAIRS.has(row.id) ? { ...row, pair: DEMO_PAIRS.get(row.id) } : row));
        return { ok: true, data: { evidence: between(rows, "created_at", p).slice(-(p.limit || 1000)) }, error: null };
      }
      if (command === "read_method" && args.method === "evidence.get") {
        const row = DEMO_EVIDENCE.find((one) => one.id === args.params.id) || DEMO_EVIDENCE[0];
        const manifest = {
          id: row.id, created_at: row.created_at, job: row.job, workspace: row.workspace,
          inputs: { files: [{ role: "image", path: "out/disk.img", sha256: row.image, size: 1024 }], check_sha256: row.check, check_file: row.check_file || undefined, target_sha256: "2".repeat(64), base_image: "sysemble-vm:0.5.0", base_image_sha256: "3".repeat(64), runtime_version: "0.0.1", emulator: { version: "9", machine: "virt", accel: "hvf", arch: "aarch64" } },
          environment: "simulated", protection: "sealed", origin: { workspace: row.workspace, checkpoint: row.checkpoint === null ? null : row.checkpoint || "c5", stage: null },
          verdict: row.verdict, reason: row.reason, tally: { pass: row.verdict === "pass" ? 1 : 0, fail: row.verdict === "fail" ? 1 : 0, inconclusive: row.verdict === "inconclusive" ? 1 : 0 },
          runs: [{ run: 1, verdict: row.verdict, reason: row.reason, steps: DEMO_STEPS[row.id] || [
            booted,
            step(2, "assert", row.verdict === "fail" ? "fail" : "pass", row.verdict === "fail" ? "the output is \"2.0\", expected \"1.0\"" : null),
          ] }],
          limitations: [], previous: null,
          // Only a verdict on the workspace's own disk names its digest.
          ...(/^e(2[0-9]|3[0-8]|4[01])$/.test(row.id) ? { environment: "virtualized", machine: { arch: "aarch64", cpus: 2, memory_mb: 2048, boot: "linux, workspace checkpoint", checkpoint_sha256: (row.checkpoint === "c8" ? "ab12" : "cd34").repeat(16) } } : {}),
          ...(row.label || {}),
        };
        return { ok: true, data: { manifest, files: [{ path: "manifest.json", size: 1, sha256: "a1".repeat(32) }, { path: "frames/3.png", size: 1, sha256: "b2".repeat(32) }, { path: "serial/boot-1", size: 1, sha256: "c3".repeat(32) }], ...(name === "claims" && DEMO_PAIRS.has(row.id) ? { pair: DEMO_PAIRS.get(row.id) } : {}), digest: "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08", dir: "/demo" }, error: null };
      }
      if (command === "read_method" && args.method === "job.status") {
        const ran = snap.jobs.find((item) => item.job === args.params.job);
        const left = results.get(args.params.job);
        if (left || (ran && /^(image|checkpoint|evidence|verify)\./.test(ran.kind))) {
          return { ok: true, data: { ...ran, started_at: ran.created_at, finished_at: left ? ago(0) : null, exit_code: left && left.result ? 0 : null, result: null, error: null, ...(left || {}), logs: {} }, error: null };
        }
        const replay = states.replays.find((one) => one.job === args.params.job);
        if (replay) return { ok: true, data: { job: replay.job, kind: "verify.replay", state: "succeeded", env: null, created_at: replay.at, started_at: replay.at, finished_at: replay.at, exit_code: replay.outcome === "reproduced" ? 0 : 1, result: replay, error: null, logs: {} }, error: null };
        if (ran) {
          const failed = ran.state === "failed";
          const up = ran.kind === "env.up";
          return {
            ok: true,
            data: {
              ...ran, started_at: ran.created_at, finished_at: ran.state === "running" ? null : new Date(Date.parse(ran.created_at) + 38000).toISOString(),
              exit_code: up || /diff/.test(ran.kind) || ran.state === "running" ? null : failed ? 2 : 0,
              result: /diff/.test(ran.kind) && ran.state === "succeeded" ? CHANGES : null,
              error: failed ? (up ? { code: "SYSEMBLE_VM_FAILED", message: "the virtual machine exited unexpectedly", retryable: false, next: null } : { code: "SYSEMBLE_JOB_FAILED", message: "the command exited with code 2", retryable: false, next: null }) : null,
              logs: {},
            },
            error: null,
          };
        }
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
        const loosened = ["rm", "network", "credential", "forward"].some((gate) => rules.gates[gate] && !args.gates[gate]);
        if (loosened) return { outcome: "not_sent", owner: "unavailable" };
        rules.gates = { ...rules.gates, ...args.gates };
        rules.approval_timeout_s = args.approvalTimeoutS;
        rules.source = "ok";
        waiting.rules_changed_outside = false;
        return { outcome: "done", answer: rules };
      }
      if (command === "read_method" && args.method === "review.pack") {
        const pack = JSON.parse(JSON.stringify(PACK));
        const { env, node } = args.params;
        if (env && node) {
          // Any checkpoint can be compared, from a machine's timeline.
          Object.assign(pack, { node: { env, checkpoint: node }, review: null, agent_note: null, base: { node: { env, checkpoint: "c3" }, is: "confirmed" } });
          pack.node_side.node = pack.node;
          pack.base_side.node = pack.base.node;
        }
        return { ok: true, data: { pack }, error: null };
      }
      if (command === "set_language") return null;
      if (command === "job_cancel") {
        const job = snap.jobs.find((item) => item.job === args.job);
        if (job) job.state = "cancelled";
        return { ok: true, data: {}, error: null };
      }
      if (command === "request_quit") {
        const inState = (state) => pretend.installs.filter((one) => one.state === state).map((one) => one.name);
        snap.quit = { state: "confirming", plan: { needs_confirmation: true, running_envs: snap.stations.filter((view) => view.list.state === "ready").map((view) => view.list.name), running_jobs: [], running_installs: inState("running"), finishing_installs: inState("finishing"), message: "" } };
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
      throw `Command ${command} not found`;
    };
  }

  window.SysembleDemo = { connect, scenarios: Object.keys(scenarios) };
})();
