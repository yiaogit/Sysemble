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
  const VIEWS = ["inbox", "stations", "tree", "evidence", "log", "settings", "builder"];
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
    logOpenedFor: null, // the workspace "View" opened the History for
    inboxAll: false,
    // M4: what waits for the user's decision (design 0020 §2, §3).
    decide: { selected: 0, noting: false, note: "", busy: false },
    compare: null,
    healthOpen: false,
    pending: null, // { env, action } while a station action runs
    fastWanted: true, // the fast path to a target's screen opens when it can
    backend: null, // { env, name, backend, at } from target.status
    desk: null, // the last picture of the workspace's own display (design 0024)
    stopArmed: null, // station name whose Stop awaits a second click
    discardArmed: null, // station name whose "back to before takeover" awaits a second click
    openDetails: new Set(),
    dismissed: loadDismissed(),
  };
  let snapshot = null;
  let pending = null; // the last `pending_snapshot` (M4: what waits for a decision)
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
  function deriveInbox(snap, dismissed, now, waiting) {
    const items = [];
    const seen = new Set();
    const push = (item) => {
      if (seen.has(item.id) || (item.dismissable && dismissed.has(item.id))) return;
      seen.add(item.id);
      items.push(item);
    };

    // The approval rules were changed outside the app (M4 contract Q4 item
    // 3): every gate is on until the user saves them again. Not dismissable.
    if (waiting && waiting.rules_changed_outside) {
      push({
        id: "rules:changed-outside",
        level: "warn",
        title: t("inbox.rules.title"),
        sub: t("inbox.rules.sub"),
        action: { label: t("inbox.rules.open"), go: "settings" },
      });
    }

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

    // "View" opens the workspace while it is there; one that is gone (or
    // never started, because the request was not carried out) is looked up
    // in the History instead.
    const stationNames = new Set(list(snap.stations).map((view) => view.list.name));
    const viewAction = (env) =>
      !env ? null : stationNames.has(env) ? { label: t("inbox.view"), station: env } : { label: t("inbox.view"), log: env };
    for (const { job, expired, ending } of logic.troubledJobs(list(snap.jobs), list(snap.decided), now.getTime(), DAY_MS)) {
      if (expired) {
        push({
          id: `job:${job.job}`,
          level: "warn",
          dismissable: true,
          title: t("inbox.job.expired", { what: gateTitle(ending) }),
          sub: t("inbox.job.expired.sub", { when: I.relative(ending.decided_at || job.created_at, now) }),
          action: viewAction(job.env),
        });
        continue;
      }
      push({
        id: `job:${job.job}`,
        level: "err",
        dismissable: true,
        title: job.env
          ? t(job.state === "failed" ? "inbox.job.failed" : "inbox.job.interrupted", { name: job.env })
          : t("inbox.job.noenv"),
        sub: `${jobName(job.kind)} · ${I.relative(job.created_at, now)}`,
        action: viewAction(job.env),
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

  // A History row in words. A decision on a held request says which way it
  // went and what it was about; the record itself keeps only a digest of
  // the decision, so this comes from the ended request.
  function logSentence(record, endings) {
    const decided = logic.recordDecision(record, endings);
    if (!decided) return sentence(record);
    return t(decided.decision === "approve" ? "log.decide.approve" : "log.decide.deny", {
      who: t(`who.${record.actor || "user"}`),
      what: gateTitle(decided.ending),
    }).trim();
  }

  // The short label next to a record that did not end "ok"; null when it did.
  function outcomeLabel(record) {
    if (!record.result || record.result === "ok") return null;
    if (record.result === "SYSEMBLE_USER_IN_CONTROL") return t("log.refused.user");
    // Not refused: the request became a job that waits for the user. Its
    // ending is the decision row the user's answer writes.
    if (record.result === "SYSEMBLE_APPROVAL_REQUIRED") return t("log.held");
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

  function renderShell(snap, inbox, decisions) {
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
    const waiting = inbox.length + list(decisions).length;
    count.hidden = waiting === 0;
    count.textContent = String(waiting);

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
            else if (item.action.log) openLog(item.action.log);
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

  /* ------------------------------------------- M4: decisions (design 0020) */

  function waitedText(item) {
    const parts = [];
    if (item.waitedMs !== null && item.waitedMs !== undefined) parts.push(t("decide.waited", { when: I.duration(item.waitedMs) }));
    if (item.leftMs !== null && item.leftMs !== undefined) parts.push(t("decide.left", { when: I.duration(item.leftMs) }));
    return parts.join(" · ");
  }

  // What a held request asks for, in one line: "删除工位 dev", "dev 想通网".
  // `item` is an approval as `approval.list` gives it, or a Pending item.
  function gateTitle(item) {
    const asked = item.gate === "credential" ? logic.credentialAsked(item.summary) : null;
    return asked
      ? t("decide.gate.credential.named", { env: item.env || asked.env, name: asked.name })
      : t(`decide.gate.${item.gate}`, { env: item.env || "" });
  }

  function decisionRow(item, index) {
    const selected = index === ui.decide.selected;
    const busy = ui.decide.busy;
    const buttons = [];
    let title;
    let sub;
    if (item.kind === "approval") {
      const asked = item.gate === "credential" ? logic.credentialAsked(item.summary) : null;
      title = gateTitle(item);
      sub = asked
        ? [t(`cred.kind.${asked.kind}`), t("cred.hosts", { hosts: asked.hosts.join(t("list.sep")) }), waitedText(item)].join(" · ")
        : waitedText(item);
      buttons.push(
        h("button", {
          class: `button${selected ? " primary" : ""}`,
          type: "button",
          title: t("decide.key.approve"),
          disabled: busy,
          text: item.needsOwner ? `🔒 ${t("decide.approve")}` : t("decide.approve"),
          onclick: () => act({ do: "approve", item }),
        }),
        h("button", {
          class: "button",
          type: "button",
          title: t("decide.key.deny"),
          disabled: busy,
          text: t("decide.deny"),
          onclick: () => {
            ui.decide = { ...ui.decide, selected: index, noting: true, note: "" };
            render(true);
          },
        }),
      );
    } else {
      title = t("decide.review", { node: `${item.env}:${item.node}` });
      sub = [item.agentNote ? t("decide.agent.said", { text: item.agentNote }) : "", waitedText(item)]
        .filter(Boolean)
        .join(" · ");
      buttons.push(
        h("button", {
          class: `button${selected ? " primary" : ""}`,
          type: "button",
          title: t("decide.key.open"),
          disabled: busy,
          text: t("decide.open"),
          onclick: () => openCompare(item),
        }),
      );
    }
    const row = h(
      "article",
      {
        class: `card item row decision${selected ? " selected" : ""}`,
        "aria-selected": selected ? "true" : "false",
        role: "option",
        title: item.kind === "approval" ? item.summary : "",
      },
      icon(item.kind === "approval" ? "warn" : "ok", `large ${item.kind === "approval" ? "warn" : "muted"}`),
      h("div", { class: "grow" }, h("div", { class: "title", text: title }), sub ? h("div", { class: "sub", text: sub }) : null),
      ...buttons,
    );
    if (!(selected && ui.decide.noting)) return row;
    const input = h("input", {
      class: "note-input",
      type: "text",
      placeholder: t(item.kind === "approval" ? "decide.note.deny" : "decide.note.reject"),
      "aria-label": t(item.kind === "approval" ? "decide.note.deny" : "decide.note.reject"),
      value: ui.decide.note,
      oninput: (event) => {
        ui.decide.note = event.target.value;
      },
    });
    window.setTimeout(() => input.focus(), 0);
    return h("div", { class: "stack" }, row, input);
  }

  function decisionList(decisions) {
    const box = h(
      "div",
      { class: "stack decisions", role: "listbox", tabindex: "0", "aria-label": t("decide.list") },
      ...decisions.map((item, index) => decisionRow(item, index)),
    );
    return box;
  }

  // One decision, through the host: it asks the device owner when the
  // contract says so, and nothing is sent when that does not pass.
  async function act(action) {
    if (!action || !invoke || ui.decide.busy) return;
    const item = action.item;
    if (action.do === "open") {
      openCompare(item);
      return;
    }
    const note = ui.decide.note || null;
    ui.decide = { ...ui.decide, busy: true, noting: false, note: "" };
    render(true);
    try {
      const answer =
        item.kind === "approval"
          ? await invoke("approval_decide", { job: item.job, approve: action.do === "approve", note })
          : await invoke("review_decide", { review: item.review, confirm: action.do === "confirm", note });
      if (answer.outcome === "not_sent") showToast("warn", t(`decide.owner.${answer.owner}`));
      else if (answer.outcome === "refused") showFailure(t("decide.refused"), answer.error);
      else {
        const left = logic.afterDecision(logic.pendingItems(pending, Date.now()), item.id, ui.decide.selected);
        ui.decide.selected = left.selected;
        if (ui.compare) ui.compare = null;
      }
    } catch (error) {
      showFailure(t("decide.refused"), error);
    } finally {
      ui.decide.busy = false;
      await refresh();
      render(true);
      // The decision is made (or not sent): the list, with the next item
      // selected, takes the focus, wherever the decision was made from.
      const decisions = document.querySelector("#view-inbox .decisions");
      if (ui.view === "inbox" && !ui.compare && decisions) decisions.focus({ preventScroll: true });
    }
  }

  function decisionKey(event) {
    if (ui.view !== "inbox") return false;
    if (ui.compare) {
      const key = event.key.toLowerCase();
      if (event.target && event.target.tagName === "INPUT") {
        if (event.key === "Enter") act({ do: "reject", item: ui.compare.item });
        else if (event.key === "Escape") {
          // Esc folds the reason away (as its placeholder says), not the page.
          ui.compare.noting = false;
          render(true);
        }
        return event.key === "Enter" || event.key === "Escape";
      }
      if (key === "c") act({ do: "confirm", item: ui.compare.item });
      else if (key === "r") {
        ui.compare.noting = true;
        render(true);
      } else if (event.key === "Escape") closeCompare();
      else return false;
      return true;
    }
    const items = logic.pendingItems(pending, Date.now());
    if (items.length === 0) return false;
    if (event.target && event.target.tagName === "INPUT" && !["Enter", "Escape"].includes(event.key)) return false;
    const answer = logic.pendingKey(items, ui.decide, event.key);
    const moved = answer.state.selected !== ui.decide.selected || answer.state.noting !== ui.decide.noting;
    ui.decide = { ...ui.decide, ...answer.state };
    if (answer.act) act(answer.act);
    else if (moved) render(true);
    return Boolean(answer.act) || moved;
  }

  /* ------------------------------------------- M4: comparison (design 0020 §3) */

  async function openCompare(item) {
    ui.compare = { key: item.id, item, state: "loading", pack: null, error: null, noting: false, diff: null };
    render(true);
    try {
      const answer = await invoke("read_method", { method: "review.pack", params: { review: item.review } });
      if (!ui.compare || ui.compare.key !== item.id) return;
      if (answer.ok) ui.compare = { ...ui.compare, state: "ready", pack: answer.data.pack };
      else ui.compare = { ...ui.compare, state: "error", error: answer.error };
    } catch (error) {
      if (ui.compare) ui.compare = { ...ui.compare, state: "error", error: { message: String(error) } };
    }
    render(true);
  }

  function closeCompare() {
    ui.compare = null;
    render(true);
  }

  function side(label, data) {
    if (!data) return h("div", { class: "card item side" }, h("div", { class: "sub", text: t("compare.none") }));
    const latest = list(data.verdicts).slice(-1)[0];
    return h(
      "div",
      { class: "card item side stack" },
      h("div", { class: "sub", text: label }),
      h("div", { class: "title", text: `${data.node.env}:${data.node.checkpoint}` }),
      latest
        ? h("div", { class: `verdict ${latest.verdict}`, text: t(`verdict.${latest.verdict}`) + (latest.reason ? ` · ${latest.reason}` : "") })
        : h("div", { class: "sub", text: t("compare.no.verdict") }),
      h("div", { class: "sub", text: data.repo_dirty === true ? t("compare.repo.dirty") : data.repo_dirty === false ? t("compare.repo.clean") : t("compare.repo.unknown") }),
    );
  }

  function renderCompare() {
    const root = $("view-inbox");
    const compare = ui.compare;
    const back = h(
      "div",
      { class: "row" },
      h("button", { class: "button quiet small", type: "button", text: t("compare.back"), onclick: closeCompare }),
    );
    if (compare.state !== "ready") {
      root.replaceChildren(
        back,
        viewHead(t("compare.title"), compare.state === "loading" ? t("compare.loading") : (compare.error && compare.error.message) || ""),
      );
      return;
    }
    const pack = compare.pack;
    const base = pack.base
      ? t(`compare.base.${pack.base.is}`, { node: `${pack.base.node.env}:${pack.base.node.checkpoint}` })
      : t("compare.base.none");
    const shown = logic.ruleTags(pack);
    const rules = h(
      "div",
      { class: "rules", role: "list", "aria-label": t("compare.rules") },
      ...(shown.none !== null
        ? [h("div", { class: "rule-none", text: shown.none })]
        : shown.tags.map((tag) =>
            h(
              "div",
              { class: "rule-tag", role: "listitem" },
              h("span", { class: "rule-word", text: t("compare.rule") }),
              h("span", { text: ` ${tag.rule} · ${tag.detail}` }),
              tag.quoted ? h("code", { class: "quoted", title: t(`quoted.${tag.quoted.from}`), text: tag.quoted.text }) : null,
            ),
          )),
    );
    const ops = list(pack.between);
    const opsShown = compare.allOps ? ops : ops.slice(-LIST_LIMIT);
    const between = h(
      "div",
      { class: "card item stack" },
      h("div", { class: "title", text: t("compare.between", { n: ops.length + (pack.between_omitted || 0) }) }),
      ...opsShown.map((op) => h("div", { class: "sub", text: sentence(op) })),
      ops.length > opsShown.length
        ? h("button", {
            class: "show-more",
            type: "button",
            text: t("inbox.more", { n: ops.length - opsShown.length }),
            onclick: () => {
              ui.compare.allOps = true;
              render(true);
            },
          })
        : null,
      pack.between_note ? h("div", { class: "sub", text: pack.between_note }) : null,
    );
    const note = pack.agent_note
      ? h("blockquote", { class: "agent-note", title: t("quoted.agent_note"), text: t("decide.agent.said", { text: pack.agent_note.text }) })
      : null;
    const input = compare.noting
      ? h("input", {
          class: "note-input",
          type: "text",
          placeholder: t("decide.note.reject"),
          "aria-label": t("decide.note.reject"),
          oninput: (event) => {
            ui.decide.note = event.target.value;
          },
        })
      : null;
    if (input) window.setTimeout(() => input.focus(), 0);
    const footer = h(
      "div",
      { class: "decide-bar row" },
      input,
      h("button", { class: "button primary", type: "button", title: t("decide.key.confirm"), disabled: ui.decide.busy, text: t("decide.confirm"), onclick: () => act({ do: "confirm", item: compare.item }) }),
      h("button", {
        class: "button",
        type: "button",
        title: t("decide.key.reject"),
        disabled: ui.decide.busy,
        text: t("decide.reject"),
        onclick: () => (compare.noting ? act({ do: "reject", item: compare.item }) : ((compare.noting = true), render(true))),
      }),
    );
    root.replaceChildren(
      back,
      viewHead(`${pack.node.env}:${pack.node.checkpoint}`, base),
      note,
      rules,
      h("div", { class: "sides row" }, side(t("compare.left"), pack.base_side), side(t("compare.right"), pack.node_side)),
      between,
      footer,
    );
  }

  function renderInbox(snap, inbox, decisions) {
    const root = $("view-inbox");
    if (!snap) {
      root.replaceChildren(viewHead(t("inbox.title"), invoke ? t("summary.starting") : ""));
      return;
    }
    const total = inbox.length + decisions.length;
    const children = [viewHead(t("inbox.title"), total > 0 ? t("inbox.count", { n: total }) : "")];
    if (installing(snap)) children.push(setupCard(snap));
    if (decisions.length > 0) children.push(decisionList(decisions));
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
    } else if (!installing(snap) && decisions.length === 0) {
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
      const handover = logic.handoverView(view.status, mine);
      if (mine) {
        buttons.push(
          h("button", {
            class: "button",
            type: "button",
            text: inFlight === "terminal" ? t("action.working") : t("action.terminal"),
            disabled: busy,
            onclick: () => runStationAction(name, "terminal"),
          }),
        );
        if (handover.discard) {
          const discarding = ui.discardArmed === name;
          buttons.push(
            h("button", {
              class: `button${discarding ? " danger" : ""}`,
              type: "button",
              text: inFlight === "discard" ? t("action.working") : t(discarding ? "action.discard.confirm" : "action.discard"),
              disabled: busy,
              onclick: () => (discarding ? runStationAction(name, "discard") : armDiscard(name)),
            }),
          );
          if (discarding) cost = t("cost.discard", { id: handover.before });
        }
      } else if (handover.changes) {
        buttons.push(
          h("button", {
            class: "button",
            type: "button",
            text: inFlight === "changes" ? t("action.working") : t("action.changes"),
            title: t("cost.changes"),
            disabled: busy,
            onclick: () => runStationAction(name, "changes"),
          }),
        );
      }
      buttons.push(
        h("button", {
          class: "button primary",
          type: "button",
          text: inFlight === action ? t("action.working") : t(`action.${action}`),
          disabled: busy,
          onclick: () => runStationAction(name, action),
        }),
      );
      if (!cost) {
        cost = mine
          ? `${t("cost.handback")} ${handover.before ? t("cost.handback.kept", { id: handover.before }) : t("cost.handback.notkept")}${logic.deskOf(view) ? ` ${t("cost.handback.desk")}` : ""}`
          : t("cost.takeover");
      }
    } else if (!cost) {
      cost = t(state === "stopped" ? "cost.stopped" : state === "failed" ? "cost.failed" : "cost.busy");
    }
    return { buttons, cost };
  }

  /* ------------------------------------------------- the target's screen */

  // The live view of a target (design 0022). `ui.screen` holds the last
  // picture; a loop of its own reads the next one and writes it into the
  // page without drawing the page again.
  const SCREEN_MIN_GAP_MS = 67; // at most 15 pictures a second
  const SCREEN_IDLE_MS = 400;

  function screenTarget(name) {
    const targets = ui.targets && ui.targets.env === name ? ui.targets.list : null;
    const shown = ui.screen && ui.screen.env === name && ui.screen.src ? ui.screen.name : null;
    return logic.liveTarget(targets, shown);
  }

  function screenBackend(env, name) {
    const known = ui.backend;
    return known && known.env === env && known.name === name ? known.backend : null;
  }

  function screenCaption(view, target) {
    const shown = ui.screen && ui.screen.env === view.list.name && ui.screen.name === target.name ? ui.screen : null;
    const parts = [t("screen.source", { name: target.name })];
    if (fastOn(view.list.name, target.name)) return parts.concat(t("screen.fast.live")).join(" · ");
    if (shown && shown.takenAt) parts.push(new Date(shown.takenAt).toLocaleTimeString(I.lang() === "zh" ? "zh-CN" : "en-GB"));
    if (target.state !== "running") parts.push(t("screen.stopped"));
    return parts.join(" · ");
  }

  function screenHint(view, target) {
    if (target.state !== "running") return t("screen.stopped.hint");
    if (!userControls(view)) return t("screen.watch");
    if (fastOn(view.list.name, target.name)) return t(target.pointer ? "screen.fast.pointer" : "screen.fast.keys");
    if (screenBackend(view.list.name, target.name) === "peer") {
      return t(target.pointer ? "screen.frames.pointer" : "screen.operate.keys");
    }
    return t(target.pointer ? "screen.operate.pointer" : "screen.operate.keys");
  }

  // The switch for the fast path, and what to say when it did not open.
  function screenFastLine(view, target) {
    if (!userControls(view) || target.state !== "running") return null;
    const name = view.list.name;
    // A peer target has no fast path at all: no switch, no failure, no retry.
    if (screenBackend(name, target.name) === "peer") return null;
    const failed = fast.failed && fast.failed.env === name && fast.failed.name === target.name;
    const parts = [];
    if (failed) parts.push(h("span", { class: "muted", text: t("screen.fast.failed") }));
    if (failed && ui.fastWanted) {
      parts.push(
        h("button", {
          class: "button quiet small",
          type: "button",
          text: t("screen.fast.retry"),
          onclick: () => {
            fast.failed = null;
            render(true);
          },
        }),
      );
    }
    parts.push(
      h("button", {
        class: "button quiet small",
        type: "button",
        text: t(ui.fastWanted ? "screen.fast.turnoff" : "screen.fast.turnon"),
        onclick: () => {
          ui.fastWanted = !ui.fastWanted;
          fast.failed = null;
          if (!ui.fastWanted) fastClose();
          render(true);
        },
      }),
    );
    return h("div", { class: "screen-fast row" }, ...parts);
  }

  function screenBlock(view) {
    if (!isLive(view)) return null;
    const name = view.list.name;
    const target = screenTarget(name);
    if (!target) return null;
    const shown = ui.screen && ui.screen.env === name && ui.screen.name === target.name ? ui.screen : null;
    const mine = userControls(view) && target.state === "running";
    const live = mine && fastOn(name, target.name);
    const img = h("img", {
      id: "screen-img",
      class: "screen-img",
      alt: t("screen.alt", { name: target.name }),
      draggable: "false",
      src: shown && shown.src ? shown.src : null,
    });
    const box = h(
      "div",
      {
        id: "screen-box",
        class: `screen${mine ? " mine" : ""}`,
        tabindex: "0",
        role: "application",
        "aria-label": t("screen.alt", { name: target.name }),
        onfocus: () => {
          ui.screenFocused = true;
        },
        onblur: (event) => {
          // A box that is being replaced by a new drawing has not lost
          // the focus as far as the person is concerned.
          if (document.contains(event.currentTarget)) {
            ui.screenFocused = false;
            fastRelease();
            screenDragRelease();
          }
        },
        onkeydown: (event) => (live ? fastKey(event, true) : screenKey(event, name, target)),
        onkeyup: (event) => (live ? fastKey(event, false) : null),
        oncontextmenu: (event) => {
          if (live || target.pointer) event.preventDefault();
        },
        onwheel: (event) => (live ? fastWheel(event, target) : screenWheel(event, name, target)),
        onpointerdown: (event) => (live ? fastPoint(event, target, "down") : screenPointerDown(event, name, target)),
        onpointermove: (event) => (live ? fastPoint(event, target, "move") : screenPointerMove(event, name, target)),
        onpointerup: (event) => (live ? fastPoint(event, target, "up") : screenPointerUp(event, name, target)),
        onpointercancel: (event) => (live ? fastPoint(event, target, "up") : screenPointerCancel(event, name, target)),
      },
      live ? fast.canvas : img,
      live || (shown && shown.src) ? null : h("div", { class: "screen-empty", text: t("screen.waiting") }),
    );
    return h(
      "div",
      null,
      h("div", { class: "section-label", text: t("station.screen") }),
      box,
      h(
        "div",
        { class: "screen-line row" },
        h("span", { id: "screen-caption", class: "muted grow", text: screenCaption(view, target) }),
        h("span", { class: mine ? "screen-mode mine" : "screen-mode", text: screenHint(view, target) }),
      ),
      screenFastLine(view, target),
    );
  }

  // The workspace's own display (design 0024 §5): a small picture to look
  // at, read once a second while it can be seen. Nothing typed or clicked
  // here goes anywhere.
  const DESK_GAP_MS = 1000;

  function deskCaption(view, size) {
    const shown = ui.desk && ui.desk.env === view.list.name ? ui.desk : null;
    const parts = [t("desk.size", { width: size.width, height: size.height })];
    if (shown && shown.takenAt) parts.push(new Date(shown.takenAt).toLocaleTimeString(I.lang() === "zh" ? "zh-CN" : "en-GB"));
    return parts.join(" · ");
  }

  function deskBlock(view) {
    const size = logic.deskOf(view);
    if (!size) return null;
    const name = view.list.name;
    const shown = ui.desk && ui.desk.env === name ? ui.desk : null;
    const img = h("img", {
      id: "desk-img",
      class: "screen-img",
      alt: t("desk.alt", { name }),
      draggable: "false",
      src: shown && shown.src ? shown.src : null,
    });
    return h(
      "div",
      null,
      h("div", { class: "section-label", text: t("station.desk") }),
      h(
        "div",
        { id: "desk-box", class: "screen desk" },
        img,
        shown && shown.src ? null : h("div", { class: "screen-empty", text: t("desk.waiting") }),
      ),
      h(
        "div",
        { class: "screen-line row" },
        h("span", { id: "desk-caption", class: "muted grow", text: deskCaption(view, size) }),
        h("span", { class: "screen-mode", text: t("desk.readonly") }),
      ),
    );
  }

  async function deskTick() {
    try {
      const view = ui.view === "stations" && !document.hidden ? currentStation() : null;
      const size = view && logic.deskReads(view) ? logic.deskOf(view) : null;
      if (invoke && size) {
        const env = view.list.name;
        const same = ui.desk && ui.desk.env === env;
        const answer = await invoke("env_frame", { env, known: same ? ui.desk.digest : null });
        if (ui.selected === env) {
          const before = ui.desk;
          ui.desk = logic.deskNext(before, env, answer);
          if (ui.desk && (!before || before.src !== ui.desk.src)) {
            const img = $("desk-img");
            if (img && img.getAttribute("src")) img.src = ui.desk.src;
            else render(true);
          }
          const caption = $("desk-caption");
          if (caption && ui.desk) caption.textContent = deskCaption(view, size);
        }
      }
    } catch {
      // The next turn asks again.
    }
    setTimeout(deskTick, DESK_GAP_MS);
  }

  function currentStation() {
    if (!snapshot || !ui.selected) return null;
    return list(snapshot.stations).find((item) => item.list.name === ui.selected) || null;
  }

  // One turn of the loop: read a picture if somebody can see it.
  async function screenTick() {
    let wait = SCREEN_IDLE_MS;
    try {
      const shownView = ui.view === "stations" && !document.hidden ? currentStation() : null;
      const shownTarget = shownView && isLive(shownView) ? screenTarget(shownView.list.name) : null;
      // The fast path is open while the person controls a running target
      // that is on the page, and wants it; whatever ends that closes it.
      const mine = Boolean(invoke && shownTarget && shownTarget.state === "running" && userControls(shownView));
      const sameDrag = Boolean(
        screenDrag &&
          shownView &&
          shownTarget &&
          screenDrag.env === shownView.list.name &&
          screenDrag.name === shownTarget.name,
      );
      if (screenDrag && (!mine || !sameDrag)) screenDragRelease();
      const shownEnv = shownView ? shownView.list.name : null;
      const shownName = shownTarget ? shownTarget.name : null;
      if (logic.liveFastFailure(fast.failed, shownEnv, shownName) === null) {
        fast.failed = null;
      }
      if (!mine) {
        fast.failed = null;
        fast.nextCheck = 0;
      }
      if (fast.id !== null && !(mine && ui.fastWanted && fastOn(shownView.list.name, shownTarget.name))) await fastClose();
      if (mine && ui.fastWanted && fast.id === null && !fast.failed && Date.now() >= fast.nextCheck) {
        await fastOpen(shownView.list.name, shownTarget);
      }
      const view = shownView && document.hasFocus() ? shownView : null;
      const target = view ? shownTarget : null;
      // A stopped target keeps its last picture on the page; none is read.
      // Nor is one while the fast path draws it.
      if (invoke && target && target.state === "running" && !fastOn(view.list.name, target.name)) {
        const env = view.list.name;
        const same = ui.screen && ui.screen.env === env && ui.screen.name === target.name;
        const started = Date.now();
        const answer = await invoke("target_frame", { env, name: target.name, known: same ? ui.screen.digest : null });
        if (answer && answer.ok === true && ui.selected === env) {
          const data = answer.data || {};
          const frame = data.frame || {};
          if (!data.unchanged && data.png_base64) {
            ui.screen = {
              env,
              name: target.name,
              digest: frame.digest,
              src: `data:image/png;base64,${data.png_base64}`,
              width: frame.width,
              height: frame.height,
              takenAt: frame.taken_at,
            };
            const img = $("screen-img");
            if (img && img.getAttribute("src")) img.src = ui.screen.src;
            else render(true);
          } else if (same) ui.screen.takenAt = frame.taken_at || ui.screen.takenAt;
          const caption = $("screen-caption");
          if (caption) caption.textContent = screenCaption(view, target);
          wait = Math.max(0, SCREEN_MIN_GAP_MS - (Date.now() - started));
        } else wait = 1000; // not running just now, or busy: the last picture stays
      }
    } catch {
      wait = 1000;
    }
    setTimeout(screenTick, wait);
  }

  // Input from the person at the screen. Presses wait in a line and go out
  // in order, neighbours together; nothing is sent while the agent controls
  // the workspace (the host refuses it as well).
  const screenQueue = [];
  let screenSending = false;

  async function screenFlush(env, name) {
    if (screenSending) return;
    screenSending = true;
    try {
      while (screenQueue.length > 0) {
        const calls = logic.liveBatches(screenQueue.splice(0, screenQueue.length));
        for (const input of calls) {
          const answer = await invoke("target_input", { env, name, input });
          if (!answer || answer.ok !== true) {
            screenQueue.length = 0;
            showFailure(t("toast.failed.input", { name }), answer && answer.error);
            return;
          }
        }
      }
    } catch (error) {
      screenQueue.length = 0;
      showFailure(t("toast.failed.input", { name }), error);
    } finally {
      screenSending = false;
    }
  }

  function screenMine() {
    const view = currentStation();
    const target = view ? screenTarget(view.list.name) : null;
    return Boolean(invoke && view && userControls(view) && target && target.state === "running");
  }

  function screenKey(event, env, target) {
    if (!screenMine()) return;
    const press = logic.liveKey(event);
    if (!press) return;
    event.preventDefault();
    event.stopPropagation();
    screenQueue.push(press);
    screenFlush(env, target.name);
  }

  function screenSpot(event) {
    const img = $("screen-img");
    if (!img || !ui.screen) return null;
    const rect = img.getBoundingClientRect();
    return logic.livePoint(event.clientX - rect.left, event.clientY - rect.top, rect.width, rect.height, ui.screen.width, ui.screen.height);
  }

  // The slow way's pointer: press, moves and release become pointer actions
  // in `logic.js`. A drag ends at the picture's edge, the same as the fast
  // path; the coordinates go through the same conversion.
  let screenDrag = null; // { env, name, pointerId, state }
  let screenDragTimer = null;

  function screenDragStop() {
    if (screenDragTimer !== null) {
      clearTimeout(screenDragTimer);
      screenDragTimer = null;
    }
    screenDrag = null;
  }

  function screenDragRelease(spot) {
    if (!screenDrag) {
      screenDragStop();
      return;
    }
    const { env, name, state } = screenDrag;
    screenDragStop();
    const step = logic.liveDragAbort(state, spot || null);
    if (step.sends.length > 0) screenDragQueue(step.sends, env, name);
  }

  function screenDragAlive(env, name) {
    const view = currentStation();
    const target = view && screenTarget(view.list.name);
    return Boolean(
      screenMine() &&
        view &&
        view.list.name === env &&
        target &&
        target.name === name,
    );
  }

  function screenDragQueue(sends, env, name) {
    if (!sends || sends.length === 0) return;
    for (const batch of sends) screenQueue.push({ pointers: batch });
    screenFlush(env, name);
  }

  function screenDragSchedule(waitMs) {
    if (screenDragTimer !== null) {
      clearTimeout(screenDragTimer);
      screenDragTimer = null;
    }
    if (waitMs === null || waitMs === undefined) return;
    screenDragTimer = setTimeout(screenDragFlush, Math.max(0, waitMs));
  }

  function screenDragFlush() {
    screenDragTimer = null;
    if (!screenDrag) return;
    const { env, name, state } = screenDrag;
    if (!screenDragAlive(env, name)) {
      screenDragRelease();
      return;
    }
    const step = logic.liveDragFlush(state, Date.now());
    screenDrag.state = step.state;
    screenDragQueue(step.sends, env, name);
    screenDragSchedule(step.waitMs);
  }

  function screenPointerDown(event, env, target) {
    const box = $("screen-box");
    if (box) box.focus({ preventScroll: true });
    if (!screenMine() || !target.pointer) return;
    const spot = screenSpot(event);
    if (!spot) return;
    event.preventDefault();
    // A drag that leaves the picture still ends at the picture.
    if (box && box.setPointerCapture) {
      try {
        box.setPointerCapture(event.pointerId);
      } catch {
        // Not a pointer that can be held; the drag ends at the edge.
      }
    }
    if (screenDrag) screenDragRelease();
    const state = logic.liveDragStart(spot, event.button);
    if (!state) return;
    screenDrag = { env, name: target.name, pointerId: event.pointerId, state };
  }

  function screenPointerMove(event, env, target) {
    if (!screenDrag || screenDrag.env !== env || screenDrag.name !== target.name || screenDrag.pointerId !== event.pointerId) return;
    if (!screenDragAlive(env, target.name) || !target.pointer) {
      screenDragRelease();
      return;
    }
    const spot = screenSpot(event);
    if (!spot) return;
    const step = logic.liveDragMove(screenDrag.state, spot, Date.now());
    screenDrag.state = step.state;
    screenDragQueue(step.sends, env, target.name);
    screenDragSchedule(step.waitMs);
  }

  function screenPointerUp(event, env, target) {
    if (!screenDrag || screenDrag.env !== env || screenDrag.name !== target.name || screenDrag.pointerId !== event.pointerId) return;
    const drag = screenDrag;
    screenDragStop();
    const spot = screenSpot(event) || drag.state.last;
    if (!screenDragAlive(env, target.name) || !target.pointer) {
      const step = logic.liveDragAbort(drag.state, spot);
      if (step.sends.length > 0) screenDragQueue(step.sends, env, target.name);
      return;
    }
    const step = logic.liveDragEnd(drag.state, spot);
    screenDragQueue(step.sends, env, target.name);
  }

  function screenPointerCancel(event, env, target) {
    if (!screenDrag || screenDrag.env !== env || screenDrag.name !== target.name || screenDrag.pointerId !== event.pointerId) return;
    screenDragRelease(screenSpot(event));
  }

  function screenWheel(event, env, target) {
    if (!screenMine() || !target.pointer || !ui.screenFocused) return;
    const lines = logic.liveScroll(event.deltaY);
    const spot = screenSpot(event);
    if (!lines || !spot) return;
    event.preventDefault();
    // One scroll waiting is enough: a wheel sends many events.
    if (screenQueue.some((press) => press.pointer && press.pointer.startsWith("scroll:"))) return;
    screenQueue.push({ pointer: `move:${spot.x},${spot.y}` }, { pointer: `scroll:${lines}` });
    screenFlush(env, target.name);
  }

  // The fast path (design 0023 §4): one connection through the host, on
  // which the picture comes piece by piece and the keys and the pointer go
  // as they happen. The canvas is kept across drawings of the page.
  const FAST_WAIT_MS = 250;
  const FAST_CHECK_GAP_MS = 2000;
  const fast = {
    id: null,
    env: null,
    name: null,
    canvas: null,
    ctx: null,
    serial: null,
    failed: null, // { env, name } when the last opening did not work
    nextCheck: 0, // when to ask target.status again before trying to open
    held: new Set(), // the keys that are down in the target
    queue: [],
    sending: false,
  };

  function fastOn(env, name) {
    return fast.id !== null && fast.env === env && fast.name === name;
  }

  async function fastOpen(env, target) {
    const cached = screenBackend(env, target.name);
    let status = null;
    try {
      status = await invoke("read_method", {
        method: "target.status",
        params: { env, name: target.name },
      });
    } catch {
      status = null;
    }
    const live =
      status && status.ok === true && status.data && typeof status.data.backend === "string"
        ? status.data.backend
        : null;
    if (!logic.liveFastOpen(cached, live)) {
      // Not an emulated target (or the answer could not be had): do not
      // call target.display and do not report a failure.
      fast.failed = null;
      fast.nextCheck = Date.now() + FAST_CHECK_GAP_MS;
      if (typeof live === "string" && live !== cached) {
        ui.backend = { env, name: target.name, backend: live, at: Date.now() };
        render(true);
      }
      return;
    }
    if (live !== cached) {
      ui.backend = { env, name: target.name, backend: live, at: Date.now() };
    }
    fast.nextCheck = 0;
    if (screenDrag && screenDrag.env === env && screenDrag.name === target.name) screenDragRelease();
    let answer = null;
    try {
      answer = await invoke("display_open", { env, name: target.name });
    } catch {
      answer = null;
    }
    if (!answer || answer.ok !== true || !answer.data) {
      fast.failed = { env, name: target.name };
      render(true);
      return;
    }
    const canvas = document.createElement("canvas");
    canvas.id = "screen-canvas";
    canvas.className = "screen-img";
    canvas.width = answer.data.width;
    canvas.height = answer.data.height;
    Object.assign(fast, {
      id: answer.data.id,
      env,
      name: target.name,
      canvas,
      ctx: canvas.getContext("2d"),
      serial: null,
      failed: null,
    });
    fast.held.clear();
    fast.queue.length = 0;
    render(true);
    fastLoop(fast.id);
  }

  // Ask for the picture again and again; each answer waits at the host
  // until something changed.
  async function fastLoop(id) {
    let ended = true;
    while (fast.id === id) {
      let packet = null;
      try {
        packet = logic.displayPacket(await invoke("display_poll", { id, known: fast.serial, waitMs: FAST_WAIT_MS }));
      } catch {
        packet = null;
      }
      if (fast.id !== id) {
        ended = false;
        break;
      }
      if (!packet || packet.kind === "closed") break;
      if (packet.kind !== "piece") continue;
      if (fast.canvas.width !== packet.width || fast.canvas.height !== packet.height) {
        fast.canvas.width = packet.width;
        fast.canvas.height = packet.height;
      }
      if (packet.w > 0 && packet.h > 0) fast.ctx.putImageData(new ImageData(packet.pixels, packet.w, packet.h), packet.x, packet.y);
      fast.serial = packet.serial;
    }
    // It ended at the other side (a handback, the target stopped, the
    // connection broke): the slow way goes on from the picture it had.
    if (ended && fast.id === id) {
      const view = currentStation();
      const still = view && fast.env === view.list.name && userControls(view) && (screenTarget(fast.env) || {}).state === "running";
      if (still) fast.failed = { env: fast.env, name: fast.name };
      fastForget(true);
    }
  }

  // Drop the open display from the page. `keep`: its last picture stays
  // as the picture of the slow way until that reads a newer one.
  function fastForget(keep) {
    if (keep && fast.canvas && fast.serial !== null) {
      try {
        ui.screen = {
          env: fast.env,
          name: fast.name,
          digest: null,
          src: fast.canvas.toDataURL("image/png"),
          width: fast.canvas.width,
          height: fast.canvas.height,
          takenAt: new Date().toISOString(),
        };
      } catch {
        // The picture could not be kept; the slow way reads its own.
      }
    }
    Object.assign(fast, { id: null, env: null, name: null, canvas: null, ctx: null, serial: null, nextCheck: 0 });
    fast.held.clear();
    fast.queue.length = 0;
    render(true);
  }

  async function fastClose() {
    const id = fast.id;
    if (id === null) return;
    fastForget(true);
    try {
      await invoke("display_close", { id });
    } catch {
      // Closed at the host or not, the page has let go of it.
    }
  }

  function fastSend(touch) {
    if (fast.id === null) return;
    logic.fastQueue(fast.queue, touch);
    fastFlush();
  }

  async function fastFlush() {
    if (fast.sending) return;
    fast.sending = true;
    const id = fast.id;
    try {
      while (fast.queue.length > 0 && fast.id === id) {
        const answer = await invoke("display_touch", { id, touches: fast.queue.splice(0, 64) });
        // A display that closed is noticed by the loop that reads it.
        if (!answer || answer.ok !== true) fast.queue.length = 0;
      }
    } catch {
      fast.queue.length = 0;
    } finally {
      fast.sending = false;
    }
  }

  // Every key that is down in the target goes up: the person looked away,
  // or pressed a command key (after which this page is not told of
  // releases).
  function fastRelease() {
    for (const code of fast.held) fastSend({ kind: "key", code, down: false });
    fast.held.clear();
  }

  function fastKey(event, down) {
    if (fast.id === null) return;
    if (event.key === "Meta" || event.metaKey) {
      fastRelease();
      return;
    }
    const touches = logic.fastKeys(event, down);
    if (touches.length === 0) return;
    event.preventDefault();
    event.stopPropagation();
    for (const touch of touches) {
      if (touch.down) fast.held.add(touch.code);
      else fast.held.delete(touch.code);
      fastSend(touch);
    }
  }

  function fastSpot(event) {
    if (!fast.canvas) return null;
    const rect = fast.canvas.getBoundingClientRect();
    return logic.livePoint(event.clientX - rect.left, event.clientY - rect.top, rect.width, rect.height, fast.canvas.width, fast.canvas.height);
  }

  function fastPoint(event, target, what) {
    const box = $("screen-box");
    if (what === "down") {
      if (box) box.focus({ preventScroll: true });
      // A drag that leaves the picture still ends at the picture.
      if (box && box.setPointerCapture) {
        try {
          box.setPointerCapture(event.pointerId);
        } catch {
          // Not a pointer that can be held; the drag ends at the edge.
        }
      }
    }
    if (fast.id === null || !target.pointer) return;
    const spot = fastSpot(event);
    if (!spot) return;
    if (what !== "move") event.preventDefault();
    fastSend({ kind: "pointer", x: spot.x, y: spot.y, buttons: logic.fastButtons(event.buttons) });
  }

  function fastWheel(event, target) {
    if (fast.id === null || !target.pointer || !ui.screenFocused) return;
    const lines = logic.liveScroll(event.deltaY);
    const spot = fastSpot(event);
    if (!lines || !spot) return;
    event.preventDefault();
    // One wheel step waiting is enough: a wheel sends many events.
    if (fast.queue.some((touch) => touch.kind === "wheel")) return;
    fastSend({ kind: "wheel", x: spot.x, y: spot.y, lines });
  }

  // What crosses the boundary (design 0020 §5). Targets come from
  // `target.list`, read while the workspace is shown.
  function boundaryBlock(view) {
    const name = view.list.name;
    const targets = ui.targets && ui.targets.env === name ? ui.targets.list : null;
    loadCredentials(false);
    const credentials = logic.credentialsOn(ui.creds && ui.creds.state === "ready" ? ui.creds.list : null, name);
    const lines = logic.boundaryLines(view.status, credentials, isLive(view) ? targets : []);
    const block = h("div", null, h("div", { class: "section-label", text: t("station.boundary") }));
    for (const line of lines) {
      block.append(
        h(
          "div",
          { class: "line-row" },
          h("span", { class: "text", text: t(`boundary.${line.key}.${line.value}`, { n: line.count || 0, names: (line.names || []).join(t("list.sep")) }) }),
        ),
      );
    }
    return block;
  }

  async function readLive() {
    if (ui.view !== "stations" || !snapshot || !ui.selected) return;
    const env = ui.selected;
    const view = list(snapshot.stations).find((item) => item.list.name === env);
    if (!view) return;
    try {
      const answer = await invoke("read_method", { method: "target.list", params: { env } });
      const before = JSON.stringify(ui.targets);
      ui.targets = { env, list: answer.ok ? list(answer.data.targets) : null };
      if (JSON.stringify(ui.targets) !== before) render(true);
    } catch {
      // Keep what was read last.
    }
    if (ui.selected === env && ui.targets && ui.targets.env === env) {
      const shown = ui.screen && ui.screen.env === env && ui.screen.src ? ui.screen.name : null;
      const target = logic.liveTarget(ui.targets.list, shown);
      const shownBackend = (known) =>
        known ? JSON.stringify({ env: known.env, name: known.name, backend: known.backend }) : "null";
      const before = shownBackend(ui.backend);
      if (!target || target.state !== "running" || !target.display) {
        if (ui.backend && ui.backend.env === env) ui.backend = null;
      } else {
        const known = ui.backend;
        const fresh =
          known && known.env === env && known.name === target.name && Date.now() - known.at < 10000;
        if (!fresh) {
          try {
            const status = await invoke("read_method", {
              method: "target.status",
              params: { env, name: target.name },
            });
            if (status && status.ok === true && status.data && typeof status.data.backend === "string") {
              ui.backend = { env, name: target.name, backend: status.data.backend, at: Date.now() };
            }
          } catch {
            // The next poll tries again; do not open the fast path meanwhile.
          }
        }
      }
      if (ui.selected === env && shownBackend(ui.backend) !== before) render(true);
    }
    const job = list(snapshot.jobs).find((item) => item.env === env && ACTIVE_JOB.has(item.state));
    if (!job) {
      ui.live = null;
      return;
    }
    try {
      const answer = await invoke("read_method", { method: "job.logs", params: { job: job.job, tail: 500 } });
      if (!answer.ok) return;
      const text = logic.lastLines([answer.data.stdout, answer.data.stderr].filter(Boolean).join("\n"), 500);
      ui.live = { job: job.job, text };
      const node = $("live-output");
      if (node && node.textContent !== text) {
        const atEnd = node.scrollTop + node.clientHeight >= node.scrollHeight - 4;
        node.textContent = text || t("station.live.empty");
        if (atEnd) node.scrollTop = node.scrollHeight;
      }
    } catch {
      // Keep what was read last.
    }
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
    const endings = logic.heldEndings(snap.decided);
    const history = list(snap.history)
      .filter((record) => logic.recordPlace(record, endings) === name)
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
    // What it is doing, as it does it (design 0020 §5): the running job's
    // output, read on every tick and written into this block only.
    if (isLive(view) && running.length > 0) {
      const live = ui.live && ui.live.job === running[0].job ? ui.live.text : "";
      children.push(
        h(
          "div",
          null,
          h("div", { class: "section-label", text: t("station.live") }),
          h("pre", { id: "live-output", class: "live-output", "aria-live": "off", text: live || t("station.live.empty") }),
        ),
      );
    }
    const desk = deskBlock(view);
    if (desk) children.push(desk);
    const screen = screenBlock(view);
    if (screen) children.push(screen);
    children.push(boundaryBlock(view));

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
            h("span", { class: "text", text: logSentence(record, endings) }),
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
          onclick: () => openLog(name),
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
    // The page was drawn again while the person was typing into the
    // target's screen: the typing goes on.
    if (ui.screenFocused) {
      const box = $("screen-box");
      if (box) box.focus({ preventScroll: true });
      else ui.screenFocused = false;
    }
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
    pic.append(svg("circle", { class: `dot ${kind}`, cx: x, cy: mid, r: kind === "milestone" ? 6 : kind === "auto" ? 3 : kind === "handover" ? 3.5 : 4.5 }));
    return pic;
  }

  function nodeTitle(node) {
    if (node.kind === "handover") return t(node.label === "at handback" ? "tree.kind.handover.after" : "tree.kind.handover.before");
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

  // Confirmation marks sit apart from verdicts (design 0020 §4): a small
  // symbol and a word, never the verdict's filled colour.
  function reviewMark(node) {
    const state = logic.nodeReview(node);
    if (!state) return null;
    const symbol = state === "confirmed" ? "✓" : state === "rejected" ? "✕" : "○";
    const note = node.review && node.review.note ? `：${node.review.note}` : "";
    return h("span", { class: `review-mark ${state}`, title: t(`review.mark.${state}`) + note, text: `${symbol} ${t(`review.mark.${state}`)}` });
  }

  // The status band over the progress view (design 0020 §4): each live
  // workspace, who controls it, and what it is doing.
  function statusBand() {
    const live = list(snapshot && snapshot.stations).filter(isLive);
    if (live.length === 0) return null;
    return h(
      "div",
      { class: "status-band row", role: "list", "aria-label": t("band.label") },
      ...live.map((view) => {
        const name = view.list.name;
        const job = list(snapshot.jobs).find((item) => item.env === name && ACTIVE_JOB.has(item.state));
        const who = userControls(view) ? t("band.user") : t("band.agent");
        const doing = job ? jobName(job.kind) : t("band.idle");
        return h(
          "div",
          { class: "band-cell", role: "listitem" },
          h("div", { class: "title", text: name }),
          h("div", { class: "sub", text: `${who} · ${doing}` }),
        );
      }),
    );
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

    // The user's own decision on this node, with what they wrote (design
    // 0020 §4). Their words are theirs, so they are not marked as quoted.
    const review = node.review;
    if (logic.nodeReview(node)) {
      const block = h("div", null, h("div", { class: "section-label", text: t("tree.review") }));
      block.append(
        h(
          "div",
          { class: "row" },
          reviewMark(node),
          review.decided_at ? h("span", { class: "muted small", text: I.relative(review.decided_at, now) }) : null,
        ),
      );
      if (review.note) block.append(h("p", { text: t("tree.review.note", { note: review.note }) }));
      children.push(block);
    }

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
    const layout = logic.treeRows(tree, { all: full, frontier: true });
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
          h("span", { class: "first" }, h("span", { class: "name", text: nodeTitle(node) }), verdictMark(logic.nodeVerdict(node)), reviewMark(node), hereMark(node)),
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
    const children = [head, statusBand(), ...notes, ...shown.map((tree) => treeCard(tree, now))].filter(Boolean);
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

  /* ------------------------------------------ M4: evidence (design 0020 §6) */

  const VERDICTS = ["all", "pass", "fail", "inconclusive"];
  const SINCE_CHOICES = ["all", "hour", "day", "week"];
  const NARROWING = ["check", "image", "job"];
  const EVIDENCE_FILTER = { verdict: "all", workspace: "all", since: "all", check: null, image: null, job: null };

  async function readEvidenceList() {
    try {
      const answer = await invoke("read_method", { method: "evidence.list", params: logic.evidenceQuery(ui.evidence.filter) });
      ui.evidence.list = answer.ok ? list(answer.data.evidence).slice().reverse() : [];
      ui.evidence.error = answer.ok ? null : answer.error;
    } catch (error) {
      ui.evidence.error = { message: String(error) };
    }
    ui.evidence.stamp += 1;
    render(true);
  }

  // Narrow the list from an opened piece of evidence: only that, with the
  // other filters cleared, so the list says exactly what the button said.
  function narrowEvidence(key, value) {
    ui.evidence = { ...ui.evidence, filter: { ...EVIDENCE_FILTER, [key]: value }, open: null, got: null, list: null };
    render(true);
    readEvidenceList();
  }

  async function openEvidence(id) {
    ui.evidence = { ...ui.evidence, open: id, got: null, frame: null, serial: null, verify: null, job: null, baseline: null };
    render(true);
    const still = () => ui.evidence.open === id;
    try {
      const answer = await invoke("read_method", { method: "evidence.get", params: { id } });
      if (!still()) return;
      if (!answer.ok) {
        ui.evidence.error = answer.error;
        render(true);
        return;
      }
      ui.evidence.got = answer.data;
      render(true);
      const manifest = answer.data.manifest;
      const picks = logic.evidencePicks(answer.data.files);
      for (const [key, path] of Object.entries(picks)) {
        if (!path) continue;
        const file = await invoke("evidence_file", { id, path });
        if (still() && file.ok) ui.evidence[key] = file.data;
      }
      // The job the evidence belongs to: a matrix or a bisection is drawn as
      // a table, a verdict with a baseline gets the baseline's result.
      if (manifest.job) {
        const status = await invoke("read_method", { method: "job.status", params: { job: manifest.job } });
        if (!still()) return;
        ui.evidence.job = status.ok ? { state: "ready", status: status.data } : { state: "gone" };
        const result = status.ok && status.data.result;
        if (manifest.baseline || (result && result.baseline)) {
          const baseline = await invoke("read_method", { method: "baseline.result", params: { job: manifest.job } });
          if (still() && baseline.ok) ui.evidence.baseline = baseline.data;
        }
      }
    } catch (error) {
      if (still()) ui.evidence.error = { message: String(error) };
    }
    ui.evidence.stamp += 1;
    render(true);
  }

  async function verifyEvidence(id) {
    ui.evidence.verify = { state: "checking" };
    render(true);
    try {
      const answer = await invoke("read_method", { method: "evidence.verify", params: { id } });
      ui.evidence.verify = answer.ok ? { state: "ok" } : { state: "bad", error: answer.error };
    } catch (error) {
      ui.evidence.verify = { state: "bad", error: { message: String(error) } };
    }
    ui.evidence.stamp += 1;
    render(true);
  }

  // A verdict as the tables show it: the semantic colour with its word, so
  // the colour is never the only sign (0007 §6).
  const verdictCell = (verdict) =>
    verdict ? h("span", { class: `verdict ${verdict}`, text: t(`verdict.${verdict}`) }) : h("span", { class: "muted", text: "—" });

  const evidenceLink = (id) =>
    id
      ? h("button", { class: "link-button", type: "button", text: id, onclick: () => openEvidence(id) })
      : h("span", { class: "muted", text: "—" });

  function resultTable(caption, head, rows) {
    return h(
      "div",
      { class: "table-wrap" },
      h(
        "table",
        { class: "result-table" },
        h("caption", { class: "section-label", text: caption }),
        h("thead", null, h("tr", null, ...head.map((text) => h("th", { scope: "col", text })))),
        h("tbody", null, ...rows),
      ),
    );
  }

  const tableRow = (current, ...cells) =>
    h("tr", { class: current ? "current" : null, "aria-current": current ? "true" : null }, ...cells.map((cell) => h("td", null, cell)));

  function jobCard(manifest) {
    const job = ui.evidence.job;
    if (!job) return null;
    if (job.state === "gone") {
      return h("p", { class: "muted small", text: t("evidence.job.gone", { job: manifest.job }) });
    }
    const table = logic.jobTable(job.status, manifest.id);
    if (!table) return null;
    if (table.kind === "matrix") {
      return h(
        "div",
        { class: "card item stack" },
        h("div", { class: "row" }, h("div", { class: "title grow", text: t("evidence.matrix.title") }), verdictCell(table.verdict)),
        resultTable(
          t("evidence.matrix.caption", { n: table.rows.length }),
          [t("evidence.col.cell"), ...table.columns, t("evidence.col.verdict"), t("evidence.col.note"), t("evidence.col.evidence")],
          table.rows.map((row) =>
            tableRow(
              row.current,
              String(row.cell),
              ...row.values.map((value) => h("code", { text: value })),
              verdictCell(row.verdict),
              row.notStarted ? t("evidence.not_started", { why: row.notStarted }) : row.note || "",
              evidenceLink(row.evidence),
            ),
          ),
        ),
      );
    }
    const ends =
      table.firstBad || table.lastGood
        ? t("evidence.bisect.ends", { bad: (table.firstBad || "—").slice(0, 12), good: (table.lastGood || "—").slice(0, 12) })
        : null;
    return h(
      "div",
      { class: "card item stack" },
      h("div", { class: "title", text: t("evidence.bisect.title") }),
      h("p", { class: "muted", text: `${t(`evidence.bisect.status.${table.status}`)}${ends ? ` · ${ends}` : ""}` }),
      resultTable(
        t("evidence.bisect.caption", { n: table.rows.length, all: table.candidates }),
        [t("evidence.col.commit"), t("evidence.col.subject"), t("evidence.col.build"), t("evidence.col.verdict"), t("evidence.col.class"), t("evidence.col.evidence")],
        table.rows.map((row) =>
          tableRow(
            row.current,
            h("code", { text: row.commit }),
            row.subject,
            row.build === null ? "—" : String(row.build),
            verdictCell(row.verdict),
            t(`evidence.class.${row.cls}`),
            evidenceLink(row.evidence),
          ),
        ),
      ),
    );
  }

  function baselineCard(manifest, now) {
    const table = logic.baselineTable(ui.evidence.baseline, manifest.id);
    if (!table) return null;
    return h(
      "div",
      { class: "card item stack" },
      h(
        "div",
        { class: "row" },
        h("div", { class: "title grow", text: t("evidence.base.title") }),
        h("span", { class: "muted", text: t("evidence.base.overall") }),
        verdictCell(table.overall),
      ),
      h("p", { class: "muted", text: t("evidence.base.own", { verdict: t(`verdict.${table.own}`) }) }),
      resultTable(
        t("evidence.base.checks"),
        [t("evidence.col.check"), t("evidence.col.verdict"), t("evidence.col.note"), t("evidence.col.evidence")],
        table.checks.map((check) => tableRow(check.current, check.name, verdictCell(check.verdict), check.note || "", evidenceLink(check.evidence))),
      ),
      table.deviations.length === 0
        ? h("p", { class: "muted", text: t("evidence.base.none") })
        : resultTable(
            t("evidence.base.deviations"),
            [t("evidence.col.deviation"), t("evidence.col.verdict"), t("evidence.col.note"), t("evidence.col.waiver")],
            table.deviations.map((deviation) =>
              tableRow(
                false,
                h("code", { text: deviation.id }),
                verdictCell(deviation.verdict),
                deviation.whole ? t("evidence.base.whole", { reason: deviation.note || "" }) : deviation.note || "",
                deviation.waiver
                  ? h(
                      "span",
                      null,
                      h("span", { text: t("evidence.base.waived", { when: I.relative(deviation.waiver.approved_at, now) }) }),
                      h("span", { class: "quoted", title: t("quoted.agent_note"), text: deviation.waiver.reason }),
                    )
                  : t("evidence.base.not_waived"),
              ),
            ),
          ),
    );
  }

  function zoomFrame(source) {
    const close = h("button", { class: "button", type: "button", text: t("evidence.zoom.close") });
    const dialog = h("dialog", { class: "zoom", "aria-label": t("evidence.frame") }, h("img", { src: source, alt: t("evidence.frame") }), h("div", { class: "row" }, close));
    close.addEventListener("click", () => dialog.close());
    dialog.addEventListener("click", (event) => {
      if (event.target === dialog) dialog.close();
    });
    dialog.addEventListener("close", () => dialog.remove());
    document.body.append(dialog);
    dialog.showModal();
    close.focus();
  }

  function evidenceDetail(now) {
    const state = ui.evidence;
    const back = h(
      "div",
      { class: "row" },
      h("button", {
        class: "button quiet small",
        type: "button",
        text: t("evidence.back"),
        onclick: () => {
          ui.evidence = { ...state, open: null, got: null };
          render(true);
        },
      }),
    );
    if (!state.got) return [back, viewHead(state.open, t("evidence.loading"))];
    const manifest = state.got.manifest;
    const origin = manifest.origin && manifest.origin.checkpoint ? `${manifest.origin.workspace}:${manifest.origin.checkpoint}` : manifest.workspace;
    const head = viewHead(
      `${manifest.id} · ${t(`verdict.${manifest.verdict}`)}`,
      t("evidence.line", { node: origin, when: I.relative(manifest.created_at, now) }),
    );
    const file = manifest.inputs && manifest.inputs.check_file;
    const label = manifest.baseline
      ? t("evidence.baseline", { name: manifest.baseline.name, check: manifest.baseline.check })
      : manifest.matrix
        ? t("evidence.matrix", { cell: manifest.matrix.cell, cells: manifest.matrix.cells })
        : manifest.bisect
          ? t("evidence.bisect", { commit: String(manifest.bisect.commit).slice(0, 12) })
          : null;
    const steps = h("div", { class: "card item stack" }, h("div", { class: "title", text: t("evidence.steps") }));
    for (const run of list(manifest.runs)) {
      if (list(manifest.runs).length > 1) steps.append(h("div", { class: "section-label", text: t("evidence.run", { n: run.run }) }));
      for (const step of list(run.steps)) {
        steps.append(
          h(
            "div",
            { class: "line-row" },
            h("span", { class: `verdict ${step.verdict}`, text: t(`verdict.${step.verdict}`) }),
            h("span", { class: "text", text: `${step.index}. ${step.kind}${step.reason ? ` · ${step.reason}` : ""}${step.detail ? ` · ${step.detail}` : ""}` }),
          ),
        );
      }
    }
    // The window cannot open a picture in a new one, so it is enlarged in
    // place: a modal dialog that Esc, the button or a click outside closes.
    const frame = state.frame
      ? h(
          "button",
          { class: "frame-button", type: "button", title: t("evidence.frame.open"), onclick: () => zoomFrame(state.frame.data) },
          h("img", { class: "evidence-frame", src: state.frame.data, alt: t("evidence.frame") }),
        )
      : null;
    const serial = state.serial
      ? details(
          `evidence-serial:${manifest.id}`,
          h("summary", { text: t(state.serial.truncated ? "evidence.serial.tail" : "evidence.serial") }),
          h("pre", { class: "live-output", text: state.serial.data }),
        )
      : null;
    const verify = state.verify;
    const verifyRow = h(
      "div",
      { class: "row" },
      h("button", { class: "button", type: "button", disabled: verify && verify.state === "checking", text: t("evidence.verify"), onclick: () => verifyEvidence(manifest.id) }),
      verify && verify.state !== "checking"
        ? h("span", { class: verify.state === "ok" ? "ok" : "problem", text: t(`evidence.verify.${verify.state}`) })
        : null,
    );
    const inputs = details(
      `evidence-inputs:${manifest.id}`,
      h("summary", { text: t("evidence.inputs") }),
      facts(list(manifest.inputs && manifest.inputs.files).map((input) => [input.path, `${input.role} · ${String(input.sha256).slice(0, 12)}…`])),
    );
    const narrowing = logic.evidenceNarrowing(manifest);
    const same = h(
      "div",
      { class: "chips" },
      ...NARROWING.filter((key) => narrowing[key]).map((key) =>
        h("button", { class: "chip-button", type: "button", text: t(`evidence.same.${key}`), onclick: () => narrowEvidence(key, narrowing[key]) }),
      ),
    );
    return [
      back,
      head,
      file ? h("p", { class: "muted" }, h("span", { text: t("evidence.check") }), h("code", { class: "quoted", title: t("quoted.check_file"), text: file })) : null,
      label ? h("p", { class: "muted", text: label }) : null,
      steps,
      frame,
      serial,
      jobCard(manifest),
      baselineCard(manifest, now),
      verifyRow,
      inputs,
      same,
    ];
  }

  function renderEvidence(now) {
    const root = $("view-evidence");
    if (!ui.evidence) {
      ui.evidence = { filter: { ...EVIDENCE_FILTER }, list: null, open: null, stamp: 0, error: null };
      readEvidenceList();
    }
    if (ui.evidence.open) {
      root.replaceChildren(...evidenceDetail(now).filter(Boolean));
      return;
    }
    const filter = ui.evidence.filter;
    const chip = (key, value, label) =>
      h("button", {
        class: "chip-button",
        type: "button",
        "aria-pressed": filter[key] === value ? "true" : "false",
        text: label,
        onclick: () => {
          ui.evidence.filter = { ...filter, [key]: value };
          readEvidenceList();
        },
      });
    const workspaces = ["all", ...new Set(list(snapshot && snapshot.stations).map((view) => view.list.name))];
    const narrowed = NARROWING.filter((key) => filter[key]);
    const children = [
      viewHead(t("evidence.title"), t("evidence.sub")),
      h("div", { class: "chips", role: "group", "aria-label": t("evidence.filter.verdict") }, ...VERDICTS.map((value) => chip("verdict", value, value === "all" ? t("log.all") : t(`verdict.${value}`)))),
      h("div", { class: "chips", role: "group", "aria-label": t("evidence.filter.workspace") }, ...workspaces.map((value) => chip("workspace", value, value === "all" ? t("log.all") : value))),
      h("div", { class: "chips", role: "group", "aria-label": t("evidence.filter.since") }, ...SINCE_CHOICES.map((value) => chip("since", value, t(`evidence.since.${value}`)))),
      narrowed.length > 0
        ? h(
            "div",
            { class: "chips" },
            ...narrowed.map((key) =>
              h("button", {
                class: "chip-button",
                type: "button",
                "aria-pressed": "true",
                title: t("evidence.narrow.clear"),
                text: `${t(`evidence.narrow.${key}`, { value: key === "job" ? filter[key] : `${filter[key].slice(0, 12)}…` })} ×`,
                onclick: () => {
                  ui.evidence.filter = { ...filter, [key]: null };
                  readEvidenceList();
                },
              }),
            ),
          )
        : null,
    ];
    if (ui.evidence.error) children.push(h("p", { class: "problem", text: ui.evidence.error.message || "" }));
    const rows = ui.evidence.list;
    if (rows === null) children.push(h("p", { class: "muted", text: t("evidence.loading") }));
    else if (rows.length === 0) children.push(h("div", { class: "card empty-state" }, h("div", { class: "sub", text: t("evidence.none") })));
    else {
      children.push(
        h(
          "div",
          { class: "card list" },
          ...rows.map((row) =>
            h(
              "button",
              { class: "line-row evidence-row", type: "button", onclick: () => openEvidence(row.id) },
              h("span", { class: `verdict ${row.verdict}`, text: t(`verdict.${row.verdict}`) }),
              h(
                "span",
                { class: "text" },
                h("span", { text: t("evidence.row", { id: row.id, env: row.workspace }) + (row.reason ? ` · ${row.reason}` : "") }),
                row.check_file ? h("code", { class: "evidence-file", title: t("quoted.check_file"), text: row.check_file }) : null,
              ),
              row.problem ? h("span", { class: "problem", text: row.problem }) : null,
              h("span", { class: "when", text: I.relative(row.created_at, now) }),
            ),
          ),
        ),
      );
    }
    root.replaceChildren(...children.filter(Boolean));
  }

  // The record chain's check (design 0020 §7), read once per visit.
  async function readChain() {
    if (!invoke || ui.chain) return;
    ui.chain = { state: "loading" };
    try {
      const answer = await invoke("read_method", { method: "history.verify", params: {} });
      ui.chain = answer.ok ? { state: "ready", result: answer.data } : { state: "error", error: answer.error };
    } catch (error) {
      ui.chain = { state: "error", error: { message: String(error) } };
    }
    render(true);
  }

  function chainLine() {
    readChain();
    const chain = ui.chain;
    if (!chain || chain.state === "loading") return h("p", { class: "muted", text: t("chain.loading") });
    if (chain.state === "error") return h("p", { class: "problem", text: t("chain.unreadable") });
    const result = chain.result;
    if (result.ok) return h("p", { class: "muted", text: t("chain.ok", { n: result.lines }) });
    const broken = result.first_break || {};
    return h(
      "div",
      { class: "card item" },
      h("div", { class: "title problem", text: t("chain.broken.title", { line: broken.line || "?" }) }),
      h("div", { class: "sub", text: t("chain.broken.sub") }),
    );
  }

  function renderLog(snap, now) {
    const root = $("view-log");
    const records = snap ? list(snap.history).slice().reverse() : [];
    const endings = logic.heldEndings(snap ? snap.decided : []);
    const place = (record) => logic.recordPlace(record, endings);
    const targets = [];
    for (const view of snap ? list(snap.stations) : []) targets.push(view.list.name);
    for (const record of records) {
      let where = "";
      if (String(record.method).startsWith("env.")) where = record.target;
      else if (record.method === "approval.decide") where = place(record);
      if (where && !targets.includes(where)) targets.push(where);
    }
    // A workspace the History was opened for keeps its chip even when none
    // of the newest records name it (the list then says so), until another
    // chip is picked.
    if (ui.logOpenedFor && !targets.includes(ui.logOpenedFor)) targets.unshift(ui.logOpenedFor);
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
          if (id !== ui.logOpenedFor) ui.logOpenedFor = null;
          render(true);
        },
      });
    const filtered = records.filter((record) => ui.logFilter === "all" || place(record) === ui.logFilter);
    const children = [viewHead(t("log.title")), chainLine()];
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
              h("span", { class: "text", text: logSentence(record, endings) }),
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

  /* ---------------------------------- M4: approval rules (design 0020 §8) */

  const TIMEOUTS = [3600, 21600, 86400, 259200, 604800];

  async function loadRules() {
    if (!invoke || ui.rules) return;
    ui.rules = { state: "loading" };
    try {
      const answer = await invoke("read_method", { method: "gate.get", params: {} });
      ui.rules = answer.ok
        ? { state: "ready", now: answer.data, draft: { ...answer.data.gates, timeout: answer.data.approval_timeout_s } }
        : { state: "error", error: answer.error };
    } catch (error) {
      ui.rules = { state: "error", error: { message: String(error) } };
    }
    render(true);
  }

  async function saveRules() {
    const draft = ui.rules.draft;
    ui.rules = { ...ui.rules, state: "saving" };
    render(true);
    try {
      const answer = await invoke("gates_save", {
        gates: { rm: draft.rm, network: draft.network, credential: draft.credential },
        approvalTimeoutS: draft.timeout,
      });
      if (answer.outcome === "not_sent") showToast("warn", t(`decide.owner.${answer.owner}`));
      else if (answer.outcome === "refused") showFailure(t("rules.failed"), answer.error);
      else showToast("ok", t("rules.saved"));
    } catch (error) {
      showFailure(t("rules.failed"), error);
    }
    ui.rules = null;
    loadRules();
  }

  function rulesCard() {
    loadRules();
    const rules = ui.rules;
    const head = h("div", null, h("div", { class: "title", text: t("rules.title") }), h("div", { class: "sub", text: t("rules.sub") }));
    if (!rules || rules.state === "loading") return h("div", { class: "card item stack" }, head);
    if (rules.state === "error") {
      return h("div", { class: "card item stack" }, head, h("div", { class: "sub", text: (rules.error && rules.error.message) || "" }));
    }
    const draft = rules.draft;
    const toggle = (gate) =>
      h(
        "label",
        { class: "row" },
        h("input", {
          type: "checkbox",
          checked: draft[gate] ? "checked" : null,
          disabled: rules.state === "saving",
          onchange: (event) => {
            draft[gate] = event.target.checked;
          },
        }),
        h("span", { text: t(`rules.gate.${gate}`) }),
      );
    const always = (gate) => h("div", { class: "sub", text: t(`rules.always.${gate}`) });
    const timeout = h(
      "select",
      {
        "aria-label": t("rules.timeout"),
        disabled: rules.state === "saving",
        onchange: (event) => {
          draft.timeout = Number(event.target.value);
        },
      },
      ...TIMEOUTS.map((seconds) =>
        h("option", { value: String(seconds), selected: seconds === draft.timeout ? "selected" : null, text: I.duration(seconds * 1000) }),
      ),
    );
    const outside =
      rules.now && rules.now.source === "changed_outside" ? h("div", { class: "note", text: t("rules.changed_outside") }) : null;
    return h(
      "div",
      { class: "card item stack" },
      head,
      outside,
      toggle("rm"),
      toggle("network"),
      toggle("credential"),
      always("waiver"),
      always("release"),
      h("label", { class: "row" }, h("span", { text: t("rules.timeout") }), timeout),
      h(
        "div",
        { class: "row" },
        h("button", {
          class: "button primary",
          type: "button",
          disabled: rules.state === "saving",
          text: t("rules.save"),
          onclick: saveRules,
        }),
      ),
    );
  }

  /* ------------------------------------ M4: credentials (design 0016 §2) */

  // `credential.list` is read on Settings and on a workspace's page, at
  // most every few seconds: attaching is the agent's doing, so it changes
  // without the user.
  const CREDENTIALS_FRESH_MS = 5000;

  async function loadCredentials(force) {
    if (!invoke) return;
    const creds = ui.creds || (ui.creds = { state: "loading", list: null, at: 0, form: null, confirm: null, busy: null });
    if (creds.loading || (!force && creds.at && Date.now() - creds.at < CREDENTIALS_FRESH_MS)) return;
    creds.loading = true;
    creds.at = Date.now();
    let next;
    try {
      const answer = await invoke("read_method", { method: "credential.list", params: {} });
      next = answer.ok ? { state: "ready", list: list(answer.data.credentials), error: null } : { state: "error", error: answer.error };
    } catch (error) {
      next = { state: "error", error: { message: String(error) } };
    }
    creds.loading = false;
    const changed = JSON.stringify([creds.state, creds.list]) !== JSON.stringify([next.state, next.list || null]);
    Object.assign(creds, next);
    if (changed) render(true);
  }

  function credentialForm() {
    return { name: "", kind: "token", hosts: "", value: "", problems: [], saving: false };
  }

  function problemText(problem) {
    return t(`cred.problem.${problem.code}`, { hosts: (problem.hosts || []).join(t("list.sep")) });
  }

  async function saveCredential() {
    const creds = ui.creds;
    const form = creds.form;
    const taken = list(creds.list).map((entry) => entry.name);
    const draft = logic.credentialDraft(form, taken);
    form.problems = draft.problems;
    if (draft.problems.length > 0) {
      render(true);
      return;
    }
    form.saving = true;
    render(true);
    let answer;
    try {
      answer = await invoke("credential_add", {
        draft: { name: draft.name, kind: draft.kind, hosts: draft.hosts, value: draft.value },
      });
    } catch (error) {
      answer = { outcome: "refused", error: { message: String(error) } };
    }
    form.saving = false;
    if (answer.outcome === "done") {
      // The value leaves the page with the form.
      form.value = "";
      creds.form = null;
      showToast("ok", t("cred.saved", { name: draft.name }));
      loadCredentials(true);
    } else if (answer.outcome === "not_sent") {
      showToast("warn", t(`decide.owner.${answer.owner}`));
    } else {
      showFailure(t("cred.failed"), answer.error);
    }
    render(true);
  }

  async function removeCredential(name) {
    const creds = ui.creds;
    creds.busy = name;
    creds.confirm = null;
    render(true);
    let answer;
    try {
      answer = await invoke("credential_rm", { name });
    } catch (error) {
      answer = { outcome: "refused", error: { message: String(error) } };
    }
    creds.busy = null;
    if (answer.outcome === "done") showToast("ok", t("cred.removed", { name }));
    else showFailure(t("cred.remove.failed"), answer.error);
    loadCredentials(true);
    render(true);
  }

  async function detachCredential(env, name) {
    const creds = ui.creds;
    creds.busy = `${name}@${env}`;
    render(true);
    let answer;
    try {
      answer = await invoke("credential_detach", { env, name });
    } catch (error) {
      answer = { ok: false, error: { message: String(error) } };
    }
    creds.busy = null;
    if (answer.ok) showToast("ok", t("cred.detached", { name, env }));
    else showFailure(t("cred.detach.failed"), answer.error);
    loadCredentials(true);
    render(true);
  }

  function credentialRow(entry, now) {
    const creds = ui.creds;
    const busy = creds.busy === entry.name;
    const attached = list(entry.attached_to);
    const head = h(
      "div",
      { class: "row" },
      h(
        "div",
        { class: "grow" },
        h(
          "div",
          { class: "title" },
          h("span", { class: "mono", text: entry.name }),
          h("span", { class: "chip cred-kind", text: t(`cred.kind.${entry.kind}`) }),
        ),
        h("div", { class: "sub", text: t("cred.hosts", { hosts: list(entry.hosts).join(t("list.sep")) }) }),
        h("div", { class: "sub muted small", text: t("cred.added", { when: I.relative(entry.added_at, now) }) }),
      ),
      creds.confirm === entry.name
        ? null
        : h("button", {
            class: "button small danger",
            type: "button",
            disabled: busy,
            text: busy ? t("action.working") : t("cred.remove"),
            onclick: () => {
              creds.confirm = entry.name;
              render(true);
            },
          }),
    );
    const where =
      attached.length === 0
        ? h("div", { class: "sub muted", text: t("cred.attached.none") })
        : h(
            "div",
            { class: "chips cred-on" },
            h("span", { class: "sub", text: t("cred.attached") }),
            ...attached.map((env) =>
              h(
                "span",
                { class: "chip cred-env" },
                h("span", { class: "mono", text: env }),
                h("button", {
                  class: "button quiet small",
                  type: "button",
                  disabled: creds.busy === `${entry.name}@${env}`,
                  "aria-label": t("cred.detach.aria", { name: entry.name, env }),
                  text: t("cred.detach"),
                  onclick: () => detachCredential(env, entry.name),
                }),
              ),
            ),
          );
    const confirm =
      creds.confirm === entry.name
        ? h(
            "div",
            { class: "row cred-confirm" },
            h("span", { class: "grow", text: t("cred.remove.confirm", { name: entry.name }) }),
            h("button", {
              class: "button small",
              type: "button",
              text: t("cred.remove.cancel"),
              onclick: () => {
                creds.confirm = null;
                render(true);
              },
            }),
            h("button", { class: "button small danger", type: "button", text: t("cred.remove"), onclick: () => removeCredential(entry.name) }),
          )
        : null;
    return h("div", { class: "cred-row stack" }, head, where, confirm);
  }

  function credentialFormBlock() {
    const creds = ui.creds;
    const form = creds.form;
    const field = (key, label, control, hint) =>
      h("label", { class: "cred-field" }, h("span", { class: "name", text: label }), control, hint ? h("span", { class: "sub muted small", text: hint }) : null);
    const keep = (key) => (event) => {
      form[key] = event.target.value;
    };
    const name = h("input", {
      class: "note-input mono",
      type: "text",
      "data-field": "cred-name",
      value: form.name,
      autocomplete: "off",
      spellcheck: "false",
      placeholder: "github",
      disabled: form.saving,
      oninput: keep("name"),
    });
    const kind = h(
      "select",
      {
        "data-field": "cred-kind",
        disabled: form.saving,
        onchange: (event) => {
          form.kind = event.target.value;
          form.value = "";
          render(true);
        },
      },
      ...["token", "ssh"].map((value) => h("option", { value, selected: value === form.kind ? "selected" : null, text: t(`cred.kind.${value}`) })),
    );
    const hosts = h("input", {
      class: "note-input mono",
      type: "text",
      "data-field": "cred-hosts",
      value: form.hosts,
      autocomplete: "off",
      spellcheck: "false",
      placeholder: "github.com, git.example.com:8443",
      disabled: form.saving,
      oninput: keep("hosts"),
    });
    // The value: never echoed, never kept anywhere but this form's state,
    // which is dropped when the form closes.
    const value =
      form.kind === "ssh"
        ? h("textarea", {
            class: "note-input mono cred-key",
            rows: "6",
            "data-field": "cred-value",
            autocomplete: "off",
            spellcheck: "false",
            placeholder: "-----BEGIN OPENSSH PRIVATE KEY-----",
            disabled: form.saving,
            oninput: keep("value"),
          })
        : h("input", {
            class: "note-input mono",
            type: "password",
            "data-field": "cred-value",
            autocomplete: "off",
            spellcheck: "false",
            disabled: form.saving,
            oninput: keep("value"),
          });
    value.value = form.value;
    const problems = form.problems.length
      ? h("ul", { class: "cred-problems" }, ...form.problems.map((problem) => h("li", { text: problemText(problem) })))
      : null;
    return h(
      "div",
      { class: "cred-form stack" },
      field("name", t("cred.form.name"), name, t("cred.form.name.hint")),
      field("kind", t("cred.form.kind"), kind),
      field("hosts", t("cred.form.hosts"), hosts, t("cred.form.hosts.hint")),
      field("value", t(`cred.form.value.${form.kind}`), value, t(`cred.form.value.${form.kind}.hint`)),
      problems,
      h("div", { class: "sub muted small", text: t("cred.form.save.hint") }),
      h(
        "div",
        { class: "row" },
        h("button", {
          class: "button",
          type: "button",
          disabled: form.saving,
          text: t("cred.form.cancel"),
          onclick: () => {
            form.value = "";
            creds.form = null;
            render(true);
          },
        }),
        h("button", {
          class: "button primary",
          type: "button",
          disabled: form.saving,
          text: form.saving ? t("action.working") : t("cred.form.save"),
          onclick: saveCredential,
        }),
      ),
    );
  }

  function credentialsCard() {
    loadCredentials(false);
    const creds = ui.creds;
    const head = h(
      "div",
      null,
      h("div", { class: "title", text: t("cred.title") }),
      h("div", { class: "sub", text: t("cred.sub") }),
    );
    if (!creds || creds.state === "loading") return h("div", { class: "card item stack" }, head);
    if (creds.state === "error") {
      return h("div", { class: "card item stack" }, head, h("div", { class: "sub", text: (creds.error && creds.error.message) || "" }));
    }
    const now = new Date();
    const entries = list(creds.list);
    return h(
      "div",
      { class: "card item stack" },
      head,
      h("div", { class: "note cred-honest", text: t("cred.honest") }),
      entries.length === 0 ? h("div", { class: "sub muted", text: t("cred.none") }) : null,
      ...entries.map((entry) => credentialRow(entry, now)),
      creds.form
        ? credentialFormBlock()
        : h(
            "div",
            { class: "row" },
            h("button", {
              class: "button",
              type: "button",
              text: t("cred.add"),
              onclick: () => {
                creds.form = credentialForm();
                render(true);
                window.setTimeout(() => {
                  const first = document.querySelector('[data-field="cred-name"]');
                  if (first) first.focus();
                }, 0);
              },
            }),
          ),
    );
  }

  /* ---------------------------------- M4: notifications (design 0020 §9) */

  async function loadNotices() {
    if (!invoke || ui.notices) return;
    ui.notices = { state: "loading" };
    try {
      ui.notices = { state: "ready", now: await invoke("notices_get") };
    } catch (error) {
      ui.notices = { state: "error", error: { message: String(error) } };
    }
    render(true);
  }

  async function saveNotices(next) {
    ui.notices = { ...ui.notices, state: "saving", error: null };
    render(true);
    try {
      const answer = await invoke("notices_save", next);
      ui.notices = answer.ok
        ? { state: "ready", now: answer.data, error: null }
        : { ...ui.notices, state: "ready", error: answer.error };
    } catch (error) {
      ui.notices = { ...ui.notices, state: "ready", error: { message: String(error) } };
    }
    render(true);
  }

  // Each switch takes effect when it is flipped; there is nothing to approve
  // (turning one off only means hearing less).
  function noticesCard() {
    loadNotices();
    const notices = ui.notices;
    const head = h("div", null, h("div", { class: "title", text: t("notices.title") }), h("div", { class: "sub", text: t("notices.sub") }));
    if (!notices || notices.state === "loading") return h("div", { class: "card item stack" }, head);
    if (notices.state === "error") {
      return h("div", { class: "card item stack" }, head, h("div", { class: "sub", text: (notices.error && notices.error.message) || "" }));
    }
    const now = notices.now;
    const toggle = (key) =>
      h(
        "label",
        { class: "row" },
        h("input", {
          type: "checkbox",
          checked: now[key] ? "checked" : null,
          disabled: notices.state === "saving",
          onchange: (event) => saveNotices({ ...now, [key]: event.target.checked }),
        }),
        h("span", { text: t(`notices.${key}`) }),
      );
    return h(
      "div",
      { class: "card item stack" },
      head,
      toggle("approvals"),
      toggle("failures"),
      notices.error ? h("div", { class: "note", text: notices.error.message || t("notices.failed") }) : null,
    );
  }

  function renderSettings(snap) {
    const root = $("view-settings");
    // A redraw while the user types in a form keeps the field and the caret.
    const active = document.activeElement;
    const typing = active && root.contains(active) && active.dataset ? active.dataset.field : null;
    const caret = typing && typeof active.selectionStart === "number" ? [active.selectionStart, active.selectionEnd] : null;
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
      children.push(rulesCard());
      children.push(credentialsCard());
      children.push(noticesCard());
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
    if (typing) {
      const again = root.querySelector(`[data-field="${typing}"]`);
      if (again) {
        again.focus();
        if (caret) {
          try {
            again.setSelectionRange(caret[0], caret[1]);
          } catch {
            // Not every field has a caret.
          }
        }
      }
    }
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
  // A redraw replaces the view's elements, and the one that had the focus
  // with them. Where it was inside the view, the focus goes to the element
  // of the same kind and text in the same place (after a decision: the
  // same button of the next item); else to the list of decisions or the
  // view's first button, so a keyboard user does not start over at the top.
  function focusText(element) {
    return (element.innerText || element.value || element.getAttribute("aria-label") || "").trim();
  }

  function focusKey(root) {
    const active = document.activeElement;
    if (!root || !active || active === document.body || !root.contains(active)) return null;
    const text = focusText(active);
    const same = Array.from(root.querySelectorAll(active.tagName)).filter((element) => focusText(element) === text);
    return { tag: active.tagName, text, index: Math.max(0, same.indexOf(active)) };
  }

  function restoreFocus(root, key) {
    if (!root || !key) return;
    const active = document.activeElement;
    if (active && active !== document.body && document.contains(active)) return;
    const same = Array.from(root.querySelectorAll(key.tag)).filter(
      (element) => !element.disabled && focusText(element) === key.text,
    );
    const target =
      same[Math.min(key.index, same.length - 1)] ||
      root.querySelector(".decisions") ||
      root.querySelector("button:not([disabled]), [tabindex='0']");
    if (target) target.focus({ preventScroll: true });
  }

  function render(force) {
    const now = new Date();
    const inbox = snapshot ? deriveInbox(snapshot, ui.dismissed, now, pending) : [];
    const decisions = logic.pendingItems(pending, now.getTime());
    const signature = logic.redrawKey({
      snapshot,
      view: ui.view,
      lang: I.lang(),
      inboxIds: [
        ...decisions.map((item) => item.id),
        ...inbox.map((item) => item.id),
        `decide:${ui.decide.selected}:${ui.decide.noting}:${ui.decide.busy}`,
        ui.compare ? `compare:${ui.compare.key}:${ui.compare.state}` : "",
      ],
      nowMs: now.getTime(),
      trees,
    });
    if (!force && signature === lastSignature) return;
    lastSignature = signature;
    const viewRoot = $(`view-${ui.view}`);
    const kept = focusKey(viewRoot);
    renderShell(snapshot, inbox, decisions);
    if (ui.view === "inbox" && ui.compare) renderCompare();
    else if (ui.view === "inbox") renderInbox(snapshot, inbox, decisions);
    else if (ui.view === "stations") renderStations(snapshot, now);
    else if (ui.view === "tree") renderTree(now);
    else if (ui.view === "evidence") renderEvidence(now);
    else if (ui.view === "log") renderLog(snapshot, now);
    else if (ui.view === "settings") renderSettings(snapshot);
    if (snapshot) renderQuit(snapshot.quit);
    restoreFocus(viewRoot, kept);
  }

  /* ---------------------------------------------------------------- actions */

  function go(view) {
    if (!VIEWS.includes(view)) return;
    if (view !== "stations" && screenDrag) screenDragRelease();
    // The chain is checked again on each visit to Records; the evidence
    // list is read again on each visit to Evidence.
    if (view === "log" && ui.view !== "log") ui.chain = null;
    if (view === "evidence" && ui.view !== "evidence") ui.evidence = null;
    ui.view = view;
    ui.stopArmed = null;
    if (view === "builder" && window.SysembleBuilder) window.SysembleBuilder.ensureStarted();
    render(true);
    $("main").scrollTop = 0;
    if (view === "tree") refresh(); // do not wait for the next tick to read the trees
  }

  function openStation(name) {
    if (ui.selected && ui.selected !== name && screenDrag) screenDragRelease();
    ui.selected = name;
    go("stations");
  }

  // The History, narrowed to one workspace.
  function openLog(name) {
    ui.logFilter = name;
    ui.logShown = LOG_FIRST;
    ui.logOpenedFor = name;
    go("log");
  }

  // "Back to before the takeover" is asked twice, like stopping: the first
  // press shows what it costs, the second does it.
  function armDiscard(name) {
    ui.discardArmed = name;
    ui.stopArmed = null;
    if (stopTimer) clearTimeout(stopTimer);
    stopTimer = setTimeout(() => {
      ui.discardArmed = null;
      render(true);
    }, STOP_CONFIRM_MS);
    render(true);
  }

  function armStop(name) {
    ui.discardArmed = null;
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
    ui.discardArmed = null;
    render(true);
    try {
      const result = await invoke("station_action", { env, action });
      if (result && result.ok === true) {
        // A handover whose checkpoint could not be made still went through;
        // say so, in the interface's own words.
        const data = result.data || {};
        const unkept = (action === "takeover" || action === "handback") && !data.checkpoint && list(data.warnings).length > 0;
        showToast("ok", t(`toast.done.${action}`, { name: env }), unkept ? t(`toast.unkept.${action}`) : "");
      } else showFailure(t(`toast.failed.${action}`, { name: env }), result && result.error);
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
      try {
        pending = await invoke("pending_snapshot");
      } catch {
        // Keep what was read last; the next tick tries again.
      }
      readLive();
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
      if (!command && decisionKey(event)) {
        event.preventDefault();
        return;
      }
      if (command && ["1", "2", "3", "4", "5"].includes(event.key)) {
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
    screenTick();
    deskTick();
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
    // The menu bar's "N things need you" opens Pending (design 0020 §2).
    listen("show-view", (event) => {
      if (event && typeof event.payload === "string") go(event.payload);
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
