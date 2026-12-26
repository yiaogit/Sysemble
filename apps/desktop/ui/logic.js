// Decisions the main window makes that need no page to check: when to
// redraw, and in what order to list things.
//
// Loaded by index.html before app.js. The tests in ../ui-tests load the same
// file with Node, so nothing here may touch the document.
((root) => {
  "use strict";

  // Views whose text contains relative times ("12 min ago"). Only these are
  // redrawn when the minute changes; the others show no such text.
  const CLOCKED_VIEWS = new Set(["inbox", "stations", "installs", "records", "tree", "log"]);

  // The page is rebuilt whenever this string changes, and a rebuild closes an
  // open menu and drops the keyboard focus. So it may change only when what
  // is on screen would: the runtime's answer, the view, the language, the
  // set of things waiting for the user (an entry can expire with time alone)
  // and, for views that show relative times, the minute.
  //
  // `trees` is read separately and only for the Progress view; it counts
  // only there, so reading it late does not redraw another view.
  function redrawKey({ snapshot, view, lang, inboxIds, nowMs, trees }) {
    const minute = CLOCKED_VIEWS.has(view) ? Math.floor(nowMs / 60000) : 0;
    // When a window's state was last heard changes with every read and is on
    // the page only while the state is not confirmed, when it stands still.
    const shown = (key, value) => (key === "window_as_of" ? undefined : value);
    return JSON.stringify([snapshot, view, lang, inboxIds, minute, view === "tree" ? trees || null : null], shown);
  }

  // The runtime lists jobs by id, which says nothing about time.
  function newestFirst(jobs) {
    return [...jobs].sort((a, b) => String(b.created_at).localeCompare(String(a.created_at)));
  }

  /* ------------------------------------------------------------ the tree */

  // How far up from the newest end of each line the Progress view draws
  // before it starts leaving checkpoints out.
  const TREE_DEPTH = 5;
  const AT_REST = new Set(["stopped", "failed", "archived"]);

  function nodesOf(tree) {
    return tree && Array.isArray(tree.nodes) ? tree.nodes : [];
  }

  // Parents before children, otherwise in the order given (the runtime sorts
  // by creation time). Two checkpoints written in the same millisecond, or a
  // clock that went backwards, must not put a parent above its child:
  // the rails are laid out on the promise that a parent comes later in the
  // newest-first list than every one of its children.
  function parentsFirst(nodes, byId) {
    const out = [];
    const done = new Set();
    const visiting = new Set();
    const emit = (node) => {
      if (done.has(node.id) || visiting.has(node.id)) return;
      visiting.add(node.id);
      const parent = node.parent ? byId.get(node.parent) : null;
      if (parent) emit(parent);
      visiting.delete(node.id);
      done.add(node.id);
      out.push(node);
    };
    for (const node of nodes) emit(node);
    return out;
  }

  // What the Progress view draws for one tree: rows from newest to oldest,
  // each on a rail, with the rails that pass by and the ones that end here.
  //
  // Not every checkpoint is drawn. Kept are: the newest `depth` on every
  // line (counted up from each end), every checkpoint a workspace is on now,
  // and every checkpoint where two lines part. What lies between two kept
  // checkpoints becomes one "gap" row saying how many were left out, and so
  // does what lies beyond the oldest kept one of a line; the shape of the
  // tree stays true while its length stays readable.
  // `all: true` keeps everything.
  //
  // `frontier: true` (M4 contract Q9 item 3) keeps only the end of every
  // line and the nearest milestone above it, instead of the newest `depth`;
  // still also the checkpoints workspaces are on, where lines part, and the
  // ones the user was asked about or decided on.
  function treeRows(tree, options) {
    const depth = Math.max(1, (options && options.depth) || TREE_DEPTH);
    const all = Boolean(options && options.all);
    const frontier = Boolean(options && options.frontier) && !all;
    const nodes = nodesOf(tree);
    const byId = new Map();
    for (const node of nodes) if (!byId.has(node.id)) byId.set(node.id, node);
    const ordered = parentsFirst([...byId.values()], byId);
    const parentOf = (node) => (node.parent && node.parent !== node.id ? byId.get(node.parent) || null : null);

    const children = new Map();
    for (const node of ordered) {
      const parent = parentOf(node);
      if (parent) children.set(parent.id, (children.get(parent.id) || 0) + 1);
    }

    const kept = new Set();
    for (const node of ordered) {
      const count = children.get(node.id) || 0;
      if (all || count >= 2 || (Array.isArray(node.current_of) && node.current_of.length > 0)) kept.add(node.id);
      if (frontier && node.review) kept.add(node.id);
      if (count === 0 && frontier) {
        kept.add(node.id);
        let at = parentOf(node);
        for (let step = 0; at && step <= ordered.length; step += 1) {
          if (at.kind === "milestone") {
            kept.add(at.id);
            break;
          }
          at = parentOf(at);
        }
      } else if (count === 0) {
        let at = node;
        for (let step = 0; at && step < depth; step += 1) {
          kept.add(at.id);
          at = parentOf(at);
        }
      }
    }

    // The nearest kept checkpoint above a node, and how many were passed over.
    const anchorOf = (node) => {
      let skipped = 0;
      let at = parentOf(node);
      for (let step = 0; at && step <= ordered.length; step += 1) {
        if (kept.has(at.id)) return { anchor: at, skipped };
        skipped += 1;
        at = parentOf(at);
      }
      return { anchor: null, skipped };
    };

    const rails = []; // per rail: the id it is heading down to, or null when free
    const rows = [];
    let width = 0;
    for (let index = ordered.length - 1; index >= 0; index -= 1) {
      const node = ordered[index];
      if (!kept.has(node.id)) continue;
      let rail = -1;
      const joins = [];
      for (let i = 0; i < rails.length; i += 1) {
        if (rails[i] !== node.id) continue;
        if (rail < 0) rail = i;
        else {
          joins.push(i);
          rails[i] = null;
        }
      }
      const up = rail >= 0;
      if (rail < 0) {
        rail = rails.indexOf(null);
        if (rail < 0) rail = rails.push(null) - 1;
      }
      const { anchor, skipped } = anchorOf(node);
      rails[rail] = anchor ? anchor.id : null;
      const through = [];
      for (let i = 0; i < rails.length; i += 1) if (i !== rail && rails[i] !== null) through.push(i);
      width = Math.max(width, rails.length);
      rows.push({ type: "node", node, rail, up, down: Boolean(anchor) || skipped > 0, joins, through });
      // `tail`: nothing drawn lies beyond the gap; the rail fades out in it.
      if (skipped > 0) rows.push({ type: "gap", rail, skipped, tail: !anchor, through });
      while (rails.length > 0 && rails[rails.length - 1] === null) rails.pop();
    }
    return { rows, width: Math.max(width, rows.length > 0 ? 1 : 0), total: ordered.length, drawn: kept.size };
  }

  // The verdict shown on a checkpoint: that of the latest evidence naming it.
  // The confirmation mark on a checkpoint (Q5 item 3), apart from its
  // verdict: `confirmed`, `rejected`, `waiting`, or null.
  function nodeReview(node) {
    const review = node && node.review;
    return review && typeof review.state === "string" ? review.state : null;
  }

  function nodeVerdict(node) {
    // A run with a known defect put in says nothing about the state.
    const evidence = (node && Array.isArray(node.evidence) ? node.evidence : []).filter((item) => !item.defect);
    return evidence.length > 0 ? evidence[evidence.length - 1].verdict || null : null;
  }

  function newestAt(tree) {
    let newest = "";
    for (const node of nodesOf(tree)) if (String(node.created_at) > newest) newest = String(node.created_at);
    return newest;
  }

  // Trees with something to draw: those with a workspace still alive first,
  // then by their newest checkpoint.
  function treeOrder(trees) {
    const alive = (tree) =>
      (Array.isArray(tree.workspaces) ? tree.workspaces : []).some((workspace) => !AT_REST.has(workspace.state));
    return (Array.isArray(trees) ? trees : [])
      .filter((tree) => nodesOf(tree).length > 0)
      .map((tree) => ({ tree, alive: alive(tree), newest: newestAt(tree) }))
      .sort((a, b) => Number(b.alive) - Number(a.alive) || b.newest.localeCompare(a.newest))
      .map((entry) => entry.tree);
  }

  /* ------------------------------------------------ M4: what waits for you */

  // Gates whose approval the device owner must confirm first (M4 contract
  // Q3 item 3). Denying never needs it.
  const OWNER_GATES = new Set(["waiver", "release", "evidence_sign"]);

  const ms = (text) => {
    const value = Date.parse(text || "");
    return Number.isFinite(value) ? value : null;
  };

  // The Pending view's own entries (design 0020 §2): requests that hold an
  // agent first, oldest first; then requests to confirm a node, oldest
  // first. Each says how long it has waited and, for approvals, how long it
  // has left.
  function pendingItems(pending, nowMs) {
    const approvals = Array.isArray(pending && pending.approvals) ? pending.approvals : [];
    const reviews = Array.isArray(pending && pending.reviews) ? pending.reviews : [];
    const byAge = (a, b) => String(a.requested_at || "").localeCompare(String(b.requested_at || ""));
    const waited = (at) => (ms(at) === null ? null : Math.max(0, nowMs - ms(at)));
    return [
      ...[...approvals].sort(byAge).map((approval) => ({
        kind: "approval",
        id: `approval:${approval.job}`,
        job: approval.job,
        gate: approval.gate,
        method: approval.method || null,
        env: approval.env || null,
        summary: approval.summary || "",
        waitedMs: waited(approval.requested_at),
        leftMs: ms(approval.expires_at) === null ? null : Math.max(0, ms(approval.expires_at) - nowMs),
        needsOwner: OWNER_GATES.has(approval.gate),
      })),
      ...[...reviews].sort(byAge).map((review) => ({
        kind: "review",
        id: `review:${review.review}`,
        review: review.review,
        env: review.env,
        node: review.node,
        agentNote: review.agent_note || null,
        waitedMs: waited(review.requested_at),
      })),
    ];
  }

  // What the station page shows about the user's control of a workspace
  // (design 0021 §4), from the `handover` of its status.
  //   open:     the user is in control and this is that handover
  //   before:   the checkpoint of the state before the takeover, or null
  //   discard:  whether "back to before the takeover" can be offered
  //   changes:  the checkpoint to compare with after a handback that kept
  //             the user's changes, or null
  function handoverView(status, mine) {
    const handover = status && status.handover ? status.handover : null;
    const open = Boolean(mine && handover && !handover.returned_at);
    const before = open ? handover.before || null : null;
    const closedKept = Boolean(!mine && handover && handover.returned_at && !handover.discarded && handover.before);
    return {
      open,
      before,
      discard: Boolean(before),
      changes: closedKept ? handover.before : null,
      last: handover,
    };
  }

  // How each held request ended: job -> the ended approval, from the
  // snapshot's `decided` list (newest first; the first one listed wins).
  function heldEndings(decided) {
    const endings = new Map();
    for (const item of Array.isArray(decided) ? decided : []) {
      if (item && item.job && !endings.has(item.job)) endings.set(item.job, item);
    }
    return endings;
  }

  // The failed and interrupted jobs the Pending view reports, newest first,
  // created within `windowMs` of `nowMs`. A request the user denied leaves a
  // failed job behind; that is the user's own decision, shown in Progress
  // and History, not a failure to look into, so it is left out. A request
  // nobody decided in time is kept and marked `expired`: nothing ran.
  function troubledJobs(jobs, decided, nowMs, windowMs) {
    const endings = heldEndings(decided);
    const out = [];
    const troubled = (Array.isArray(jobs) ? jobs : []).filter(
      (job) => job.state === "failed" || job.state === "interrupted",
    );
    for (const job of newestFirst(troubled)) {
      const created = Date.parse(job.created_at || "");
      if (Number.isFinite(created) && nowMs - created > windowMs) continue;
      const ending = endings.get(job.job) || null;
      if (job.state === "failed" && ending && ending.state === "denied") continue;
      out.push({ job, expired: job.state === "failed" && Boolean(ending) && ending.state === "expired", ending });
    }
    return out;
  }

  // A History row's workspace, for the filter: a decision on a held request
  // is about the workspace the request was for (none when the request named
  // none, or is no longer listed: its target is a job id, not a workspace);
  // anything else is about its target.
  function recordPlace(record, endings) {
    if (!record) return "";
    if (record.method === "approval.decide") {
      const ending = endings.get(record.target);
      return (ending && ending.env) || "";
    }
    return record.target || "";
  }

  // "approve" or "deny" for a History row that decided a held request,
  // with the ended request it decided; null for every other row.
  function recordDecision(record, endings) {
    if (!record || record.method !== "approval.decide" || record.result !== "ok") return null;
    const ending = endings.get(record.target);
    if (!ending) return null;
    if (ending.state === "approved") return { decision: "approve", ending };
    if (ending.state === "denied") return { decision: "deny", ending };
    return null;
  }

  // The keys of the Pending view (design 0020 §10). `state` is
  // `{selected, noting}`: the selected row, and whether a note is being
  // written for a denial or a rejection. Answers the new state and what to
  // do, if anything.
  function pendingKey(items, state, key) {
    const count = items.length;
    const selected = count === 0 ? 0 : Math.min(Math.max(0, state.selected || 0), count - 1);
    const item = items[selected];
    const stay = { selected, noting: Boolean(state.noting) };
    if (state.noting) {
      if (key === "Escape") return { state: { selected, noting: false }, act: null };
      if (key === "Enter" && item) {
        const act = item.kind === "approval" ? { do: "deny", item } : { do: "reject", item };
        return { state: { selected, noting: false }, act };
      }
      return { state: stay, act: null };
    }
    if (count === 0) return { state: stay, act: null };
    switch (key) {
      case "ArrowDown":
      case "j":
        return { state: { selected: Math.min(count - 1, selected + 1), noting: false }, act: null };
      case "ArrowUp":
      case "k":
        return { state: { selected: Math.max(0, selected - 1), noting: false }, act: null };
      case "Enter":
        return { state: stay, act: item.kind === "review" ? { do: "open", item } : null };
      case "a":
      case "A":
        return { state: stay, act: item.kind === "approval" ? { do: "approve", item } : null };
      case "d":
      case "D":
        return item.kind === "approval"
          ? { state: { selected, noting: true }, act: null }
          : { state: stay, act: null };
      case "c":
      case "C":
        return { state: stay, act: item.kind === "review" ? { do: "confirm", item } : null };
      case "r":
      case "R":
        return item.kind === "review"
          ? { state: { selected, noting: true }, act: null }
          : { state: stay, act: null };
      default:
        return { state: stay, act: null };
    }
  }

  // After a decision the entry goes; the selection stays at the same place
  // so the next entry is selected (design 0020 §3 item 7).
  function afterDecision(items, decidedId, selected) {
    const left = items.filter((item) => item.id !== decidedId);
    return { items: left, selected: Math.min(selected, Math.max(0, left.length - 1)) };
  }

  // What the comparison page shows for the rules (Q6 item 3): only what
  // hit, each finding with the text it is about, marked as quoted; or the
  // one sentence when nothing hit. Rule tags are never verdicts.
  function ruleTags(pack) {
    const rules = Array.isArray(pack && pack.rules) ? pack.rules : [];
    const tags = [];
    for (const rule of rules) {
      if (!rule.hit) continue;
      for (const finding of Array.isArray(rule.hits) ? rule.hits : []) {
        tags.push({
          kind: "rule",
          rule: rule.rule,
          detail: finding.detail,
          quoted: finding.about ? { text: finding.about.text, from: finding.about.from } : null,
        });
      }
    }
    return { tags, none: tags.length === 0 ? (pack && pack.statement) || "" : null };
  }

  // What crosses the workspace's boundary (design 0020 §5), as codes the
  // page turns into words: the repository mount, the network, credentials
  // by name only, targets. Unknown stays unknown, never "no".
  function boundaryLines(status, credentials, targets) {
    const channels = (status && status.channels) || {};
    const repo = status && status.repo && status.repo.access ? status.repo.access : channels.repo;
    const running = Array.isArray(targets)
      ? targets.filter((target) => target && target.state && target.state !== "stopped").length
      : null;
    return [
      { key: "repo", value: repo === "rw" || repo === "ro" || repo === "none" ? repo : "unknown" },
      { key: "network", value: channels.network === "on" || channels.network === "off" ? channels.network : "unknown" },
      {
        key: "credentials",
        value: Array.isArray(credentials) ? (credentials.length > 0 ? "some" : "none") : "unknown",
        names: Array.isArray(credentials) ? credentials.slice() : [],
      },
      {
        key: "targets",
        value: running === null ? "unknown" : running > 0 ? "some" : "none",
        count: running === null ? 0 : running,
      },
    ];
  }

  // The last `limit` lines of a job's output, for the live block.
  function lastLines(text, limit) {
    const lines = String(text || "").split("\n");
    if (lines.length > 0 && lines[lines.length - 1] === "") lines.pop();
    return lines.slice(-limit).join("\n");
  }

  // Which files of a piece of evidence the page shows (design 0020 §6):
  // the last frame and the last serial log, by their numbers.
  function evidencePicks(files) {
    const paths = (Array.isArray(files) ? files : []).map((file) => String(file.path || ""));
    const number = (path) => {
      const found = path.match(/(\d+)(?:\.[a-z]+)?$/);
      return found ? Number(found[1]) : -1;
    };
    const last = (wanted) =>
      paths
        .filter(wanted)
        .sort((a, b) => a.split("/").length - b.split("/").length || a.localeCompare(b, "en", { numeric: true }) || number(a) - number(b))
        .pop() || null;
    return {
      frame: last((path) => /(^|\/)frames\//.test(path) && path.endsWith(".png")),
      serial: last((path) => /(^|\/)serial\//.test(path) && !path.endsWith(".png")),
    };
  }

  // The query the Evidence page sends (design 0020 §6). The image, check
  // and job filters come from an opened piece of evidence ("the same check",
  // ...), so they are whole digests and job numbers, never typed.
  const SINCE = { all: null, hour: "1h", day: "24h", week: "7d" };
  function evidenceQuery(filter) {
    const wanted = filter || {};
    const params = { limit: 50 };
    if (wanted.verdict && wanted.verdict !== "all") params.verdict = wanted.verdict;
    if (wanted.workspace && wanted.workspace !== "all") params.workspace = wanted.workspace;
    const since = SINCE[wanted.since || "all"];
    if (since) params.since = since;
    for (const key of ["image", "check", "job"]) {
      if (typeof wanted[key] === "string" && wanted[key]) params[key] = wanted[key];
    }
    return params;
  }

  // What an opened manifest can narrow the list to: the same check (by its
  // digest), the same image (the first image or disk input), the same job.
  // The runtime wants at least 12 hex digits for the first two.
  function evidenceNarrowing(manifest) {
    const inputs = (manifest && manifest.inputs) || {};
    const digest = (text) => (typeof text === "string" && /^[0-9a-f]{12,}$/i.test(text) ? text.toLowerCase() : null);
    const image = (Array.isArray(inputs.files) ? inputs.files : []).find((file) => file.role === "image" || file.role === "disk");
    return {
      check: digest(inputs.check_sha256),
      image: image ? digest(image.sha256) : null,
      job: manifest && typeof manifest.job === "string" && manifest.job ? manifest.job : null,
    };
  }

  const shown = (value) => (typeof value === "string" ? value : JSON.stringify(value));

  // A job's result drawn as a table (design 0020 §6): a matrix's cells or a
  // bisection's steps, in the job's own order. `null` for anything else.
  function jobTable(status, currentId) {
    const result = status && status.result;
    if (!result || typeof result !== "object") return null;
    const current = (evidence) => Boolean(currentId) && evidence === currentId;
    if (Array.isArray(result.cells) && result.cells.length > 0) {
      const columns = [];
      for (const cell of result.cells) {
        for (const setting of cell.settings || []) {
          const key = `${setting.target}.${setting.field}`;
          if (!columns.includes(key)) columns.push(key);
        }
      }
      return {
        kind: "matrix",
        verdict: result.verdict,
        columns,
        rows: result.cells.map((cell) => {
          const values = new Map((cell.settings || []).map((setting) => [`${setting.target}.${setting.field}`, shown(setting.value)]));
          return {
            cell: cell.cell,
            values: columns.map((key) => values.get(key) || ""),
            verdict: cell.verdict,
            note: cell.reason || null,
            notStarted: cell.not_started || null,
            evidence: cell.evidence || null,
            current: current(cell.evidence),
          };
        }),
      };
    }
    if (Array.isArray(result.steps) && typeof result.status === "string") {
      return {
        kind: "bisect",
        status: result.status,
        firstBad: result.first_bad || null,
        lastGood: result.last_good || null,
        candidates: result.candidates,
        rows: result.steps.map((step) => ({
          commit: String(step.commit || "").slice(0, 12),
          subject: String(step.subject || ""),
          build: step.build_exit === null || step.build_exit === undefined ? null : step.build_exit,
          verdict: step.verdict || null,
          note: step.reason || null,
          cls: step.class,
          evidence: step.evidence || null,
          current: current(step.evidence),
        })),
      };
    }
    return null;
  }

  // `baseline.result` as the page shows it: every baseline check, every
  // deviation with its waiver, the overall result (design 0020 §6).
  function baselineTable(answer, currentId) {
    if (!answer || !Array.isArray(answer.checks)) return null;
    return {
      own: answer.own_verdict,
      overall: answer.overall,
      checks: answer.checks.map((check) => ({
        name: check.name,
        verdict: check.verdict,
        note: check.reason || null,
        evidence: check.evidence || null,
        current: Boolean(currentId) && check.evidence === currentId,
      })),
      deviations: (Array.isArray(answer.deviations) ? answer.deviations : []).map((deviation) => ({
        id: deviation.id,
        whole: deviation.step === 0,
        verdict: deviation.verdict,
        note: deviation.reason || null,
        waiver: deviation.waiver || null,
      })),
    };
  }

  /* ------------------------------------------------------ credentials */

  // The rules the runtime holds a registration to (M4 contract Q7, Q13),
  // checked as the user types so that the owner is not asked for a
  // registration the runtime would refuse anyway. The runtime checks again.
  const CREDENTIAL_NAME = /^[a-z][a-z0-9-]{0,31}$/;
  const CREDENTIAL_HOSTS_MAX = 16;
  const TOKEN_MIN_BYTES = 8;
  const VALUE_MAX_BYTES = 16 * 1024;

  function hostNameIsValid(name) {
    return (
      name.length > 0 &&
      name.length <= 253 &&
      name.split(".").every((label) => /^[a-z0-9-]{1,63}$/.test(label) && !label.startsWith("-") && !label.endsWith("-"))
    );
  }

  function hostIsValid(host) {
    const at = host.lastIndexOf(":");
    if (at < 0) return hostNameIsValid(host);
    const port = host.slice(at + 1);
    return hostNameIsValid(host.slice(0, at)) && /^[1-9][0-9]{0,4}$/.test(port) && Number(port) <= 65535;
  }

  function utf8Length(text) {
    return typeof TextEncoder === "function" ? new TextEncoder().encode(text).length : unescape(encodeURIComponent(text)).length;
  }

  // A draft from the form: the hosts split on commas and white space, each
  // once, in the order given; `problems` as codes the page turns into words.
  function credentialDraft(form, takenNames) {
    const name = String((form && form.name) || "").trim();
    const kind = form && form.kind === "ssh" ? "ssh" : "token";
    const hosts = [];
    for (const host of String((form && form.hosts) || "").split(/[\s,]+/)) {
      if (host && !hosts.includes(host)) hosts.push(host);
    }
    // A pasted key keeps its line breaks; a token is taken as typed.
    const value = kind === "ssh" ? String((form && form.value) || "").trim() + "\n" : String((form && form.value) || "");
    const problems = [];
    if (!CREDENTIAL_NAME.test(name)) problems.push({ code: "name" });
    else if (Array.isArray(takenNames) && takenNames.includes(name)) problems.push({ code: "taken" });
    if (hosts.length === 0) problems.push({ code: "hosts.none" });
    else if (hosts.length > CREDENTIAL_HOSTS_MAX) problems.push({ code: "hosts.many" });
    const bad = hosts.filter((host) => !hostIsValid(host));
    if (bad.length > 0) problems.push({ code: "hosts.bad", hosts: bad });
    if (value.trim() === "") problems.push({ code: "value.none" });
    else if (kind === "token") {
      const bytes = utf8Length(value);
      if (/\s/.test(value) || bytes < TOKEN_MIN_BYTES || bytes > VALUE_MAX_BYTES) problems.push({ code: "value.token" });
    } else if (!value.startsWith("-----BEGIN OPENSSH PRIVATE KEY-----") || utf8Length(value) > VALUE_MAX_BYTES) {
      problems.push({ code: "value.ssh" });
    }
    return { name, kind, hosts, value, problems };
  }

  // Which credential a held `credential.attach` asks for. The runtime writes
  // the sentence from the registered entry (design 0016 §3), so its pieces
  // are a name, a kind and host names, none with spaces or brackets.
  function credentialAsked(summary) {
    const found = /^attach credential ([a-z][a-z0-9-]*) \((token|ssh), for ([^()]+)\) to workspace ([a-z][a-z0-9-]*)$/.exec(String(summary || ""));
    return found ? { name: found[1], kind: found[2], hosts: found[3].split(", "), env: found[4] } : null;
  }

  // The names attached to one workspace, from `credential.list`; `null`
  // while that is not known (the page then says "unknown", never "none").
  function credentialsOn(list, env) {
    if (!Array.isArray(list)) return null;
    return list.filter((entry) => Array.isArray(entry.attached_to) && entry.attached_to.includes(env)).map((entry) => entry.name);
  }

  /* --------------------------------------- the native window (MV contract) */

  // The window of a workspace, from its status: `{known, open, fullscreen,
  // asOf}`, or null when the workspace has no display.
  function envWindow(status) {
    const display = status && status.display;
    if (!display || typeof display.window_known !== "boolean") return null;
    return {
      known: display.window_known,
      open: Boolean(display.window_open),
      fullscreen: Boolean(display.fullscreen),
      asOf: display.window_as_of || null,
    };
  }

  // The same from the `window` of a target's or an installation's status.
  function saidWindow(said) {
    return said ? { known: said.known === true, open: Boolean(said.open), fullscreen: Boolean(said.fullscreen), asOf: said.as_of || null } : null;
  }

  // What the page knows of a target from an answer of `target.status`:
  // `{env, name, backend, window, devices, forwards, suspend, at}`. Only a
  // peer target has a window, devices of its own (`targetDevices`), forwards
  // and something to say of suspending it.
  // When it could not be read, what was known stays, with its window no
  // longer confirmed; `before` for another target counts for nothing.
  function targetKnown(before, env, name, answer, nowMs) {
    const data = answer && answer.ok === true ? answer.data : null;
    if (data && typeof data.backend === "string") {
      const window = data.backend === "peer" ? saidWindow(data.window) : null;
      return { env, name, backend: data.backend, window, devices: targetDevices(data), forwards: Array.isArray(data.forwards) ? data.forwards : [], suspend: data.suspend || null, at: nowMs };
    }
    if (!before || before.env !== env || before.name !== name) return null;
    return before.window ? { ...before, window: { ...before.window, known: false } } : before;
  }

  // What a peer target was given for this start (design 0029): `network`,
  // whether it has a card at all ("ssh" or "none"); `outbound`, the card that
  // reaches out; `sound`. Null for a target that is emulated.
  function targetDevices(status) {
    if (!status || status.backend !== "peer") return null;
    const peer = status.peer || {};
    return { network: (peer.network && peer.network.mode) || null, outbound: peer.outbound === true, sound: peer.sound === true };
  }

  // Whether to read a target's status again. A peer target's window can be
  // closed in the window itself, and its forwards come and go, so it is read
  // on every turn; the backend of the others does not change under the page.
  const TARGET_FRESH_MS = 10000;
  function targetStale(known, env, name, nowMs) {
    if (!known || known.env !== env || known.name !== name) return true;
    return known.backend === "peer" || nowMs - known.at >= TARGET_FRESH_MS;
  }

  // The names of the machines with a window command on its way.
  function windowKey(env, name) {
    return name ? `${env}/${name}` : env;
  }

  // Take the turn of one machine: false when a command of its is still on
  // its way, so that a second click sends nothing.
  function windowBegin(sending, key) {
    if (sending.has(key)) return false;
    sending.add(key);
    return true;
  }

  // The window buttons of one machine, or null when there are none to offer:
  // the machine has no window, does not run, or the user is not in control.
  //   window:  from `envWindow` or `targetKnown`
  //   sending: the action on its way for this machine, or null
  //   busy:    something else is being done to the workspace
  // Each button is `{act, disabled, working}`. While the state is not
  // confirmed the buttons are the ones that fitted last, all disabled.
  function windowControls({ window, mine, running, sending, busy }) {
    if (!window || !mine || !running) return null;
    const acts = window.open ? ["raise", "close", window.fullscreen ? "leave_fullscreen" : "enter_fullscreen"] : ["open"];
    const disabled = !window.known || Boolean(sending) || Boolean(busy);
    return {
      known: window.known,
      asOf: window.known ? null : window.asOf,
      buttons: acts.map((act) => ({ act, disabled, working: act === sending })),
    };
  }

  // What a window button asks of the host.
  function windowRequest(act) {
    switch (act) {
      // Asked to open one that is open, the helper brings it to the front.
      case "open":
      case "raise":
        return { action: "open", fullscreen: null };
      case "enter_fullscreen":
        return { action: "open", fullscreen: true };
      case "leave_fullscreen":
        return { action: "open", fullscreen: false };
      case "close":
        return { action: "close", fullscreen: null };
      default:
        return null;
    }
  }

  // Whether clicks and keys on a target's picture go to the target (MV
  // contract 2.5 item 26): not while its window is open, or is being opened
  // or closed. When the state is not confirmed the last one heard decides;
  // the runtime refuses what does not fit.
  function screenTakesInput({ mine, running, window, sending }) {
    return Boolean(mine && running && !sending && !(window && window.open));
  }

  // What a History row of the window methods says besides who and where: the
  // runtime's own sentence, for what was done in the window or by the
  // system, as `{text}`; for a request from this page, whose summary only
  // names it, the target and what was asked, as `{name, act}`. Null for
  // every other row. What a person asked of an installation's window is read
  // by `installRecord`.
  function windowRecord(record) {
    if (!record || (record.method !== "env.window" && record.method !== "target.window" && record.method !== "install.window")) return null;
    const summary = String(record.summary || "").trim();
    if (!summary) return null;
    const asked = /^window: (?:(\S+) )?(open|close)(?: fullscreen (on|off))?$/.exec(summary);
    if (!asked || record.session === "ui:window" || record.session === "system") return { text: summary };
    const act = asked[3] ? (asked[3] === "on" ? "enter_fullscreen" : "leave_fullscreen") : asked[2];
    return { name: asked[1] || null, act };
  }

  /* ----------------------------------- ports opened on this Mac (0029) */

  // The forwards into one machine as the page lists them, the newest first.
  // `forwards` is what `env.status` or `target.status` carries: absent when
  // there are none.
  function forwardRows(forwards) {
    return (Array.isArray(forwards) ? forwards : [])
      .slice()
      .sort((a, b) => String(b.since || "").localeCompare(String(a.since || "")) || a.host_port - b.host_port)
      .map((one) => ({
        key: `${one.env}/${one.target || ""}:${one.host_port}`,
        address: `${one.host}:${one.host_port}`,
        hostPort: one.host_port,
        guestPort: one.guest_port,
        by: one.by === "user" ? "user" : "agent",
        since: one.since || null,
      }));
  }

  // Whether "Forward a port" is offered for a machine: `{enabled}`, or null
  // where a forward can never get in: an emulated target (it is inside the
  // workspace), a peer target without a network card, and one of which the
  // page does not know the sort. `target` is null for the workspace itself;
  // `known` is `{backend, devices}` of the target.
  function forwardOffer(view, target, known) {
    const ready = Boolean(view && view.list && view.list.state === "ready");
    if (!target) return { enabled: ready };
    if (!known || known.backend !== "peer" || !known.devices || known.devices.network === "none") return null;
    return { enabled: ready && target.state === "running" };
  }

  // What was typed for a new forward, as the two ports to ask for. Nothing in
  // `host` lets the system choose one; below 1024 the Mac wants privileges.
  // `problems`: [{field, code}] as for the forms that ask for paths.
  const PORT_MAX = 65535;
  const HOST_PORT_MIN = 1024;
  function forwardDraft(form) {
    const typed = (field) => String((form && form[field]) || "").normalize("NFKC").trim();
    const port = (text, least) => (/^[0-9]{1,5}$/.test(text) && Number(text) >= least && Number(text) <= PORT_MAX ? Number(text) : null);
    const problems = [];
    const guestPort = port(typed("guest"), 1);
    if (guestPort === null) problems.push({ field: "guest", code: typed("guest") ? "guest" : "empty" });
    const hostPort = typed("host") ? port(typed("host"), HOST_PORT_MIN) : null;
    if (typed("host") && hostPort === null) problems.push({ field: "host", code: "host" });
    return { problems, args: { guestPort, hostPort } };
  }

  // What a held `env.forward` or `target.forward` asks for, read from the
  // sentence the runtime writes (design 0029 §5): `address` is null when the
  // system is to choose the port, `target` when it is the workspace's own.
  // Its names have no spaces.
  function forwardAsked(summary) {
    const asked = /^open (?:(127\.0\.0\.1:[0-9]+)|a free port of 127\.0\.0\.1) on this (?:Mac|computer) to port ([0-9]+) of (?:target (\S+) of )?workspace (\S+)$/.exec(String(summary || ""));
    return asked ? { address: asked[1] || null, guestPort: Number(asked[2]), target: asked[3] || null, env: asked[4] } : null;
  }

  // Which target a held `target.up` wants to start with a card that reaches
  // out.
  function outboundAsked(summary) {
    const asked = /^start target (\S+) of workspace (\S+) with a network card that reaches out$/.exec(String(summary || ""));
    return asked ? { target: asked[1], env: asked[2] } : null;
  }

  // What a History row says of a forward: opened, closed on request, or
  // closed with its machine (`act`), and which (`ends`). Null for any other
  // row, and for one that does not read as expected.
  function forwardRecord(record) {
    if (!record || (record.method !== "env.forward" && record.method !== "target.forward")) return null;
    const said = /^forward: (add|remove|closed) (?:([a-z][a-z0-9-]*) )?127\.0\.0\.1:([0-9]+)(?: -> ([0-9]+))?/.exec(String(record.summary || ""));
    if (!said) return null;
    return { act: said[1] === "add" ? "open" : "close", target: said[2] || null, address: said[3] === "0" ? null : `127.0.0.1:${said[3]}`, guestPort: said[4] ? Number(said[4]) : null };
  }

  /* ------------------------ machines kept with their memory (0028) */

  // What is kept of a suspended machine, from the `suspend` of `env.status`
  // or `target.status`: `{since, bytes, resumable, reason}`, or null when it
  // is not suspended. `resumable` is false only when the runtime says so;
  // `reason` then says why.
  function keptMemory(suspend) {
    if (!suspend || suspend.suspended !== true) return null;
    return {
      since: suspend.since || null,
      bytes: typeof suspend.bytes === "number" ? suspend.bytes : null,
      resumable: suspend.resumable !== false,
      reason: suspend.reason || null,
    };
  }

  // The same for a workspace of the snapshot. Its row says that it is
  // suspended even while its status could not be read.
  function keptOf(view) {
    const kept = keptMemory(view && view.status && view.status.suspend);
    return kept || (view && view.list && view.list.suspended ? keptMemory({ suspended: true }) : null);
  }

  // Whether a workspace, running or not, is the user's. Only then can it or
  // one of its targets be suspended.
  const userHas = (view) => Boolean(view && view.list && (view.list.owner === "user" || view.list.owner === "agent_to_user"));

  // The state of a workspace as the page words it. A suspended one is
  // `stopped` for the runtime, and passes through `stopping` and `starting`.
  // `doing`: what the page is having done to it, or null.
  function machineState(view, doing) {
    const state = (view && view.list && view.list.state) || "stopped";
    if (doing === "suspend") return "suspending";
    if (doing === "resume") return "resuming";
    const word = { stopped: "suspended", stopping: "suspending", starting: "resuming" }[state];
    if (word && keptOf(view)) return word;
    return controlOf(view) === "frozen" ? "paused" : state;
  }

  // Whether the targets of a workspace have to be read: those of a stopped
  // one only while one of them may be suspended.
  function readsTargets(view) {
    const state = (view && view.list && view.list.state) || "stopped";
    if (state === "archived") return false;
    return !AT_REST.has(state) || Boolean(keptOf(view)) || userHas(view);
  }

  // The targets the page lists: all of a machine that runs or is suspended.
  // What ran in a stopped one went with it, except what is suspended.
  // `targets` is `target.list`, each with `kept` (`keptMemory`) beside it.
  function listedTargets(view, targets) {
    const all = Array.isArray(targets) ? targets : [];
    const state = (view && view.list && view.list.state) || "stopped";
    return AT_REST.has(state) && !keptOf(view) ? all.filter((target) => target.kept) : all;
  }

  // Whether "Suspend" is offered for a machine: `{enabled, reason}`, or null
  // where it never is: the machine does not run, the workspace has no
  // display, the target is emulated. `takeover`: it is possible once the user
  // has taken over. `known` is what
  // the target's status said (`targetKnown`). Not known counts as no: only
  // the running helper can say.
  function suspendOffer(view, target, known) {
    if (!view || !view.list || view.list.state !== "ready") return null;
    if (target ? target.state !== "running" || !known || known.backend !== "peer" : !(view.status && view.status.display)) return null;
    const said = target ? known.suspend : view.status.suspend;
    if (said && said.supported === true) return userHas(view) ? { enabled: true, reason: null } : { enabled: false, reason: null, takeover: true };
    return { enabled: false, reason: (said && said.reason) || null };
  }

  // Which machines an action goes through and in what order: the names of
  // targets, null for the workspace itself. The runtime takes one at a time:
  // a workspace is suspended after its peer targets and goes on before them.
  // `name`: only this target. A target that cannot go on here is left alone.
  function suspendSteps(action, name, targets) {
    if (name) return [name];
    const names = (wanted) => (Array.isArray(targets) ? targets : []).filter(wanted).map((target) => target.name);
    if (action === "suspend") return [...names((target) => target.peer && target.state === "running"), null];
    if (action === "resume") return [null, ...names((target) => target.kept && target.kept.resumable)];
    return [null];
  }

  // Go through the steps with `send(step)`, which gives an answer of the
  // host, and stop at the first that is refused. `done` is what went through
  // before that, each `{step, data}`; `failed` the step that did not, with
  // its `error`. `each(step)` is told of a step, and waited for, before it is
  // sent.
  async function runSteps(steps, send, each) {
    const done = [];
    for (const step of steps) {
      if (each) await each(step);
      const answer = await send(step);
      if (!answer || answer.ok !== true) return { done, failed: { step, error: (answer && answer.error) || null } };
      done.push({ step, data: answer.data || {} });
    }
    return { done, failed: null };
  }

  // The memory of the machines of these steps, in MiB: the most that is
  // written for them.
  function stepsMemory(steps, view, targets) {
    const own = (view && ((view.status && view.status.memory_mb) || (view.list && view.list.memory_mb))) || 0;
    const of = (name) => ((Array.isArray(targets) ? targets : []).find((target) => target.name === name) || {}).memory_mb || 0;
    return steps.reduce((sum, step) => sum + (step === null ? own : of(step)), 0);
  }

  // Whether a suspended target can go on now: "yes", or why not. "not_here":
  // something is no longer as it was; "suspended", "stopped", "busy": what
  // its workspace is, which has to run first.
  function resumeOffer(view, kept) {
    if (!kept || !kept.resumable) return "not_here";
    const state = (view && view.list && view.list.state) || "stopped";
    if (state === "ready") return "yes";
    if (state === "stopped" && keptOf(view)) return "suspended";
    return AT_REST.has(state) ? "stopped" : "busy";
  }

  // What a History row says of suspending a machine: `{act, target}`, or
  // null when it does not read as expected. The sentences are the runtime's,
  // in either language: those of a request after the target's name, those of
  // its own after "name: ". `act` with a dot: the memory went with what the
  // second half names.
  const SUSPEND_ROWS = [
    ["suspend", "挂起（连同内存）", "suspend with its memory"],
    ["resume", "继续运行", "resume"],
    ["discard", "丢弃挂起的内存", "discard the suspended memory"],
    ["dropped.stop", "挂起的内存丢弃了（停机）", "suspended memory dropped (stop)"],
    ["dropped.remove", "挂起的内存丢弃了（删除）", "suspended memory dropped (removal)"],
    ["dropped.restore", "挂起的内存丢弃了（恢复）", "suspended memory dropped (restore)"],
    ["dropped.reset", "挂起的内存丢弃了（重置）", "suspended memory dropped (reset)"],
    ["cut_short", "上一次挂起没有做完，存到一半的内存删掉了", "the last suspend did not finish; the half-written memory was removed"],
  ];
  function suspendRecord(record) {
    if (!record || (record.method !== "env.suspend" && record.method !== "target.suspend")) return null;
    const summary = String(record.summary || "").trim();
    for (const [act, ...sentences] of SUSPEND_ROWS) {
      for (const sentence of sentences) {
        if (!summary.endsWith(sentence)) continue;
        const lead = /^(?:suspend: )?(?:([a-z][a-z0-9-]*):? )?$/.exec(summary.slice(0, -sentence.length));
        if (lead) return { act, target: lead[1] || null };
      }
    }
    return null;
  }

  /* ------------- machines installed from a disc, local images (0031) */

  // The limits and defaults of the methods (methods/install.rs), so that a
  // form says what is wrong before anything is sent. `disk` is no default of
  // theirs, only what the form begins with.
  const INSTALL = { disk: 20, diskMax: 64, envDiskMax: 1024, disksMax: 4, cpus: 2, cpusMax: 8, memory: 4096, memoryMin: 512 };
  const INSTALL_NAME = /^[a-z][a-z0-9-]{0,31}$/;
  const GIB = 1024 ** 3;

  const plain = (text) => String(text === undefined || text === null ? "" : text).normalize("NFKC").trim();
  const wholeNumber = (text, least, most) => (/^[0-9]{1,9}$/.test(plain(text)) && Number(plain(text)) >= least && Number(plain(text)) <= most ? Number(plain(text)) : null);

  // A file as it is dropped or pasted: some programs give its address
  // ("file:///Users/me/a%20b.iso") in place of its path.
  function filePath(text) {
    const typed = String(text || "").trim();
    const address = /^file:\/\/(?:localhost)?(\/[^\r\n]*)/.exec(typed);
    if (!address) return typed;
    try {
      return decodeURIComponent(address[1]);
    } catch {
      return address[1];
    }
  }

  // The form for a new installation as the arguments of its command. Nothing
  // in `cpus` or `memory` leaves the choice to the runtime. `problems`:
  // [{field, code, least, most}] in the order of the fields.
  function installDraft(form, home) {
    const problems = [];
    const name = plain(form.name);
    if (!INSTALL_NAME.test(name)) problems.push({ field: "name", code: name ? "name" : "empty" });
    const iso = hostPath(filePath(form.iso), home);
    if (iso.problem) problems.push({ field: "iso", code: iso.problem });
    const number = (field, least, most, optional) => {
      if (optional && !plain(form[field])) return null;
      const value = wholeNumber(form[field], least, most);
      if (value === null) problems.push({ field, code: most === Infinity ? "least" : "between", least, most });
      return value;
    };
    const diskGb = number("disk", 1, INSTALL.diskMax);
    const cpus = number("cpus", 1, INSTALL.cpusMax, true);
    const memoryMb = number("memory", INSTALL.memoryMin, Infinity, true);
    return { problems, args: { name, iso: iso.path, diskGb, cpus, memoryMb } };
  }

  // The new size of a disk that is `bytes` long now (null: not known here,
  // and the runtime says so if it is not larger). `most` is in GiB.
  function growDraft(form, bytes, most) {
    const diskGb = wholeNumber(form.disk, 1, most);
    if (diskGb === null) return { problems: [{ field: "disk", code: "between", least: 1, most }], args: {} };
    if (typeof bytes === "number" && diskGb * GIB <= bytes) return { problems: [{ field: "disk", code: "larger" }], args: {} };
    return { problems: [], args: { diskGb } };
  }

  // A disk to add: an empty one, or a stick image, which is writable only
  // when that was chosen.
  function blankDraft(form) {
    const sizeGb = wholeNumber(form.size, 1, INSTALL.diskMax);
    return { problems: sizeGb === null ? [{ field: "size", code: "between", least: 1, most: INSTALL.diskMax }] : [], args: { sizeGb, image: null, readonly: null } };
  }
  function stickDraft(form, home) {
    const image = hostPath(filePath(form.image), home);
    return { problems: image.problem ? [{ field: "image", code: image.problem }] : [], args: { sizeGb: null, image: image.path, readonly: form.mode !== "rw" } };
  }

  // What can be done to an installation now. `act`: what the page is having
  // done to it, or null; one thing at a time, and nothing while it is being
  // made into an image. `finish` is "yes", or why not: "blank", an image has
  // the main disk only and an empty one is still there.
  function installActions(install, act) {
    const state = install.state;
    const disks = install.disks || [];
    const idle = state === "running" || state === "stopped";
    return {
      busy: Boolean(act) || !idle,
      stop: state === "running",
      start: state === "stopped",
      finish: !idle ? null : disks.some((disk) => disk.kind === "blank") ? "blank" : "yes",
      abandon: idle,
      disks: state === "stopped",
      attach: state === "stopped" && disks.length < INSTALL.disksMax,
    };
  }

  // How far the disk has been read for its checksum: `{done, total, percent}`,
  // null while that is not said (the machine is still shutting down).
  function installProgress(install) {
    const said = install && install.progress;
    if (!said || !(said.total_bytes > 0)) return null;
    const done = Math.min(said.done_bytes, said.total_bytes);
    return { done, total: said.total_bytes, percent: Math.floor((done / said.total_bytes) * 100) };
  }

  // A disk's size the way an installer inside the machine gives it, in powers
  // of ten: "21.5 GB", "737 MB".
  function decimalSize(bytes) {
    const size = Number(bytes) || 0;
    return size < 1e9 ? `${Math.round(size / 1e6)} MB` : `${(size / 1e9).toFixed(1)} GB`;
  }

  // The runtime begins what it says about a parameter with the parameter's
  // name. In a form that is the name of the field.
  function fieldNamed(message, labels) {
    return String(message || "").replace(/^([a-z][a-z_]*)(?=：|: )/, (name) => (Object.hasOwn(labels || {}, name) ? labels[name] : name));
  }

  // The page is drawn again when this changes; when a window was last heard
  // of changes with every read and is shown only while it is not confirmed.
  const installsKey = (known) => JSON.stringify(known, (key, value) => (key === "window" && value && value.known ? { ...value, as_of: null } : value));

  // The memory the installations take of the budget, for `machineBudget`:
  // one that is only beginning has its share already.
  function installMachines(installs, beginning) {
    const taking = (state, memory_mb) => ({ peer: true, state, memory_mb });
    return [...(installs || []).map((install) => taking(install.state, install.memory_mb)), ...(beginning || []).map((one) => taking("running", one.memory_mb))];
  }

  // The installations that were asked for and are not there yet: those the
  // runtime names (`said`), and those this page has just asked for (`acts`)
  // and the runtime has not named so far (`said` null).
  function installsBeginning(said, acts, installs) {
    const there = new Set((installs || []).map((install) => install.name));
    const named = (said || []).filter((one) => !there.has(one.name)).map((one) => ({ name: one.name, said: one }));
    for (const one of named) there.add(one.name);
    const asked = [...(acts || [])].filter(([key, act]) => act === "start" && !there.has(key)).map(([name]) => ({ name, said: null }));
    return [...named, ...asked];
  }

  // Whether "Grow the main disk" is offered for a machine: `{enabled, why}`,
  // null for a target (its disk is its definition's). `why`: "running" or
  // "suspended".
  function growOffer(view, target) {
    if (target || !view || !view.list) return null;
    if (keptOf(view)) return { enabled: false, why: "suspended" };
    const still = view.list.state === "stopped" || view.list.state === "failed";
    return still ? { enabled: true, why: null } : { enabled: false, why: "running" };
  }

  // The size of a workspace's main disk, null where the runtime has not said.
  function mainDiskOf(view) {
    const bytes = view && view.status && view.status.disk_bytes;
    return Number.isFinite(bytes) && bytes > 0 ? bytes : null;
  }

  // What its file takes on this computer; null where that is not said.
  function diskUseOf(view) {
    const bytes = view && view.status && view.status.disk_used_bytes;
    return mainDiskOf(view) !== null && Number.isFinite(bytes) ? bytes : null;
  }

  // The command in the runtime's note on a grown disk, to copy: what stands
  // between its first two backquotes.
  function notedCommand(note) {
    const found = /`([^`]+)`/.exec(String(note || ""));
    return found ? found[1] : null;
  }

  // What the question before quitting has to say. `title`: "one", "many",
  // "jobs", "install" or "finishing"; `stops`: workspaces or jobs are
  // stopped; `cuts`: these installation machines lose their power; `breaks`:
  // these are being made into an image, which is broken off.
  function quitSays(plan) {
    const names = (field) => (plan && Array.isArray(plan[field]) ? plan[field] : []);
    const envs = names("running_envs");
    const cuts = names("running_installs");
    const breaks = names("finishing_installs");
    const own = cuts.length > 0 || breaks.length > 0;
    const stops = envs.length > 0 || names("running_jobs").length > 0 || !own;
    return {
      title: envs.length > 1 ? "many" : envs.length === 1 ? "one" : cuts.length > 0 ? "install" : breaks.length > 0 ? "finishing" : "jobs",
      stops,
      cuts,
      breaks,
    };
  }

  // The place of a row that is about no workspace: an installation or a
  // local image, by the mark the runtime puts before its name.
  function markedPlace(target) {
    const found = /^(install|image):([a-z][a-z0-9-]*)$/.exec(String(target || ""));
    return found ? { kind: found[1], name: found[2] } : null;
  }

  // What a row about an installation, a local image or a grown disk says,
  // from the runtime's sentences in either language: `{act, name, file, gb,
  // disk}`, or null when it does not read as expected.
  const INSTALL_ROWS = [
    ["start", "开始安装 {name}：安装盘 {file}，盘 {gb} GB", "start installing {name}: disc {file}, disk {gb} GB"],
    ["window_open", "打开安装 {name} 的窗口", "open the window of installation {name}"],
    ["window_full", "打开安装 {name} 的窗口并全屏", "open the window of installation {name}, full screen"],
    ["window_close", "收起安装 {name} 的窗口", "close the window of installation {name}"],
    ["cut", "给安装机 {name} 断电", "cut the power of installation machine {name}"],
    ["stop", "请安装机 {name} 关机", "ask installation machine {name} to shut down"],
    ["with_disc", "再起安装机 {name}，挂着安装盘", "start installation machine {name} again, with the disc"],
    ["without_disc", "再起安装机 {name}，不带安装盘", "start installation machine {name} again, without the disc"],
    ["stick_rw", "给安装机 {name} 挂上 U 盘镜像 {file}（可写）", "attach USB stick image {file} to installation machine {name} (writable)"],
    ["stick_ro", "给安装机 {name} 挂上 U 盘镜像 {file}（只读）", "attach USB stick image {file} to installation machine {name} (read-only)"],
    ["blank", "给安装机 {name} 加一块 {gb} GB 的空盘", "add an empty disk of {gb} GB to installation machine {name}"],
    ["detach", "从安装机 {name} 去掉盘 {disk}", "take disk {disk} away from installation machine {name}"],
    ["grow", "安装机 {name} 的主盘扩容到 {gb} GB", "grow the main disk of installation machine {name} to {gb} GB"],
    ["finish", "完成安装 {name}，存成本机镜像", "finish installation {name} as a local image"],
    ["abandon", "放弃安装 {name}，全部删掉", "give up installation {name} and delete it"],
    ["image_rm", "删除本机镜像 {name}", "delete local image {name}"],
    ["image_grow", "本机镜像 {name} 扩容到 {gb} GB", "grow local image {name} to {gb} GB"],
    ["env_grow", "工位主盘扩容到 {gb} GB", "workspace main disk grown to {gb} GB"],
  ];
  const ROW_PARTS = { name: "[a-z][a-z0-9-]*", file: ".+", gb: "[0-9]+", disk: "d[0-9]+" };
  // What came of it follows the sentence: the checksum of the image.
  const rowPattern = (sentence) =>
    new RegExp(`^${sentence.replace(/[.*+?^$()|[\]\\]/g, "\\$&").replace(/\{(\w+)\}/g, (whole, part) => `(?<${part}>${ROW_PARTS[part]})`)}(?:(?:，|, )sha256 [0-9a-f]+)?$`);
  const INSTALL_PATTERNS = INSTALL_ROWS.flatMap(([act, ...sentences]) => sentences.map((sentence) => ({ act, pattern: rowPattern(sentence) })));
  function installRecord(record) {
    if (!record || !(/^(install\.|image\.(rm|grow)$)/.test(record.method) || record.method === "env.grow")) return null;
    const summary = String(record.summary || "").trim();
    for (const { act, pattern } of INSTALL_PATTERNS) {
      const found = pattern.exec(summary);
      if (found) return { act, ...found.groups };
    }
    return null;
  }

  /* ------------------------------------------------- the target's screen */

  // The target whose screen the workspace page shows: the first running one
  // that has a display (design 0022 §3). When none is running, the one whose
  // picture is already on the page (`shown`, its name) stays, so that its
  // last picture can be shown as stopped. `targets` is `target.list`.
  function liveTarget(targets, shown) {
    const all = targets || [];
    return (
      all.find((target) => target.state === "running" && target.display) ||
      (shown ? all.find((target) => target.name === shown && target.display) : null) ||
      null
    );
  }

  // The workspace's own display (design 0024): the size of its picture now
  // (the size it started with where that is not said) when the workspace
  // has one and is not stopped, otherwise null. `view` is one station of
  // the snapshot. This says whether the page has a place for the picture;
  // whether a new one is read is `deskReads`.
  function deskState(view) {
    const status = view && view.status;
    return (status && status.state) || (view && view.list && view.list.state) || null;
  }

  function deskOf(view) {
    const display = view && view.status && view.status.display;
    const state = deskState(view);
    if (!display || !(display.width > 0) || !(display.height > 0)) return null;
    if (state === "stopped" || state === "failed" || state === "archived") return null;
    if (display.current_width > 0 && display.current_height > 0) {
      return { width: display.current_width, height: display.current_height };
    }
    return { width: display.width, height: display.height };
  }

  // Whether a new picture is read just now: only while the workspace is
  // starting or ready. Starting counts on purpose: the display gives
  // pictures a few seconds before the workspace is ready, and the page
  // shows it coming up. While it is being made, checkpointed or stopped,
  // the last picture stays and nothing is asked.
  function deskReads(view) {
    const state = deskState(view);
    return Boolean(deskOf(view)) && (state === "starting" || state === "ready");
  }

  // What one answer of `env_frame` makes of the picture on the page: the
  // new one, the old one with a newer time, or the old one untouched when
  // the answer is for another workspace or says no.
  function deskNext(shown, env, answer) {
    if (!answer || answer.ok !== true) return shown && shown.env === env ? shown : null;
    const data = answer.data || {};
    const frame = data.frame || {};
    if (!data.unchanged && data.png_base64) {
      return {
        env,
        digest: frame.digest,
        src: `data:image/png;base64,${data.png_base64}`,
        width: frame.width,
        height: frame.height,
        takenAt: frame.taken_at,
      };
    }
    if (shown && shown.env === env) return { ...shown, takenAt: frame.taken_at || shown.takenAt };
    return null;
  }

  const LIVE_NAMED_KEYS = {
    Enter: "enter",
    Escape: "esc",
    Tab: "tab",
    Backspace: "backspace",
    Delete: "del",
    Insert: "insert",
    Home: "home",
    End: "end",
    PageUp: "pgup",
    PageDown: "pgdn",
    ArrowUp: "up",
    ArrowDown: "down",
    ArrowLeft: "left",
    ArrowRight: "right",
  };

  // What a key press on the screen sends: `{ text }` for a character that is
  // simply typed, `{ key }` for a key name of `target.input`, or null for a
  // press that sends nothing (a modifier on its own, a Command shortcut of
  // the app, a character that is not on a US keyboard).
  function liveKey(event) {
    const key = String(event.key || "");
    if (event.metaKey) return null;
    if (["Shift", "Control", "Alt", "Meta", "CapsLock", "Dead", "Process", "Unidentified"].includes(key)) return null;
    const modifiers = (shift) => (event.ctrlKey ? "ctrl-" : "") + (event.altKey ? "alt-" : "") + (shift ? "shift-" : "");
    let named = LIVE_NAMED_KEYS[key] || null;
    if (!named && /^F([1-9]|1[0-2])$/.test(key)) named = key.toLowerCase();
    if (!named && key === " " && (event.ctrlKey || event.altKey)) named = "space";
    if (named) return { key: modifiers(event.shiftKey) + named };
    if (event.ctrlKey || event.altKey) {
      // With Option held, `key` is whatever the layout makes of it; the
      // physical key says which letter or digit was meant.
      const code = String(event.code || "");
      const base = /^Key[A-Z]$/.test(code)
        ? code.slice(3).toLowerCase()
        : /^Digit[0-9]$/.test(code)
          ? code.slice(5)
          : /^[a-zA-Z0-9]$/.test(key)
            ? key.toLowerCase()
            : null;
      return base ? { key: modifiers(event.shiftKey) + base } : null;
    }
    if (key.length === 1 && key >= " " && key <= "~") return { text: key };
    return null;
  }

  // The calls for a run of presses, in order: neighbouring characters go out
  // as one text, neighbouring key names as one list (at most 32 a call).
  function liveBatches(presses) {
    const calls = [];
    for (const press of presses || []) {
      const last = calls[calls.length - 1];
      if (press.text !== undefined) {
        if (last && last.text !== undefined && last.text.length < 200) last.text += press.text;
        else calls.push({ text: press.text });
      } else if (press.key !== undefined) {
        if (last && last.keys && last.keys.length < 32) last.keys.push(press.key);
        else calls.push({ keys: [press.key] });
      } else if (press.pointer !== undefined) {
        calls.push({ pointer: [press.pointer] });
      } else if (Array.isArray(press.pointers)) {
        calls.push({ pointer: press.pointers.slice() });
      }
    }
    return calls;
  }

  // The pixel of the target's screen under a point of the shown picture.
  function livePoint(px, py, shownW, shownH, frameW, frameH) {
    if (!(shownW > 0) || !(shownH > 0) || !(frameW > 0) || !(frameH > 0)) return null;
    const clamp = (value, size) => Math.max(0, Math.min(size - 1, Math.floor(value)));
    return { x: clamp((px * frameW) / shownW, frameW), y: clamp((py * frameH) / shownH, frameH) };
  }

  // Lines to scroll for a wheel event: its direction, a few lines at most.
  function liveScroll(deltaY) {
    if (!deltaY) return 0;
    const lines = Math.max(1, Math.min(5, Math.round(Math.abs(deltaY) / 40)));
    return deltaY > 0 ? lines : -lines;
  }

  // Whether a target has a fast path to its screen (design 0023). The
  // backend comes from `target.status`: only an emulated target, which runs
  // inside the workspace, has the remote display socket a peer target lacks.
  function liveFastPath(backend) {
    return backend === "emulated";
  }

  // Whether to open the fast path now. The cached backend only chooses what
  // the hint line says; the answer read right before opening decides.
  function liveFastOpen(_cachedBackend, liveBackend) {
    return liveBackend === "emulated";
  }

  // A failed opening belongs to one workspace and one target: the record
  // stays only while the page is showing that same target.
  function liveFastFailure(failure, env, name) {
    if (!failure || !env || !name) return null;
    return failure.env === env && failure.name === name ? failure : null;
  }

  // A drag on the slow path: presses and moves become a sequence of pointer
  // actions. Until the pointer has moved four screen pixels from where it
  // went down, nothing is sent and the release is still a click. From then
  // on the press goes out with the move to where the drag began, moves are
  // sent at most once every 50 ms with only the latest position waiting, and
  // the release goes out with the last move.
  const DRAG_MIN_PIXELS = 4;
  const DRAG_MIN_GAP_MS = 50;

  function liveDragButton(button) {
    if (button === 0) return "left";
    if (button === 1) return "middle";
    if (button === 2) return "right";
    return null;
  }

  function liveClickAction(spot, button) {
    return `click:${spot.x},${spot.y}${button === "left" ? "" : `,${button}`}`;
  }

  function liveDragStart(spot, button) {
    const name = liveDragButton(button);
    if (!spot || !name) return null;
    return {
      button: name,
      start: { x: spot.x, y: spot.y },
      last: { x: spot.x, y: spot.y },
      dragging: false,
      sentAt: null,
      pending: null,
    };
  }

  function liveDragMove(state, spot, nowMs) {
    if (!state || !spot) return { state, sends: [], waitMs: null };
    const moved = { ...state, last: { x: spot.x, y: spot.y } };
    if (!moved.dragging) {
      const distance = Math.hypot(spot.x - moved.start.x, spot.y - moved.start.y);
      if (distance < DRAG_MIN_PIXELS) {
        return { state: moved, sends: [], waitMs: null };
      }
      const started = {
        ...moved,
        dragging: true,
        sentAt: nowMs,
        pending: { x: spot.x, y: spot.y },
      };
      return {
        state: started,
        sends: [[`move:${moved.start.x},${moved.start.y}`, `press:${moved.button}`]],
        waitMs: DRAG_MIN_GAP_MS,
      };
    }
    const since = nowMs - moved.sentAt;
    if (since >= DRAG_MIN_GAP_MS) {
      return {
        state: { ...moved, sentAt: nowMs, pending: null },
        sends: [[`move:${spot.x},${spot.y}`]],
        waitMs: null,
      };
    }
    return {
      state: { ...moved, pending: { x: spot.x, y: spot.y } },
      sends: [],
      waitMs: DRAG_MIN_GAP_MS - since,
    };
  }

  function liveDragFlush(state, nowMs) {
    if (!state || !state.dragging || !state.pending) {
      return { state, sends: [], waitMs: null };
    }
    const since = nowMs - state.sentAt;
    if (since < DRAG_MIN_GAP_MS) {
      return { state, sends: [], waitMs: DRAG_MIN_GAP_MS - since };
    }
    const spot = state.pending;
    return {
      state: { ...state, sentAt: nowMs, pending: null },
      sends: [[`move:${spot.x},${spot.y}`]],
      waitMs: null,
    };
  }

  function liveDragEnd(state, spot) {
    if (!state) return { state: null, sends: [], waitMs: null };
    const at = spot ? { x: spot.x, y: spot.y } : state.last;
    if (!state.dragging) {
      const distance = Math.hypot(at.x - state.start.x, at.y - state.start.y);
      if (distance < DRAG_MIN_PIXELS) {
        return {
          state: null,
          sends: [[liveClickAction(at, state.button)]],
          waitMs: null,
        };
      }
      return {
        state: null,
        sends: [
          [`move:${state.start.x},${state.start.y}`, `press:${state.button}`],
          [`move:${at.x},${at.y}`, `release:${state.button}`],
        ],
        waitMs: null,
      };
    }
    return {
      state: null,
      sends: [[`move:${at.x},${at.y}`, `release:${state.button}`]],
      waitMs: null,
    };
  }

  // End a drag that will not finish normally (the fast path opened, the
  // page or station changed, the pointer was cancelled): a press that was
  // sent gets its release, one that was not sent sends nothing.
  function liveDragAbort(state, spot) {
    if (!state || !state.dragging) return { state: null, sends: [], waitMs: null };
    const at = spot ? { x: spot.x, y: spot.y } : state.last;
    return {
      state: null,
      sends: [[`move:${at.x},${at.y}`, `release:${state.button}`]],
      waitMs: null,
    };
  }

  // The fast path to a target's screen (design 0023 §4).

  // What the host answered when asked for the picture: 20 bytes of head
  // (little-endian), then the pixels of a piece or the reason of the end.
  // `null`: not an answer.
  function displayPacket(buffer) {
    if (!(buffer instanceof ArrayBuffer) || buffer.byteLength < 20) return null;
    const head = new DataView(buffer, 0, 20);
    const serial = head.getUint32(4, true);
    const kind = head.getUint8(0);
    if (kind === 0) return { kind: "same", serial };
    if (kind === 2) return { kind: "closed", reason: new TextDecoder().decode(new Uint8Array(buffer, 20)) };
    if (kind !== 1) return null;
    const piece = {
      kind: "piece",
      serial,
      full: head.getUint8(1) === 1,
      width: head.getUint16(8, true),
      height: head.getUint16(10, true),
      x: head.getUint16(12, true),
      y: head.getUint16(14, true),
      w: head.getUint16(16, true),
      h: head.getUint16(18, true),
    };
    if (buffer.byteLength !== 20 + piece.w * piece.h * 4) return null;
    if (piece.x + piece.w > piece.width || piece.y + piece.h > piece.height) return null;
    piece.pixels = new Uint8ClampedArray(buffer, 20, piece.w * piece.h * 4);
    return piece;
  }

  // A key going down or up, for the fast path: the physical key goes to
  // the target as it is. Nothing is sent while a command key is held, nor
  // the command keys themselves: those are this computer's. The answer is
  // what to send, in order (nothing: an empty list). `host` is the system of
  // this computer.
  function fastKeys(event, down, host) {
    const code = String(event.code || "");
    if (!code || code.startsWith("Meta") || code.startsWith("OS") || event.metaKey) return [];
    // A Mac reports the lock key as going down when the lock goes on and up
    // when it goes off; the target wants a whole press each time. Linux
    // reports it like any other key.
    if (code === "CapsLock" && host !== "linux") {
      return [
        { kind: "key", code, down: true },
        { kind: "key", code, down: false },
      ];
    }
    return [{ kind: "key", code, down: Boolean(down) }];
  }

  // The buttons a page says are held (1 left, 2 right, 4 middle), as the
  // host counts them (1 left, 2 middle, 4 right).
  function fastButtons(buttons) {
    const held = Number(buttons) || 0;
    return (held & 1) | (held & 2 ? 4 : 0) | (held & 4 ? 2 : 0);
  }

  // Add something the person did to the line that waits to be sent. A
  // pointer that only moved replaces the move before it: where it is now is
  // what matters.
  function fastQueue(queue, touch) {
    const last = queue[queue.length - 1];
    if (touch.kind === "pointer" && last && last.kind === "pointer" && last.buttons === touch.buttons) {
      queue[queue.length - 1] = touch;
    } else queue.push(touch);
    return queue;
  }

  /* --------------------------------------------- the machine's page (0030) */

  // Who is in control of a workspace and what state it is in, as one of the
  // marks every page uses: `agent`, `user`, `moving` (being handed to the
  // user), `frozen` (paused), `busy` (a step is under way), `suspended`,
  // `off`, `failed`.
  const AT_WORK = new Set(["creating", "starting", "stopping", "checkpointing"]);
  function controlOf(view) {
    const state = (view && view.list && view.list.state) || "stopped";
    if (state === "stopped" && keptOf(view)) return "suspended";
    if (state === "stopped" || state === "archived") return "off";
    if (state === "failed") return "failed";
    if (AT_WORK.has(state)) return "busy";
    if (view.status && view.status.helper && view.status.helper.paused) return "frozen";
    const owner = view.list.owner;
    if (owner === "user") return "user";
    return owner === "agent_to_user" ? "moving" : "agent";
  }

  // What a person can do to a workspace now. `primary` is the one action the
  // control strip carries: `takeover`, `handback`, `start` or null. `waits`
  // names the suspended ones among `targets`: until they go on or lose their
  // memory the runtime refuses a handback. A suspended workspace can only be
  // resumed (where its page has the picture) or stopped.
  function machineActions(view, targets) {
    const state = (view && view.list && view.list.state) || "stopped";
    const owner = view && view.list && view.list.owner;
    const ready = state === "ready";
    const mine = ready && (owner === "user" || owner === "agent_to_user");
    const handover = handoverView(view && view.status, mine);
    const kept = state === "stopped" ? keptOf(view) : null;
    return {
      primary: ready ? (mine ? "handback" : "takeover") : (state === "stopped" && !kept) || state === "failed" ? "start" : null,
      resume: Boolean(kept && kept.resumable),
      waits: mine ? (Array.isArray(targets) ? targets : []).filter((target) => target.kept).map((target) => target.name) : [],
      stop: ready || state === "failed" || Boolean(kept),
      terminal: mine,
      discard: mine && handover.discard ? handover.before : null,
      changes: ready && !mine ? handover.changes : null,
      before: handover.before,
    };
  }

  // Which of a workspace's machines the page shows: null for the workspace
  // itself, otherwise the name of a target. What the person picked wins
  // while it is there; otherwise the workspace when it has a display, and
  // otherwise the first running target that has one, so that the picture is
  // on the page whenever there is one.
  function shownMachine(view, targets, picked) {
    const all = Array.isArray(targets) ? targets : [];
    if (picked === "") return null;
    if (picked && all.some((target) => target.name === picked)) return picked;
    if (view && view.status && view.status.display) return null;
    const first = liveTarget(all, null);
    return first ? first.name : null;
  }

  // The machines of a workspace for the switch: itself, then its targets.
  // None when there is nothing to choose between.
  function machineChoices(env, targets) {
    const all = Array.isArray(targets) ? targets : [];
    if (all.length === 0) return [];
    return [
      { name: null, label: env, running: true },
      ...all.map((target) => ({ name: target.name, label: `${env} / ${target.name}`, running: target.state === "running" })),
    ];
  }

  // The verdict the page puts on top: that of the newest evidence. A job can
  // give several (the cells of a matrix, the checks of a baseline); then the
  // worst of them counts, because the job as a whole did not do better, and
  // `of` says how many there were.
  const WORST = { fail: 0, inconclusive: 1, pass: 2 };
  function latestVerdict(evidence) {
    const rows = (Array.isArray(evidence) ? evidence : []).filter((row) => row && row.verdict in WORST);
    let newest = null;
    for (const row of rows) {
      if (!newest || String(row.created_at).localeCompare(String(newest.created_at)) >= 0) newest = row;
    }
    if (!newest) return null;
    const together = newest.job ? rows.filter((row) => row.job === newest.job) : [newest];
    let worst = newest;
    for (const row of together) if (WORST[row.verdict] < WORST[worst.verdict]) worst = row;
    return { row: worst, verdict: worst.verdict, of: together.length, same: together.filter((row) => row.verdict === worst.verdict).length };
  }

  // The marks of trust on a checkpoint, in the order they are drawn: what
  // the user said, what a sealed verdict said, and, where neither spoke for
  // something the agent named itself, that it is only claimed.
  function trustMarks(node) {
    const marks = [];
    const review = nodeReview(node);
    if (review === "confirmed" || review === "rejected" || review === "waiting") marks.push(review);
    const verdict = nodeVerdict(node);
    if (verdict in WORST) marks.push(verdict);
    const named = node && (node.kind === "milestone" || (node.kind === "manual" && node.label));
    if (named && !(verdict in WORST) && review !== "confirmed" && review !== "rejected") marks.push("claimed");
    return marks;
  }

  // The checkpoint a history row made: the runtime writes it at the end of
  // the summary ("takeover: dev -> c11").
  function recordCheckpoint(record) {
    const found = / -> (c[0-9]+)$/.exec(String((record && record.summary) || ""));
    return found ? found[1] : null;
  }

  // What a history row is about, for the timeline and the filter of Records.
  function recordKind(record) {
    const method = String((record && record.method) || "");
    if (method === "env.takeover" || method === "env.handback") return "control";
    if (method === "env.window" || method === "target.window" || method === "install.window" || method === "target.input" || method === "target.display") return "control";
    if (/^(approval|review|gate|credential)\./.test(method) || method === "baseline.waive" || method === "check.confirm" || method === "evidence.sign") return "decision";
    if (method === "target.forward" || method === "target.suspend") return "machine"; // as those of the workspace
    if (method === "env.exec" || method === "env.run" || /^(target|job|check|claim|verify|bisect|net|evidence|image|checkpoint|state)\./.test(method)) return "command";
    return "machine";
  }

  // The rows of the operation record that belong on a machine's timeline:
  // what happened to the machine, not every command that ran in it.
  const TIMELINE_METHODS = new Set([
    "env.takeover", "env.handback", "env.window", "target.window", "env.restore", "env.reset", "env.up", "env.down",
    "env.suspend", "target.suspend", "env.forward", "target.forward", "env.grow", "credential.attach", "credential.detach", "check.confirm",
  ]);

  // Which target a row is about: its name, or null when it is about the
  // workspace, or does not say.
  function recordTarget(record) {
    if (!record || !String(record.method).startsWith("target.")) return null;
    const kept = suspendRecord(record);
    if (kept) return kept.target;
    const forward = forwardRecord(record);
    if (forward) return forward.target;
    const said = windowRecord(record);
    if (said && said.name) return said.name;
    const lead = said && said.text ? /^([a-z][a-z0-9-]*): /.exec(said.text) : null;
    return lead ? lead[1] : null;
  }

  // One machine's timeline, newest first: its checkpoints on their rails
  // (`tree`, drawn as `treeRows` draws the frontier), and between them the
  // sealed verdicts and what happened to the machine.
  //
  // Three things that happened at once are one row: an automatic checkpoint
  // and the verdict it was made for (`node` with `verdict`), a takeover or
  // handback and the checkpoint made for it (`node` with `record`).
  // Each row carries `lanes`, the rails that pass beside it.
  //
  // `target`: only what is about that target; it has no checkpoints of its
  // own in the tree.
  // `pairs` (from `verdictPairs`): a check run on the state before the work
  // and on the one after it is one row, at the place of the later verdict.
  function machineTimeline({ tree, env, evidence, history, target, all, pairs }) {
    const verdicts = (Array.isArray(evidence) ? evidence : []).filter((row) => row.verdict in WORST);
    const records = (Array.isArray(history) ? history : []).filter(
      (record) => record.target === env && record.result === "ok" && TIMELINE_METHODS.has(record.method),
    );
    const at = (row) => String(row.at);
    const newest = (a, b) => at(b).localeCompare(at(a)) || (b.order || 0) - (a.order || 0);

    if (target) {
      const rows = records
        .filter((record) => recordTarget(record) === target)
        .map((record) => ({ type: "event", key: `event:${record.seq}`, record, at: record.ts, order: record.seq, lanes: [] }))
        .sort(newest);
      return { rows, width: 0, partial: false, whole: true };
    }

    const layout = treeRows(tree, { all: Boolean(all), frontier: true });
    const byId = new Map(verdicts.map((row) => [row.id, row]));
    const usedEvidence = new Set();
    const pairOf = new Map();
    for (const pair of pairs || []) {
      if (!byId.has(pair.head.evidence)) continue;
      pairOf.set(pair.head.evidence, pair);
      usedEvidence.add(pair.base.evidence);
    }
    const usedRecords = new Set();
    const nodes = layout.rows.map((row) => {
      if (row.type === "gap") return { type: "gap", key: null, rails: row, lanes: row.through };
      const node = row.node;
      const out = { type: "node", key: `node:${node.id}`, node, rails: row, at: node.created_at, verdict: null, record: null, lanes: row.through };
      if (node.kind === "auto") {
        // The verdict the checkpoint was made for: its worst, as on top.
        const mine = (node.evidence || []).map((item) => byId.get(item.id)).filter(Boolean);
        const said = latestVerdict(mine);
        if (said) {
          out.verdict = said.row;
          out.pair = pairOf.get(said.row.id) || null;
          for (const item of mine) if (item.job === said.row.job) usedEvidence.add(item.id);
          usedEvidence.add(said.row.id);
        }
      } else if (node.kind === "handover" && node.workspace === env) {
        const record = records.find((one) => recordCheckpoint(one) === node.checkpoint && /takeover|handback/.test(one.method));
        if (record) {
          out.record = record;
          usedRecords.add(record.seq);
        }
      }
      return out;
    });
    nodes.forEach((row, index) => {
      if (row.type === "gap") row.key = `gap:${nodes[index - 1] ? nodes[index - 1].key : "top"}`;
    });

    // Verdicts of one job stand together as one row.
    const jobs = new Map();
    for (const row of verdicts) {
      if (usedEvidence.has(row.id)) continue;
      // A pair is a row of its own, whatever else its job found.
      const key = pairOf.has(row.id) ? `pair:${row.id}` : row.job || row.id;
      jobs.set(key, [...(jobs.get(key) || []), row]);
    }
    const events = [
      ...[...jobs.values()].map((rows) => {
        const said = latestVerdict(rows);
        return { type: "verdict", key: `evidence:${said.row.id}`, evidence: said.row, pair: pairOf.get(said.row.id) || null, of: said.of, same: said.same, at: said.row.created_at, order: 0 };
      }),
      ...records
        .filter((record) => !usedRecords.has(record.seq))
        .map((record) => ({ type: "event", key: `event:${record.seq}`, record, at: record.ts, order: record.seq })),
    ].sort(newest);

    // The checkpoints keep the order the rails were laid out in; an event
    // goes above the first checkpoint that is not newer than it.
    const rows = [];
    let next = 0;
    for (const row of nodes) {
      if (row.type === "node") {
        const rails = row.rails;
        const lanes = [...rails.through, ...rails.joins, ...(rails.up ? [rails.rail] : [])];
        while (next < events.length && at(events[next]).localeCompare(at(row)) > 0) rows.push({ ...events[next++], lanes });
      }
      rows.push(row);
    }
    while (next < events.length) rows.push({ ...events[next++], lanes: [] });
    return { rows, width: layout.width, partial: layout.drawn < layout.total, whole: layout.drawn >= layout.total };
  }

  // Whether a machine can be put back to a checkpoint from its page:
  // "yes", or why not. `env.restore` takes a workspace's own checkpoints.
  function restoreOffer(node, view) {
    const state = view && view.list && view.list.state;
    if (!node || !view || node.workspace !== view.list.name) return "other";
    if (state !== "ready" && state !== "stopped" && state !== "failed") return "busy";
    return "yes";
  }

  // What a confirmation has to say, as codes the page turns into words:
  // `effects` in the order they matter, and `undo`, whether and how it can
  // be taken back. Decided here so that nothing that ends or loses
  // something is asked without saying so.
  function confirmation(act, facts) {
    const known = facts || {};
    const effects = [];
    if (act === "restore") {
      effects.push(known.running ? "restart" : "disk_only", "disk_replaced");
      if (known.suspended) effects.push("memory_dropped");
      if (known.jobs > 0) effects.push("jobs_end");
      if (known.running && known.credentials > 0) effects.push("credentials_off");
      if (known.targets > 0 || known.kept > 0) effects.push("targets_lost");
      if (known.running && !known.mine) effects.push("agent_sees");
      effects.push("repo_stays");
      return { act, danger: true, effects, undo: known.mine ? "restore_mine" : "restore_agent" };
    }
    // `target`: the machine is a peer target, not the workspace. `kept`: how
    // many of the workspace's targets are suspended.
    if (act === "suspend") {
      return {
        act,
        danger: false,
        effects: ["memory_to_disk", "memory_back", "goes_on_later", known.target ? "ways_in_close" : "ways_in_and_credentials", known.target ? "no_handback_of_env" : "no_handback"],
        undo: "suspend",
      };
    }
    if (act === "drop_memory") {
      return { act, danger: true, effects: ["memory_lost", "stopped_as_kept", ...(known.kept > 0 ? ["kept_targets_stay"] : [])], undo: "none" };
    }
    if (act === "down" && known.suspended) {
      return { act, danger: true, effects: ["memory_dropped", "disk_as_kept", ...(known.kept > 0 ? ["targets_memory_dropped"] : [])], undo: "down_suspended" };
    }
    if (act === "down") {
      effects.push("processes_end");
      if (known.jobs > 0) effects.push("jobs_end");
      if (known.credentials > 0) effects.push("credentials_off");
      if (known.targets > 0) effects.push("targets_stop");
      if (known.kept > 0) effects.push("targets_memory_dropped");
      effects.push("disk_stays");
      return { act, danger: true, effects, undo: "down" };
    }
    if (act === "discard") {
      return { act, danger: true, effects: ["restart", "back_to_before", "processes_end", "repo_stays"], undo: "discard" };
    }
    if (act === "cancel") return { act, danger: true, effects: ["job_ends", "output_stays"], undo: "none" };
    if (act === "accept") return { act, danger: false, effects: ["accept_content", "accept_until_edited", "accept_counts"], undo: "accept" };
    if (act === "compare") return { act, danger: false, effects: ["two_machines", "machine_untouched"], undo: "compare" };
    if (act === "state_rm") return { act, danger: true, effects: ["state_gone", "state_replays_stay"], undo: "none" };
    // An installation machine (design 0031). `running`: it runs now;
    // `disc`: its last start was with the installer disc.
    if (act === "install_cut") return { act, danger: true, effects: ["power_cut", "install_disks_stay"], undo: "install_cut" };
    if (act === "install_finish") {
      return { act, danger: false, effects: [...(known.disc ? ["try_without_disc"] : []), ...(known.running ? ["power_off_first"] : []), "install_read_through", "install_becomes_image", "install_files_stay"], undo: "install_finish" };
    }
    if (act === "install_abandon") return { act, danger: true, effects: [...(known.running ? ["power_cut"] : []), "install_gone", "install_files_stay"], undo: "none" };
    if (act === "install_detach") return { act, danger: true, effects: ["blank_gone"], undo: "none" };
    if (act === "image_rm") return { act, danger: true, effects: ["image_gone", "image_copies_stay", "image_named_no_more"], undo: "none" };
    if (act === "attach") return { act, danger: false, effects: ["agent_uses", "until_stopped"], undo: "attach" };
    if (act === "credential_rm") {
      return { act, danger: true, effects: known.attached > 0 ? ["off_everywhere", "keychain"] : ["keychain"], undo: "none" };
    }
    return null;
  }

  // What an approval grants, to which machine and until when, as codes.
  // `until` is about what is granted; how long the request itself waits is
  // `leftMs` of the pending item. The network gate holds two things: a
  // workspace's network, and a peer target's card that reaches out
  // (`outbound`, design 0029 §3).
  const GRANTS = {
    network: { until: "stopped", back: "stop" },
    outbound: { until: "this_start", back: "stop_env" },
    forward: { until: "closed_with", back: "close" },
    credential: { until: "stopped_or_detached", back: "detach" },
    rm: { until: "forever", back: "none" },
    waiver: { until: "this_result", back: "none" },
    release: { until: "forever", back: "none" },
    evidence_sign: { until: "forever", back: "none" },
  };
  function grantOf(item) {
    return item.gate === "network" && item.method === "target.up" ? "outbound" : item.gate;
  }

  function approvalFacts(item) {
    const gate = item && grantOf(item);
    const grant = GRANTS[gate];
    if (!grant) return null;
    return { gate, env: item.env || null, ...grant };
  }

  // The running workspaces a credential can be attached to. The runtime
  // refuses one the user controls, and a second token for the same host;
  // `why` says so instead of a button that fails.
  function attachChoices(entry, stations, credentials) {
    const out = [];
    for (const view of Array.isArray(stations) ? stations : []) {
      const env = view.list.name;
      if (view.list.state !== "ready" || (entry.attached_to || []).includes(env)) continue;
      const clash =
        entry.kind === "token" &&
        (Array.isArray(credentials) ? credentials : []).find(
          (other) =>
            other.name !== entry.name &&
            other.kind === "token" &&
            (other.attached_to || []).includes(env) &&
            (other.hosts || []).some((host) => (entry.hosts || []).includes(host)),
        );
      const mine = view.list.owner === "user" || view.list.owner === "agent_to_user";
      out.push({ env, why: mine ? "user" : clash ? "host" : null, clash: clash ? clash.name : null });
    }
    return out;
  }

  /* --------------------------------------- claims and their evidence (0030) */

  // What a claim's `effect`, as the runtime computed it, is shown as: one of
  // the marks every page uses. An effect this page does not know is shown as
  // "no evidence" rather than as anything better.
  const EFFECT_MARKS = {
    caused: "caused",
    already_true: "already",
    refuted: "refuted",
    regressed: "regressed",
    no_evidence: "claimed",
    unconfirmed_check: "unconfirmed",
  };
  const effectMark = (effect) => EFFECT_MARKS[effect] || "claimed";

  const withdrawn = (claim) => Boolean(claim && (claim.withdrawn || claim.state === "withdrawn"));

  // The claims of a machine as the line above its items says them: how many,
  // and how many of each sort, the good news first and nothing at zero.
  // Counted from the claims themselves; `counts` stands in for a list that
  // was not read. Null when nothing was claimed.
  function claimsDigest(answer) {
    const claims = answer && Array.isArray(answer.claims) ? answer.claims.filter((claim) => !withdrawn(claim)) : null;
    const given = (answer && answer.counts) || {};
    const count = (effect) => (claims ? claims.filter((claim) => claim.effect === effect).length : given[effect] || 0);
    const parts = [
      { key: "confirmed", n: count("caused") + count("already_true") },
      { key: "refuted", n: count("refuted") },
      { key: "regressed", n: count("regressed") },
      { key: "unconfirmed", n: count("unconfirmed_check") },
    ];
    const known = parts.reduce((sum, part) => sum + part.n, 0);
    const total = claims ? claims.length : known + count("no_evidence");
    if (total === 0) return null;
    // Whatever is none of the above has no evidence, known word or not.
    parts.push({ key: "no_evidence", n: total - known });
    return { total, parts: parts.filter((part) => part.n > 0), bad: count("refuted") + count("regressed") > 0 };
  }

  // The claims in the order the table shows them: what does not hold first,
  // then what a person still has to look at, then what holds, and what was
  // withdrawn last. Within one sort the newest first.
  const CLAIM_ORDER = ["refuted", "regressed", "unconfirmed_check", "no_evidence", "caused", "already_true"];
  function claimRows(answer) {
    const place = (claim) => {
      if (withdrawn(claim)) return CLAIM_ORDER.length;
      const at = CLAIM_ORDER.indexOf(claim.effect);
      return at < 0 ? CLAIM_ORDER.indexOf("no_evidence") : at;
    };
    return (answer && Array.isArray(answer.claims) ? answer.claims : [])
      .slice()
      .sort((a, b) => place(a) - place(b) || String(b.at).localeCompare(String(a.at)))
      .map((claim) => ({ ...claim, withdrawn: withdrawn(claim), mark: withdrawn(claim) ? null : effectMark(claim.effect) }));
  }

  // The pairs of verdicts, one on the state before the work and one after
  // it, that the claims know of; two claims on one check share a pair.
  function verdictPairs(answer) {
    const pairs = new Map();
    for (const claim of claimRows(answer)) {
      const { head, baseline } = claim;
      if (claim.withdrawn || !head || !baseline || !head.evidence || !baseline.evidence || pairs.has(head.evidence)) continue;
      pairs.set(head.evidence, { claim: claim.id, base: baseline, head, check: claim.check, from: claim.base || null, effect: claim.effect, mark: claim.mark });
    }
    return [...pairs.values()];
  }

  // The same pairs as the runtime itself names them: `evidence.list` and
  // `evidence.get` say with `pair` which comparison or probe a verdict was
  // part of. `row` is {id, verdict, pair}, `other` the same of the other half
  // when it was read. A pair is one of two kinds:
  //   compare: `base` is the state before the work, `head` the one after it
  //   probe:   `base` is the run as it is, `head` the one with the defect
  // `mark` is null for a probe that came to nothing. A claim about the same
  // verdicts has the last word: the runtime does not count a comparison while
  // nobody has confirmed the check, and `effect` of a pair does not know that.
  const COMPARE_MARKS = { caused: "caused", already_true: "already", refuted: "refuted", regressed: "regressed" };
  function pairView(row, other, answer) {
    const pair = row && row.pair;
    if (!pair) return null;
    const mine = { evidence: row.id, result: row.verdict || null };
    const theirs = pair.other ? { evidence: pair.other, result: (other && other.verdict) || null } : null;
    const first = pair.role === "base" || pair.role === "control";
    const [base, head] = first ? [mine, theirs] : [theirs, mine];
    const check = row.check_file || (other && other.check_file) || null;
    if (pair.role === "control" || pair.role === "defect") {
      const sensitive = typeof pair.sensitive === "boolean" ? pair.sensitive : null;
      return { id: pair.id, kind: "probe", claim: null, base, head, check, from: null, effect: null, sensitive, mark: sensitive === null ? null : sensitive ? "sensitive" : "insensitive" };
    }
    const same = (one, side) => Boolean(one && side && one.evidence === side.evidence);
    const claim = claimRows(answer).find((one) => !one.withdrawn && same(one.head, head) && same(one.baseline, base)) || null;
    const effect = pair.effect || "inconclusive";
    return { id: pair.id, kind: "compare", claim: claim ? claim.id : null, base, head, check, from: claim ? claim.base || null : null, effect, sensitive: null, mark: claim && claim.mark !== "claimed" ? claim.mark : COMPARE_MARKS[effect] || "inconclusive" };
  }

  // Every pair among the verdicts of a machine: those the runtime names, and
  // those only a claim knows of (two verdicts made one by one).
  function evidencePairs(rows, answer) {
    const all = Array.isArray(rows) ? rows : [];
    const byId = new Map(all.map((row) => [row.id, row]));
    const pairs = new Map();
    for (const row of all) {
      if (!row.pair || !row.pair.other || (row.pair.role !== "head" && row.pair.role !== "defect")) continue;
      pairs.set(row.id, pairView(row, byId.get(row.pair.other), answer));
    }
    for (const pair of verdictPairs(answer)) if (!pairs.has(pair.head.evidence)) pairs.set(pair.head.evidence, { ...pair, id: null, kind: "compare", sensitive: null });
    return [...pairs.values()];
  }

  // The verdicts that say what the machine is like now. Not: the state before
  // the work, a run with a defect put in on purpose, and what a comparison or
  // probe left that is still running or never finished (`jobs`: which half it
  // was cannot be told).
  function stateVerdicts(rows, jobs) {
    const twofold = new Set((Array.isArray(jobs) ? jobs : []).filter((job) => /^verify\.(compare|probe)\b/.test(String(job.kind))).map((job) => job.job));
    return (Array.isArray(rows) ? rows : []).filter((row) => (row.pair ? row.pair.role !== "base" && row.pair.role !== "defect" : !twofold.has(row.job)));
  }

  // `env.tree` lists the evidence of a checkpoint without saying which was a
  // probe's run with the defect; the rows of `evidence.list` do.
  function markDefects(tree, rows) {
    const defects = new Set((Array.isArray(rows) ? rows : []).filter((row) => row.pair && row.pair.role === "defect").map((row) => row.id));
    if (!tree || defects.size === 0) return tree;
    const nodes = nodesOf(tree).map((node) => (Array.isArray(node.evidence) && node.evidence.some((item) => defects.has(item.id)) ? { ...node, evidence: node.evidence.map((item) => (defects.has(item.id) ? { ...item, defect: true } : item)) } : node));
    return { ...tree, nodes };
  }

  // The whole of a check file as a person reads it before accepting it: every
  // line, and when another content was accepted before, what was taken out and
  // put in. Nothing is left out: whoever accepts it accepts all of it.
  const DIFF_CELLS = 4000000;
  function checkLines(content, accepted) {
    const now = String(content === null || content === undefined ? "" : content).split("\n");
    if (typeof accepted !== "string") return now.map((text) => ({ op: "", text }));
    const old = accepted.split("\n");
    let start = 0;
    while (start < now.length && start < old.length && now[start] === old[start]) start += 1;
    let end = 0;
    while (end < now.length - start && end < old.length - start && now[now.length - 1 - end] === old[old.length - 1 - end]) end += 1;
    const a = old.slice(start, old.length - end);
    const b = now.slice(start, now.length - end);
    const keep = (text) => ({ op: "", text });
    const out = now.slice(0, start).map(keep);
    if (a.length * b.length > DIFF_CELLS) {
      out.push(...a.map((text) => ({ op: "-", text })), ...b.map((text) => ({ op: "+", text })));
    } else {
      // The longest common run of lines, from the end.
      const wide = b.length + 1;
      const best = new Uint32Array((a.length + 1) * wide);
      for (let i = a.length - 1; i >= 0; i -= 1) {
        for (let j = b.length - 1; j >= 0; j -= 1) best[i * wide + j] = a[i] === b[j] ? best[(i + 1) * wide + j + 1] + 1 : Math.max(best[(i + 1) * wide + j], best[i * wide + j + 1]);
      }
      let i = 0;
      let j = 0;
      while (i < a.length || j < b.length) {
        if (i < a.length && j < b.length && a[i] === b[j]) {
          out.push(keep(b[j]));
          i += 1;
          j += 1;
        } else if (j >= b.length || (i < a.length && best[(i + 1) * wide + j] >= best[i * wide + j + 1])) out.push({ op: "-", text: a[i++] });
        else out.push({ op: "+", text: b[j++] });
      }
    }
    return [...out, ...now.slice(now.length - end).map(keep)];
  }

  // A check file: whether a person accepted what is in it now. `status` is
  // the answer of `check.status`; a claim on the same check says the rest.
  function checkState(status, claims, path) {
    const claim = claimRows(claims).find((one) => one.check === path) || null;
    if (!status && !claim) return null;
    const confirmed = status ? Boolean(status.confirmed) : Boolean(claim.check_confirmed);
    return {
      confirmed,
      changed: Boolean(status && !confirmed && status.changed_since_confirmed),
      sha256: (status && status.sha256) || (claim && claim.check_sha256) || null,
      accepted: (status && status.confirmed_sha256) || null,
      acceptedAt: (status && status.confirmed_at) || null,
      sensitive: claim && typeof claim.sensitive === "boolean" ? claim.sensitive : null,
      // Only a file that was read can be accepted, and only once.
      accept: Boolean(status && status.sha256 && !confirmed),
    };
  }

  // Whether an answer means that the app has no such command, as opposed to
  // one that failed: the page then shows nothing about it and does not ask
  // again.
  function commandMissing(error) {
    const text = typeof error === "string" ? error : (error && error.message) || "";
    return Boolean((error && error.code === "SYSEMBLE_UNKNOWN_METHOD") || /command .* not found|unknown command|not allowed by ACL/i.test(text));
  }

  /* ------------------------------------------------- the memory budget (0030) */

  // The size `env.up` gives a machine when nothing else is said.
  const DEFAULT_MACHINE_MB = 4096;

  // How much of the memory budget the machines take, and how many more of
  // the default size fit. The limits are in the first line of `summary`,
  // whose shape is fixed ("… 2 … 4 … 6144 / 9830 MiB"); no method gives them
  // as fields. The running peer targets take memory too and are not in that
  // sum, so they are added: `targets` holds one list per machine, null for
  // one that is not known. Null when the line does not read as expected.
  function machineBudget(text, targets) {
    const line = String(text || "").split("\n")[0];
    const found = /^\D*(\d+)\D+(\d+)\D+(\d+) \/ (\d+) MiB/.exec(line);
    if (!found) return null;
    const [count, most, workspaces, limit] = found.slice(1).map(Number);
    if (!(limit > 0)) return null;
    const lists = targets || [];
    const peers = lists.flat().reduce((sum, target) => sum + (target && target.peer && target.state === "running" ? target.memory_mb || 0 : 0), 0);
    const used = workspaces + peers;
    return {
      used,
      limit,
      count,
      most,
      share: Math.min(1, used / limit),
      room: Math.max(0, Math.min(most - count, Math.floor((limit - used) / DEFAULT_MACHINE_MB))),
      // What stands in the way of one more: a place, or memory.
      full: count >= most ? "count" : limit - used < DEFAULT_MACHINE_MB ? "memory" : null,
      size: DEFAULT_MACHINE_MB,
    };
  }

  /* ---------------------------------------------------- Records (0030) */

  const RECORD_KINDS = ["all", "verdict", "control", "decision", "machine", "command"];
  const RECORD_FILTER = { machine: "all", kind: "all", result: "all", since: "all", text: "", check: null, image: null, job: null };

  // The results there are to choose from for a kind: a verdict passes or
  // fails, an operation was done or was not.
  function resultChoices(kind) {
    const verdicts = ["pass", "fail", "inconclusive"];
    if (kind === "verdict") return ["all", ...verdicts];
    if (kind === "all") return ["all", ...verdicts, "done", "undone"];
    return ["all", "done", "undone"];
  }

  // Changing the kind keeps the result only where it still means something.
  function recordFilter(filter, change) {
    const next = { ...RECORD_FILTER, ...filter, ...change };
    if (!resultChoices(next.kind).includes(next.result)) next.result = "all";
    return next;
  }

  // What to ask the runtime for one page of Records: `evidence` for
  // `evidence.list`, `history` a list of `history.query` parameters; null
  // or empty where the filter leaves nothing of that sort. A decision on a
  // request is filed under its job, not its machine, so with a machine
  // chosen the decisions are asked for on their own and sorted out here.
  //
  // `before` is the reach of what was read already: the time to go on from
  // (`{evidence, history: [..]}`, null for a source read to its beginning).
  const RECORDS_PAGE = 100;
  function recordQueries(filter, before) {
    const wanted = recordFilter(filter, {});
    const since = SINCE[wanted.since];
    const narrowed = Boolean(wanted.check || wanted.image || wanted.job);
    const verdict = ["pass", "fail", "inconclusive"].includes(wanted.result);
    const page = (until) => ({ limit: RECORDS_PAGE, ...(since ? { since } : {}), ...(until ? { until } : {}) });
    let evidence = null;
    const on = (at) => !before || Boolean(at);
    if ((wanted.kind === "all" || wanted.kind === "verdict") && (wanted.result === "all" || verdict) && on(before && before.evidence)) {
      evidence = { ...evidenceQuery({ ...wanted, verdict: wanted.result, workspace: wanted.machine }), ...page(before && before.evidence) };
    }
    const history = [];
    if (wanted.kind !== "verdict" && !verdict && !narrowed) {
      const reach = (before && before.history) || [];
      const base = wanted.result === "all" ? {} : { result: wanted.result === "done" ? "ok" : "error" };
      const only = wanted.machine === "all" ? [base] : [{ ...base, env: wanted.machine }];
      if (wanted.machine !== "all" && (wanted.kind === "all" || wanted.kind === "decision")) only.push({ ...base, method: "approval.decide" });
      only.forEach((params, slot) => {
        if (on(reach[slot])) history.push({ slot, params: { ...page(reach[slot]), ...params } });
      });
    }
    return { evidence, history };
  }

  // How far back one answer reaches: the time of its oldest row, to go on
  // from there, or null when there is nothing older.
  function pageReach(rows, field, more) {
    if (!more || !rows || rows.length === 0) return null;
    return rows.reduce((least, row) => (String(row[field]) < least ? String(row[field]) : least), String(rows[0][field]));
  }

  // Rows of two reads put together: each once, in the order of `key`.
  function mergeRows(before, after, key) {
    const rows = new Map();
    for (const row of [...(before || []), ...(after || [])]) rows.set(row[key], row);
    return [...rows.values()];
  }

  // The list Records shows: evidence and operations as one, newest first.
  // Two sources read page by page reach back to different times; below the
  // latest of these the list would have holes, so it stops there until more
  // is loaded. `reach` is as `recordQueries` takes it.
  function recordRows({ evidence, history, reach, filter, endings, words }) {
    const wanted = recordFilter(filter, {});
    const floors = reach ? [reach.evidence, ...(reach.history || [])] : [];
    const floor = floors.filter(Boolean).sort().pop() || "";
    const text = String(wanted.text || "").trim().toLowerCase();
    const rows = [
      ...(evidence || []).map((row) => ({ type: "evidence", key: `evidence:${row.id}`, at: row.created_at, order: 1e15, machine: row.workspace, kind: "verdict", evidence: row })),
      ...(history || []).map((record) => ({ type: "record", key: `event:${record.seq}`, at: record.ts, order: record.seq, machine: recordPlace(record, endings || new Map()), kind: recordKind(record), record })),
    ].filter(
      (row) =>
        String(row.at) >= floor &&
        (wanted.kind === "all" || row.kind === wanted.kind) &&
        (wanted.machine === "all" || row.machine === wanted.machine) &&
        (!text || String(words ? words(row) : "").toLowerCase().includes(text)),
    );
    return rows.sort((a, b) => String(b.at).localeCompare(String(a.at)) || b.order - a.order);
  }

  /* ------------------------------------------- what a job left (0030) */

  // Why a job did not succeed and what it left, from `job.status`.
  function jobReport(status) {
    if (!status) return null;
    const started = ms(status.started_at) === null ? ms(status.created_at) : ms(status.started_at);
    const finished = ms(status.finished_at);
    return {
      state: status.state,
      active: status.state === "queued" || status.state === "running",
      exit: typeof status.exit_code === "number" ? status.exit_code : null,
      message: (status.error && status.error.message) || null,
      code: (status.error && status.error.code) || null,
      tookMs: started !== null && finished !== null ? Math.max(0, finished - started) : null,
      evidence: status.result && typeof status.result.evidence === "string" ? status.result.evidence : null,
    };
  }

  // The result of `env.diff` as the page shows it: groups that are not
  // empty, each line with its sign, and the parts that could not be read.
  function changesOf(result) {
    if (!result || !result.files) return null;
    const rows = (value) => (Array.isArray(value) ? value : []);
    const groups = [];
    const add = (key, lines) => {
      if (lines.length > 0) groups.push({ key, lines });
    };
    const files = result.files;
    add("files", [
      ...rows(files.added).map((item) => ({ sign: "+", text: item.path, note: item.kind === "dir" ? "dir" : null })),
      ...rows(files.removed).map((item) => ({ sign: "-", text: item.path, note: item.kind === "dir" ? "dir" : null })),
      ...rows(files.modified).map((item) => ({
        sign: "~",
        text: item.path,
        note: item.content_changed === false ? "attributes" : null,
        diff: item.diff ? rows(item.diff.lines).map((line) => ({ op: line.op, text: line.text })) : null,
      })),
    ]);
    const packages = result.packages || {};
    add("packages", [
      ...rows(packages.installed).map((item) => ({ sign: "+", text: `${item.name} ${item.version}` })),
      ...rows(packages.removed).map((item) => ({ sign: "-", text: `${item.name} ${item.version}` })),
      ...rows(packages.changed).map((item) => ({ sign: "~", text: `${item.name} ${item.from} → ${item.to}` })),
    ]);
    const services = result.services || {};
    add("services", [
      ...rows(services.enabled).map((item) => ({ sign: "+", text: item.unit })),
      ...rows(services.disabled).map((item) => ({ sign: "-", text: item.unit })),
    ]);
    const accounts = result.accounts || {};
    add("accounts", [
      ...[...rows(accounts.users_added), ...rows(accounts.groups_added)].map((item) => ({ sign: "+", text: item.name })),
      ...[...rows(accounts.users_removed), ...rows(accounts.groups_removed)].map((item) => ({ sign: "-", text: item.name })),
      ...[...rows(accounts.users_modified), ...rows(accounts.groups_modified)].map((item) => ({ sign: "~", text: item.name })),
    ]);
    const unread = [packages, services, accounts].filter((part) => part.status && part.status !== "ok" && part.detail).map((part) => part.detail);
    return { groups, unread: [...unread, ...rows(result.skipped)], total: groups.reduce((sum, group) => sum + group.lines.length, 0) };
  }

  // What came of a job that has more to say than how it ended: the result
  // of the evidence chain's jobs, under one word each. Null for any other
  // job, and for one that left no result.
  function jobOutcome(status) {
    const result = status && status.result;
    if (!result || typeof result !== "object") return null;
    const kind = String(status.kind || "").split(" ")[0];
    if (kind === "verify.compare") {
      const effect = result.effect || "inconclusive";
      const waits = (effect === "caused" || effect === "already_true") && result.check_confirmed === false;
      return { is: "pair", kind: "compare", claim: null, base: result.base || null, head: result.head || null, effect, mark: waits ? "unconfirmed" : COMPARE_MARKS[effect] || "inconclusive", check: result.check || null };
    }
    if (kind === "verify.probe") {
      const sensitive = typeof result.sensitive === "boolean" ? result.sensitive : null;
      const head = result.evidence ? { evidence: result.evidence, result: result.result || null } : null;
      return { is: "pair", kind: "probe", claim: null, base: result.control || null, head, sensitive, mark: sensitive === null ? null : sensitive ? "sensitive" : "insensitive", check: result.check || null, defect: result.defect || null, why: result.why || null };
    }
    if (kind === "verify.replay") return { is: "replay", ...replayView(result) };
    // A look at a disk by itself: its exit code says only what this does.
    if (kind === "audit.run") return { is: "audit", image: result.image || null, verdict: result.verdict || "inconclusive", detail: result.detail || null };
    if (kind === "evidence.sign") return { is: "signed", evidence: result.evidence, dir: result.dir, identity: result.identity, key: result.key_fingerprint, signature: result.signature, signers: result.signers, manifest: result.manifest_sha256 };
    if (kind === "image.export" || kind === "checkpoint.export") return { is: "file", file: result.file, bytes: result.bytes, manifest: result.manifest_sha256, state: result.state_sha256 || null, withheld: Array.isArray(result.withheld) ? result.withheld : [] };
    if (kind === "image.import") return { is: "image", image: result.image, disk: result.kind === "disk", dir: result.dir, again: Boolean(result.already_there) };
    if (kind === "checkpoint.import" && result.state) return { is: "state", state: result.state, again: Boolean(result.already_there) };
    return null;
  }

  // What a replay came to (`verify.replay`, and each of `replays` of
  // `state.list`). An outcome this page does not know is not a success.
  // `weak`: only names tie the bundle to the state. `ownList`: the signature
  // was checked against the list in the bundle, which anyone can write.
  function replayView(result) {
    const original = result.original || {};
    const signature = original.signature || {};
    const state = result.state || {};
    const first = result.first_difference || null;
    const say = (value) => (value === null || value === undefined ? "—" : typeof value === "string" ? value : JSON.stringify(value));
    return {
      outcome: result.outcome === "reproduced" || result.outcome === "differs" ? result.outcome : "incomplete",
      evidence: result.evidence || null,
      verdict: result.verdict || null,
      original: original.evidence || null,
      originalVerdict: original.verdict || null,
      state: state.id || null,
      tied: ["state_digest", "input_digests", "names"].includes(state.tied_by) ? state.tied_by : "other",
      weak: state.tied_by !== "state_digest" && state.tied_by !== "input_digests",
      signed: Boolean(signature.signed),
      signer: signature.signer || null,
      list: signature.signed ? (signature.signers === "given" ? "given" : "bundle") : "none",
      first: first ? { run: first.run || null, step: first.step || null, kind: first.kind || null, field: first.field, original: say(first.original), replayed: say(first.replayed), why: ["time", "hardware", "command"].includes(first.may_vary) ? first.may_vary : null } : null,
      environment: Array.isArray(result.environment_differences) ? result.environment_differences : [],
      at: result.at || null,
      job: result.job || null,
    };
  }

  /* ------------------------ what a step looked at (0035, 0036) */

  // A look at the machine from outside (`assert probe`): made by the checker
  // machine, not told by the machine itself. Null for a step without one; the
  // port assertion of check/v2 also has a `probe`, but from within a network.
  //   seen:  open, closed, no_answer, methods, let_in, or "other"
  //   how:   for closed: reset, unreachable (an ICMP rejection), or null
  //   typed: the SSH service takes something typed
  //   wanted: what the check expects, from the step as written
  const SEEN = ["open", "closed", "no_answer", "methods", "let_in"];
  function outsideLook(step) {
    const probe = step && step.probe;
    if (!probe || probe.from !== "checker") return null;
    const by = String(probe.by || "");
    const icmp = /^icmp_3_([0-9]+)$/.exec(by);
    const offered = Array.isArray(probe.offered) ? probe.offered : [];
    const asked = (step.params && step.params.probe) || {};
    return {
      wanted: asked.expect === "open" || asked.expect === "closed" ? asked.expect : asked.ssh_password ? "refused" : null,
      seen: SEEN.includes(probe.seen) ? probe.seen : "other",
      said: String(probe.seen),
      port: typeof probe.tcp === "number" ? probe.tcp : null,
      how: probe.seen !== "closed" ? null : icmp ? "unreachable" : by === "reset" ? "reset" : null,
      code: icmp ? Number(icmp[1]) : null,
      offered,
      typed: offered.some((name) => name === "password" || name === "keyboard-interactive"),
      ms: probe.elapsed_ms || 0,
      // Silence counted as closed, because the check says that it may.
      silent: probe.seen === "no_answer" && step.verdict === "pass",
    };
  }

  // A look at every TCP port of a machine, made by the runtime at the other
  // end of its network card (design 0038): `extra` are the open ones that the
  // check does not allow. Null for any other step.
  function everyPort(step) {
    const probe = step && step.probe;
    if (!probe || probe.seen !== "every_port" || !probe.ports) return null;
    const open = Array.isArray(probe.ports.open) ? probe.ports.open : [];
    const asked = (step.params && step.params.probe) || {};
    const allowed = Array.isArray(asked.tcp_only) ? asked.tcp_only : [];
    return {
      open,
      count: probe.ports.open_count || open.length,
      closed: probe.ports.closed || 0,
      silent: probe.ports.no_answer || 0,
      extra: open.filter((port) => !allowed.includes(port)),
      s: Math.ceil((probe.elapsed_ms || 0) / 1000),
    };
  }

  // The sentences the runtime puts on every inventory and on every look at a
  // disk; the page has them in both languages, and shows any other as it came.
  const SBOM_STATEMENT =
    "This is what the package manager of the running sealed copy reported. Files copied in by hand, the contents of containers and the packages of language package managers (pip, npm, cargo and the like) are not in it.";
  const statementKnown = (text) => text === SBOM_STATEMENT;
  const AUDIT_STATEMENT =
    "This is what was on the disk as it was handed in, not what a running system does: kernel parameters, listening ports and files made at boot are not in it. What a finding says can happen follows from the disk alone; whether something else in the running system prevents it, a security module for one, is not known. Finding nothing means nothing was found by the listed rules; it does not mean that the system is secure or meets a standard, and a reference only says that a rule has to do with it. A file system made to attack the machine that reads it could forge the result.";
  const auditStatementKnown = (text) => text === AUDIT_STATEMENT;

  // A look at a system's disk (design 0038), for the item of its step: how the
  // rules came out, and which did not hold. `rules` is what `audit.rules`
  // answered, for their titles; one it does not know keeps its own name. What
  // was found comes first, then what nobody could say, the worst of each first.
  const SEVERITIES = ["critical", "high", "medium", "low"];
  const AUDIT_STATES = ["found", "unanswered", "missed", "accepted"];
  function auditView(step, rules) {
    const record = step && step.audit;
    if (!record || !record.counts) return null;
    const known = new Map((Array.isArray(rules) ? rules : []).map((rule) => [rule.id, rule]));
    const lines = (Array.isArray(record.open) ? record.open : []).map((rule) => {
      const about = known.get(rule.id) || {};
      const accepted = rule.accepted || 0;
      const left = Math.max(0, (rule.count || 0) - accepted);
      const first = Array.isArray(rule.first) ? rule.first : [];
      return {
        id: String(rule.id),
        title: about.title || String(rule.id),
        why: about.why || null,
        severity: SEVERITIES.includes(rule.severity) ? rule.severity : "low",
        state:
          rule.outcome === "fail" ? (left > 0 ? "found" : "accepted")
          : rule.outcome === "not_answered" ? "unanswered"
          : "missed",
        // It passed over the defect planted for it: what it did not find says
        // nothing about this system.
        blind: rule.exam === "missed",
        planted: rule.planted || 1,
        noticed: rule.noticed || 0,
        n: left,
        accepted,
        first,
        more: Math.max(0, left - first.length),
      };
    });
    const rank = (line) => AUDIT_STATES.indexOf(line.state) * SEVERITIES.length + SEVERITIES.indexOf(line.severity);
    lines.sort((a, b) => rank(a) - rank(b));
    const counts = record.counts;
    const scap = record.openscap;
    return {
      declared: record.declared || null,
      pass: counts.pass || 0,
      fail: counts.fail || 0,
      unanswered: counts.not_answered || 0,
      na: counts.not_applicable || 0,
      lines,
      scap: scap && scap.counts ? { content: scap.content, profile: scap.profile, pass: scap.counts.pass || 0, fail: scap.counts.fail || 0 } : null,
      file: record.file || null,
      sha256: record.sha256 || null,
      statement: record.statement || "",
    };
  }

  // The software inventories of a verdict, one for each target that has one.
  // Of several executions the first counts, as for `evidence.sbom_diff`.
  function inventoriesOf(manifest) {
    const found = [];
    const runs = (manifest && Array.isArray(manifest.runs) && manifest.runs) || [];
    for (const step of (runs[0] && runs[0].steps) || []) {
      const target = step.target || null;
      if (step.sbom && !found.some((one) => one.target === target)) found.push({ target, record: step.sbom });
    }
    return found;
  }

  // Which inventories of a before/after pair can be compared: `ask` has the
  // `target` of each question, null when neither side has a choice. `half`:
  // something was taken on one side only, and nothing can be said of it.
  function inventoryPairs(base, head) {
    const before = inventoriesOf(base);
    const after = inventoriesOf(head);
    if (before.length === 1 && after.length === 1 && before[0].target === after[0].target) return { ask: [null], half: false };
    const names = before.map((one) => one.target).filter((name) => after.some((one) => one.target === name));
    return { ask: names, half: before.length > names.length || after.length > names.length };
  }

  // The answer of `evidence.sbom_diff` as groups of lines, each cut at `most`
  // with the number that is left out. A system can have thousands of packages.
  function inventoryDiff(result, most) {
    // What was exchanged and taken out first: it is easily lost under a long
    // list of what came in.
    const lines = {
      changed: (result.changed || []).map((item) => ({ sign: "~", text: `${item.name} ${item.from} → ${item.to}`, title: item.arch || null })),
      removed: (result.removed || []).map((item) => ({ sign: "-", text: `${item.name} ${item.version}`, title: item.purl })),
      added: (result.added || []).map((item) => ({ sign: "+", text: `${item.name} ${item.version}`, title: item.purl })),
    };
    const groups = Object.entries(lines)
      .filter(([, all]) => all.length > 0)
      .map(([key, all]) => ({ key, n: all.length, lines: all.slice(0, most), more: Math.max(0, all.length - most) }));
    return { groups, same: result.same || 0, statement: result.statement || null, base: result.base, head: result.head };
  }

  // The digest of the disk that was judged, when it was a workspace's own as
  // of a checkpoint; for any other verdict the checkpoint is only where the
  // judged files came from, and none is given.
  function judgedState(manifest) {
    const sha256 = manifest && manifest.machine && manifest.machine.checkpoint_sha256;
    if (!sha256) return null;
    const origin = manifest.origin || {};
    return { sha256, short: `${sha256.slice(0, 12)}…`, checkpoint: origin.checkpoint ? `${origin.workspace}:${origin.checkpoint}` : null };
  }

  /* ------------------------------------------ files on this Mac (0032, 0034) */

  // The person's own folder, as far as it can be told from the app's: where a
  // new file is proposed and what "~" stands for. Null when it cannot.
  function homeOf(path) {
    const found = /^(\/Users\/[^/]+|\/home\/[^/]+|\/root)(\/|$)/.exec(String(path || ""));
    return found ? found[1] : null;
  }

  // A path as a person types or pastes it. The runtime takes whole paths only.
  //   {path}, or {problem}: "empty", "relative", "dots", "odd", "ending"
  // `ending`: what the name has to end in (".pub").
  function hostPath(text, home, ending) {
    let path = String(text || "").trim();
    const quoted = /^(['"])(.*)\1$/.exec(path);
    if (quoted) path = quoted[2];
    if (!path) return { problem: "empty" };
    if (/[\u0000-\u001f\u007f]/.test(path)) return { problem: "odd" };
    if ((path === "~" || path.startsWith("~/")) && home) path = home + path.slice(1);
    if (!path.startsWith("/")) return { problem: "relative" };
    if (path.split("/").includes("..")) return { problem: "dots" };
    path = path.replace(/\/+/g, "/").replace(/(.)\/$/, "$1");
    if (path === "/") return { problem: "empty" };
    if (ending && !path.endsWith(ending)) return { problem: "ending" };
    return { path };
  }

  // The forms that ask for paths. Each gives the arguments of its command, or
  // `problems`: [{field, code}] in the order of the fields. `spec`: one entry
  // per path field, {ending, optional}.
  function pathDraft(form, spec, home) {
    const values = {};
    const problems = [];
    for (const [field, wanted] of Object.entries(spec)) {
      const text = String(form[field] || "").trim();
      if (!text && wanted.optional) {
        values[field] = null;
        continue;
      }
      const read = hostPath(text, home, wanted.ending);
      if (read.problem) problems.push({ field, code: read.problem });
      else values[field] = read.path;
    }
    return { values, problems };
  }

  const EXPORT_FORMATS = ["bundle", "junit", "sarif"];
  const REPORT_LANGS = ["zh", "en", "es"];
  function exportDraft(id, form, home) {
    const { values, problems } = pathDraft(form, { out: {} }, home);
    const format = EXPORT_FORMATS.includes(form.format) ? form.format : "bundle";
    // Only the bundle has a report, and with it a language.
    return { problems, args: { id, out: values.out, format, lang: format === "bundle" && REPORT_LANGS.includes(form.lang) ? form.lang : null } };
  }

  function signDraft(dir, form, home) {
    const { values, problems } = pathDraft(form, { key: { ending: ".pub" } }, home);
    const identity = String(form.identity || "").trim();
    if (identity.length > 200) problems.push({ field: "identity", code: "long" });
    return { problems, args: { dir, key: values.key, identity: identity || null } };
  }

  function replayDraft(form, home) {
    const { values, problems } = pathDraft(form, { bundle: {}, signers: { optional: true }, withheld: { optional: true } }, home);
    const stateId = String(form.stateId || "").trim();
    if (!/^rs-[0-9a-f]{12}$/.test(stateId)) problems.push({ field: "stateId", code: "state" });
    return { problems, args: { bundle: values.bundle, stateId, signers: values.signers, withheld: values.withheld } };
  }

  // An image by its reference, or a raw disk by its path; the disk needs a
  // name to go by on the other machine.
  const IMAGE_REF = /^[a-z0-9][a-z0-9._-]*:[0-9]+\.[0-9]+\.[0-9]+$/;
  function imageDraft(form, home) {
    const { values, problems } = pathDraft(form, { out: {} }, home);
    let image = String(form.image || "").trim();
    let name = null;
    if (/[/~]/.test(image)) {
      const read = hostPath(image, home);
      if (read.problem) problems.unshift({ field: "image", code: read.problem });
      else image = read.path;
      name = String(form.name || "").trim();
      if (!IMAGE_REF.test(name)) problems.push({ field: "name", code: "name" });
    } else if (!IMAGE_REF.test(image)) problems.unshift({ field: "image", code: image ? "image" : "empty" });
    return { problems, args: { image, out: values.out, name } };
  }

  // The workspace images this window knows of: the one the app installed and
  // the ones the machines use. No method lists the images.
  function knownImages(snap) {
    const refs = new Set();
    const image = snap && snap.setup && snap.setup.image;
    if (image && image.version && (image.status === "ready" || image.status === "installed")) refs.add(`sysemble-vm:${image.version}`);
    for (const view of (snap && snap.stations) || []) if (view.status && IMAGE_REF.test(view.status.image)) refs.add(view.status.image);
    return [...refs].sort();
  }

  // The machines that are on the network now, whatever the switch says: it
  // stops what is started from then on.
  function onTheNetwork(stations) {
    return (Array.isArray(stations) ? stations : [])
      .filter((view) => view.list && !["stopped", "failed", "archived"].includes(view.list.state) && view.status && view.status.channels && view.status.channels.network && view.status.channels.network !== "off")
      .map((view) => view.list.name);
  }

  /* ------------------------------------------------------ To do, Settings */

  // The order of the groups in To do: what stops everything first, then
  // what holds the agent up, then what the person holds, then what failed.
  const TODO_GROUPS = ["blocked", "claims", "decide", "held", "failed", "notice"];
  function todoGroups(items) {
    return TODO_GROUPS.map((group) => ({ group, items: items.filter((item) => item.group === group) })).filter((entry) => entry.items.length > 0);
  }

  // What to do about a health check that is not in order. `kind` is the
  // component's or the setup step's name. Codes the page has sentences for.
  function healthAdvice(check) {
    if (!check || check.ok) return null;
    if (check.kind === "helper" || check.kind === "guest_tool") return "reinstall";
    if (check.kind === "host") return "host";
    if (check.kind === "base_image" || check.kind === "image") return "image";
    if (check.kind === "cli") return "cli";
    if (check.kind === "skill") return "skill";
    if (check.kind === "error") return "station";
    return "restart";
  }

  // The commands of the palette that match what was typed: every word must
  // be somewhere in the label or its extra words; a label that starts with
  // the text comes first. Without text, evidence and other finds (`deep`)
  // stay out of the way.
  function paletteMatches(commands, query) {
    const text = String(query || "").trim().toLowerCase();
    if (!text) return commands.filter((command) => !command.deep);
    const words = text.split(/\s+/);
    const within = commands.filter((command) => {
      const all = `${command.label} ${command.also || ""}`.toLowerCase();
      return words.every((word) => all.includes(word));
    });
    const rank = (command) => (command.label.toLowerCase().startsWith(text) || String(command.also || "").toLowerCase().split(" ").includes(text) ? 0 : 1);
    return within.map((command, index) => ({ command, index })).sort((a, b) => rank(a.command) - rank(b.command) || a.index - b.index).map((entry) => entry.command);
  }

  // Views that were pages of their own and where they went.
  const MOVED_VIEWS = { tree: "stations", machines: "stations", evidence: "records", log: "records", todo: "inbox" };
  function viewOf(name) {
    const view = MOVED_VIEWS[name] || name;
    return ["inbox", "stations", "installs", "records", "settings", "builder"].includes(view) ? view : null;
  }

  const api = {
    controlOf,
    machineActions,
    shownMachine,
    machineChoices,
    latestVerdict,
    trustMarks,
    recordCheckpoint,
    recordKind,
    recordTarget,
    machineTimeline,
    restoreOffer,
    confirmation,
    approvalFacts,
    grantOf,
    forwardRows,
    forwardOffer,
    forwardDraft,
    forwardAsked,
    outboundAsked,
    forwardRecord,
    keptMemory,
    keptOf,
    userHas,
    machineState,
    readsTargets,
    listedTargets,
    suspendOffer,
    suspendSteps,
    runSteps,
    stepsMemory,
    resumeOffer,
    suspendRecord,
    attachChoices,
    RECORD_KINDS,
    RECORD_FILTER,
    RECORDS_PAGE,
    resultChoices,
    recordFilter,
    recordQueries,
    pageReach,
    mergeRows,
    recordRows,
    jobReport,
    changesOf,
    todoGroups,
    healthAdvice,
    paletteMatches,
    viewOf,
    effectMark,
    claimsDigest,
    claimRows,
    verdictPairs,
    pairView,
    evidencePairs,
    stateVerdicts,
    markDefects,
    checkLines,
    jobOutcome,
    replayView,
    outsideLook,
    everyPort,
    auditView,
    auditStatementKnown,
    statementKnown,
    inventoriesOf,
    inventoryPairs,
    inventoryDiff,
    judgedState,
    homeOf,
    hostPath,
    pathDraft,
    EXPORT_FORMATS,
    REPORT_LANGS,
    exportDraft,
    signDraft,
    replayDraft,
    imageDraft,
    knownImages,
    onTheNetwork,
    checkState,
    commandMissing,
    machineBudget,
    liveTarget,
    envWindow,
    targetKnown,
    targetDevices,
    targetStale,
    windowKey,
    windowBegin,
    windowControls,
    windowRequest,
    windowRecord,
    saidWindow,
    INSTALL,
    INSTALL_ROWS,
    filePath,
    installDraft,
    growDraft,
    blankDraft,
    stickDraft,
    installActions,
    installProgress,
    decimalSize,
    fieldNamed,
    installsKey,
    installMachines,
    installsBeginning,
    growOffer,
    mainDiskOf,
    diskUseOf,
    notedCommand,
    quitSays,
    markedPlace,
    installRecord,
    screenTakesInput,
    deskOf,
    deskReads,
    deskNext,
    liveKey,
    liveBatches,
    livePoint,
    liveScroll,
    liveFastPath,
    liveFastOpen,
    liveFastFailure,
    liveDragStart,
    liveDragMove,
    liveDragFlush,
    liveDragEnd,
    liveDragAbort,
    displayPacket,
    fastKeys,
    fastButtons,
    fastQueue,
    credentialAsked,
    credentialDraft,
    credentialsOn,
    hostIsValid,
    evidenceQuery,
    evidenceNarrowing,
    jobTable,
    baselineTable,
    evidencePicks,
    nodeReview,
    boundaryLines,
    lastLines,
    redrawKey,
    newestFirst,
    treeRows,
    nodeVerdict,
    treeOrder,
    TREE_DEPTH,
    pendingItems,
    heldEndings,
    handoverView,
    troubledJobs,
    recordPlace,
    recordDecision,
    pendingKey,
    afterDecision,
    ruleTags,
  };
  if (typeof module === "object" && module.exports) module.exports = api;
  else root.SysembleLogic = api;
})(typeof window === "undefined" ? globalThis : window);
