(() => {
  "use strict";

  const tauri = window.__TAURI__;
  const invoke =
    tauri && tauri.core && typeof tauri.core.invoke === "function"
      ? tauri.core.invoke.bind(tauri.core)
      : null;
  const listen =
    tauri && tauri.event && typeof tauri.event.listen === "function"
      ? tauri.event.listen.bind(tauri.event)
      : null;

  const els = {
    path: document.getElementById("spec-path"),
    outDir: document.getElementById("out-dir"),
    engine: document.getElementById("engine"),
    install: document.getElementById("engine-install"),
    installState: document.getElementById("engine-install-state"),
    installButton: document.getElementById("engine-install-btn"),
    installProgress: document.getElementById("engine-install-progress"),
    installPercent: document.getElementById("engine-install-percent"),
    status: document.getElementById("status"),
    bridgeWarning: document.getElementById("bridge-warning"),
    source: document.getElementById("spec-source"),
    specMeta: document.getElementById("spec-meta"),
    layers: document.getElementById("layers"),
    layersMeta: document.getElementById("layers-meta"),
    rawSpec: document.getElementById("raw-spec"),
    diagnostics: document.getElementById("diagnostics"),
    diagnosticsMeta: document.getElementById("diagnostics-meta"),
    plan: document.getElementById("plan"),
    planMeta: document.getElementById("plan-meta"),
    diff: document.getElementById("diff"),
    diffMeta: document.getElementById("diff-meta"),
    load: document.getElementById("load-btn"),
    validate: document.getElementById("validate-btn"),
    planButton: document.getElementById("plan-btn"),
    inspectButton: document.getElementById("inspect-btn"),
    dryRun: document.getElementById("dry-run-btn"),
    build: document.getElementById("build-btn"),
    cancel: document.getElementById("cancel-btn"),
    buildBadge: document.getElementById("build-badge"),
    buildExit: document.getElementById("build-exit"),
    buildMeta: document.getElementById("build-meta"),
    buildLog: document.getElementById("build-log"),
    runtimePill: document.getElementById("runtime-pill"),
    runtimeFacts: document.getElementById("runtime-facts"),
    runtimeMeta: document.getElementById("runtime-meta"),
    runtimeProblems: document.getElementById("runtime-problems"),
    stations: document.getElementById("stations"),
    stationsMeta: document.getElementById("stations-meta"),
    takeoverBanner: document.getElementById("takeover-banner"),
    jobs: document.getElementById("jobs"),
    jobsMeta: document.getElementById("jobs-meta"),
    history: document.getElementById("history"),
    historyMeta: document.getElementById("history-meta"),
    setup: document.getElementById("setup"),
    setupMeta: document.getElementById("setup-meta"),
    actionError: document.getElementById("action-error"),
    tabStations: document.getElementById("tab-stations"),
    tabBuilder: document.getElementById("tab-builder"),
    pageStations: document.getElementById("page-stations"),
    pageBuilder: document.getElementById("page-builder"),
    quitModal: document.getElementById("quit-modal"),
    quitMessage: document.getElementById("quit-message"),
    quitCancel: document.getElementById("quit-cancel"),
    quitConfirm: document.getElementById("quit-confirm"),
    quitStopping: document.getElementById("quit-stopping"),
  };

  const BUILD_LOG_TAIL_LINES = 400;
  const BUILD_POLL_INTERVAL_MS = 1000;

  let busy = false;
  let buildRunning = false;
  let activeBuild = null;
  let pollTimer = null;
  let pollGeneration = 0;
  let engineAvailable = false;
  let engineReason = "";
  let engineSummary = "";
  let engineLabel = "";

  // First-run installer state (P1-e5c). `installStatus` mirrors the Rust
  // InstallStatus enum: checking | not_installed | installed | installed_broken
  // | error.
  let installStatus = { state: "checking" };
  let installBusy = false;
  let installError = "";
  let installPhase = "";
  let installPercent = 0;

  function setStatus(message, kind = "idle") {
    els.status.textContent = message;
    els.status.title = message;
    els.status.className = `status ${kind}`;
  }

  function buildTitle() {
    if (!invoke) return "Real builds need the Tauri IPC bridge";
    if (engineAvailable) {
      return `Run the builder with --execute using the ${engineLabel || "detected"} engine`;
    }
    return engineReason || "Checking engine availability…";
  }

  function refreshControls() {
    const locked = !invoke || busy || buildRunning || installBusy;
    for (const button of [els.load, els.validate, els.planButton, els.inspectButton]) {
      button.disabled = locked;
    }
    // Dry run stays available regardless of the engine probe; only an
    // in-flight action or a missing IPC bridge locks it.
    els.dryRun.disabled = locked;
    els.build.disabled = locked || !engineAvailable;
    els.build.title = buildTitle();
    els.path.disabled = locked;
    els.outDir.disabled = locked;
    els.cancel.disabled = !invoke || busy || !buildRunning;
    els.installButton.disabled = !invoke || busy || buildRunning || installBusy;
    renderInstallBanner();
  }

  function setBusy(value) {
    busy = value;
    refreshControls();
  }

  function setBuildRunning(value) {
    buildRunning = value;
    refreshControls();
  }

  function formatError(error) {
    if (typeof error === "string") return error;
    if (error && typeof error.message === "string") return error.message;
    try {
      return JSON.stringify(error);
    } catch {
      return String(error);
    }
  }

  /* ------------------------------------------------------------ engine probe */

  function applyEngine(info) {
    const kind = info && typeof info.kind === "string" ? info.kind : "none";
    const runtime = info && typeof info.runtime === "string" ? info.runtime : "";
    const reason =
      info && typeof info.reason === "string" && info.reason.trim().length > 0
        ? info.reason
        : "no usable build engine on this host";
    engineAvailable = Boolean(info && info.available === true);

    if (engineAvailable) {
      // P1-e4: the native macOS engine is `vm`; P1-e2 container engines name
      // the runtime they were probed through, e.g. `Engine: container · docker`.
      // P1-e5: engine-in-VM keeps the status bar at `vm · arm64` (the guest is
      // arm64) and names the amd64 store in the tooltip.
      const engineInVm =
        kind === "vm" && reason.toLowerCase().includes("engine-in-vm");
      engineSummary =
        kind === "vm"
          ? "vm · arm64"
          : kind === "container" && runtime
            ? `container · ${runtime}`
            : kind;
      engineLabel =
        kind === "vm"
          ? "Virtualization.framework"
          : kind === "container"
            ? `${runtime || "container"} container`
            : kind === "local"
              ? "local Linux"
              : kind;
      engineReason = "";
      els.engine.textContent = `Engine: ${engineSummary}`;
      els.engine.className = "engine ok";
      els.engine.title =
        engineInVm && !reason.includes("engine-in-VM (x86_64)")
          ? `${reason} · engine-in-VM (x86_64)`
          : reason;
    } else {
      engineSummary = "";
      engineLabel = "";
      engineReason = reason;
      els.engine.textContent = `Engine unavailable — ${reason}`;
      els.engine.className = "engine error";
      els.engine.title = reason;
    }
    refreshControls();
  }

  function showEngineError(error) {
    engineAvailable = false;
    engineSummary = "";
    engineLabel = "";
    engineReason = `engine probe failed: ${formatError(error)}`;
    els.engine.textContent = `Engine unavailable — ${engineReason}`;
    els.engine.className = "engine error";
    els.engine.title = engineReason;
    refreshControls();
  }

  async function probeEngine() {
    els.engine.textContent = "Engine: checking…";
    els.engine.className = "engine pending";
    els.engine.title = "Checking whether this host can run real builds";
    try {
      const info = await invoke("engine_info");
      applyEngine(info);
    } catch (error) {
      showEngineError(error);
    }
  }

  /* --------------------------------------------------------- engine install */

  function installPhaseLabel(phase) {
    const labels = {
      verifying: "Verifying bundle",
      installing: "Installing engine",
      verifying_image: "Verifying disk image",
      ready: "Finalizing",
      error: "Install failed",
    };
    return labels[phase] || "Installing engine";
  }

  function hideInstallProgress() {
    els.installProgress.hidden = true;
    els.installPercent.hidden = true;
  }

  function renderInstallBanner() {
    if (!invoke) {
      els.install.hidden = true;
      return;
    }
    els.install.hidden = false;

    let text = "";
    let kind = "pending";
    let showButton = false;
    let buttonLabel = "Install engine";

    if (installBusy) {
      text = `${installPhaseLabel(installPhase)}… ${installPercent}%`;
      kind = "busy";
      els.installProgress.hidden = false;
      els.installProgress.value = installPercent;
      els.installPercent.hidden = false;
      els.installPercent.textContent = `${installPercent}%`;
    } else {
      hideInstallProgress();
      if (installError) {
        text = `Engine install failed — ${installError}`;
        kind = "error";
        showButton = true;
        buttonLabel = "Retry install";
      } else if (installStatus.state === "installed") {
        text = `Engine installed · VM ${installStatus.version || "?"}`;
        kind = "ok";
      } else if (installStatus.state === "installed_broken") {
        text = `Engine installation damaged — ${
          installStatus.reason || "unknown error"
        }`;
        kind = "error";
        showButton = true;
        buttonLabel = "Reinstall engine";
      } else if (installStatus.state === "not_installed") {
        text = "Engine not installed";
        if (engineAvailable) text += " · development image in use";
        showButton = true;
      } else if (installStatus.state === "error") {
        text = `Engine installation unknown — ${
          installStatus.reason || "status unavailable"
        }`;
        kind = "error";
        showButton = true;
        buttonLabel = "Retry install";
      } else {
        text = "Engine installation: checking…";
      }
    }

    els.install.className = `banner install-banner ${kind}`;
    els.installState.textContent = text;
    els.installState.title = text;
    els.installButton.hidden = !showButton;
    els.installButton.textContent = buttonLabel;
    els.installButton.disabled = !invoke || installBusy || busy || buildRunning;
  }

  async function loadInstallStatus() {
    if (!invoke) return;
    try {
      const status = await invoke("engine_install_status");
      installStatus =
        status && typeof status.state === "string"
          ? status
          : { state: "not_installed" };
    } catch (error) {
      installStatus = { state: "error", reason: formatError(error) };
    }
    renderInstallBanner();
  }

  function applyInstallProgress(payload) {
    if (!payload || typeof payload !== "object") return;
    const phase = typeof payload.phase === "string" ? payload.phase : "";
    const percent = Math.max(
      0,
      Math.min(100, Math.round(Number(payload.percent) || 0)),
    );
    if (phase === "error") {
      // The installer emits a generic Error followed by the command's readable
      // reason; prefer the specific message even if the invoke rejection wins
      // the race.
      const message =
        typeof payload.message === "string" ? payload.message : "";
      if (message && message !== "Install failed") {
        installError = message;
      } else if (!installError) {
        installError = "engine installation failed";
      }
      installPercent = percent;
      renderInstallBanner();
      return;
    }
    if (!installBusy) return;
    installPhase = phase;
    installPercent = percent;
    renderInstallBanner();
  }

  async function subscribeInstallProgress() {
    if (!listen) return;
    try {
      await listen("engine-install-progress", (event) => {
        applyInstallProgress(event && event.payload);
      });
    } catch {
      // The installer still completes; only live progress is unavailable.
    }
  }

  async function installEngine() {
    if (!invoke || installBusy) return;

    installBusy = true;
    installError = "";
    installPhase = "verifying";
    installPercent = 0;
    refreshControls();
    setStatus("Installing engine VM…", "busy");

    try {
      const report = await invoke("engine_install", { bundleDir: null });
      installBusy = false;
      installError = "";
      installPhase = "ready";
      installPercent = 100;
      const installedStatus = {
        state: "installed",
        version: report && report.version ? report.version : "?",
        path: report && report.path ? report.path : "",
        disk_size_bytes:
          report && typeof report.disk_size_bytes === "number"
            ? report.disk_size_bytes
            : 0,
      };
      installStatus = installedStatus;
      refreshControls();

      await loadInstallStatus();
      if (installStatus.state !== "installed") {
        // The report is authoritative even if a concurrent status scan raced.
        installStatus = installedStatus;
        renderInstallBanner();
      }
      await probeEngine();

      const seconds = Math.max(
        1,
        Math.round((report && report.duration_ms ? report.duration_ms : 0) / 1000),
      );
      setStatus(
        `Engine installed · VM ${report && report.version ? report.version : "?"} · ${seconds}s`,
        "ok",
      );
    } catch (error) {
      installBusy = false;
      installPhase = "error";
      installPercent = 0;
      installError = formatError(error);
      renderInstallBanner();
      setStatus(`Engine install failed: ${installError}`, "error");
    } finally {
      installBusy = false;
      refreshControls();
    }
  }

  async function refreshHostState() {
    await subscribeInstallProgress();
    await loadInstallStatus();
    await probeEngine();
  }

  function el(tag, className, text) {
    const node = document.createElement(tag);
    if (className) node.className = className;
    if (text !== undefined && text !== null) node.textContent = text;
    return node;
  }

  function appendFact(list, term, value) {
    const row = document.createElement("div");
    row.append(el("dt", null, term), el("dd", null, value));
    list.append(row);
  }

  function setMeta(node, text) {
    node.textContent = text;
    node.title = text;
  }

  function renderSource(text, path) {
    els.source.textContent = text;
    els.rawSpec.hidden = false;
    const lines = text.split("\n").length;
    const bytes = new TextEncoder().encode(text).length;
    setMeta(els.specMeta, `${lines} lines · ${bytes} B · ${path}`);
  }

  function stat(value, label) {
    const node = el("div", "stat");
    node.append(el("span", "stat-value", String(value)), el("span", "stat-label", label));
    return node;
  }

  function renderDiagnostics(diagnostics, path) {
    const container = els.diagnostics;
    container.replaceChildren();

    const errors = diagnostics.filter((item) => item.severity === "error").length;
    const warnings = diagnostics.length - errors;

    if (diagnostics.length === 0) {
      container.append(
        el("p", "empty", "No diagnostics. The spec is valid and ready to plan."),
      );
      setMeta(els.diagnosticsMeta, "0 findings");
      setStatus(`Valid · ${path}`, "ok");
      return;
    }

    for (const diagnostic of diagnostics) {
      const severity = diagnostic.severity === "warning" ? "warning" : "error";
      const item = el("article", `diagnostic ${severity}`);

      const head = el("div", "diagnostic-head");
      head.append(
        el("span", "badge", severity),
        el("code", "code", diagnostic.code || "spec"),
      );
      if (diagnostic.path) head.append(el("span", "pointer", diagnostic.path));

      item.append(head, el("p", null, diagnostic.message || ""));
      container.append(item);
    }

    setMeta(els.diagnosticsMeta, `${errors} error(s) · ${warnings} warning(s)`);
    const summary = `${errors} error(s), ${warnings} warning(s)`;
    setStatus(summary, errors > 0 ? "error" : "warn");
  }

  function renderPlan(plan) {
    const packages = Array.isArray(plan.packages) ? plan.packages : [];
    const modules = Array.isArray(plan.modules) ? plan.modules : [];
    const warnings = Array.isArray(plan.warnings) ? plan.warnings : [];
    const estimates = plan.estimates || {};

    const card = el("div", "plan-card");

    const grid = el("div", "stat-grid");
    grid.append(
      stat(packages.length, "packages"),
      stat(`${estimates.image_mb ?? "?"} MB`, "image"),
      stat(`${estimates.build_minutes ?? "?"} min`, "build"),
      stat(modules.length, "modules"),
    );
    card.append(grid);

    const facts = el("dl", "plan-facts");
    appendFact(facts, "spec", plan.spec || "—");
    const base = [plan.base && plan.base.kind, plan.base && plan.base.release]
      .filter(Boolean)
      .join(" ");
    appendFact(facts, "base", base || "—");
    const target = plan.target
      ? [plan.target.arch, ...(plan.target.outputs || [])].filter(Boolean).join(" · ")
      : "";
    appendFact(facts, "target", target || "—");
    if (estimates.disk_mb !== undefined) {
      appendFact(facts, "disk", `${estimates.disk_mb} MB`);
    }
    card.append(facts);

    card.append(el("h3", null, "Modules"));
    const moduleList = el("div", "chips");
    if (modules.length === 0) {
      moduleList.append(el("span", "empty-inline", "none"));
    }
    for (const module of modules) {
      moduleList.append(el("span", "chip", `${module.id}@${module.version}`));
    }
    card.append(moduleList);

    const shown = packages.slice(0, 20);
    card.append(el("h3", null, shown.length === 0 ? "Packages" : `First ${shown.length} packages`));
    const packageList = el("div", "packages");
    if (shown.length === 0) {
      packageList.append(el("span", "empty-inline", "none"));
    }
    for (const name of shown) {
      packageList.append(el("code", "package", name));
    }
    card.append(packageList);
    if (packages.length > shown.length) {
      card.append(el("p", "more", `+${packages.length - shown.length} more packages`));
    }

    if (warnings.length > 0) {
      card.append(el("h3", null, "Plan warnings"));
      const warningList = el("div", "plan-warnings");
      for (const warning of warnings) {
        warningList.append(
          el("p", "plan-warning", `${warning.code}: ${warning.message}`),
        );
      }
      card.append(warningList);
    }

    els.plan.replaceChildren(card);
    setMeta(
      els.planMeta,
      `${packages.length} packages · ${estimates.image_mb ?? "?"} MB · ${estimates.build_minutes ?? "?"} min`,
    );
    setStatus(
      `Planned ${plan.spec || ""} · ${packages.length} packages, ${estimates.image_mb ?? "?"} MB, ${estimates.build_minutes ?? "?"} min`,
      "ok",
    );
  }

  /* --------------------------------------------------------------- inspect UI */

  function renderLayers(layers, path) {
    const container = els.layers;
    container.replaceChildren();

    if (!Array.isArray(layers) || layers.length === 0) {
      container.append(el("p", "empty", "No layers were returned for this spec."));
      setMeta(els.layersMeta, `declared view · 0 layers · ${path}`);
      return;
    }

    layers.forEach((layer, index) => {
      const card = el("article", "layer-card");
      if (layer.id) card.dataset.layer = layer.id;

      const head = el("div", "layer-head");
      head.append(
        el("span", "layer-index", String(index + 1).padStart(2, "0")),
        el("h3", null, layer.title || layer.id || "Layer"),
      );
      if (typeof layer.estimated_mb === "number") {
        head.append(el("span", "layer-est", `${layer.estimated_mb} MB`));
      }

      const list = el("ul", "layer-items");
      const items = Array.isArray(layer.items) ? layer.items : [];
      if (items.length === 0) {
        list.append(el("li", "layer-empty", "no items"));
      }
      for (const item of items) {
        const text = String(item);
        list.append(el("li", /^\+\d+ more$/.test(text) ? "layer-more" : null, text));
      }

      card.append(head, list);
      container.append(card);
    });

    setMeta(els.layersMeta, `declared view · ${layers.length} layers · ${path}`);
  }

  function renderPlanSummary(summary) {
    const card = el("div", "plan-card");
    const modules = Array.isArray(summary.modules) ? summary.modules : [];

    const grid = el("div", "stat-grid");
    grid.append(
      stat(summary.packages ?? 0, "packages"),
      stat(`${summary.image_mb ?? "?"} MB`, "image"),
      stat(`${summary.build_minutes ?? "?"} min`, "build"),
      stat(modules.length, "modules"),
    );
    card.append(grid);

    card.append(el("h3", null, "Resolved modules"));
    const moduleList = el("div", "chips");
    if (modules.length === 0) {
      moduleList.append(el("span", "empty-inline", "none"));
    }
    for (const id of modules) {
      moduleList.append(el("span", "chip", id));
    }
    card.append(moduleList);

    els.plan.replaceChildren(card);
    setMeta(
      els.planMeta,
      `${summary.packages ?? 0} packages · ${summary.image_mb ?? "?"} MB · ${summary.build_minutes ?? "?"} min`,
    );
  }

  function renderDiff(diff) {
    const container = els.diff;
    container.replaceChildren();
    const items = Array.isArray(diff) ? diff : [];
    const resolved = items.filter((item) => item.kind === "resolved").length;
    const warnings = items.filter((item) => item.kind === "warning").length;

    if (items.length === 0) {
      container.append(el("p", "empty", "No resolved mappings or warnings."));
    }
    for (const item of items) {
      const kind = item.kind === "warning" ? "warning" : "resolved";
      const row = el("div", `diff-item ${kind}`);
      row.append(
        el("span", `diff-kind ${kind}`, kind),
        el("span", "diff-text", item.text || ""),
      );
      container.append(row);
    }

    setMeta(els.diffMeta, `${resolved} resolved · ${warnings} warning(s)`);
  }

  function renderInspectError(error, path) {
    const message = formatError(error);

    const notice = el("div", "inspect-error");
    notice.append(el("strong", null, "Inspect failed"), el("p", null, message));
    els.layers.replaceChildren(notice);
    setMeta(els.layersMeta, `declared view · failed · ${path}`);

    els.plan.replaceChildren(
      el("p", "empty", "No plan summary: the spec could not be resolved."),
    );
    setMeta(els.planMeta, "inspect failed");

    els.diff.replaceChildren(el("p", "empty", message));
    setMeta(els.diffMeta, "inspect failed");

    setStatus(`Inspect failed: ${message}`, "error");
  }

  function renderInspect(result, path) {
    const layers = Array.isArray(result.layers) ? result.layers : [];
    const summary = result.plan || {};
    renderLayers(layers, path);
    renderPlanSummary(summary);
    renderDiff(result.diff);

    setStatus(
      `Inspected ${path} · ${layers.length} layers · ${summary.packages ?? 0} packages · ${summary.image_mb ?? "?"} MB`,
      "ok",
    );
  }

  /* ---------------------------------------------------------------- build UI */

  function setBuildBadge(state, exitCode) {
    const labels = {
      idle: "idle",
      starting: "starting",
      running: "running",
      exited: "exited",
      failed: "failed",
      cancelled: "cancelled",
      error: "error",
    };
    const label = labels[state] || state;
    if (els.buildBadge.textContent !== label) {
      els.buildBadge.textContent = label;
    }
    els.buildBadge.className = `build-badge ${state}`;
    const exitText =
      state === "idle" || state === "starting" || state === "running"
        ? ""
        : exitCode === null || exitCode === undefined
          ? "exit —"
          : `exit ${exitCode}`;
    if (els.buildExit.textContent !== exitText) {
      els.buildExit.textContent = exitText;
      els.buildExit.title = exitText;
    }
  }

  function renderBuildLog(text) {
    const content = text && text.length > 0 ? text : "(no output yet)";
    if (els.buildLog.textContent === content) return;
    els.buildLog.textContent = content;
    // The log panel follows the builder output until the user starts another
    // build or scrolls away.
    els.buildLog.scrollTop = els.buildLog.scrollHeight;
  }

  function lastMeaningfulLine(text) {
    const lines = String(text || "")
      .split("\n")
      .map((line) => line.trim())
      .filter(Boolean);
    return lines.length > 0 ? lines[lines.length - 1] : "";
  }

  function setBuildMeta(status) {
    const parts = [];
    if (activeBuild) parts.push(`id ${activeBuild.id}`);
    if (status && status.started_at) parts.push(`started ${status.started_at}`);
    if (status && status.finished_at) parts.push(`finished ${status.finished_at}`);
    setMeta(els.buildMeta, parts.length > 0 ? parts.join(" · ") : "no build yet");
  }

  function announceBuildResult(status, log) {
    const exit =
      status.exit_code === null || status.exit_code === undefined
        ? "no exit code"
        : `exit ${status.exit_code}`;

    if (status.state === "exited" && status.exit_code === 0) {
      setStatus(`Build exited 0 · ${activeBuild ? activeBuild.log_path : ""}`, "ok");
      return;
    }
    if (status.state === "cancelled") {
      setStatus("Build cancelled", "warn");
      return;
    }
    if (status.state === "failed") {
      const tail = lastMeaningfulLine(log) || "(build log is empty)";
      setStatus(`Build failed · ${exit} · ${tail}`, "error");
      return;
    }
    setStatus(`Build ${status.state} · ${exit}`, status.state === "exited" ? "ok" : "warn");
  }

  function stopPolling() {
    // Invalidates an in-flight poll so a slow response from a cancelled or
    // replaced build cannot overwrite the current badge.
    pollGeneration += 1;
    if (pollTimer !== null) {
      clearInterval(pollTimer);
      pollTimer = null;
    }
  }

  async function pollBuild() {
    if (!invoke || !activeBuild) return;
    const build = activeBuild;
    const generation = pollGeneration;

    try {
      const status = await invoke("get_build", { id: build.id });
      const log = await invoke("get_build_log", {
        id: build.id,
        tail_lines: BUILD_LOG_TAIL_LINES,
      });

      if (
        generation !== pollGeneration ||
        !activeBuild ||
        activeBuild.id !== build.id
      ) {
        return;
      }

      renderBuildLog(log);
      setBuildMeta(status);

      if (status.state === "running") {
        setBuildBadge("running", null);
        return;
      }

      stopPolling();
      setBuildRunning(false);
      setBuildBadge(status.state, status.exit_code);
      announceBuildResult(status, log);
    } catch (error) {
      if (generation !== pollGeneration) return;
      // A lost backend must stop the timer and stay visible, not spin forever.
      stopPolling();
      setBuildRunning(false);
      setBuildBadge("error", null);
      setMeta(els.buildMeta, "status unavailable");
      els.buildLog.textContent += `\n[sysemble] polling failed: ${formatError(error)}`;
      els.buildLog.scrollTop = els.buildLog.scrollHeight;
      setStatus(`Build status failed: ${formatError(error)}`, "error");
    }
  }

  async function startBuild(mode) {
    if (!invoke) return;

    const specPath = els.path.value.trim();
    const outDir = els.outDir.value.trim();
    if (!specPath) {
      setStatus("Enter a spec path first.", "error");
      els.path.focus();
      return;
    }
    if (!outDir) {
      setStatus("Enter an output directory first.", "error");
      els.outDir.focus();
      return;
    }
    if (mode === "execute" && !engineAvailable) {
      setStatus(`Build unavailable — ${engineReason || "engine not ready"}`, "error");
      return;
    }

    stopPolling();
    activeBuild = null;
    setBuildRunning(true);
    setBuildBadge("starting", null);
    setMeta(els.buildMeta, "starting…");
    els.buildLog.textContent = `Starting ${mode} build…`;
    setStatus(`${mode === "execute" ? "Build" : "Dry run"} starting…`, "busy");

    try {
      const started = await invoke("start_build", {
        spec_path: specPath,
        out_dir: outDir,
        mode,
      });
      activeBuild = started;
      setBuildBadge("running", null);
      setBuildMeta(null);
      setStatus(`Build running · ${mode} · ${outDir}`, "busy");

      await pollBuild();
      if (buildRunning) {
        pollTimer = setInterval(pollBuild, BUILD_POLL_INTERVAL_MS);
      }
    } catch (error) {
      const message = formatError(error);
      setBuildRunning(false);
      setBuildBadge("error", null);
      setMeta(els.buildMeta, "start failed");
      els.buildLog.textContent = `Could not start the build.\n\n${message}`;
      els.buildLog.scrollTop = 0;
      setStatus(`Build failed to start: ${message}`, "error");
    }
  }

  async function cancelBuild() {
    if (!invoke || !activeBuild || !buildRunning) return;

    els.cancel.disabled = true;
    setStatus("Cancelling build…", "busy");
    try {
      await invoke("cancel_build", { id: activeBuild.id });
      setBuildBadge("cancelled", null);
      setStatus("Build cancelled", "warn");
      stopPolling();
      await pollBuild();
    } catch (error) {
      setStatus(`Cancel failed: ${formatError(error)}`, "error");
      refreshControls();
    }
  }


  /* ------------------------------------------------------------ runtime host */

  const OWNER_LABELS = { agent: "Agent", user: "You", agent_to_user: "Handing over" };
  const POLL_INTERVAL_MS = 1500;

  let dashboardBusy = false;
  let dashboardTimer = null;
  let quitListening = false;

  function stateLabel(state) {
    return String(state || "unknown").replace(/_/g, " ");
  }

  function ownerLabel(owner) {
    return OWNER_LABELS[owner] || String(owner || "unknown");
  }

  function isActiveState(state) {
    return state !== "stopped" && state !== "failed";
  }

  function formatTimestamp(value) {
    if (!value) return "—";
    const date = new Date(value);
    if (Number.isNaN(date.getTime())) return String(value);
    return `${date.toLocaleDateString([], { month: "short", day: "numeric" })} ${date.toLocaleTimeString([], { hour12: false })}`;
  }

  function dataTable(headers, rows) {
    const node = el("table", "data-table");
    const head = el("thead");
    const headRow = el("tr");
    for (const header of headers) headRow.append(el("th", null, header));
    head.append(headRow);
    node.append(head);
    const body = el("tbody");
    for (const row of rows) {
      const bodyRow = el("tr");
      for (const cell of row) {
        bodyRow.append(cell instanceof Node ? cell : el("td", null, cell));
      }
      body.append(bodyRow);
    }
    node.append(body);
    return node;
  }

  function actionButton(label, env, action, disabled, title) {
    const button = el("button", "button small", label);
    button.type = "button";
    button.dataset.env = env;
    button.dataset.action = action;
    button.disabled = Boolean(disabled);
    if (title) button.title = title;
    return button;
  }

  function ownerBadge(owner) {
    const badge = el("span", `owner-badge ${owner || "agent"}`, ownerLabel(owner));
    if (owner === "user") {
      badge.title = "You control this workspace; agent requests get SYSEMBLE_USER_IN_CONTROL";
    }
    return badge;
  }

  function stateBadge(state, paused) {
    const badge = el("span", `state-badge ${state || "unknown"}`, stateLabel(state));
    if (paused) badge.append(el("span", "state-extra", "paused"));
    return badge;
  }

  function showActionError(error) {
    if (!error) return;
    const code = typeof error === "object" && error.code ? error.code : "";
    const message =
      typeof error === "string"
        ? error
        : error && typeof error.message === "string"
          ? error.message
          : JSON.stringify(error);
    const next =
      typeof error === "object" && error && typeof error.next === "string" ? error.next : "";
    els.actionError.textContent = code ? `${code}: ${message}` : message;
    els.actionError.title = next;
    els.actionError.hidden = false;
  }

  function clearActionError() {
    els.actionError.hidden = true;
    els.actionError.textContent = "";
  }

  function renderRuntime(runtime, snapshot) {
    const missing = Array.isArray(runtime.missing) ? runtime.missing : [];
    const ready = runtime.ready === true;
    if (!ready) {
      els.runtimePill.textContent = "Runtime: starting — restoring the inventory";
      els.runtimePill.className = "runtime-pill pending";
    } else if (missing.length > 0) {
      els.runtimePill.textContent = `Runtime: ready — ${missing.length} component(s) missing`;
      els.runtimePill.className = "runtime-pill warn";
    } else {
      els.runtimePill.textContent = "Runtime: ready";
      els.runtimePill.className = "runtime-pill ok";
    }
    els.runtimePill.title = runtime.socket || "";

    const facts = els.runtimeFacts;
    facts.replaceChildren();
    appendFact(facts, "Ready", ready ? "yes" : "no (recovery inventory)");
    appendFact(facts, "Socket", runtime.socket || "—");
    appendFact(facts, "Home", runtime.home || "—");
    appendFact(facts, "Version", runtime.app_version || "—");
    appendFact(facts, "Launch", runtime.background ? "background (menu bar only)" : "window");
    els.runtimeMeta.textContent = ready ? "ready" : "starting";

    const problems = [];
    const components = Array.isArray(runtime.components) ? runtime.components : [];
    for (const component of components) {
      const row = el("div", `component ${component.found ? "found" : "missing"}`);
      row.append(
        el("span", "component-name", component.found ? "✓" : "✗"),
        el("span", "component-kind", String(component.kind || "component")),
        el("code", "component-path", component.path || "—"),
      );
      row.title = component.detail || "";
      if (!component.found) {
        const detail = el("div", "component-detail", component.detail || "not found");
        row.append(detail);
      }
      problems.push(row);
    }
    const seen = new Set();
    for (const error of Array.isArray(snapshot.errors) ? snapshot.errors : []) {
      const key = `${error.method}|${error.code}|${error.message}`;
      if (seen.has(key)) continue;
      seen.add(key);
      const row = el("div", "component error");
      row.append(
        el("span", "component-kind", `${error.method || "runtime"}: ${error.code || "error"}`),
        el("span", "component-detail", error.message || ""),
      );
      if (error.next) row.title = error.next;
      problems.push(row);
    }
    els.runtimeProblems.replaceChildren(...problems);
    els.runtimeProblems.hidden = problems.length === 0;
  }

  function renderSetup(snapshot) {
    const setup = snapshot.setup || {};
    const image = setup.image || null;
    const provision = setup.provision || {};
    const rows = [];
    let needsAttention = false;

    if (image) {
      const row = el("div", "setup-row");
      const status = String(image.status || "unknown");
      row.append(el("span", "setup-label", "Base image"));
      const badge = el("span", `state-badge ${status === "failed" || status === "unavailable" ? "failed" : status === "installing" ? "running" : "ready"}`, status);
      row.append(badge);
      const detail = el("span", "setup-detail", "");
      if (image.status === "installing") {
        detail.textContent = `${image.phase || "installing"} · ${image.percent || 0}%`;
      } else if (image.status === "ready" || image.status === "installed") {
        detail.textContent = image.path || image.version || "";
      } else {
        detail.textContent = image.error || "not available";
        needsAttention = true;
      }
      row.append(detail);
      if (image.status === "installing") {
        const progress = el("progress", "setup-progress");
        progress.max = 100;
        progress.value = image.percent || 0;
        row.append(progress);
      }
      rows.push(row);
      if (image.status === "installing") {
        els.runtimePill.textContent = `Runtime: ready — installing the base image (${image.percent || 0}%)`;
        els.runtimePill.className = "runtime-pill warn";
      }
    } else {
      rows.push(el("p", "empty", "No image installer state yet."));
    }

    if (provision.cli_link) {
      const link = provision.cli_link;
      const row = el("div", "setup-row");
      row.append(el("span", "setup-label", "CLI link"));
      const ok = link.status === "created" || link.status === "updated" || link.status === "unchanged";
      row.append(el("span", `state-badge ${ok ? "ready" : link.status === "user_owned" ? "stopped" : "failed"}`, link.status));
      row.append(el("span", "setup-detail", link.path || ""));
      if (link.message) row.title = link.message;
      rows.push(row);
      if (link.status === "user_owned" || link.status === "error") needsAttention = true;
    }

    for (const skill of Array.isArray(provision.skills) ? provision.skills : []) {
      const row = el("div", "setup-row");
      row.append(el("span", "setup-label", `Skill · ${skill.id}`));
      const ok = skill.status === "installed" || skill.status === "updated" || skill.status === "unchanged";
      row.append(el("span", `state-badge ${ok ? "ready" : skill.status === "user_owned" || skill.status === "missing_parent" ? "stopped" : "failed"}`, skill.status));
      row.append(el("span", "setup-detail", skill.target || ""));
      if (skill.message) row.title = skill.message;
      rows.push(row);
      if (!ok && skill.status !== "missing_parent") needsAttention = true;
    }

    if (provision.path_hint) {
      const hint = el("div", "setup-hint");
      hint.append(el("span", "setup-label", "PATH"));
      hint.append(el("code", null, provision.path_hint));
      rows.push(hint);
    }
    if (provision.error) {
      rows.push(el("div", "component error", provision.error));
      needsAttention = true;
    }

    if (setup.bundle) {
      rows.push(el("div", "setup-detail", `installer payload: ${setup.bundle}`));
    }
    if (rows.length === 0) rows.push(el("p", "empty", "No setup work published yet."));
    els.setup.replaceChildren(...rows);
    els.setupMeta.textContent = needsAttention ? "needs attention" : "ok";
  }

  function renderStations(snapshot) {
    const stations = Array.isArray(snapshot.stations) ? snapshot.stations : [];
    els.stations.replaceChildren();
    if (stations.length === 0) {
      els.stations.append(
        el(
          "p",
          "empty",
          "No workspaces. Agents create them with `sysemble env up`; the list refreshes every 1.5 s.",
        ),
      );
      els.stationsMeta.textContent = "none";
    } else {
      const rows = stations.map((view) => {
        const item = view.list || {};
        const status = view.status || null;
        const paused = Boolean(status && status.helper && status.helper.paused);
        const address = item.address || (status && status.address) || "—";
        const control = el("td");
        control.append(ownerBadge(item.owner));
        if (view.status_error) {
          const error = el(
            "div",
            "cell-error",
            `${view.status_error.code || "error"}: ${view.status_error.message || ""}`,
          );
          if (view.status_error.next) error.title = view.status_error.next;
          control.append(error);
        }
        if (status && Array.isArray(status.warnings)) {
          for (const warning of status.warnings) {
            control.append(el("div", "cell-warning", warning));
          }
        }
        const actions = el("td", "actions-cell");
        actions.append(
          actionButton(
            "Take over",
            item.name,
            "takeover",
            item.owner === "user",
            "Use the workspace as the user; agent commands are rejected until you hand back",
          ),
          actionButton(
            "Hand back",
            item.name,
            "handback",
            item.owner === "agent",
            "Return control to the agent",
          ),
          actionButton(
            "Stop",
            item.name,
            "down",
            !isActiveState(item.state),
            "Shut the workspace down (normal guest shutdown)",
          ),
        );
        return [
          el("td", "mono", item.name || "—"),
          el("td", null, ""),
          el("td", "mono", address),
          el("td", null, `${item.memory_mb || 0} MiB`),
          el("td", "mono", item.session || "—"),
          control,
          actions,
        ].map((cell, index) => {
          if (index === 1) {
            cell.append(stateBadge(item.state, paused));
          }
          return cell;
        });
      });
      els.stations.append(
        dataTable(
          ["Name", "State", "Address", "Memory", "Session", "Control", "Actions"],
          rows,
        ),
      );
      els.stationsMeta.textContent = `${stations.length} workspace(s)`;
    }

    const stationWarnings = Array.isArray(snapshot.station_warnings)
      ? snapshot.station_warnings
      : [];
    if (stationWarnings.length > 0) {
      const warningBox = el("div", "plan-warnings");
      warningBox.append(el("h3", null, "Runtime warnings"));
      for (const warning of stationWarnings) warningBox.append(el("p", null, warning));
      els.stations.append(warningBox);
    }

    const controlled = stations.filter(
      (view) => view.list && (view.list.owner === "user" || view.list.owner === "agent_to_user"),
    );
    if (controlled.length === 0) {
      els.takeoverBanner.hidden = true;
      els.takeoverBanner.textContent = "";
    } else {
      const names = controlled.map((view) => view.list.name).join(", ");
      els.takeoverBanner.textContent = `You are in control of ${names}. Agent requests on those workspaces are rejected with SYSEMBLE_USER_IN_CONTROL until you hand control back.`;
      els.takeoverBanner.hidden = false;
    }
  }

  function renderJobs(snapshot) {
    const jobs = Array.isArray(snapshot.jobs) ? snapshot.jobs : [];
    els.jobs.replaceChildren();
    if (jobs.length === 0) {
      els.jobs.append(el("p", "empty", "No background jobs."));
      els.jobsMeta.textContent = "none";
      return;
    }
    const rows = jobs.map((job) => {
      const actions = el("td", "actions-cell");
      if (job.state === "queued" || job.state === "running") {
        const button = el("button", "button small danger", "Cancel");
        button.type = "button";
        button.dataset.job = job.job;
        actions.append(button);
      }
      const state = el("td");
      state.append(el("span", `state-badge ${job.state || "unknown"}`, stateLabel(job.state)));
      return [
        el("td", "mono", job.job || "—"),
        el("td", "mono", job.env || "—"),
        el("td", null, job.kind || "—"),
        state,
        el("td", null, formatTimestamp(job.created_at)),
        actions,
      ];
    });
    els.jobs.append(dataTable(["Job", "Workspace", "Kind", "State", "Created", ""], rows));
    els.jobsMeta.textContent = `${jobs.length} job(s)`;
  }

  function renderHistory(snapshot) {
    const records = Array.isArray(snapshot.history) ? snapshot.history.slice().reverse() : [];
    els.history.replaceChildren();
    if (records.length === 0) {
      els.history.append(el("p", "empty", "No operations recorded yet."));
      els.historyMeta.textContent = "none";
      return;
    }
    const rows = records.map((record) => {
      const result = el("td");
      const ok = record.result === "ok";
      result.append(el("span", `state-badge ${ok ? "ready" : "failed"}`, record.result || "—"));
      const summary = el("td", "summary-cell", record.summary || "");
      summary.title = record.summary || "";
      return [
        el("td", null, formatTimestamp(record.ts)),
        el("td", null, record.actor || "—"),
        el("td", "mono", record.method || "—"),
        el("td", "mono", record.target || "—"),
        result,
        el("td", null, `${record.duration_ms || 0} ms`),
        summary,
      ];
    });
    els.history.append(
      dataTable(["Time", "Who", "Method", "Target", "Result", "Duration", "Summary"], rows),
    );
    els.historyMeta.textContent = `${records.length} record(s), newest first`;
  }

  function renderQuit(quit) {
    if (!quit) return;
    if (quit.state === "quitting") {
      els.quitModal.hidden = true;
      els.quitStopping.hidden = false;
      return;
    }
    els.quitStopping.hidden = true;
    if (quit.state === "confirming" && quit.plan) {
      els.quitMessage.textContent = quit.plan.message || "";
      els.quitModal.hidden = false;
    } else {
      els.quitModal.hidden = true;
    }
  }

  function renderSnapshot(snapshot) {
    if (!snapshot || typeof snapshot !== "object") return;
    renderRuntime(snapshot.runtime || {}, snapshot);
    renderSetup(snapshot);
    renderStations(snapshot);
    renderJobs(snapshot);
    renderHistory(snapshot);
    renderQuit(snapshot.quit);
  }

  async function refreshDashboard() {
    if (!invoke || dashboardBusy) return;
    dashboardBusy = true;
    try {
      const snapshot = await invoke("runtime_snapshot");
      renderSnapshot(snapshot);
    } catch (error) {
      els.runtimePill.textContent = "Runtime: status unavailable";
      els.runtimePill.className = "runtime-pill error";
      showActionError(error);
    } finally {
      dashboardBusy = false;
    }
  }

  function startDashboard() {
    if (!invoke) {
      els.runtimePill.textContent = "Runtime: Tauri IPC unavailable";
      els.runtimePill.className = "runtime-pill error";
      return;
    }
    refreshDashboard();
    if (dashboardTimer) clearInterval(dashboardTimer);
    dashboardTimer = setInterval(refreshDashboard, POLL_INTERVAL_MS);
    if (!listen || quitListening) return;
    quitListening = true;
    listen("quit-requested", (event) => {
      if (event && event.payload) renderQuit({ state: "confirming", plan: event.payload });
    }).catch(() => {});
    listen("quit-stopping", () => {
      els.quitModal.hidden = true;
      els.quitStopping.hidden = false;
    }).catch(() => {});
  }

  function stopDashboard() {
    if (dashboardTimer) clearInterval(dashboardTimer);
    dashboardTimer = null;
  }

  let builderStarted = false;

  function ensureBuilderStarted() {
    if (builderStarted || !invoke) return;
    builderStarted = true;
    refreshHostState();
    action(inspectSpec);
  }

  function selectPage(name) {
    const builder = name === "builder";
    els.pageStations.hidden = builder;
    els.pageBuilder.hidden = !builder;
    els.tabStations.classList.toggle("active", !builder);
    els.tabBuilder.classList.toggle("active", builder);
    els.tabStations.setAttribute("aria-selected", String(!builder));
    els.tabBuilder.setAttribute("aria-selected", String(builder));
    if (builder) ensureBuilderStarted();
  }

  async function runStationAction(env, action) {
    if (!invoke) return;
    clearActionError();
    const verbs = { takeover: "Taking over", handback: "Handing back", down: "Stopping" };
    setStatus(`${verbs[action] || action} ${env}…`, "busy");
    try {
      const result = await invoke("station_action", { env, action });
      if (!result || result.ok !== true) {
        showActionError((result && result.error) || "the runtime rejected the request");
        setStatus(`${verbs[action] || action} ${env} failed`, "error");
      } else {
        setStatus(`${verbs[action] || action} ${env}`, "ok");
      }
    } catch (error) {
      showActionError(error);
      setStatus(`${verbs[action] || action} ${env} failed`, "error");
    } finally {
      await refreshDashboard();
    }
  }

  async function cancelJob(job) {
    if (!invoke) return;
    clearActionError();
    setStatus(`Cancelling ${job}…`, "busy");
    try {
      const result = await invoke("job_cancel", { job });
      if (!result || result.ok !== true) {
        showActionError((result && result.error) || "the runtime rejected the cancellation");
        setStatus(`Cancel ${job} failed`, "error");
      } else {
        setStatus(`Cancelled ${job}`, "ok");
      }
    } catch (error) {
      showActionError(error);
      setStatus(`Cancel ${job} failed`, "error");
    } finally {
      await refreshDashboard();
    }
  }

  async function confirmQuit() {
    if (!invoke) return;
    els.quitConfirm.disabled = true;
    els.quitCancel.disabled = true;
    try {
      const quitting = await invoke("confirm_quit");
      if (quitting) {
        els.quitModal.hidden = true;
        els.quitStopping.hidden = false;
      } else {
        els.quitModal.hidden = true;
        els.quitConfirm.disabled = false;
        els.quitCancel.disabled = false;
      }
      await refreshDashboard();
    } catch (error) {
      showActionError(error);
      els.quitConfirm.disabled = false;
      els.quitCancel.disabled = false;
    }
  }

  async function cancelQuit() {
    if (!invoke) return;
    try {
      await invoke("cancel_quit");
    } catch (error) {
      showActionError(error);
    }
    els.quitModal.hidden = true;
    els.quitConfirm.disabled = false;
    els.quitCancel.disabled = false;
    setStatus("Quit cancelled", "warn");
    await refreshDashboard();
  }

  els.tabStations.addEventListener("click", () => selectPage("stations"));
  els.tabBuilder.addEventListener("click", () => selectPage("builder"));
  els.quitCancel.addEventListener("click", cancelQuit);
  els.quitConfirm.addEventListener("click", confirmQuit);

  els.stations.addEventListener("click", (event) => {
    const button = event.target.closest("button[data-action]");
    if (!button || button.disabled) return;
    runStationAction(button.dataset.env, button.dataset.action);
  });

  els.jobs.addEventListener("click", (event) => {
    const button = event.target.closest("button[data-job]");
    if (!button || button.disabled) return;
    cancelJob(button.dataset.job);
  });

  window.addEventListener("beforeunload", stopDashboard);

  /* ----------------------------------------------------------------- actions */

  async function action(run) {
    if (!invoke) return;

    const path = els.path.value.trim();
    if (!path) {
      setStatus("Enter a spec path first.", "error");
      els.path.focus();
      return;
    }

    setBusy(true);
    try {
      await run(path);
    } catch (error) {
      setStatus(formatError(error), "error");
    } finally {
      setBusy(false);
    }
  }

  async function loadSpec(path) {
    setStatus(`Loading ${path}…`, "busy");
    const text = await invoke("read_spec", { path });
    renderSource(text, path);
    await inspectSpec(path);
  }

  async function validateSpec(path) {
    setStatus(`Validating ${path}…`, "busy");
    const diagnostics = await invoke("validate", { path });
    renderDiagnostics(diagnostics, path);
  }

  async function planSpec(path) {
    setStatus(`Planning ${path}…`, "busy");
    const plan = await invoke("plan", { path });
    renderPlan(plan);
  }

  async function inspectSpec(path) {
    setStatus(`Inspecting ${path}…`, "busy");
    try {
      const result = await invoke("inspect", { path });
      renderInspect(result || {}, path);
    } catch (error) {
      renderInspectError(error, path);
    }
  }

  els.load.addEventListener("click", () => action(loadSpec));
  els.validate.addEventListener("click", () => action(validateSpec));
  els.planButton.addEventListener("click", () => action(planSpec));
  els.inspectButton.addEventListener("click", () => action(inspectSpec));
  els.dryRun.addEventListener("click", () => startBuild("dry-run"));
  els.build.addEventListener("click", () => startBuild("execute"));
  els.cancel.addEventListener("click", cancelBuild);
  els.installButton.addEventListener("click", installEngine);

  els.path.addEventListener("keydown", (event) => {
    if (event.key === "Enter") {
      event.preventDefault();
      action(validateSpec);
    }
  });

  window.addEventListener("beforeunload", stopPolling);

  selectPage("stations");

  if (!invoke) {
    els.bridgeWarning.hidden = false;
    engineAvailable = false;
    engineReason = "Tauri IPC unavailable (browser preview)";
    els.engine.textContent = `Engine unavailable — ${engineReason}`;
    els.engine.className = "engine error";
    els.engine.title = engineReason;
    els.runtimePill.textContent = "Runtime: preview mode";
    els.runtimePill.className = "runtime-pill warn";
    els.stations.replaceChildren(el("p", "empty", "Preview mode — launch the app to see workspaces."));
    els.jobs.replaceChildren(el("p", "empty", "Preview mode."));
    els.history.replaceChildren(el("p", "empty", "Preview mode."));
    setBusy(false);
    setStatus("Browser preview — Tauri IPC unavailable", "warn");
  } else {
    setBusy(false);
    setStatus("Ready", "idle");
    startDashboard();
  }

  setBuildBadge("idle", null);
  setBuildMeta(null);

  if (invoke) {
    // The Reference builder is a secondary view. Its first action reads the
    // repository spec and probes the host engine, so defer both until the tab
    // is opened: a background launch must not block on a file read (macOS can
    // hold an app launched by LaunchServices on a Documents/Desktop privacy
    // prompt, which would also block the quit path on the main thread).
    els.engine.textContent = "Engine: open the Reference builder to check";
    els.engine.className = "engine pending";
    els.engine.title = "Engine detection runs when the Reference builder tab is opened";
  }
})();
