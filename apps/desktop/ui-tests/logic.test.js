// Run with: node --test apps/desktop/ui-tests/logic.test.js
"use strict";

const test = require("node:test");
const assert = require("node:assert/strict");
const { redrawKey, newestFirst, treeRows, nodeVerdict, treeOrder } = require("../ui/logic.js");

const MINUTE = 60000;
const base = {
  snapshot: { runtime: { ready: true }, stations: [], jobs: [] },
  view: "settings",
  lang: "zh",
  inboxIds: [],
  nowMs: 10 * MINUTE + 59000,
};
const key = (changes) => redrawKey({ ...base, ...changes });

test("the settings view is not redrawn because time passed", () => {
  // An open language or appearance menu must survive the minute turning over.
  assert.equal(key({}), key({ nowMs: base.nowMs + 2000 }));
  assert.equal(key({}), key({ nowMs: base.nowMs + 5 * 60 * MINUTE }));
  assert.equal(key({ view: "builder" }), key({ view: "builder", nowMs: base.nowMs + 2000 }));
});

test("views that show relative times are redrawn when the minute changes, and only then", () => {
  for (const view of ["inbox", "stations", "tree", "log"]) {
    const start = 10 * MINUTE;
    assert.equal(key({ view, nowMs: start }), key({ view, nowMs: start + 59999 }), view);
    assert.notEqual(key({ view, nowMs: start }), key({ view, nowMs: start + MINUTE }), view);
  }
});

test("a change in what is shown is always redrawn", () => {
  const changed = { runtime: { ready: false }, stations: [], jobs: [] };
  assert.notEqual(key({}), key({ snapshot: changed }));
  assert.notEqual(key({}), key({ view: "inbox" }));
  assert.notEqual(key({}), key({ lang: "en" }));
  // An entry can leave the to-do list with time alone (older than a day);
  // the badge in the sidebar has to follow even on the settings view.
  assert.notEqual(key({ inboxIds: ["job:a"] }), key({ inboxIds: [] }));
});

test("the same input gives the same key", () => {
  assert.equal(key({}), key({ snapshot: JSON.parse(JSON.stringify(base.snapshot)) }));
});

test("jobs are listed newest first, whatever order they arrive in", () => {
  const jobs = [
    { job: "jaaa", created_at: "2026-12-03T21:23:54.000Z" },
    { job: "jbbb", created_at: "2026-12-03T21:52:53.246Z" },
    { job: "jccc", created_at: "2026-12-03T17:14:11.046Z" },
    { job: "jddd", created_at: "2026-12-03T21:51:39.275Z" },
  ];
  const before = JSON.stringify(jobs);
  assert.deepEqual(
    newestFirst(jobs).map((job) => job.job),
    ["jbbb", "jddd", "jaaa", "jccc"],
  );
  assert.equal(JSON.stringify(jobs), before, "the input list is left as it was");
});

// The tests above check the decisions; these check that the page takes them.
// They read the page's source rather than run it, which is crude, but it
// catches the decision being dropped or the file not being loaded.
test("the page asks logic.js when to redraw and how to order jobs", () => {
  const fs = require("node:fs");
  const path = require("node:path");
  const ui = path.join(__dirname, "..", "ui");
  const app = fs.readFileSync(path.join(ui, "app.js"), "utf8");
  const page = fs.readFileSync(path.join(ui, "index.html"), "utf8");

  assert.equal(app.split("logic.redrawKey(").length - 1, 1, "render() builds its key in one place");
  // The to-do list takes its jobs, filtered and newest first, from
  // logic.troubledJobs (which orders them with newestFirst), in one place.
  assert.equal(app.split("logic.troubledJobs(").length - 1, 1, "the to-do list picks and orders jobs in one place");
  assert.equal(app.split("logic.newestFirst(").length - 1, 0, "no second ordering of jobs in app.js");
  assert.ok(!/Math\.floor\(now\.getTime\(\) \/ 60000\)/.test(app), "no second clock-based redraw rule in app.js");

  const logicAt = page.indexOf('<script src="logic.js">');
  const appAt = page.indexOf('<script src="app.js">');
  assert.ok(logicAt > 0 && appAt > logicAt, "index.html loads logic.js before app.js");
});

/* ------------------------------------------------------------------ tree */

// node("dev:c2", "dev:c1", 2): id, parent, minute it was made.
function node(id, parent, minute, extra) {
  return {
    id,
    workspace: id.split(":")[0],
    checkpoint: id.split(":")[1],
    parent: parent || null,
    kind: "manual",
    stage: null,
    label: null,
    created_at: new Date(Date.UTC(2026, 11, 5, 10, minute)).toISOString(),
    repo_commit: null,
    repo_dirty: null,
    evidence: [],
    current_of: [],
    ...(extra || {}),
  };
}

function chain(workspace, count, start) {
  const nodes = [];
  for (let n = 1; n <= count; n += 1) {
    nodes.push(node(`${workspace}:c${n}`, n > 1 ? `${workspace}:c${n - 1}` : null, (start || 0) + n));
  }
  return nodes;
}

const ids = (layout) => layout.rows.map((row) => (row.type === "node" ? row.node.id : `gap ${row.skipped}`));

test("an empty tree draws nothing", () => {
  for (const tree of [null, {}, { nodes: [] }]) {
    assert.deepEqual(treeRows(tree), { rows: [], width: 0, total: 0, drawn: 0 });
  }
});

test("a short line is drawn whole, newest first, on one rail", () => {
  const layout = treeRows({ nodes: chain("dev", 3) });
  assert.deepEqual(ids(layout), ["dev:c3", "dev:c2", "dev:c1"]);
  assert.equal(layout.width, 1);
  assert.deepEqual(
    layout.rows.map((row) => [row.rail, row.up, row.down]),
    [
      [0, false, true],
      [0, true, true],
      [0, true, false],
    ],
  );
  assert.equal(layout.total, 3);
  assert.equal(layout.drawn, 3);
});

test("a long line keeps its newest five and ends in a gap that counts the rest", () => {
  const layout = treeRows({ nodes: chain("dev", 9) });
  assert.deepEqual(ids(layout), ["dev:c9", "dev:c8", "dev:c7", "dev:c6", "dev:c5", "gap 4"]);
  // The oldest drawn one has ancestors, none of them kept: the rail goes on
  // into the gap and stops there.
  assert.equal(layout.rows[4].down, true);
  assert.equal(layout.rows[5].tail, true);
  assert.equal(layout.total, 9);
  assert.equal(layout.drawn, 5);
});

test("a line of exactly five has no gap", () => {
  const layout = treeRows({ nodes: chain("dev", 5) });
  assert.equal(layout.rows.length, 5);
  assert.equal(layout.rows[4].down, false);
});

test("the trees take part in the redraw decision only on the view that shows them", () => {
  const trees = { trees: [{ env: "dev", nodes: [], workspaces: [] }], left_out: 0, errors: [] };
  assert.equal(key({ view: "stations" }), key({ view: "stations", trees }));
  assert.notEqual(key({ view: "tree" }), key({ view: "tree", trees }));
  assert.equal(key({ view: "tree", trees }), key({ view: "tree", trees: JSON.parse(JSON.stringify(trees)) }));
});

test("everything is drawn when asked for all of it", () => {
  const layout = treeRows({ nodes: chain("dev", 9) }, { all: true });
  assert.equal(layout.rows.length, 9);
  assert.equal(layout.drawn, 9);
});

