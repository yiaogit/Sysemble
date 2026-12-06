// The main window: To do, Workspaces, Progress, History, Settings & health.
//
// Everything shown here is derived from one `runtime_snapshot` call, polled
// every 1.5 s; the Progress view adds a `tree_snapshot` call, made only while
// that view is open. The order of the views is the order of the questions a person
// has: what needs me, how are things now, what happened. Identifiers, paths
// and error codes stay behind "Details"; states are sentences.
//
// The reference builder lives in builder.js and starts only when opened.
(() => {
  "use strict";

  const I = window.I18N;
  const t = I.t;
  const logic = window.SysembleLogic;

  const tauri = window.__TAURI__;
  let invoke =
    tauri && tauri.core && typeof tauri.core.invoke === "function"
      ? tauri.core.invoke.bind(tauri.core)
      : null;
  const listen =
    tauri && tauri.event && typeof tauri.event.listen === "function"
      ? tauri.event.listen.bind(tauri.event)
      : null;

  const POLL_INTERVAL_MS = 1500;
  const LIST_LIMIT = 7;
  const LOG_FIRST = LIST_LIMIT;
  const LOG_PAGE = 20;
  const STOP_CONFIRM_MS = 4000;
  const DAY_MS = 86400000;
  const TREE_FIRST = 3; // trees shown before "show more"
  const TREE_VERDICTS = 5; // verdict lines in a checkpoint's detail
  const VIEWS = ["inbox", "stations", "tree", "log", "settings", "builder"];
  const ACTIVE_JOB = new Set(["queued", "running"]);
  const LINK_OK = new Set(["created", "updated", "unchanged"]);
  const SKILL_OK = new Set(["installed", "updated", "unchanged", "missing_parent"]);

  const $ = (id) => document.getElementById(id);

  const ui = {
    view: "inbox",
    selected: null,
    treeNode: null, // id of the checkpoint whose detail is shown
    treeFull: new Set(), // trees drawn whole, by the workspace they were asked by
    treeAll: false,
    logFilter: "all",
    logShown: LOG_FIRST,
    inboxAll: false,
    healthOpen: false,
    pending: null, // { env, action } while a station action runs
    stopArmed: null, // station name whose Stop awaits a second click
    openDetails: new Set(),
    dismissed: loadDismissed(),
  };
  let snapshot = null;
  let trees = null; // the last `tree_snapshot`; null until the Progress view was opened
  let lastSignature = "";
  let polling = false;
  let stale = false; // the last snapshot read failed
  let stopTimer = null;
  let toastTimer = null;

  /* ---------------------------------------------------------------- helpers */

  // h("div", { class: "x", text: "…", onclick }, child, …): build DOM without
  // ever parsing strings as markup; runtime text only reaches textContent.
  function h(tag, props, ...children) {
    const node = document.createElement(tag);
    if (props) {
      for (const [key, value] of Object.entries(props)) {
        if (value === undefined || value === null || value === false) continue;
        if (key === "class") node.className = value;
        else if (key === "text") node.textContent = value;
        else if (key.startsWith("on")) node.addEventListener(key.slice(2), value);
        else if (key === "disabled" || key === "hidden" || key === "open") node[key] = Boolean(value);
        else node.setAttribute(key, value === true ? "" : String(value));
      }
    }
    for (const child of children) {
      if (child === undefined || child === null || child === false) continue;
      node.append(child);
    }
    return node;
  }

  function icon(name, extra) {
    const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
    svg.setAttribute("class", `icon${extra ? ` ${extra}` : ""}`);
    svg.setAttribute("aria-hidden", "true");
    const use = document.createElementNS("http://www.w3.org/2000/svg", "use");
    use.setAttribute("href", `#i-${name}`);
    svg.append(use);
    return svg;
  }

  function list(value) {
    return Array.isArray(value) ? value : [];
  }

  function loadDismissed() {
    try {
      return new Set(JSON.parse(I.stored("sysemble.dismissed") || "[]"));
    } catch {
      return new Set();
    }
  }

  function dismiss(id) {
    ui.dismissed.add(id);
    I.store("sysemble.dismissed", JSON.stringify([...ui.dismissed].slice(-200)));
    render(true);
  }

  // A <details> that stays open across re-renders.
  function details(key, summary, ...children) {
    const node = h("details", { open: ui.openDetails.has(key) }, summary, ...children);
    node.addEventListener("toggle", () => {
      if (node.open) ui.openDetails.add(key);
      else ui.openDetails.delete(key);
    });
    return node;
  }

  function facts(pairs) {
    const node = h("dl", { class: "facts" });
    for (const [term, value] of pairs) {
      if (value === undefined || value === null || value === "") continue;
      node.append(h("dt", { text: term }), h("dd", { text: String(value) }));
    }
    return node;
  }

  /* ----------------------------------------------------- reading a snapshot */

  function stateOf(view) {
    return (view.list && view.list.state) || "stopped";
  }

  function isLive(view) {
    const state = stateOf(view);
    return state !== "stopped" && state !== "failed" && state !== "archived";
  }

  function isPaused(view) {
    return Boolean(view.status && view.status.helper && view.status.helper.paused);
  }

  function stationLine(view) {
    const state = stateOf(view);
    const parts = [t(isPaused(view) && state === "ready" ? "state.paused" : `state.${state}`)];
    if (isLive(view)) parts.push(t(`owner.${view.list.owner || "agent"}`));
    return parts.join(" · ");
  }

  function userControls(view) {
    const owner = view.list && view.list.owner;
    return isLive(view) && (owner === "user" || owner === "agent_to_user");
  }

  // When the user took the workspace over, from the operation history.
  function takeoverSince(snap, name) {
    const records = list(snap.history);
    for (let index = records.length - 1; index >= 0; index -= 1) {
      const record = records[index];
      if (record.target !== name || record.result !== "ok") continue;
      if (record.method === "env.takeover") return record.ts;
      if (record.method === "env.handback") return null;
    }
    return null;
  }

  // One guide is just "Agent guide"; its id is shown only to tell several apart.
  function skillName(provision, skill) {
    return list(provision.skills).length > 1 ? t("check.skill.named", { id: skill.id }) : t("check.skill");
  }

  function setupProblems(snap) {
    const problems = [];
    const runtime = snap.runtime || {};
    for (const component of list(runtime.missing)) {
      problems.push({
        key: `component:${component.kind}`,
        name: t(`check.${component.kind}`),
        value: t("check.missing"),
        path: component.detail || component.path,
      });
    }
    const setup = snap.setup || {};
    const image = setup.image;
    if (image && (image.status === "failed" || image.status === "unavailable")) {
      problems.push({ key: "image", name: t("check.image"), value: t("check.failed"), path: image.error });
    }
    const provision = setup.provision || {};
    const link = provision.cli_link;
    if (link && link.status === "error") {
      problems.push({ key: "cli", name: t("check.cli"), value: t("check.failed"), path: link.message });
    }
    for (const skill of list(provision.skills)) {
      if (skill.status === "error") {
        problems.push({
          key: `skill:${skill.id}`,
          name: skillName(provision, skill),
          value: t("check.failed"),
          path: skill.message,
        });
      }
    }
    return problems;
  }

  function installing(snap) {
    const image = snap.setup && snap.setup.image;
    return image && image.status === "installing" ? image : null;
  }

  // What needs the person, most urgent first. Pure: snapshot in, items out.
  function deriveInbox(snap, dismissed, now) {
    const items = [];
    const seen = new Set();
    const push = (item) => {
      if (seen.has(item.id) || (item.dismissable && dismissed.has(item.id))) return;
      seen.add(item.id);
      items.push(item);
    };

    // A failure already shown on its own workspace is not repeated as a
    // general runtime problem.
    const perStation = new Set(
      list(snap.stations)
        .filter((view) => view.status_error)
        .map((view) => `${view.status_error.method}:${view.status_error.code}:${view.status_error.message}`),
    );
    for (const error of list(snap.errors)) {
      if (perStation.has(`${error.method}:${error.code}:${error.message}`)) continue;
      push({
        id: `error:${error.method}:${error.code}`,
        level: "err",
        title: t("inbox.runtime.title"),
        sub: error.message || error.code,
        action: { label: t("inbox.diagnose"), go: "settings" },
      });
    }

    const missing = list(snap.runtime && snap.runtime.missing);
    if (missing.length > 0) {
      push({
        id: "components",
        level: "err",
        title: t("inbox.components.title", { n: missing.length }),
        sub: t("inbox.components.sub"),
        action: { label: t("inbox.diagnose"), go: "settings" },
      });
    }
    const image = snap.setup && snap.setup.image;
    if (image && (image.status === "failed" || image.status === "unavailable")) {
      push({
        id: "image",
        level: "err",
        title: t("inbox.image.title"),
        sub: image.error || "",
        action: { label: t("inbox.diagnose"), go: "settings" },
      });
    }
    const link = snap.setup && snap.setup.provision && snap.setup.provision.cli_link;
    if (link && link.status === "error") {
      push({
        id: "cli",
        level: "err",
        title: t("inbox.cli.title"),
        sub: t("inbox.cli.sub"),
        action: { label: t("inbox.diagnose"), go: "settings" },
      });
    }

    for (const view of list(snap.stations)) {
      const name = view.list.name;
      if (stateOf(view) === "failed") {
        push({
          id: `failed:${name}`,
          level: "err",
          title: t("inbox.failed.title", { name }),
          sub: (view.status_error && view.status_error.message) || t("inbox.failed.sub"),
          action: { label: t("inbox.view"), station: name },
        });
      } else if (view.status_error) {
        push({
          id: `unreadable:${name}`,
          level: "warn",
          title: t("inbox.unreadable.title", { name }),
          sub: view.status_error.message || "",
          action: { label: t("inbox.view"), station: name },
        });
      }
      if (userControls(view)) {
        const since = takeoverSince(snap, name);
        push({
          id: `control:${name}`,
          level: "warn",
          title: t("inbox.control.title", { name }),
          sub:
            t("inbox.control.sub") +
            (since ? ` ${t("inbox.control.since", { when: I.relative(since, now) })}` : ""),
          action: { label: t("action.handback"), run: { env: name, action: "handback" } },
        });
      }
    }

    const troubled = logic.newestFirst(
      list(snap.jobs).filter((job) => job.state === "failed" || job.state === "interrupted"),
    );
    for (const job of troubled) {
      const created = new Date(job.created_at).getTime();
      if (Number.isFinite(created) && now.getTime() - created > DAY_MS) continue;
      push({
        id: `job:${job.job}`,
        level: "err",
        dismissable: true,
        title: job.env
          ? t(job.state === "failed" ? "inbox.job.failed" : "inbox.job.interrupted", { name: job.env })
          : t("inbox.job.noenv"),
        sub: `${jobName(job.kind)} · ${I.relative(job.created_at, now)}`,
        action: job.env ? { label: t("inbox.view"), station: job.env } : null,
      });
    }

    for (const warning of list(snap.station_warnings)) {
      push({
        id: `warning:${warning}`,
        level: "warn",
        dismissable: true,
        title: t("inbox.warning.title"),
        sub: warning,
        action: null,
      });
    }
    return items;
  }

  // Job kinds are machine names; the window says what they are.
  function jobName(kind) {
    return t(String(kind || "").startsWith("env.exec") ? "job.kind.command" : "job.kind.other");
  }

  // Requests the runtime turned down before doing anything. They are shown
  // as "not carried out", not as "failed": nothing was attempted.
  const REFUSED = new Set([
    "SYSEMBLE_USER_IN_CONTROL",
    "SYSEMBLE_APPROVAL_REQUIRED",
    "SYSEMBLE_APPROVAL_DENIED",
    "SYSEMBLE_PROTECTED",
    "SYSEMBLE_BUDGET_EXCEEDED",
    "SYSEMBLE_BUSY",
    "SYSEMBLE_NOT_READY",
    "SYSEMBLE_NOT_FOUND",
    "SYSEMBLE_INVALID_ARGUMENT",
  ]);

  // A record whose result is not "ok" describes an attempt, so it is worded
  // as one ("wanted to…") instead of as something that happened.
  function sentence(record) {
    const who = t(`who.${record.actor || "system"}`);
    const done = !record.result || record.result === "ok";
    const base = `op.${record.method}`;
    const key = done ? base : `${base}.tried`;
    const fallback = done ? "op.other" : "op.other.tried";
    return t(I.has(key) ? key : fallback, {
      who,
      target: record.target || "",
      method: record.method || "",
    }).trim();
  }

  // The short label next to a record that did not end "ok"; null when it did.
  function outcomeLabel(record) {
    if (!record.result || record.result === "ok") return null;
    if (record.result === "SYSEMBLE_USER_IN_CONTROL") return t("log.refused.user");
    return t(REFUSED.has(record.result) ? "log.refused" : "log.failed");
  }

  // A refusal is not a problem to look into (often the user caused it by
  // taking over), so it is shown in the quiet colour, not the alarm one.
  function outcomeClass(record, failedClass) {
    return REFUSED.has(record.result) ? "refused" : failedClass;
  }

  function idleLine(snap) {
    const stations = list(snap.stations);
    if (stations.length === 0) return t("inbox.idle.none");
    const live = stations.filter(isLive);
    if (live.length === 0) return t("inbox.idle.stopped");
    const active = list(snap.jobs).filter((job) => ACTIVE_JOB.has(job.state)).length;
    const names = live.map((view) => view.list.name).join(t("list.sep"));
    return (
      t("inbox.idle.agent", { names }) + (active > 0 ? ` ${t("inbox.idle.jobs", { n: active })}` : "")
    );
  }

  /* -------------------------------------------------------------- rendering */

  function viewHead(title, sub) {
    return h("header", { class: "view-head" }, h("h1", { text: title }), sub ? h("p", { text: sub }) : null);
  }

  function renderShell(snap, inbox) {
    let summary;
    if (!invoke) summary = t("summary.preview");
    else if (!snap || !(snap.runtime && snap.runtime.ready)) summary = t("summary.starting");
    else if (installing(snap)) summary = t("summary.preparing");
    else {
      const running = list(snap.stations).filter(isLive).length;
      summary = running > 0 ? t("summary.running", { n: running }) : t("summary.none");
    }
    $("summary").textContent = summary;

    const count = $("inbox-count");
    count.hidden = inbox.length === 0;
    count.textContent = String(inbox.length);

    const pill = $("health-pill");
    const problems = snap ? setupProblems(snap).length + list(snap.errors).length : 0;
    const ready = Boolean(snap && snap.runtime && snap.runtime.ready);
    pill.textContent = !snap ? "" : t(problems > 0 ? "nav.health.bad" : ready ? "nav.health.ok" : "nav.health.starting");
    pill.className = `pill ${problems > 0 ? "bad" : ready ? "ok" : "muted"}`;

    for (const button of document.querySelectorAll(".nav-item")) {
      const current = button.dataset.view === (ui.view === "builder" ? "settings" : ui.view);
      if (current) button.setAttribute("aria-current", "page");
      else button.removeAttribute("aria-current");
    }
    for (const name of VIEWS) $(`view-${name}`).hidden = name !== ui.view;
    $("preview-note").hidden = Boolean(invoke) || ui.view === "builder";
    $("stale-note").hidden = !stale;
    $("stale-note").textContent = t(snap ? "stale.note" : "stale.first");
  }

  function pathHint(hint) {
    const button = h("button", { class: "button small", type: "button", text: t("copy") });
    button.addEventListener("click", async () => {
      try {
        await window.navigator.clipboard.writeText(hint);
        button.textContent = t("copied");
      } catch {
        // No clipboard access: the line stays selectable.
      }
    });
    return h(
      "div",
      { class: "path-hint" },
      h("div", { text: t("setup.path.text") }),
      h("div", { class: "row" }, h("code", { class: "grow", text: hint }), button),
    );
  }

  function setupCard(snap) {
    const image = installing(snap);
    const percent = Math.max(0, Math.min(100, Number(image.percent) || 0));
    const hint = snap.setup.provision && snap.setup.provision.path_hint;
    return h(
      "div",
      { class: "card item stack" },
      h("div", null, h("div", { class: "title", text: t("setup.title") }), h("div", { class: "sub", text: t("setup.sub") })),
      h("progress", { max: "100", value: String(percent), "aria-label": t("setup.title") }),
      h("div", { class: "sub", text: t("setup.phase", { percent }) }),
      hint ? pathHint(hint) : null,
    );
  }

  function inboxItem(item, primary) {
    const buttons = [];
    if (item.dismissable) {
      buttons.push(
        h("button", { class: "button quiet", type: "button", text: t("inbox.dismiss"), onclick: () => dismiss(item.id) }),
      );
    }
    if (item.action) {
      const busy = Boolean(ui.pending);
      buttons.push(
        h("button", {
          class: `button${primary ? " primary" : ""}`,
          type: "button",
          text: item.action.label,
          disabled: busy && Boolean(item.action.run),
          onclick: () => {
            if (item.action.run) runStationAction(item.action.run.env, item.action.run.action);
            else if (item.action.station) openStation(item.action.station);
            else if (item.action.go) go(item.action.go);
          },
        }),
      );
    }
    return h(
      "article",
      { class: "card item row" },
      icon(item.level === "err" ? "err" : "warn", `large ${item.level}`),
      h("div", { class: "grow" }, h("div", { class: "title", text: item.title }), item.sub ? h("div", { class: "sub", text: item.sub }) : null),
      ...buttons,
    );
  }

  function renderInbox(snap, inbox) {
    const root = $("view-inbox");
    if (!snap) {
      root.replaceChildren(viewHead(t("inbox.title"), invoke ? t("summary.starting") : ""));
      return;
    }
    const children = [viewHead(t("inbox.title"), inbox.length > 0 ? t("inbox.count", { n: inbox.length }) : "")];
    if (installing(snap)) children.push(setupCard(snap));
    if (inbox.length > 0) {
      const shown = ui.inboxAll ? inbox : inbox.slice(0, LIST_LIMIT);
      children.push(h("div", { class: "stack" }, ...shown.map((item, index) => inboxItem(item, index === 0))));
      if (inbox.length > shown.length) {
        children.push(
          h("button", {
            class: "show-more",
            type: "button",
            text: t("inbox.more", { n: inbox.length - shown.length }),
            onclick: () => {
              ui.inboxAll = true;
              render(true);
            },
          }),
        );
      }
    } else if (!installing(snap)) {
      children.push(
        h(
          "div",
          { class: "card empty-state" },
          icon("ok", "huge ok"),
          h("div", { class: "title", text: t("inbox.empty.title") }),
          h("div", { class: "sub", text: idleLine(snap) }),
        ),
      );
    }
    root.replaceChildren(...children);
  }

  function jobIcon(state) {
    if (state === "succeeded") return icon("ok", "ok");
    if (state === "failed" || state === "interrupted") return icon("err", "err");
    if (ACTIVE_JOB.has(state)) return icon("run");
    return icon("stop");
  }

  function stationActions(view) {
    const name = view.list.name;
    const state = stateOf(view);
    const busy = Boolean(ui.pending);
    // Which of this station's buttons was pressed and is still in flight;
    // the "working" label goes on that button, not always on the primary one.
    const inFlight = ui.pending && ui.pending.env === name ? ui.pending.action : null;
    const buttons = [];
    let cost = "";

    if (state === "ready" || state === "failed") {
      const armed = ui.stopArmed === name;
      buttons.push(
        h("button", {
          class: `button${armed ? " danger" : ""}`,
          type: "button",
          text: inFlight === "down" ? t("action.working") : t(armed ? "action.down.confirm" : "action.down"),
          disabled: busy,
          onclick: () => (armed ? runStationAction(name, "down") : armStop(name)),
        }),
      );
      if (armed) cost = t("cost.down");
    }

    if (state === "ready") {
      const mine = userControls(view);
      const action = mine ? "handback" : "takeover";
      buttons.push(
        h("button", {
          class: "button primary",
          type: "button",
          text: inFlight && inFlight !== "down" ? t("action.working") : t(`action.${action}`),
          disabled: busy,
          onclick: () => runStationAction(name, action),
        }),
      );
      if (!cost) cost = t(mine ? "cost.handback" : "cost.takeover");
    } else if (!cost) {
      cost = t(state === "stopped" ? "cost.stopped" : state === "failed" ? "cost.failed" : "cost.busy");
    }
    return { buttons, cost };
  }

  function stationDetail(snap, view, now) {
    const name = view.list.name;
    const status = view.status || {};
    const jobs = list(snap.jobs).filter((job) => job.env === name);
    const running = jobs.filter((job) => ACTIVE_JOB.has(job.state));
    const finished = jobs
      .filter((job) => !ACTIVE_JOB.has(job.state))
      .sort((a, b) => String(b.created_at).localeCompare(String(a.created_at)))
      .slice(0, 3);
    const history = list(snap.history)
      .filter((record) => record.target === name)
      .slice(-3)
      .reverse();
    const { buttons, cost } = stationActions(view);

    const doing = h("div", null, h("div", { class: "section-label", text: t("station.doing") }));
    if (running.length > 0) {
      for (const job of running) {
        doing.append(
          h(
            "div",
            { class: "line-row" },
            jobIcon(job.state),
            h("span", {
              class: "text",
              text: t("station.doing.job", { kind: jobName(job.kind), when: I.relative(job.created_at, now) }),
              title: job.kind,
            }),
            h("button", {
              class: "button small",
              type: "button",
              text: t("action.cancel"),
              onclick: () => cancelJob(job.job),
            }),
          ),
        );
      }
    } else {
      doing.append(
        h("div", { class: "output", text: t(userControls(view) ? "station.doing.user" : "station.doing.none") }),
      );
    }

    const children = [
      h(
        "header",
        { class: "row" },
        h("div", { class: "grow" }, h("h2", { text: name }), h("div", { class: "muted", text: stationLine(view) })),
        ...buttons,
      ),
      h("p", { class: "cost", text: cost }),
    ];
    if (view.status_error) children.push(h("p", { class: "problem", text: view.status_error.message || "" }));
    for (const warning of list(status.warnings)) children.push(h("p", { class: "problem", text: warning }));
    if (isLive(view)) children.push(doing);

    if (finished.length > 0) {
      const block = h("div", null, h("div", { class: "section-label", text: t("station.jobs") }));
      for (const job of finished) {
        block.append(
          h(
            "div",
            { class: "line-row" },
            jobIcon(job.state),
            h("span", { class: "text", title: job.kind, text: t("job.line", { kind: jobName(job.kind), state: t(`job.${job.state}`) }) }),
            h("span", { class: "when", text: I.relative(job.created_at, now) }),
          ),
        );
      }
      children.push(block);
    }

    if (history.length > 0) {
      const block = h("div", null, h("div", { class: "section-label", text: t("station.history") }));
      for (const record of history) {
        block.append(
          h(
            "div",
            { class: "line-row" },
            h("span", { class: "text", text: sentence(record) }),
            record.result !== "ok" ? h("span", { class: outcomeClass(record, "problem"), text: outcomeLabel(record) }) : null,
            h("span", { class: "when", text: I.relative(record.ts, now) }),
          ),
        );
      }
      block.append(
        h("button", {
          class: "show-more",
          type: "button",
          text: t("station.history.all"),
          onclick: () => {
            ui.logFilter = name;
            go("log");
          },
        }),
      );
      children.push(block);
    }

    children.push(
      details(
        `station:${name}`,
        h("summary", { text: t("station.details") }),
        facts([
          [t("detail.address"), view.list.address || status.address],
          [t("detail.memory"), view.list.memory_mb ? t("unit.mib", { n: view.list.memory_mb }) : ""],
          [t("detail.cpus"), status.cpus],
          [t("detail.image"), status.image],
          [t("detail.created"), status.created_at ? I.relative(status.created_at, now) : ""],
          [t("detail.session"), view.list.session],
          [t("detail.id"), status.id],
        ]),
      ),
    );
    return h("div", { class: "card station-detail" }, ...children);
  }

  function renderStations(snap, now) {
    const root = $("view-stations");
    const stations = snap ? list(snap.stations) : [];
    if (stations.length === 0) {
      root.replaceChildren(
        viewHead(t("stations.title")),
        h(
          "div",
          { class: "card empty-state" },
          icon("station", "huge"),
          h("div", { class: "title", text: t("stations.empty.title") }),
          h("div", { class: "sub", text: t("stations.empty.sub") }),
        ),
      );
      return;
    }
    const sorted = stations.slice().sort((a, b) => Number(isLive(b)) - Number(isLive(a)));
    if (!sorted.some((view) => view.list.name === ui.selected)) ui.selected = sorted[0].list.name;
    const current = sorted.find((view) => view.list.name === ui.selected);
    const picker = h(
      "div",
      { class: "station-list" },
      ...sorted.map((view) =>
        h(
          "button",
          {
            class: "station-pick",
            type: "button",
            "aria-current": view.list.name === ui.selected ? "true" : null,
            onclick: () => {
              ui.selected = view.list.name;
              ui.stopArmed = null;
              render(true);
            },
          },
          h("span", { class: "name", text: view.list.name }),
          h("span", { class: "line", text: stationLine(view) }),
        ),
      ),
    );
    root.replaceChildren(
      viewHead(t("stations.title")),
      h("div", { class: "split" }, picker, stationDetail(snap, current, now)),
    );
  }

  /* ------------------------------------------------------------- progress */

  // Geometry of the rails, in CSS pixels. One row is one checkpoint: two
  // lines of text beside a dot on its rail.
  const RAIL_GAP = 22;
  const RAIL_PAD = 16;
  const ROW_H = 56;
  const GAP_H = 30;
  const SVG_NS = "http://www.w3.org/2000/svg";

  function svg(tag, attrs) {
    const node = document.createElementNS(SVG_NS, tag);
    for (const [key, value] of Object.entries(attrs)) node.setAttribute(key, String(value));
    return node;
  }

  const railX = (rail) => RAIL_PAD + rail * RAIL_GAP;

  function railsOf(row, width, height) {
    const mid = height / 2;
    const x = railX(row.rail);
    const pic = svg("svg", {
      class: "rails",
      width: RAIL_PAD * 2 + Math.max(0, width - 1) * RAIL_GAP,
      height,
      "aria-hidden": "true",
    });
    for (const rail of row.through) pic.append(svg("path", { class: "rail", d: `M${railX(rail)} 0V${height}` }));
    if (row.type === "gap") {
      pic.append(svg("path", { class: "rail dashed", d: `M${x} 0V${row.tail ? height - 6 : height}` }));
      return pic;
    }
    if (row.up) pic.append(svg("path", { class: "rail", d: `M${x} 0V${mid}` }));
    if (row.down) pic.append(svg("path", { class: "rail", d: `M${x} ${mid}V${height}` }));
    for (const rail of row.joins) {
      const from = railX(rail);
      pic.append(svg("path", { class: "rail", d: `M${from} 0C${from} ${mid * 0.8} ${from} ${mid} ${x + 8} ${mid}` }));
    }
    const here = list(row.node.current_of).length > 0;
    if (here) pic.append(svg("circle", { class: "halo", cx: x, cy: mid, r: 10.5 }));
    const kind = row.node.kind;
    pic.append(svg("circle", { class: `dot ${kind}`, cx: x, cy: mid, r: kind === "milestone" ? 6 : kind === "auto" ? 3 : 4.5 }));
    return pic;
  }

  function nodeTitle(node) {
    if (node.kind === "milestone" && node.stage) return node.stage;
    if (node.kind === "manual" && node.label) return node.label;
    return t(`tree.kind.${node.kind === "auto" ? "auto" : node.kind === "milestone" ? "milestone" : "manual"}`);
  }

  const VERDICT_ICON = { pass: "ok", fail: "err", inconclusive: "warn" };

  function verdictMark(verdict) {
    const level = VERDICT_ICON[verdict];
    if (!level) return null;
    return h("span", { class: `verdict ${level}` }, icon(level), h("span", { text: t(`tree.verdict.${verdict}`) }));
  }

  function hereMark(node) {
    const names = list(node.current_of);
    if (names.length === 0) return null;
    // No count on the page (0007 §6): the other names are there on hover.
    const text = names.length === 1 ? t("tree.here", { name: names[0] }) : t("tree.here.many", { name: names[0] });
    return h("span", { class: "here", text, title: names.join(t("list.sep")) });
  }

  function treeNames(tree) {
    const owners = new Set(list(tree.nodes).map((node) => node.workspace));
    const names = list(tree.workspaces)
      .filter((workspace) => owners.has(workspace.name) || workspace.state !== "archived")
      .map((workspace) => workspace.name);
    return names.length > 0 ? names : [...owners];
  }

  // At most three names on the page, no count (0007 §6); all of them on hover.
  function treeTitle(tree) {
    const all = treeNames(tree);
    const shown = all.slice(0, 3).join(t("list.sep"));
    return h("h2", { text: all.length > 3 ? t("tree.names.more", { names: shown }) : shown, title: all.join(t("list.sep")) });
  }

  function nodeDetail(tree, node, now) {
    const kind = node.kind === "milestone" || node.kind === "auto" ? node.kind : "manual";
    const when = I.relative(node.created_at, now);
    const children = [
      h(
        "div",
        null,
        h("h2", { text: nodeTitle(node) }),
        h("div", { class: "muted", text: t(`tree.of.${kind}`, { name: node.workspace, when }) }),
      ),
    ];
    const marks = [hereMark(node)].filter(Boolean);
    if (marks.length > 0) children.push(h("div", { class: "marks" }, ...marks));

    const verdicts = h("div", null, h("div", { class: "section-label", text: t("tree.verdicts") }));
    const evidence = list(node.evidence);
    if (evidence.length === 0) verdicts.append(h("div", { class: "output", text: t("tree.verdicts.none") }));
    else {
      // Newest first. No numbers here (0007 §6): the evidence IDs are under Details.
      const shown = evidence.slice().reverse().slice(0, TREE_VERDICTS);
      for (const item of shown) {
        const level = VERDICT_ICON[item.verdict] || "warn";
        const word = I.has(`tree.verdict.${item.verdict}`) ? t(`tree.verdict.${item.verdict}`) : String(item.verdict);
        verdicts.append(h("div", { class: "line-row" }, icon(level, level), h("span", { class: "text", text: word })));
      }
      if (evidence.length > shown.length) {
        verdicts.append(h("div", { class: "muted small", text: t("tree.verdicts.rest") }));
      }
    }
    children.push(verdicts);

    const repo = h("div", null, h("div", { class: "section-label", text: t("tree.repo") }));
    if (node.repo_dirty === true) repo.append(h("p", { text: t("tree.repo.dirty") }));
    else if (node.repo_dirty === false) repo.append(h("p", { text: t("tree.repo.clean") }));
    repo.append(h("p", { class: "muted small", text: t("tree.repo.note") }));
    children.push(repo);

    const copy = h("button", { class: "button small", type: "button", text: t("tree.copy.id") });
    copy.addEventListener("click", () => {
      const done = () => showToast("ok", t("tree.copied", { id: node.id }));
      if (navigator.clipboard && navigator.clipboard.writeText) navigator.clipboard.writeText(node.id).then(done, () => {});
    });
    const created = new Date(node.created_at);
    children.push(
      details(
        `tree:${node.id}`,
        h("summary", { text: t("station.details") }),
        facts([
          [t("tree.detail.id"), node.id],
          [t("tree.detail.kind"), t(`tree.kind.${kind}`)],
          [t("tree.detail.stage"), node.stage],
          [t("tree.detail.label"), node.label],
          [t("tree.detail.created"), Number.isNaN(created.getTime()) ? "" : created.toLocaleString(I.lang() === "zh" ? "zh-CN" : "en-GB")],
          [t("tree.detail.parent"), node.parent],
          [t("tree.detail.commit"), node.repo_commit],
          [t("tree.detail.evidence"), evidence.map((item) => item.id).join(t("list.sep"))],
        ]),
        h("div", { class: "row" }, copy),
      ),
    );
    return h("div", { class: "card station-detail tree-detail" }, ...children);
  }

  function treeCard(tree, now) {
    const full = ui.treeFull.has(tree.env);
    const layout = logic.treeRows(tree, { all: full });
    const states = new Map(list(tree.workspaces).map((workspace) => [workspace.name, workspace.state]));
    const selected = list(tree.nodes).find((node) => node.id === ui.treeNode) || null;

    const rows = layout.rows.map((row) => {
      if (row.type === "gap") {
        return h(
          "div",
          // How many are left out is there on hover, not on the page (0007 §6).
          { class: "tree-gap", title: t("tree.gap.title", { n: row.skipped }) },
          railsOf(row, layout.width, GAP_H),
          h("span", { class: "muted small", text: t("tree.gap") }),
        );
      }
      const node = row.node;
      const second = [node.kind === "milestone" ? t("tree.kind.milestone") : null, node.workspace];
      if (states.get(node.workspace) === "archived") second.push(t("tree.archived"));
      second.push(I.relative(node.created_at, now));
      return h(
        "button",
        {
          class: `tree-row ${node.kind}`,
          type: "button",
          "aria-current": selected && selected.id === node.id ? "true" : null,
          onclick: () => {
            ui.treeNode = node.id;
            render(true);
            // The redraw replaced the row that was clicked; keep the keyboard on it.
            const again = $("view-tree").querySelector('.tree-row[aria-current="true"]');
            if (again) again.focus();
          },
        },
        railsOf(row, layout.width, ROW_H),
        h(
          "span",
          { class: "grow" },
          h("span", { class: "first" }, h("span", { class: "name", text: nodeTitle(node) }), verdictMark(logic.nodeVerdict(node)), hereMark(node)),
          h("span", { class: "line", text: second.filter(Boolean).join(" · ") }),
        ),
      );
    });

    const graph = h("div", { class: "tree-graph" }, ...rows);
    // Up and down walk the checkpoints of the whole page, tree after tree.
    graph.addEventListener("keydown", (event) => {
      if (event.key !== "ArrowDown" && event.key !== "ArrowUp") return;
      const all = [...$("view-tree").querySelectorAll(".tree-row")];
      const at = all.indexOf(document.activeElement);
      const next = all[at + (event.key === "ArrowDown" ? 1 : -1)];
      if (at < 0 || !next) return;
      event.preventDefault();
      next.focus();
    });
    if (full || layout.drawn < layout.total) {
      graph.append(
        h("button", {
          class: "show-more",
          type: "button",
          text: t(full ? "tree.recent" : "tree.all"),
          onclick: () => {
            if (full) ui.treeFull.delete(tree.env);
            else ui.treeFull.add(tree.env);
            render(true);
          },
        }),
      );
    }
    return h(
      "section",
      { class: "tree-block" },
      h("div", { class: "tree-head" }, treeTitle(tree)),
      h("div", { class: "split" }, h("div", { class: "card tree-card" }, graph), selected ? nodeDetail(tree, selected, now) : null),
    );
  }

  function renderTree(now) {
    const root = $("view-tree");
    const head = viewHead(t("tree.title"), t("tree.sub"));
    if (!trees) {
      root.replaceChildren(head, h("p", { class: "muted", text: invoke ? t("tree.loading") : "" }));
      return;
    }
    const ordered = logic.treeOrder(trees.trees);
    const notes = [];
    if (list(trees.errors).length > 0) notes.push(h("div", { class: "note", role: "status", text: t("tree.errors") }));
    if (ordered.length === 0) {
      root.replaceChildren(
        head,
        ...notes,
        h(
          "div",
          { class: "card empty-state" },
          icon("tree", "huge"),
          h("div", { class: "title", text: t("tree.empty.title") }),
          h("div", { class: "sub", text: t("tree.empty.sub") }),
        ),
      );
      return;
    }
    // Something is always selected, as in Workspaces: by default where the
    // first tree's workspace is now, or its newest checkpoint.
    const known = ordered.some((tree) => list(tree.nodes).some((node) => node.id === ui.treeNode));
    if (!known) {
      const first = list(ordered[0].nodes);
      const here = first.filter((node) => list(node.current_of).length > 0).pop();
      ui.treeNode = (here || first[first.length - 1]).id;
    }
    const shown = ui.treeAll ? ordered : ordered.slice(0, TREE_FIRST);
    const children = [head, ...notes, ...shown.map((tree) => treeCard(tree, now))];
    if (ordered.length > shown.length) {
      children.push(
        h("button", {
          class: "show-more",
          type: "button",
          text: t("tree.more"),
          onclick: () => {
            ui.treeAll = true;
            render(true);
          },
        }),
      );
    }
    if (trees.left_out > 0) children.push(h("p", { class: "muted small", text: t("tree.leftout") }));
    root.replaceChildren(...children);
  }

  function renderLog(snap, now) {
    const root = $("view-log");
    const records = snap ? list(snap.history).slice().reverse() : [];
    const targets = [];
    for (const view of snap ? list(snap.stations) : []) targets.push(view.list.name);
    for (const record of records) {
      if (record.target && String(record.method).startsWith("env.") && !targets.includes(record.target)) {
        targets.push(record.target);
      }
    }
    if (ui.logFilter !== "all" && !targets.includes(ui.logFilter)) ui.logFilter = "all";
    const chip = (id, label) =>
      h("button", {
        class: "chip-button",
        type: "button",
        text: label,
        "aria-pressed": String(ui.logFilter === id),
        onclick: () => {
          ui.logFilter = id;
          ui.logShown = LOG_FIRST;
          render(true);
        },
      });
    const filtered = records.filter((record) => ui.logFilter === "all" || record.target === ui.logFilter);
    const children = [viewHead(t("log.title"))];
    if (targets.length > 0) {
      children.push(h("div", { class: "chips" }, chip("all", t("log.all")), ...targets.slice(0, 8).map((name) => chip(name, name))));
    }
    if (filtered.length === 0) {
      children.push(h("div", { class: "card item muted", text: t("log.empty") }));
    } else {
      const box = h("div", { class: "card log-list" });
      for (const record of filtered.slice(0, ui.logShown)) {
        const failed = record.result !== "ok";
        box.append(
          details(
            `log:${record.seq}`,
            h(
              "summary",
              null,
              h("span", { class: "when", text: I.relative(record.ts, now) }),
              h("span", { class: "text", text: sentence(record) }),
              failed ? h("span", { class: outcomeClass(record, "failed"), text: outcomeLabel(record) }) : null,
            ),
            facts([
              [t("log.detail.method"), record.method],
              [t("log.detail.result"), record.result],
              [t("log.detail.duration"), `${record.duration_ms || 0} ms`],
              [t("log.detail.seq"), record.seq],
              ["", record.summary],
            ]),
          ),
        );
        box.lastChild.className = "log-row";
      }
      if (filtered.length > ui.logShown) {
        box.append(
          h("button", {
            class: "show-more",
            type: "button",
            text: t("log.more"),
            onclick: () => {
              ui.logShown += LOG_PAGE;
              render(true);
            },
          }),
        );
      }
      children.push(box);
    }
    root.replaceChildren(...children);
  }

  function healthChecks(snap) {
    const runtime = snap.runtime || {};
    const setup = snap.setup || {};
    const provision = setup.provision || {};
    const checks = [
      { name: t("check.runtime"), ok: runtime.ready === true, value: t(runtime.ready ? "check.ok" : "summary.starting") },
    ];
    for (const component of list(runtime.components)) {
      checks.push({
        name: t(`check.${component.kind}`),
        ok: component.found === true,
        value: t(component.found ? "check.ok" : "check.missing"),
        path: component.found ? "" : component.detail || component.path,
      });
    }
    if (setup.image) {
      const image = setup.image;
      const ready = image.status === "ready" || image.status === "installed";
      checks.push({
        name: t("check.image"),
        ok: ready || image.status === "installing",
        value: ready
          ? image.version || t("check.ok")
          : image.status === "installing"
            ? t("check.installing", { percent: image.percent || 0 })
            : t("check.failed"),
        path: ready ? "" : image.error,
      });
    }
    if (provision.cli_link) {
      const link = provision.cli_link;
      checks.push({
        name: t("check.cli"),
        ok: link.status !== "error",
        value: LINK_OK.has(link.status) ? t("check.ok") : link.status === "user_owned" ? t("check.user_owned") : t("check.failed"),
        path: LINK_OK.has(link.status) ? "" : link.message || link.path,
      });
    }
    for (const skill of list(provision.skills)) {
      const fine = SKILL_OK.has(skill.status) || skill.status === "user_owned";
      checks.push({
        name: skillName(provision, skill),
        ok: fine,
        value:
          skill.status === "missing_parent"
            ? t("check.missing_parent")
            : skill.status === "user_owned"
              ? t("check.user_owned")
              : fine
                ? t("check.ok")
                : t("check.failed"),
        path: fine ? "" : skill.message,
      });
    }
    for (const error of list(snap.errors)) {
      checks.push({ name: error.method || t("check.runtime"), ok: false, value: error.code || "", path: error.message });
    }
    return checks;
  }

  function choiceSetting(name, value, options, onchange) {
    const select = h("select", { "aria-label": name });
    for (const [id, label] of options) {
      const option = h("option", { value: id, text: label });
      option.selected = id === value;
      select.append(option);
    }
    select.addEventListener("change", () => onchange(select.value));
    return h("div", { class: "setting" }, h("span", { class: "name", text: name }), select);
  }

  function renderSettings(snap) {
    const root = $("view-settings");
    const children = [viewHead(t("settings.title"))];
    if (snap) {
      const checks = healthChecks(snap);
      const bad = checks.filter((check) => !check.ok);
      const starting = !(snap.runtime && snap.runtime.ready);
      const state = bad.length === 0 ? "ok" : starting && bad.length === 1 ? "starting" : "bad";
      const open = ui.healthOpen || state === "bad";
      const health = h(
        "div",
        { class: "card item" },
        h(
          "div",
          { class: "row" },
          icon(state === "ok" ? "ok" : state === "bad" ? "err" : "run", `large ${state === "ok" ? "ok" : state === "bad" ? "err" : ""}`),
          h(
            "div",
            { class: "grow" },
            h("div", { class: "title", text: t(`health.${state}.title`, { n: bad.length }) }),
            h("div", { class: "sub", text: t(`health.${state}.sub`) }),
          ),
          state === "bad"
            ? null
            : h("button", {
                class: "button small",
                type: "button",
                text: t(open ? "health.toggle.close" : "health.toggle.open"),
                onclick: () => {
                  ui.healthOpen = !ui.healthOpen;
                  render(true);
                },
              }),
        ),
      );
      if (open) {
        const box = h("div", { class: "check-list" });
        for (const check of checks) {
          box.append(
            h(
              "div",
              { class: `check${check.ok ? "" : " bad"}` },
              h("span", { class: "name", text: check.name }),
              h("span", { class: "value", text: check.value }),
              check.path ? h("span", { class: "path small", text: check.path }) : null,
            ),
          );
        }
        health.append(box);
      }
      children.push(health);
      const hint = snap.setup && snap.setup.provision && snap.setup.provision.path_hint;
      if (hint) children.push(pathHint(hint));
    }

    const runtime = (snap && snap.runtime) || {};
    children.push(
      h(
        "div",
        { class: "card setting-list" },
        choiceSetting(
          t("settings.language"),
          I.choice(),
          [
            ["system", t("settings.system")],
            ["zh", "中文"],
            ["en", "English"],
          ],
          (value) => {
            I.setChoice(value);
            I.apply();
            tellLanguage();
            render(true);
          },
        ),
        choiceSetting(
          t("settings.appearance"),
          I.stored("sysemble.theme") || "system",
          [
            ["system", t("settings.system")],
            ["light", t("settings.light")],
            ["dark", t("settings.dark")],
          ],
          (value) => {
            I.store("sysemble.theme", value);
            applyTheme();
          },
        ),
        h(
          "div",
          { class: "setting" },
          h("span", { class: "name", text: t("settings.version") }),
          h("span", { class: "value", text: runtime.app_version || "—" }),
        ),
        h(
          "div",
          { class: "setting" },
          h(
            "span",
            { class: "name" },
            h("span", { text: t("settings.builder") }),
            h("span", { class: "muted small", style: "display: block", text: t("settings.builder.sub") }),
          ),
          h("button", { class: "button small", type: "button", text: t("settings.open"), onclick: () => go("builder") }),
        ),
      ),
    );
    if (snap) {
      children.push(
        details(
          "settings:details",
          h("summary", { text: t("settings.details") }),
          facts([
            [t("settings.socket"), runtime.socket],
            [t("settings.home"), runtime.home],
          ]),
        ),
      );
    }
    root.replaceChildren(...children);
  }

  function renderQuit(quit) {
    if (!quit) return;
    const modal = $("quit-modal");
    if (quit.state === "quitting") {
      modal.hidden = true;
      $("quit-stopping").hidden = false;
      return;
    }
    $("quit-stopping").hidden = true;
    if (quit.state !== "confirming" || !quit.plan) {
      modal.hidden = true;
      return;
    }
    const envs = list(quit.plan.running_envs);
    const jobs = list(quit.plan.running_jobs);
    $("quit-heading").textContent =
      envs.length === 0
        ? t("quit.title.jobs")
        : envs.length === 1
          ? t("quit.title.one")
          : t("quit.title.many", { n: envs.length });
    const rows = envs.map((name) => h("div", { class: "title", text: name }));
    if (jobs.length > 0) rows.push(h("div", { class: "sub muted", text: t("quit.jobs", { n: jobs.length }) }));
    $("quit-list").replaceChildren(...rows);
    $("quit-list").hidden = rows.length === 0;
    if (modal.hidden) {
      modal.hidden = false;
      $("quit-cancel").focus();
    }
  }

  // Re-render only when something visible changed, so focus, scroll position,
  // open details and open menus survive the 1.5 s poll. What counts as a
  // visible change is decided in logic.js.
  function render(force) {
    const now = new Date();
    const inbox = snapshot ? deriveInbox(snapshot, ui.dismissed, now) : [];
    const signature = logic.redrawKey({
      snapshot,
      view: ui.view,
      lang: I.lang(),
      inboxIds: inbox.map((item) => item.id),
      nowMs: now.getTime(),
      trees,
    });
    if (!force && signature === lastSignature) return;
    lastSignature = signature;
    renderShell(snapshot, inbox);
    if (ui.view === "inbox") renderInbox(snapshot, inbox);
    else if (ui.view === "stations") renderStations(snapshot, now);
    else if (ui.view === "tree") renderTree(now);
    else if (ui.view === "log") renderLog(snapshot, now);
    else if (ui.view === "settings") renderSettings(snapshot);
    if (snapshot) renderQuit(snapshot.quit);
  }

  /* ---------------------------------------------------------------- actions */

  function go(view) {
    if (!VIEWS.includes(view)) return;
    ui.view = view;
    ui.stopArmed = null;
    if (view === "builder" && window.SysembleBuilder) window.SysembleBuilder.ensureStarted();
    render(true);
    $("main").scrollTop = 0;
    if (view === "tree") refresh(); // do not wait for the next tick to read the trees
  }

  function openStation(name) {
    ui.selected = name;
    go("stations");
  }

  function armStop(name) {
    ui.stopArmed = name;
    if (stopTimer) clearTimeout(stopTimer);
    stopTimer = setTimeout(() => {
      ui.stopArmed = null;
      render(true);
    }, STOP_CONFIRM_MS);
    render(true);
  }

  function showToast(level, title, sub, code) {
    $("toast-icon").setAttribute("class", `icon large ${level}`);
    $("toast-icon").firstElementChild.setAttribute("href", `#i-${level === "ok" ? "ok" : "err"}`);
    $("toast-title").textContent = title;
    $("toast-sub").textContent = sub || "";
    $("toast-code").textContent = code || "";
    $("toast-details").hidden = !code;
    $("toast-details").open = false;
    $("toast").hidden = false;
    if (toastTimer) clearTimeout(toastTimer);
    toastTimer = level === "ok" ? setTimeout(hideToast, 4000) : null;
  }

  function hideToast() {
    $("toast").hidden = true;
  }

  // Two sentences: what happened, and what to do. The code is there to copy.
  function showFailure(title, error) {
    const code = error && typeof error === "object" && error.code ? String(error.code) : "";
    const message = typeof error === "string" ? error : (error && error.message) || "";
    const hintKey = `hint.${code}`;
    // The runtime's own "next" hint is written for the command line and for
    // agents (it names commands); this window words its own.
    const hint = I.has(hintKey) ? t(hintKey) : t("hint.default");
    showToast("err", title, hint, [code, message].filter(Boolean).join(" · "));
  }

  async function runStationAction(env, action) {
    if (!invoke || ui.pending) return;
    ui.pending = { env, action };
    ui.stopArmed = null;
    render(true);
    try {
      const result = await invoke("station_action", { env, action });
      if (result && result.ok === true) showToast("ok", t(`toast.done.${action}`, { name: env }));
      else showFailure(t(`toast.failed.${action}`, { name: env }), result && result.error);
    } catch (error) {
      showFailure(t(`toast.failed.${action}`, { name: env }), error);
    } finally {
      ui.pending = null;
      await refresh();
      render(true);
    }
  }

  async function cancelJob(job) {
    if (!invoke) return;
    try {
      const result = await invoke("job_cancel", { job });
      if (result && result.ok === true) showToast("ok", t("toast.done.cancel"));
      else showFailure(t("toast.failed.cancel"), result && result.error);
    } catch (error) {
      showFailure(t("toast.failed.cancel"), error);
    } finally {
      await refresh();
    }
  }

  async function confirmQuit() {
    if (!invoke) return;
    $("quit-confirm").disabled = true;
    $("quit-cancel").disabled = true;
    try {
      const quitting = await invoke("confirm_quit");
      $("quit-modal").hidden = true;
      if (quitting) $("quit-stopping").hidden = false;
    } catch (error) {
      showFailure(t("toast.failed.generic"), error);
    } finally {
      $("quit-confirm").disabled = false;
      $("quit-cancel").disabled = false;
      await refresh();
    }
  }

  async function cancelQuit() {
    if (!invoke) return;
    try {
      await invoke("cancel_quit");
    } catch (error) {
      showFailure(t("toast.failed.generic"), error);
    }
    $("quit-modal").hidden = true;
    await refresh();
  }

  async function refresh() {
    if (!invoke || polling) return;
    polling = true;
    try {
      snapshot = await invoke("runtime_snapshot");
      if (ui.view === "tree") {
        // Its own failure is not the runtime's: keep what was read last and
        // try again on the next tick.
        try {
          trees = await invoke("tree_snapshot");
        } catch {
          if (!trees) trees = { trees: [], left_out: 0, errors: [{ method: "tree_snapshot" }] };
        }
      }
      if (stale) {
        stale = false;
        render(true);
      } else {
        render(false);
      }
    } catch (error) {
      // Say it once, keep a quiet note while it lasts, and keep retrying.
      if (!stale) {
        stale = true;
        showFailure(t("inbox.runtime.title"), error);
        render(true);
      }
    } finally {
      polling = false;
    }
  }

  /* ---------------------------------------------------------------- palette */

  let paletteItems = [];
  let paletteIndex = 0;

  function paletteCommands() {
    const commands = [
      ["inbox", "nav.inbox"],
      ["stations", "nav.stations"],
      ["tree", "nav.tree"],
      ["log", "nav.log"],
      ["settings", "nav.settings"],
      ["builder", "settings.builder"],
    ].map(([view, key]) => ({ label: t("palette.go", { name: t(key) }), run: () => go(view) }));
    for (const view of snapshot ? list(snapshot.stations) : []) {
      const name = view.list.name;
      if (stateOf(view) === "ready") {
        const action = userControls(view) ? "handback" : "takeover";
        commands.push({ label: t(`palette.${action}`, { name }), run: () => runStationAction(name, action) });
      }
      if (stateOf(view) === "ready" || stateOf(view) === "failed") {
        commands.push({
          label: t("palette.down", { name }),
          run: () => {
            openStation(name);
            armStop(name);
          },
        });
      }
    }
    if (invoke) commands.push({ label: t("palette.quit"), run: () => invoke("request_quit").then(refresh) });
    return commands;
  }

  function renderPalette() {
    const query = $("palette-input").value.trim().toLowerCase();
    paletteItems = paletteCommands().filter((command) => command.label.toLowerCase().includes(query));
    paletteIndex = Math.min(paletteIndex, Math.max(0, paletteItems.length - 1));
    const box = $("palette-list");
    if (paletteItems.length === 0) {
      box.replaceChildren(h("div", { class: "palette-empty", text: t("palette.empty") }));
      return;
    }
    box.replaceChildren(
      ...paletteItems.map((command, index) =>
        h("button", {
          class: "palette-option",
          type: "button",
          role: "option",
          text: command.label,
          "aria-selected": String(index === paletteIndex),
          onclick: () => runPalette(index),
        }),
      ),
    );
  }

  function openPalette() {
    $("palette").hidden = false;
    $("palette-input").value = "";
    paletteIndex = 0;
    renderPalette();
    $("palette-input").focus();
  }

  function closePalette() {
    $("palette").hidden = true;
  }

  function runPalette(index) {
    const command = paletteItems[index];
    closePalette();
    if (command) command.run();
  }

  /* -------------------------------------------------------------- lifecycle */

  function applyTheme() {
    const theme = I.stored("sysemble.theme");
    const forced = new URLSearchParams(window.location.search).get("theme");
    const value = forced === "light" || forced === "dark" ? forced : theme;
    if (value === "light" || value === "dark") document.documentElement.dataset.theme = value;
    else delete document.documentElement.dataset.theme;
  }

  function bind() {
    for (const button of document.querySelectorAll(".nav-item")) {
      button.addEventListener("click", () => go(button.dataset.view));
    }
    $("builder-back").addEventListener("click", () => go("settings"));
    $("palette-open").addEventListener("click", openPalette);
    $("palette-input").addEventListener("input", () => {
      paletteIndex = 0;
      renderPalette();
    });
    $("palette").addEventListener("click", (event) => {
      if (event.target === $("palette")) closePalette();
    });
    $("toast-close").addEventListener("click", hideToast);
    $("quit-cancel").addEventListener("click", cancelQuit);
    $("quit-confirm").addEventListener("click", confirmQuit);

    document.addEventListener("keydown", (event) => {
      const command = event.metaKey || event.ctrlKey;
      if (command && event.key.toLowerCase() === "k") {
        event.preventDefault();
        if ($("palette").hidden) openPalette();
        else closePalette();
        return;
      }
      if (!$("palette").hidden) {
        if (event.key === "Escape") closePalette();
        else if (event.key === "ArrowDown" || event.key === "ArrowUp") {
          event.preventDefault();
          const step = event.key === "ArrowDown" ? 1 : -1;
          paletteIndex = (paletteIndex + step + paletteItems.length) % Math.max(1, paletteItems.length);
          renderPalette();
        } else if (event.key === "Enter") {
          event.preventDefault();
          runPalette(paletteIndex);
        }
        return;
      }
      if (command && ["1", "2", "3", "4"].includes(event.key)) {
        event.preventDefault();
        go(VIEWS[Number(event.key) - 1]);
      } else if (event.key === "Escape" && !$("toast").hidden) {
        hideToast();
      }
    });
  }

  // The menu-bar menu is drawn by the app shell; it follows the language the
  // window ends up using. Older shells without the command simply ignore it.
  function tellLanguage() {
    if (!invoke) return;
    Promise.resolve()
      .then(() => invoke("set_language", { lang: I.lang() }))
      .catch(() => {});
  }

  function start() {
    tellLanguage();
    refresh();
    setInterval(refresh, POLL_INTERVAL_MS);
    // Relative times ("12 min ago") move on even when nothing else changes.
    setInterval(() => render(false), 30000);
    if (!listen) return;
    listen("quit-requested", (event) => {
      if (event && event.payload) renderQuit({ state: "confirming", plan: event.payload });
    }).catch(() => {});
    listen("quit-stopping", () => {
      $("quit-modal").hidden = true;
      $("quit-stopping").hidden = false;
    }).catch(() => {});
  }

  // Development only: `index.html?demo=<scenario>` in a plain browser loads
  // sample snapshots so the window can be reviewed without the app shell.
  function loadDemo(scenario) {
    return new Promise((resolve) => {
      const script = document.createElement("script");
      script.src = "dev/demo.js";
      script.onload = () => {
        const demo = window.SysembleDemo;
        if (demo) invoke = demo.connect(scenario);
        resolve();
      };
      script.onerror = () => resolve();
      document.head.append(script);
    });
  }

  window.SysembleView = { deriveInbox, sentence, stationLine, healthChecks, go };

  applyTheme();
  I.apply();
  bind();
  const params = new URLSearchParams(window.location.search);
  const initial = params.get("view");
  if (VIEWS.includes(initial)) ui.view = initial;
  const demo = params.get("demo");
  if (!invoke && demo) {
    loadDemo(demo).then(() => {
      render(true);
      if (invoke) start();
      if (ui.view === "builder") go("builder");
    });
  } else {
    render(true);
    if (invoke) start();
  }
  // builder.js loads after this file; an initial `?view=builder` starts it then.
  window.addEventListener("load", () => {
    if (ui.view === "builder" && window.SysembleBuilder) window.SysembleBuilder.ensureStarted();
  });
})();
