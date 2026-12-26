// The main window: To do, the machines, Records, Settings.
//
// What is shown comes from one `runtime_snapshot` call, polled every 1.5 s,
// and from reads a page makes for itself: a machine's page its tree, its
// evidence and its part of the operation record; Records its pages of both.
// The areas follow the questions a person has (design 0030): what needs me,
// what are my machines doing, what has been proven.
//
// Decisions are in logic.js, the parts in parts.js, the words in i18n.js.
// The reference builder lives in builder.js and starts only when opened.
(() => {
  "use strict";

  const I = window.I18N;
  const t = I.t;
  const logic = window.SysembleLogic;
  const { h, svg, icon, mark, markIcon, button, segmented, choice, facts, section, empty, copyText, copyButton, copyable, shortened, menuButton, closeMenu, sheet, formFields } = window.SysembleParts;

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
  const DAY_MS = 86400000;
  const TIMELINE_ROWS = 24; // rows of a timeline before "show everything"
  const MACHINE_FRESH_MS = 10000; // a machine's own data is read again after this, or when something was recorded
  const TARGETS_FRESH_MS = 6000; // the targets of the machines that are not on the page
  const ACTIVE_JOB = new Set(["queued", "running"]);
  const LINK_OK = new Set(["created", "updated", "unchanged"]);
  const SKILL_OK = new Set(["installed", "updated", "unchanged", "missing_parent"]);

  const $ = (id) => document.getElementById(id);

  const ui = {
    view: "inbox",
    selected: null, // the workspace on the machine's page
    picked: new Map(), // by workspace: the target picked in its switch, "" for the workspace itself
    detail: null, // { kind, id } shown in the rail of the machine's page
    trail: [], // the details one goes back through
    timelineFull: new Set(), // workspaces whose timeline is drawn whole
    machines: new Map(), // by workspace: { tree, evidence, history, seq, at, error }
    targets: new Map(), // by workspace: { list, at } from target.list
    auditRules: new Map(), // by language: what audit.rules answered, [] until it has
    inboxAll: false,
    // M4: what waits for the user's decision (design 0020 §2, §3).
    decide: { selected: 0, noting: false, note: "", busy: false },
    compare: null,
    records: null, // the Records page: filter, what was read, what is open
    evidence: new Map(), // by id: { got, frame, serial, verify, job, baseline, error }
    jobs: new Map(), // by id: { status, output, error }
    claims: new Map(), // by workspace: the answer of claim.list
    claimsError: new Map(), // by workspace: why its claims could not be read
    checks: new Map(), // by "workspace path": { status, at } from check.status
    chain: null, // the check of the record chain, once per visit to Records
    chainMissing: false, // this app has no commands for claims
    comparing: null, // the claim whose check is being run before and now
    claimsOpen: false, // the machine's page shows its claims in place of the picture
    backends: new Map(), // by "workspace/target": { backend, devices }, what kind of machine it is
    budget: null, // { text, at }: the runtime's summary, for the memory budget
    pending: null, // { env, action } while something is done to a workspace; `step`: which of its machines, null for itself
    kept: new Map(), // by "workspace/target": { seq, kept }, what was read of a suspended target
    fastWanted: true, // the live picture of a target opens when it can
    backend: null, // { env, name, backend, window, devices, forwards, suspend, at } from target.status
    closing: new Set(), // the forwards being closed, by their key
    windowSending: new Set(), // machines with a window command on its way
    windowActs: new Map(), // which command that is, by machine
    windowTurn: 0, // counts up when one starts and ends, and when a forward was opened or closed: an answer read across that is old
    desk: null, // the last picture of the workspace's own display (design 0024)
    openDetails: new Set(),
    dismissed: loadDismissed(),
    exports: loadExports(), // by evidence id: { dir, format, manifest, signed }, the last export of each
    signing: null, // { id, job }: a signature on its way
    forms: new Map(), // what was typed into the sheets that ask for paths
    carried: new Map(), // by what was asked for: the job that carries a file in or out, or replays
    removing: null, // the id of the imported state being removed
    states: null, // { state, states, replays, error }: the imported states, from state.list
    offline: null, // { state, now, error }: the switch for working without a network
    installs: null, // { list, error, images, imagesError }: from install.list and image.list
    installActs: new Map(), // what is being done to an installation ("deb") or a local image ("image:deb")
    installTurn: 0, // counts up when one of these starts and ends: a list read across that is old
  };
  let snapshot = null;
  let pending = null; // the last `pending_snapshot` (M4: what waits for a decision)
  let lastSignature = "";
  let polling = false;
  let stale = false; // the last snapshot read failed
  let toastTimer = null;

  /* ---------------------------------------------------------------- helpers */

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

  // Where evidence was exported to, so that it can be signed later too.
  function loadExports() {
    try {
      return new Map(JSON.parse(I.stored("sysemble.exports") || "[]"));
    } catch {
      return new Map();
    }
  }

  function keepExport(id, entry) {
    ui.exports.delete(id);
    ui.exports.set(id, entry);
    I.store("sysemble.exports", JSON.stringify([...ui.exports].slice(-100)));
  }

  function dismiss(id) {
    ui.dismissed.add(id);
    I.store("sysemble.dismissed", JSON.stringify([...ui.dismissed].slice(-200)));
    render(true);
  }

  // A <details> that stays open across re-renders.
  function details(key, summary, ...children) {
    const node = h("details", { open: ui.openDetails.has(key) }, typeof summary === "string" ? h("summary", { text: summary }) : summary, ...children);
    node.addEventListener("toggle", () => {
      if (node.open) ui.openDetails.add(key);
      else ui.openDetails.delete(key);
    });
    return node;
  }

  // Runtime errors in a page's own reads: one sentence, in place.
  const problem = (error) => (error ? h("p", { class: "problem", text: (error && error.message) || t("read.failed") }) : null);

  async function read(method, params) {
    try {
      return await invoke("read_method", { method, params });
    } catch (error) {
      return { ok: false, error: { message: String((error && error.message) || error) } };
    }
  }

  /* ----------------------------------------------------- reading a snapshot */

  function stateOf(view) {
    return (view.list && view.list.state) || "stopped";
  }

  function isLive(view) {
    const state = stateOf(view);
    return state !== "stopped" && state !== "failed" && state !== "archived";
  }

  function userControls(view) {
    const owner = view.list && view.list.owner;
    return isLive(view) && (owner === "user" || owner === "agent_to_user");
  }

  // Sentences one after the other.
  const sentences = (parts) => parts.filter(Boolean).join(I.lang() === "zh" ? "" : " ");

  // The word for the state of a workspace, and what is being done to it.
  function stateWord(view) {
    const doing = ui.pending && ui.pending.env === view.list.name && ui.pending.whole ? ui.pending.action : null;
    return t(`state.${logic.machineState(view, doing)}`);
  }

  function stationOf(name) {
    return list(snapshot && snapshot.stations).find((view) => view.list.name === name) || null;
  }

  function lastSeq() {
    const history = list(snapshot && snapshot.history);
    return history.length > 0 ? history[history.length - 1].seq : 0;
  }

  // When the user took the workspace over: the runtime's own note of it, or
  // else the operation history.
  function takeoverSince(snap, name) {
    const view = list(snap.stations).find((item) => item.list.name === name);
    const handover = view && view.status && view.status.handover;
    if (handover && !handover.returned_at && handover.taken_at) return handover.taken_at;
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

  // What needs the person besides the decisions, by group. Pure: snapshot
  // in, items out.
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
        group: "blocked",
        level: "warn",
        title: t("inbox.rules.title"),
        sub: t("inbox.rules.sub"),
        action: { label: t("inbox.rules.open"), go: "settings", part: "rules" },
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
        group: "blocked",
        level: "err",
        title: t("inbox.runtime.title"),
        sub: error.message || error.code,
        action: { label: t("inbox.diagnose"), go: "settings", part: "health" },
      });
    }

    // What is the matter with the computer itself is no missing component.
    const lacking = list(snap.runtime && snap.runtime.missing);
    const unfit = lacking.find((component) => component.kind === "host");
    if (unfit) {
      push({
        id: "host",
        group: "blocked",
        level: "err",
        title: t("inbox.host.title"),
        sub: unfit.detail,
        action: { label: t("inbox.diagnose"), go: "settings", part: "health" },
      });
    }
    const missing = lacking.filter((component) => component !== unfit);
    if (missing.length > 0) {
      push({
        id: "components",
        group: "blocked",
        level: "err",
        title: t("inbox.components.title", { n: missing.length }),
        sub: t("inbox.components.sub"),
        action: { label: t("inbox.diagnose"), go: "settings", part: "health" },
      });
    }
    const image = snap.setup && snap.setup.image;
    if (image && (image.status === "failed" || image.status === "unavailable")) {
      push({
        id: "image",
        group: "blocked",
        level: "err",
        title: t("inbox.image.title"),
        sub: image.error || "",
        action: { label: t("inbox.diagnose"), go: "settings", part: "health" },
      });
    }
    const link = snap.setup && snap.setup.provision && snap.setup.provision.cli_link;
    if (link && link.status === "error") {
      push({
        id: "cli",
        group: "blocked",
        level: "err",
        title: t("inbox.cli.title"),
        sub: t("inbox.cli.sub"),
        action: { label: t("inbox.diagnose"), go: "settings", part: "health" },
      });
    }

    for (const view of list(snap.stations)) {
      const name = view.list.name;
      if (stateOf(view) === "failed") {
        push({
          id: `failed:${name}`,
          group: "blocked",
          level: "err",
          title: t("inbox.failed.title", { name }),
          sub: (view.status_error && view.status_error.message) || t("inbox.failed.sub"),
          action: { label: t("machine.open", { name }), station: name },
        });
      } else if (view.status_error) {
        push({
          id: `unreadable:${name}`,
          group: "blocked",
          level: "warn",
          title: t("inbox.unreadable.title", { name }),
          sub: view.status_error.message || "",
          action: { label: t("machine.open", { name }), station: name },
        });
      }
      if (userControls(view)) {
        const since = takeoverSince(snap, name);
        const { waits } = logic.machineActions(view, targetsOf(name));
        push({
          id: `control:${name}`,
          group: "held",
          level: "warn",
          title: t("inbox.control.title", { name }),
          sub: [
            t("inbox.control.sub"),
            since ? t("inbox.control.since", { when: I.relative(since, now) }) : "",
            waits.length > 0 ? t("strip.user.waits", { names: waits.join(t("list.sep")) }) : "",
          ].filter(Boolean).join(" "),
          action: waits.length > 0 ? { label: t("machine.open", { name }), station: name } : { label: t("action.handback"), run: { env: name, action: "handback" } },
        });
      }
    }

    // The workspace while it is there; one that is gone (or never started,
    // because the request was not carried out) is looked up in Records.
    const stationNames = new Set(list(snap.stations).map((view) => view.list.name));
    const viewAction = (env) =>
      !env ? null : stationNames.has(env) ? { label: t("machine.open", { name: env }), station: env } : { label: t("inbox.records"), records: env };
    for (const { job, expired, ending } of logic.troubledJobs(list(snap.jobs), list(snap.decided), now.getTime(), DAY_MS)) {
      if (expired) {
        push({
          id: `job:${job.job}`,
          group: "notice",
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
        group: "failed",
        level: "err",
        dismissable: true,
        title: job.env
          ? t(job.state === "failed" ? "inbox.job.failed" : "inbox.job.interrupted", { name: job.env })
          : t("inbox.job.noenv"),
        sub: `${jobName(job.kind)} · ${I.relative(job.created_at, now)}`,
        action: { label: t("inbox.why"), job: job.job, env: job.env },
      });
    }

    for (const warning of list(snap.station_warnings)) {
      push({
        id: `warning:${warning}`,
        group: "notice",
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
    const base = String(kind || "").split(" ")[0];
    return t(I.has(`job.kind.${base}`) ? `job.kind.${base}` : "job.kind.other");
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
    const own = logic.installRecord(record);
    if (own) return t(`install.${done ? "did" : "tried"}.${own.act}`, { who, target: record.target || "", ...own }).trim();
    const kept = logic.suspendRecord(record);
    const act = kept && `suspend.${done ? "did" : "tried"}.${kept.act}`;
    if (act && I.has(act)) return t(act, { who, machine: machineName(record.target || "", kept.target) }).trim();
    const base = `op.${record.method}`;
    const key = done ? base : `${base}.tried`;
    const fallback = done ? "op.other" : "op.other.tried";
    const place = logic.markedPlace(record.target);
    const said = t(I.has(key) ? key : fallback, {
      who,
      target: place ? place.name : record.target || "",
      method: record.method || "",
    }).trim();
    const what = windowWords(record) || forwardWords(record);
    return what ? `${said} · ${what}` : said;
  }

  // The place of a row as it is shown: "Install deb" for an installation,
  // whose name could be a workspace's too.
  function placeWords(name) {
    const place = logic.markedPlace(name);
    return place ? t(`place.${place.kind}`, { name: place.name }) : name;
  }

  // What happened to the window, for the rows of the window methods.
  function windowWords(record) {
    const what = logic.windowRecord(record);
    if (!what) return "";
    if (what.text) return what.text;
    return (what.name ? `${what.name}: ` : "") + t(`window.asked.${what.act}`);
  }

  // Which forward was opened or closed, for the rows of the two methods.
  function forwardWords(record) {
    const what = logic.forwardRecord(record);
    if (!what) return "";
    const ends = [what.target, what.address || t("forward.free"), what.guestPort ? `→ ${what.guestPort}` : ""].filter(Boolean).join(" ");
    return t(`forward.did.${what.act}`, { ends });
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

  // The claims of a machine, counted: from the list, or, until that is read,
  // from the counts the machine's own status carries.
  function digestOf(name) {
    const view = stationOf(name);
    const counts = view && view.status && view.status.claims;
    return logic.claimsDigest(ui.claims.get(name) || (counts ? { counts } : null));
  }

  // The claims of each machine, one line per machine, above its items.
  function claimLines(snap) {
    return list(snap.stations)
      .map((view) => ({ id: `claims:${view.list.name}`, group: "claims", env: view.list.name, digest: digestOf(view.list.name) }))
      .filter((line) => line.digest);
  }

  // "7 claims: 4 confirmed by verdict, 1 refuted, 2 without evidence"
  function claimsText(digest) {
    return t("claims.line", { n: digest.total, parts: digest.parts.map((part) => t(`claims.part.${part.key}`, { n: part.n })).join(t("claims.sep")) });
  }

  function idleLine(snap) {
    const stations = list(snap.stations);
    if (stations.length === 0) return t("inbox.idle.none");
    const live = stations.filter(isLive);
    if (live.length === 0) {
      const kept = stations.filter(logic.keptOf).map((view) => view.list.name);
      return kept.length > 0 ? t("inbox.idle.suspended", { names: kept.join(t("list.sep")) }) : t("inbox.idle.stopped");
    }
    const active = list(snap.jobs).filter((job) => ACTIVE_JOB.has(job.state)).length;
    const names = live.map((view) => view.list.name).join(t("list.sep"));
    return (
      t("inbox.idle.agent", { names }) + (active > 0 ? ` ${t("inbox.idle.jobs", { n: active })}` : "")
    );
  }

  /* -------------------------------------------------------------- the shell */

  function toolbar(title, context, ...actions) {
    return h(
      "header",
      { class: "toolbar" },
      h("h1", { text: title, title }),
      context ? h("span", { class: "context", text: context, title: context }) : null,
      ...actions,
    );
  }

  // The part of a page that scrolls. It keeps its place across redraws as
  // long as `key` says it shows the same thing.
  const scroll = (key, extra, ...children) => h("div", { class: `scroll${extra ? ` ${extra}` : ""}`, "data-scroll": key }, ...children);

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
    count.setAttribute("aria-label", t("inbox.count", { n: waiting }));

    const pill = $("health-pill");
    const problems = snap ? setupProblems(snap).length + list(snap.errors).length : 0;
    const ready = Boolean(snap && snap.runtime && snap.runtime.ready);
    pill.hidden = !snap;
    pill.className = `small ${problems > 0 ? "problem" : "muted"}`;
    pill.textContent = t(problems > 0 ? "nav.health.bad" : ready ? "nav.health.ok" : "nav.health.starting");

    for (const node of document.querySelectorAll(".side > .nav-item, .side-foot .nav-item")) {
      const here = node.dataset.view === ui.view || (ui.view === "builder" && node.dataset.view === "settings");
      // On a machine's page the machine itself is marked, below.
      if (here && !(ui.view === "stations" && list(snap && snap.stations).length > 0)) node.setAttribute("aria-current", "page");
      else node.removeAttribute("aria-current");
    }
    for (const view of ["inbox", "stations", "installs", "records", "settings", "builder"]) $(`view-${view}`).hidden = view !== ui.view;
    $("preview-note").hidden = Boolean(invoke);
    $("stale-note").hidden = !stale;
    $("stale-note").textContent = t(snap ? "stale.note" : "stale.first");
    renderMachines(snap);
  }

  // The machines in the sidebar: a dot for the state, the name, a mark for
  // who is in control; the targets of a workspace below it.
  function renderMachines(snap) {
    const box = $("nav-machines");
    const kept = focusKey(box);
    const stations = sortedStations(snap);
    if (stations.length === 0) {
      box.replaceChildren(snap ? h("div", { class: "nav-empty", text: t("stations.none") }) : "", budgetBlock(stations) || "", ...installLinks());
      restoreFocus(box, kept);
      return;
    }
    const rows = [];
    for (const view of stations) {
      const name = view.list.name;
      const control = logic.controlOf(view);
      const targets = listedTargets(view);
      const here = ui.view === "stations" && ui.selected === name;
      const shown = here ? shownTarget(view) : null;
      const said = control === "off" || control === "failed" || control === "busy" || control === "suspended" ? stateWord(view) : t(`mark.${control}`);
      rows.push(
        h(
          "button",
          {
            class: "nav-item nav-machine",
            type: "button",
            title: `${name} · ${said}`,
            "aria-current": here && shown === null ? "page" : null,
            onclick: () => openStation(name, ""),
          },
          h("span", { class: `dot${control === "failed" ? " bad" : isLive(view) ? " run" : ""}` }),
          h("span", { class: "label", text: name }),
          control === "off" || control === "suspended" ? h("span", { class: "small muted", text: said }) : markIcon(control, said),
        ),
        ...targets.map((target) =>
          h(
            "button",
            {
              class: "nav-item nav-machine target",
              type: "button",
              title: targetSaid(view, target),
              "aria-label": targetSaid(view, target),
              "aria-current": here && shown === target.name ? "page" : null,
              onclick: () => openStation(name, target.name),
            },
            h("span", { class: `dot${target.state === "running" ? " run" : ""}` }),
            h("span", { class: "label", text: target.name }),
            targetRests(view, target) ? h("span", { class: "small muted", text: t("state.suspended") }) : null,
          ),
        ),
      );
    }
    box.replaceChildren(...rows, budgetBlock(stations) || "", ...installLinks());
    restoreFocus(box, kept);
  }

  // Below the machines the agent works in: the page of those a person
  // installs, and each of them. They are no workspaces and have no page of
  // their own.
  function installLinks() {
    if (!ui.installs || ui.installs.missing) return [];
    const here = ui.view === "installs";
    return [
      h("button", { class: "nav-item nav-installs", type: "button", title: t("installs.title"), "aria-current": here ? "page" : null, onclick: () => go("installs") }, icon("disc"), h("span", { class: "label", text: t("installs.nav") })),
      ...installsOf().map((install) => {
        const said = `${t("place.install", { name: install.name })} · ${t(`installs.state.${install.state}`)}`;
        return h(
          "button",
          { class: "nav-item nav-machine target", type: "button", title: said, "aria-label": said, onclick: () => openInstall(install.name) },
          h("span", { class: `dot${install.state === "running" ? " run" : ""}` }),
          h("span", { class: "label", text: install.name }),
        );
      }),
      ...beginningOf().map((one) => {
        const said = `${t("place.install", { name: one.name })} · ${beginningWords(one)}`;
        return h("button", { class: "nav-item nav-machine target", type: "button", title: said, "aria-label": said, onclick: () => openInstall(one.name) }, h("span", { class: "dot" }), h("span", { class: "label", text: one.name }));
      }),
      ...unreadableOf().map((one) => {
        const said = `${t("place.install", { name: one.name })} · ${t("installs.unreadable")}`;
        return h("button", { class: "nav-item nav-machine target", type: "button", title: said, "aria-label": said, onclick: () => openInstall(one.name) }, h("span", { class: "dot bad" }), h("span", { class: "label", text: one.name }));
      }),
    ];
  }

  // Whether a target is suspended: by itself, or, for one that runs inside
  // the workspace, with it.
  const targetRests = (view, target) => Boolean(target.kept || (target.state === "paused" && logic.keptOf(view)));

  // "Target main (of dev)", and that it is suspended when it is.
  const targetSaid = (view, target) => t("target.of", { name: target.name, env: view.list.name }) + (targetRests(view, target) ? ` · ${t("state.suspended")}` : "");

  // How much of the memory budget is taken, and what still fits.
  function budgetBlock(stations) {
    const budget = ui.budget && logic.machineBudget(ui.budget.text, [...stations.filter(isLive).map((view) => targetsOf(view.list.name)), logic.installMachines(installsOf(), ui.installs && ui.installs.beginning)]);
    if (!budget) return null;
    const gib = (mb) => (mb / 1024).toFixed(1).replace(/\.0$/, "");
    const used = t("budget.used", { used: gib(budget.used), limit: gib(budget.limit) });
    const room = budget.full ? t(`budget.full.${budget.full}`) : t("budget.room", { n: budget.room });
    return h(
      "div",
      { class: "budget", title: t("budget.title", { size: gib(budget.size), most: budget.most }) },
      h("div", { class: "budget-bar", role: "meter", "aria-label": t("budget.label"), "aria-valuemin": "0", "aria-valuemax": String(budget.limit), "aria-valuenow": String(budget.used), "aria-valuetext": used }, shareBar(budget.share)),
      h("div", { text: used }),
      h("div", { text: room }),
    );
  }

  function shareBar(share) {
    const bar = h("div", { class: "budget-used" });
    bar.style.width = `${Math.round(share * 100)}%`;
    return bar;
  }

  /* ------------------------------------------------------- To do: decisions */

  // What a held request asks for, in one line: "删除工位 dev", "dev 想通网".
  // `item` is an approval as `approval.list` gives it, or a Pending item.
  function gateTitle(item) {
    const gate = logic.grantOf(item);
    const asked = askedOf(item);
    if (!asked) return t(`decide.gate.${gate}`, { env: item.env || "" });
    const env = item.env || asked.env;
    if (gate === "forward") return t(asked.address ? "decide.gate.forward.named" : "decide.gate.forward.free", { machine: machineName(env, asked.target), address: asked.address, port: asked.guestPort });
    return t(`decide.gate.${gate}.named`, { env, name: asked.name || asked.target });
  }

  // What the runtime's sentence about a request names, for the gates whose
  // sentence says more than the workspace; null when it is not such a one.
  function askedOf(item) {
    const read = { credential: logic.credentialAsked, forward: logic.forwardAsked, outbound: logic.outboundAsked }[logic.grantOf(item)];
    return read ? read(item.summary) : null;
  }

  // "dev", or "target main of dev", within a sentence.
  const machineName = (env, target) => (target ? t("machine.target", { name: target, env }) : env);

  // How long the request itself waits: how long it has, and until when.
  function waitedText(item, now) {
    const parts = [];
    if (item.waitedMs !== null && item.waitedMs !== undefined) parts.push(t("decide.waited", { when: I.duration(item.waitedMs) }));
    if (item.leftMs !== null && item.leftMs !== undefined) {
      parts.push(t("decide.left", { when: I.until(new Date(now.getTime() + item.leftMs), now) }));
    }
    return parts.join(" · ");
  }

  // What is granted, to which machine, until when, and how to take it back.
  function grantFacts(item, now) {
    const grant = logic.approvalFacts(item);
    if (!grant) return null;
    const asked = askedOf(item);
    const env = item.env || (asked && asked.env) || "—";
    const view = stationOf(env);
    const names = { env, name: asked ? asked.name || asked.target : "" };
    if (asked && grant.gate === "credential") Object.assign(names, { hosts: asked.hosts.join(t("list.sep")), kind: t(`cred.kind.${asked.kind}`) });
    if (asked && grant.gate === "forward") Object.assign(names, { address: asked.address, port: asked.guestPort });
    const form = !asked ? "" : grant.gate === "forward" && !asked.address ? ".free" : ".named";
    const pairs = [
      // A signature is about a bundle, not about a machine; which one and
      // with which key stands in the request's own sentence. The same where
      // that sentence cannot be taken apart.
      grant.gate === "evidence_sign" || (!asked && (grant.gate === "forward" || grant.gate === "outbound")) ? ["grant.asked", item.summary] : null,
      grant.gate === "evidence_sign" ? null : ["grant.machine", asked && asked.target ? machineName(env, asked.target) : view ? `${env} · ${stateWord(view)}` : t("grant.machine.absent", names)],
      ["grant.allows", t(`grant.allows.${grant.gate}${form}`, names)],
      ["grant.until", [t(`grant.until.${grant.until}`, names), t(`grant.back.${grant.back}`, names)].join(I.lang() === "zh" ? "" : " ").trim()],
      ["grant.request", waitedText(item, now)],
    ];
    return h("dl", { class: "grant" }, ...pairs.filter(Boolean).flatMap(([key, text]) => [h("dt", { text: t(key) }), h("dd", { text })]));
  }

  function decisionRow(item, index, now) {
    const selected = index === ui.decide.selected;
    const busy = ui.decide.busy;
    const kind = selected ? "primary" : undefined;
    let title;
    let body;
    let buttons;
    if (item.kind === "approval") {
      title = gateTitle(item);
      body = grantFacts(item, now) || h("p", { class: "sub", text: waitedText(item, now) });
      buttons = [
        button(t("decide.approve"), () => act({ do: "approve", item }), { kind, symbol: item.needsOwner ? "lock" : undefined, title: t(item.needsOwner ? "decide.key.approve.owner" : "decide.key.approve"), disabled: busy }),
        button(
          t("decide.deny"),
          () => {
            ui.decide = { ...ui.decide, selected: index, noting: true, note: "" };
            render(true);
          },
          { title: t("decide.key.deny"), disabled: busy },
        ),
      ];
    } else {
      title = t("decide.review", { node: `${item.env}:${item.node}` });
      body = h(
        "div",
        { class: "sub" },
        item.agentNote ? h("div", { text: t("decide.agent.said", { text: item.agentNote }) }) : null,
        h("div", { text: waitedText(item, now) }),
      );
      buttons = [button(t("decide.open"), () => openCompare(item), { kind, title: t("decide.key.open"), disabled: busy })];
    }
    const symbol = { credential: "key", rm: "warn" }[item.gate] || "gate";
    const noting = selected && ui.decide.noting;
    const word = t(item.kind === "approval" ? "decide.note.deny" : "decide.note.reject");
    const input = noting
      ? h("input", {
          type: "text",
          "data-field": "decide-note",
          placeholder: word,
          "aria-label": word,
          value: ui.decide.note,
          oninput: (event) => {
            ui.decide.note = event.target.value;
          },
        })
      : null;
    if (input) window.setTimeout(() => input.isConnected && document.activeElement !== input && input.focus(), 0);
    return h(
      "article",
      { class: "decision", "aria-selected": selected ? "true" : "false", role: "option", title: item.kind === "approval" ? item.summary : "" },
      h(
        "div",
        { class: "todo" },
        item.kind === "approval" ? icon(symbol, "warn") : markIcon("waiting"),
        h("div", null, h("div", { class: "title", text: title }), body),
        h("div", { class: "actions" }, ...buttons),
      ),
      input ? h("div", { class: "note-line" }, input) : null,
    );
  }

  function decisionList(decisions, now) {
    return h(
      "div",
      { class: "list decisions", role: "listbox", tabindex: "0", "aria-label": t("decide.list") },
      ...decisions.map((item, index) => decisionRow(item, index, now)),
    );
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
    if (ui.view !== "inbox" || document.querySelector("dialog[open]")) return false;
    // A button that has the focus is pressed by Enter, a menu is moved in.
    if (event.target && (event.target.tagName === "SELECT" || (event.target.tagName === "BUTTON" && (event.key === "Enter" || event.key === " ")))) return false;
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
      if (key === "c" && ui.compare.item.review) act({ do: "confirm", item: ui.compare.item });
      else if (key === "r" && ui.compare.item.review) {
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

  // `item` is a request for confirmation from To do, or `{env, node}` for
  // any checkpoint, opened from a machine's timeline.
  async function openCompare(item) {
    const id = item.id || `node:${item.env}:${item.node}`;
    ui.compare = { key: id, item, from: ui.view, state: "loading", pack: null, error: null, noting: false };
    ui.view = "inbox";
    render(true);
    const answer = await read("review.pack", item.review ? { review: item.review } : { env: item.env, node: item.node });
    if (!ui.compare || ui.compare.key !== id) return;
    if (answer.ok) ui.compare = { ...ui.compare, state: "ready", pack: answer.data.pack };
    else ui.compare = { ...ui.compare, state: "error", error: answer.error };
    render(true);
  }

  function closeCompare() {
    if (ui.compare && ui.compare.from !== "inbox") ui.view = ui.compare.from;
    ui.compare = null;
    render(true);
  }

  // The disk differences between the two checkpoints: a job, shown where
  // every other job is shown.
  async function compareDisks() {
    const { item } = ui.compare;
    try {
      const answer = await invoke("review_changes", { env: item.env, node: item.node });
      if (answer && answer.ok === true) {
        ui.compare = null;
        openJob(answer.data.job, item.env);
      } else showFailure(t("toast.failed.changes", { name: item.env }), answer && answer.error);
    } catch (error) {
      showFailure(t("toast.failed.changes", { name: item.env }), error);
    }
  }

  function side(label, data) {
    if (!data) return h("div", { class: "side-box" }, h("div", { class: "sub", text: t("compare.none") }));
    const latest = list(data.verdicts).slice(-1)[0];
    return h(
      "div",
      { class: "side-box" },
      h("div", { class: "sub", text: label }),
      h("div", { class: "title", text: `${data.node.env}:${data.node.checkpoint}` }),
      latest
        ? h("div", { class: "marks" }, mark(latest.verdict), latest.reason ? h("span", { text: latest.reason }) : null, latest.evidence ? evidenceLink(latest.evidence) : null)
        : h("div", { class: "sub", text: t("compare.no.verdict") }),
      h("div", { class: "sub", text: t(data.repo_dirty === true ? "compare.repo.dirty" : data.repo_dirty === false ? "compare.repo.clean" : "compare.repo.unknown") }),
    );
  }

  function renderCompare() {
    const root = $("view-inbox");
    const compare = ui.compare;
    const back = button(t(compare.from === "inbox" ? "compare.back" : "compare.back.machine"), closeCompare, { kind: "quiet", symbol: "back" });
    const bar = (title, context) => h("header", { class: "toolbar" }, back, h("h1", { text: title }), context ? h("span", { class: "context", text: context, title: context }) : null);
    if (compare.state !== "ready") {
      root.replaceChildren(
        bar(t("compare.title"), compare.state === "loading" ? t("compare.loading") : ""),
        scroll("compare", null, h("div", { class: "compare" }, compare.state === "error" ? problem(compare.error || {}) : null)),
      );
      return;
    }
    const pack = compare.pack;
    const base = pack.base
      ? t(`compare.base.${pack.base.is}`, { node: `${pack.base.node.env}:${pack.base.node.checkpoint}` })
      : t("compare.base.none");
    const shown = logic.ruleTags(pack);
    const rules = h(
      "section",
      { class: "block", "aria-label": t("compare.rules") },
      h("h3", { class: "block-title", text: t("compare.rules") }),
      ...(shown.none !== null
        ? [h("p", { text: shown.none })]
        : shown.tags.map((tag) =>
            h(
              "div",
              { class: "rule-tag" },
              h("span", { class: "rule-word", text: tag.rule }),
              h("span", { text: tag.detail }),
              tag.quoted ? h("code", { class: "quoted", title: t(`quoted.${tag.quoted.from}`), text: tag.quoted.text }) : null,
            ),
          )),
    );
    const ops = list(pack.between);
    const opsShown = compare.allOps ? ops : ops.slice(-LIST_LIMIT);
    const between = section(
      t("compare.between", { n: ops.length + (pack.between_omitted || 0) }),
      ...opsShown.map((op) => h("div", { text: sentence(op) })),
      ops.length > opsShown.length
        ? button(
            t("inbox.more", { n: ops.length - opsShown.length }),
            () => {
              ui.compare.allOps = true;
              render(true);
            },
            { small: true },
          )
        : null,
      pack.between_note ? h("div", { class: "sub", text: pack.between_note }) : null,
    );
    const note = pack.agent_note
      ? h("blockquote", { class: "agent-note", title: t("quoted.agent_note"), text: t("decide.agent.said", { text: pack.agent_note.text }) })
      : null;
    const input = compare.noting
      ? h("input", {
          type: "text",
          "data-field": "compare-note",
          placeholder: t("decide.note.reject"),
          "aria-label": t("decide.note.reject"),
          value: ui.decide.note,
          oninput: (event) => {
            ui.decide.note = event.target.value;
          },
        })
      : null;
    if (input) window.setTimeout(() => input.isConnected && document.activeElement !== input && input.focus(), 0);
    // Only a request can be decided; a checkpoint opened from a timeline is
    // looked at.
    const footer = compare.item.review
      ? h(
          "footer",
          { class: "decide-bar" },
          input,
          button(t("decide.reject"), () => (compare.noting ? act({ do: "reject", item: compare.item }) : ((compare.noting = true), render(true))), { title: t("decide.key.reject"), disabled: ui.decide.busy }),
          button(t("decide.confirm"), () => act({ do: "confirm", item: compare.item }), { kind: "primary", title: t("decide.key.confirm"), disabled: ui.decide.busy }),
        )
      : null;
    root.replaceChildren(
      bar(`${pack.node.env}:${pack.node.checkpoint}`, base),
      scroll(
        "compare",
        null,
        h(
          "div",
          { class: "compare" },
          note,
          h("div", { class: "sides" }, side(t("compare.left"), pack.base_side), side(t("compare.right"), pack.node_side)),
          rules,
          between,
          pack.base ? h("div", { class: "marks" }, button(t("compare.disks"), compareDisks), h("span", { class: "sub", text: t("compare.disks.cost") })) : null,
        ),
      ),
      footer || "",
    );
  }

  /* --------------------------------------------------------------- To do */

  function inboxItem(item) {
    const action = item.action;
    const buttons = [];
    if (item.dismissable) buttons.push(button(t("inbox.dismiss"), () => dismiss(item.id), { kind: "quiet" }));
    if (action) {
      const waiting = Boolean(action.run && ui.pending && ui.pending.env === action.run.env);
      buttons.push(
        button(
          waiting ? t("action.working") : action.label,
          () => {
            if (action.go) go(action.go, action.part);
            else if (action.station) openStation(action.station);
            else if (action.records) openRecords({ machine: action.records });
            else if (action.job) openJob(action.job, action.env);
            else if (action.run) runStationAction(action.run.env, action.run.action);
          },
          { disabled: Boolean(action.run && ui.pending) },
        ),
      );
    }
    return h(
      "article",
      { class: "todo" },
      item.group === "held" ? markIcon("user") : icon(item.level === "warn" ? "warn" : "err", item.level),
      h("div", null, h("div", { class: "title", text: item.title }), item.sub ? h("div", { class: "sub", text: item.sub }) : null),
      h("div", { class: "actions" }, ...buttons),
    );
  }

  function claimsRow(line) {
    return h(
      "article",
      { class: "todo" },
      markIcon(line.digest.bad ? "refuted" : "claimed"),
      h("div", null, h("div", { class: "title", text: `${line.env} · ${claimsText(line.digest)}` }), h("div", { class: "sub", text: t("claims.about") })),
      h("div", { class: "actions" }, button(t("claims.open"), () => openClaims(line.env))),
    );
  }

  function pathHint(hint) {
    return h("div", { class: "path-hint" }, h("p", { class: "prose", text: t("setup.path.text") }), copyable(hint, t("setup.path.name")));
  }

  function setupCard(snap) {
    const image = installing(snap);
    const percent = image.percent || 0;
    const hint = snap.setup.provision && snap.setup.provision.path_hint;
    return h(
      "div",
      null,
      h(
        "div",
        { class: "setup" },
        h("div", { class: "title", text: t("setup.title") }),
        h("p", { class: "sub", text: `${t("setup.phase", { percent })} · ${t("setup.sub")}` }),
        h("progress", { max: "100", value: String(percent), "aria-label": t("setup.title") }),
      ),
      hint ? pathHint(hint) : null,
    );
  }

  function renderInbox(snap, inbox, decisions, now) {
    const root = $("view-inbox");
    if (!snap) {
      root.replaceChildren(toolbar(t("inbox.title"), invoke ? t("summary.starting") : ""), scroll("inbox"));
      return;
    }
    const total = inbox.length + decisions.length;
    const children = [];
    if (installing(snap)) children.push(setupCard(snap));
    const groups = logic.todoGroups([...claimLines(snap), ...decisions.map((item) => ({ ...item, group: "decide" })), ...inbox]);
    for (const { group, items } of groups) {
      children.push(h("h2", { class: "group-title", text: t(`todo.${group}`) }));
      if (group === "decide") {
        children.push(decisionList(decisions, now));
        continue;
      }
      if (group === "claims") {
        children.push(h("div", { class: "list" }, ...items.map(claimsRow)));
        continue;
      }
      const shown = ui.inboxAll ? items : items.slice(0, LIST_LIMIT);
      children.push(h("div", { class: "list" }, ...shown.map(inboxItem)));
      if (items.length > shown.length) {
        children.push(
          h(
            "div",
            { class: "records-foot" },
            button(t("inbox.more", { n: items.length - shown.length }), () => {
              ui.inboxAll = true;
              render(true);
            }),
          ),
        );
      }
    }
    if (total === 0 && !installing(snap)) children.push(empty("ok", t("inbox.empty.title"), idleLine(snap)));
    root.replaceChildren(toolbar(t("inbox.title"), total > 0 ? t("inbox.count", { n: total }) : ""), scroll("inbox", null, ...children));
  }

  /* ----------------------------------------------------- a machine's page */

  // Those that run, then those that are suspended, then the stopped ones.
  function sortedStations(snap) {
    const rank = (view) => (isLive(view) ? 0 : logic.keptOf(view) ? 1 : 2);
    return list(snap && snap.stations)
      .slice()
      .sort((a, b) => rank(a) - rank(b));
  }

  function jobIcon(state) {
    if (state === "succeeded") return icon("ok", "ok");
    if (state === "failed" || state === "interrupted") return icon("err", "err");
    if (ACTIVE_JOB.has(state)) return icon("run");
    return icon("stop");
  }

  // The targets of one workspace as last read; null while that is not known.
  function targetsOf(env) {
    const known = ui.targets.get(env);
    return known ? known.list : null;
  }

  const listedTargets = (view) => logic.listedTargets(view, targetsOf(view.list.name));

  // The target the page shows for this workspace, or null for the workspace.
  function shownTarget(view) {
    return logic.shownMachine(view, listedTargets(view), ui.picked.get(view.list.name));
  }

  // The targets of a workspace that are suspended.
  const keptNames = (env) => list(targetsOf(env)).filter((target) => target.kept).map((target) => target.name);

  // What a confirmation about this workspace has to take into account.
  function stakes(view) {
    const name = view.list.name;
    const credentials = logic.credentialsOn(ui.creds && ui.creds.state === "ready" ? ui.creds.list : null, name);
    return {
      running: isLive(view),
      mine: userControls(view),
      jobs: list(snapshot && snapshot.jobs).filter((job) => job.env === name && ACTIVE_JOB.has(job.state)).length,
      credentials: credentials ? credentials.length : 0,
      targets: list(targetsOf(name)).filter((target) => !target.kept).length,
      suspended: Boolean(logic.keptOf(view)),
      kept: keptNames(name).length,
    };
  }

  // Ask before doing: the words for what `logic.confirmation` decided.
  function ask(act, known, names, run) {
    const what = logic.confirmation(act, known);
    sheet({
      title: t(`ask.${act}.title`, names),
      effects: what.effects.map((code) => t(`effect.${code}`, names)),
      undo: t(`undo.${what.undo}`, names),
      label: t(`ask.${act}.go`, names),
      danger: what.danger,
      run,
    });
  }

  function askStop(name) {
    const view = stationOf(name);
    if (view) ask("down", stakes(view), { name, names: keptNames(name).join(t("list.sep")) }, () => runStationAction(name, "down"));
  }

  // The control strip: who is in control, what that means, and the one
  // button that changes it.
  function controlStrip(view, actions) {
    const name = view.list.name;
    const control = logic.controlOf(view);
    const doing = ui.pending && ui.pending.env === name ? ui.pending.action : null;
    const busy = Boolean(ui.pending) || [...ui.windowSending].some((key) => key.split("/")[0] === name);
    const since = control === "user" ? takeoverSince(snapshot, name) : null;
    // Being suspended or resumed: nothing else can be done to it meanwhile.
    const under = Boolean(doing && ui.pending.whole);
    const waits = actions.waits.length > 0 && !under ? t("strip.user.waits", { names: actions.waits.join(t("list.sep")) }) : null;
    let text;
    if (under) text = t("strip.busy");
    else if (control === "user" || control === "moving") {
      text = [
        t("strip.user"),
        waits || (logic.deskOf(view) ? t("strip.user.desk") : ""),
        actions.before ? "" : t("strip.user.unkept"),
      ].filter(Boolean).join(" ");
    } else if (control === "off") text = t("strip.off");
    else if (control === "failed") text = (view.status_error && view.status_error.message) || t("strip.failed");
    else if (control === "suspended") text = t(actions.resume ? "strip.suspended" : "strip.suspended.stuck");
    else text = t(`strip.${control}`);
    const word = control === "off" || control === "failed" || control === "busy" || control === "suspended" ? stateWord(view) : t(`mark.${control}`);
    const buttons = [];
    if (actions.discard) {
      buttons.push(
        button(
          doing === "discard" ? t("action.working") : t("action.discard"),
          () => ask("discard", {}, { name, id: actions.discard }, () => runStationAction(name, "discard")),
          { disabled: busy || Boolean(waits), title: waits, class: "button wide-only" },
        ),
      );
    }
    if (actions.primary) {
      buttons.push(button(doing === actions.primary ? t("action.working") : t(`action.${actions.primary}`), () => runStationAction(name, actions.primary), { kind: "primary", disabled: busy || Boolean(waits), title: waits }));
    }
    return h(
      "div",
      { class: `strip ${control}`, role: "region", "aria-label": t("strip.label") },
      // How long, once that is a minute or more.
      mark(control, { text: since && Date.now() - Date.parse(since) >= 60000 ? `${word} · ${t("strip.since", { when: I.duration(Date.now() - Date.parse(since)) })}` : word }),
      h("span", { class: "text", text }),
      h("div", { class: "actions" }, ...buttons),
    );
  }

  // Everything else that can be done to the machine.
  function moreItems(view, actions, target) {
    const name = view.list.name;
    const busy = Boolean(ui.pending);
    const items = [];
    if (actions.discard) {
      items.push({ label: t("action.discard"), note: actions.waits.length > 0 ? t("strip.user.waits", { names: actions.waits.join(t("list.sep")) }) : null, disabled: busy || actions.waits.length > 0, run: () => ask("discard", {}, { name, id: actions.discard }, () => runStationAction(name, "discard")) }, null);
    }
    if (actions.changes) items.push({ label: t("action.changes"), note: t("cost.changes"), disabled: busy, run: () => runStationAction(name, "changes") });
    if (target && target.display && screenBackend(name, target.name) === "emulated" && userControls(view) && target.state === "running") {
      items.push({ label: t(ui.fastWanted ? "screen.fast.turnoff" : "screen.fast.turnon"), run: toggleFast });
    }
    const offer = logic.forwardOffer(view, target, target ? targetKind(name, target.name) : null);
    const kept = logic.keptOf(view) || (target && target.kept);
    if (offer) items.push({ label: t("forward.menu"), note: offer.enabled ? null : t(kept ? "forward.menu.suspended" : "forward.menu.off"), disabled: !offer.enabled, run: () => askForward(name, target ? target.name : null) });
    // With more than one machine it says which one it is about.
    const suspend = logic.suspendOffer(view, target, target ? targetRead(name, target.name) : null);
    if (suspend) {
      const label = list(targetsOf(name)).length > 0 ? t("suspend.menu.of", { name: target ? target.name : name }) : t("suspend.menu");
      items.push({ label, note: suspend.enabled ? null : suspend.takeover ? t("suspend.menu.takeover") : suspend.reason || t("suspend.unknown"), disabled: busy || !suspend.enabled, run: () => askSuspend(name, target ? target.name : null) });
    }
    const grow = logic.growOffer(view, target);
    if (grow) items.push({ label: t("grow.menu"), note: grow.enabled ? null : t(`grow.menu.${grow.why}`), disabled: busy || !grow.enabled, run: () => askEnvGrow(name, logic.mainDiskOf(view)) });
    items.push(null);
    items.push({ label: t("machine.about"), run: () => showDetail({ kind: "about", id: target ? `${name} ${target.name}` : name }) });
    items.push({ label: t("machine.records"), run: () => openRecords({ machine: name }) });
    items.push({ label: t("machine.credentials"), run: () => go("settings", "credentials") });
    return items;
  }

  function machineBar(view, actions, target) {
    const name = view.list.name;
    const doing = ui.pending && ui.pending.env === name ? ui.pending.action : null;
    const busy = Boolean(ui.pending) || [...ui.windowSending].some((key) => key.split("/")[0] === name);
    const line = target
      ? windowLine(view, target.name, target.display ? screenWindow(name, target.name) : null, target.state === "running")
      : windowLine(view, null, logic.envWindow(view.status), stateOf(view) === "ready");
    const buttons = [...(line ? line.buttons : [])];
    if (actions.terminal) {
      buttons.push(button(doing === "terminal" ? t("action.working") : t("action.terminal"), () => runStationAction(name, "terminal"), { symbol: "terminal", disabled: busy, title: t("action.terminal.of", { name }) }));
    }
    if (actions.stop) buttons.push(button(doing === "down" ? t("action.working") : t("action.down"), () => askStop(name), { symbol: "power", disabled: busy, title: t("palette.down", { name }) }));
    buttons.push(menuButton(t("more"), () => moreItems(view, actions, target), { symbol: "more", bare: true }));
    const state = [stateWord(view), target && targetRests(view, target) ? t("target.suspended", { name: target.name }) : null].filter(Boolean).join(" · ");
    return h(
      "header",
      { class: "toolbar" },
      h("h1", { text: name, title: name }),
      h("span", { class: "context", text: state }),
      line && line.note ? h("span", { class: "context problem", role: "status", text: line.note, title: line.note }) : null,
      h("div", { class: "actions" }, ...buttons),
    );
  }

  /* ------------------------------------------------- the target's screen */

  // The live view of a target (design 0022). `ui.screen` holds the last
  // picture; a loop of its own reads the next one and writes it into the
  // page without drawing the page again.
  const SCREEN_MIN_GAP_MS = 67; // at most 15 pictures a second
  const SCREEN_IDLE_MS = 400;

  // The target the page of this workspace shows, whether it has a display or
  // not; null while it shows the workspace itself.
  function pageTarget(name) {
    const view = stationOf(name);
    const shown = view ? shownTarget(view) : null;
    return (shown && list(targetsOf(name)).find((target) => target.name === shown)) || null;
  }

  // The target whose picture is on the page: the one the page shows, when it
  // has a display. A stopped one keeps its last picture.
  function screenTarget(name) {
    const target = pageTarget(name);
    return target && target.display ? target : null;
  }

  // What the status of the target on the page said last; null while it has
  // not been read, or the target does not run.
  function targetRead(env, name) {
    const known = ui.backend;
    return known && known.env === env && known.name === name ? known : null;
  }

  // What sort of machine a target is: as last read for the page, else as it
  // was when it was first seen running. What it was given for this start is
  // only in the first.
  function targetKind(env, name) {
    return targetRead(env, name) || ui.backends.get(`${env}/${name}`) || null;
  }

  function screenBackend(env, name) {
    const known = targetRead(env, name);
    return known ? known.backend : null;
  }

  // The window of a target, when the page knows of one.
  function screenWindow(env, name) {
    const known = targetRead(env, name);
    return (known && known.window) || null;
  }

  // Whether the page may send the person's clicks and keys to this target.
  function screenOpenToInput(view, target) {
    const env = view.list.name;
    return logic.screenTakesInput({
      mine: userControls(view),
      running: target.state === "running",
      window: screenWindow(env, target.name),
      sending: ui.windowSending.has(logic.windowKey(env, target.name)),
    });
  }

  // The window buttons of a workspace (`name` null) or of one of its
  // targets, and what to say when the window's state is not confirmed. With
  // more than one machine on the page each button says which it is about.
  function windowLine(view, name, window, running) {
    const env = view.list.name;
    return windowButtons({ env, name, label: name || env, window, mine: userControls(view), running, several: list(targetsOf(env)).length > 0, busy: Boolean(ui.pending) });
  }

  // `label`: what the machine is called; `several`: the words name it.
  function windowButtons({ env, name, label, window, mine, running, several, busy, options }) {
    const controls = logic.windowControls({ window, mine, running, sending: ui.windowActs.get(logic.windowKey(env, name)) || null, busy });
    if (!controls) return null;
    const heard = controls.asOf ? new Date(controls.asOf) : null;
    const time = heard && !Number.isNaN(heard.getTime()) ? heard.toLocaleTimeString(I.lang() === "zh" ? "zh-CN" : "en-GB") : null;
    return {
      note: controls.known ? null : time ? t("window.unknown.since", { time }) : t("window.unknown"),
      buttons: controls.buttons.map((item) => {
        const named = t(`window.${item.act}.of`, { name: label });
        const word = several && (item.act === "open" || item.act === "close") ? named : t(`window.${item.act}`);
        return button(item.working ? t("action.working") : word, () => runWindow(env, name, item.act), {
          symbol: item.act === "open" ? "window" : undefined,
          disabled: item.disabled,
          title: named,
          ...(options ? options(item.act, named) : {}),
        });
      }),
    };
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
    const shown = ui.screen && ui.screen.env === view.list.name && ui.screen.name === target.name && ui.screen.src;
    if (target.state !== "running") return shown ? t("screen.stopped.hint") : "";
    if (!userControls(view)) return t("screen.watch");
    if (!screenOpenToInput(view, target)) {
      const moving = ui.windowSending.has(logic.windowKey(view.list.name, target.name));
      return t(moving ? "screen.window.moving" : "screen.window.open");
    }
    if (fastOn(view.list.name, target.name)) return t(target.pointer ? "screen.fast.pointer" : "screen.fast.keys");
    if (screenBackend(view.list.name, target.name) === "peer") {
      return t(target.pointer ? "screen.frames.pointer" : "screen.operate.keys");
    }
    return t(target.pointer ? "screen.operate.pointer" : "screen.operate.keys");
  }

  function toggleFast() {
    ui.fastWanted = !ui.fastWanted;
    fast.failed = null;
    if (!ui.fastWanted) fastClose();
    render(true);
  }

  // What to say, and do, when the live picture did not open. A peer target
  // has none at all: nothing is said about it.
  function screenFastLine(view, target) {
    const name = view.list.name;
    if (!userControls(view) || target.state !== "running" || screenBackend(name, target.name) === "peer") return null;
    const failed = fast.failed && fast.failed.env === name && fast.failed.name === target.name;
    if (!failed) return null;
    return h(
      "div",
      { class: "screen-line" },
      h("span", { text: t("screen.fast.failed") }),
      ui.fastWanted
        ? button(
            t("screen.fast.retry"),
            () => {
              fast.failed = null;
              render(true);
            },
            { small: true },
          )
        : null,
    );
  }

  // The frame of a picture takes the picture's own shape.
  function shaped(node, size) {
    if (size && size.width > 0 && size.height > 0) node.style.setProperty("--ratio", String(size.width / size.height));
    return node;
  }

  function screenBlock(view, target) {
    const name = view.list.name;
    if (!target.display) return h("div", { class: "no-picture", text: t("screen.none", { name: target.name }) });
    const shown = ui.screen && ui.screen.env === name && ui.screen.name === target.name ? ui.screen : null;
    const mine = screenOpenToInput(view, target);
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
        "aria-disabled": mine ? null : "true",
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
      live || (shown && shown.src) ? null : h("div", { class: "screen-empty", text: t(target.state === "running" ? "screen.waiting" : "screen.stopped") }),
    );
    return h(
      "div",
      { class: "block" },
      shaped(box, live ? fast.canvas : shown),
      h(
        "div",
        { class: "screen-line" },
        h("span", { id: "screen-caption", text: screenCaption(view, target) }),
        h("span", { class: "grow", text: screenHint(view, target) }),
      ),
      screenFastLine(view, target),
    );
  }

  // The workspace's own display (design 0024 §5): a picture to look at, read
  // once a second while it can be seen. Nothing typed or clicked here goes
  // anywhere.
  const DESK_GAP_MS = 1000;

  function deskCaption(view, size) {
    const shown = ui.desk && ui.desk.env === view.list.name ? ui.desk : null;
    const parts = [t("desk.source", { name: view.list.name }), t("desk.size", { width: size.width, height: size.height })];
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
    const window = logic.envWindow(view.status);
    return h(
      "div",
      { class: "block" },
      shaped(h("div", { id: "desk-box", class: "screen desk" }, img, shown && shown.src ? null : h("div", { class: "screen-empty", text: t("desk.waiting") })), size),
      h(
        "div",
        { class: "screen-line" },
        h("span", { id: "desk-caption", text: deskCaption(view, size) }),
        window && window.open ? h("span", { text: t("window.is_open") }) : null,
        h("span", { class: "grow", text: t(userControls(view) ? "desk.readonly" : "desk.watch") }),
      ),
    );
  }

  async function deskTick() {
    try {
      const view = ui.view === "stations" && !document.hidden ? currentStation() : null;
      const size = view && logic.deskReads(view) && shownTarget(view) === null ? logic.deskOf(view) : null;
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
      if (screenDrag && (!mine || !sameDrag || !screenOpenToInput(shownView, shownTarget))) screenDragRelease();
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
            const error = answer && answer.error;
            // Busy: most likely the target's window. The runtime says which
            // and what to do; look at the window again so the page follows.
            if (error && error.code === "SYSEMBLE_BUSY") {
              showRefusal(t("toast.failed.input", { name }), error);
              readTargetStatus(env, name);
            } else showFailure(t("toast.failed.input", { name }), error);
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
    return Boolean(invoke && view && target && screenOpenToInput(view, target));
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
        ui.backend = logic.targetKnown(null, env, target.name, status, Date.now());
        render(true);
      }
      return;
    }
    if (live !== cached) {
      ui.backend = logic.targetKnown(null, env, target.name, status, Date.now());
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
    const touches = logic.fastKeys(event, down, I.host());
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

  // Read a target's status into `ui.backend`. An answer that a window
  // command or a forward overtook is from before it and is dropped.
  let targetReading = null; // the machine whose status is being read by the poll
  async function readTargetStatus(env, name) {
    const turn = ui.windowTurn;
    let answer = null;
    try {
      answer = await invoke("read_method", { method: "target.status", params: { env, name } });
    } catch {
      // Not read: the next poll tries again.
    }
    if (ui.selected !== env || ui.windowTurn !== turn) return;
    // Another target took its place on the page meanwhile.
    if ((pageTarget(env) || {}).name !== name) return;
    const shown = (known) =>
      known
        ? JSON.stringify([known.env, known.name, known.backend, known.window && [known.window.known, known.window.open, known.window.fullscreen], known.devices, known.forwards, known.suspend])
        : "null";
    const before = shown(ui.backend);
    ui.backend = logic.targetKnown(ui.backend, env, name, answer, Date.now());
    if (shown(ui.backend) !== before) render(true);
  }

  async function readTargets(env) {
    const before = JSON.stringify(targetsOf(env));
    const answer = await read("target.list", { env });
    const targets = answer.ok ? list(answer.data.targets) : null;
    // What kind of machine a target is does not change while it exists; it
    // is asked once. Only a peer target takes memory of this Mac. One that is
    // suspended is asked since when and whether it can go on here, again
    // whenever something was recorded.
    const seq = lastSeq();
    for (const target of targets || []) {
      const key = `${env}/${target.name}`;
      const running = target.state === "running";
      if (!target.suspended) ui.kept.delete(key);
      const known = ui.kept.get(key);
      if (target.suspended ? !(known && known.seq === seq) : running && !ui.backends.has(key)) {
        const status = await read("target.status", { env, name: target.name });
        if (status.ok && status.data.backend && running) ui.backends.set(key, { backend: status.data.backend, devices: logic.targetDevices(status.data) });
        if (status.ok && target.suspended) ui.kept.set(key, { seq, kept: logic.keptMemory(status.data.suspend) });
      }
      target.kept = (ui.kept.get(key) || {}).kept || null;
      target.peer = Boolean(target.kept) || (ui.backends.get(key) || {}).backend === "peer";
    }
    ui.targets.set(env, { list: targets, at: Date.now() });
    return JSON.stringify(targetsOf(env)) !== before;
  }

  // The machines in the sidebar that are not on the page: their targets are
  // read now and then, one after the other.
  let othersReading = false;
  async function readOtherTargets() {
    if (othersReading) return;
    othersReading = true;
    let changed = false;
    try {
      for (const view of list(snapshot && snapshot.stations)) {
        const env = view.list.name;
        if (!logic.readsTargets(view) || (ui.view === "stations" && env === ui.selected)) continue;
        const known = ui.targets.get(env);
        if (!known || Date.now() - known.at >= TARGETS_FRESH_MS) changed = (await readTargets(env)) || changed;
      }
      changed = (await readBudget()) || changed;
      changed = (await readClaims()) || changed;
    } finally {
      othersReading = false;
    }
    if (changed) render(true);
  }

  // The limits of the budget stand only in the runtime's text summary.
  async function readBudget() {
    const running = list(snapshot && snapshot.stations).map((view) => stateOf(view)).join();
    if (ui.budget && ui.budget.running === running && Date.now() - ui.budget.at < MACHINE_FRESH_MS) return false;
    const answer = await read("summary", {});
    const text = answer.ok ? String(answer.data.text || "").split("\n")[0] : null;
    const changed = !ui.budget || ui.budget.text !== text;
    ui.budget = { text, running, at: Date.now() };
    return changed;
  }

  // The commands about claims come with a later runtime: while the app does
  // not have them, nothing about claims is shown and none is asked again.
  async function askChain(command, args) {
    if (ui.chainMissing) return null;
    try {
      const answer = await invoke(command, args);
      if (answer && answer.ok === false && logic.commandMissing(answer.error)) ui.chainMissing = true;
      return ui.chainMissing ? null : answer;
    } catch (error) {
      if (logic.commandMissing(error)) {
        ui.chainMissing = true;
        return null;
      }
      return { ok: false, error: { message: String((error && error.message) || error) } };
    }
  }

  let claimsRead = { seq: -1, at: 0 };
  async function readClaims(force) {
    const seq = lastSeq();
    if (ui.chainMissing || (!force && claimsRead.seq === seq && Date.now() - claimsRead.at < MACHINE_FRESH_MS)) return false;
    claimsRead = { seq, at: Date.now() };
    const known = () => JSON.stringify([[...ui.claims], [...ui.claimsError]]);
    const before = known();
    for (const view of list(snapshot && snapshot.stations)) {
      const name = view.list.name;
      const answer = await askChain("claim_list", { env: name });
      if (!answer) continue;
      if (answer.ok) {
        ui.claims.set(name, answer.data);
        ui.claimsError.delete(name);
      } else ui.claimsError.set(name, (answer.error && answer.error.message) || "");
    }
    return known() !== before;
  }

  // Whether the check file is one a person accepted: read when it is on the
  // page, and again after a while, because the file can be edited.
  const checkKey = (env, path) => `${env} ${path}`;
  async function readCheck(env, path, force) {
    const key = checkKey(env, path);
    const known = ui.checks.get(key);
    if (ui.chainMissing || !stationOf(env) || (!force && known && (known.loading || Date.now() - known.at < MACHINE_FRESH_MS))) return;
    ui.checks.set(key, { status: known ? known.status : null, error: known ? known.error : null, at: Date.now(), loading: true });
    const answer = await askChain("check_status", { env, path });
    const status = answer && answer.ok ? answer.data : null;
    const error = answer && !answer.ok ? (answer.error && answer.error.message) || t("read.failed") : null;
    ui.checks.set(key, { status, error, at: Date.now() });
    if (JSON.stringify([status, error]) !== JSON.stringify(known ? [known.status, known.error || null] : [null, null])) render(true);
  }

  async function readLive() {
    readOtherTargets();
    if (ui.view !== "stations" || !snapshot || !ui.selected) return;
    const env = ui.selected;
    const view = stationOf(env);
    if (!view) return;
    readMachine(env, false);
    if (logic.readsTargets(view)) {
      if (await readTargets(env)) render(true);
    }
    if (ui.selected === env) {
      const target = pageTarget(env);
      if (!target || target.state !== "running") {
        if (ui.backend && ui.backend.env === env) {
          ui.backend = null;
          render(true);
        }
      } else {
        // One read at a time: a target that does not answer is slow to say so.
        const key = logic.windowKey(env, target.name);
        if (targetReading !== key && logic.targetStale(ui.backend, env, target.name, Date.now())) {
          targetReading = key;
          try {
            await readTargetStatus(env, target.name);
          } finally {
            if (targetReading === key) targetReading = null;
          }
        }
      }
    }
    if (ui.detail && ui.detail.kind === "job") readJob(ui.detail.id);
    const job = list(snapshot.jobs).find((item) => item.env === env && ACTIVE_JOB.has(item.state));
    if (!job) {
      ui.live = null;
      return;
    }
    const answer = await read("job.logs", { job: job.job, tail: 500 });
    if (!answer.ok) return; // keep what was read last
    const text = logic.lastLines([answer.data.stdout, answer.data.stderr].filter(Boolean).join("\n"), 500);
    ui.live = { job: job.job, text };
    const node = $("live-output");
    if (node && node.textContent !== text) {
      const atEnd = node.scrollTop + node.clientHeight >= node.scrollHeight - 4;
      node.textContent = text || t("station.live.empty");
      if (atEnd) node.scrollTop = node.scrollHeight;
    }
  }

  // What the timeline of one machine is made of: its tree of checkpoints,
  // its evidence and its part of the operation record. Read when the page
  // opens, when something was recorded since, and now and then.
  const EVIDENCE_READ = 50;
  const HISTORY_READ = 200;
  async function readMachine(env, force) {
    if (!invoke) return;
    const known = ui.machines.get(env) || { tree: null, evidence: null, history: null, seq: -1, at: 0 };
    ui.machines.set(env, known);
    const seq = lastSeq();
    if (known.loading || (!force && known.at && known.seq === seq && Date.now() - known.at < MACHINE_FRESH_MS)) return;
    known.loading = true;
    const [tree, evidence, history] = await Promise.all([
      read("env.tree", { env }),
      read("evidence.list", { workspace: env, limit: EVIDENCE_READ }),
      read("history.query", { env, limit: HISTORY_READ }),
    ]);
    known.loading = false;
    known.seq = seq;
    known.at = Date.now();
    const before = JSON.stringify([known.tree, known.evidence, known.history, Boolean(known.error)]);
    // What could not be read keeps what was there, and the page says so.
    if (tree.ok) known.tree = tree.data;
    if (evidence.ok) known.evidence = list(evidence.data.evidence);
    if (tree.ok || evidence.ok) known.tree = logic.markDefects(known.tree, known.evidence);
    if (history.ok) {
      known.history = list(history.data.records);
      known.more = Boolean(history.data.truncated);
    }
    known.error = [tree, evidence, history].find((answer) => !answer.ok) || null;
    if (JSON.stringify([known.tree, known.evidence, known.history, Boolean(known.error)]) !== before && ui.selected === env) render(true);
  }

  // What it is doing now, in one line, with the running job's last output;
  // then its jobs, each of which opens.
  function nowBlock(view, now) {
    const name = view.list.name;
    const jobs = list(snapshot.jobs).filter((job) => job.env === name);
    const running = jobs.filter((job) => ACTIVE_JOB.has(job.state));
    const finished = jobs
      .filter((job) => !ACTIVE_JOB.has(job.state) && job.state !== "awaiting_approval")
      .sort((a, b) => String(b.created_at).localeCompare(String(a.created_at)))
      .slice(0, running.length > 0 ? 2 : 3);
    const block = h("section", { class: "now", "aria-label": t("station.doing") });
    if (isLive(view)) {
      if (running.length === 0) {
        const known = ui.machines.get(name);
        const last = list(known && known.history)
          .filter((record) => record.method === "env.exec" || record.method === "env.run")
          .slice(-1)[0];
        block.append(
          h(
            "div",
            { class: "now-line" },
            h("span", { class: "text", text: `${t("station.doing.none")}${last ? ` ${t("station.doing.last", { what: sentence(last), when: I.relative(last.ts, now) })}` : ""}` }),
          ),
        );
      }
      running.forEach((job, index) => {
        block.append(
          h(
            "div",
            { class: "now-line" },
            jobIcon(job.state),
            h("span", { class: "text", title: job.kind, text: t("station.doing.job", { kind: jobName(job.kind), when: I.relative(job.created_at, now) }) }),
            button(t("job.open"), () => openJob(job.job, name), { small: true }),
            button(t("action.cancel"), () => ask("cancel", {}, { name }, () => cancelJob(job.job)), { small: true }),
          ),
        );
        if (index === 0) {
          const live = ui.live && ui.live.job === job.job ? ui.live.text : "";
          block.append(h("pre", { id: "live-output", class: "output", "aria-live": "off", "aria-label": t("station.live"), tabindex: "0", text: live || t("station.live.empty") }));
        }
      });
    }
    if (finished.length > 0) {
      block.append(
        h("h3", { class: "block-title", text: t("station.jobs") }),
        h(
          "div",
          { class: "list" },
          ...finished.map((job) =>
            h(
              "button",
              { class: "row", type: "button", onclick: () => openJob(job.job, name) },
              jobIcon(job.state),
              h("span", { class: "text", text: t("job.line", { kind: jobName(job.kind), state: t(`job.${job.state}`) }) }),
              h("span", { class: "when", text: I.relative(job.created_at, now) }),
            ),
          ),
        ),
      );
    }
    return block;
  }

  // What crosses the workspace's boundary (design 0020 §5).
  function boundaryLines(view) {
    const name = view.list.name;
    loadCredentials(false);
    const credentials = logic.credentialsOn(ui.creds && ui.creds.state === "ready" ? ui.creds.list : null, name);
    return logic
      .boundaryLines(view.status, credentials, isLive(view) ? targetsOf(name) : [])
      .map((line) => t(`boundary.${line.key}.${line.value}`, { n: line.count || 0, names: (line.names || []).join(t("list.sep")) }));
  }

  // The ports of this machine that are open on this Mac (design 0029): the
  // workspace's own from its status, a target's from the status read for the
  // page. Nothing at all when there are none.
  function forwardsBlock(view, target, now) {
    const env = view.list.name;
    const known = target ? targetRead(env, target.name) : view.status;
    const rows = logic.forwardRows(known && known.forwards);
    if (rows.length === 0) return null;
    return h(
      "section",
      { class: "forwards", "aria-label": t("forward.title") },
      h("h3", { class: "block-title", text: t("forward.title") }),
      h(
        "div",
        { class: "list" },
        ...rows.map((row) =>
          h(
            "div",
            { class: "row" },
            h("span", { class: "ends" }, h("code", { text: row.address }), t("forward.to", { port: row.guestPort })),
            h("span", { class: "text sub", title: exact(row.since), text: [t(`forward.by.${row.by}`), I.relative(row.since, now)].filter(Boolean).join(" · ") }),
            copyButton(row.address, row.address),
            button(ui.closing.has(row.key) ? t("action.working") : t("forward.close"), () => closeForward(env, target ? target.name : null, row), { small: true, disabled: ui.closing.has(row.key), "aria-label": t("forward.close.of", { address: row.address }) }),
          ),
        ),
      ),
    );
  }

  // The lines are the workspace's. A target on the page that was let out says
  // so among them: "Network: off" is not true of it.
  function reachBlock(view, target) {
    const said = target && targetRead(view.list.name, target.name);
    const lines = boundaryLines(view);
    if (said && said.devices && said.devices.outbound) lines.unshift(t("boundary.outbound", { name: target.name }));
    return h("section", { class: "block" }, h("h3", { class: "block-title", text: t("station.boundary") }), h("ul", { class: "reach" }, ...lines.map((text) => h("li", { text }))));
  }

  // In place of the picture of a suspended machine: since when, how much is
  // kept, and the two ways on from there.
  function keptBlock(view, target, kept, now) {
    const env = view.list.name;
    const name = target ? target.name : null;
    const machine = machineName(env, name);
    const sep = t("list.sep");
    const doing = ui.pending && ui.pending.env === env ? ui.pending : null;
    const here = Boolean(doing && (doing.whole || doing.step === name));
    const offer = target ? logic.resumeOffer(view, kept) : kept.resumable ? "yes" : "not_here";
    const targets = target ? [] : list(targetsOf(env)).filter((one) => one.kept);
    const names = (can) => targets.filter((one) => one.kept.resumable === can).map((one) => one.name).join(sep);
    const steps = logic.suspendSteps("resume", name, targets);
    const more = [
      offer === "yes" || offer === "not_here" ? null : t(`kept.needs.${offer}`, { env }),
      offer === "yes" ? t("kept.goes_on", { size: memoryWords(logic.stepsMemory(steps, view, target ? [target] : targets)) }) : null,
      offer === "yes" && names(true) ? t("kept.then", { names: names(true) }) : null,
      names(false) ? t("kept.stay", { names: names(false) }) : null,
      t(offer === "not_here" ? "kept.only_discard" : "kept.limit"),
    ];
    return h(
      "section",
      { class: "kept", "aria-label": t("kept.title", { machine }) },
      h("h3", { class: "title" }, icon("m-suspended"), t("kept.title", { machine })),
      h("p", { text: sentences([kept.since && t("kept.since", { when: I.relative(kept.since, now), exact: exact(kept.since) }), kept.bytes !== null && t("kept.file", { size: sizeWords(kept.bytes) })]) }),
      offer === "not_here" && kept.reason ? h("p", { class: "problem", text: kept.reason }) : null,
      h("p", { class: "sub", text: sentences(more) }),
      h(
        "div",
        { class: "actions" },
        button(here && doing.action === "resume" ? t("state.resuming") : t("action.resume"), () => runSuspension(env, name, "resume"), { kind: "primary", symbol: "resume", disabled: Boolean(ui.pending) || offer !== "yes", title: offer === "yes" ? t("palette.resume", { name: machine }) : offer === "not_here" ? kept.reason : t(`kept.needs.${offer}`, { env }) }),
        button(here && doing.action === "discard" ? t("action.working") : t("action.drop"), () => askDropMemory(env, name), { disabled: Boolean(ui.pending) }),
      ),
    );
  }

  function latestOf(name) {
    const known = ui.machines.get(name);
    return known && known.evidence ? logic.latestVerdict(logic.stateVerdicts(known.evidence, snapshot && snapshot.jobs)) : null;
  }

  // The pairs of verdicts of a machine: before and after the work, and a
  // check without and with a known defect.
  function pairsOf(name) {
    const known = ui.machines.get(name);
    return logic.evidencePairs(known && known.evidence, ui.claims.get(name));
  }

  // What a pair came to. Without a claim there is nothing to refute: the
  // check failed on both.
  function pairMark(pair) {
    if (!pair.mark) return mark("inconclusive", { text: t("pair.probe.none"), title: t("pair.about.probe.none") });
    if (pair.mark === "refuted" && !pair.claim) return mark("refuted", { text: t("pair.both.failed"), title: t("pair.about.refuted") });
    return mark(pair.mark, pair.mark === "inconclusive" ? { title: t("pair.about.inconclusive") } : undefined);
  }

  function pairAbout(pair) {
    if (pair.kind === "probe") return t(pair.mark ? `mark.${pair.mark}.title` : "pair.about.probe.none");
    if (pair.mark === "inconclusive" || (pair.mark === "refuted" && !pair.claim)) return t(`pair.about.${pair.mark}`);
    return t(`claim.effect.${pair.mark}`);
  }

  const sideWord = (side) => (side && side.result ? t(`mark.${side.result}`) : t("pair.none"));

  function stage(view, target, now) {
    const name = view.list.name;
    const choices = logic.machineChoices(name, listedTargets(view));
    const latest = latestOf(name);
    const chip = latest
      ? h("button", { class: "link narrow-only", type: "button", "aria-label": t("latest.title"), onclick: () => showDetail({ kind: "evidence", id: latest.row.id }) }, mark(latest.verdict))
      : null;
    // Claims are about the workspace, not about a target in it.
    const digest = target ? null : digestOf(name);
    const claiming = ui.claimsOpen && Boolean(digest);
    const head =
      choices.length > 0 || digest || chip
        ? h(
            "div",
            { class: `stage-head${choices.length > 0 || digest ? "" : " narrow-only"}` },
            choices.length > 0
              ? segmented(
                  t("machine.switch"),
                  choices.map((item) => ({ value: item.name || "", label: item.label, title: item.name ? t("target.of", { name: item.name, env: name }) : name })),
                  target ? target.name : "",
                  (value) => pickMachine(name, value),
                )
              : null,
            digest
              ? segmented(
                  t("claims.switch"),
                  [
                    { value: "screen", label: t("claims.switch.screen") },
                    { value: "claims", label: t("claims.switch.claims", { n: digest.total }), title: claimsText(digest) },
                  ],
                  claiming ? "claims" : "screen",
                  (value) => {
                    ui.claimsOpen = value === "claims";
                    render(true);
                  },
                )
              : null,
            chip,
          )
        : null;
    if (claiming) {
      return h("div", { class: "stage", "data-scroll": `claims:${name}` }, head, claimsTable(name, digest));
    }
    let picture = null;
    const kept = target ? target.kept : logic.keptOf(view);
    if (kept) picture = keptBlock(view, target, kept, now);
    else if (target && targetRests(view, target)) picture = h("div", { class: "no-picture", text: t("kept.inside", { name: target.name, env: name }) });
    else if (target) picture = screenBlock(view, target);
    else if (isLive(view)) picture = deskBlock(view) || h("div", { class: "no-picture", text: t("desk.none") });
    else picture = h("div", { class: "no-picture", text: t(stateOf(view) === "failed" ? "machine.failed" : "machine.off") });
    return h(
      "div",
      { class: "stage", "data-scroll": `stage:${name}` },
      head,
      picture,
      ...list(view.status && view.status.warnings).map((warning) => h("p", { class: "problem", text: warning })),
      forwardsBlock(view, target, now),
      nowBlock(view, now),
      view.status ? reachBlock(view, target) : null,
    );
  }

  /* --------------------------------------- the rail: the machine's timeline */

  // Geometry of the rails, in CSS pixels: a dot sits beside the first line
  // of its row, whatever the row's height.
  const RAIL_GAP = 14;
  const RAIL_PAD = 9;
  const DOT_AT = 15;

  const railX = (rail) => RAIL_PAD + rail * RAIL_GAP;

  function railsOf(row, width) {
    const box = h("span", { class: "rails", "aria-hidden": "true" });
    box.style.width = `${width > 0 ? RAIL_PAD * 2 + (width - 1) * RAIL_GAP : 0}px`;
    if (width === 0) return box;
    const pic = svg("svg", { width: "100%", height: "100%" });
    const line = (rail, from, to, extra) => pic.append(svg("line", { class: `rail-path${extra || ""}`, x1: railX(rail), x2: railX(rail), y1: from, y2: to }));
    for (const rail of row.lanes) if (row.type !== "node" && row.type !== "gap") line(rail, 0, "100%");
    const rails = row.rails;
    if (rails) {
      for (const rail of rails.through) line(rail, 0, "100%");
      const x = railX(rails.rail);
      if (row.type === "gap") line(rails.rail, 0, rails.tail ? "75%" : "100%", " dashed");
      else {
        if (rails.up) line(rails.rail, 0, DOT_AT);
        if (rails.down) line(rails.rail, DOT_AT, "100%");
        for (const rail of rails.joins) {
          const from = railX(rail);
          pic.append(svg("path", { class: "rail-path", d: `M${from} 0C${from} ${DOT_AT * 0.8} ${from} ${DOT_AT} ${x + 5} ${DOT_AT}` }));
        }
        if (list(row.node.current_of).length > 0) pic.append(svg("circle", { class: "halo", cx: x, cy: DOT_AT, r: 7.5 }));
        const kind = row.node.kind;
        pic.append(svg("circle", { class: `point ${kind}`, cx: x, cy: DOT_AT, r: kind === "milestone" ? 4.5 : kind === "manual" ? 3.5 : 2.5 }));
      }
    }
    box.append(pic);
    return box;
  }

  function nodeTitle(node) {
    if (node.kind === "handover") return t(node.label === "at handback" ? "tree.kind.handover.after" : "tree.kind.handover.before");
    if (node.kind === "milestone" && node.stage) return node.stage;
    if (node.kind === "manual" && node.label) return node.label;
    return t(`tree.kind.${node.kind === "auto" ? "auto" : node.kind === "milestone" ? "milestone" : "manual"}`);
  }

  function hereMark(node, env) {
    const names = list(node.current_of);
    if (names.length === 0) return null;
    const text = names.includes(env) ? t("tree.here.now") : t("tree.here", { name: names[0] });
    return h("span", { class: "here", text, title: names.join(t("list.sep")) });
  }

  // What a check is called: its file, in the agent's words, or the baseline
  // or bare number when there is none.
  const checkName = (row) => (row.check_file ? h("code", { title: t("quoted.check_file"), text: row.check_file }) : h("span", { text: t("evidence.unnamed", { id: row.id }) }));

  // What a verdict was run for when it does not say how the machine is now.
  const pairRole = (row) => (row.pair && (row.pair.role === "base" || row.pair.role === "defect") ? t(`pair.role.${row.pair.role}`) : null);

  // A row of the timeline about something that happened to the machine.
  function eventWords(record) {
    const said = record.method === "env.window" || record.method === "target.window" ? windowWords(record) : null;
    const forward = forwardWords(record);
    const kept = logic.suspendRecord(record);
    const act = kept && kept.act.split(".")[0];
    const grown = record.method === "env.grow" ? logic.installRecord(record) : null;
    const checkpoint = logic.recordCheckpoint(record) || (/restore: (c[0-9]+)/.exec(String(record.summary || "")) || [])[1] || "";
    return {
      title: kept ? `${kept.target ? `${kept.target}: ` : ""}${t(`event.suspend.${act}`)}` : said ? `${t("event.window")} · ${said}` : forward ? `${t("event.forward")} · ${forward}` : t(record.method === "env.restore" && checkpoint ? "event.env.restore.to" : `event.${record.method}`, { checkpoint, gb: grown ? grown.gb : "?" }),
      who: t(`by.${record.actor || "system"}`),
      symbol: record.method === "env.takeover" ? "user" : record.method === "env.handback" ? "agent" : null,
      icon: kept ? { suspend: "m-suspended", resume: "resume" }[act] || "m-off" : { "env.window": "window", "target.window": "window", "env.forward": "port", "target.forward": "port", "env.restore": "restore", "env.reset": "restore", "credential.attach": "key", "credential.detach": "key", "check.confirm": "m-confirmed", "env.grow": "machine" }[record.method] || "power",
    };
  }

  function timelineRow(row, width, env, now) {
    if (row.type === "gap") {
      return h("div", { class: "event event-gap" }, railsOf(row, width), h("span", { class: "body", text: t("tree.gap"), title: t("tree.gap.title", { n: row.rails.skipped }) }));
    }
    const first = [];
    const line = [];
    let detail;
    let extra = "";
    if (row.pair) {
      // Two verdicts of one check, before the work and after it: one row.
      const { pair } = row;
      first.push(pairMark(pair), pair.check ? h("code", { title: t("quoted.check_file"), text: pair.check }) : h("span", { text: t("evidence.unnamed", { id: pair.head.evidence }) }), row.node ? hereMark(row.node, env) : null);
      line.push(t(pair.kind === "probe" ? "pair.line.probe" : "pair.line", { base: sideWord(pair.base), head: sideWord(pair.head) }), I.relative(row.at, now));
      detail = pair.claim ? { kind: "claim", id: `${env} ${pair.claim}` } : { kind: "evidence", id: pair.head.evidence };
    } else if (row.type === "node" && row.verdict) {
      first.push(mark(row.verdict.verdict), checkName(row.verdict), hereMark(row.node, env));
      line.push(pairRole(row.verdict), row.node.workspace === env ? null : row.node.workspace, t("timeline.before", { id: row.node.checkpoint }), I.relative(row.verdict.created_at, now));
      detail = { kind: "evidence", id: row.verdict.id };
    } else if (row.type === "node") {
      const node = row.node;
      const said = row.record ? eventWords(row.record) : null;
      extra = ` ${node.kind}`;
      first.push(h("span", { class: "name" }, said && said.symbol ? markIcon(said.symbol, said.title) : null, said ? said.title : nodeTitle(node)), ...logic.trustMarks(node).map((kind) => mark(kind)), hereMark(node, env));
      line.push(
        node.workspace === env ? null : node.workspace,
        node.kind === "milestone" ? t("tree.kind.milestone") : null,
        said ? said.who : null,
        said ? t("timeline.kept", { id: node.checkpoint }) : node.checkpoint,
        I.relative(node.created_at, now),
      );
      detail = { kind: "node", id: node.id };
    } else if (row.type === "verdict") {
      first.push(mark(row.evidence.verdict), checkName(row.evidence));
      line.push(pairRole(row.evidence), row.of > 1 ? t("latest.of", { n: row.of }) : null, row.evidence.id, I.relative(row.at, now));
      detail = { kind: "evidence", id: row.evidence.id };
    } else {
      const said = eventWords(row.record);
      // The picture stands in the text, so that a long name wraps beside it.
      first.push(h("span", { class: "name" }, said.symbol ? markIcon(said.symbol, said.title) : icon(said.icon, "muted"), said.title));
      line.push(said.who, I.relative(row.at, now));
      detail = { kind: "event", id: row.record.seq };
    }
    return h(
      "button",
      { class: `event${extra}`, type: "button", "data-key": row.key, onclick: () => showDetail(detail) },
      railsOf(row, width),
      h("span", { class: "body" }, h("span", { class: "first" }, ...first), h("span", { class: "line", text: line.filter(Boolean).join(" · ") })),
    );
  }

  // The latest verdict on top: what it says, about which check, and the way
  // to its evidence.
  function latestPart(name, now) {
    const known = ui.machines.get(name);
    const latest = latestOf(name);
    const part = h("section", { class: "rail-part", "aria-label": t("latest.title") }, h("div", { class: "rail-title" }, h("h2", { class: "block-title", text: t("latest.title") }), latest ? h("span", { class: "when", text: I.relative(latest.row.created_at, now) }) : null));
    if (!known || (!known.evidence && !known.error)) part.append(h("p", { class: "sub", text: t("evidence.loading") }));
    else if (!latest) part.append(h("p", { class: "sub", text: t("latest.none") }));
    else {
      part.append(
        h(
          "div",
          { class: "verdict-line" },
          mark(latest.verdict),
          checkName(latest.row),
          button(t("latest.open"), () => showDetail({ kind: "evidence", id: latest.row.id }), { small: true }),
        ),
      );
      const notes = [latest.of > 1 ? t("latest.of.many", { n: latest.of }) : null, latest.row.reason ? t(`reason.${latest.row.reason}`, { reason: latest.row.reason }) : null];
      const said = notes.filter(Boolean).join(" · ");
      if (said) part.append(h("p", { class: "sub", text: said }));
      const pair = pairsOf(name).find((one) => one.kind === "compare" && one.head.evidence === latest.row.id);
      const check = latest.row.check_file ? logic.checkState(null, ui.claims.get(name), latest.row.check_file) : null;
      if (pair || check) part.append(h("div", { class: "marks" }, pair && pair.mark !== "unconfirmed" ? pairMark(pair) : null, ...(check ? checkMarks(check) : [])));
    }
    const digest = digestOf(name);
    if (ui.claimsError.has(name)) part.append(h("p", { class: "problem", role: "status", text: t("claims.unread", { why: ui.claimsError.get(name) }) }));
    if (digest && !ui.claimsOpen) part.append(h("button", { class: "link", type: "button", text: claimsText(digest), onclick: () => openClaims(name) }));
    return part;
  }

  function timelinePart(name, target, now) {
    const known = ui.machines.get(name) || {};
    const full = ui.timelineFull.has(name);
    const made = logic.machineTimeline({
      tree: known.tree, env: name, evidence: known.evidence, history: known.history, target: target ? target.name : null, all: full,
      pairs: pairsOf(name),
    });
    const shown = full ? made.rows : made.rows.slice(0, TIMELINE_ROWS);
    const box = h("section", { class: "timeline", "aria-label": t("timeline.title") });
    // Up and down walk the rows.
    box.addEventListener("keydown", (event) => {
      if (event.key !== "ArrowDown" && event.key !== "ArrowUp") return;
      const all = [...box.querySelectorAll("button.event")];
      const next = all[all.indexOf(document.activeElement) + (event.key === "ArrowDown" ? 1 : -1)];
      if (!next || !all.includes(document.activeElement)) return;
      event.preventDefault();
      next.focus();
    });
    box.append(h("div", { class: "rail-part" }, h("div", { class: "rail-title" }, h("h2", { class: "block-title", text: target ? t("timeline.of", { name: target.name }) : t("timeline.title") }))));
    if (known.error) box.append(h("p", { class: "rail-part problem", role: "status", text: t("timeline.error") }));
    if (made.rows.length === 0) box.append(h("p", { class: "rail-part sub", text: t(known.at ? (target ? "timeline.none.target" : "timeline.none") : "evidence.loading") }));
    box.append(...shown.map((row) => timelineRow(row, made.width, name, now)));
    const foot = [];
    if (full || made.partial || shown.length < made.rows.length) {
      foot.push(
        button(
          t(full ? "tree.recent" : "tree.all"),
          () => {
            if (full) ui.timelineFull.delete(name);
            else ui.timelineFull.add(name);
            render(true);
          },
          { small: true },
        ),
      );
    }
    foot.push(button(t("machine.records"), () => openRecords({ machine: name }), { small: true, kind: "quiet" }));
    box.append(h("div", { class: "rail-part actions" }, ...foot));
    return box;
  }

  function rail(view, target, now) {
    const name = view.list.name;
    if (ui.detail) {
      return h("aside", { class: "rail", "aria-label": t("rail.detail"), "data-scroll": `rail:${ui.detail.kind}:${ui.detail.id}` }, ...detailPanel(ui.detail, now));
    }
    return h("aside", { class: "rail", "aria-label": t("timeline.title"), "data-scroll": `rail:${name}` }, latestPart(name, now), timelinePart(name, target, now));
  }

  function renderStations(snap, now) {
    const root = $("view-stations");
    const stations = sortedStations(snap);
    if (stations.length === 0) {
      root.replaceChildren(toolbar(t("nav.stations")), h("div", { class: "scroll" }, empty("machine", t("stations.empty.title"), t("stations.empty.sub"))));
      return;
    }
    if (!stations.some((view) => view.list.name === ui.selected)) {
      ui.selected = stations[0].list.name;
      ui.detail = null;
      ui.trail = [];
    }
    const view = stations.find((item) => item.list.name === ui.selected);
    const name = view.list.name;
    if (!ui.machines.has(name)) readMachine(name, true);
    const shown = shownTarget(view);
    const target = shown ? listedTargets(view).find((item) => item.name === shown) || null : null;
    const actions = logic.machineActions(view, targetsOf(name));
    root.replaceChildren(
      machineBar(view, actions, target),
      controlStrip(view, actions),
      h("div", { class: "machine", "data-scroll": `machine:${name}` }, stage(view, target, now), rail(view, target, now)),
    );
    // The page was drawn again while the person was typing into the
    // target's screen: the typing goes on.
    if (ui.screenFocused) {
      const box = $("screen-box");
      if (box) box.focus({ preventScroll: true });
      else ui.screenFocused = false;
    }
  }

  function pickMachine(env, target) {
    if (screenDrag) screenDragRelease();
    ui.picked.set(env, target);
    ui.claimsOpen = false;
    ui.detail = null;
    ui.trail = [];
    render(true);
    readLive();
  }

  /* ------------------------------------------------- one thing in detail */

  // The same panel in two places: the rail of a machine's page and the right
  // side of Records. `kind`: evidence, node, event, job, about.
  function showDetail(detail) {
    if (ui.view === "records") {
      if (ui.records.open) ui.records.trail.push(ui.records.open);
      ui.records.open = detail;
    } else {
      if (ui.view !== "stations") ui.view = "stations";
      if (ui.detail) ui.trail.push(ui.detail);
      ui.detail = detail;
    }
    loadDetail(detail);
    render(true);
    const head = document.querySelector(".view:not([hidden]) .detail-head .button");
    if (head) {
      head.focus({ preventScroll: true });
      if (window.innerWidth < 1000) head.closest(".rail, .detail-pane").scrollIntoView({ block: "start" });
    }
  }

  function closeDetail() {
    const from = ui.view === "records" ? ui.records.open : ui.detail;
    if (ui.view === "records") ui.records.open = ui.records.trail.pop() || null;
    else ui.detail = ui.trail.pop() || null;
    render(true);
    // Back on the row it was opened from.
    const key = from && { evidence: `evidence:${from.id}`, node: `node:${from.id}`, event: `event:${from.id}`, claim: `claim:${from.id}` }[from.kind];
    const row = key && document.querySelector(`.view:not([hidden]) [data-key="${CSS.escape(key)}"]`);
    if (row) row.focus({ preventScroll: true });
  }

  function loadDetail(detail) {
    if (detail.kind === "evidence") loadEvidence(detail.id);
    if (detail.kind === "job") readJob(detail.id);
    if (detail.kind === "claim") {
      const { env, claim } = findClaim(detail.id);
      if (claim) readCheck(env, claim.check, true);
    }
  }

  function findNode(id) {
    for (const known of ui.machines.values()) {
      const node = list(known.tree && known.tree.nodes).find((item) => item.id === id);
      if (node) return node;
    }
    return null;
  }

  function findRecord(seq) {
    const all = [...(ui.records ? list(ui.records.history) : []), ...list(snapshot && snapshot.history), ...[...ui.machines.values()].flatMap((known) => list(known.history))];
    return all.find((record) => record.seq === seq) || null;
  }

  function detailPanel(detail, now) {
    const back = ui.view === "records" ? (ui.records.trail.length > 0 ? "detail.back" : "detail.close") : ui.trail.length > 0 ? "detail.back" : "detail.back.timeline";
    const made = { evidence: evidenceDetail, node: nodeDetail, event: eventDetail, job: jobDetail, about: aboutDetail, claim: claimDetail }[detail.kind](detail.id, now);
    return [h("div", { class: "detail-head" }, button(t(back), closeDetail, { kind: "quiet", symbol: back === "detail.close" ? "close" : "back", small: true })), h("div", { class: "detail" }, ...made.filter(Boolean))];
  }

  const detailTop = (title, sub, ...marks) =>
    h("div", { class: "detail-top" }, marks.filter(Boolean).length > 0 ? h("div", { class: "marks" }, ...marks) : null, h("h2", { class: "title", text: title }), sub ? h("p", { class: "sub", text: sub }) : null);

  function exact(value) {
    const date = new Date(value);
    return !value || Number.isNaN(date.getTime()) ? "" : date.toLocaleString(I.lang() === "zh" ? "zh-CN" : "en-GB");
  }

  // The way from Records back to the machine a row belongs to.
  function machineLink(name) {
    if (ui.view !== "records" || !name || !stationOf(name)) return null;
    return button(t("machine.open", { name }), () => openStation(name), { small: true, symbol: "machine" });
  }

  /* a checkpoint */

  function nodeDetail(id, now) {
    const node = findNode(id);
    if (!node) return [h("p", { class: "sub", text: t("detail.gone") })];
    const kind = node.kind === "milestone" || node.kind === "auto" ? node.kind : "manual";
    const review = node.review;
    const evidence = list(node.evidence);
    const view = stationOf(ui.view === "stations" ? ui.selected : node.workspace);
    const offer = logic.restoreOffer(node, view);
    const marks = logic.trustMarks(node);
    // The checkpoint of the last handback: what the person changed is the
    // difference between it and the one made at the takeover.
    const handover = view && view.status && view.status.handover;
    const actions = view ? logic.machineActions(view) : null;
    const changed = Boolean(actions && actions.changes && handover && handover.after === node.checkpoint && node.workspace === view.list.name);
    return [
      detailTop(nodeTitle(node), t(`tree.of.${kind}`, { name: node.workspace, id: node.checkpoint, when: I.relative(node.created_at, now) }), ...marks.map((item) => mark(item)), hereMark(node, ui.selected)),
      marks.includes("claimed") ? h("p", { class: "sub", text: t("mark.claimed.title") }) : null,
      h(
        "div",
        { class: "actions" },
        offer === "yes" ? button(t("action.restore"), () => askRestore(node, view), { symbol: "restore", disabled: Boolean(ui.pending) }) : null,
        changed ? button(t("action.changes"), () => runStationAction(view.list.name, "changes"), { disabled: Boolean(ui.pending), title: t("cost.changes") }) : null,
        node.parent ? button(t("action.compare"), () => openCompare({ env: node.workspace, node: node.checkpoint })) : null,
        button(t("carry.checkpoint"), () => askCheckpointExport(node), { disabled: carrying(`checkpoint:${node.id}`) }),
        machineLink(node.workspace),
      ),
      changed ? h("p", { class: "sub", text: t("cost.changes") }) : null,
      offer === "other" ? h("p", { class: "sub", text: t("restore.other", { name: node.workspace }) }) : null,
      carriedLine(`checkpoint:${node.id}`),
      evidence.length > 0
        ? section(
            t("tree.verdicts"),
            h("div", { class: "list" }, ...evidence.slice().reverse().map((item) => h("button", { class: "row", type: "button", onclick: () => showDetail({ kind: "evidence", id: item.id }) }, mark(item.verdict), h("span", { class: "text", text: item.defect ? `${item.id} · ${t("pair.role.defect")}` : item.id })))),
          )
        : section(t("tree.verdicts"), h("p", { class: "sub", text: t("tree.verdicts.none") })),
      logic.nodeReview(node)
        ? section(
            t("tree.review"),
            h("p", null, t(`mark.${review.state}`), review.decided_at ? ` · ${I.relative(review.decided_at, now)}` : ""),
            review.note ? h("p", { text: t("tree.review.note", { note: review.note }) }) : null,
          )
        : null,
      section(t("tree.repo"), h("p", { text: t(node.repo_dirty === true ? "tree.repo.dirty" : node.repo_dirty === false ? "tree.repo.clean" : "compare.repo.unknown") }), h("p", { class: "sub", text: t("tree.repo.note") })),
      facts([
        [t("tree.detail.id"), copyable(node.id, t("tree.detail.id"))],
        [t("tree.detail.created"), exact(node.created_at)],
        [t("tree.detail.parent"), node.parent],
        [t("tree.detail.commit"), node.repo_commit ? h("code", { text: node.repo_commit }) : null],
      ]),
    ];
  }

  function askRestore(node, view) {
    const name = view.list.name;
    ask("restore", stakes(view), { name, id: node.checkpoint, title: nodeTitle(node) }, () => runRestore(name, node.checkpoint));
  }

  /* something that happened */

  function eventDetail(seq, now) {
    const record = findRecord(seq);
    if (!record) return [h("p", { class: "sub", text: t("detail.gone") })];
    const endings = logic.heldEndings(snapshot && snapshot.decided);
    const place = logic.recordPlace(record, endings);
    const checkpoint = logic.recordCheckpoint(record);
    const view = stationOf(place);
    const actions = view ? logic.machineActions(view) : null;
    const node = checkpoint ? findNode(`${place}:${checkpoint}`) : null;
    const missed = record.result !== "ok" ? h("p", { class: outcomeClass(record, "problem"), text: outcomeLabel(record) }) : null;
    return [
      detailTop(logSentence(record, endings), `${I.relative(record.ts, now)} · ${exact(record.ts)}`),
      missed,
      h(
        "div",
        { class: "actions" },
        node ? button(t("event.checkpoint", { id: checkpoint }), () => showDetail({ kind: "node", id: node.id })) : null,
        record.method === "env.handback" && actions && actions.changes ? button(t("action.changes"), () => runStationAction(place, "changes"), { disabled: Boolean(ui.pending), title: t("cost.changes") }) : null,
        record.job ? button(t("job.open"), () => showDetail({ kind: "job", id: record.job })) : null,
        machineLink(place),
      ),
      record.method === "env.handback" && actions && actions.changes ? h("p", { class: "sub", text: t("cost.changes") }) : null,
      facts([
        [t("log.detail.summary"), record.summary ? h("code", { text: record.summary }) : null],
        [t("log.detail.method"), record.method],
        [t("log.detail.result"), record.result],
        [t("log.detail.duration"), `${record.duration_ms || 0} ms`],
        [t("log.detail.seq"), record.seq],
      ]),
      record.hash ? section(t("log.detail.hash"), copyable(record.hash, t("log.detail.hash"))) : null,
    ];
  }

  /* a claim: what was said, what the verdicts say, and the check behind it */

  function findClaim(id) {
    const [env, number] = String(id).split(" ");
    return { env, claim: logic.claimRows(ui.claims.get(env)).find((one) => String(one.id) === number) || null };
  }

  // What is known about a check file, as marks.
  function checkMarks(check) {
    return [
      mark(check.confirmed ? "accepted" : "unconfirmed", { title: t(check.confirmed ? "mark.accepted.title" : check.changed ? "check.changed" : "mark.unconfirmed.title") }),
      check.sensitive === true ? mark("sensitive") : check.sensitive === false ? mark("insensitive") : null,
    ];
  }

  // The check behind a verdict or a claim: whether what is in the file now
  // was accepted, what changed since, and the button that accepts it.
  // `ran`: the checksum of what a verdict ran, when it is about one.
  function checkPart(env, path, ran) {
    if (!path || !stationOf(env) || ui.chainMissing) return null;
    readCheck(env, path);
    const known = ui.checks.get(checkKey(env, path));
    const check = logic.checkState(known && known.status, ui.claims.get(env), path);
    if (!check) return known && known.error ? section(t("check.title"), h("code", { text: path }), h("p", { class: "problem", text: t("check.gone", { why: known.error }) })) : null;
    const status = (stationOf(env) || {}).status;
    const repo = status && status.repo && status.repo.access !== "none" ? status.repo.host : null;
    const file = repo && !path.startsWith("/") ? `${repo.replace(/\/$/, "")}/${path}` : path;
    const gone = known && known.error;
    return section(
      t("check.title"),
      gone ? null : h("div", { class: "marks" }, ...checkMarks(check)),
      gone
        ? h("p", { class: "problem", text: t("check.gone", { why: known.error }) })
        : h("p", { class: "sub", text: t(check.confirmed ? "check.accepted" : check.changed ? "check.changed" : "check.unread", { when: check.acceptedAt ? I.relative(check.acceptedAt, new Date()) : "" }) }),
      check.sensitive === false ? h("p", { class: "sub", text: t("mark.insensitive.title") }) : null,
      ran && check.sha256 && ran !== check.sha256 ? h("p", { class: "problem", text: t("check.other") }) : null,
      copyable(file, t("check.file")),
      check.changed && check.accepted ? facts([[t("check.sha.accepted"), h("code", { text: check.accepted })], [t("check.sha.now"), h("code", { text: check.sha256 })]]) : check.sha256 ? h("div", { class: "block" }, h("span", { class: "sub", text: t("check.sha") }), copyable(check.sha256, t("check.sha"))) : null,
      gone ? null : h("div", { class: "actions" }, button(t(check.accept ? "check.read.accept" : "check.read"), () => readCheckFile(env, path), { disabled: Boolean(ui.pending) })),
    );
  }

  // The check itself, whole, with what was changed since it was accepted. It
  // is accepted here or nowhere: what is sent is the checksum of the content
  // on this sheet, and the runtime refuses it when the file is another by now.
  async function readCheckFile(env, path, again) {
    const answer = await askChain("check_show", { env, path });
    if (!answer || !answer.ok) {
      showRefusal(t("check.read.failed", { path }), answer && answer.error);
      return;
    }
    const shown = answer.data;
    const before = typeof shown.confirmed_content === "string" ? shown.confirmed_content : null;
    const lines = logic.checkLines(shown.content, before);
    const what = logic.confirmation("accept", {});
    const say = (code) => t(`effect.${code}`);
    sheet({
      title: t(shown.confirmed ? "check.sheet.title" : "ask.accept.title", { path }),
      wide: true,
      body: h(
        "div",
        { class: "detail-top" },
        again ? h("p", { class: "problem", role: "alert", text: t("check.edited") }) : null,
        before !== null ? h("p", { class: "sub", text: t("check.compared", { when: shown.confirmed_at ? I.relative(shown.confirmed_at, new Date()) : "" }) }) : null,
        before === null && shown.changed_since_confirmed ? h("p", { class: "sub", text: t("check.compared.gone") }) : null,
        h(
          "div",
          { class: "output diff-text check-text", tabindex: "0", role: "document", "aria-label": path },
          ...lines.map((line) => h("div", { class: `diff-line${line.op ? ` ${SIGN[line.op]}` : ""}` }, before !== null ? h("span", { class: `sign ${SIGN[line.op] || ""}`, text: `${line.op || " "} ` }) : null, h("span", { class: "code", text: line.text || " " }))),
        ),
        h("p", { class: "sub small" }, `${t("check.sha")} `, h("code", { text: shown.sha256 })),
      ),
      effects: shown.confirmed ? [t("check.accepted", { when: shown.confirmed_at ? I.relative(shown.confirmed_at, new Date()) : "" })] : [...what.effects.map(say), t("effect.accept_only_this")],
      undo: shown.confirmed ? null : t(`undo.${what.undo}`),
      label: t("ask.accept.go"),
      run: shown.confirmed ? null : () => acceptCheck(env, path, shown.sha256),
    });
  }

  async function acceptCheck(env, path, sha256) {
    const answer = await askChain("check_confirm", { env, path, sha256 });
    let edited = false;
    if (answer && answer.ok) showToast("ok", t("check.accept.done", { path }));
    else {
      const now = await askChain("check_status", { env, path });
      edited = Boolean(now && now.ok && now.data.sha256 !== sha256);
      if (!edited) showRefusal(t("check.accept.failed", { path }), answer && answer.error);
    }
    await readCheck(env, path, true);
    await readClaims(true);
    render(true);
    // Edited while it was being read: here is what it says now.
    if (edited) await readCheckFile(env, path, true);
  }

  // The same sealed check on the state before the work and on the one now.
  async function runCompare(env, claim) {
    ui.comparing = `${env} ${claim.id}`;
    render(true);
    const answer = await askChain("verify_compare", { env, check: claim.check, base: claim.base });
    if (answer && answer.ok) {
      if (answer.data && answer.data.job) openJob(answer.data.job, env);
      await readClaims(true);
      readMachine(env, true);
    } else showRefusal(t("pair.failed"), answer && answer.error);
    ui.comparing = null;
    render(true);
  }

  function pairSides(base, head, kind) {
    const box = (label, side) =>
      h(
        "div",
        { class: "side-box" },
        h("div", { class: "sub", text: label }),
        side && side.evidence ? h("div", { class: "marks" }, side.result ? mark(side.result) : null, evidenceLink(side.evidence)) : h("div", { class: "sub", text: t("pair.none") }),
        // Nothing had changed since, so it was not judged once more.
        side && side.judged_at ? h("div", { class: "sub", text: t("pair.judged", { when: I.relative(side.judged_at) }) }) : null,
      );
    return h("div", { class: "sides" }, box(t(kind === "probe" ? "pair.control" : "pair.before"), base), box(t(kind === "probe" ? "pair.defect" : "pair.after"), head));
  }

  const withdrawnWords = (claim, now) => t(claim.withdrawn_at ? (claim.withdrawn_by === "user" ? "claim.withdrawn.by.user" : "claim.withdrawn.by.agent") : "claim.withdrawn", { when: claim.withdrawn_at ? I.relative(claim.withdrawn_at, now) : "" });

  function claimDetail(id, now) {
    const { env, claim } = findClaim(id);
    if (!claim) return [h("p", { class: "sub", text: t("detail.gone") })];
    const said = t(claim.by === "user" ? "claim.by.user" : "claim.by.agent", { when: I.relative(claim.at, now) });
    const view = stationOf(env);
    const again = !claim.withdrawn && claim.base && view && isLive(view) && (!claim.baseline || !claim.head);
    return [
      detailTop(claim.text, `${said} · ${env}`, claim.withdrawn ? h("span", { class: "sub", text: withdrawnWords(claim, now) }) : mark(claim.mark, { text: claim.effect === "no_evidence" ? t("claims.no_evidence") : undefined })),
      claim.withdrawn ? h("p", { class: "sub", text: t("claim.withdrawn.about") }) : h("p", { text: t(claim.effect === "no_evidence" && claim.head ? (claim.head.result === "pass" ? "claim.effect.claimed.half" : "claim.effect.claimed.open") : `claim.effect.${claim.mark}`) }),
      section(t("pair.title"), pairSides(claim.baseline, claim.head)),
      again ? h("div", { class: "actions" }, button(t(ui.comparing === id ? "action.working" : "pair.run"), () => ask("compare", {}, { name: env, id: claim.base }, () => runCompare(env, claim)), { disabled: Boolean(ui.pending || ui.comparing) })) : null,
      !claim.withdrawn && !claim.base ? h("p", { class: "sub", text: t("claim.nobase") }) : null,
      checkPart(env, claim.check),
      facts([[t("claim.number"), claim.id], [t("claim.base"), claim.base]]),
      machineLink(env),
    ];
  }

  // What the agent claims about this machine, each with its check and what
  // the verdicts say: the reader's page, so the sentences come first.
  function claimsTable(env, digest) {
    const rows = logic.claimRows(ui.claims.get(env));
    const now = new Date();
    const result = (side) => (side && side.evidence ? h("div", { class: "cell-stack" }, mark(side.result, { plain: true }), evidenceLink(side.evidence)) : h("span", { class: "sub", text: t("pair.none") }));
    return h(
      "section",
      { class: "claims", "aria-label": t("claims.title") },
      h("h2", { text: claimsText(digest) }),
      h("p", { class: "sub prose", text: t("claims.about") }),
      ui.claimsError.has(env) ? h("p", { class: "problem", role: "status", text: t("claims.unread", { why: ui.claimsError.get(env) }) }) : null,
      h(
        "div",
        { class: "table-wrap", tabindex: "0", role: "group", "aria-label": t("claims.title") },
        h(
          "table",
          { class: "claims-table" },
          h("thead", null, h("tr", null, ...["claim", "effect", "before", "after", "check"].map((key) => h("th", { scope: "col", text: t(`claims.col.${key}`) })))),
          h(
            "tbody",
            null,
            ...rows.map((claim) => {
              const id = `${env} ${claim.id}`;
              const here = ui.detail && ui.detail.kind === "claim" && ui.detail.id === id;
              const check = logic.checkState((ui.checks.get(checkKey(env, claim.check)) || {}).status, ui.claims.get(env), claim.check);
              return h(
                "tr",
                { class: [here ? "current" : "", claim.withdrawn ? "withdrawn" : ""].filter(Boolean).join(" ") || null },
                h("td", null, h("button", { class: "claim-text", type: "button", "data-key": `claim:${id}`, text: claim.text, onclick: () => showDetail({ kind: "claim", id }) })),
                h("td", null, claim.withdrawn ? h("span", { class: "sub", text: withdrawnWords(claim, now) }) : mark(claim.mark, { text: claim.effect === "no_evidence" ? t("claims.no_evidence") : undefined })),
                h("td", null, result(claim.baseline)),
                h("td", null, result(claim.head)),
                h("td", null, h("div", { class: "cell-stack" }, h("code", { text: claim.check }), check ? h("div", { class: "marks" }, ...checkMarks(check).slice(claim.mark === "unconfirmed" ? 1 : 0)) : null)),
              );
            }),
          ),
        ),
      ),
    );
  }

  function openClaims(env) {
    if (ui.view !== "stations" || ui.selected !== env || shownTarget(stationOf(env)) !== null) openStation(env, "");
    ui.claimsOpen = true;
    render(true);
  }

  /* a job: why it failed, what it printed, what it found */

  async function readJob(id) {
    const known = ui.jobs.get(id) || {};
    if (known.loading || (known.status && !logic.jobReport(known.status).active)) return;
    ui.jobs.set(id, { ...known, loading: true });
    const [status, logs] = await Promise.all([read("job.status", { job: id }), read("job.logs", { job: id, tail: 200 })]);
    const next = {
      status: status.ok ? status.data : known.status || null,
      error: status.ok ? null : status.error,
      output: logs.ok ? { stdout: logs.data.stdout, stderr: logs.data.stderr } : known.output || null,
    };
    const changed = JSON.stringify([known.status, known.output, known.error]) !== JSON.stringify([next.status, next.output, next.error]);
    ui.jobs.set(id, next);
    if (changed) render(true);
  }

  function jobDetail(id, now) {
    const known = ui.jobs.get(id);
    if (!known || (!known.status && !known.error)) return [detailTop(t("job.kind.other"), t("evidence.loading"))];
    if (!known.status) return [detailTop(t("job.kind.other")), problem(known.error)];
    const status = known.status;
    const report = logic.jobReport(status);
    const changes = String(status.kind).startsWith("env.diff") || String(status.kind).startsWith("review.diff") ? logic.changesOf(status.result) : null;
    const output = known.output || {};
    const outcome = logic.jobOutcome(status);
    const took = report.tookMs !== null ? t("job.took", { when: report.tookMs < 60000 ? t("duration.seconds", { n: Math.max(1, Math.round(report.tookMs / 1000)) }) : I.duration(report.tookMs) }) : null;
    return [
      detailTop(t("job.line", { kind: jobName(status.kind), state: t(`job.${status.state}`) }), [status.env, I.relative(status.started_at || status.created_at, now), took].filter(Boolean).join(" · ")),
      report.active ? h("p", { class: "sub", role: "status", text: t(String(status.kind).includes("diff") ? "job.active.diff" : "job.active") }) : null,
      outcome ? outcomeView(outcome, now) : null,
      // The exit code of a verdict says the same as its outcome.
      report.message || (report.exit && !outcome)
        ? section(t("job.reason"), report.message ? h("p", { class: "problem", text: report.message }) : null, report.exit ? h("p", { text: t("job.exit", { n: report.exit }) }) : null)
        : null,
      report.evidence && !outcome ? h("div", { class: "actions" }, button(t("latest.open"), () => showDetail({ kind: "evidence", id: report.evidence }))) : null,
      changes ? changesView(changes, id) : null,
      output.stderr ? section(t("job.stderr"), h("pre", { class: "output", tabindex: "0", text: output.stderr })) : null,
      output.stdout ? section(t("job.stdout"), h("pre", { class: "output", tabindex: "0", text: output.stdout })) : null,
      !output.stderr && !output.stdout && !changes && !outcome ? h("p", { class: "sub", text: t("job.silent") }) : null,
      facts([
        [t("job.id"), copyable(id, t("job.id"))],
        [t("log.detail.method"), status.kind],
        [t("job.code"), report.code],
        [t("job.started"), exact(status.started_at || status.created_at)],
        [t("job.finished"), exact(status.finished_at)],
      ]),
      h("div", { class: "actions" }, machineLink(status.env)),
    ];
  }

  const SIGN = { "+": "plus", "-": "minus", "~": "edit" };
  const CHANGES_FIRST = 60;
  function changesView(changes, id) {
    if (changes.total === 0) return h("p", { text: t("changes.none") });
    return h(
      "div",
      { class: "detail-top" },
      h("p", { class: "sub", text: t("changes.legend") }),
      ...changes.groups.map((group) => {
        const all = ui.openDetails.has(`changes:${id}:${group.key}`);
        const shown = all ? group.lines : group.lines.slice(0, CHANGES_FIRST);
        return section(
          t(`changes.${group.key}`, { n: group.lines.length }),
          ...shown.map((line) =>
            h(
              "div",
              null,
              h("div", { class: "change" }, h("span", { class: `sign ${SIGN[line.sign]}`, text: line.sign }), h("code", { text: line.text }), line.note ? h("span", { class: "sub small", text: t(`changes.note.${line.note}`) }) : null),
              line.diff && line.diff.length > 0
                ? details(`diff:${id}:${line.text}`, t("changes.text"), h("div", { class: "output diff-text" }, ...line.diff.map((piece) => h("div", { class: "diff-line" }, h("span", { class: `sign ${SIGN[piece.op] || ""}`, text: `${piece.op || " "} ` }), piece.text))))
                : null,
            ),
          ),
          shown.length < group.lines.length
            ? button(
                t("inbox.more", { n: group.lines.length - shown.length }),
                () => {
                  ui.openDetails.add(`changes:${id}:${group.key}`);
                  render(true);
                },
                { small: true },
              )
            : null,
        );
      }),
      changes.unread.length > 0 ? section(t("changes.unread"), ...changes.unread.map((text) => h("p", { class: "sub", text }))) : null,
    );
  }

  /* the machine itself */

  // `id` is the workspace, or "workspace target" for one of its targets: what
  // is known of that one, then the workspace it belongs to.
  function aboutDetail(id, now) {
    const [name, targetName] = id.split(" ");
    const view = stationOf(name);
    const target = targetName ? list(targetsOf(name)).find((one) => one.name === targetName) : null;
    if (!view || (targetName && !target)) return [h("p", { class: "sub", text: t("detail.gone") })];
    const status = view.status || {};
    return [
      ...(target ? aboutTarget(name, target) : [detailTop(name, t("machine.about"))]),
      section(t("station.boundary"), ...boundaryLines(view).map((text) => h("p", { text }))),
      facts([
        [t("detail.repo"), status.repo && status.repo.access !== "none" ? status.repo.host : null],
        [t("detail.address"), view.list.address || status.address],
        [t("detail.memory"), status.memory_mb || view.list.memory_mb ? t("unit.mib", { n: status.memory_mb || view.list.memory_mb }) : ""],
        [t("detail.cpus"), status.cpus],
        [t("detail.disk"), diskFact(view)],
        [t("detail.sound"), status.sound ? t("detail.sound.on") : null],
        [t("detail.image"), status.image],
        [t("detail.created"), status.created_at ? I.relative(status.created_at, now) : ""],
        [t("detail.session"), view.list.session],
        [t("detail.id"), status.id ? copyable(status.id, t("detail.id")) : null],
      ]),
    ];
  }

  // How large a workspace's disk is, and what that takes here.
  function diskFact(view) {
    const [size, used] = [logic.mainDiskOf(view), logic.diskUseOf(view)];
    if (size === null) return null;
    return used === null ? diskWords(size) : h("span", { text: t("detail.disk.used", { size: diskWords(size), used: diskWords(used) }), title: t("detail.disk.shared") });
  }

  // What a target was given for this start is said only when it was given.
  function aboutTarget(env, target) {
    const kind = targetKind(env, target.name);
    const said = targetRead(env, target.name);
    const given = (said && said.devices) || {};
    return [
      detailTop(target.name, t("machine.about")),
      facts([
        [t("detail.backend"), kind ? t(`detail.backend.${kind.backend}`) : null],
        [t("detail.memory"), target.memory_mb ? t("unit.mib", { n: target.memory_mb }) : null],
        [t("detail.network"), given.outbound ? t("detail.network.outbound") : null],
        [t("detail.sound"), given.sound ? t("detail.sound.on") : null],
      ]),
      h("h2", { class: "title", text: t("detail.of_workspace", { name: env }) }),
    ];
  }

  /* ------------------------------------------ M4: evidence (design 0020 §6) */

  const NARROWING = ["check", "image", "job"];

  // Evidence does not change once it is registered: what was read is kept.
  async function loadEvidence(id) {
    const known = ui.evidence.get(id);
    // One that failed is asked for again, and one read while its other half
    // was still being judged.
    if (known && !known.error && !known.unsettled) return;
    const state = { got: null, other: null, frame: null, serial: null, verify: null, job: null, baseline: null, error: null, unsettled: false };
    ui.evidence.set(id, state);
    const got = await read("evidence.get", { id });
    if (!got.ok) {
      state.error = got.error;
      render(true);
      return;
    }
    state.got = got.data;
    render(true);
    const manifest = got.data.manifest;
    loadStates(true);
    if (got.data.pair && got.data.pair.other) {
      const other = await read("evidence.get", { id: got.data.pair.other });
      if (other.ok) state.other = { id: other.data.manifest.id, verdict: other.data.manifest.verdict };
    }
    await loadSoftware(state);
    for (const [key, path] of Object.entries(logic.evidencePicks(got.data.files))) {
      if (!path) continue;
      try {
        const file = await invoke("evidence_file", { id, path });
        if (file.ok) state[key] = file.data;
      } catch {
        // The rest of the evidence is shown without it.
      }
    }
    // The job the evidence belongs to: a matrix or a bisection is drawn as
    // a table, a verdict with a baseline gets the baseline's result.
    if (manifest.job) {
      const status = await read("job.status", { job: manifest.job });
      state.job = status.ok ? { state: "ready", status: status.data } : { state: "gone" };
      const result = status.ok && status.data.result;
      state.unsettled = Boolean(status.ok && !got.data.pair && /^verify\.(compare|probe)\b/.test(String(status.data.kind)) && logic.jobReport(status.data).active);
      if (manifest.baseline || (result && result.baseline)) {
        const baseline = await read("baseline.result", { job: manifest.job });
        if (baseline.ok) state.baseline = baseline.data;
      }
    }
    render(true);
  }

  // What changed in the software between the two sides of a before/after
  // pair, when both took an inventory. The pair can be one only a claim knows.
  async function loadSoftware(state) {
    const pair = pairOf(state);
    if (!pair || pair.kind !== "compare" || !pair.base || !pair.head) return;
    const mine = state.got.manifest;
    const id = pair.base.evidence === mine.id ? pair.head.evidence : pair.base.evidence;
    const other = await read("evidence.get", { id });
    if (!other.ok) return;
    const [base, head] = pair.base.evidence === mine.id ? [mine, other.data.manifest] : [other.data.manifest, mine];
    const { ask: targets, half } = logic.inventoryPairs(base, head);
    if (targets.length === 0 && !half) return;
    const diffs = [];
    for (const target of targets) {
      const answer = await send("evidence_sbom_diff", { base: base.id, head: head.id, target });
      diffs.push(answer.ok ? { target, view: logic.inventoryDiff(answer.data, SOFTWARE_MOST) } : { target, error: answer.error || {} });
    }
    state.software = { diffs, half };
  }

  async function verifyEvidence(id) {
    const state = ui.evidence.get(id);
    state.verify = { state: "checking" };
    render(true);
    const answer = await read("evidence.verify", { id });
    state.verify = answer.ok ? { state: "ok" } : { state: "bad", error: answer.error };
    render(true);
  }

  // A verdict in a table: the same mark as everywhere.
  const verdictCell = (verdict) => (verdict ? mark(verdict) : h("span", { class: "muted", text: "—" }));

  const evidenceLink = (id) =>
    id ? h("button", { class: "link", type: "button", text: id, onclick: () => showDetail({ kind: "evidence", id }) }) : h("span", { class: "muted", text: "—" });

  function resultTable(caption, head, rows) {
    return h(
      "div",
      { class: "table-wrap", tabindex: "0", role: "group", "aria-label": caption },
      h(
        "table",
        null,
        h("caption", { text: caption }),
        h("thead", null, h("tr", null, ...head.map((text) => h("th", { scope: "col", text })))),
        h("tbody", null, ...rows),
      ),
    );
  }

  const tableRow = (current, ...cells) =>
    h("tr", { class: current ? "current" : null, "aria-current": current ? "true" : null }, ...cells.map((cell) => h("td", null, cell)));

  function jobTables(manifest, job) {
    if (!job) return null;
    if (job.state === "gone") return h("p", { class: "sub", text: t("evidence.job.gone", { job: manifest.job }) });
    const table = logic.jobTable(job.status, manifest.id);
    if (!table) return null;
    if (table.kind === "matrix") {
      return section(
        t("evidence.matrix.title"),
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
    return section(
      t("evidence.bisect.title"),
      h("p", { text: `${t(`evidence.bisect.status.${table.status}`)}${ends ? ` · ${ends}` : ""}` }),
      resultTable(
        t("evidence.bisect.caption", { n: table.rows.length, all: table.candidates }),
        [t("evidence.col.commit"), t("evidence.col.verdict"), t("evidence.col.class"), t("evidence.col.subject"), t("evidence.col.build"), t("evidence.col.evidence")],
        table.rows.map((row) =>
          tableRow(row.current, h("code", { text: row.commit }), verdictCell(row.verdict), t(`evidence.class.${row.cls}`), row.subject, row.build === null ? "—" : String(row.build), evidenceLink(row.evidence)),
        ),
      ),
    );
  }

  function baselineTables(manifest, answer, now) {
    const table = logic.baselineTable(answer, manifest.id);
    if (!table) return null;
    return section(
      t("evidence.base.title"),
      h("div", { class: "marks" }, h("span", { text: t("evidence.base.overall") }), verdictCell(table.overall)),
      h("div", { class: "marks" }, h("span", { text: t("evidence.base.own") }), verdictCell(table.own)),
      resultTable(
        t("evidence.base.checks"),
        [t("evidence.col.check"), t("evidence.col.verdict"), t("evidence.col.note"), t("evidence.col.evidence")],
        table.checks.map((check) => tableRow(check.current, check.name, verdictCell(check.verdict), check.note || "", evidenceLink(check.evidence))),
      ),
      table.deviations.length === 0
        ? h("p", { class: "sub", text: t("evidence.base.none") })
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
                  ? h("span", null, h("span", { text: t("evidence.base.waived", { when: I.relative(deviation.waiver.approved_at, now) }) }), " ", h("span", { class: "quoted", title: t("quoted.agent_note"), text: deviation.waiver.reason }))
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

  // Both halves of a pair, what they come to together, and the way to each.
  function pairBlock(pair) {
    return [
      h("div", { class: "marks" }, pairMark(pair)),
      h("p", { class: "sub", text: pairAbout(pair) }),
      pairSides(pair.base, pair.head, pair.kind),
      pair.defect ? h("p", { class: "sub", text: t("pair.defect.named", { name: pair.defect.name, what: pair.defect.description }) }) : null,
      pair.why ? h("p", { class: "sub", text: pair.why }) : null,
    ];
  }

  // The other half of this verdict's pair, when it is one of two: as the
  // evidence itself says, or else as a claim does.
  function pairOf(state) {
    const { manifest, pair } = state.got;
    const name = manifest.workspace;
    const row = { id: manifest.id, verdict: manifest.verdict, check_file: manifest.inputs && manifest.inputs.check_file, pair };
    return logic.pairView(row, state.other, ui.claims.get(name)) || pairsOf(name).find((one) => one.base && one.head && (one.head.evidence === manifest.id || one.base.evidence === manifest.id)) || null;
  }

  function pairPart(state) {
    const found = pairOf(state);
    return found ? section(t(found.kind === "probe" ? "pair.title.probe" : "pair.title"), ...pairBlock(found)) : null;
  }

  const SOFTWARE_MOST = 20; // lines of each group of a software comparison

  const statementWords = (text) => (logic.statementKnown(text) ? t("software.statement") : text);

  function softwarePart(state) {
    if (!state.software) return null;
    const { diffs, half } = state.software;
    const part = section(t("software.title"));
    for (const { target, view, error } of diffs) {
      if (target) part.append(h("p", null, h("code", { text: target })));
      if (error) {
        part.append(h("p", { class: "problem", text: t("software.failed", { why: error.message || "" }) }));
        continue;
      }
      part.append(h("p", { class: "sub", text: t("software.counts", { before: view.base.components, after: view.head.components, same: view.same }) }));
      if (view.groups.length === 0) part.append(h("p", { text: t("software.same") }));
      for (const group of view.groups) {
        part.append(
          h(
            "div",
            null,
            h("div", { class: "sub", text: t(`software.${group.key}`, { n: group.n }) }),
            ...group.lines.map((line) => h("div", { class: "change", title: line.title }, h("span", { class: `sign ${SIGN[line.sign]}`, text: line.sign }), h("code", { text: line.text }))),
            group.more > 0 ? h("p", { class: "sub small", text: t("software.more", { n: group.more }) }) : null,
          ),
        );
      }
      if (view.statement) part.append(h("p", { class: "sub small", text: statementWords(view.statement) }));
    }
    if (half) part.append(h("p", { class: "sub", text: t("software.half") }));
    return part;
  }

  // What was seen from outside, in a sentence: a pass alone does not say
  // whether a port refused or was silent.
  function lookBlock(look) {
    const names = { port: look.port, code: look.code, said: look.said, names: look.offered.join(t("list.sep")), ms: look.ms, s: Math.round(look.ms / 1000) };
    const what = look.seen === "closed" ? `look.closed.${look.how || "plain"}` : `look.${look.seen}`;
    return h(
      "div",
      { class: "step-more" },
      h("div", { class: "sub small", text: t("look.from") }),
      h("div", { text: t(what, names) }),
      look.wanted && !look.silent ? h("div", { class: "sub", text: t(`look.wanted.${look.wanted}`) }) : null,
      look.typed ? h("div", { class: "sub", text: t("look.typed") }) : null,
      look.silent ? h("div", { class: "sub", text: t("look.silent") }) : null,
      look.seen === "no_answer" ? null : h("div", { class: "sub small", text: t("look.took", names) }),
    );
  }

  // Every port at once: how many of each, and first the ones that should not
  // be open. At most 30 are named.
  function portsBlock(ports) {
    const named = (list) => list.slice(0, 30).join(t("list.sep")) + (list.length > 30 ? t("ports.more", { n: list.length - 30 }) : "");
    return h(
      "div",
      { class: "step-more" },
      h("div", { class: "sub small", text: t("ports.from", { s: ports.s }) }),
      h("div", { text: ports.count ? t("ports.open", { n: ports.count, names: named(ports.open) }) : t("ports.none") }),
      ports.extra.length ? h("div", { text: t("ports.extra", { names: named(ports.extra) }) }) : null,
      h("div", { class: "sub", text: t("ports.rest", { closed: ports.closed, silent: ports.silent }) }),
    );
  }

  // The inventory a step took: how much, of what system, told by whom, asked
  // which way, and what it is not.
  function inventoryBlock(record) {
    return h(
      "div",
      { class: "step-more" },
      h("div", { text: t("inventory.line", { n: record.components, os: record.os || t("inventory.os.none") }) }),
      h("div", { class: "sub", text: t(`inventory.via.${record.via === "checker" ? "checker" : "guest"}`) }),
      ...list(record.sources).map((source) => h("div", { class: "sub", title: source.query, text: t(source.left_out > 0 ? "inventory.source.left" : "inventory.source", { name: source.name, n: source.packages, left: source.left_out }) })),
      record.file ? h("div", { class: "sub small" }, `${t("inventory.file")} `, h("code", { text: record.file, title: record.sha256 })) : null,
      h("div", { class: "sub small", text: statementWords(record.statement) }),
    );
  }

  // The titles of the rules a disk is held against, in the window's language,
  // which the runtime is told first. Until they are there, and without them,
  // the rules' own names stand.
  function auditRules() {
    const lang = I.lang();
    if (!ui.auditRules.has(lang)) {
      ui.auditRules.set(lang, []);
      tellLanguage()
        .then(() => read("audit.rules", {}))
        .then((answer) => {
          if (!answer.ok) return;
          ui.auditRules.set(lang, list(answer.data.rules));
          render(true);
        });
    }
    return ui.auditRules.get(lang);
  }

  // What a rule of a look at a disk ran into: the first places, and how many
  // more; or why it has none to name.
  function auditWhere(line) {
    const blind = line.blind ? h("div", { class: "sub", text: t("audit.blind", line) }) : null;
    if (line.state === "missed") return [blind];
    if (line.state !== "found") {
      const why = { unanswered: "audit.unanswered", accepted: "audit.accepted" };
      return [h("div", { class: "sub", text: t(why[line.state], { ...line, n: line.accepted }) }), blind];
    }
    const rest = [line.more ? t("audit.where.more", { n: line.more }) : null, line.accepted ? t("audit.accepted.some", { n: line.accepted }) : null].filter(Boolean);
    return [
      ...line.first.map((what) => h("div", null, h("code", { text: what }))),
      rest.length ? h("div", { class: "sub", text: rest.join(t("list.sep")) }) : null,
      blind,
    ];
  }

  // A look at a system's disk (design 0038): how many rules held, and each
  // that did not.
  function auditBlock(view) {
    return h(
      "div",
      { class: "step-more" },
      h("div", { class: "sub", text: view.declared ? t("audit.of", { name: view.declared }) : t("audit.of.none") }),
      h("div", { text: t("audit.counts", { pass: view.pass, fail: view.fail, unanswered: view.unanswered, na: view.na }) }),
      view.lines.length ? h("div", { class: "sub small", text: t("audit.table") }) : null,
      view.lines.length
        ? h(
            "ul",
            { class: "steps-list audit-list" },
            ...view.lines.map((line) =>
              h(
                "li",
                null,
                line.state === "accepted" ? h("span", { class: "mark-icon muted", "aria-hidden": "true", text: "·" }) : markIcon(line.state === "found" ? "fail" : "inconclusive"),
                h("div", { class: "text" }, h("div", { text: line.title, title: line.why }), h("div", { class: "sub small" }, `${t(`audit.severity.${line.severity}`)} · `, h("code", { text: line.id })), ...auditWhere(line)),
              ),
            ),
          )
        : null,
      view.scap ? h("div", { class: "sub", text: t("audit.scap", view.scap) }) : null,
      view.file ? h("div", { class: "sub small" }, `${t("audit.file")} `, h("code", { text: view.file, title: view.sha256 })) : null,
      h("div", { class: "sub small", text: logic.auditStatementKnown(view.statement) ? t("audit.statement") : view.statement }),
    );
  }

  function stepItem(step) {
    const look = logic.outsideLook(step);
    const ports = logic.everyPort(step);
    const audit = logic.auditView(step, step.audit ? auditRules() : null);
    // What was seen is said below, and stands for the runtime's own sentence.
    const detail = look || ports || (audit && step.verdict !== "inconclusive") || (step.sbom && step.verdict === "pass") ? null : step.detail;
    const reason = look && look.seen === "no_answer" ? null : step.reason;
    return h(
      "li",
      null,
      markIcon(step.verdict),
      h("div", { class: "text" }, h("div", { text: `${step.index}. ${step.kind}${step.target ? ` · ${step.target}` : ""}${reason ? ` · ${I.has(`reason.${reason}`) ? t(`reason.${reason}`) : reason}` : ""}${detail ? ` · ${detail}` : ""}` }), look ? lookBlock(look) : null, ports ? portsBlock(ports) : null, audit ? auditBlock(audit) : null, step.sbom ? inventoryBlock(step.sbom) : null),
    );
  }

  /* --------------- what goes out of the app and comes in (0032, 0034) */

  const userHome = () => logic.homeOf(snapshot && snapshot.runtime && snapshot.runtime.home);
  const proposed = (name) => (userHome() ? `${userHome()}/Downloads/${name}` : "");
  const spell = (problems, labels) => problems.map((item) => t(`path.problem.${item.code}`, { field: labels[item.field] || item.field }));

  // A sheet that asks for paths. `draft` turns what was typed into the
  // arguments, `start` is what it holds the first time it is opened.
  function askPaths({ key, act, names, start, fields, draft, effects, undo, run }) {
    const form = { ...start, ...ui.forms.get(key) };
    const labels = Object.fromEntries(fields.map((field) => [field.key, field.label]));
    sheet({
      title: t(`ask.${act}.title`, names),
      wide: true,
      body: formFields(form, fields),
      effects: effects.map((code) => t(`effect.${code}`, names)),
      undo: undo ? t(`undo.${undo}`, names) : null,
      label: t(`ask.${act}.go`, names),
      check: () => spell(draft(form).problems, labels),
      // Kept until it went through: a refusal is put right, not typed anew.
      run: () => {
        ui.forms.set(key, form);
        run(draft(form).args);
      },
    });
  }

  // Open a port of a machine on this Mac (design 0029). Asked for here it is
  // the person's own doing, which is the approval; what the runtime refuses
  // it says in the sheet, which stays with what was typed. Into a target it
  // goes to the network card, so a program that listens only on the target's
  // own loopback is not reached; into a workspace such a one is.
  function askForward(env, target) {
    const machine = machineName(env, target);
    const form = { guest: "", host: "" };
    const labels = { guest: t("forward.guest"), host: t("forward.host") };
    sheet({
      title: t("forward.ask.title", { machine }),
      body: formFields(form, [
        { key: "guest", label: labels.guest, placeholder: "1–65535", hint: target ? t("forward.guest.hint.target") : null },
        { key: "host", label: labels.host, placeholder: t("forward.host.free"), hint: t("forward.host.hint") },
      ]),
      effects: [t("forward.effect.anyone"), t("forward.effect.ends")],
      label: t("forward.ask.go"),
      check: () => logic.forwardDraft(form).problems.map((item) => t(`forward.problem.${item.code}`, { field: labels[item.field] })),
      attempt: async (waiting) => {
        const answer = await sendForward(env, target, { action: "add", ...logic.forwardDraft(form).args });
        if (answer.ok) {
          const { forward, changed } = answer.data;
          showToast("ok", t(changed ? "forward.done" : "forward.done.already", { address: `${forward.host}:${forward.host_port}`, port: forward.guest_port, machine }));
          return [];
        }
        // Nobody is left to read it in the sheet.
        if (!waiting()) showRefusal(t("forward.failed", { machine }), answer.error);
        return [(answer.error && answer.error.message) || t("read.failed"), answer.error && answer.error.next].filter(Boolean);
      },
    });
  }

  async function closeForward(env, target, row) {
    if (!invoke || ui.closing.has(row.key)) return;
    ui.closing.add(row.key);
    render(true);
    const answer = await sendForward(env, target, { action: "remove", guestPort: null, hostPort: row.hostPort });
    ui.closing.delete(row.key);
    render(true);
    if (answer.ok) showToast("ok", t("forward.closed", { address: row.address }));
    else showRefusal(t("forward.close.failed", { address: row.address }), answer.error);
  }

  // One request about a forward; when it returns the page has read what is
  // open now.
  async function sendForward(env, target, args) {
    const answer = await send(target ? "target_forward" : "env_forward", target ? { env, name: target, ...args } : { env, ...args });
    ui.windowTurn += 1;
    await readAgain(env, target);
    render(true);
    return answer;
  }

  // Suspend a machine (design 0028). The peer targets of a workspace have to
  // be suspended before it: the sheet names them, and they go first. What the
  // runtime refuses is said in the sheet, which stays, with what is suspended
  // by then; going on from there does the rest.
  function askSuspend(env, name) {
    const view = stationOf(env);
    if (!view) return;
    const targets = targetsOf(env);
    const steps = logic.suspendSteps("suspend", name, targets);
    const peers = steps.filter((step) => step !== null);
    const several = !name && peers.length > 0;
    const names = { env, machine: machineName(env, name), names: peers.join(t("list.sep")), n: peers.length, size: memoryWords(logic.stepsMemory(steps, view, targets)) };
    const what = logic.confirmation("suspend", { target: Boolean(name) });
    sheet({
      title: t(several ? "ask.suspend.title.with" : "ask.suspend.title", names),
      body: several ? h("p", { class: "lead", text: t("ask.suspend.first", names) }) : null,
      effects: what.effects.map((code) => t(`effect.${code}${several && I.has(`effect.${code}.all`) ? ".all" : ""}`, names)),
      undo: t(`undo.${what.undo}`),
      label: t("ask.suspend.go"),
      attempt: async (waiting) => {
        const { done, failed } = await runSuspension(env, name, "suspend", waiting);
        if (!failed) return [];
        const error = failed.error || {};
        return [soFar(env, "suspend", done), several ? t("suspend.not_done", { machine: machineName(env, failed.step) }) : null, error.message || t("read.failed"), error.next].filter(Boolean);
      },
    });
  }

  function askDropMemory(env, name) {
    const names = name ? [] : keptNames(env);
    const machine = machineName(env, name);
    ask("drop_memory", { kept: names.length }, { machine, name: env, names: names.join(t("list.sep")) }, () => runSuspension(env, name, "discard"));
  }

  const soFar = (env, action, done) => (done.length > 0 ? t(`suspend.so_far.${action}`, { names: done.map(({ step }) => step || env).join(t("list.sep")) }) : null);

  // Suspend, resume or discard: a target (`name`), or a workspace with the
  // targets that go with it, one after the other. It stops at the first that
  // is refused; what went through before stays as it is now and is said.
  // `waiting()`: whether a sheet is still there to say what went wrong.
  async function runSuspension(env, name, action, waiting) {
    if (!invoke || ui.pending) return { done: [], failed: { step: name, error: { message: t("hint.SYSEMBLE_BUSY") } } };
    const steps = logic.suspendSteps(action, name, targetsOf(env));
    ui.pending = { env, action, whole: !name, step: steps[0] };
    ui.windowTurn += 1;
    render(true);
    const { done, failed } = await logic.runSteps(
      steps,
      (step) => send(step ? "target_suspend" : "env_suspend", step ? { env, name: step, action } : { env, action }),
      async (step) => {
        if (step !== steps[0]) await readTargets(env);
        ui.pending.step = step;
        render(true);
      },
    );
    // What is on the page is from before; it is read again before the
    // buttons come back.
    ui.windowTurn += 1;
    await readAgain(env, null);
    await readTargets(env);
    if (!name) await loadCredentials(true); // suspending takes them off
    ui.pending = null;
    readMachine(env, true);
    render(true);
    if (!failed) {
      const said = done.length === 1 ? machineName(env, done[0].step) : done.map(({ step }) => step || env).join(t("list.sep"));
      const bytes = done.reduce((sum, { data }) => sum + (data.bytes || 0), 0);
      const notes = [action === "suspend" && bytes > 0 ? t("suspend.kept_in", { size: sizeWords(bytes) }) : "", ...done.flatMap(({ data }) => list(data.warnings))];
      showToast("ok", t(`suspend.done.${action}`, { names: said }), notes.filter(Boolean).join(" · "));
    } else if (!waiting || !waiting()) {
      const error = failed.error || {};
      const before = soFar(env, action, done);
      showRefusal(t(`suspend.failed.${action}`, { machine: machineName(env, failed.step) }), { ...error, message: sentences([before, error.message || t("read.failed")]) });
    }
    return { done, failed };
  }

  async function send(command, args) {
    try {
      return (await invoke(command, args)) || { ok: false, error: null };
    } catch (error) {
      return { ok: false, error: { message: String((error && error.message) || error) } };
    }
  }

  // Read a job until it has ended, wherever the person goes meanwhile.
  async function followJob(job) {
    for (let failed = 0; failed < 5; ) {
      await readJob(job);
      const known = ui.jobs.get(job) || {};
      if (known.status && !logic.jobReport(known.status).active && known.status.state !== "awaiting_approval") return known.status;
      failed = known.error ? failed + 1 : 0;
      await pause(1000);
    }
    return null;
  }

  // Something that a job does: carrying a file, or a replay. The line under
  // its button (`carriedLine`) says how it goes and what came of it.
  async function carry(key, command, args, act, form) {
    ui.carried.set(key, { starting: true });
    render(true);
    const answer = await send(command, args);
    const job = answer.ok && answer.data && answer.data.job;
    if (!job) {
      ui.carried.delete(key);
      showRefusal(t(`carry.failed.${act}`), answer.error);
      render(true);
      return;
    }
    ui.forms.delete(form);
    ui.carried.set(key, { job });
    render(true);
    const status = await followJob(job);
    if (!status) return;
    const words = t("job.line", { kind: jobName(status.kind), state: t(`job.${status.state}`) });
    const outcome = logic.jobOutcome(status);
    if (status.state === "succeeded" && outcome && outcome.is === "replay") showToast(outcome.outcome === "reproduced" ? "ok" : "warn", words, t(`replay.${outcome.outcome}`));
    else if (status.state === "succeeded") showToast("ok", words);
    else if (status.state !== "cancelled") showRefusal(words, status.error);
    if (act === "state" || act === "replay") await loadStates(true);
    render(true);
  }

  function carrying(key) {
    const one = ui.carried.get(key);
    if (!one) return false;
    const known = one.job && ui.jobs.get(one.job);
    return Boolean(one.starting || !known || !known.status || logic.jobReport(known.status).active);
  }

  function carriedLine(key) {
    const one = ui.carried.get(key);
    if (!one) return null;
    const known = one.job && ui.jobs.get(one.job);
    if (!known || !known.status) return h("p", { class: "sub", role: "status", text: t("carry.starting") });
    const report = logic.jobReport(known.status);
    const outcome = logic.jobOutcome(known.status);
    return h(
      "div",
      { class: "block", role: "status" },
      h(
        "div",
        { class: "now-line" },
        jobIcon(known.status.state),
        h("span", { class: "text", text: t("job.line", { kind: jobName(known.status.kind), state: t(`job.${known.status.state}`) }) }),
        button(t("job.open"), () => openJob(one.job, known.status.env), { small: true }),
        report.active ? button(t("action.cancel"), () => cancelJob(one.job), { small: true }) : null,
      ),
      report.message ? h("p", { class: "problem", text: report.message }) : null,
      outcome ? outcomeView(outcome, new Date()) : null,
    );
  }

  const sizeWords = (bytes) => (bytes >= 1024 ** 3 ? t("unit.gib", { n: (bytes / 1024 ** 3).toFixed(1) }) : t("unit.mib", { n: Math.max(1, Math.round((bytes || 0) / 1024 ** 2)) }));

  const memoryWords = (mb) => (mb >= 1024 ? t("unit.gib", { n: (mb / 1024).toFixed(1).replace(/\.0$/, "") }) : t("unit.mib", { n: mb }));

  // Inputs of verdicts that an archive does not hold, and why.
  function withheldBlock(items) {
    if (list(items).length === 0) return null;
    return h("div", null, h("p", { class: "sub", text: t("carry.withheld", { n: items.length }) }), ...items.map((item) => h("p", { class: "sub small" }, h("code", { text: item.path }), ` · ${t(`carry.withheld.${item.reason === "secret" ? "secret" : "missing"}`)}`)));
  }

  // What came of a job, in the words of `logic.jobOutcome`.
  function outcomeView(outcome, now) {
    if (outcome.is === "pair") return h("div", { class: "block" }, ...pairBlock(outcome));
    if (outcome.is === "replay") return replayBlock(outcome, now);
    if (outcome.is === "signed") return signedFacts(outcome);
    if (outcome.is === "audit") {
      return h("div", { class: "block" }, h("div", { class: "marks" }, mark(outcome.verdict), outcome.image ? h("code", { text: outcome.image }) : null), outcome.detail ? h("p", { text: outcome.detail }) : null);
    }
    if (outcome.is === "file") {
      return h(
        "div",
        { class: "block" },
        copyable(outcome.file, t("carry.file")),
        facts([[t("carry.size"), sizeWords(outcome.bytes)]]),
        h("div", null, h("span", { class: "sub", text: t("carry.manifest") }), copyable(outcome.manifest, t("carry.manifest"))),
        outcome.state ? h("div", null, h("span", { class: "sub", text: t("carry.state.sha") }), copyable(outcome.state, t("carry.state.sha"))) : null,
        withheldBlock(outcome.withheld),
      );
    }
    if (outcome.is === "image") {
      return h("div", { class: "block" }, h("p", { text: t(outcome.again ? "carry.image.again" : "carry.image.in", { image: outcome.image }) }), outcome.disk ? h("p", { class: "sub", text: t("carry.image.disk") }) : null, outcome.disk ? copyable(outcome.dir, t("carry.file")) : null);
    }
    return h("p", { text: t(outcome.again ? "carry.state.again" : "carry.state.in", { id: outcome.state.id, from: `${outcome.state.workspace}:${outcome.state.checkpoint}` }) });
  }

  const signedFacts = (signed) =>
    facts([
      [t("sign.identity"), signed.identity],
      [t("sign.key"), signed.key ? h("code", { text: signed.key }) : null],
      [t("sign.file"), signed.signature ? h("code", { text: signed.signature }) : null],
      [t("sign.signers"), signed.signers ? h("code", { text: signed.signers }) : null],
    ]);

  // What a replay came to: the same or not, where it first parts from the
  // original, how sure it is that it ran on the same state, who signed the
  // bundle and by whose list, and in what the two Macs differ.
  function replayBlock(view, now) {
    const first = view.first;
    const look = { reproduced: ["ok", "ok"], differs: ["warn", "warn"], incomplete: ["stop", "muted"] }[view.outcome];
    return h(
      "div",
      { class: "block" },
      h("div", { class: "tick" }, icon(look[0], look[1]), h("strong", { text: t(`replay.${view.outcome}`) }), view.at ? h("span", { class: "sub", text: I.relative(view.at, now) }) : null),
      h("p", { class: "sub", text: t(`replay.${view.outcome}.about`) }),
      first
        ? section(
            t("replay.first"),
            h("p", { text: [first.run ? t("evidence.run", { n: first.run }) : null, first.step ? t("replay.step", { n: first.step, kind: first.kind || "" }) : t("replay.whole"), t(I.has(`replay.field.${first.field}`) ? `replay.field.${first.field}` : "replay.field.other", { field: first.field })].filter(Boolean).join(" · ") }),
            h("div", { class: "sides" }, h("div", { class: "side-box" }, h("div", { class: "sub", text: t("replay.original") }), h("code", { text: first.original })), h("div", { class: "side-box" }, h("div", { class: "sub", text: t("replay.now") }), h("code", { text: first.replayed }))),
            first.why ? h("p", { class: "sub", text: t(`replay.vary.${first.why}`) }) : null,
          )
        : null,
      facts([
        [t("replay.verdicts"), h("div", { class: "marks" }, view.originalVerdict ? mark(view.originalVerdict, { plain: true }) : null, "→", view.verdict ? mark(view.verdict, { plain: true }) : null)],
        [t("replay.evidence"), view.evidence ? evidenceLink(view.evidence) : null],
        [t("replay.of"), view.original],
        [t("replay.state"), view.state ? h("code", { text: view.state }) : null],
        [t("replay.tied"), t(`replay.tied.${view.tied}`)],
        [t("replay.signature"), t(`replay.list.${view.list}`, { signer: view.signer || "—" })],
      ]),
      section(t("replay.environment"), view.environment.length === 0 ? h("p", { class: "sub", text: t("replay.environment.same") }) : h("ul", { class: "reach" }, ...view.environment.map((text) => h("li", { text })))),
    );
  }

  // The states other Macs' checkpoints were imported as, and the replays.
  async function loadStates(force) {
    if (!invoke || (ui.states && !force)) return;
    if (!ui.states) ui.states = { state: "loading", states: [], replays: [] };
    const answer = await send("state_list", {});
    ui.states = answer.ok ? { state: "ready", states: list(answer.data.states), replays: list(answer.data.replays) } : { ...ui.states, state: "error", error: answer.error };
    render(true);
  }

  function askExport(manifest) {
    const id = manifest.id;
    const last = ui.exports.get(id);
    const first = proposed(`sysemble-${id}`);
    askPaths({
      key: `export:${id}`,
      act: "export",
      names: { id },
      start: { out: last && last.dir === first ? `${first}-2` : first, format: "bundle", lang: I.lang() },
      fields: [
        { key: "out", label: t("out.folder"), hint: t("out.folder.hint"), placeholder: `/Users/…/sysemble-${id}` },
        { key: "format", label: t("out.format"), hint: t("out.format.hint"), options: logic.EXPORT_FORMATS.map((value) => [value, t(`out.format.${value}`)]) },
        { key: "lang", label: t("out.lang"), options: logic.REPORT_LANGS.map((value) => [value, { zh: "中文", en: "English", es: "Español" }[value]]), shown: (form) => form.format === "bundle" },
      ],
      draft: (form) => logic.exportDraft(id, form, userHome()),
      effects: ["export_copies", "export_masked"],
      undo: "export",
      run: async (args) => {
        ui.pending = { env: null, action: "export" };
        render(true);
        const answer = await send("evidence_export", args);
        ui.pending = null;
        if (answer.ok) {
          ui.forms.delete(`export:${id}`);
          keepExport(id, { dir: answer.data.dir, format: answer.data.format, manifest: answer.data.manifest_sha256 || null, signed: null });
          showToast("ok", t("out.done", { id }), answer.data.dir);
        } else showRefusal(t("out.failed", { id }), answer.error);
        render(true);
      },
    });
  }

  function askSign(id, entry) {
    askPaths({
      key: "sign",
      act: "sign",
      names: { id, dir: entry.dir },
      start: { key: userHome() ? `${userHome()}/.ssh/id_ed25519.pub` : "", identity: "" },
      fields: [
        { key: "key", label: t("sign.pub"), hint: t("sign.pub.hint"), placeholder: "/Users/…/.ssh/id_ed25519.pub" },
        { key: "identity", label: t("sign.identity"), hint: t("sign.identity.hint") },
      ],
      draft: (form) => logic.signDraft(entry.dir, form, userHome()),
      effects: ["sign_manifest", "sign_key", "sign_owner"],
      undo: "sign",
      run: (args) => runSign(id, entry, args),
    });
  }

  // The device owner is asked by the host; then a job signs, and what it
  // left is the signature.
  async function runSign(id, entry, args) {
    ui.signing = { id };
    render(true);
    let answer;
    try {
      answer = await invoke("evidence_sign", args);
    } catch (error) {
      answer = { outcome: "refused", error: { message: String((error && error.message) || error) } };
    }
    if (answer.outcome === "not_sent") showToast("warn", t(`decide.owner.${answer.owner}`));
    else if (answer.outcome !== "done" || !answer.answer || !answer.answer.job) showRefusal(t("sign.failed", { id }), answer.error);
    else {
      const status = await followJob(answer.answer.job);
      const outcome = logic.jobOutcome(status);
      if (outcome && outcome.is === "signed" && status.state === "succeeded") {
        // Another export of the same evidence may have been made meanwhile.
        const now = ui.exports.get(id);
        if (now && now.dir === entry.dir) keepExport(id, { ...now, signed: outcome });
        showToast("ok", t("sign.done", { id }), outcome.identity);
      } else showRefusal(t("sign.failed", { id }), status && status.error);
    }
    ui.signing = null;
    render(true);
  }

  function replayFields(states) {
    return [
      { key: "bundle", label: t("replay.bundle"), hint: t("replay.bundle.hint"), placeholder: "/Users/…/sysemble-e7" },
      { key: "stateId", label: t("replay.state"), hint: t("replay.state.hint"), options: states.map((one) => [one.id, `${one.workspace}:${one.checkpoint} (${one.id})`]) },
      { key: "signers", label: t("replay.signers"), hint: t("replay.signers.hint") },
      { key: "withheld", label: t("replay.withheld"), hint: t("replay.withheld.hint") },
    ];
  }

  function askReplay(key, start) {
    const states = list(ui.states && ui.states.states);
    // What was typed before may name a state that was removed since.
    const typed = ui.forms.get(`replay:${key}`);
    if (typed && !states.some((one) => one.id === typed.stateId)) delete typed.stateId;
    askPaths({
      key: `replay:${key}`,
      act: "replay",
      names: {},
      start: { bundle: "", signers: "", withheld: "", stateId: states.length > 0 ? states[0].id : "", ...start },
      fields: replayFields(states),
      draft: (form) => logic.replayDraft(form, userHome()),
      effects: ["replay_machine", "replay_compares"],
      undo: "replay",
      run: (args) => carry(key, "verify_replay", args, "replay", `replay:${key}`),
    });
  }

  function askCheckpointExport(node) {
    const key = `checkpoint:${node.id}`;
    const names = { name: node.workspace, id: node.checkpoint };
    askPaths({
      key,
      act: "checkpoint_export",
      names,
      start: { out: proposed(`${node.workspace}-${node.checkpoint}.tar`) },
      fields: [{ key: "out", label: t("carry.out"), hint: t("carry.out.hint"), placeholder: `/Users/…/${node.workspace}-${node.checkpoint}.tar` }],
      draft: (form) => {
        const { values, problems } = logic.pathDraft(form, { out: {} }, userHome());
        return { problems, args: { env: node.workspace, checkpoint: node.checkpoint, out: values.out } };
      },
      effects: ["checkpoint_disk", "checkpoint_withheld"],
      undo: "export",
      run: (args) => carry(key, "checkpoint_export", args, "checkpoint", key),
    });
  }

  function askImageExport(image) {
    askPaths({
      key: `image:${image || ""}`,
      act: "image_export",
      names: {},
      start: { image: image || "", name: "", out: image ? proposed(`${image.replace(":", "-")}.tar`) : "" },
      fields: [
        { key: "image", label: t("carry.image"), hint: t("carry.image.hint"), placeholder: "sysemble-vm:0.5.0" },
        { key: "name", label: t("carry.image.name"), hint: t("carry.image.name.hint"), placeholder: "debian:12.5.0", shown: (form) => /[/~]/.test(form.image) },
        { key: "out", label: t("carry.out"), hint: t("carry.out.hint"), placeholder: "/Users/…/image.tar" },
      ],
      draft: (form) => logic.imageDraft(form, userHome()),
      effects: ["image_copy"],
      undo: null,
      run: (args) => carry("image", "image_export", args, "image", `image:${image || ""}`),
    });
  }

  // `what`: "image" or "state".
  function askImport(what) {
    askPaths({
      key: `import:${what}`,
      act: `import_${what}`,
      names: {},
      start: { file: "" },
      fields: [{ key: "file", label: t("carry.file"), hint: t(`carry.file.hint.${what}`), placeholder: "/Users/…/file.tar" }],
      draft: (form) => {
        const { values, problems } = logic.pathDraft(form, { file: {} }, userHome());
        return { problems, args: { file: values.file } };
      },
      effects: [`import_${what}`],
      undo: null,
      run: (args) => carry(what, what === "image" ? "image_import" : "replay_state_import", args, what, `import:${what}`),
    });
  }

  // The way out for one piece of evidence: a bundle for somebody else, the
  // person's signature on it, and the same verdict run again.
  function outPart(state) {
    const manifest = state.got.manifest;
    const id = manifest.id;
    const done = ui.exports.get(id);
    const signing = ui.signing && ui.signing.id === id;
    const states = list(ui.states && ui.states.states);
    const origin = manifest.origin || {};
    const own = states.find((one) => one.workspace === origin.workspace && one.checkpoint === origin.checkpoint);
    const key = `replay:${id}`;
    return section(
      t("out.title"),
      h("p", { class: "sub", text: t("out.about") }),
      h(
        "div",
        { class: "actions" },
        button(t(ui.pending && ui.pending.action === "export" ? "action.working" : "out.export"), () => askExport(manifest), { disabled: Boolean(ui.pending || signing) }),
        done && done.manifest && !done.signed ? button(t(signing ? "action.working" : "out.sign"), () => askSign(id, done), { symbol: "lock", disabled: Boolean(ui.signing) }) : null,
        states.length > 0 ? button(t("out.replay"), () => askReplay(key, { bundle: done && done.manifest ? done.dir : "", stateId: (own || states[0]).id }), { disabled: carrying(key) }) : null,
      ),
      done ? copyable(done.dir, t("out.folder")) : null,
      done ? facts([[t("out.format"), t(`out.format.${done.format}`)], [t("out.manifest"), done.manifest ? h("code", { text: done.manifest }) : null]]) : null,
      signing ? h("p", { class: "sub", role: "status", text: t("sign.waiting") }) : null,
      done && done.signed ? h("div", { class: "block" }, h("div", { class: "tick" }, icon("ok", "ok"), h("strong", { text: t("sign.signed") })), signedFacts(done.signed)) : null,
      ui.states && ui.states.state === "ready" && states.length === 0 ? h("p", { class: "sub small", text: t("out.replay.none") }) : null,
      carriedLine(key),
    );
  }

  // Evidence that a replay made says what the replay came to: from its job,
  // or, when that is gone, from the record of the replays.
  function replayPart(state, now) {
    const manifest = state.got.manifest;
    if (!String(manifest.workspace).startsWith("replay:")) return null;
    const outcome = state.job && state.job.status ? logic.jobOutcome(state.job.status) : null;
    const kept = list(ui.states && ui.states.replays).find((one) => one.evidence === manifest.id);
    const view = outcome && outcome.is === "replay" ? outcome : kept ? logic.replayView(kept) : null;
    return view ? section(t("replay.title"), replayBlock(view, now)) : null;
  }

  function evidenceDetail(id, now) {
    const state = ui.evidence.get(id);
    if (!state || (!state.got && !state.error)) return [detailTop(id, t("evidence.loading"))];
    if (!state.got) return [detailTop(id), problem(state.error)];
    const manifest = state.got.manifest;
    const origin = manifest.origin && manifest.origin.checkpoint ? `${manifest.origin.workspace}:${manifest.origin.checkpoint}` : null;
    const file = manifest.inputs && manifest.inputs.check_file;
    const part = manifest.baseline
      ? t("evidence.baseline", { name: manifest.baseline.name, check: manifest.baseline.check })
      : manifest.matrix
        ? t("evidence.matrix", { cell: manifest.matrix.cell, cells: manifest.matrix.cells })
        : manifest.bisect
          ? t("evidence.bisect", { commit: String(manifest.bisect.commit).slice(0, 12) })
          : null;
    const runs = list(manifest.runs);
    const steps = section(
      t("evidence.steps"),
      ...runs.flatMap((run) => [
        runs.length > 1 ? h("p", { class: "sub", text: t("evidence.run", { n: run.run }) }) : null,
        h(
          "ul",
          { class: "steps-list" },
          ...list(run.steps).map(stepItem),
        ),
      ]),
    );
    const verify = state.verify;
    const narrowing = logic.evidenceNarrowing(manifest);
    const originNode = origin ? findNode(origin) : null;
    const judged = logic.judgedState(manifest);
    return [
      detailTop(file || t("evidence.unnamed", { id: manifest.id }), [manifest.id, manifest.workspace, I.relative(manifest.created_at, now)].filter(Boolean).join(" · "), mark(manifest.verdict)),
      part || manifest.reason ? h("p", { class: "sub", text: [part, manifest.reason ? t(`reason.${manifest.reason}`, { reason: manifest.reason }) : null].filter(Boolean).join(" · ") }) : null,
      pairRole(state.got) ? h("p", { class: "sub", text: t(`pair.role.${state.got.pair.role}.about`) }) : null,
      judged ? section(t("evidence.judged"), judged.checkpoint ? h("p", { text: t("evidence.judged.at", { id: judged.checkpoint }) }) : null, h("div", null, h("span", { class: "sub", text: t("evidence.judged.sha") }), shortened(judged.sha256, judged.short, t("evidence.judged.sha")))) : null,
      replayPart(state, now),
      steps,
      section(
        t("evidence.checksum"),
        copyable(state.got.digest, t("evidence.checksum")),
        h(
          "div",
          { class: "marks", role: "status" },
          button(t("evidence.verify"), () => verifyEvidence(manifest.id), { small: true, disabled: Boolean(verify && verify.state === "checking") }),
          verify && verify.state !== "checking" ? h("span", { class: verify.state === "ok" ? "" : "problem", text: t(`evidence.verify.${verify.state}`) }) : h("span", { class: "sub", text: t("evidence.verify.hint") }),
        ),
      ),
      // The window cannot open a picture in a new one, so it is enlarged in
      // place: a modal dialog that Esc, the button or a click outside closes.
      state.frame
        ? section(
            t("evidence.frame"),
            h("button", { class: "frame-button", type: "button", title: t("evidence.frame.open"), "aria-label": t("evidence.frame.open"), onclick: () => zoomFrame(state.frame.data) }, h("img", { class: "evidence-frame", src: state.frame.data, alt: t("evidence.frame") })),
          )
        : null,
      pairPart(state),
      softwarePart(state),
      checkPart(manifest.workspace, file, manifest.inputs && manifest.inputs.check_sha256),
      jobTables(manifest, state.job),
      baselineTables(manifest, state.baseline, now),
      state.serial ? details(`evidence-serial:${id}`, t(state.serial.truncated ? "evidence.serial.tail" : "evidence.serial"), h("pre", { class: "output", tabindex: "0", text: state.serial.data })) : null,
      details(
        `evidence-inputs:${id}`,
        t("evidence.inputs"),
        ...list(manifest.inputs && manifest.inputs.files).map((input) => section(`${input.path} · ${input.role}`, copyable(input.sha256, input.path))),
        manifest.inputs && manifest.inputs.check_sha256 ? section(t("evidence.input.check"), copyable(manifest.inputs.check_sha256, t("evidence.input.check"))) : null,
      ),
      list(state.got.files).length > 0
        ? details(`evidence-files:${id}`, t("evidence.files"), ...list(state.got.files).map((item) => section(item.path, copyable(item.sha256, item.path))))
        : null,
      outPart(state),
      section(
        t("evidence.more"),
        h(
          "div",
          { class: "actions" },
          origin && originNode && ui.view === "stations" ? button(t("evidence.origin", { id: origin }), () => showDetail({ kind: "node", id: origin }), { small: true }) : null,
          machineLink(manifest.workspace),
          ...NARROWING.filter((key) => narrowing[key]).map((key) => button(t(`evidence.same.${key}`), () => openRecords({ kind: "verdict", [key]: narrowing[key] }), { small: true })),
        ),
      ),
    ];
  }

  /* ---------------------------------------------------------------- Records */

  function recordsState(filter) {
    return { filter: logic.recordFilter(logic.RECORD_FILTER, filter || {}), evidence: [], history: [], reach: { evidence: null, history: [] }, read: false, loading: false, error: null, open: null, trail: [], seq: -1 };
  }

  // Read one page of each source: the newest, or what lies before what was
  // read. A page read again because something new was recorded is put
  // together with the older ones, unless there would be a hole in between.
  async function readRecords(how) {
    const state = ui.records;
    if (!invoke || !state || state.loading) return;
    state.loading = true;
    state.seq = lastSeq();
    if (how === "older") render(true);
    const asked = logic.recordQueries(state.filter, how === "older" ? state.reach : null);
    const [evidence, ...history] = await Promise.all([
      asked.evidence ? read("evidence.list", asked.evidence) : null,
      ...asked.history.map((query) => read("history.query", query.params)),
    ]);
    if (ui.records !== state) return;
    state.loading = false;
    state.read = true;
    state.error = [evidence, ...history].filter((answer) => answer && !answer.ok).map((answer) => answer.error)[0] || null;
    if (how === "first") Object.assign(state, { evidence: [], history: [], reach: { evidence: null, history: [] } });
    // Put one page to what is there. `again`: when the newest page does not
    // reach back to what was read before, that is dropped, not left with a
    // hole; otherwise the reach stays that of the oldest page.
    const put = (before, got, field, key, more) => {
      const reach = logic.pageReach(got, field, more);
      const hole = how === "again" && reach !== null && !before.some((row) => String(row[field]) >= reach);
      return { rows: hole ? got : logic.mergeRows(before, got, key), reach: how === "again" && !hole ? undefined : reach };
    };
    if (evidence && evidence.ok) {
      const got = list(evidence.data.evidence);
      const made = put(state.evidence, got, "created_at", "id", got.length >= asked.evidence.limit);
      state.evidence = made.rows;
      if (made.reach !== undefined) state.reach.evidence = made.reach;
    }
    history.forEach((answer, index) => {
      if (!answer.ok) return;
      const made = put(state.history, list(answer.data.records), "ts", "seq", Boolean(answer.data.truncated));
      state.history = made.rows;
      if (made.reach !== undefined) state.reach.history[asked.history[index].slot] = made.reach;
    });
    render(true);
  }

  function changeRecords(change) {
    const state = ui.records;
    const text = Object.keys(change).length === 1 && "text" in change;
    state.filter = logic.recordFilter(state.filter, change);
    if (text) {
      // What is loaded is searched as one types; nothing new is asked for.
      render(true);
      return;
    }
    ui.records = { ...recordsState(state.filter), evidence: state.evidence, history: state.history, open: null };
    render(true);
    readRecords("first");
  }

  // Records, narrowed: to one machine, or to the evidence of one check.
  function openRecords(filter, open) {
    ui.records = recordsState(filter || {});
    if (open) ui.records.open = open;
    ui.view = "records";
    ui.chain = null;
    render(true);
    readRecords("first");
    if (open) loadDetail(open);
  }

  // The record chain's check (design 0020 §7), read once per visit.
  async function readChain() {
    if (!invoke || ui.chain) return;
    ui.chain = { state: "loading" };
    const answer = await read("history.verify", {});
    ui.chain = answer.ok ? { state: "ready", result: answer.data } : { state: "error", error: answer.error };
    render(true);
  }

  function chainWords() {
    readChain();
    const chain = ui.chain;
    if (!chain || chain.state === "loading") return { text: t("chain.loading") };
    if (chain.state === "error") return { text: t("chain.unreadable"), bad: true };
    const result = chain.result;
    if (result.ok) return { text: t("chain.ok", { n: result.lines }) };
    const broken = result.first_break || {};
    return { text: `${t("chain.broken.title", { line: broken.line || "?" })} ${t("chain.broken.sub")}`, bad: true };
  }

  // The words of a row, which are also what the search looks through.
  function recordWords(row, endings) {
    if (row.type === "evidence") {
      const item = row.evidence;
      return [t(`mark.${item.verdict}`), item.check_file, item.id, item.workspace, item.job, item.reason, item.problem, pairRole(item)].filter(Boolean).join(" ");
    }
    return [logSentence(row.record, endings), outcomeLabel(row.record), row.record.summary, row.record.method, placeWords(row.machine)].filter(Boolean).join(" ");
  }

  function recordRow(row, endings, now) {
    const open = ui.records.open;
    const detail = row.type === "evidence" ? { kind: "evidence", id: row.evidence.id } : { kind: "event", id: row.record.seq };
    const here = open && open.kind === detail.kind && open.id === detail.id;
    let symbol;
    let text;
    let state = null;
    if (row.type === "evidence") {
      const item = row.evidence;
      symbol = icon("records", "muted");
      const more = [pairRole(item), item.check_file ? item.id : null, item.reason ? t(`reason.${item.reason}`) : null].filter(Boolean);
      text = [mark(item.verdict), checkName(item), more.length > 0 ? h("span", { class: "sub", text: more.join(" · ") }) : null];
      if (item.problem) state = h("span", { class: "problem small", text: item.problem });
    } else {
      const record = row.record;
      symbol = icon({ control: "window", decision: "gate", command: "terminal", machine: "machine" }[row.kind], "muted");
      if (record.method === "env.takeover") symbol = markIcon("user");
      if (record.method === "env.handback") symbol = markIcon("agent");
      const what = record.method === "env.exec" || record.method === "env.run" ? String(record.summary || "").replace(/^[a-z]+: /, "") : "";
      text = [h("span", { text: logSentence(record, endings) }), what && what !== String(record.summary || "") ? h("code", { class: "sub", text: what }) : null];
      if (record.result !== "ok") state = h("span", { class: `small ${outcomeClass(record, "problem") === "refused" ? "muted" : "problem"}`, text: outcomeLabel(record) });
    }
    return h(
      "button",
      { class: "row record", type: "button", "data-key": row.key, "aria-current": here ? "true" : null, onclick: () => pickRecord(detail) },
      symbol,
      h("span", { class: "where", text: String(row.machine || "—").startsWith("replay:") ? t("replay.place") : placeWords(row.machine) || "—", title: placeWords(row.machine) }),
      h("span", { class: "text" }, ...text),
      state || h("span"),
      h("span", { class: "when", text: I.relative(row.at, now) }),
    );
  }

  function pickRecord(detail) {
    ui.records.open = null;
    ui.records.trail = [];
    showDetail(detail);
  }

  function renderRecords(snap, now) {
    const root = $("view-records");
    if (!ui.records) {
      ui.records = recordsState();
      readRecords("first");
    } else if (ui.records.read && ui.records.seq !== lastSeq()) readRecords("again");
    const state = ui.records;
    const filter = state.filter;
    const endings = logic.heldEndings(snap ? snap.decided : []);
    const rows = logic.recordRows({ evidence: state.evidence, history: state.history, reach: state.reach, filter, endings, words: (row) => recordWords(row, endings) });
    const chain = chainWords();
    const older = Boolean(state.reach.evidence || state.reach.history.some(Boolean));

    const machines = [...new Set([...list(snap && snap.stations).map((view) => view.list.name), ...rows.map((row) => row.machine), ...(filter.machine === "all" ? [] : [filter.machine])])].filter(Boolean).sort();
    const all = [["all", t("filter.all")]];
    const filters = h(
      "div",
      { class: "filters", role: "search" },
      choice(t("filter.machine"), filter.machine, [...all, ...machines.map((name) => [name, placeWords(name)])], (value) => changeRecords({ machine: value }), "filter-machine"),
      choice(t("filter.kind"), filter.kind, logic.RECORD_KINDS.map((kind) => [kind, t(`filter.kind.${kind}`)]), (value) => changeRecords({ kind: value }), "filter-kind"),
      choice(t("filter.result"), filter.result, logic.resultChoices(filter.kind).map((value) => [value, t(value === "all" ? "filter.all" : value === "done" || value === "undone" ? `filter.result.${value}` : `mark.${value}`)]), (value) => changeRecords({ result: value }), "filter-result"),
      choice(t("filter.since"), filter.since, ["all", "hour", "day", "week"].map((value) => [value, t(`filter.since.${value}`)]), (value) => changeRecords({ since: value }), "filter-since"),
      h("input", {
        type: "search",
        "data-field": "filter-text",
        value: filter.text,
        placeholder: t("filter.text"),
        "aria-label": t("filter.text"),
        autocomplete: "off",
        spellcheck: "false",
        oninput: (event) => changeRecords({ text: event.target.value }),
      }),
    );
    const narrowed = NARROWING.filter((key) => filter[key]);
    const chips =
      narrowed.length > 0
        ? h(
            "div",
            { class: "narrowed" },
            ...narrowed.map((key) =>
              button(t(`evidence.narrow.${key}`, { value: key === "job" ? filter[key] : `${filter[key].slice(0, 12)}…` }), () => changeRecords({ [key]: null }), { small: true, symbol: "close", title: t("evidence.narrow.clear") }),
            ),
          )
        : null;
    const foot = h(
      "div",
      { class: "records-foot" },
      older ? button(t(state.loading ? "action.working" : "records.older"), () => readRecords("older"), { disabled: state.loading }) : null,
      state.read ? h("span", { text: t(older ? "records.partial" : "records.whole", { n: rows.length, when: rows.length > 0 ? exact(rows[rows.length - 1].at) : "—" }) }) : null,
    );
    const body = !state.read && rows.length === 0 ? h("p", { class: "records-foot", text: t("evidence.loading") }) : rows.length === 0 ? h("p", { class: "records-foot", text: t(older ? "records.none.loaded" : "records.none") }) : h("div", { class: "list" }, ...rows.map((row) => recordRow(row, endings, now)));
    root.replaceChildren(
      ...[
        h("header", { class: "toolbar" }, h("h1", { text: t("nav.records") }), h("span", { class: `context${chain.bad ? " problem" : ""}`, role: "status", text: chain.text, title: chain.text })),
        filters,
        chips,
        state.error ? h("div", { class: "banner error", role: "status", text: (state.error && state.error.message) || t("read.failed") }) : null,
        h(
          "div",
          { class: `records${state.open ? " open" : ""}` },
          scroll(`records:${JSON.stringify({ ...filter, text: "" })}`, "records-list", body, foot),
          state.open ? h("aside", { class: "rail detail-pane", "aria-label": t("rail.detail"), "data-scroll": `records-detail:${state.open.kind}:${state.open.id}` }, ...detailPanel(state.open, now)) : null,
        ),
      ].filter(Boolean),
    );
  }

  /* ------------- machines installed from a disc, local images (0031) */

  const installsOf = () => list(ui.installs && ui.installs.list);
  const unreadableOf = () => list(ui.installs && ui.installs.unreadable);
  const beginningOf = () => logic.installsBeginning(ui.installs && ui.installs.beginning, ui.installActs, installsOf());
  const diskWords = (bytes) => memoryWords(Math.round((bytes || 0) / 1024 ** 2));

  // Read the installations, on every turn: they are in the sidebar, take
  // memory, and can end by themselves. The images are read while they are on
  // the page and after something was done.
  let installsReading = false;
  async function readInstalls(again) {
    if (!invoke || (installsReading && !again)) return;
    const turn = ui.installTurn;
    installsReading = true;
    const [installs, images] = await Promise.all([send("install_list", {}), again || ui.view === "installs" ? send("image_list", {}) : null]);
    installsReading = false;
    if (ui.installTurn !== turn) return;
    const before = logic.installsKey(ui.installs);
    const known = ui.installs || { list: [], beginning: [], unreadable: [], images: null, imagesError: null };
    ui.installs = {
      list: installs.ok ? list(installs.data.installs) : known.list,
      beginning: installs.ok ? list(installs.data.beginning) : known.beginning,
      unreadable: installs.ok ? list(installs.data.unreadable) : known.unreadable,
      error: installs.ok ? null : installs.error || {},
      images: images && images.ok ? list(images.data.images) : known.images,
      imagesError: images ? (images.ok ? null : images.error || {}) : known.imagesError,
      // An app without these commands shows nothing of them.
      missing: !installs.ok && logic.commandMissing(installs.error),
    };
    if (logic.installsKey(ui.installs) !== before) render(true);
  }

  // One thing at a time to an installation (`key` is its name) or a local
  // image ("image:" and its name). `waiting()`: whether a sheet is still
  // there to say what went wrong. The answer is given when the page has read
  // what is there now.
  async function runInstall(key, act, command, args, waiting) {
    if (!invoke || ui.installActs.has(key)) return { ok: false, error: { message: t("installs.busy") } };
    const { name } = logic.markedPlace(key) || { name: key };
    ui.installActs.set(key, act);
    ui.installTurn += 1;
    render(true);
    const answer = await send(command, args);
    ui.installTurn += 1;
    await readInstalls(true);
    ui.installActs.delete(key);
    render(true);
    if (answer.ok) showToast("ok", t(`installs.done.${act}`, { name }));
    else if (!waiting || !waiting()) showRefusal(t(`installs.failed.${act}`, { name }), answer.error);
    return answer;
  }

  // A sheet that asks for something about a disk or a machine and stays until
  // that went through. `draft` turns what was typed into arguments and
  // problems, `act(args, waiting)` gives the answer; `done` is run when the
  // sheet has gone.
  function askInSheet({ title, lead, fields, form, draft, words, effects, label, act, done }) {
    const labels = Object.fromEntries(fields.map((field) => [field.key, field.label]));
    const spelled = (item) => t(I.has(`installs.problem.${item.code}`) ? `installs.problem.${item.code}` : `path.problem.${item.code}`, { ...words, ...item, field: labels[item.field] });
    sheet({
      title,
      wide: fields.length > 1,
      body: h("div", null, lead ? h("p", { class: "lead", text: lead }) : null, formFields(form, fields)),
      effects,
      label,
      check: () => draft().problems.map(spelled),
      attempt: async (waiting) => {
        const answer = await act(draft().args, waiting);
        return answer.ok ? [] : [(answer.error && logic.fieldNamed(answer.error.message, labels)) || t("read.failed"), answer.error && answer.error.next].filter(Boolean);
      },
      run: done,
    });
  }

  // A file dropped on the window: its path goes to the open sheet's field
  // for one, if there is such a field.
  function takeDropped(path) {
    const open = [...document.querySelectorAll("dialog[open]")].pop();
    const field = open && open.querySelector("input[data-path]");
    if (!field || !path) return;
    field.value = path;
    field.dispatchEvent(new Event("input"));
    field.focus();
  }

  // What was typed is kept until the installation has begun.
  function askInstall() {
    const limits = logic.INSTALL;
    const form = ui.forms.get("install") || { name: "", iso: "", disk: String(limits.disk), cpus: String(limits.cpus), memory: String(limits.memory) };
    ui.forms.set("install", form);
    askInSheet({
      title: t("installs.ask.title"),
      lead: t("installs.disc.needs"),
      fields: [
        { key: "name", label: t("installs.field.name"), hint: t("installs.field.name.hint"), placeholder: "debian" },
        { key: "iso", label: t("installs.field.iso"), hint: t("installs.field.iso.hint"), placeholder: "/Users/…/debian.iso", path: true },
        { key: "disk", label: t("installs.field.disk"), hint: t("installs.field.disk.hint", { most: limits.diskMax }) },
        { key: "cpus", label: t("installs.field.cpus"), options: Array.from({ length: limits.cpusMax }, (_, at) => [String(at + 1), String(at + 1)]) },
        { key: "memory", label: t("installs.field.memory"), hint: t("installs.field.memory.hint", { least: limits.memoryMin }) },
      ],
      form,
      draft: () => logic.installDraft(form, userHome()),
      effects: [t("installs.effect.read"), t("installs.effect.room")],
      label: t("installs.ask.go"),
      act: async (args, waiting) => {
        // Reading the disc takes a while; the page behind the sheet says so.
        if (ui.view !== "installs") go("installs");
        const answer = await runInstall(args.name, "start", "install_start", args, waiting);
        if (answer.ok) ui.forms.delete("install");
        return answer;
      },
    });
  }

  function askBlank(name) {
    const form = { size: "8" };
    askInSheet({
      title: t("installs.blank.title", { name }),
      fields: [{ key: "size", label: t("installs.field.size"), hint: t("installs.field.size.hint", { most: logic.INSTALL.diskMax }) }],
      form,
      draft: () => logic.blankDraft(form),
      effects: [t("installs.effect.room"), t("installs.blank.effect")],
      label: t("installs.blank.go"),
      act: (args, waiting) => runInstall(name, "attach", "install_attach", { name, ...args }, waiting),
    });
  }

  function askStick(name) {
    const form = { image: "", mode: "ro" };
    askInSheet({
      title: t("installs.stick.title", { name }),
      fields: [
        { key: "image", label: t("installs.field.image"), hint: t("installs.field.image.hint"), placeholder: "/Users/…/stick.img", path: true },
        { key: "mode", label: t("installs.field.mode"), options: ["ro", "rw"].map((mode) => [mode, t(`installs.field.mode.${mode}`)]) },
      ],
      form,
      draft: () => logic.stickDraft(form, userHome()),
      effects: [t("installs.stick.effect"), t("installs.stick.stays")],
      label: t("installs.stick.go"),
      act: (args, waiting) => runInstall(name, "attach", "install_attach", { name, ...args }, waiting),
    });
  }

  // The main disk of an installation, a local image or a workspace. `bytes`:
  // its size now, null where the page does not know it.
  function askGrow({ title, bytes, most, effects, act, done }) {
    const form = { disk: "" };
    const now = bytes === null ? null : diskWords(bytes);
    askInSheet({
      title,
      fields: [{ key: "disk", label: t("grow.field"), hint: now ? t("grow.hint.now", { now, most }) : t("grow.hint.env", { most }) }],
      form,
      draft: () => logic.growDraft(form, bytes, most),
      words: { now },
      effects: ["only_larger", ...effects].map((code) => t(`grow.effect.${code}`)),
      label: t("grow.go"),
      act,
      done,
    });
  }

  function askInstallGrow(install) {
    const { name } = install;
    askGrow({
      title: t("grow.title", { name }),
      bytes: install.disk_bytes,
      most: logic.INSTALL.diskMax,
      effects: ["inside"],
      act: (args, waiting) => runInstall(name, "grow", "install_grow", { name, ...args }, waiting),
    });
  }

  function askImageGrow(image) {
    const { name } = image;
    askGrow({
      title: t("grow.title.image", { name }),
      bytes: image.bytes,
      most: logic.INSTALL.diskMax,
      effects: ["inside", "sum", "copies"],
      act: (args, waiting) => runInstall(`image:${name}`, "image_grow", "image_grow", { name, ...args }, waiting),
    });
  }

  // A stopped workspace's disk. The runtime says with its answer what is left
  // to do inside; that stays on the screen until it is closed.
  function askEnvGrow(name, bytes) {
    let grown = null;
    const show = () => {
      const command = logic.notedCommand(grown.note);
      sheet({
        title: t("grow.done.title", { name }),
        body: h(
          "div",
          { class: "block grown" },
          h("p", { class: "lead", text: t("grow.done.sizes", { before: diskWords(grown.disk_bytes_before), after: diskWords(grown.disk_bytes) }) }),
          h("p", null, ...String(grown.note).split("`").map((part, at) => (at % 2 === 1 ? h("code", { text: part }) : part))),
          command ? copyable(command, t("grow.done.command")) : null,
        ),
      });
    };
    askGrow({
      title: t("grow.title", { name }),
      bytes,
      most: logic.INSTALL.envDiskMax,
      effects: ["command", "checkpoints"],
      act: async (args, waiting) => {
        if (ui.pending) return { ok: false, error: { message: t("hint.SYSEMBLE_BUSY") } };
        ui.pending = { env: name, action: "grow" };
        render(true);
        const answer = await send("env_grow", { env: name, ...args });
        ui.pending = null;
        await refresh();
        readMachine(name, true);
        render(true);
        if (answer.ok) grown = answer.data;
        if (!waiting() && answer.ok) show();
        else if (!waiting()) showRefusal(t("grow.failed", { name }), answer.error);
        return answer;
      },
      done: show,
    });
  }

  function askAboutInstall(install, act, command, args) {
    const { name } = install;
    ask(`install_${act}`, { running: install.state === "running", disc: install.disc.attached }, { name }, () => runInstall(name, act, command, { name, ...args }));
  }

  // Of one whose record cannot be read only the name is known.
  const askAbandon = (install) => askAboutInstall({ state: null, disc: {}, ...install }, "abandon", "install_abandon");

  // An empty disk goes with what is on it, so that is asked first; the file
  // of a stick stays, and the stick can be attached again.
  function removeDisk(install, disk) {
    const { name } = install;
    const run = () => runInstall(name, "detach", "install_detach", { name, disk: disk.id });
    if (disk.kind === "blank") ask("install_detach", {}, { name, size: diskWords(disk.bytes) }, run);
    else run();
  }

  // What an installation that is not there yet is at. Until the runtime has
  // said something of it, what this page has asked for.
  const beginningWords = (one) => t(one.said ? `installs.phase.${one.said.phase}` : "installs.doing.start");

  function progressLine(progress, label, words) {
    return h("div", { class: "install-progress-line" }, h("progress", { max: "100", value: String(progress.percent), "aria-label": label }), h("span", { class: "sub small", text: t(words, { done: diskWords(progress.done), total: diskWords(progress.total) }) }));
  }

  function beginningRow(one) {
    const { name, said } = one;
    const progress = logic.installProgress(said);
    return h(
      "article",
      { class: "cred install", id: `install-${name}`, "aria-label": t("place.install", { name }) },
      h("div", { class: "cred-head" }, h("span", { class: "dot" }), h("h3", { class: "name mono", text: name }), h("span", { class: "grow", role: "status", text: beginningWords(one) })),
      said ? h("p", { class: "sub", text: [t(said.cpus === 1 ? "installs.cpus.one" : "installs.cpus", { n: said.cpus }), t("installs.memory", { size: memoryWords(said.memory_mb) }), t("installs.disk.new", { size: diskWords(said.disk_bytes) })].join(" · ") }) : null,
      progress ? progressLine(progress, t("installs.reading.label", { name }), "installs.reading") : null,
      said ? facts([[t("installs.disc"), h("span", null, h("code", { text: said.disc.file, title: said.disc.path }), ` · ${diskWords(said.disc.bytes)}`)]]) : null,
    );
  }

  // One of which nothing can be told: which file is to blame, and the one
  // thing that can be done.
  function unreadableRow(one) {
    const { name } = one;
    const act = ui.installActs.get(name) || null;
    const word = t("installs.act.abandon");
    return h(
      "article",
      { class: "cred install", id: `install-${name}`, "aria-label": t("place.install", { name }) },
      h("div", { class: "cred-head" }, h("span", { class: "dot bad" }), h("h3", { class: "name mono", text: name }), h("span", { class: "grow", role: "status", text: act ? t(`installs.doing.${act}`) : t("installs.unreadable") })),
      h("p", { class: "sub", text: t("installs.unreadable.sub") }),
      facts([
        [t("installs.unreadable.file"), copyable(one.file, t("installs.unreadable.file"))],
        [t("installs.unreadable.why"), one.why],
      ]),
      h("div", { class: "actions" }, button(word, () => askAbandon({ name }), { small: true, kind: "danger", disabled: Boolean(act), "aria-label": t("installs.aria", { act: word, name }) })),
    );
  }

  function installRow(install, now) {
    const { name } = install;
    const place = `install:${name}`;
    const act = ui.installActs.get(name) || null;
    const can = logic.installActions(install, act);
    const off = can.busy || ui.windowSending.has(place);
    const running = install.state === "running";
    // With several installations the same words stand on several buttons.
    const press = (word, run, options) => button(t(`installs.act.${word}`), run, { small: true, disabled: off, "aria-label": t("installs.aria", { act: t(`installs.act.${word}`), name }), ...options });
    const line = windowButtons({
      env: place, name: null, label: name, window: logic.saidWindow(install.window), mine: true, running, several: false, busy: off || Boolean(ui.pending),
      options: (what, named) => ({ small: true, kind: what === "open" || what === "raise" ? "primary" : undefined, "aria-label": named }),
    });
    const progress = logic.installProgress(install);
    const disc = install.disc;
    const attached = running ? (disc.attached ? "in" : "out") : disc.attached ? "was_in" : "was_out";
    const kinds = { blank: () => null, removable: (disk) => [h("code", { text: String(disk.path).split("/").pop(), title: disk.path }), t(disk.readonly ? "installs.disk.ro" : "installs.disk.rw")] };
    const diskRow = (words, ...buttons) => h("div", { class: "row" }, h("span", { class: "text" }, ...words.filter(Boolean).flatMap((word, at) => (at > 0 ? [" · ", word] : [word]))), ...buttons);
    return h(
      "article",
      { class: "cred install", id: `install-${name}`, "aria-label": t("place.install", { name }) },
      h(
        "div",
        { class: "cred-head" },
        h("span", { class: `dot${running ? " run" : ""}` }),
        h("h3", { class: "name mono", text: name }),
        h("span", { class: "grow", role: "status", text: act && install.state !== "finishing" ? t(`installs.doing.${act}`) : t(`installs.state.${install.state}`) }),
        line && line.note ? h("span", { class: "problem small", role: "status", text: line.note }) : null,
      ),
      h("p", {
        class: "sub",
        text: [
          t(install.cpus === 1 ? "installs.cpus.one" : "installs.cpus", { n: install.cpus }),
          t("installs.memory", { size: memoryWords(install.memory_mb) }),
          t(install.boots === 1 ? "installs.boots.one" : "installs.boots", { n: install.boots }),
          t("installs.begun", { when: I.relative(install.created_at, now) }),
        ].join(" · "),
      }),
      progress ? progressLine(progress, t("installs.progress.label", { name }), "installs.progress") : null,
      can.abandon
        ? h(
            "div",
            { class: "actions" },
            ...(line ? line.buttons : []),
            can.stop ? press("stop", () => runInstall(name, "stop", "install_stop", { name, force: false }), { title: t("installs.act.stop.title") }) : null,
            can.stop ? press("cut", () => askAboutInstall(install, "cut", "install_stop", { force: true })) : null,
            can.start ? press("with_disc", () => runInstall(name, "resume", "install_resume", { name, disc: true })) : null,
            can.start ? press("without_disc", () => runInstall(name, "resume", "install_resume", { name, disc: false })) : null,
            press("finish", () => askAboutInstall(install, "finish", "install_finish"), { disabled: off || can.finish !== "yes", title: can.finish === "blank" ? t("installs.act.finish.blank") : undefined }),
            press("abandon", () => askAbandon(install), { kind: "danger" }),
          )
        : null,
      can.finish === "blank" ? h("p", { class: "sub small", text: t("installs.act.finish.blank") }) : null,
      running && disc.attached ? h("p", { class: "sub small", text: t("installs.disk.which", { main: logic.decimalSize(install.disk_bytes), disc: logic.decimalSize(disc.bytes) }) }) : null,
      facts([[t("installs.disc"), h("span", null, h("code", { text: disc.file, title: disc.path }), ` · ${diskWords(disc.bytes)} · ${t(`installs.disc.${attached}`)}`)]]),
      h(
        "div",
        { class: "install-disks", role: "group", "aria-label": t("installs.disks") },
        diskRow([t("installs.disk.main"), diskWords(install.disk_bytes)], can.disks ? press("grow", () => askInstallGrow(install)) : null),
        ...install.disks.map((disk) => diskRow([t(`installs.disk.${disk.kind}`), diskWords(disk.bytes), ...(kinds[disk.kind](disk) || [])], can.disks ? press(`detach.${disk.kind}`, () => removeDisk(install, disk)) : null)),
      ),
      can.disks ? h("div", { class: "actions" }, press("blank", () => askBlank(name), { disabled: off || !can.attach }), press("stick", () => askStick(name), { disabled: off || !can.attach })) : null,
      can.disks && !can.attach ? h("p", { class: "sub small", text: t("installs.disks.full", { n: logic.INSTALL.disksMax }) }) : null,
      running ? h("p", { class: "sub small", text: t("installs.disks.running") }) : null,
    );
  }

  function localImageRow(image, now) {
    const { name } = image;
    const key = `image:${name}`;
    // It may be another window that has it grown.
    const progress = logic.installProgress(image);
    const act = ui.installActs.get(key) || (progress ? "image_grow" : null);
    const named = (word) => ({ small: true, disabled: Boolean(act), "aria-label": t("installs.aria", { act: t(`limages.act.${word}`), name }) });
    return h(
      "article",
      { class: "cred", "aria-label": t("place.image", { name }) },
      h(
        "div",
        { class: "cred-head" },
        h("h3", { class: "name mono", text: name }),
        h("span", { class: "sub grow", role: act ? "status" : null, text: act ? t(`installs.doing.${act}`) : [diskWords(image.bytes), t("limages.from", { file: image.iso.file }), I.relative(image.created_at, now)].join(" · ") }),
        button(t("limages.act.grow"), () => askImageGrow(image), named("grow")),
        button(t("limages.act.rm"), () => ask("image_rm", {}, { name }, () => runInstall(key, "image_rm", "image_rm", { name })), { ...named("rm"), kind: "danger" }),
      ),
      progress ? progressLine(progress, t("limages.progress.label", { name }), "limages.progress") : null,
      facts([
        [t("limages.reference"), copyable(image.reference, t("limages.reference"))],
        [t("limages.sum"), shortened(image.sha256, `${image.sha256.slice(0, 12)}…`, t("limages.sum"))],
      ]),
    );
  }

  function renderInstalls(now) {
    const known = ui.installs;
    const installs = installsOf();
    const running = installs.filter((install) => install.state === "running").length;
    const beginning = beginningOf();
    const unreadable = unreadableOf();
    const nothing = installs.length + beginning.length + unreadable.length === 0 && !(known && known.error);
    const loading = h("p", { class: "sub", text: t("evidence.loading") });
    const images = known && known.images;
    $("view-installs").replaceChildren(
      toolbar(t("installs.title"), running > 0 ? t("installs.context", { n: running }) : "", h("div", { class: "actions" }, button(t("installs.new"), askInstall, { kind: "primary", symbol: "disc", disabled: !invoke }))),
      scroll(
        "installs",
        null,
        settingPart("installs-under", t("installs.under"), t("installs.under.sub"), [
          known && known.error ? problem(known.error) : null,
          ...beginning.map(beginningRow),
          ...unreadable.map(unreadableRow),
          ...installs.map((install) => installRow(install, now)),
          known || !invoke ? null : loading,
          nothing && (known || !invoke) ? h("p", { text: t("installs.none") }) : null,
          nothing ? h("p", { class: "sub", text: t("installs.disc.needs") }) : null,
        ]),
        settingPart("installs-images", t("limages.title"), t("limages.sub"), [
          known && known.imagesError ? problem(known.imagesError) : null,
          images && images.length > 0 ? h("p", { text: t("limages.use") }) : null,
          ...list(images).map((image) => localImageRow(image, now)),
          images && images.length === 0 ? h("p", { class: "sub", text: t("limages.none") }) : null,
          !images && invoke && !(known && known.imagesError) ? loading : null,
        ]),
      ),
    );
  }

  function openInstall(name) {
    go("installs");
    const node = $(`install-${name}`);
    if (node) node.scrollIntoView({ block: "start" });
  }

  /* ---------------------------------------------------- Settings: health */

  function healthChecks(snap) {
    const runtime = snap.runtime || {};
    const setup = snap.setup || {};
    const provision = setup.provision || {};
    const checks = [
      { kind: "runtime", name: t("check.runtime"), ok: runtime.ready === true, value: t(runtime.ready ? "check.ok" : "summary.starting") },
    ];
    for (const component of list(runtime.components)) {
      checks.push({
        kind: component.kind,
        name: t(`check.${component.kind}`),
        ok: component.found === true,
        value: t(component.found ? "check.ok" : component.kind === "host" ? "check.host.bad" : "check.missing"),
        path: component.found ? "" : component.detail || component.path,
      });
    }
    if (setup.image) {
      const image = setup.image;
      const ready = image.status === "ready" || image.status === "installed";
      checks.push({
        kind: "image",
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
        kind: "cli",
        name: t("check.cli"),
        ok: link.status !== "error",
        value: LINK_OK.has(link.status) ? t("check.ok") : link.status === "user_owned" ? t("check.user_owned") : t("check.failed"),
        path: LINK_OK.has(link.status) ? "" : link.message || link.path,
      });
    }
    for (const skill of list(provision.skills)) {
      const fine = SKILL_OK.has(skill.status) || skill.status === "user_owned";
      checks.push({
        kind: "skill",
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
      // An error met while reading one workspace belongs to that workspace.
      const from = list(snap.stations).find((view) => view.status_error && view.status_error.code === error.code && view.status_error.message === error.message);
      checks.push({
        kind: "error",
        env: from ? from.list.name : null,
        name: from ? t("check.station", { name: from.list.name }) : t("check.runtime"),
        ok: false,
        value: error.message || error.code || "",
        path: [error.method, error.code].filter(Boolean).join(" · "),
      });
    }
    return checks;
  }

  function healthBody(snap) {
    const checks = healthChecks(snap);
    const bad = checks.filter((check) => !check.ok);
    const starting = !(snap.runtime && snap.runtime.ready);
    const state = bad.length === 0 ? "ok" : starting && bad.length === 1 ? "starting" : "bad";
    // What is wrong comes first, each with what to do; what is in order is
    // one line that unfolds.
    const row = (check) => {
      const advice = logic.healthAdvice(check);
      const station = check.kind === "error" && check.env && stationOf(check.env) ? check.env : null;
      return h(
        "div",
        { class: "check-row" },
        icon(check.ok ? "ok" : "err", check.ok ? "ok" : "err"),
        h("span", { text: check.name }),
        h("span", { class: check.ok ? "sub" : "problem", text: check.value }),
        advice && state !== "starting" ? h("p", { class: "advice", text: t(`advice.${advice}`) }) : null,
        check.path ? h("p", { class: "path", text: check.path }) : null,
        station
          ? h(
              "div",
              { class: "advice actions" },
              logic.machineActions(stationOf(station)).primary === "start" ? button(t("palette.start", { name: station }), () => runStationAction(station, "start"), { small: true, disabled: Boolean(ui.pending) }) : null,
              button(t("machine.open", { name: station }), () => openStation(station), { small: true }),
            )
          : null,
        ["image", "cli", "skill", "restart"].includes(advice) && state !== "starting" && invoke
          ? h("div", { class: "advice actions" }, button(t("palette.quit"), () => invoke("request_quit").then(refresh), { small: true }))
          : null,
      );
    };
    const good = checks.filter((check) => check.ok);
    return [
      h("div", { class: "tick" }, icon(state === "ok" ? "ok" : state === "bad" ? "err" : "run", state === "ok" ? "ok" : state === "bad" ? "err" : ""), h("strong", { text: t(`health.${state}.title`, { n: bad.length }) })),
      state === "ok" ? null : h("p", { class: "sub", text: t(`health.${state}.sub`) }),
      bad.length > 0 ? h("div", null, ...bad.map(row)) : null,
      good.length > 0 ? details("health:good", t("health.good", { n: good.length }), ...good.map(row)) : null,
    ];
  }

  /* ---------------------------------- M4: approval rules (design 0020 §8) */

  const TIMEOUTS = [3600, 21600, 86400, 259200, 604800];

  async function loadRules() {
    if (!invoke || ui.rules) return;
    ui.rules = { state: "loading" };
    try {
      const answer = await invoke("read_method", { method: "gate.get", params: {} });
      ui.rules = answer.ok
        ? // Rules that say nothing of forwards have that gate on.
          { state: "ready", now: answer.data, draft: { ...answer.data.gates, forward: answer.data.gates.forward !== false, timeout: answer.data.approval_timeout_s } }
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
        gates: { rm: draft.rm, network: draft.network, credential: draft.credential, forward: draft.forward },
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

  const tick = (text, checked, disabled, field, onchange) =>
    h("label", { class: "tick" }, h("input", { type: "checkbox", "data-field": field, checked: checked ? "checked" : null, disabled, onchange }), h("span", { text }));

  function rulesBody() {
    loadRules();
    const rules = ui.rules;
    if (!rules || rules.state === "loading") return [h("p", { class: "sub", text: t("evidence.loading") })];
    if (rules.state === "error") return [problem(rules.error || {})];
    const draft = rules.draft;
    const saving = rules.state === "saving";
    const toggle = (gate) =>
      tick(t(`rules.gate.${gate}`), draft[gate], saving, `rule-${gate}`, (event) => {
        draft[gate] = event.target.checked;
      });
    const timeout = h(
      "select",
      {
        "data-field": "rule-timeout",
        "aria-label": t("rules.timeout"),
        disabled: saving,
        onchange: (event) => {
          draft.timeout = Number(event.target.value);
        },
      },
      ...TIMEOUTS.map((seconds) => h("option", { value: String(seconds), selected: seconds === draft.timeout ? "selected" : null, text: I.duration(seconds * 1000) })),
    );
    return [
      rules.now && rules.now.source === "changed_outside" ? h("p", { class: "problem", role: "status", text: t("rules.changed_outside") }) : null,
      h("div", null, toggle("network"), toggle("forward"), toggle("credential"), toggle("rm")),
      h("p", { class: "sub", text: t("rules.always") }),
      h("p", { class: "sub", text: t("rules.always.outbound") }),
      h("div", { class: "actions" }, h("label", { class: "choice" }, h("span", { text: t("rules.timeout") }), timeout), button(saving ? t("action.working") : t("rules.save"), saveRules, { kind: "primary", disabled: saving })),
    ];
  }

  /* ------------------------------------ M4: credentials (design 0016 §2) */

  // `credential.list` is read on Settings and on a machine's page, at most
  // every few seconds: attaching is often the agent's doing, so it changes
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

  // On or off one workspace: `credential_attach` and `credential_detach`.
  async function carryCredential(env, name, on) {
    const creds = ui.creds;
    creds.busy = `${name}@${env}`;
    render(true);
    let answer;
    try {
      answer = await (on ? invoke("credential_attach", { env, name }) : invoke("credential_detach", { env, name }));
    } catch (error) {
      answer = { ok: false, error: { message: String(error) } };
    }
    creds.busy = null;
    if (answer.ok) showToast("ok", t(on ? "cred.attached.done" : "cred.detached", { name, env }));
    else showRefusal(t(on ? "cred.attach.failed" : "cred.detach.failed", { name, env }), answer.error);
    loadCredentials(true);
    render(true);
  }

  function credentialRow(entry, now) {
    const creds = ui.creds;
    const attached = list(entry.attached_to);
    const choices = logic.attachChoices(entry, list(snapshot && snapshot.stations), creds.list);
    const names = (env) => ({ name: entry.name, env, hosts: list(entry.hosts).join(t("list.sep")) });
    const attach =
      choices.length === 0
        ? null
        : menuButton(
            t("cred.attach"),
            () =>
              choices.map((item) => ({
                label: t("cred.attach.to", { env: item.env }),
                note: item.why ? t(`cred.attach.${item.why}`, { env: item.env, other: item.clash || "" }) : null,
                disabled: Boolean(item.why),
                run: () => ask("attach", {}, names(item.env), () => carryCredential(item.env, entry.name, true)),
              })),
            { small: true, disabled: Boolean(creds.busy) },
          );
    return h(
      "div",
      { class: "cred" },
      h(
        "div",
        { class: "cred-head" },
        h("code", { class: "name", text: entry.name }),
        h("span", { class: "sub grow", text: `${t(`cred.kind.${entry.kind}`)} · ${t("cred.hosts", names(""))} · ${t("cred.added", { when: I.relative(entry.added_at, now) })}` }),
        button(creds.busy === entry.name ? t("action.working") : t("cred.remove"), () => ask("credential_rm", { attached: attached.length }, names(""), () => removeCredential(entry.name)), { small: true, kind: "danger", disabled: creds.busy === entry.name, "aria-label": t("ask.credential_rm.go", names("")) }),
      ),
      h(
        "div",
        { class: "cred-on" },
        h("span", { class: "sub", text: t(attached.length === 0 ? "cred.attached.none" : "cred.attached") }),
        ...attached.map((env) =>
          h(
            "span",
            { class: "held-by" },
            h("span", { text: env }),
            button(t("cred.detach"), () => carryCredential(env, entry.name, false), { small: true, kind: "quiet", disabled: creds.busy === `${entry.name}@${env}`, "aria-label": t("cred.detach.aria", names(env)) }),
          ),
        ),
        attach,
      ),
    );
  }

  function credentialFormBlock() {
    const creds = ui.creds;
    const form = creds.form;
    const keep = (key) => (event) => {
      form[key] = event.target.value;
    };
    const text = (key, placeholder) =>
      h("input", { class: "mono", type: "text", id: `cred-${key}`, "data-field": `cred-${key}`, value: form[key], autocomplete: "off", spellcheck: "false", placeholder, disabled: form.saving, oninput: keep(key) });
    const kind = h(
      "select",
      {
        id: "cred-kind",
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
    // The value: never echoed, never kept anywhere but this form's state,
    // which is dropped when the form closes.
    const value =
      form.kind === "ssh"
        ? h("textarea", { class: "mono", rows: "5", id: "cred-value", "data-field": "cred-value", autocomplete: "off", spellcheck: "false", placeholder: "-----BEGIN OPENSSH PRIVATE KEY-----", disabled: form.saving, oninput: keep("value") })
        : h("input", { class: "mono", type: "password", id: "cred-value", "data-field": "cred-value", autocomplete: "off", spellcheck: "false", disabled: form.saving, oninput: keep("value") });
    value.value = form.value;
    const field = (key, label, control, hint) => [h("label", { for: `cred-${key}`, text: label }), h("div", { class: "field" }, control, hint ? h("span", { class: "sub small", text: hint }) : null)];
    return h(
      "div",
      { class: "cred-form", role: "group", "aria-label": t("cred.add") },
      ...field("name", t("cred.form.name"), text("name", "github"), t("cred.form.name.hint")),
      ...field("kind", t("cred.form.kind"), kind),
      ...field("hosts", t("cred.form.hosts"), text("hosts", "github.com, git.example.com:8443"), t("cred.form.hosts.hint")),
      ...field("value", t(`cred.form.value.${form.kind}`), value, t(`cred.form.value.${form.kind}.hint`)),
      form.problems.length > 0 ? h("ul", { class: "wide problem", role: "alert" }, ...form.problems.map((item) => h("li", { text: problemText(item) }))) : null,
      h(
        "div",
        { class: "wide actions" },
        button(form.saving ? t("action.working") : t("cred.form.save"), saveCredential, { kind: "primary", disabled: form.saving }),
        button(
          t("sheet.cancel"),
          () => {
            form.value = "";
            creds.form = null;
            render(true);
          },
          { disabled: form.saving },
        ),
        h("span", { class: "sub small grow", text: t("cred.form.save.hint") }),
      ),
    );
  }

  function credentialsBody(now) {
    loadCredentials(false);
    const creds = ui.creds;
    if (!creds || creds.state === "loading") return [h("p", { class: "sub", text: t("evidence.loading") })];
    if (creds.state === "error") return [problem(creds.error || {})];
    const entries = list(creds.list);
    // Nowhere to keep one that only the user can open (design 0037 §6.4).
    if (I.host() === "linux" && entries.length === 0) return [h("p", { class: "prose", text: t("cred.linux") })];
    return [
      creds.form
        ? credentialFormBlock()
        : h(
            "div",
            null,
            button(t("cred.add"), () => {
              creds.form = credentialForm();
              render(true);
              const first = document.querySelector('[data-field="cred-name"]');
              if (first) first.focus();
            }),
          ),
      entries.length === 0 ? h("p", { class: "sub", text: t("cred.none") }) : h("div", null, ...entries.map((entry) => credentialRow(entry, now))),
      details("cred:honest", t("cred.honest.title"), h("p", { class: "prose", text: t("cred.honest") })),
    ];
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
  function noticesBody() {
    loadNotices();
    const notices = ui.notices;
    if (!notices || notices.state === "loading") return [];
    if (notices.state === "error") return [problem(notices.error || {})];
    const now = notices.now;
    const toggle = (key) => tick(t(`notices.${key}`), now[key], notices.state === "saving", `notice-${key}`, (event) => saveNotices({ ...now, [key]: event.target.checked }));
    return [h("div", null, h("p", { text: t("notices.sub") }), toggle("approvals"), toggle("failures")), notices.error ? h("p", { class: "problem", text: notices.error.message || t("notices.failed") }) : null];
  }

  function generalBody(snap) {
    const runtime = (snap && snap.runtime) || {};
    const hint = snap && snap.setup && snap.setup.provision && snap.setup.provision.path_hint;
    return [
      h(
        "div",
        { class: "actions" },
        choice(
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
          "language",
        ),
        choice(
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
          "appearance",
        ),
      ),
      ...noticesBody(),
      hint ? h("div", { class: "block" }, h("p", { class: "prose", text: t("setup.path.text") }), copyable(hint, t("setup.path.name"))) : null,
      h("div", { class: "row" }, h("div", { class: "text" }, h("div", { text: t("settings.builder") }), h("div", { class: "sub", text: t("settings.builder.sub") })), button(t("settings.builder.open"), () => go("builder"))),
      facts([
        [t("settings.version"), runtime.app_version || "—"],
        [t("settings.socket"), runtime.socket],
        [t("settings.home"), runtime.home],
      ]),
    ];
  }

  /* -------------------------- working offline, files in and out (0034) */

  async function loadOffline() {
    if (!invoke || ui.offline) return;
    ui.offline = { state: "loading" };
    try {
      ui.offline = { state: "ready", now: await invoke("offline_get") };
    } catch (error) {
      ui.offline = { state: "error", error: { message: String((error && error.message) || error) } };
    }
    render(true);
  }

  async function saveOffline(offline) {
    ui.offline = { ...ui.offline, state: "saving", error: null };
    render(true);
    const answer = await send("offline_save", { offline });
    ui.offline = answer.ok ? { state: "ready", now: answer.data, error: null } : { ...ui.offline, state: "ready", error: answer.error || {} };
    render(true);
  }

  function offlineBlock(snap) {
    const offline = ui.offline;
    if (!offline || offline.state === "loading") return [h("p", { class: "sub", text: t("evidence.loading") })];
    if (offline.state === "error") return [problem(offline.error)];
    const now = offline.now;
    const connected = now.offline ? logic.onTheNetwork(snap && snap.stations) : [];
    return [
      h(
        "div",
        null,
        tick(t("offline.switch"), now.offline, offline.state === "saving" || now.because === "environment", "offline", (event) => saveOffline(event.target.checked)),
        h("p", { class: "sub", text: t("offline.sub") }),
      ),
      now.because === "environment" ? h("p", { class: "sub", text: t("offline.environment") }) : null,
      now.because === "unreadable" ? h("p", { class: "problem", text: t("offline.unreadable", { why: now.detail || "" }) }) : null,
      connected.length > 0 ? h("p", { class: "problem", text: t("offline.connected", { names: connected.join(t("list.sep")) }) }) : null,
      offline.error ? h("p", { class: "problem", text: offline.error.message || t("offline.failed") }) : null,
    ];
  }

  // The runtime refuses while a replay uses the state, and says so.
  async function removeState(one) {
    ui.removing = one.id;
    render(true);
    const answer = await send("state_rm", { stateId: one.id });
    ui.removing = null;
    if (answer.ok) {
      ui.carried.delete(`state:${one.id}`);
      showToast("ok", t("states.removed", { id: one.id }));
    } else showRefusal(t("states.remove.failed", { id: one.id }), answer.error);
    await loadStates(true);
  }

  function stateRow(one, now) {
    const origin = `${one.workspace}:${one.checkpoint}`;
    return h(
      "div",
      { class: "cred" },
      h(
        "div",
        { class: "cred-head" },
        h("code", { class: "name", text: origin }),
        h("span", { class: "sub grow", text: [one.id, sizeWords(one.disk_bytes), t("states.exported", { when: I.relative(one.exported_at, now) })].join(" · ") }),
        button(t("out.replay"), () => askReplay(`state:${one.id}`, { stateId: one.id }), { small: true, disabled: carrying(`state:${one.id}`), "aria-label": t("states.replay.aria", { name: origin }) }),
        button(t(ui.removing === one.id ? "action.working" : "states.remove"), () => ask("state_rm", {}, { id: one.id, from: origin }, () => removeState(one)), { small: true, kind: "danger", disabled: Boolean(ui.removing), "aria-label": t("ask.state_rm.go", { from: origin }) }),
      ),
      h("p", { class: "sub small", text: list(one.evidence).length > 0 ? t("states.evidence", { ids: one.evidence.join(t("list.sep")) }) : t("states.evidence.none") }),
      one.base_image_present === false ? h("p", { class: "problem small", text: t("states.image.missing", { image: one.base_image }) }) : null,
      withheldBlock(one.withheld),
      carriedLine(`state:${one.id}`),
    );
  }

  function replayRow(result, now) {
    const view = logic.replayView(result);
    return h(
      "button",
      { class: "row", type: "button", disabled: !view.evidence, onclick: () => openEvidence(view.evidence) },
      icon({ reproduced: "ok", differs: "warn", incomplete: "stop" }[view.outcome], { reproduced: "ok", differs: "warn", incomplete: "muted" }[view.outcome]),
      h("span", { class: "text", text: t("states.replay.line", { outcome: t(`replay.${view.outcome}`), id: view.original || "—", state: view.state || "—" }) }),
      h("span", { class: "when", text: I.relative(view.at, now) }),
    );
  }

  function transferBody(snap, now) {
    loadOffline();
    loadStates();
    const images = logic.knownImages(snap);
    const states = ui.states || { state: "loading", states: [], replays: [] };
    return [
      ...offlineBlock(snap),
      section(
        t("images.title"),
        h("p", { class: "sub", text: t("images.sub") }),
        ...images.map((image) => h("div", { class: "row" }, h("code", { class: "text", text: image }), button(t("carry.export"), () => askImageExport(image), { small: true, disabled: carrying("image"), "aria-label": t("images.export.aria", { image }) }))),
        h("div", { class: "actions" }, button(t("images.import"), () => askImport("image"), { disabled: carrying("image") }), button(t("images.other"), () => askImageExport(null), { kind: "quiet", disabled: carrying("image") })),
        carriedLine("image"),
      ),
      section(
        t("states.title"),
        h("p", { class: "sub", text: t("states.sub") }),
        states.state === "error" ? problem(states.error || {}) : null,
        states.state === "loading" ? h("p", { class: "sub", text: t("evidence.loading") }) : null,
        ...states.states.map((one) => stateRow(one, now)),
        h("div", { class: "actions" }, button(t("states.import"), () => askImport("state"), { disabled: carrying("state") })),
        carriedLine("state"),
      ),
      states.replays.length > 0 ? section(t("states.replays"), h("div", { class: "list" }, ...states.replays.slice(-10).reverse().map((one) => replayRow(one, now)))) : null,
    ];
  }

  // One part of a page that is read from top to bottom: what it is on the
  // left, the thing itself on the right.
  function settingPart(id, title, sub, body) {
    return h(
      "section",
      { class: "setting-section", id, "aria-labelledby": `${id}-title` },
      h("header", null, h("h2", { id: `${id}-title`, text: title }), h("p", { class: "sub", text: sub })),
      h("div", { class: "setting-body" }, ...body.filter(Boolean)),
    );
  }

  const SETTINGS = ["health", "rules", "credentials", "transfer", "general"];

  function renderSettings(snap, now) {
    const root = $("view-settings");
    const bodies = { health: () => (snap ? healthBody(snap) : [h("p", { class: "sub", text: t("summary.starting") })]), rules: rulesBody, credentials: () => credentialsBody(now), transfer: () => transferBody(snap, now), general: () => generalBody(snap) };
    root.replaceChildren(
      h(
        "header",
        { class: "toolbar" },
        h("h1", { text: t("nav.settings") }),
        h("nav", { class: "actions", "aria-label": t("settings.sections") }, ...SETTINGS.map((name) => button(t(`settings.${name}`), () => jumpTo(name), { kind: "quiet" }))),
      ),
      scroll(
        "settings",
        null,
        ...SETTINGS.map((name) => settingPart(`settings-${name}`, t(`settings.${name}`), t(`settings.${name}.sub`), bodies[name]())),
      ),
    );
  }

  function jumpTo(name) {
    const node = $(`settings-${name}`);
    if (node) node.scrollIntoView({ block: "start" });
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
    const says = logic.quitSays(quit.plan);
    const cuts = says.cuts.join(t("list.sep"));
    const breaks = says.breaks.join(t("list.sep"));
    $("quit-heading").textContent = t(`quit.title.${says.title}`, { n: envs.length, names: cuts || breaks });
    const rows = [...envs, ...says.cuts.map((name) => t("quit.install", { name })), ...says.breaks.map((name) => t("quit.finishing", { name }))].map((text) => h("div", { class: "title", text }));
    if (jobs.length > 0) rows.push(h("div", { class: "sub muted", text: t("quit.jobs", { n: jobs.length }) }));
    $("quit-list").replaceChildren(...rows);
    $("quit-list").hidden = rows.length === 0;
    $("quit-body").hidden = !says.stops;
    // An installation machine is not shut down when the app goes: its power
    // is cut.
    $("quit-cuts").hidden = !cuts;
    $("quit-cuts").textContent = cuts ? t("quit.cuts", { names: cuts }) : "";
    $("quit-breaks").hidden = !breaks;
    $("quit-breaks").textContent = breaks ? t("quit.breaks", { names: breaks }) : "";
    // Not among those that are stopped: a suspended one stays as it is.
    const kept = list(snapshot && snapshot.stations).filter((view) => logic.keptOf(view) && !envs.includes(view.list.name)).map((view) => view.list.name);
    $("quit-kept").hidden = kept.length === 0;
    $("quit-kept").textContent = kept.length > 0 ? t("quit.kept", { names: kept.join(t("list.sep")) }) : "";
    if (modal.hidden) {
      modal.hidden = false;
      $("quit-cancel").focus();
    }
  }

  /* -------------------------------------------------------------- redrawing */

  // A redraw replaces the view's elements, and the one that had the focus
  // with them. A field that is being typed in is found again by its name
  // (`data-field`), with the caret; anything else by its kind and text in
  // the same place (after a decision: the same button of the next item);
  // else the focus goes to the list of decisions or the view's first
  // button, so a keyboard user does not start over at the top.
  function focusText(element) {
    return (element.innerText || element.getAttribute("aria-label") || "").trim();
  }

  function focusKey(root) {
    const active = document.activeElement;
    if (!root || !active || active === document.body || !root.contains(active)) return null;
    if (active.dataset.field) {
      const caret = typeof active.selectionStart === "number" ? [active.selectionStart, active.selectionEnd] : null;
      return { field: active.dataset.field, caret };
    }
    if (active.dataset.key) return { row: active.dataset.key };
    const text = focusText(active);
    const same = Array.from(root.querySelectorAll(active.tagName)).filter((element) => focusText(element) === text);
    return { tag: active.tagName, text, index: Math.max(0, same.indexOf(active)) };
  }

  function restoreFocus(root, key) {
    if (!root || !key) return;
    const active = document.activeElement;
    if (active && active !== document.body && document.contains(active)) return;
    if (key.field || key.row) {
      const again = root.querySelector(key.field ? `[data-field="${key.field}"]` : `[data-key="${CSS.escape(key.row)}"]`);
      if (!again) return;
      again.focus({ preventScroll: true });
      if (key.caret) {
        try {
          again.setSelectionRange(key.caret[0], key.caret[1]);
        } catch {
          // Not every field has a caret.
        }
      }
      return;
    }
    const same = Array.from(root.querySelectorAll(key.tag)).filter((element) => !element.disabled && focusText(element) === key.text);
    const target =
      same[Math.min(key.index, same.length - 1)] ||
      root.querySelector(".decisions") ||
      root.querySelector("button:not([disabled]), [tabindex='0']");
    if (target) target.focus({ preventScroll: true });
  }

  // The parts that scroll keep their place while they show the same thing.
  function scrollPlaces(root) {
    return new Map([...root.querySelectorAll("[data-scroll]")].map((node) => [node.dataset.scroll, node.scrollTop]));
  }

  function restoreScroll(root, places) {
    for (const node of root.querySelectorAll("[data-scroll]")) {
      const top = places.get(node.dataset.scroll);
      if (top) node.scrollTop = top;
    }
  }

  // Re-render only when something visible changed, so focus, scroll position,
  // open details and open menus survive the 1.5 s poll. What counts as a
  // visible change is decided in logic.js.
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
    });
    if (!force && signature === lastSignature) return;
    lastSignature = signature;
    const viewRoot = $(`view-${ui.view}`);
    const kept = focusKey(viewRoot);
    const places = scrollPlaces(viewRoot);
    renderShell(snapshot, inbox, decisions);
    if (ui.view === "inbox" && ui.compare) renderCompare();
    else if (ui.view === "inbox") renderInbox(snapshot, inbox, decisions, now);
    else if (ui.view === "stations") renderStations(snapshot, now);
    else if (ui.view === "installs") renderInstalls(now);
    else if (ui.view === "records") renderRecords(snapshot, now);
    else if (ui.view === "settings") renderSettings(snapshot, now);
    if (snapshot) renderQuit(snapshot.quit);
    restoreScroll(viewRoot, places);
    restoreFocus(viewRoot, kept);
  }

  /* ---------------------------------------------------------------- actions */

  function go(name, part) {
    const view = logic.viewOf(name);
    if (!view) return;
    if (view !== "stations" && screenDrag) screenDragRelease();
    // The chain is checked again, and the newest rows read again, on each
    // visit to Records.
    if (view === "records" && ui.view !== "records") {
      ui.chain = null;
      ui.records = null;
    }
    if (view === "inbox" && ui.view !== "inbox") ui.compare = null;
    // The command line may have changed them since.
    if (view === "settings" && ui.view !== "settings") {
      ui.offline = null;
      ui.states = null;
    }
    ui.view = view;
    if (view === "builder" && window.SysembleBuilder) window.SysembleBuilder.ensureStarted();
    render(true);
    if (view === "stations") readLive();
    if (view === "installs") readInstalls();
    if (part) jumpTo(part);
  }

  // A machine's page; `target`: one of its targets, "" for the workspace
  // itself, nothing for whatever was shown last.
  function openStation(name, target) {
    if (ui.selected && ui.selected !== name && screenDrag) screenDragRelease();
    ui.selected = name;
    ui.detail = null;
    ui.trail = [];
    ui.claimsOpen = false;
    if (target !== undefined) ui.picked.set(name, target);
    go("stations");
  }

  // A job, beside the machine it ran on; in Records when that is gone.
  function openJob(job, env) {
    if (env && stationOf(env)) {
      if (ui.view !== "stations" || ui.selected !== env) openStation(env);
      showDetail({ kind: "job", id: job });
    } else openRecords({}, { kind: "job", id: job });
  }

  // A piece of evidence, wherever it belongs: found from the palette.
  function openEvidence(id) {
    openRecords({ kind: "verdict" }, { kind: "evidence", id });
  }

  function showToast(level, title, sub, code) {
    $("toast-icon").setAttribute("class", `icon ${level}`);
    $("toast-icon").firstElementChild.setAttribute("href", `#i-${level}`);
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

  // The same for a refusal that names what to do about it: the runtime's own
  // message and `next`, which come in the interface's language.
  function showRefusal(title, error) {
    if (!error || typeof error !== "object" || !error.message) {
      showFailure(title, error);
      return;
    }
    showToast("err", title, [error.message, error.next].filter(Boolean).join(" · "), String(error.code || ""));
  }

  const pause = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

  // Open or close a machine's native window, or change its full screen:
  // the workspace's own (`name` null), a target's, or that of an
  // installation machine (`env` is then "install:" and its name). One command at a time
  // for a machine; its buttons come back when the page has read the state
  // the command left.
  async function runWindow(env, name, act) {
    const request = logic.windowRequest(act);
    const key = logic.windowKey(env, name);
    if (!invoke || !request || ui.pending || !logic.windowBegin(ui.windowSending, key)) return;
    ui.windowActs.set(key, act);
    ui.windowTurn += 1;
    const install = logic.markedPlace(env);
    const title = t(`window.failed.${act}`, { name: name || (install ? install.name : env) });
    try {
      render(true);
      if (name) {
        // What was typed or dragged on the page goes out first, a button
        // held down with its release: the target takes none of it later.
        if (screenDrag && screenDrag.env === env && screenDrag.name === name) screenDragRelease();
        while (screenSending) await pause(20);
      }
      const answer = await (install ? invoke("install_window", { name: install.name, ...request }) : invoke(name ? "target_window" : "env_window", name ? { env, name, ...request } : { env, ...request }));
      if (!answer || answer.ok !== true) showRefusal(title, answer && answer.error);
      else if (list(answer.data && answer.data.warnings).length > 0) {
        showToast("ok", t(`window.${act}`), answer.data.warnings.join(" · "));
      }
    } catch (error) {
      showRefusal(title, error);
    } finally {
      ui.windowTurn += 1;
      if (install) await readInstalls(true);
      else await readAgain(env, name);
      ui.windowSending.delete(key);
      ui.windowActs.delete(key);
      render(true);
    }
  }

  // Read again what a command changed: the status of a target, or of a
  // workspace (`name` null) with everything else.
  async function readAgain(env, name) {
    if (name) {
      await readTargetStatus(env, name);
      return;
    }
    // A read already on its way may be from before the command.
    while (polling) await pause(50);
    await refresh();
  }

  // One thing at a time to a workspace. `send` is the call; the words come
  // from the action's name.
  async function runOn(env, action, send) {
    if (!invoke || ui.pending) return null;
    ui.pending = { env, action };
    render(true);
    let result = null;
    try {
      result = await send();
      if (result && result.ok === true) {
        // A handover whose checkpoint could not be made still went through;
        // say so, in the interface's own words.
        const data = result.data || {};
        const unkept = (action === "takeover" || action === "handback") && !data.checkpoint && list(data.warnings).length > 0;
        // Handing back is the moment to see what is claimed and what holds.
        const claims = action === "handback" ? logic.claimsDigest({ counts: data.claims }) : null;
        showToast("ok", t(`toast.done.${action}`, { name: env }), [unkept ? t(`toast.unkept.${action}`) : "", claims ? claimsText(claims) : ""].filter(Boolean).join(" "));
      } else if (action === "start" || action === "restore") showRefusal(t(`toast.failed.${action}`, { name: env }), result && result.error);
      else showFailure(t(`toast.failed.${action}`, { name: env }), result && result.error);
    } catch (error) {
      showFailure(t(`toast.failed.${action}`, { name: env }), error);
    } finally {
      ui.pending = null;
      await refresh();
      readMachine(env, true);
      render(true);
    }
    return result && result.ok === true ? result.data || {} : null;
  }

  async function runStationAction(env, action) {
    const done = await runOn(env, action, () => invoke("station_action", { env, action }));
    // The comparison is a job: its page shows it at work, then the result.
    if (action === "changes" && done && done.job) openJob(done.job, env);
  }

  function runRestore(env, checkpoint) {
    return runOn(env, "restore", () => invoke("env_restore", { env, checkpoint }));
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
      if (I.setHost(snapshot.host_os)) {
        I.apply();
        stale = true;
      }
      try {
        pending = await invoke("pending_snapshot");
      } catch {
        // Keep what was read last; the next tick tries again.
      }
      readLive();
      readInstalls();
      if (ui.view === "records" && ui.records && ui.records.open && ui.records.open.kind === "job") readJob(ui.records.open.id);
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
  let paletteEvidence = []; // the newest evidence, read when the palette opens

  function paletteCommands(query) {
    const place = (label, run, also) => ({ label, run, also, group: t("palette.group.go") });
    const commands = [
      place(t("nav.inbox"), () => go("inbox")),
      place(t("nav.stations"), () => go("stations")),
      place(t("nav.records"), () => openRecords({}), t("palette.also.records")),
      place(t("nav.settings"), () => go("settings")),
    ];
    for (const view of sortedStations(snapshot)) {
      const name = view.list.name;
      const act = (label, run) => ({ label, run, group: t("palette.group.do") });
      commands.push(place(t("machine.open", { name }), () => openStation(name)));
      for (const target of listedTargets(view)) commands.push(place(t("target.of", { name: target.name, env: name }), () => openStation(name, target.name)));
      const actions = logic.machineActions(view, targetsOf(name));
      const suspend = logic.suspendOffer(view, null, null);
      if (actions.primary && actions.waits.length === 0) commands.push(act(t(`palette.${actions.primary}`, { name }), () => runStationAction(name, actions.primary)));
      if (actions.terminal) commands.push(act(t("action.terminal.of", { name }), () => runStationAction(name, "terminal")));
      if (suspend && suspend.enabled) commands.push(act(t("suspend.menu.of", { name }), () => askSuspend(name, null)));
      if (actions.resume) commands.push(act(t("palette.resume", { name }), () => runSuspension(name, null, "resume")));
      if (actions.stop) commands.push(act(t("palette.down", { name }), () => askStop(name)));
    }
    if (ui.installs && !ui.installs.missing) {
      commands.push(place(t("installs.title"), () => go("installs"), t("palette.also.installs")));
      if (invoke) commands.push({ label: t("installs.new"), also: t("palette.also.installs"), group: t("palette.group.do"), run: askInstall });
      for (const install of installsOf()) commands.push(place(t("place.install", { name: install.name }), () => openInstall(install.name)));
    }
    for (const [env, answer] of ui.claims) {
      if (!stationOf(env) || !logic.claimsDigest(answer)) continue;
      commands.push(place(t("claims.of", { name: env }), () => openClaims(env)));
      for (const claim of logic.claimRows(answer)) {
        commands.push({ label: claim.text, also: `${claim.check} ${env}`, group: t("claims.of", { name: env }), deep: true, run: () => { openClaims(env); showDetail({ kind: "claim", id: `${env} ${claim.id}` }); } });
      }
    }
    for (const name of SETTINGS) commands.push({ ...place(`${t("nav.settings")}: ${t(`settings.${name}`)}`, () => go("settings", name)), deep: true });
    commands.push(place(t("settings.builder"), () => go("builder")));
    if (invoke) commands.push({ label: t("palette.quit"), group: t("palette.group.do"), run: () => invoke("request_quit").then(refresh) });
    const known = new Set();
    for (const item of paletteEvidence) {
      known.add(item.id);
      commands.push({ label: `${t("evidence.named", { id: item.id })} · ${t(`mark.${item.verdict}`)} · ${item.workspace}${item.check_file ? ` · ${item.check_file}` : ""}`, also: `${item.id} ${item.job}`, group: t("palette.group.evidence"), deep: true, run: () => openEvidence(item.id) });
    }
    const typed = query.trim();
    // A number that is not among the newest can still be asked for.
    if (/^e[0-9]+$/.test(typed) && !known.has(typed)) commands.push({ label: t("evidence.named", { id: typed }), also: typed, deep: true, group: t("palette.group.evidence"), run: () => openEvidence(typed) });
    const found = logic.paletteMatches(commands, query);
    if (typed) found.push({ label: t("palette.search", { text: typed }), group: t("palette.group.go"), run: () => openRecords({ text: typed }) });
    return found;
  }

  function renderPalette() {
    paletteItems = paletteCommands($("palette-input").value);
    paletteIndex = Math.min(paletteIndex, Math.max(0, paletteItems.length - 1));
    const box = $("palette-list");
    if (paletteItems.length === 0) {
      box.replaceChildren(h("div", { class: "palette-empty", text: t("palette.empty") }));
      return;
    }
    box.replaceChildren(
      ...paletteItems.map((command, index) =>
        h(
          "button",
          { class: "palette-option", type: "button", role: "option", tabindex: "-1", id: `palette-${index}`, "aria-selected": String(index === paletteIndex), onclick: () => runPalette(index) },
          h("span", { text: command.label }),
          h("span", { class: "sub", text: command.group }),
        ),
      ),
    );
    const chosen = $(`palette-${paletteIndex}`);
    if (chosen) chosen.scrollIntoView({ block: "nearest" });
    $("palette-input").setAttribute("aria-activedescendant", `palette-${paletteIndex}`);
  }

  let paletteFrom = null;
  function openPalette() {
    closeMenu(false);
    paletteFrom = document.activeElement;
    $("palette").hidden = false;
    $("palette-input").value = "";
    paletteIndex = 0;
    renderPalette();
    $("palette-input").focus();
    if (invoke) {
      read("evidence.list", { limit: 50 }).then((answer) => {
        if (!answer.ok) return;
        paletteEvidence = list(answer.data.evidence).slice().reverse();
        if (!$("palette").hidden) renderPalette();
      });
    }
  }

  function closePalette() {
    $("palette").hidden = true;
    if (paletteFrom && document.contains(paletteFrom)) paletteFrom.focus({ preventScroll: true });
    paletteFrom = null;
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

  // ⌘1 to ⌘3 for the areas, ⌘, for Settings as in every Mac app.
  const VIEW_KEYS = { 1: "inbox", 2: "stations", 3: "records", 4: "settings", ",": "settings" };

  function bind() {
    for (const button of document.querySelectorAll(".nav-item[data-view]")) {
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
      if (command && VIEW_KEYS[event.key]) {
        event.preventDefault();
        go(VIEW_KEYS[event.key]);
      } else if (event.key === "Escape" && !document.querySelector("dialog[open]")) {
        if (!$("toast").hidden) hideToast();
        else if (event.target.id !== "screen-box" && (ui.view === "stations" ? ui.detail : ui.view === "records" && ui.records.open)) closeDetail();
      }
    });
  }

  // The menu-bar menu is drawn by the app shell; it follows the language the
  // window ends up using. Older shells without the command simply ignore it.
  function tellLanguage() {
    if (!invoke) return Promise.resolve();
    return Promise.resolve()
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
    // A file dropped on the window goes to the field of an open sheet that
    // asks for one; the webview itself never sees it.
    listen("tauri://drag-drop", (event) => takeDropped(event && event.payload && list(event.payload.paths)[0])).catch(() => {});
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

  applyTheme();
  I.apply();
  bind();
  const params = new URLSearchParams(window.location.search);
  const initial = params.get("view");
  if (initial && logic.viewOf(initial)) ui.view = logic.viewOf(initial);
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