test("the checkpoint a workspace is on is kept, with a gap row counting what lies between", () => {
  const nodes = chain("dev", 9);
  nodes[1].current_of = ["dev"]; // restored to c2, nothing made since
  const layout = treeRows({ nodes });
  assert.deepEqual(ids(layout), ["dev:c9", "dev:c8", "dev:c7", "dev:c6", "dev:c5", "gap 2", "dev:c2", "gap 1"]);
  const gap = layout.rows[5];
  assert.equal(gap.rail, 0);
  assert.equal(gap.tail, false);
  assert.equal(layout.rows[4].down, true);
  assert.equal(layout.rows[6].up, true);
  // c1 lies beyond c2 and is not kept: one more gap, the last of the line.
  assert.equal(layout.rows.length, 8);
  assert.deepEqual(ids(layout).slice(-1), ["gap 1"]);
});

test("where two lines part is kept, and the second line gets its own rail until it joins", () => {
  // dev: c1 - c2 - c3 - c4 ; exp started from dev:c2 and made two of its own.
  const nodes = [
    ...chain("dev", 4),
    node("exp:c1", "dev:c2", 10),
    node("exp:c2", "exp:c1", 11),
  ];
  const layout = treeRows({ nodes });
  assert.deepEqual(ids(layout), ["exp:c2", "exp:c1", "dev:c4", "dev:c3", "dev:c2", "dev:c1"]);
  const row = Object.fromEntries(layout.rows.map((r) => [r.node.id, r]));
  assert.equal(row["exp:c2"].rail, 0);
  assert.equal(row["dev:c4"].rail, 1);
  assert.deepEqual(row["dev:c4"].through, [0]);
  // Both rails arrive at dev:c2: it sits on the first and the other ends here.
  assert.equal(row["dev:c2"].rail, 0);
  assert.deepEqual(row["dev:c2"].joins, [1]);
  assert.deepEqual(row["dev:c2"].through, []);
  assert.equal(row["dev:c1"].rail, 0);
  assert.equal(layout.width, 2);
});

test("a fork far above the drawn part is still drawn, so no line claims a parent it does not have", () => {
  // Two lines of eight each, parting at dev:c1.
  const nodes = [node("dev:c1", null, 0)];
  for (let n = 2; n <= 9; n += 1) nodes.push(node(`dev:c${n}`, `dev:c${n - 1}`, n));
  nodes.push(node("exp:c1", "dev:c1", 20));
  for (let n = 2; n <= 8; n += 1) nodes.push(node(`exp:c${n}`, `exp:c${n - 1}`, 20 + n));
  const layout = treeRows({ nodes });
  assert.deepEqual(ids(layout), [
    "exp:c8", "exp:c7", "exp:c6", "exp:c5", "exp:c4", "gap 3",
    "dev:c9", "dev:c8", "dev:c7", "dev:c6", "dev:c5", "gap 3",
    "dev:c1",
  ]);
  const last = layout.rows[layout.rows.length - 1];
  assert.equal(last.joins.length, 1);
  // The first gap row is passed by nothing; the second by the first rail.
  assert.deepEqual(layout.rows[5].through, []);
  assert.deepEqual(layout.rows[11].through, [0]);
  assert.equal(layout.total, 17);
  assert.equal(layout.drawn, 11);
});

test("a rail that ended is used again by a later line", () => {
  // Two unrelated roots in one answer (a forest): each takes rail 0 in turn.
  const layout = treeRows({ nodes: [...chain("a", 2, 0), ...chain("b", 2, 10)] });
  assert.deepEqual(ids(layout), ["b:c2", "b:c1", "a:c2", "a:c1"]);
  assert.deepEqual(layout.rows.map((row) => row.rail), [0, 0, 0, 0]);
  assert.equal(layout.width, 1);
});

test("a child is never drawn below its parent, whatever the clocks said", () => {
  // Same millisecond, and listed child first.
  const child = node("dev:c2", "dev:c1", 5);
  const parent = node("dev:c1", null, 5);
  assert.deepEqual(ids(treeRows({ nodes: [child, parent] })), ["dev:c2", "dev:c1"]);
  // A parent stamped later than its child.
  const late = node("dev:c1", null, 9);
  assert.deepEqual(ids(treeRows({ nodes: [child, late] })), ["dev:c2", "dev:c1"]);
});

test("damaged answers do not hang or throw: unknown parents, a node naming itself, a ring, a repeated id", () => {
  assert.deepEqual(ids(treeRows({ nodes: [node("dev:c2", "dev:gone", 1)] })), ["dev:c2"]);
  assert.deepEqual(ids(treeRows({ nodes: [node("dev:c1", "dev:c1", 1)] })), ["dev:c1"]);
  const ring = treeRows({ nodes: [node("a:c1", "a:c2", 1), node("a:c2", "a:c1", 2)] }, { all: true });
  assert.equal(ring.rows.filter((row) => row.type === "node").length, 2);
  const twice = treeRows({ nodes: [node("a:c1", null, 1), node("a:c1", null, 2)] });
  assert.equal(twice.total, 1);
});

test("a checkpoint shows the verdict of the latest evidence naming it", () => {
  assert.equal(nodeVerdict(node("a:c1", null, 1)), null);
  assert.equal(
    nodeVerdict(node("a:c1", null, 1, { evidence: [{ id: "e1", verdict: "fail" }, { id: "e4", verdict: "pass" }] })),
    "pass",
  );
  assert.equal(nodeVerdict(null), null);
});

test("trees with a workspace still alive come first, then the most recently touched; empty ones are left out", () => {
  const tree = (name, state, nodes) => ({ env: name, nodes, workspaces: [{ name, state, origin: null, position: null }] });
  const order = treeOrder([
    tree("old", "archived", chain("old", 1, 50)),
    tree("empty", "ready", []),
    tree("live", "ready", chain("live", 1, 1)),
    tree("older", "stopped", chain("older", 1, 20)),
  ]).map((entry) => entry.env);
  assert.deepEqual(order, ["live", "old", "older"]);
  assert.deepEqual(treeOrder(null), []);
});

// A small generator with a fixed seed: the same forests every run.
function forests(seed, count) {
  let state = seed;
  const next = (n) => {
    state = (Math.imul(state, 1103515245) + 12345) >>> 0;
    return state % n;
  };
  const out = [];
  for (let f = 0; f < count; f += 1) {
    const size = 1 + next(40);
    const nodes = [];
    for (let i = 0; i < size; i += 1) {
      // Mostly continue the newest line, sometimes branch off anywhere, sometimes start a new root.
      const roll = next(10);
      const parent = i === 0 || roll === 0 ? null : roll < 7 ? nodes[i - 1].id : nodes[next(i)].id;
      // Minutes repeat on purpose: equal timestamps must not break the order.
      const extra = next(9) === 0 ? { current_of: ["w"] } : {};
      nodes.push(node(`w:c${i + 1}`, parent, Math.floor(i / 2), extra));
    }
    out.push({ nodes });
  }
  return out;
}

