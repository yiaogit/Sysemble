// Decisions the main window makes that need no page to check: when to
// redraw, and in what order to list things.
//
// Loaded by index.html before app.js. The tests in ../ui-tests load the same
// file with Node, so nothing here may touch the document.
((root) => {
  "use strict";

  // Views whose text contains relative times ("12 min ago"). Only these are
  // redrawn when the minute changes; the others show no such text.
  const CLOCKED_VIEWS = new Set(["inbox", "stations", "tree", "log"]);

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
    return JSON.stringify([snapshot, view, lang, inboxIds, minute, view === "tree" ? trees || null : null]);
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
    const evidence = node && Array.isArray(node.evidence) ? node.evidence : [];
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
  const OWNER_GATES = new Set(["waiver", "release"]);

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

  // The workspace's own display (design 0024): its size when the workspace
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
  // what to send, in order (nothing: an empty list).
  function fastKeys(event, down) {
    const code = String(event.code || "");
    if (!code || code.startsWith("Meta") || code.startsWith("OS") || event.metaKey) return [];
    // This computer reports the lock key as going down when the lock goes
    // on and up when it goes off; the target wants a whole press each time.
    if (code === "CapsLock") {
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

  const api = {
    liveTarget,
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