test("on any forest: every drawn line leads to a real ancestor, and nothing is drawn twice or lost", () => {
  for (const tree of forests(20261205, 400)) {
    for (const all of [false, true]) {
      const layout = treeRows(tree, { all });
      const byId = new Map(tree.nodes.map((n) => [n.id, n]));
      const ancestors = (id) => {
        const seen = [];
        for (let at = byId.get(id).parent; at; at = byId.get(at).parent) seen.push(at);
        return seen;
      };
      const drawn = layout.rows.filter((row) => row.type === "node");
      const where = new Map(drawn.map((row, index) => [row.node.id, index]));
      assert.equal(where.size, drawn.length, "a checkpoint is drawn at most once");
      assert.equal(layout.drawn, drawn.length);
      assert.equal(layout.total, tree.nodes.length);
      if (all) assert.equal(drawn.length, tree.nodes.length);

      // Walk the rails the way the page draws them. `open[rail]` is the row
      // whose line is going down that rail and has not arrived yet.
      const open = new Map();
      let gaps = 0;
      for (const row of layout.rows) {
        assert.ok(row.rail < layout.width);
        for (const rail of row.through) assert.ok(open.has(rail), "a rail that passes by is one that is open");
        if (row.type === "gap") {
          gaps += row.skipped;
          assert.ok(open.has(row.rail), "a gap continues an open rail");
          if (row.tail) open.delete(row.rail);
          continue;
        }
        const arriving = [row.rail, ...row.joins].filter((rail) => open.has(rail));
        assert.equal(row.up, open.has(row.rail));
        assert.equal(arriving.length, (row.up ? 1 : 0) + row.joins.length, "every joining rail was open");
        for (const rail of arriving) {
          const child = open.get(rail);
          const line = ancestors(child.node.id);
          // The line from `child` lands on its nearest drawn ancestor, no other.
          const nearest = line.find((id) => where.has(id));
          assert.equal(nearest, row.node.id, `${child.node.id} is joined to ${row.node.id}`);
          open.delete(rail);
        }
        // Whoever is open on a rail that passes by is still open afterwards.
        if (row.down) open.set(row.rail, row);
        else assert.ok(!ancestors(row.node.id).some((id) => where.has(id)), "a line ends only where no drawn ancestor is left");
        assert.equal(row.through.length, [...open.keys()].filter((rail) => rail !== row.rail).length);
      }
      assert.equal(open.size, 0, "no rail is left hanging at the bottom");
      if (all) assert.equal(gaps, 0);
      // Kept without being asked: forks, positions, and five from every end.
      if (!all) {
        const kids = new Map();
        for (const n of tree.nodes) if (n.parent) kids.set(n.parent, (kids.get(n.parent) || 0) + 1);
        for (const n of tree.nodes) {
          if ((kids.get(n.id) || 0) >= 2 || n.current_of.length > 0 || !kids.has(n.id)) assert.ok(where.has(n.id), n.id);
        }
      }
    }
  }
});

/* ------------------------------------------------ M4: what waits for you */

const { pendingItems, pendingKey, afterDecision, ruleTags } = require("../ui/logic.js");

const pending = {
  approvals: [
    { job: "j2", gate: "waiver", env: "dev", summary: "waive a deviation", requested_at: "2026-12-07T10:05:00.000Z", expires_at: "2026-12-08T10:05:00.000Z" },
    { job: "j1", gate: "network", env: "web", summary: "start web with its network on", requested_at: "2026-12-07T10:00:00.000Z", expires_at: "2026-12-07T11:00:00.000Z" },
  ],
  reviews: [{ review: "r1", env: "dev", node: "c3", agent_note: "boots now", requested_at: "2026-12-07T09:00:00.000Z" }],
};
const now = Date.parse("2026-12-07T10:30:00.000Z");

test("approvals come first, oldest first, then requests to confirm", () => {
  const items = pendingItems(pending, now);
  assert.deepEqual(items.map((item) => item.id), ["approval:j1", "approval:j2", "review:r1"]);
  assert.equal(items[0].waitedMs, 30 * MINUTE);
  assert.equal(items[0].leftMs, 30 * MINUTE);
  // Only a waiver or a release asks the device owner.
  assert.deepEqual(items.map((item) => Boolean(item.needsOwner)), [false, true, false]);
  assert.equal(items[2].agentNote, "boots now");
  assert.deepEqual(pendingItems(null, now), []);
});

test("every decision can be made with the keyboard alone", () => {
  const items = pendingItems(pending, now);
  let state = { selected: 0, noting: false };
  const press = (key) => {
    const answer = pendingKey(items, state, key);
    state = answer.state;
    return answer.act;
  };
  assert.deepEqual(press("a"), { do: "approve", item: items[0] });
  // Deny: a note first, Enter sends, Escape takes it back.
  assert.equal(press("d"), null);
  assert.equal(state.noting, true);
  assert.equal(press("x"), null);
  assert.deepEqual(press("Enter"), { do: "deny", item: items[0] });
  assert.equal(state.noting, false);
  press("d");
  assert.equal(press("Escape"), null);
  assert.equal(state.noting, false);
  // Down to the request to confirm; approve does nothing there.
  press("ArrowDown");
  press("ArrowDown");
  press("ArrowDown");
  assert.equal(state.selected, 2);
  assert.equal(press("a"), null);
  assert.deepEqual(press("Enter"), { do: "open", item: items[2] });
  assert.deepEqual(press("c"), { do: "confirm", item: items[2] });
  press("r");
  assert.deepEqual(press("Enter"), { do: "reject", item: items[2] });
  // Nothing to choose from: no action, whatever the key.
  assert.equal(pendingKey([], { selected: 3 }, "a").act, null);
});

test("after a decision the next entry is selected", () => {
  const items = pendingItems(pending, now);
  const after = afterDecision(items, "approval:j2", 1);
  assert.deepEqual(after.items.map((item) => item.id), ["approval:j1", "review:r1"]);
  assert.equal(after.selected, 1);
  assert.equal(afterDecision(after.items, "review:r1", 1).selected, 0);
  assert.equal(afterDecision([items[0]], "approval:j1", 0).selected, 0);
});

test("the comparison page shows what hit, quoted text marked, never a verdict", () => {
  const pack = {
    rules: [
      { rule: "fewer-asserts", hit: true, hits: [{ detail: "1 assert, 2 before", about: { text: "checks/boot.yaml", from: "check_file" } }], not_compared: [] },
      { rule: "dirty-repo", hit: false, hits: [], not_compared: [{ detail: "not known", about: null }] },
    ],
    statement: "命中了 1 条规则：fewer-asserts",
  };
  const shown = ruleTags(pack);
  assert.equal(shown.none, null);
  assert.deepEqual(shown.tags, [
    { kind: "rule", rule: "fewer-asserts", detail: "1 assert, 2 before", quoted: { text: "checks/boot.yaml", from: "check_file" } },
  ]);
  const quiet = ruleTags({ rules: [], statement: "这些规则都没有命中，不代表没有问题" });
  assert.deepEqual(quiet.tags, []);
  assert.equal(quiet.none, "这些规则都没有命中，不代表没有问题");
});

const { boundaryLines, lastLines } = require("../ui/logic.js");

test("the boundary block says what crosses it, and unknown stays unknown", () => {
  const lines = boundaryLines(
    { channels: { repo: "rw", network: "off", credentials: "none" }, repo: { access: "ro" } },
    [],
    [{ name: "main", state: "running" }, { name: "web", state: "stopped" }],
  );
  assert.deepEqual(
    lines.map((line) => [line.key, line.value]),
    [["repo", "ro"], ["network", "off"], ["credentials", "none"], ["targets", "some"]],
  );
  assert.equal(lines[3].count, 1);
  const unknown = boundaryLines(null, null, null);
  assert.deepEqual(unknown.map((line) => line.value), ["unknown", "unknown", "unknown", "unknown"]);
  assert.deepEqual(boundaryLines({}, ["deploy-key"], [])[2], { key: "credentials", value: "some", names: ["deploy-key"] });
});

test("the live block keeps the last lines", () => {
  assert.equal(lastLines("a\nb\nc\n", 2), "b\nc");
  assert.equal(lastLines("", 5), "");
  assert.equal(lastLines("only", 5), "only");
});

const { evidencePicks } = require("../ui/logic.js");

test("the evidence page shows the last frame and the last serial log", () => {
  const picks = evidencePicks([
    { path: "manifest.json" },
    { path: "frames/2.png" },
    { path: "frames/10.png" },
    { path: "serial/boot-1" },
    { path: "serial/boot-2" },
    { path: "check.yaml" },
  ]);
  assert.deepEqual(picks, { frame: "frames/10.png", serial: "serial/boot-2" });
  const repeated = evidencePicks([{ path: "frames/run-1/3.png" }, { path: "frames/run-2/1.png" }, { path: "serial/run-2/boot-1" }]);
  assert.equal(repeated.frame, "frames/run-2/1.png");
  assert.equal(repeated.serial, "serial/run-2/boot-1");
  assert.deepEqual(evidencePicks([]), { frame: null, serial: null });
});

const { nodeReview } = require("../ui/logic.js");

test("the frontier keeps the end of each line and its nearest milestone", () => {
  const nodes = chain("dev", 9);
  nodes[2].kind = "milestone"; // dev:c3
  nodes[5].kind = "milestone"; // dev:c6
  // A branch from dev:c4.
  nodes.push(node("dev:c10", "dev:c4", 10));
  const layout = treeRows({ nodes }, { frontier: true });
  // dev:c9 (end) and dev:c6 (its milestone); dev:c10 (end) and dev:c3 (its
  // milestone); dev:c4 (where they part). Nothing else.
  assert.deepEqual(
    layout.rows.filter((row) => row.type === "node").map((row) => row.node.id).sort(),
    ["dev:c10", "dev:c3", "dev:c4", "dev:c6", "dev:c9"],
  );
  assert.equal(layout.drawn, 5);
  // The gaps say how much was folded.
  const folded = layout.rows.filter((row) => row.type === "gap").reduce((sum, row) => sum + row.skipped, 0);
  assert.equal(folded, layout.total - layout.drawn);
  // A node with a mark stays, and the mark reads apart from the verdict.
  nodes[1].review = { review: "r1", state: "confirmed", note: null, decided_at: "x" };
  const marked = treeRows({ nodes }, { frontier: true });
  assert.ok(marked.rows.some((row) => row.type === "node" && row.node.id === "dev:c2"));
  assert.equal(nodeReview(nodes[1]), "confirmed");
  assert.equal(nodeReview(nodes[0]), null);
  // `all` wins over `frontier`.
  assert.equal(treeRows({ nodes }, { frontier: true, all: true }).drawn, nodes.length);
});

const { evidenceQuery, evidenceNarrowing, jobTable, baselineTable } = require("../ui/logic.js");

test("the evidence query sends only what narrows the list", () => {
  assert.deepEqual(evidenceQuery({ verdict: "all", workspace: "all" }), { limit: 50 });
  assert.deepEqual(evidenceQuery({ verdict: "fail", workspace: "dev", since: "day", job: "jabcdefghij" }), {
    limit: 50,
    verdict: "fail",
    workspace: "dev",
    since: "24h",
    job: "jabcdefghij",
  });
  // An unknown time choice is no time filter; an empty hash is none.
  assert.deepEqual(evidenceQuery({ since: "year", check: "" }), { limit: 50 });
  assert.equal(evidenceQuery({ since: "hour" }).since, "1h");
  assert.equal(evidenceQuery({ since: "week" }).since, "7d");
});

test("an opened manifest narrows to its check, its image and its job", () => {
  const manifest = {
    job: "jabcdefghij",
    inputs: {
      check_sha256: "ABCDEF0123456789abcdef",
      files: [
        { path: "check.yaml", role: "check", sha256: "1111111111111111" },
        { path: "disk.img", role: "disk", sha256: "2222222222222222" },
        { path: "other.img", role: "image", sha256: "3333333333333333" },
      ],
    },
  };
  assert.deepEqual(evidenceNarrowing(manifest), { check: "abcdef0123456789abcdef", image: "2222222222222222", job: "jabcdefghij" });
  // Too short to be a prefix the runtime takes, or missing: nothing.
  assert.deepEqual(evidenceNarrowing({ inputs: { check_sha256: "abc", files: [] } }), { check: null, image: null, job: null });
  assert.deepEqual(evidenceNarrowing(null), { check: null, image: null, job: null });
});

test("a matrix's cells become rows with one column per setting", () => {
  const status = {
    result: {
      verdict: "fail",
      cells: [
        { cell: 1, settings: [{ target: "web", field: "memory_mb", value: 512 }], verdict: "pass", reason: null, evidence: "e4", not_started: null },
        {
          cell: 2,
          settings: [
            { target: "web", field: "memory_mb", value: 1024 },
            { target: "web", field: "image", value: "base" },
          ],
          verdict: "fail",
          reason: null,
          evidence: "e5",
          not_started: null,
        },
        { cell: 3, settings: [], verdict: "inconclusive", reason: "budget", evidence: null, not_started: "budget" },
      ],
    },
  };
  const table = jobTable(status, "e5");
  assert.equal(table.kind, "matrix");
  assert.deepEqual(table.columns, ["web.memory_mb", "web.image"]);
  assert.deepEqual(table.rows[0].values, ["512", ""]);
  assert.deepEqual(table.rows[1].values, ["1024", "base"]);
  assert.deepEqual(
    table.rows.map((row) => [row.cell, row.verdict, row.current, row.evidence, row.note, row.notStarted]),
    [
      [1, "pass", false, "e4", null, null],
      [2, "fail", true, "e5", null, null],
      [3, "inconclusive", false, null, "budget", "budget"],
    ],
  );
});

test("a bisection's steps become rows in the order they ran", () => {
  const status = {
    result: {
      status: "found",
      first_bad: "bbbbbbbbbbbbbbbbbbbb",
      last_good: "aaaaaaaaaaaaaaaaaaaa",
      candidates: 4,
      remaining: [],
      steps: [
        { commit: "cccccccccccccccccccc", subject: "mid", build_exit: 0, verdict: "pass", reason: null, class: "good", evidence: "e7" },
        { commit: "dddddddddddddddddddd", subject: "broken build", build_exit: 2, verdict: null, reason: null, class: "skipped", evidence: null },
        { commit: "bbbbbbbbbbbbbbbbbbbb", subject: "the bad one", build_exit: null, verdict: "fail", reason: null, class: "bad", evidence: "e8" },
      ],
    },
  };
  const table = jobTable(status, "e8");
  assert.equal(table.kind, "bisect");
  assert.equal(table.status, "found");
  assert.equal(table.firstBad, "bbbbbbbbbbbbbbbbbbbb");
  assert.deepEqual(
    table.rows.map((row) => [row.commit, row.build, row.verdict, row.cls, row.current]),
    [
      ["cccccccccccc", 0, "pass", "good", false],
      ["dddddddddddd", 2, null, "skipped", false],
      ["bbbbbbbbbbbb", null, "fail", "bad", true],
    ],
  );
  // A plain verdict's result is no table; neither is a missing job.
  assert.equal(jobTable({ result: { verdict: "pass", runs: [], cells: [] } }, "e1"), null);
  assert.equal(jobTable(null, "e1"), null);
});

test("a baseline's result lists every check, every deviation and its waiver", () => {
  const answer = {
    job: "jabcdefghij",
    own_verdict: "pass",
    overall: "fail",
    checks: [
      { name: "login", verdict: "pass", reason: null, evidence: "e2" },
      { name: "web", verdict: "inconclusive", reason: "baseline_target_missing", evidence: null },
    ],
    deviations: [
      { id: "web:0", check: "web", step: 0, verdict: "inconclusive", reason: "baseline_target_missing", waiver: null },
      { id: "login:2", check: "login", step: 2, verdict: "fail", reason: null, waiver: { reason: "known", note: "ok", approved_at: "2026-12-08T00:00:00Z" } },
    ],
  };
  const table = baselineTable(answer, "e2");
  assert.equal(table.own, "pass");
  assert.equal(table.overall, "fail");
  assert.deepEqual(table.checks.map((check) => [check.name, check.current, check.note]), [
    ["login", true, null],
    ["web", false, "baseline_target_missing"],
  ]);
  assert.deepEqual(table.deviations.map((deviation) => [deviation.id, deviation.whole, Boolean(deviation.waiver)]), [
    ["web:0", true, false],
    ["login:2", false, true],
  ]);
  assert.equal(baselineTable({}, "e2"), null);
});

const { credentialDraft, credentialsOn, hostIsValid } = require("../ui/logic.js");

test("host names are checked the way the runtime checks them", () => {
  for (const good of ["github.com", "git.example.test:8443", "localhost", "a-b.c1", "x:65535", "x:1"]) {
    assert.equal(hostIsValid(good), true, good);
  }
  for (const bad of ["GitHub.com", "-a.com", "a-.com", "a..com", "", "a:0", "a:08443", "a:65536", "a:", "https://github.com", "a b"]) {
    assert.equal(hostIsValid(bad), false, bad);
  }
});

test("a credential draft splits hosts and names each problem", () => {
  const draft = credentialDraft({ name: "gh", kind: "token", hosts: "github.com, git.example.test:8443\n github.com", value: "ghp_0123456789" });
  assert.deepEqual(draft.hosts, ["github.com", "git.example.test:8443"]);
  assert.deepEqual(draft.problems, []);
  assert.equal(draft.value, "ghp_0123456789");

  const codes = (form, taken) => credentialDraft(form, taken).problems.map((problem) => problem.code);
  assert.deepEqual(codes({ name: "GH", hosts: "github.com", value: "ghp_0123456789" }), ["name"]);
  assert.deepEqual(codes({ name: "gh", hosts: "github.com", value: "ghp_0123456789" }, ["gh"]), ["taken"]);
  assert.deepEqual(codes({ name: "gh", hosts: " , ", value: "ghp_0123456789" }), ["hosts.none"]);
  const many = Array.from({ length: 17 }, (_, n) => `h${n}.test`).join(",");
  assert.deepEqual(codes({ name: "gh", hosts: many, value: "ghp_0123456789" }), ["hosts.many"]);
  const bad = credentialDraft({ name: "gh", hosts: "github.com Bad.Host", value: "ghp_0123456789" }).problems;
  assert.deepEqual(bad, [{ code: "hosts.bad", hosts: ["Bad.Host"] }]);
  assert.deepEqual(codes({ name: "gh", hosts: "github.com", value: "" }), ["value.none"]);
  assert.deepEqual(codes({ name: "gh", hosts: "github.com", value: "short" }), ["value.token"]);
  assert.deepEqual(codes({ name: "gh", hosts: "github.com", value: "two words here" }), ["value.token"]);
  assert.deepEqual(codes({ name: "gh", kind: "ssh", hosts: "github.com", value: "ssh-ed25519 AAAA" }), ["value.ssh"]);
  const key = "-----BEGIN OPENSSH PRIVATE KEY-----\nb3BlbnNzaC1rZXktdjE=\n-----END OPENSSH PRIVATE KEY-----";
  const ssh = credentialDraft({ name: "deploy", kind: "ssh", hosts: "git.example.test", value: `\n${key}\n\n` });
  assert.deepEqual(ssh.problems, []);
  assert.equal(ssh.value, `${key}\n`);
});

test("the credentials on a workspace come from the list, and unknown stays unknown", () => {
  const list = [
    { name: "gh", attached_to: ["dev", "two"] },
    { name: "deploy", attached_to: [] },
    { name: "lab", attached_to: ["dev"] },
  ];
  assert.deepEqual(credentialsOn(list, "dev"), ["gh", "lab"]);
  assert.deepEqual(credentialsOn(list, "three"), []);
  assert.equal(credentialsOn(null, "dev"), null);
});

const { credentialAsked } = require("../ui/logic.js");

test("a held credential request names the credential the runtime found", () => {
  assert.deepEqual(credentialAsked("attach credential gh (token, for git.example.test:8443, github.com) to workspace dev"), {
    name: "gh",
    kind: "token",
    hosts: ["git.example.test:8443", "github.com"],
    env: "dev",
  });
  assert.deepEqual(credentialAsked("attach credential deploy (ssh, for git.example.test) to workspace web-2").kind, "ssh");
  for (const other of ["attach a credential to workspace dev", "start workspace dev with its network on", "", null, "attach credential gh (token, for a) to workspace dev; rm -rf"]) {
    assert.equal(credentialAsked(other), null, String(other));
  }
});

const { heldEndings, troubledJobs, recordPlace, recordDecision } = require("../ui/logic.js");

const HOUR = 60 * MINUTE;
const at = (ms) => new Date(ms).toISOString();
const ended = (job, state, env = "m4a-net", gate = "network") => ({
  job,
  gate,
  method: gate === "rm" ? "env.rm" : "env.up",
  env,
  summary: "s",
  requested_at: at(0),
  expires_at: at(24 * HOUR),
  state,
  decided_at: at(MINUTE),
  note: null,
  auth: null,
});

test("a request the user denied is not reported as a failed job; one that expired is, as expired", () => {
  const now = 2 * HOUR;
  const jobs = [
    { job: "j1", kind: "env.up", state: "failed", env: "m4a-net", created_at: at(HOUR) },
    { job: "j2", kind: "env.up", state: "failed", env: "m4a-net", created_at: at(HOUR + 1) },
    { job: "j3", kind: "env.rm", state: "failed", env: "dev", created_at: at(HOUR + 2) },
    { job: "j4", kind: "env.exec --detach", state: "failed", env: "dev", created_at: at(HOUR + 3) },
    { job: "j5", kind: "env.exec --detach", state: "interrupted", env: null, created_at: at(HOUR + 4) },
    { job: "j6", kind: "env.up", state: "succeeded", env: "dev", created_at: at(HOUR + 5) },
  ];
  const decided = [
    ended("j1", "denied"),
    ended("j2", "expired"),
    // Approved, then failed while it ran: a real failure.
    ended("j3", "approved", "dev", "rm"),
  ];
  const rows = troubledJobs(jobs, decided, now, 24 * HOUR);
  assert.deepEqual(
    rows.map((row) => [row.job.job, row.expired]),
    [
      ["j5", false],
      ["j4", false],
      ["j3", false],
      ["j2", true],
    ],
  );
  assert.equal(rows.find((row) => row.job.job === "j2").ending.state, "expired");
  assert.equal(rows.find((row) => row.job.job === "j4").ending, null);
  // Older than the window: not reported at all.
  assert.deepEqual(troubledJobs(jobs, decided, now + 48 * HOUR, 24 * HOUR), []);
  // No list of ended requests (an older runtime, or none yet): as before.
  assert.equal(troubledJobs(jobs, undefined, now, 24 * HOUR).length, 5);
  assert.deepEqual(troubledJobs(undefined, decided, now, 24 * HOUR), []);
});

test("a decision in the History is filed under its workspace and says which way it went", () => {
  const endings = heldEndings([
    ended("j1", "denied"),
    ended("j2", "approved", "dev", "rm"),
    ended("j3", "withdrawn"),
    // An older copy of the same job further down the list is ignored.
    ended("j1", "approved", "other"),
  ]);
  const decide = (target, result = "ok") => ({ method: "approval.decide", target, result, actor: "user" });
  assert.equal(recordPlace(decide("j1"), endings), "m4a-net");
  assert.equal(recordPlace(decide("j2"), endings), "dev");
  // Not listed any more, or about no workspace: its target is a job id, not
  // a place to file it under.
  assert.equal(recordPlace(decide("j9"), endings), "");
  assert.equal(recordPlace(decide("j4"), heldEndings([{ ...ended("j4", "approved"), env: null }])), "");
  assert.equal(recordPlace({ method: "env.rm", target: "dev", result: "ok" }, endings), "dev");
  assert.equal(recordPlace({ method: "history.verify", target: "", result: "ok" }, endings), "");

  assert.equal(recordDecision(decide("j1"), endings).decision, "deny");
  assert.equal(recordDecision(decide("j1"), endings).ending.env, "m4a-net");
  assert.equal(recordDecision(decide("j2"), endings).decision, "approve");
  assert.equal(recordDecision(decide("j3"), endings), null);
  assert.equal(recordDecision(decide("j9"), endings), null);
  assert.equal(recordDecision(decide("j2", "SYSEMBLE_NOT_FOUND"), endings), null);
  assert.equal(recordDecision({ method: "review.decide", target: "j2", result: "ok" }, endings), null);
});

test("the station page offers undoing a takeover only when there is a state to go back to", () => {
  const { handoverView } = require("../ui/logic.js");
  const open = { taken_at: "t1", returned_at: null, before: "c3", after: null, discarded: false, next: null };
  // The user is in control and the state before was kept.
  assert.deepEqual(
    (({ open: o, before, discard, changes }) => ({ o, before, discard, changes }))(handoverView({ handover: open }, true)),
    { o: true, before: "c3", discard: true, changes: null },
  );
  // In control, but no checkpoint was made: nothing to go back to.
  assert.equal(handoverView({ handover: { ...open, before: null } }, true).discard, false);
  // In control, but the status shows an older, closed handover (the record of this one was lost).
  const closed = { ...open, returned_at: "t2", after: "c4" };
  assert.equal(handoverView({ handover: closed }, true).discard, false);
  // Handed back with the changes kept: they can be looked at.
  assert.equal(handoverView({ handover: closed }, false).changes, "c3");
  // Handed back and undone, or never taken over, or no state before: nothing to look at.
  assert.equal(handoverView({ handover: { ...closed, discarded: true } }, false).changes, null);
  assert.equal(handoverView({ handover: { ...closed, before: null } }, false).changes, null);
  assert.equal(handoverView({ handover: null }, false).changes, null);
  assert.equal(handoverView(null, true).discard, false);
  // The agent is in control again while an open record is shown: no undo offered.
  assert.equal(handoverView({ handover: open }, false).discard, false);
});

test("the workspace's own display: who has one, and what an answer makes of the picture", () => {
  const logic = require("../ui/logic.js");
  const display = { width: 1280, height: 800, window_open: false };
  const view = (state, extra) => ({ list: { name: "dev", state }, status: { state, ...extra } });
  // Only a workspace that has a display and is running has a picture to read.
  assert.deepEqual(logic.deskOf(view("ready", { display })), { width: 1280, height: 800 });
  assert.deepEqual(logic.deskOf(view("starting", { display })), { width: 1280, height: 800 });
  assert.equal(logic.deskOf(view("ready", {})), null);
  assert.equal(logic.deskOf(view("stopped", { display })), null);
  assert.equal(logic.deskOf(view("failed", { display })), null);
  assert.equal(logic.deskOf(view("archived", { display })), null);
  assert.equal(logic.deskOf(view("ready", { display: { width: 0, height: 0 } })), null);
  assert.equal(logic.deskOf({ list: { name: "dev", state: "ready" }, status: null }), null);
  assert.equal(logic.deskOf(null), null);
  // The place for the picture stays while the workspace is made, checkpointed
  // or stopping; a new picture is read only while it is starting or ready.
  for (const state of ["creating", "starting", "ready", "checkpointing", "stopping"]) {
    assert.deepEqual(logic.deskOf(view(state, { display })), { width: 1280, height: 800 }, state);
  }
  assert.equal(logic.deskReads(view("starting", { display })), true);
  assert.equal(logic.deskReads(view("ready", { display })), true);
  for (const state of ["creating", "checkpointing", "stopping", "stopped", "failed", "archived", "something-new"]) {
    assert.equal(logic.deskReads(view(state, { display })), false, state);
  }
  assert.equal(logic.deskReads(view("ready", {})), false);
  assert.equal(logic.deskReads(null), false);

  const frame = (digest, at) => ({ digest, width: 1280, height: 800, taken_at: at });
  // A new picture replaces what was there.
  const first = logic.deskNext(null, "dev", { ok: true, data: { frame: frame("d1", "t1"), png_base64: "AAAA" } });
  assert.deepEqual(first, { env: "dev", digest: "d1", src: "data:image/png;base64,AAAA", width: 1280, height: 800, takenAt: "t1" });
  // The same picture again: it stays, with the newer time.
  const again = logic.deskNext(first, "dev", { ok: true, data: { unchanged: true, frame: frame("d1", "t2") } });
  assert.equal(again.src, first.src);
  assert.equal(again.takenAt, "t2");
  // A refusal (just started, stopped meanwhile) keeps the last picture.
  const refused = { ok: false, data: null, error: { code: "SYSEMBLE_BUSY" } };
  assert.equal(logic.deskNext(first, "dev", refused), first);
  assert.equal(logic.deskNext(null, "dev", refused), null);
  // Another workspace's picture is never shown for this one.
  assert.equal(logic.deskNext(first, "test", refused), null);
  assert.equal(logic.deskNext(first, "test", { ok: true, data: { unchanged: true, frame: frame("d1", "t3") } }), null);
  const other = logic.deskNext(first, "test", { ok: true, data: { frame: frame("d9", "t4"), png_base64: "BBBB" } });
  assert.equal(other.env, "test");
  assert.equal(other.src, "data:image/png;base64,BBBB");
});

test("the target's screen: which target, what a key press sends, where a click lands", () => {
  const logic = require("../ui/logic.js");
  // The first running target with a display; none when there is none.
  assert.equal(logic.liveTarget(null), null);
  assert.equal(
    logic.liveTarget([
      { name: "a", state: "stopped", display: true },
      { name: "b", state: "running", display: false },
      { name: "c", state: "running", display: true, pointer: true },
      { name: "d", state: "running", display: true },
    ]).name,
    "c",
  );
  assert.equal(logic.liveTarget([{ name: "b", state: "running", display: false }]), null);
  // A target that stopped keeps its place while its last picture is shown,
  // until another one runs; one that was never shown has nothing to show.
  const stopped = [
    { name: "a", state: "stopped", display: true },
    { name: "b", state: "stopped", display: true },
  ];
  assert.equal(logic.liveTarget(stopped), null);
  assert.equal(logic.liveTarget(stopped, "b").name, "b");
  assert.equal(logic.liveTarget(stopped, "b").state, "stopped");
  assert.equal(logic.liveTarget(stopped, "gone"), null);
  assert.equal(logic.liveTarget([...stopped, { name: "c", state: "running", display: true }], "b").name, "c");

  const key = (key, more) => logic.liveKey({ key, ...(more || {}) });
  // Characters are typed as they are; the shift that made them is theirs.
  assert.deepEqual(key("a"), { text: "a" });
  assert.deepEqual(key("A", { shiftKey: true }), { text: "A" });
  assert.deepEqual(key("|", { shiftKey: true }), { text: "|" });
  assert.deepEqual(key(" "), { text: " " });
  // Keys with a name, and modifiers in the one order the interface takes.
  assert.deepEqual(key("Enter"), { key: "enter" });
  assert.deepEqual(key("Escape"), { key: "esc" });
  assert.deepEqual(key("ArrowLeft", { shiftKey: true }), { key: "shift-left" });
  assert.deepEqual(key("F2"), { key: "f2" });
  assert.deepEqual(key("F12", { altKey: true, ctrlKey: true }), { key: "ctrl-alt-f12" });
  assert.deepEqual(key("c", { ctrlKey: true }), { key: "ctrl-c" });
  assert.deepEqual(key("Delete", { ctrlKey: true, altKey: true }), { key: "ctrl-alt-del" });
  // Option changes the character; the physical key says what was meant.
  assert.deepEqual(key("ç", { altKey: true, code: "KeyC" }), { key: "alt-c" });
  assert.deepEqual(key("¡", { altKey: true, shiftKey: true, code: "Digit1" }), { key: "alt-shift-1" });
  assert.deepEqual(key(" ", { ctrlKey: true }), { key: "ctrl-space" });
  // Nothing is sent for these.
  for (const nothing of [key("Shift", { shiftKey: true }), key("Meta", { metaKey: true }), key("c", { metaKey: true }), key("é"), key("Dead"), key("-", { ctrlKey: true, code: "Minus" })]) {
    assert.equal(nothing, null);
  }

  // Neighbours of a kind go out together, in order.
  assert.deepEqual(
    logic.liveBatches([{ text: "l" }, { text: "s" }, { key: "enter" }, { key: "up" }, { text: "x" }, { pointer: "click:1,2" }, { pointer: "scroll:1" }]),
    [{ text: "ls" }, { keys: ["enter", "up"] }, { text: "x" }, { pointer: ["click:1,2"] }, { pointer: ["scroll:1"] }],
  );
  assert.equal(logic.liveBatches(Array.from({ length: 40 }, () => ({ key: "a" }))).length, 2);

  // A picture shown at half size: the click lands on the pixel under it,
  // and never outside the screen.
  assert.deepEqual(logic.livePoint(0, 0, 400, 300, 800, 600), { x: 0, y: 0 });
  assert.deepEqual(logic.livePoint(200, 150, 400, 300, 800, 600), { x: 400, y: 300 });
  assert.deepEqual(logic.livePoint(399.9, 299.9, 400, 300, 800, 600), { x: 799, y: 599 });
  assert.deepEqual(logic.livePoint(400, 300, 400, 300, 800, 600), { x: 799, y: 599 });
  assert.deepEqual(logic.livePoint(-3, 10, 400, 300, 800, 600), { x: 0, y: 20 });
  assert.equal(logic.livePoint(1, 1, 0, 300, 800, 600), null);

  assert.equal(logic.liveScroll(0), 0);
  assert.equal(logic.liveScroll(3), 1);
  assert.equal(logic.liveScroll(-120), -3);
  assert.equal(logic.liveScroll(9999), 5);
});

test("the fast path: what the host's answer holds, which keys go, how the pointer waits", () => {
  const logic = require("../ui/logic.js");
  const packet = (head, body) => {
    const bytes = new Uint8Array(20 + body.length);
    bytes.set(head);
    bytes.set(body, 20);
    return bytes.buffer;
  };
  // Nothing new: only the serial.
  assert.deepEqual(logic.displayPacket(packet([0, 0, 0, 0, 4, 3, 2, 1], [])), { kind: "same", serial: 0x01020304 });
  // A piece: one pixel at (1,2) of an 800x600 screen.
  const piece = logic.displayPacket(packet([1, 0, 0, 0, 7, 0, 0, 0, 32, 3, 88, 2, 1, 0, 2, 0, 1, 0, 1, 0], [9, 8, 7, 255]));
  assert.equal(piece.kind, "piece");
  assert.deepEqual(
    [piece.serial, piece.full, piece.width, piece.height, piece.x, piece.y, piece.w, piece.h],
    [7, false, 800, 600, 1, 2, 1, 1],
  );
  assert.deepEqual(Array.from(piece.pixels), [9, 8, 7, 255]);
  assert.equal(logic.displayPacket(packet([1, 1, 0, 0, 7, 0, 0, 0, 2, 0, 1, 0, 0, 0, 0, 0, 2, 0, 1, 0], [1, 2, 3, 255, 4, 5, 6, 255])).full, true);
  // The end, with its reason.
  assert.deepEqual(logic.displayPacket(packet([2], [103, 111, 110, 101])), { kind: "closed", reason: "gone" });
  // What is no answer is none: too short, an unknown kind, pixels that
  // are not as many as the head says, a piece outside its screen.
  assert.equal(logic.displayPacket(new ArrayBuffer(8)), null);
  assert.equal(logic.displayPacket("text"), null);
  assert.equal(logic.displayPacket(packet([5], [])), null);
  assert.equal(logic.displayPacket(packet([1, 0, 0, 0, 7, 0, 0, 0, 32, 3, 88, 2, 1, 0, 2, 0, 1, 0, 1, 0], [9, 8, 7])), null);
  assert.equal(logic.displayPacket(packet([1, 0, 0, 0, 7, 0, 0, 0, 2, 0, 2, 0, 2, 0, 0, 0, 1, 0, 1, 0], [9, 8, 7, 255])), null);

  // Keys go by where they are on the keyboard; the command keys stay here.
  assert.deepEqual(logic.fastKeys({ code: "KeyA", key: "a" }, true), [{ kind: "key", code: "KeyA", down: true }]);
  assert.deepEqual(logic.fastKeys({ code: "ShiftLeft", key: "Shift", shiftKey: true }, false), [{ kind: "key", code: "ShiftLeft", down: false }]);
  for (const here of [{ code: "MetaLeft" }, { code: "MetaRight" }, { code: "KeyQ", metaKey: true }, { code: "" }, {}]) {
    assert.deepEqual(logic.fastKeys(here, true), []);
  }
  // The lock key is a whole press whichever way this computer reports it.
  const lock = [
    { kind: "key", code: "CapsLock", down: true },
    { kind: "key", code: "CapsLock", down: false },
  ];
  assert.deepEqual(logic.fastKeys({ code: "CapsLock" }, true), lock);
  assert.deepEqual(logic.fastKeys({ code: "CapsLock" }, false), lock);

  // The page counts the right button second, the host the middle one.
  assert.deepEqual([0, 1, 2, 4, 7].map(logic.fastButtons), [0, 1, 4, 2, 7]);

  // Moves replace the move before them; a press or a release never does,
  // and nothing replaces a key.
  const move = (x, buttons) => ({ kind: "pointer", x, y: 0, buttons });
  const queue = [];
  logic.fastQueue(queue, move(1, 0));
  logic.fastQueue(queue, move(2, 0));
  logic.fastQueue(queue, move(2, 1));
  logic.fastQueue(queue, move(3, 1));
  logic.fastQueue(queue, { kind: "key", code: "KeyA", down: true });
  logic.fastQueue(queue, move(4, 1));
  logic.fastQueue(queue, move(4, 0));
  assert.deepEqual(queue, [move(2, 0), move(3, 1), { kind: "key", code: "KeyA", down: true }, move(4, 1), move(4, 0)]);
});

test("only an emulated target has a fast path to its screen", () => {
  const logic = require("../ui/logic.js");
  assert.equal(logic.liveFastPath("emulated"), true);
  assert.equal(logic.liveFastPath("peer"), false);
  assert.equal(logic.liveFastPath(null), false);
  assert.equal(logic.liveFastPath(undefined), false);
});

test("the fast path opens only when the live answer is emulated", () => {
  const logic = require("../ui/logic.js");
  // The cached backend only feeds the hint line.
  assert.equal(logic.liveFastOpen("emulated", "emulated"), true);
  assert.equal(logic.liveFastOpen("emulated", "peer"), false);
  assert.equal(logic.liveFastOpen("peer", "emulated"), true);
  assert.equal(logic.liveFastOpen(null, "emulated"), true);
  assert.equal(logic.liveFastOpen("emulated", null), false);
});

test("a fast path failure belongs to one workspace and target", () => {
  const logic = require("../ui/logic.js");
  const failed = { env: "dev", name: "main" };
  assert.deepEqual(logic.liveFastFailure(failed, "dev", "main"), failed);
  assert.equal(logic.liveFastFailure(failed, "dev", "other"), null);
  assert.equal(logic.liveFastFailure(failed, "test", "main"), null);
  assert.equal(logic.liveFastFailure(failed, null, "main"), null);
  assert.equal(logic.liveFastFailure(null, "dev", "main"), null);
});

test("the slow path's pointer: a press and release that stays near is a click", () => {
  const logic = require("../ui/logic.js");
  let state = logic.liveDragStart({ x: 10, y: 20 }, 0);
  let step = logic.liveDragMove(state, { x: 12, y: 21 }, 0);
  assert.deepEqual(step.sends, []);
  state = step.state;
  const end = logic.liveDragEnd(state, { x: 12, y: 21 });
  assert.deepEqual(end.sends, [["click:12,21"]]);
  assert.equal(end.state, null);

  const right = logic.liveDragEnd(logic.liveDragStart({ x: 5, y: 6 }, 2), { x: 5, y: 6 });
  assert.deepEqual(right.sends, [["click:5,6,right"]]);
  const middle = logic.liveDragEnd(logic.liveDragStart({ x: 5, y: 6 }, 1), { x: 5, y: 6 });
  assert.deepEqual(middle.sends, [["click:5,6,middle"]]);
  // A press that never moves is still a click at the press point.
  const still = logic.liveDragEnd(logic.liveDragStart({ x: 3, y: 4 }, 0), null);
  assert.deepEqual(still.sends, [["click:3,4"]]);
});

test("the slow path's pointer: a drag sends move+press, moves, then move+release", () => {
  const logic = require("../ui/logic.js");
  let state = logic.liveDragStart({ x: 10, y: 10 }, 0);
  let step = logic.liveDragMove(state, { x: 20, y: 10 }, 100);
  assert.deepEqual(step.sends, [["move:10,10", "press:left"]]);
  assert.equal(step.waitMs, 50);
  state = step.state;

  step = logic.liveDragFlush(state, 150);
  assert.deepEqual(step.sends, [["move:20,10"]]);
  state = step.state;

  step = logic.liveDragMove(state, { x: 30, y: 15 }, 180);
  assert.deepEqual(step.sends, []);
  assert.equal(step.waitMs, 20);
  state = step.state;

  const end = logic.liveDragEnd(state, { x: 40, y: 20 });
  assert.deepEqual(end.sends, [["move:40,20", "release:left"]]);
  assert.equal(end.state, null);
});

test("the slow path's pointer: moves wait 50 ms and only the latest one goes", () => {
  const logic = require("../ui/logic.js");
  let state = logic.liveDragStart({ x: 0, y: 0 }, 0);
  let step = logic.liveDragMove(state, { x: 10, y: 0 }, 0);
  assert.deepEqual(step.sends, [["move:0,0", "press:left"]]);
  state = step.state;

  for (const [at, x] of [
    [10, 20],
    [20, 30],
    [40, 40],
  ]) {
    step = logic.liveDragMove(state, { x, y: 0 }, at);
    assert.deepEqual(step.sends, []);
    state = step.state;
  }
  step = logic.liveDragFlush(state, 49);
  assert.deepEqual(step.sends, []);
  assert.equal(step.waitMs, 1);
  step = logic.liveDragFlush(step.state, 50);
  assert.deepEqual(step.sends, [["move:40,0"]]);
  state = step.state;

  step = logic.liveDragMove(state, { x: 50, y: 0 }, 60);
  assert.deepEqual(step.sends, []);
  assert.equal(step.waitMs, 40);
  state = step.state;
  step = logic.liveDragMove(state, { x: 60, y: 0 }, 100);
  assert.deepEqual(step.sends, [["move:60,0"]]);

  // Pointer action batches keep their order in calls.
  assert.deepEqual(
    logic.liveBatches([{ pointers: ["move:1,1", "press:left"] }, { pointer: "scroll:1" }]),
    [{ pointer: ["move:1,1", "press:left"] }, { pointer: ["scroll:1"] }],
  );
});

test("the slow path's pointer: a drag leaving the picture ends at the screen edge", () => {
  const logic = require("../ui/logic.js");
  const start = logic.livePoint(10, 10, 400, 300, 800, 600);
  const outside = logic.livePoint(999, 999, 400, 300, 800, 600);
  assert.deepEqual(outside, { x: 799, y: 599 });
  let state = logic.liveDragStart(start, 0);
  let step = logic.liveDragMove(state, outside, 0);
  assert.deepEqual(step.sends, [["move:20,20", "press:left"]]);
  state = step.state;

  const leftEdge = logic.livePoint(-50, 999, 400, 300, 800, 600);
  assert.deepEqual(leftEdge, { x: 0, y: 599 });
  const end = logic.liveDragEnd(state, leftEdge);
  assert.deepEqual(end.sends, [["move:0,599", "release:left"]]);
});

test("the slow path's pointer: cancelling a drag releases a press that went out", () => {
  const logic = require("../ui/logic.js");
  let state = logic.liveDragStart({ x: 10, y: 10 }, 0);
  let step = logic.liveDragMove(state, { x: 20, y: 10 }, 0);
  state = step.state;
  assert.deepEqual(logic.liveDragAbort(state).sends, [["move:20,10", "release:left"]]);
  assert.deepEqual(logic.liveDragAbort(state, { x: 30, y: 40 }).sends, [["move:30,40", "release:left"]]);

  // Before the four-pixel threshold no press was sent, so there is nothing
  // to release.
  const idle = logic.liveDragMove(logic.liveDragStart({ x: 1, y: 1 }, 2), { x: 2, y: 1 }, 0).state;
  assert.deepEqual(logic.liveDragAbort(idle).sends, []);
  assert.deepEqual(logic.liveDragAbort(null).sends, []);
});
