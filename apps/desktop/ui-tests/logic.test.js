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
  const display = {
    width: 1280, height: 800, window_open: false, fullscreen: false, resizes: false,
    current_width: 1280, current_height: 800, window_known: true, window_as_of: "2026-12-23T10:00:00.000Z",
  };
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
  assert.deepEqual(logic.fastKeys({ code: "CapsLock" }, true, "macos"), lock);
  // On Linux it goes down and up like any other key.
  assert.deepEqual(logic.fastKeys({ code: "CapsLock" }, true, "linux"), lock.slice(0, 1));
  assert.deepEqual(logic.fastKeys({ code: "CapsLock" }, false, "linux"), lock.slice(1));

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

// The native window (MV contract, acceptance item 17).

const openable = { known: true, open: false, fullscreen: false, asOf: "2026-12-24T10:00:00.000Z" };
const opened = { ...openable, open: true };
const offered = (changes) => {
  const { windowControls } = require("../ui/logic.js");
  return windowControls({ window: openable, mine: true, running: true, sending: null, busy: false, ...changes });
};
const acts = (controls) => controls.buttons.map((button) => button.act);

test("window: opening is offered only in the user's hands, on a running machine that has a window", () => {
  const logic = require("../ui/logic.js");
  assert.deepEqual(offered({}), { known: true, asOf: null, buttons: [{ act: "open", disabled: false, working: false }] });
  assert.equal(offered({ mine: false }), null);
  assert.equal(offered({ running: false }), null);
  assert.equal(offered({ window: null }), null);

  // Which machines have one: a workspace with a display, a peer target.
  const display = { width: 1280, height: 800, window_open: false, fullscreen: false, resizes: false, current_width: 1280, current_height: 800, window_known: true, window_as_of: "2026-12-24T10:00:00.000Z" };
  assert.deepEqual(logic.envWindow({ display }), openable);
  assert.equal(logic.envWindow({}), null);
  assert.equal(logic.envWindow(null), null);
  const window = { known: true, as_of: "2026-12-24T10:00:00.000Z", open: false, fullscreen: false, resizes: false, current_width: 1280, current_height: 800 };
  const peer = logic.targetKnown(null, "dev", "t1", { ok: true, data: { backend: "peer", window } }, 5);
  assert.deepEqual(peer, { env: "dev", name: "t1", backend: "peer", window: openable, devices: { network: null, outbound: false, sound: false }, forwards: [], suspend: null, at: 5 });
  const emulated = logic.targetKnown(null, "dev", "t1", { ok: true, data: { backend: "emulated" } }, 5);
  assert.equal(emulated.window, null);
});

test("window: an open one can be closed and put in and out of full screen", () => {
  const { windowRequest } = require("../ui/logic.js");
  assert.deepEqual(acts(offered({ window: opened })), ["raise", "close", "enter_fullscreen"]);
  assert.deepEqual(acts(offered({ window: { ...opened, fullscreen: true } })), ["raise", "close", "leave_fullscreen"]);
  assert.ok(offered({ window: opened }).buttons.every((button) => !button.disabled));

  assert.deepEqual(windowRequest("open"), { action: "open", fullscreen: null });
  // One that is open but behind others: asking again brings it to the front.
  assert.deepEqual(windowRequest("raise"), windowRequest("open"));
  assert.deepEqual(windowRequest("enter_fullscreen"), { action: "open", fullscreen: true });
  assert.deepEqual(windowRequest("leave_fullscreen"), { action: "open", fullscreen: false });
  // The runtime refuses `close` with `fullscreen`.
  assert.deepEqual(windowRequest("close"), { action: "close", fullscreen: null });
  assert.equal(windowRequest("other"), null);
});

test("window: while its state is not confirmed the buttons are off and the page says so", () => {
  const { t } = interfaceText("zh");
  for (const window of [openable, opened]) {
    const controls = offered({ window: { ...window, known: false } });
    assert.equal(controls.known, false);
    assert.equal(controls.asOf, openable.asOf);
    assert.ok(controls.buttons.length > 0 && controls.buttons.every((button) => button.disabled));
  }
  assert.equal(t("window.unknown"), "状态未确认");
  assert.equal(interfaceText("en").t("window.unknown"), "State not confirmed");
});

test("window: a target's status that cannot be read leaves its window unconfirmed", () => {
  const { targetKnown, targetStale } = require("../ui/logic.js");
  const before = { env: "dev", name: "t1", backend: "peer", window: opened, at: 5 };
  const refused = { ok: false, error: { code: "SYSEMBLE_BUSY" } };
  assert.deepEqual(targetKnown(before, "dev", "t1", refused, 9), { ...before, window: { ...opened, known: false } });
  assert.deepEqual(targetKnown(before, "dev", "t1", null, 9).window, { ...opened, known: false });
  assert.equal(targetKnown(before, "dev", "t2", refused, 9), null);
  assert.equal(targetKnown(null, "dev", "t1", refused, 9), null);
  const emulated = { env: "dev", name: "t1", backend: "emulated", window: null, at: 5 };
  assert.equal(targetKnown(emulated, "dev", "t1", refused, 9), emulated);

  // The window can be closed in the window itself: a peer is always read.
  assert.equal(targetStale(before, "dev", "t1", 6), true);
  assert.equal(targetStale(emulated, "dev", "t1", 6), false);
  assert.equal(targetStale(emulated, "dev", "t1", 5 + 10000), true);
  assert.equal(targetStale(emulated, "dev", "t2", 6), true);
  assert.equal(targetStale(null, "dev", "t1", 6), true);
});

test("window: the page's clicks and keys are off while a target's window is open, and back when it is closed", () => {
  const { screenTakesInput } = require("../ui/logic.js");
  const takes = (changes) => screenTakesInput({ mine: true, running: true, window: openable, sending: false, ...changes });
  assert.equal(takes({}), true);
  assert.equal(takes({ window: opened }), false);
  assert.equal(takes({ window: { ...opened, fullscreen: true } }), false);
  assert.equal(takes({ window: { ...opened, open: false } }), true);
  // Being opened or closed counts too: the runtime refuses input then.
  assert.equal(takes({ sending: true }), false);
  // Not confirmed: what was heard last decides.
  assert.equal(takes({ window: { ...opened, known: false } }), false);
  assert.equal(takes({ window: { ...openable, known: false } }), true);
  // A target without a window is as before.
  assert.equal(takes({ window: null }), true);
  assert.equal(takes({ mine: false }), false);
  assert.equal(takes({ running: false }), false);
});

test("window: clicking twice sends one request", () => {
  const { windowBegin, windowKey } = require("../ui/logic.js");
  const sending = new Set();
  const key = windowKey("dev", null);
  assert.equal(windowBegin(sending, key), true);
  assert.equal(windowBegin(sending, key), false);
  // Another machine of the same workspace has its own turn.
  assert.notEqual(windowKey("dev", "t1"), key);
  assert.equal(windowBegin(sending, windowKey("dev", "t1")), true);
  sending.delete(key);
  assert.equal(windowBegin(sending, key), true);

  assert.deepEqual(offered({ sending: "open" }).buttons, [{ act: "open", disabled: true, working: true }]);
  const closing = offered({ window: opened, sending: "close" }).buttons;
  assert.deepEqual(closing.map((button) => [button.disabled, button.working]), [[true, false], [true, true], [true, false]]);
  assert.ok(offered({ busy: true }).buttons.every((button) => button.disabled));
});

test("window: the picture is laid out by its current size, not the one it started with", () => {
  const logic = require("../ui/logic.js");
  const display = { width: 1280, height: 800, current_width: 1024, current_height: 768 };
  const view = { list: { name: "dev", state: "ready" }, status: { state: "ready", display } };
  assert.deepEqual(logic.deskOf(view), { width: 1024, height: 768 });
});

test("window: when its state was last heard does not redraw the page, the state itself does", () => {
  const at = (display) => key({ view: "stations", snapshot: { stations: [{ status: { display } }] } });
  const display = { window_open: false, window_known: true, window_as_of: "2026-12-24T10:00:00.000Z" };
  assert.equal(at(display), at({ ...display, window_as_of: "2026-12-24T10:00:01.500Z" }));
  assert.notEqual(at(display), at({ ...display, window_open: true }));
  assert.notEqual(at(display), at({ ...display, window_known: false }));
});

test("window: History has sentences of its own for both methods and shows what the record says", () => {
  const { windowRecord } = require("../ui/logic.js");
  for (const lang of ["zh", "en"]) {
    const { t, has } = interfaceText(lang);
    for (const method of ["env.window", "target.window"]) {
      for (const name of [`op.${method}`, `op.${method}.tried`]) {
        assert.ok(has(name), name);
        const said = t(name, { who: "W", target: "dev" });
        assert.ok(said.includes("W") && said.includes("dev"), said);
        assert.notEqual(said, name);
      }
    }
    for (const act of ["open", "close", "enter_fullscreen", "leave_fullscreen"]) {
      for (const name of [`window.${act}`, `window.asked.${act}`, `window.failed.${act}`]) assert.notEqual(t(name), name);
    }
  }

  // Done in the window, or by the system: the runtime's own sentence.
  const row = (method, session, summary) => windowRecord({ method, session, summary });
  assert.deepEqual(row("env.window", "ui:window", "窗口关闭了（关闭按钮）"), { text: "窗口关闭了（关闭按钮）" });
  assert.deepEqual(row("target.window", "system", "t1: window closed (handback)"), { text: "t1: window closed (handback)" });
  assert.deepEqual(row("env.window", "ui:window", "typed 312 characters"), { text: "typed 312 characters" });
  // Asked for on this page.
  assert.deepEqual(row("env.window", "app", "window: open"), { name: null, act: "open" });
  assert.deepEqual(row("target.window", "app", "window: t1 open fullscreen on"), { name: "t1", act: "enter_fullscreen" });
  assert.deepEqual(row("target.window", "app", "window: t1 open fullscreen off"), { name: "t1", act: "leave_fullscreen" });
  assert.deepEqual(row("target.window", "app", "window: close"), { name: null, act: "close" });
  // Anything unforeseen is shown as it is.
  assert.deepEqual(row("env.window", "app", "window"), { text: "window" });
  assert.equal(row("env.window", "app", ""), null);
  assert.equal(row("env.up", "app", "up"), null);
  assert.equal(windowRecord(null), null);
});

test("window: the page asks logic.js for every one of these decisions", () => {
  const app = require("node:fs").readFileSync(require("node:path").join(__dirname, "..", "ui", "app.js"), "utf8");
  const count = (text) => app.split(text).length - 1;
  assert.equal(count("logic.windowControls("), 1, "the buttons");
  assert.equal(count("logic.windowBegin("), 1, "one request at a time");
  assert.equal(count("logic.screenTakesInput("), 1, "whether the page's input is on");
  assert.equal(count("logic.windowRecord("), 1, "the History rows");
  assert.equal(count('"env_window"'), 1, "one place sends the requests");
  assert.ok(!/display\.(width|height)/.test(app), "the picture's size comes from logic.deskOf");
});

// The interface's own text in one language, without a page.
function interfaceText(lang) {
  const fs = require("node:fs");
  const path = require("node:path");
  const window = { location: { search: `?lang=${lang}` }, navigator: { language: lang }, localStorage: { getItem: () => null, setItem() {} } };
  const text = fs.readFileSync(path.join(__dirname, "..", "ui", "i18n.js"), "utf8");
  require("node:vm").runInNewContext(text, { window, URLSearchParams, document: {} });
  return window.I18N;
}

test("host: on Linux no sentence speaks of a Mac, and on a Mac nothing changes", () => {
  const words = dictionaries();
  for (const lang of ["zh", "en"]) {
    const page = interfaceText(lang);
    assert.equal(page.host(), "macos");
    for (const key of Object.keys(words[lang])) assert.equal(page.t(key), words[lang][key], `${lang} ${key}`);
    assert.equal(page.setHost("macos"), false);
    assert.equal(page.setHost(undefined), false);
    assert.equal(page.setHost("linux"), true);
    assert.equal(page.setHost("linux"), false);
    for (const key of Object.keys(words[lang])) {
      const said = page.t(key);
      assert.doesNotMatch(said, /\bMac\b|macOS|Touch ID|触控|钥匙串|keychain|⌘|Apple|应用程序/, `${lang} ${key}`);
      // The same blanks to fill, and no gap where a word was.
      const blanks = (text) => (text.match(/\{\w+\}/g) || []).sort();
      assert.deepEqual(blanks(said), blanks(words[lang][key]), `${lang} ${key}`);
      if (lang === "zh") assert.doesNotMatch(said, /电脑 | 电脑/, key);
    }
  }
  const zh = interfaceText("zh");
  const en = interfaceText("en");
  zh.setHost("linux");
  en.setHost("linux");
  assert.equal(zh.t("nav.palette.key"), "Ctrl+K");
  assert.equal(zh.t("decide.gate.forward", { env: "dev" }), "把 dev 的一个端口开到这台电脑上");
  assert.equal(en.t("decide.gate.forward", { env: "dev" }), "Open a port of dev on this computer");
  assert.equal(en.t("effect.memory_to_disk", { size: "2 GB" }), "Its memory is written to this computer's disk: at most about 2 GB, usually far less.");
});

/* ------------------------------------------ the redesigned window (0030) */

const L = require("../ui/logic.js");
const machine = (state, owner, status) => ({ list: { name: "dev", state, owner }, status: { state, ...(status || {}) } });

test("control: every state of a machine has exactly one mark", () => {
  assert.equal(L.controlOf(machine("ready", "agent")), "agent");
  assert.equal(L.controlOf(machine("ready", "user")), "user");
  assert.equal(L.controlOf(machine("ready", "agent_to_user")), "moving");
  // Frozen wins over whoever had it: nothing in the machine moves.
  assert.equal(L.controlOf(machine("ready", "user", { helper: { paused: true } })), "frozen");
  for (const state of ["creating", "starting", "stopping", "checkpointing"]) assert.equal(L.controlOf(machine(state, "agent")), "busy", state);
  assert.equal(L.controlOf(machine("stopped", "user")), "off");
  assert.equal(L.controlOf(machine("archived", "agent")), "off");
  assert.equal(L.controlOf(machine("failed", "agent")), "failed");
  assert.equal(L.controlOf(null), "off");
});

test("control: the strip carries one main action, and the rest only when it can be done", () => {
  const handover = { before: "c1", after: null, taken_at: "t", returned_at: null, discarded: false };
  const mine = L.machineActions(machine("ready", "user", { handover }));
  assert.equal(mine.primary, "handback");
  assert.equal(mine.terminal, true);
  assert.equal(mine.discard, "c1");
  assert.equal(mine.changes, null);
  const agent = L.machineActions(machine("ready", "agent"));
  assert.equal(agent.primary, "takeover");
  assert.equal(agent.terminal, false);
  assert.equal(agent.discard, null);
  const stopped = L.machineActions(machine("stopped", "agent"));
  assert.deepEqual([stopped.primary, stopped.stop, stopped.terminal], ["start", false, false]);
  assert.equal(L.machineActions(machine("failed", "agent")).primary, "start");
  assert.equal(L.machineActions(machine("starting", "agent")).primary, null);
});

test("machine: the page shows the picked one, else whichever has a picture", () => {
  const targets = [{ name: "off", state: "stopped", display: true }, { name: "main", state: "running", display: true }];
  const plain = machine("ready", "agent");
  const desk = machine("ready", "agent", { display: { width: 1280, height: 800 } });
  assert.equal(L.shownMachine(desk, targets, undefined), null);
  assert.equal(L.shownMachine(plain, targets, undefined), "main");
  assert.equal(L.shownMachine(plain, targets, ""), null, "the workspace itself was picked");
  assert.equal(L.shownMachine(desk, targets, "off"), "off");
  assert.equal(L.shownMachine(desk, targets, "gone"), null, "a target that went away");
  assert.equal(L.shownMachine(plain, null, undefined), null);
  assert.deepEqual(L.machineChoices("dev", []), []);
  assert.deepEqual(L.machineChoices("dev", targets).map((item) => item.label), ["dev", "dev / off", "dev / main"]);
});

test("verdict: the newest job counts as its worst verdict, and says of how many", () => {
  const row = (id, minute, verdict, job) => ({ id, created_at: `2026-01-01T00:0${minute}:00Z`, verdict, job });
  const latest = L.latestVerdict([row("e1", 1, "fail", "j1"), row("e2", 2, "fail", "j2"), row("e3", 3, "inconclusive", "j2"), row("e4", 4, "pass", "j2")]);
  assert.equal(latest.row.id, "e2");
  assert.equal(latest.verdict, "fail");
  assert.deepEqual([latest.of, latest.same], [3, 1]);
  assert.equal(L.latestVerdict([row("e1", 1, "pass", null)]).of, 1);
  assert.equal(L.latestVerdict([]), null);
  assert.equal(L.latestVerdict([{ id: "x", verdict: null }]), null);
});

test("trust: a name the agent gave is only claimed until a verdict or a person speaks", () => {
  const milestone = { id: "dev:c1", kind: "milestone", stage: "boots", evidence: [] };
  assert.deepEqual(L.trustMarks(milestone), ["claimed"]);
  assert.deepEqual(L.trustMarks({ ...milestone, evidence: [{ id: "e1", verdict: "pass" }] }), ["pass"]);
  assert.deepEqual(L.trustMarks({ ...milestone, evidence: [{ id: "e1", verdict: "fail" }] }), ["fail"]);
  assert.deepEqual(L.trustMarks({ ...milestone, review: { state: "confirmed" } }), ["confirmed"]);
  // Asking a person is not yet an answer.
  assert.deepEqual(L.trustMarks({ ...milestone, review: { state: "waiting" } }), ["waiting", "claimed"]);
  assert.deepEqual(L.trustMarks({ id: "dev:c2", kind: "auto", evidence: [] }), []);
});

test("timeline: checkpoints, verdicts and what happened are one list, each once, newest first", () => {
  const at = (n) => `2026-01-01T00:${String(n).padStart(2, "0")}:00Z`;
  const node = (id, parent, minute, extra) => ({ id: `dev:${id}`, workspace: "dev", checkpoint: id, parent: parent && `dev:${parent}`, kind: "manual", label: null, created_at: at(minute), evidence: [], current_of: [], ...extra });
  const tree = {
    env: "dev",
    nodes: [
      node("c1", null, 1, { kind: "milestone", stage: "base" }),
      node("c2", "c1", 10, { kind: "auto", evidence: [{ id: "e1", verdict: "pass" }, { id: "e2", verdict: "fail" }] }),
      node("c3", "c2", 20, { kind: "handover", label: "before takeover", current_of: ["dev"] }),
    ],
    workspaces: [{ name: "dev", state: "ready", origin: null, position: "dev:c3" }],
  };
  const proof = (id, minute, verdict, job) => ({ id, created_at: at(minute), verdict, job });
  const evidence = [proof("e1", 11, "pass", "j1"), proof("e2", 12, "fail", "j1"), proof("e3", 15, "pass", "j2")];
  const row = (seq, minute, method, more) => ({ seq, ts: at(minute), target: "dev", method, result: "ok", summary: "", ...more });
  const history = [
    row(1, 5, "env.up"),
    row(2, 6, "env.exec"),
    row(3, 20, "env.takeover", { summary: "takeover: dev -> c3" }),
    row(4, 25, "env.window", { session: "app", summary: "window: open" }),
    row(5, 26, "env.window", { result: "SYSEMBLE_BUSY" }),
    row(6, 27, "target.window", { session: "app", summary: "window: t1 open" }),
    row(7, 28, "env.forward", { summary: "forward: add 127.0.0.1:58176 -> 8000" }),
    row(8, 29, "target.forward", { summary: "forward: add t1 127.0.0.1:58177 -> 80" }),
  ];
  const made = L.machineTimeline({ tree, env: "dev", evidence, history, target: null, all: true });
  // No command, no attempt that was refused; the takeover stands on its
  // checkpoint and the verdicts of c2 on theirs.
  assert.deepEqual(made.rows.map((one) => one.key), ["event:8", "event:7", "event:6", "event:4", "node:dev:c3", "evidence:e3", "node:dev:c2", "event:1", "node:dev:c1"]);
  assert.equal(made.rows[4].record.seq, 3);
  assert.equal(made.rows[6].verdict.id, "e2");
  assert.equal(made.whole, true);
  // A target has its own events and none of the workspace's checkpoints.
  const target = L.machineTimeline({ tree, env: "dev", evidence, history, target: "t1" });
  assert.deepEqual(target.rows.map((one) => one.key), ["event:8", "event:6"]);
  assert.deepEqual(L.machineTimeline({ tree: null, env: "dev" }).rows, []);
});

test("timeline: a before and after pair is one row with both results", () => {
  const evidence = [
    { id: "e1", created_at: "2026-01-01T00:01:00Z", verdict: "fail", job: "j1" },
    { id: "e2", created_at: "2026-01-01T00:02:00Z", verdict: "pass", job: "j1" },
    { id: "e3", created_at: "2026-01-01T00:03:00Z", verdict: "pass", job: "j3" },
  ];
  const pairs = [{ claim: "k1", base: { evidence: "e1", result: "fail" }, head: { evidence: "e2", result: "pass" }, mark: "caused" }];
  const made = L.machineTimeline({ tree: null, env: "dev", evidence, history: [], pairs });
  assert.deepEqual(made.rows.map((row) => [row.key, Boolean(row.pair)]), [["evidence:e3", false], ["evidence:e2", true]]);
  // The later half is not among what was read: both stay as they are.
  const part = L.machineTimeline({ tree: null, env: "dev", evidence: evidence.slice(0, 1), history: [], pairs });
  assert.deepEqual(part.rows.map((row) => [row.key, row.pair]), [["evidence:e1", null]]);
});

test("going back: only to the machine's own checkpoint, and not while a step is under way", () => {
  const node = { workspace: "dev", checkpoint: "c1" };
  for (const state of ["ready", "stopped", "failed"]) assert.equal(L.restoreOffer(node, machine(state, "agent")), "yes", state);
  assert.equal(L.restoreOffer(node, machine("checkpointing", "agent")), "busy");
  assert.equal(L.restoreOffer({ ...node, workspace: "exp" }, machine("ready", "agent")), "other");
  assert.equal(L.restoreOffer(node, null), "other");
});

test("confirmations: what is lost is named, and every code has words in both languages", () => {
  const all = { running: true, mine: true, jobs: 1, credentials: 1, targets: 1, attached: 1 };
  const restore = L.confirmation("restore", all);
  assert.deepEqual(restore.effects, ["restart", "disk_replaced", "jobs_end", "credentials_off", "targets_lost", "repo_stays"]);
  assert.equal(restore.undo, "restore_mine");
  assert.ok(L.confirmation("restore", { running: true, mine: false }).effects.includes("agent_sees"));
  assert.deepEqual(L.confirmation("restore", { running: false }).effects, ["disk_only", "disk_replaced", "repo_stays"]);
  assert.equal(L.confirmation("sing", all), null);
  for (const lang of ["zh", "en"]) {
    const text = interfaceText(lang);
    for (const act of ["restore", "down", "discard", "cancel", "attach", "credential_rm", "accept", "compare"]) {
      for (const facts of [all, {}, { running: true, mine: false }]) {
        const what = L.confirmation(act, facts);
        for (const key of [`ask.${act}.title`, `ask.${act}.go`, `undo.${what.undo}`, ...what.effects.map((code) => `effect.${code}`)]) assert.ok(text.has(key), `${lang} ${key}`);
      }
    }
  }
});

test("approvals: each kind says until when it holds and how to take it back", () => {
  for (const lang of ["zh", "en"]) {
    const text = interfaceText(lang);
    for (const gate of ["network", "credential", "rm", "waiver", "release"]) {
      const facts = L.approvalFacts({ gate, env: "dev" });
      assert.equal(facts.env, "dev");
      for (const key of [`grant.allows.${gate}`, `grant.until.${facts.until}`, `grant.back.${facts.back}`]) assert.ok(text.has(key), `${lang} ${key}`);
    }
  }
  // The network stays on until the machine stops: the approval has no end of its own.
  assert.equal(L.approvalFacts({ gate: "network" }).until, "stopped");
  assert.equal(L.approvalFacts({ gate: "something new" }), null);
});

test("credentials: attaching is offered where the runtime would take it, with the reason where not", () => {
  const view = (name, state, owner) => ({ list: { name, state, owner } });
  const gh = { name: "gh", kind: "token", hosts: ["github.com"], attached_to: ["a"] };
  const other = { name: "work", kind: "token", hosts: ["github.com"], attached_to: ["b"] };
  const stations = [view("a", "ready", "agent"), view("b", "ready", "agent"), view("c", "ready", "user"), view("d", "stopped", "agent"), view("e", "ready", "agent")];
  assert.deepEqual(L.attachChoices(gh, stations, [gh, other]), [
    { env: "b", why: "host", clash: "work" },
    { env: "c", why: "user", clash: null },
    { env: "e", why: null, clash: null },
  ]);
});

test("records: the filter asks each source only for what it can answer", () => {
  const all = L.recordQueries({}, null);
  assert.deepEqual([Boolean(all.evidence), all.history.length], [true, 1]);
  const failed = L.recordQueries({ kind: "verdict", result: "fail", machine: "dev", since: "day" }, null);
  assert.equal(failed.evidence.verdict, "fail");
  assert.equal(failed.evidence.workspace, "dev");
  assert.ok(failed.evidence.since);
  assert.deepEqual(failed.history, []);
  // Decisions are filed under their job, so they are asked for apart.
  const dev = L.recordQueries({ machine: "dev" }, null);
  assert.deepEqual(dev.history.map((query) => [query.params.env, query.params.method]), [["dev", undefined], [undefined, "approval.decide"]]);
  // Changing the kind drops a result that means nothing there.
  assert.equal(L.recordFilter({ kind: "verdict", result: "fail" }, { kind: "control" }).result, "all");
  assert.equal(L.recordFilter({ kind: "verdict", result: "fail" }, { kind: "all" }).result, "fail");
});

test("records: loading earlier ones goes on from where each source ended, without a hole", () => {
  const before = { evidence: "2026-01-02T00:00:00Z", history: [null] };
  const next = L.recordQueries({}, before);
  assert.equal(next.evidence.until, before.evidence);
  assert.deepEqual(next.history, [], "the history was read to its beginning");
  const rows = [{ created_at: "b" }, { created_at: "a" }];
  assert.equal(L.pageReach(rows, "created_at", true), "a");
  assert.equal(L.pageReach(rows, "created_at", false), null);
  assert.deepEqual(L.mergeRows([{ id: 1, v: 1 }, { id: 2 }], [{ id: 1, v: 2 }], "id"), [{ id: 1, v: 2 }, { id: 2 }]);
  // Evidence reaches back to 3 only: the history row at 2 waits until more is read.
  const history = [{ seq: 1, ts: "2", target: "dev", method: "env.up", result: "ok" }, { seq: 2, ts: "4", target: "dev", method: "env.up", result: "ok" }];
  const shown = L.recordRows({ evidence: [{ id: "e1", created_at: "3", workspace: "dev" }], history, reach: { evidence: "3", history: [null] }, filter: {} });
  assert.deepEqual(shown.map((row) => row.key), ["event:2", "evidence:e1"]);
  const found = L.recordRows({ evidence: [], history, reach: null, filter: { text: "UP 4" }, words: (row) => `up ${row.at}` });
  assert.deepEqual(found.map((row) => row.key), ["event:2"]);
});

test("jobs: why one failed, and what a comparison found, come from its status", () => {
  const report = L.jobReport({ state: "failed", exit_code: 2, created_at: "2026-01-01T00:00:00Z", started_at: "2026-01-01T00:00:10Z", finished_at: "2026-01-01T00:00:40Z", error: { code: "X", message: "why" } });
  assert.deepEqual([report.active, report.exit, report.message, report.tookMs], [false, 2, "why", 30000]);
  assert.equal(L.jobReport(null), null);
  const changes = L.changesOf({ files: { added: [{ path: "/a", kind: "dir" }], removed: [], modified: [{ path: "/b", content_changed: false }] }, packages: { status: "unavailable", detail: "no dpkg" }, skipped: ["/proc"] });
  assert.deepEqual(changes.groups.map((group) => [group.key, group.lines.map((line) => line.sign + line.text)]), [["files", ["+/a", "~/b"]]]);
  assert.deepEqual(changes.unread, ["no dpkg", "/proc"]);
  assert.equal(L.changesOf({}), null);
});

test("claims: the line counts every claim once and never better than it is", () => {
  const claim = (id, effect, more) => ({ id, effect, check: `checks/${id}.yaml`, at: "2026-01-01T00:00:00Z", head: null, baseline: null, ...more });
  const claims = [claim("a", "caused"), claim("b", "already_true"), claim("c", "refuted"), claim("d", "no_evidence"), claim("e", "unconfirmed_check"), claim("f", "from the future"), claim("g", "caused", { withdrawn: true })];
  const digest = L.claimsDigest({ claims });
  assert.equal(digest.total, 6, "a withdrawn one does not count");
  assert.deepEqual(digest.parts, [{ key: "confirmed", n: 2 }, { key: "refuted", n: 1 }, { key: "unconfirmed", n: 1 }, { key: "no_evidence", n: 2 }]);
  assert.equal(digest.bad, true);
  assert.equal(L.claimsDigest({ claims: [] }), null);
  assert.equal(L.claimsDigest(null), null);
  assert.equal(L.claimsDigest({ counts: { caused: 2, no_evidence: 1 } }).total, 3);
  // What does not hold comes first, what was withdrawn last, without a mark.
  const rows = L.claimRows({ claims });
  assert.deepEqual(rows.map((row) => row.id).slice(0, 2), ["c", "e"]);
  assert.equal(rows[rows.length - 1].id, "g");
  assert.equal(rows[rows.length - 1].mark, null);
  assert.equal(L.effectMark("from the future"), "claimed");
});

test("claims: a pair needs both verdicts", () => {
  const head = { evidence: "e2", result: "pass" };
  const baseline = { evidence: "e1", result: "fail" };
  const claims = [{ id: "k1", check: "c", effect: "caused", head, baseline, at: "2" }, { id: "k2", check: "c", effect: "caused", head, baseline, at: "1" }, { id: "k3", check: "d", effect: "caused", head: { evidence: "e4", result: "pass" }, baseline: null, at: "3" }];
  assert.deepEqual(L.verdictPairs({ claims }).map((pair) => [pair.claim, pair.base.evidence, pair.head.evidence, pair.mark]), [["k1", "e1", "e2", "caused"]]);
  assert.deepEqual(L.verdictPairs(null), []);
});

test("checks: confirmed only for the content it has now, and accepted only once it was read", () => {
  const claims = { claims: [{ id: "k", check: "a", check_sha256: "1", check_confirmed: true, sensitive: false, at: "1" }] };
  assert.equal(L.checkState(null, null, "a"), null);
  // Without a status there is nothing to accept from here.
  assert.deepEqual(L.checkState(null, claims, "a"), { confirmed: true, changed: false, sha256: "1", accepted: null, acceptedAt: null, sensitive: false, accept: false });
  // The status is newer than the claim: the file was edited since.
  const edited = L.checkState({ sha256: "2", confirmed: false, confirmed_sha256: "1", confirmed_at: "t", changed_since_confirmed: true }, claims, "a");
  assert.deepEqual([edited.confirmed, edited.changed, edited.accepted, edited.accept], [false, true, "1", true]);
  assert.equal(L.checkState({ sha256: "2", confirmed: true }, null, "a").accept, false);
  assert.equal(L.checkState({ sha256: null, confirmed: false }, null, "a").accept, false);
});

test("claims: an app without the commands is told from one whose command failed", () => {
  assert.equal(L.commandMissing("Command claim_list not found"), true);
  assert.equal(L.commandMissing({ code: "SYSEMBLE_NOT_FOUND", message: "workspace `dev` not found" }), false);
  assert.equal(L.commandMissing("claim task failed: panicked"), false);
  assert.equal(L.commandMissing(null), false);
});

test("budget: read from the summary's first line in both languages, peer targets added", () => {
  const en = "Workspaces: 2 taking budget (at most 4), memory 6144 / 16384 MiB; 1 more archived\n  dev  ready";
  const zh = "工位：2 台占着预算（上限 4 台），内存 6144 / 16384 MiB；另有 1 台已归档";
  for (const text of [en, zh]) {
    const budget = L.machineBudget(text, []);
    assert.deepEqual([budget.used, budget.limit, budget.count, budget.most, budget.room, budget.full], [6144, 16384, 2, 4, 2, null], text);
  }
  const targets = [[{ state: "running", peer: true, memory_mb: 4096 }, { state: "running", peer: false, memory_mb: 9000 }, { state: "stopped", peer: true, memory_mb: 9000 }], null];
  assert.deepEqual([L.machineBudget(en, targets).used, L.machineBudget(en, targets).room], [10240, 1]);
  // Places run out before memory does, and the other way round.
  assert.equal(L.machineBudget("Workspaces: 4 taking budget (at most 4), memory 8192 / 65536 MiB", []).full, "count");
  assert.equal(L.machineBudget("Workspaces: 1 taking budget (at most 4), memory 8000 / 9830 MiB", []).full, "memory");
  assert.equal(L.machineBudget("no workspaces", []), null);
  assert.equal(L.machineBudget(null, []), null);
});

test("to do: groups come in the order of urgency, empty ones not at all", () => {
  const groups = L.todoGroups([{ group: "notice" }, { group: "decide" }, { group: "claims" }, { group: "blocked" }]);
  assert.deepEqual(groups.map((entry) => entry.group), ["blocked", "claims", "decide", "notice"]);
});

test("health: everything that can be wrong has a next step with words in both languages", () => {
  assert.equal(L.healthAdvice({ kind: "helper", ok: true }), null);
  for (const kind of ["host", "helper", "guest_tool", "base_image", "image", "cli", "skill", "error", "runtime"]) {
    const advice = L.healthAdvice({ kind, ok: false });
    for (const lang of ["zh", "en"]) assert.ok(interfaceText(lang).has(`advice.${advice}`), `${lang} ${kind}`);
  }
});

test("palette: every word has to match, evidence shows up once something is typed", () => {
  const commands = [{ label: "Go to dev" }, { label: "Stop dev" }, { label: "Evidence e9", also: "e9 jmatrix", deep: true }];
  assert.deepEqual(L.paletteMatches(commands, ""), commands.slice(0, 2));
  assert.deepEqual(L.paletteMatches(commands, "dev stop").map((command) => command.label), ["Stop dev"]);
  assert.deepEqual(L.paletteMatches(commands, "E9").map((command) => command.label), ["Evidence e9"]);
  assert.deepEqual(L.paletteMatches(commands, "nothing"), []);
});

test("views that were pages of their own lead to where they went", () => {
  assert.deepEqual(["tree", "evidence", "log", "inbox", "builder"].map(L.viewOf), ["stations", "records", "records", "inbox", "builder"]);
  assert.equal(L.viewOf("elsewhere"), null);
});

test("marks: each has a shape, a word and an explanation, in both languages", () => {
  const read = (name) => require("node:fs").readFileSync(require("node:path").join(__dirname, "..", "ui", name), "utf8");
  const html = read("index.html");
  const css = read("style.css");
  const marks = ["claimed", "pass", "fail", "inconclusive", "confirmed", "rejected", "waiting", "caused", "already", "regressed", "refuted", "unconfirmed", "accepted", "sensitive", "insensitive", "agent", "user", "moving", "frozen", "busy", "suspended", "off", "failed"];
  const shapes = new Set();
  for (const kind of marks) {
    const shape = new RegExp(`<symbol id="i-m-${kind}"[^>]*>(.*?)</symbol>`).exec(html);
    assert.ok(shape, `no shape for ${kind}`);
    shapes.add(shape[1]);
    assert.ok(css.includes(`.mark.${kind}`), `no colour for ${kind}`);
    for (const lang of ["zh", "en"]) {
      const text = interfaceText(lang);
      assert.ok(text.has(`mark.${kind}`) && text.has(`mark.${kind}.title`), `${lang} ${kind}`);
    }
  }
  assert.equal(shapes.size, marks.length, "no two marks share a shape");
});

test("colours: every pair of text and surface in use meets 4.5 to 1 in both themes", () => {
  const css = require("node:fs").readFileSync(require("node:path").join(__dirname, "..", "ui", "style.css"), "utf8");
  const colours = (from) => {
    const block = css.slice(css.indexOf(from));
    return Object.fromEntries([...block.slice(0, block.indexOf("}")).matchAll(/--([\w-]+):\s*(#[0-9a-f]{6})/g)].map((found) => [found[1], found[2]]));
  };
  const light = colours(":root {");
  const dark = colours(':root[data-theme="dark"] {');
  // The dark colours stand twice, for the system's choice and the forced one.
  assert.deepEqual(colours(':root:not([data-theme="light"]) {'), dark);
  const lightness = (hex) => {
    const [r, g, b] = [1, 3, 5].map((at) => parseInt(hex.slice(at, at + 2), 16) / 255).map((c) => (c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4));
    return 0.2126 * r + 0.7152 * g + 0.0722 * b;
  };
  const ratio = (a, b) => {
    const [high, low] = [lightness(a), lightness(b)].sort((x, y) => y - x);
    return (high + 0.05) / (low + 0.05);
  };
  const pairs = [];
  for (const surface of ["bg", "side", "sunken", "raised", "hover", "select"]) pairs.push(["text", surface], ["muted", surface]);
  for (const surface of ["bg", "raised", "select", "sunken"]) pairs.push(["accent", surface]);
  pairs.push(["on-fill", "accent-fill"], ["text", "agent-tint"], ["text", "you-tint"], ["text", "still-tint"], ["text", "fail-tint"]);
  for (const mark of ["agent", "you", "still", "pass", "fail", "open"]) pairs.push([mark, "bg"], [mark, `${mark}-tint`], [mark, "side"], [mark, "select"], [mark, "sunken"]);
  for (const [name, theme] of [["light", light], ["dark", dark]]) {
    for (const [text, surface] of pairs) assert.ok(ratio(theme[text], theme[surface]) >= 4.5, `${name}: ${text} on ${surface} is ${ratio(theme[text], theme[surface]).toFixed(2)}`);
  }
});

/* ------------------------- the evidence chain against the real answers (0030 §9) */

const half = (id, verdict, role, other, more) => ({ id, verdict, created_at: `2026-01-01T00:00:${id.slice(1).padStart(2, "0")}Z`, check_file: "checks/a.yaml", job: "j1", pair: { id: "x1", role, other, ...more } });

test("signing: the device owner confirms it, and the request says it cannot be undone", () => {
  const [item] = L.pendingItems({ approvals: [{ job: "j", gate: "evidence_sign", env: null, summary: "s" }] }, 0);
  assert.equal(item.needsOwner, true);
  assert.deepEqual(L.approvalFacts(item), { gate: "evidence_sign", env: null, until: "forever", back: "none" });
  for (const lang of ["zh", "en"]) {
    const words = interfaceText(lang);
    for (const key of ["decide.gate.evidence_sign", "grant.allows.evidence_sign"]) assert.ok(words.has(key), `${lang} ${key}`);
  }
});

test("pairs: named by the runtime, from either half, with or without a claim", () => {
  const rows = [half("e1", "fail", "base", "e2", { effect: "caused" }), half("e2", "pass", "head", "e1", { effect: "caused" })];
  const [pair] = L.evidencePairs(rows, null);
  assert.deepEqual([pair.kind, pair.base, pair.head, pair.mark, pair.claim, pair.check], ["compare", { evidence: "e1", result: "fail" }, { evidence: "e2", result: "pass" }, "caused", null, "checks/a.yaml"]);
  assert.deepEqual(L.pairView(rows[0], rows[1], null), L.pairView(rows[1], rows[0], null));
  // The claim about them knows whether the check was confirmed; the pair does not.
  const claims = { claims: [{ id: "k1", check: "checks/a.yaml", effect: "unconfirmed_check", base: "c8", at: "1", head: { evidence: "e2", result: "pass" }, baseline: { evidence: "e1", result: "fail" } }] };
  const both = L.evidencePairs(rows, claims);
  assert.equal(both.length, 1);
  assert.deepEqual([both[0].claim, both[0].mark], ["k1", "unconfirmed"]);
  // The other half was not read: its result is not made up.
  assert.deepEqual(L.pairView(rows[1], null, null).base, { evidence: "e1", result: null });
  // Two verdicts made one by one are a pair only the claim knows of.
  assert.deepEqual(L.evidencePairs([], claims).map((one) => one.kind), ["compare"]);
  // One side came to nothing, or an effect this page does not know.
  for (const effect of ["inconclusive", "from the future"]) assert.equal(L.pairView(half("e2", "inconclusive", "head", "e1", { effect }), null, null).mark, "inconclusive");
  assert.equal(L.pairView({ id: "e3", verdict: "pass" }, null, null), null);
});

test("pairs: a probe says whether the check found the defect, or that it is not known", () => {
  const view = (more) => L.pairView(half("e5", "fail", "defect", "e4", more), half("e4", "pass", "control", "e5", more), null);
  assert.deepEqual([view({ sensitive: true }).kind, view({ sensitive: true }).mark, view({ sensitive: false }).mark, view({}).mark], ["probe", "sensitive", "insensitive", null]);
  assert.deepEqual([view({}).base.evidence, view({}).head.evidence], ["e4", "e5"]);
});

test("verdict: the state before the work and a run with a defect do not speak for the machine", () => {
  const now = (rows, jobs) => (L.latestVerdict(L.stateVerdicts(rows, jobs)) || { row: {} }).row.id;
  assert.equal(now([half("e1", "fail", "base", "e2"), half("e2", "pass", "head", "e1")]), "e2");
  assert.equal(now([half("e4", "pass", "control", "e5"), half("e5", "fail", "defect", "e4")]), "e4");
  // While it runs, or when it never finished, which half it was is not known.
  const loose = [{ id: "e1", verdict: "pass", created_at: "1", job: "j0" }, { id: "e6", verdict: "fail", created_at: "2", job: "j6" }];
  assert.equal(now(loose, [{ job: "j6", kind: "verify.compare" }]), "e1");
  assert.equal(now(loose, [{ job: "j6", kind: "verify.run" }]), "e6");
});

test("trust: a checkpoint is not marked failed for a defect put in on purpose", () => {
  const tree = { env: "dev", nodes: [{ id: "dev:c1", kind: "auto", evidence: [{ id: "e4", verdict: "pass" }, { id: "e5", verdict: "fail" }] }] };
  const marked = L.markDefects(tree, [half("e4", "pass", "control", "e5"), half("e5", "fail", "defect", "e4")]);
  assert.equal(L.nodeVerdict(tree.nodes[0]), "fail");
  assert.equal(L.nodeVerdict(marked.nodes[0]), "pass");
  assert.equal(marked.nodes[0].evidence.length, 2, "it is still listed");
  assert.equal(L.markDefects(tree, []), tree);
  assert.equal(L.markDefects(null, [half("e5", "fail", "defect", "e4")]), null);
});

test("check: all of it is shown, and what changed since it was accepted", () => {
  const ops = (now, before) => L.checkLines(now, before).map((line) => line.op + line.text);
  assert.deepEqual(ops("a\nb\n", null), ["a", "b", ""]);
  assert.deepEqual(ops("a\nx\nc\nd", "a\nb\nc"), ["a", "-b", "+x", "c", "+d"]);
  assert.deepEqual(ops("a", "a"), ["a"]);
  // Whatever the change: without what was taken out it is the file now, and
  // without what was put in it is the one accepted.
  const lines = "a b c d e f g".split(" ");
  for (let seed = 1; seed < 200; seed += 1) {
    const pick = (n) => Array.from({ length: (seed * n) % 9 }, (_, i) => lines[(seed * n * (i + 3) + i * i) % 7]).join("\n");
    const [now, before] = [pick(5), pick(7)];
    const all = L.checkLines(now, before);
    assert.equal(all.filter((line) => line.op !== "-").map((line) => line.text).join("\n"), now, `now ${seed}`);
    assert.equal(all.filter((line) => line.op !== "+").map((line) => line.text).join("\n"), before, `before ${seed}`);
  }
  // Too large to line up: still all of both.
  const big = (mark) => Array.from({ length: 2100 }, (_, n) => `${mark}${n}`).join("\n");
  assert.equal(L.checkLines(big("a"), big("b")).length, 4200);
});

test("paths: whole ones only, said field by field", () => {
  assert.equal(L.homeOf("/Users/lin/Library/Application Support/Sysemble"), "/Users/lin");
  assert.equal(L.homeOf("/Volumes/x/sysemble"), null);
  const read = (text, ending) => L.hostPath(text, "/Users/lin", ending);
  assert.equal(read(" '/a/my file.tar' ").path, "/a/my file.tar");
  assert.equal(read("~/x//y/").path, "/Users/lin/x/y");
  assert.deepEqual(["", "a/b", "/a/../b", "/a\nb", "/", "~lin/x"].map((text) => read(text).problem), ["empty", "relative", "dots", "odd", "empty", "relative"]);
  assert.equal(L.hostPath("~/x", null).problem, "relative");
  assert.equal(read("/k/id_ed25519", ".pub").problem, "ending");
  assert.deepEqual(L.exportDraft("e7", { out: "/x", format: "bundle", lang: "es" }).args, { id: "e7", out: "/x", format: "bundle", lang: "es" });
  assert.equal(L.exportDraft("e7", { out: "/x", format: "junit", lang: "es" }).args.lang, null);
  assert.deepEqual(L.signDraft("/x", { key: "/k.pub", identity: " " }), { problems: [], args: { dir: "/x", key: "/k.pub", identity: null } });
  assert.deepEqual(L.signDraft("/x", { key: "", identity: "a".repeat(201) }).problems.map((one) => one.code), ["empty", "long"]);
  assert.deepEqual(L.replayDraft({ bundle: "/b", stateId: "rs-0123456789ab" }), { problems: [], args: { bundle: "/b", stateId: "rs-0123456789ab", signers: null, withheld: null } });
  assert.deepEqual(L.replayDraft({ bundle: "b", stateId: "", signers: "s" }).problems.map((one) => one.field), ["bundle", "signers", "stateId"]);
});

test("images: a reference keeps its name, a raw disk needs one", () => {
  assert.deepEqual(L.imageDraft({ image: "sysemble-vm:0.5.0", name: "left over", out: "/o.tar" }), { problems: [], args: { image: "sysemble-vm:0.5.0", out: "/o.tar", name: null } });
  assert.deepEqual(L.imageDraft({ image: "/d/disk.img", name: "debian:12.5.0", out: "/o.tar" }).args, { image: "/d/disk.img", out: "/o.tar", name: "debian:12.5.0" });
  assert.deepEqual(L.imageDraft({ image: "/d/disk.img", name: "", out: "" }).problems.map((one) => one.field), ["out", "name"]);
  assert.deepEqual(L.imageDraft({ image: "debian", out: "/o" }).problems.map((one) => one.code), ["image"]);
  const snap = { setup: { image: { status: "ready", version: "0.5.0" } }, stations: [{ status: { image: "sysemble-vm:0.5.0" } }, { status: { image: "other:1.0.0" } }, { status: null }] };
  assert.deepEqual(L.knownImages(snap), ["other:1.0.0", "sysemble-vm:0.5.0"]);
  assert.deepEqual(L.knownImages(null), []);
});

test("offline: the machines still on the network are named", () => {
  const view = (name, state, network) => ({ list: { name, state }, status: { channels: { network } } });
  assert.deepEqual(L.onTheNetwork([view("a", "ready", "on"), view("b", "ready", "off"), view("c", "stopped", "on"), { list: { name: "d", state: "ready" }, status: null }]), ["a"]);
});

test("jobs: what the evidence chain's jobs left, never better than it is", () => {
  const of = (kind, result) => L.jobOutcome({ kind, state: "succeeded", result });
  const base = { checkpoint: "c1", evidence: "e1", result: "fail" };
  const head = { checkpoint: "c2", evidence: "e2", result: "pass" };
  assert.equal(of("verify.compare", { base, head, effect: "caused", check_confirmed: true }).mark, "caused");
  assert.equal(of("verify.compare", { base, head, effect: "caused", check_confirmed: false }).mark, "unconfirmed");
  // Bad news does not wait for a confirmation.
  assert.equal(of("verify.compare", { base, head, effect: "refuted", check_confirmed: false }).mark, "refuted");
  assert.deepEqual([of("verify.compare", { base, head: null, effect: "inconclusive" }).head, of("verify.compare", { base, head: null, effect: "inconclusive" }).mark], [null, "inconclusive"]);
  const probe = of("verify.probe", { control: { evidence: "e1", result: "fail" }, evidence: null, result: null, sensitive: null, why: "w", defect: { name: "d" } });
  assert.deepEqual([probe.kind, probe.head, probe.mark, probe.why], ["probe", null, null, "w"]);
  assert.equal(of("evidence.sign", { evidence: "e7", key_fingerprint: "SHA256:x", identity: "lin" }).key, "SHA256:x");
  assert.equal(of("checkpoint.export", { file: "/x", bytes: 1, manifest_sha256: "m" }).withheld.length, 0);
  assert.equal(of("image.import", { image: "a:1.0.0", kind: "disk", dir: "/d", already_there: true }).again, true);
  assert.equal(of("checkpoint.import", { state: { id: "rs-1" }, already_there: false }).state.id, "rs-1");
  assert.equal(of("verify.run", { evidence: "e1" }), null);
  assert.deepEqual(of("audit.run", { image: "out/disk.raw", verdict: "fail", detail: "does not hold: one-root-account (high): toor", report: {} }), { is: "audit", image: "out/disk.raw", verdict: "fail", detail: "does not hold: one-root-account (high): toor" });
  assert.equal(of("audit.run", {}).verdict, "inconclusive");
  assert.equal(L.jobOutcome({ kind: "verify.compare", result: null }), null);
  assert.equal(L.jobOutcome(null), null);
});

test("replay: outcome, first difference, how the state is tied, and whose list of signers", () => {
  const view = L.replayView({
    outcome: "differs", evidence: "e9", verdict: "fail", at: "t", job: "j",
    original: { evidence: "e7", verdict: "pass", signature: { signed: true, signer: "lin", signers: "bundle" } },
    state: { id: "rs-1", tied_by: "names" },
    first_difference: { run: 1, step: 3, kind: "assert exec", field: "exit_code", original: 0, replayed: null, may_vary: "command" },
    environment_differences: ["runtime"],
  });
  assert.deepEqual([view.outcome, view.original, view.tied, view.weak, view.list, view.signer], ["differs", "e7", "names", true, "bundle", "lin"]);
  assert.deepEqual(view.first, { run: 1, step: 3, kind: "assert exec", field: "exit_code", original: "0", replayed: "—", why: "command" });
  const plain = L.replayView({ outcome: "reproduced", state: { tied_by: "state_digest" }, original: { signature: { signed: true, signers: "given" } } });
  assert.deepEqual([plain.outcome, plain.weak, plain.list, plain.first], ["reproduced", false, "given", null]);
  // Nothing unknown is taken for good.
  const odd = L.replayView({ outcome: "splendid", state: { tied_by: "luck" }, original: {} });
  assert.deepEqual([odd.outcome, odd.tied, odd.weak, odd.list], ["incomplete", "other", true, "none"]);
});

test("texts: every word for the evidence chain is there in both languages", () => {
  const keys = [
    ...["reproduced", "differs", "incomplete"].flatMap((one) => [`replay.${one}`, `replay.${one}.about`]),
    ...["state_digest", "input_digests", "names", "other"].map((one) => `replay.tied.${one}`),
    ...["given", "bundle", "none"].map((one) => `replay.list.${one}`),
    ...["time", "hardware", "command"].map((one) => `replay.vary.${one}`),
    ...["verdict", "reason", "exit_code", "steps", "runs", "other"].map((one) => `replay.field.${one}`),
    ...["empty", "relative", "dots", "odd", "ending", "long", "state", "image", "name"].map((one) => `path.problem.${one}`),
    ...L.EXPORT_FORMATS.map((one) => `out.format.${one}`),
    ...["verify.replay", "evidence.sign", "image.export", "image.import", "checkpoint.export", "checkpoint.import"].map((one) => `job.kind.${one}`),
    ...["evidence.export", "evidence.sign", "image.export", "image.import", "checkpoint.export", "checkpoint.import", "state.rm", "verify.replay"].flatMap((one) => [`op.${one}`, `op.${one}.tried`]),
    ...["replay", "checkpoint", "image", "state"].map((one) => `carry.failed.${one}`),
  ];
  for (const lang of ["zh", "en"]) {
    const words = interfaceText(lang);
    assert.deepEqual(keys.filter((key) => !words.has(key)), [], lang);
  }
});

/* ----------------------- what a step looked at, and the software (0035, 0036) */

test("outside: what the checker saw, and only what it saw", () => {
  const look = (probe, verdict) => L.outsideLook({ verdict: verdict || "pass", probe: { from: "checker", elapsed_ms: 3, ...probe } });
  assert.deepEqual(look({ seen: "open", tcp: 443, by: "syn_ack" }), { wanted: null, seen: "open", said: "open", port: 443, how: null, code: null, offered: [], typed: false, ms: 3, silent: false });
  assert.deepEqual(["reset", "icmp_3_13", "odd", undefined].map((by) => [look({ seen: "closed", tcp: 1, by }).how, look({ seen: "closed", tcp: 1, by }).code]), [["reset", null], ["unreachable", 13], [null, null], [null, null]]);
  const wanted = (params) => L.outsideLook({ params, probe: { from: "checker", seen: "closed", tcp: 1 } }).wanted;
  assert.deepEqual([wanted({ probe: { tcp: 1, expect: "closed" } }), wanted({ probe: { ssh_password: "refused" } }), wanted(null)], ["closed", "refused", null]);
  // Silence is said to be silence, also where the check lets it pass.
  assert.deepEqual([look({ seen: "no_answer", tcp: 1 }).silent, look({ seen: "no_answer", tcp: 1 }, "inconclusive").silent, look({ seen: "closed", tcp: 1 }).silent], [true, false, false]);
  assert.deepEqual([["publickey"], ["publickey", "keyboard-interactive"], ["password"]].map((offered) => look({ seen: "methods", offered }).typed), [false, true, true]);
  assert.equal(look({ seen: "something new" }).seen, "other");
  // The port assertion of check/v2 looks from within a network, not from outside.
  assert.equal(L.outsideLook({ probe: { net: "lan", address: "10.0.0.2", port: 80, outcome: "open", elapsed_ms: 3 } }), null);
  assert.equal(L.outsideLook({}), null);
});

test("every port: what is open, and what of it the check does not allow", () => {
  const step = (open, tcp_only, more) => ({ params: { probe: { tcp_only } }, probe: { from: "runtime", seen: "every_port", elapsed_ms: 13400, ports: { open, open_count: open.length, closed: 65535 - open.length, no_answer: 0, ...more } } });
  assert.deepEqual(L.everyPort(step([22, 8080], [22])), { open: [22, 8080], count: 2, closed: 65533, silent: 0, extra: [8080], s: 14 });
  assert.deepEqual(L.everyPort(step([], [])).extra, []);
  assert.deepEqual(L.everyPort(step([22], undefined)).extra, [22]);
  assert.equal(L.everyPort(step([1], [1], { open_count: 5000 })).count, 5000);
  assert.equal(L.everyPort({ probe: { from: "checker", seen: "open", tcp: 1 } }), null);
  assert.equal(L.everyPort({}), null);
  assert.equal(L.outsideLook(step([22], [22])), null);
  for (const lang of ["zh", "en"]) {
    const words = interfaceText(lang);
    assert.deepEqual(["from", "open", "none", "extra", "rest", "more"].filter((key) => !words.has(`ports.${key}`)), [], lang);
  }
});

test("a look at a disk: what does not hold, the worst first, and what says nothing", () => {
  const rule = (id, severity, outcome, exam, count, accepted, first) => ({ id, severity, outcome, exam, planted: 59, noticed: exam === "missed" ? 58 : 59, count, accepted, first });
  const record = {
    file: "audit.json",
    sha256: "ab",
    declared: "Fieldbox 0.3",
    counts: { pass: 20, fail: 3, not_applicable: 2, not_answered: 2, unexamined: 0 },
    openscap: null,
    statement: "s",
    open: [
      rule("all-accepted", "critical", "fail", "noticed", 2, 2, []),
      rule("says-there-is-none", "high", "not_applicable", "missed", 0, 0, []),
      rule("found-nothing-and-missed", "high", "not_answered", "missed", 0, 0, []),
      rule("no-answer", "medium", "not_answered", "not_examined", 0, 0, []),
      rule("medium-one", "medium", "fail", "noticed", 1, 0, ["a"]),
      rule("worst", "critical", "fail", "missed", 9, 1, ["x", "y", "z"]),
    ],
  };
  const view = L.auditView({ audit: record }, [{ id: "worst", title: "T", why: "W" }]);
  assert.deepEqual(view.lines.map((line) => [line.id, line.state]), [["worst", "found"], ["medium-one", "found"], ["found-nothing-and-missed", "unanswered"], ["no-answer", "unanswered"], ["says-there-is-none", "missed"], ["all-accepted", "accepted"]]);
  // What it missed is said of each, whatever else is said.
  assert.deepEqual(view.lines.map((line) => line.blind), [true, false, true, false, true, false]);
  assert.deepEqual({ ...view.lines[0] }, { id: "worst", title: "T", why: "W", severity: "critical", state: "found", blind: true, planted: 59, noticed: 58, n: 8, accepted: 1, first: ["x", "y", "z"], more: 5 });
  // Without the runtime's titles a rule keeps its own name.
  assert.equal(view.lines[1].title, "medium-one");
  assert.deepEqual([view.pass, view.fail, view.unanswered, view.na, view.declared, view.scap], [20, 3, 2, 2, "Fieldbox 0.3", null]);
  assert.deepEqual(L.auditView({ audit: { ...record, openscap: { content: "ssg-debian13-ds.xml", profile: "cis_level1_server", counts: { pass: 200, fail: 80, not_applicable: 9 } } } }, null).scap, { content: "ssg-debian13-ds.xml", profile: "cis_level1_server", pass: 200, fail: 80 });
  assert.equal(L.auditView({ sbom: {} }, []), null);
  assert.equal(L.auditView({ audit: { file: null } }, []), null);
  for (const lang of ["zh", "en"]) {
    const words = interfaceText(lang);
    const keys = ["of", "of.none", "counts", "table", "severity.critical", "severity.high", "severity.medium", "severity.low", "where.more", "unanswered", "blind", "accepted", "accepted.some", "scap", "file", "statement"];
    assert.deepEqual(keys.filter((key) => !words.has(`audit.${key}`)), [], lang);
  }
});

test("software: the inventories of a verdict, and which of a pair can be compared", () => {
  const record = (n) => ({ components: n });
  const of = (...steps) => ({ runs: [{ run: 1, steps }, { run: 2, steps: [{ sbom: record(99) }] }] });
  assert.deepEqual(L.inventoriesOf(of({ kind: "boot" }, { sbom: record(3) })), [{ target: null, record: { components: 3 } }]);
  assert.deepEqual(L.inventoriesOf({ runs: [] }), []);
  assert.deepEqual(L.inventoriesOf(null), []);
  const one = of({ sbom: record(1) });
  const two = of({ target: "a", sbom: record(1) }, { target: "b", sbom: record(2) });
  assert.deepEqual(L.inventoryPairs(one, one), { ask: [null], half: false });
  assert.deepEqual(L.inventoryPairs(two, two), { ask: ["a", "b"], half: false });
  assert.deepEqual(L.inventoryPairs(two, of({ target: "b", sbom: record(2) })), { ask: ["b"], half: true });
  assert.deepEqual(L.inventoryPairs(one, of()), { ask: [], half: true });
  assert.deepEqual(L.inventoryPairs(of(), of()), { ask: [], half: false });
});

test("software: a long list is cut, and says by how much", () => {
  const item = (n) => ({ name: `p${n}`, version: "1", purl: `pkg:deb/debian/p${n}@1` });
  const view = L.inventoryDiff({ added: Array.from({ length: 5 }, (_, n) => item(n)), removed: [], changed: [{ name: "ssl", from: "1", to: "2", arch: null }], same: 7, statement: "s" }, 3);
  assert.deepEqual(view.groups.map((group) => [group.key, group.n, group.lines.length, group.more]), [["changed", 1, 1, 0], ["added", 5, 3, 2]]);
  assert.deepEqual(view.groups[0].lines[0], { sign: "~", text: "ssl 1 → 2", title: null });
  assert.deepEqual(L.inventoryDiff({ added: [], removed: [], changed: [], same: 7 }, 3).groups, []);
});

test("software: the page's sentence stands for the runtime's own, word for word", () => {
  const fs = require("node:fs");
  const path = require("node:path");
  const source = fs.readFileSync(path.join(__dirname, "../../../crates/sysemble-api/src/methods/inventory.rs"), "utf8");
  const said = /SBOM_STATEMENT: &str = "([^"]+)"/.exec(source)[1];
  assert.equal(L.statementKnown(said), true);
  assert.equal(L.statementKnown(`${said} And more.`), false);
});

test("evidence: the judged disk is named only where one was judged", () => {
  const sha = "ab12".repeat(16);
  assert.deepEqual(L.judgedState({ origin: { workspace: "dev", checkpoint: "c8" }, machine: { checkpoint_sha256: sha } }), { sha256: sha, short: "ab12ab12ab12…", checkpoint: "dev:c8" });
  assert.equal(L.judgedState({ origin: { workspace: "dev", checkpoint: "c8" }, machine: {} }), null);
  assert.equal(L.judgedState({ origin: { workspace: "dev", checkpoint: "c8" } }), null);
});

test("states: removing one is asked first and cannot be undone", () => {
  const what = L.confirmation("state_rm", {});
  assert.deepEqual([what.danger, what.undo], [true, "none"]);
  const keys = [...what.effects.map((code) => `effect.${code}`), "ask.state_rm.title", "ask.state_rm.go", ...["open", "closed.reset", "closed.unreachable", "closed.plain", "no_answer", "methods", "let_in", "other", "wanted.open", "wanted.closed", "wanted.refused"].map((one) => `look.${one}`), "software.added", "software.removed", "software.changed", "reason.no_inventory"];
  for (const lang of ["zh", "en"]) assert.deepEqual(keys.filter((key) => !interfaceText(lang).has(key)), [], lang);
});

/* ------------------------------ ports opened on this Mac, sound (design 0029) */

const opening = (host_port, guest_port, since, more) => ({ env: "dev", target: null, host: "127.0.0.1", host_port, guest_port, since: `2026-12-25T10:0${since}:00Z`, by: "agent", ...more });

test("forwards: listed newest first with their address, and nothing where there are none", () => {
  const given = [opening(18000, 8000, 1), opening(49213, 5432, 3, { by: "user" }), opening(18081, 81, 1)];
  const before = JSON.stringify(given);
  const rows = L.forwardRows(given);
  assert.deepEqual(rows.map((row) => [row.address, row.guestPort, row.by]), [
    ["127.0.0.1:49213", 5432, "user"],
    ["127.0.0.1:18000", 8000, "agent"],
    ["127.0.0.1:18081", 81, "agent"],
  ]);
  assert.equal(JSON.stringify(given), before, "the snapshot is left as it was");
  // The same port numbers in two machines are two forwards.
  assert.notEqual(rows[1].key, L.forwardRows([opening(18000, 8000, 1, { target: "main" })])[0].key);
  // `env.status` has no `forwards` when there are none.
  for (const none of [undefined, null, []]) assert.deepEqual(L.forwardRows(none), []);
});

test("forwards: offered where one can get in, and only while the machine runs", () => {
  const view = (state) => ({ list: { name: "dev", state } });
  assert.deepEqual(L.forwardOffer(view("ready"), null, null), { enabled: true });
  for (const state of ["stopped", "starting", "stopping", "checkpointing", "failed"]) assert.deepEqual(L.forwardOffer(view(state), null, null), { enabled: false }, state);

  const running = { name: "main", state: "running" };
  const sort = (backend, mode) => ({ backend, devices: L.targetDevices({ backend, peer: mode ? { network: { mode } } : undefined }) });
  assert.deepEqual(L.forwardOffer(view("ready"), running, sort("peer", "ssh")), { enabled: true });
  assert.deepEqual(L.forwardOffer(view("ready"), { ...running, state: "stopped" }, sort("peer", "ssh")), { enabled: false });
  // Never: no network card, inside the workspace, or not known what it is.
  assert.equal(L.forwardOffer(view("ready"), running, sort("peer", "none")), null);
  assert.equal(L.forwardOffer(view("ready"), running, sort("emulated")), null);
  assert.equal(L.forwardOffer(view("ready"), running, null), null);
});

test("forwards: the ports as typed, each wrong one named", () => {
  const draft = (guest, host) => L.forwardDraft({ guest, host });
  assert.deepEqual(draft("8000", ""), { problems: [], args: { guestPort: 8000, hostPort: null } });
  assert.deepEqual(draft(" 1 ", "65535"), { problems: [], args: { guestPort: 1, hostPort: 65535 } });
  assert.deepEqual(draft("65535", "1024").args, { guestPort: 65535, hostPort: 1024 });
  // Digits as a Chinese input method types them.
  assert.deepEqual(draft("８０００", "").args, { guestPort: 8000, hostPort: null });
  const codes = (guest, host) => draft(guest, host).problems.map((item) => `${item.field}:${item.code}`);
  assert.deepEqual(codes("", ""), ["guest:empty"]);
  for (const wrong of ["0", "65536", "80a", "-1", "8.0", "1e3", "8000 9000", "0x50"]) assert.deepEqual(codes(wrong, ""), ["guest:guest"], wrong);
  // Below 1024 needs privileges; 0 is said by leaving it empty.
  for (const wrong of ["0", "80", "1023", "65536", "auto"]) assert.deepEqual(codes("80", wrong), ["host:host"], wrong);
  assert.deepEqual(codes("", "80"), ["guest:empty", "host:host"]);
  assert.deepEqual(L.forwardDraft(undefined).problems.length, 1);
});

test("approvals: a forward and a target that reaches out are read from the runtime's own sentence", () => {
  assert.deepEqual(L.forwardAsked("open 127.0.0.1:18000 on this Mac to port 8000 of workspace dev"), { address: "127.0.0.1:18000", guestPort: 8000, target: null, env: "dev" });
  assert.deepEqual(L.forwardAsked("open a free port of 127.0.0.1 on this Mac to port 80 of target main of workspace dev"), { address: null, guestPort: 80, target: "main", env: "dev" });
  assert.deepEqual(L.forwardAsked("open 127.0.0.1:18000 on this computer to port 8000 of workspace dev"), { address: "127.0.0.1:18000", guestPort: 8000, target: null, env: "dev" });
  assert.deepEqual(L.outboundAsked("start target main of workspace dev with a network card that reaches out"), { target: "main", env: "dev" });
  // Anything else is not taken apart; the page then shows the sentence whole.
  for (const other of ["", null, "open 0.0.0.0:18000 on this Mac to port 8000 of workspace dev", "start workspace dev with its network on"]) {
    assert.equal(L.forwardAsked(other), null);
    assert.equal(L.outboundAsked(other), null);
  }
  for (const lang of ["zh", "en"]) {
    const words = interfaceText(lang);
    for (const key of ["decide.gate.forward.named", "decide.gate.forward.free", "decide.gate.outbound.named", "grant.allows.forward.named", "grant.allows.forward.free", "grant.allows.outbound.named"]) assert.ok(words.has(key), `${lang} ${key}`);
  }
  // These are the sentences the runtime writes.
  const runtime = (file) => require("node:fs").readFileSync(require("node:path").join(__dirname, "..", "..", "..", "crates", "sysemble-runtime", "src", file), "utf8");
  assert.ok(runtime("supervisor/forwards.rs").includes('"open {from} on {THIS_COMPUTER} to port {guest_port} of {machine}"'));
  assert.ok(runtime("server/approvals.rs").includes('"start target {target} of workspace {env} with a network card that reaches out"'));
});

test("approvals: the network gate holds two different things, and each says how far it goes", () => {
  const items = L.pendingItems({ approvals: [
    { job: "j1", gate: "network", method: "env.up", env: "dev", summary: "s", requested_at: "1" },
    { job: "j2", gate: "network", method: "target.up", env: "dev", summary: "s", requested_at: "2" },
    { job: "j3", gate: "forward", method: "env.forward", env: "dev", summary: "s", requested_at: "3" },
  ] }, 0);
  assert.deepEqual(items.map(L.grantOf), ["network", "outbound", "forward"]);
  assert.deepEqual(items.map((item) => L.approvalFacts(item).until), ["stopped", "this_start", "closed_with"]);
  assert.ok(items.every((item) => !item.needsOwner), "approving these does not ask the device owner");
  for (const lang of ["zh", "en"]) {
    const words = interfaceText(lang);
    for (const item of items) {
      const facts = L.approvalFacts(item);
      for (const key of [`decide.gate.${facts.gate}`, `grant.allows.${facts.gate}`, `grant.until.${facts.until}`, `grant.back.${facts.back}`]) assert.ok(words.has(key), `${lang} ${key}`);
    }
  }
});

test("records: a forward's row says which one was opened or closed", () => {
  const read = (summary, method) => L.forwardRecord({ method: method || "env.forward", summary });
  assert.deepEqual(read("forward: add 127.0.0.1:18000 -> 8000 (approved)"), { act: "open", target: null, address: "127.0.0.1:18000", guestPort: 8000 });
  // Asked for without a port, and not opened yet.
  assert.deepEqual(read("forward: add main 127.0.0.1:0 -> 80", "target.forward"), { act: "open", target: "main", address: null, guestPort: 80 });
  assert.deepEqual(read("forward: remove 127.0.0.1:18000"), { act: "close", target: null, address: "127.0.0.1:18000", guestPort: null });
  assert.deepEqual(read("forward: closed main 127.0.0.1:18080 -> 80 (the machine is stopped)", "target.forward"), { act: "close", target: "main", address: "127.0.0.1:18080", guestPort: 80 });
  assert.equal(read("something new"), null);
  assert.equal(read("forward: add 127.0.0.1:18000 -> 8000", "env.up"), null);
  assert.equal(L.forwardRecord(null), null);
  assert.equal(L.recordKind({ method: "env.forward" }), L.recordKind({ method: "target.forward" }));
});

test("targets: what this start was given is known only of a peer, and only when it was given", () => {
  assert.deepEqual(L.targetDevices({ backend: "peer", peer: { network: { mode: "ssh" }, outbound: true, sound: true } }), { network: "ssh", outbound: true, sound: true });
  assert.deepEqual(L.targetDevices({ backend: "peer", peer: { network: { mode: "none" } } }), { network: "none", outbound: false, sound: false });
  assert.equal(L.targetDevices({ backend: "emulated" }), null);
  const answer = { ok: true, data: { backend: "peer", window: null, forwards: [opening(18080, 80, 1, { target: "main" })] } };
  const known = L.targetKnown(null, "dev", "main", answer, 5);
  assert.equal(known.forwards.length, 1);
  // One read that failed does not take the forwards off the page.
  assert.equal(L.targetKnown(known, "dev", "main", null, 6).forwards.length, 1);
});

test("texts: both languages have the same entries, those for forwards and sound among them", () => {
  const source = require("node:fs").readFileSync(require("node:path").join(__dirname, "..", "ui", "i18n.js"), "utf8");
  const [zh, en] = [["  const zh = {", "  const en = {"], ["  const en = {", "  const DICTS"]].map(([from, to]) =>
    [...source.slice(source.indexOf(from), source.indexOf(to)).matchAll(/^ {4}"([^"]+)":/gm)].map((found) => found[1]),
  );
  assert.ok(zh.length > 1000);
  assert.deepEqual(zh.filter((key) => !en.includes(key)), [], "only in Chinese");
  assert.deepEqual(en.filter((key) => !zh.includes(key)), [], "only in English");
  assert.equal(new Set(zh).size, zh.length, "no entry stands twice");
  const wanted = [
    ...["guest", "host"].flatMap((one) => [`forward.${one}`, `forward.problem.${one}`]),
    ...["forward.guest.hint.target", "forward.host.hint"],
    ...["forward.problem.empty", "forward.menu", "forward.title", "forward.by.agent", "forward.by.user", "forward.did.open", "forward.did.close", "rules.gate.forward", "detail.sound.on", "detail.network.outbound"],
    ...["env.forward", "target.forward"].flatMap((one) => [`op.${one}`, `op.${one}.tried`, `job.kind.${one}`]),
    ...["peer", "emulated"].map((one) => `detail.backend.${one}`),
  ];
  assert.deepEqual(wanted.filter((key) => !zh.includes(key)), []);
  // Design 0029 §8: what a program in a target has to listen on.
  for (const lang of ["zh", "en"]) assert.ok(interfaceText(lang).t("forward.guest.hint.target").includes("0.0.0.0"), lang);
});

test("forwards: the page asks logic.js for every one of these decisions", () => {
  const app = require("node:fs").readFileSync(require("node:path").join(__dirname, "..", "ui", "app.js"), "utf8");
  const count = (text) => app.split(text).length - 1;
  assert.equal(count("logic.forwardRows("), 1, "the rows");
  assert.equal(count("logic.forwardOffer("), 1, "whether it is offered");
  assert.equal(count('"env_forward"'), 1, "one place sends the requests");
  assert.equal(count("forward.list"), 0, "no reading of its own: the forwards come with the status");
  // A program that listens only on loopback is out of reach in a target, not in a workspace.
  assert.equal(count('hint: target ? t("forward.guest.hint.target") : null'), 1);
});

/* ------------------------------ machines kept with their memory (design 0028) */

const memory = (more) => ({ suspended: true, since: "2026-12-25T03:00:00.000Z", bytes: 68000000, supported: true, resumable: true, ...more });
const suspended = (state, status, more) => ({ list: { name: "dev", state, owner: "user", suspended: true, ...more }, status: { state, memory_mb: 2048, display: { width: 1280, height: 800 }, suspend: memory(), ...status } });
const peerTarget = (name, more) => ({ name, state: "running", memory_mb: 1024, display: true, peer: true, kept: null, ...more });
const keptTarget = (name, more) => peerTarget(name, { state: "stopped", kept: L.keptMemory(memory(more)) });

test("suspend: what is kept, and from the row alone when the status was not read", () => {
  assert.deepEqual(L.keptMemory(memory()), { since: "2026-12-25T03:00:00.000Z", bytes: 68000000, resumable: true, reason: null });
  assert.deepEqual(L.keptMemory(memory({ resumable: false, reason: "another host" })), { since: "2026-12-25T03:00:00.000Z", bytes: 68000000, resumable: false, reason: "another host" });
  for (const none of [null, undefined, {}, { suspended: false, supported: true }]) assert.equal(L.keptMemory(none), null);
  assert.deepEqual(L.keptOf({ list: { name: "dev", state: "stopped", suspended: true }, status: null }), { since: null, bytes: null, resumable: true, reason: null });
  assert.equal(L.keptOf(machine("stopped", "user")), null);
  assert.equal(L.keptOf(null), null);
});

test("suspend: a suspended workspace is worded as such, never as stopped, and on the way there and back", () => {
  assert.equal(L.machineState(suspended("stopped")), "suspended");
  assert.equal(L.controlOf(suspended("stopped")), "suspended");
  assert.equal(L.machineState(suspended("stopping")), "suspending");
  assert.equal(L.machineState(suspended("starting")), "resuming");
  assert.equal(L.controlOf(suspended("starting")), "busy");
  // What the page is having done wins over the state read before it.
  assert.equal(L.machineState(machine("ready", "user"), "suspend"), "suspending");
  assert.equal(L.machineState(suspended("stopped"), "resume"), "resuming");
  assert.equal(L.machineState(suspended("stopped"), "discard"), "suspended");
  assert.equal(L.machineState(machine("stopped", "user")), "stopped");
  assert.equal(L.machineState(machine("starting", "agent")), "starting");
  assert.equal(L.machineState(machine("ready", "user", { helper: { paused: true } })), "paused");
  for (const lang of ["zh", "en"]) {
    const words = interfaceText(lang);
    const said = ["suspended", "suspending", "resuming", "stopped"].map((state) => words.t(`state.${state}`));
    assert.equal(new Set(said).size, 4, said.join());
  }
});

test("suspend: offered in the user's hands on a machine that runs, and why not where it cannot be", () => {
  const view = (more, owner) => machine("ready", owner || "user", { display: { width: 1, height: 1 }, suspend: { suspended: false, supported: true }, ...more });
  assert.deepEqual(L.suspendOffer(view(), null, null), { enabled: true, reason: null });
  assert.deepEqual(L.suspendOffer(view({}, "agent"), null, null), { enabled: false, reason: null, takeover: true }, "in the agent's hands it says what is missing");
  assert.equal(L.suspendOffer(view({ display: null }, "agent"), null, null), null);
  assert.deepEqual(L.suspendOffer(view({ suspend: { suspended: false, supported: false, reason: "no such luck" } }, "agent"), null, null), { enabled: false, reason: "no such luck" }, "taking over would not help");
  assert.equal(L.suspendOffer(view({ display: null }), null, null), null, "no display");
  assert.equal(L.suspendOffer(suspended("stopped"), null, null), null, "it is already");
  // The runtime says no, or says nothing: greyed, with the reason there is.
  assert.deepEqual(L.suspendOffer(view({ suspend: { suspended: false, supported: false, reason: "no such luck" } }), null, null), { enabled: false, reason: "no such luck" });
  assert.deepEqual(L.suspendOffer(view({ suspend: { suspended: false } }), null, null), { enabled: false, reason: null });
  assert.deepEqual(L.suspendOffer(view({ suspend: undefined }), null, null), { enabled: false, reason: null });

  const target = peerTarget("main");
  const known = (data) => L.targetKnown(null, "dev", "main", { ok: true, data }, 5);
  assert.deepEqual(L.suspendOffer(view(), target, known({ backend: "peer", suspend: { suspended: false, supported: true } })), { enabled: true, reason: null });
  assert.deepEqual(L.suspendOffer(view(), target, known({ backend: "peer", suspend: { suspended: false, supported: false, reason: "r" } })), { enabled: false, reason: "r" });
  assert.equal(L.suspendOffer(view(), target, known({ backend: "emulated" })), null, "an emulated target");
  assert.equal(L.suspendOffer(view(), target, null), null, "not read yet");
  assert.equal(L.suspendOffer(view(), { ...target, state: "stopped" }, known({ backend: "peer" })), null);
  // A workspace without a display can still have a peer target.
  assert.deepEqual(L.suspendOffer(view({ display: null }), target, known({ backend: "peer", suspend: { suspended: false, supported: true } })), { enabled: true, reason: null });
});

test("suspend: the peer targets go before their workspace and come back after it", () => {
  const targets = [peerTarget("a"), peerTarget("box", { peer: false }), keptTarget("b"), peerTarget("c"), peerTarget("off", { state: "stopped" })];
  assert.deepEqual(L.suspendSteps("suspend", null, targets), ["a", "c", null]);
  assert.deepEqual(L.suspendSteps("suspend", null, []), [null]);
  assert.deepEqual(L.suspendSteps("suspend", null, null), [null], "targets that were not read");
  assert.deepEqual(L.suspendSteps("suspend", "a", targets), ["a"]);
  // One that cannot go on here is left as it is.
  assert.deepEqual(L.suspendSteps("resume", null, [keptTarget("a"), keptTarget("b", { resumable: false }), peerTarget("off", { state: "stopped" })]), [null, "a"]);
  assert.deepEqual(L.suspendSteps("resume", "a", targets), ["a"]);
  // Only its own memory: the targets stay suspended.
  assert.deepEqual(L.suspendSteps("discard", null, targets), [null]);
  // The most that is written, for the sheet.
  assert.equal(L.stepsMemory(["a", "c", null], suspended("ready"), targets), 4096);
  assert.equal(L.stepsMemory(["a"], suspended("ready"), targets), 1024);
});

test("suspend: it stops at the first that is refused and says what went through", async () => {
  const run = async (refuseAt) => {
    const sent = [];
    const told = [];
    const outcome = await L.runSteps(["a", "b", null], async (step) => {
      sent.push(step);
      return step === refuseAt ? { ok: false, error: { code: "SYSEMBLE_BUSY", message: "m", next: "n" } } : { ok: true, data: { bytes: 7 } };
    }, async (step) => told.push(step));
    return { sent, told, outcome };
  };
  const whole = await run("nobody");
  assert.deepEqual(whole.sent, ["a", "b", null]);
  assert.deepEqual(whole.told, whole.sent);
  assert.deepEqual(whole.outcome, { done: [{ step: "a", data: { bytes: 7 } }, { step: "b", data: { bytes: 7 } }, { step: null, data: { bytes: 7 } }], failed: null });
  const half = await run("b");
  assert.deepEqual(half.sent, ["a", "b"], "the workspace is not asked");
  assert.deepEqual(half.outcome.done.map(({ step }) => step), ["a"]);
  assert.deepEqual(half.outcome.failed, { step: "b", error: { code: "SYSEMBLE_BUSY", message: "m", next: "n" } });
  // No answer at all is no success either.
  assert.deepEqual((await L.runSteps([null], async () => null)).failed, { step: null, error: null });
});

test("suspend: what a suspended machine's page offers", () => {
  const actions = L.machineActions(suspended("stopped"));
  assert.deepEqual([actions.primary, actions.resume, actions.stop, actions.terminal, actions.discard], [null, true, true, false, null]);
  const stuck = L.machineActions(suspended("stopped", { suspend: memory({ resumable: false }) }));
  assert.deepEqual([stuck.primary, stuck.resume, stuck.stop], [null, false, true]);
  const stopped = L.machineActions(machine("stopped", "user"));
  assert.deepEqual([stopped.primary, stopped.resume, stopped.stop], ["start", false, false]);
  // A handback waits for the targets that are suspended.
  assert.deepEqual(L.machineActions(machine("ready", "user"), [peerTarget("a"), keptTarget("b")]).waits, ["b"]);
  assert.deepEqual(L.machineActions(machine("ready", "user"), [peerTarget("a")]).waits, []);
  assert.deepEqual(L.machineActions(machine("ready", "user")).waits, []);
  assert.deepEqual(L.forwardOffer(suspended("stopped"), null, null), { enabled: false });

  // A target goes on only in a workspace that runs.
  const kept = L.keptMemory(memory());
  assert.equal(L.resumeOffer(machine("ready", "user"), kept), "yes");
  assert.equal(L.resumeOffer(suspended("stopped"), kept), "suspended");
  assert.equal(L.resumeOffer(machine("stopped", "user"), kept), "stopped");
  assert.equal(L.resumeOffer(suspended("starting"), kept), "busy");
  assert.equal(L.resumeOffer(machine("ready", "user"), L.keptMemory(memory({ resumable: false }))), "not_here");
  for (const lang of ["zh", "en"]) for (const why of ["suspended", "stopped", "busy"]) assert.ok(interfaceText(lang).has(`kept.needs.${why}`), `${lang} ${why}`);
});

test("suspend: the targets of a workspace that does not run are listed while something is kept", () => {
  const all = [peerTarget("a", { state: "stopped" }), keptTarget("b"), peerTarget("box", { state: "paused", peer: false })];
  const names = (view) => L.listedTargets(view, all).map((target) => target.name);
  assert.deepEqual(names(machine("ready", "agent")), ["a", "b", "box"]);
  assert.deepEqual(names(suspended("stopped")), ["a", "b", "box"]);
  // After the app was quit: the workspace is stopped, its target still suspended.
  assert.deepEqual(names(machine("stopped", "user")), ["b"]);
  assert.deepEqual(L.listedTargets(machine("ready", "agent"), null), []);
  assert.equal(L.readsTargets(machine("ready", "agent")), true);
  assert.equal(L.readsTargets(suspended("stopped")), true);
  assert.equal(L.readsTargets(machine("stopped", "user")), true);
  assert.equal(L.readsTargets(machine("stopped", "agent")), false);
  assert.equal(L.readsTargets(machine("archived", "user")), false);
});

test("suspend: the sheets say what is lost, what stays and what is closed", () => {
  const whole = L.confirmation("suspend", { target: false });
  assert.deepEqual([whole.danger, whole.undo], [false, "suspend"]);
  assert.deepEqual(whole.effects, ["memory_to_disk", "memory_back", "goes_on_later", "ways_in_and_credentials", "no_handback"]);
  // The credentials are the workspace's: a target alone does not take them off.
  assert.deepEqual(L.confirmation("suspend", { target: true }).effects.slice(3), ["ways_in_close", "no_handback_of_env"]);
  assert.deepEqual(L.confirmation("drop_memory", { kept: 0 }), { act: "drop_memory", danger: true, effects: ["memory_lost", "stopped_as_kept"], undo: "none" });
  assert.deepEqual(L.confirmation("drop_memory", { kept: 2 }).effects.slice(-1), ["kept_targets_stay"]);
  // Stopping a suspended workspace drops its memory and that of its targets.
  const down = L.confirmation("down", { suspended: true, kept: 1, targets: 0 });
  assert.deepEqual([down.danger, down.effects, down.undo], [true, ["memory_dropped", "disk_as_kept", "targets_memory_dropped"], "down_suspended"]);
  assert.ok(!L.confirmation("down", { suspended: true, kept: 0 }).effects.includes("targets_memory_dropped"));
  assert.ok(L.confirmation("down", { running: true, kept: 1 }).effects.includes("targets_memory_dropped"));
  assert.ok(!L.confirmation("down", { running: true, kept: 0 }).effects.includes("targets_memory_dropped"));
  const back = L.confirmation("restore", { suspended: true, kept: 1, mine: true });
  assert.deepEqual(back.effects, ["disk_only", "disk_replaced", "memory_dropped", "targets_lost", "repo_stays"]);
  for (const lang of ["zh", "en"]) {
    const words = interfaceText(lang);
    for (const said of [whole, L.confirmation("suspend", { target: true }), L.confirmation("drop_memory", { kept: 1 }), down, back]) {
      for (const key of [`undo.${said.undo}`, ...said.effects.map((code) => `effect.${code}`), ...(said.act === "suspend" ? [] : [`ask.${said.act}.title`, `ask.${said.act}.go`])]) assert.ok(words.has(key), `${lang} ${key}`);
    }
    for (const key of ["ask.suspend.title", "ask.suspend.title.with", "ask.suspend.first", "ask.suspend.go", "effect.memory_to_disk.all", "effect.memory_back.all"]) assert.ok(words.has(key), `${lang} ${key}`);
  }
});

test("records: suspending a machine is read from the runtime's own sentences, in both languages", () => {
  const read = (summary, method) => L.suspendRecord({ method: method || "env.suspend", summary });
  assert.deepEqual(read("suspend: 挂起（连同内存）"), { act: "suspend", target: null });
  assert.deepEqual(read("suspend: suspend with its memory"), { act: "suspend", target: null });
  assert.deepEqual(read("suspend: resume"), { act: "resume", target: null });
  assert.deepEqual(read("suspend: t1 resume", "target.suspend"), { act: "resume", target: "t1" });
  assert.deepEqual(read("suspend: t1 继续运行", "target.suspend"), { act: "resume", target: "t1" });
  assert.deepEqual(read("suspend: t1 discard the suspended memory", "target.suspend"), { act: "discard", target: "t1" });
  assert.deepEqual(read("t1: 挂起的内存丢弃了（停机）", "target.suspend"), { act: "dropped.stop", target: "t1" });
  assert.deepEqual(read("suspended memory dropped (restore)"), { act: "dropped.restore", target: null });
  assert.equal(read("something new"), null);
  assert.equal(read("suspend: resume", "env.down"), null);
  assert.equal(L.suspendRecord(null), null);
  assert.equal(L.recordKind({ method: "target.suspend" }), L.recordKind({ method: "env.suspend" }));

  // These are the sentences the runtime writes, and each has its words here.
  const fs = require("node:fs");
  const path = require("node:path");
  const english = JSON.parse(fs.readFileSync(path.join(__dirname, "..", "..", "..", "crates", "sysemble-api", "i18n", "en", "runtime.json"), "utf8"));
  const sentences = Object.entries(english).filter(([zh]) => ["挂起（连同内存）", "继续运行", "丢弃挂起的内存", "上一次挂起没有做完，存到一半的内存删掉了"].includes(zh) || zh.startsWith("挂起的内存丢弃了"));
  assert.equal(sentences.length, 8);
  for (const [zh, en] of sentences) {
    const said = read(`t1: ${zh}`, "target.suspend");
    assert.ok(said, zh);
    assert.deepEqual(read(`t1: ${en}`, "target.suspend"), said, en);
    for (const lang of ["zh", "en"]) {
      const words = interfaceText(lang);
      assert.ok(words.has(`suspend.did.${said.act}`) && words.has(`event.suspend.${said.act.split(".")[0]}`), `${lang} ${said.act}`);
    }
  }
  for (const lang of ["zh", "en"]) for (const act of ["suspend", "resume", "discard"]) assert.ok(interfaceText(lang).has(`suspend.tried.${act}`), `${lang} ${act}`);
});

test("timeline: suspending and going on are rows, on the target's own as well", () => {
  const row = (seq, method, summary, result) => ({ seq, ts: `2026-01-01T00:0${seq}:00Z`, target: "dev", method, result: result || "ok", session: "app", summary });
  const history = [
    row(1, "target.suspend", "suspend: t1 suspend with its memory"),
    row(2, "env.suspend", "suspend: suspend with its memory"),
    row(3, "env.suspend", "suspend: resume", "SYSEMBLE_BUSY"),
    row(4, "env.suspend", "suspend: resume"),
  ];
  const keys = (target) => L.machineTimeline({ tree: null, env: "dev", history, target }).rows.map((one) => one.key);
  assert.deepEqual(keys(null), ["event:4", "event:2", "event:1"], "what was refused is no event");
  assert.deepEqual(keys("t1"), ["event:1"]);
});

test("suspend: the page asks logic.js, and sends from one place", () => {
  const app = require("node:fs").readFileSync(require("node:path").join(__dirname, "..", "ui", "app.js"), "utf8");
  const count = (text) => app.split(text).length - 1;
  assert.equal(count('"env_suspend"'), 1);
  assert.equal(count('"target_suspend"'), 1);
  assert.equal(count("logic.runSteps("), 1, "the order is not made up again");
  assert.equal(count("t(`state.${stateOf(view)}`)"), 0, "a suspended machine would be worded as stopped");
});

/* ------------ machines installed from a disc, local images (design 0031) */

const readFrom = (...parts) => require("node:fs").readFileSync(require("node:path").join(__dirname, "..", ...parts), "utf8");
const GIB = 1024 ** 3;
const installing = (more) => ({
  name: "deb", state: "stopped", cpus: 2, memory_mb: 4096, disk_bytes: 20 * GIB, disc: { file: "deb.iso", attached: true }, disks: [], boots: 1,
  window: { known: true, as_of: "2026-01-01T00:00:00Z", open: false, fullscreen: false }, ...more,
});

// The words as they stand in i18n.js, language by language: `t` and `has`
// would say an English word for one that is missing.
function dictionaries() {
  const text = readFrom("ui", "i18n.js");
  const read = (name) => {
    const at = text.indexOf(`  const ${name} = {`);
    return require("node:vm").runInNewContext(`(${text.slice(text.indexOf("{", at), text.indexOf("\n  };", at) + 4)})`);
  };
  return { zh: read("zh"), en: read("en") };
}

test("install: the form holds to the limits and defaults of the runtime's own types", () => {
  const types = readFrom("..", "..", "crates", "sysemble-api", "src", "methods", "install.rs");
  const constant = (name) => Number(new RegExp(`pub const ${name}: \\w+ = ([0-9]+);`).exec(types)[1]);
  assert.deepEqual(
    [L.INSTALL.diskMax, L.INSTALL.envDiskMax, L.INSTALL.disksMax, L.INSTALL.cpus, L.INSTALL.memory],
    ["INSTALL_DISK_GB_MAX", "ENV_DISK_GB_MAX", "EXTRA_DISKS_MAX", "INSTALL_CPUS_DEFAULT", "INSTALL_MEMORY_MB_DEFAULT"].map(constant),
  );
  const start = types.slice(types.indexOf("pub struct InstallStartParams"), types.indexOf("impl MethodParams for InstallStartParams"));
  assert.ok(start.includes(`range(min = 1, max = ${L.INSTALL.cpusMax})`) && start.includes(`range(min = ${L.INSTALL.memoryMin})`));
  assert.ok(L.INSTALL.disk >= 1 && L.INSTALL.disk <= L.INSTALL.diskMax);
});

test("install: what was typed becomes the arguments, and each wrong field is named", () => {
  const draft = (more) => L.installDraft({ name: "deb", iso: "/Users/lin/deb.iso", disk: "20", cpus: "2", memory: "4096", ...more }, "/Users/lin");
  assert.deepEqual(draft({}), { problems: [], args: { name: "deb", iso: "/Users/lin/deb.iso", diskGb: 20, cpus: 2, memoryMb: 4096 } });
  assert.equal(draft({ iso: "~/Downloads/a b.iso" }).args.iso, "/Users/lin/Downloads/a b.iso");
  assert.equal(draft({ iso: "file:///Users/lin/a%20b.iso" }).args.iso, "/Users/lin/a b.iso");
  // Left empty, the runtime takes its own; the size of the disk it has to be told.
  assert.deepEqual([draft({ cpus: "", memory: " " }).problems, draft({ cpus: "", memory: " " }).args.cpus, draft({ memory: "" }).args.memoryMb], [[], null, null]);
  assert.equal(draft({ disk: "２０" }).args.diskGb, 20, "typed with a Chinese input method");
  const wrong = (more) => draft(more).problems.map((item) => `${item.field}:${item.code}`);
  assert.deepEqual(wrong({ name: "" }), ["name:empty"]);
  for (const name of ["Deb", "1deb", "a/b", "a b", "a".repeat(33), "装"]) assert.deepEqual(wrong({ name }), ["name:name"], name);
  assert.deepEqual(wrong({ iso: "deb.iso" }), ["iso:relative"]);
  for (const disk of ["", "0", "65", "1.5", "-1", "ten"]) assert.deepEqual(wrong({ disk }), ["disk:between"], disk);
  assert.deepEqual(draft({ disk: "65" }).problems, [{ field: "disk", code: "between", least: 1, most: 64 }]);
  assert.deepEqual(wrong({ cpus: "9", memory: "511" }), ["cpus:between", "memory:least"]);
  assert.deepEqual(L.installDraft({}, null).problems.map((item) => item.field), ["name", "iso", "disk"]);
});

test("install: a disk to add is empty, or a stick that is written to only when that was chosen", () => {
  assert.deepEqual(L.blankDraft({ size: "8" }), { problems: [], args: { sizeGb: 8, image: null, readonly: null } });
  assert.deepEqual(L.blankDraft({ size: "65" }).problems, [{ field: "size", code: "between", least: 1, most: 64 }]);
  const stick = (form) => L.stickDraft(form, "/Users/lin");
  assert.deepEqual(stick({ image: "/a/stick.img", mode: "rw" }), { problems: [], args: { sizeGb: null, image: "/a/stick.img", readonly: false } });
  for (const mode of ["ro", undefined, "", "other"]) assert.equal(stick({ image: "/a/stick.img", mode }).args.readonly, true);
  assert.deepEqual(stick({ image: "" }).problems, [{ field: "image", code: "empty" }]);
});

test("grow: only larger where the page knows the size, and never past the limit", () => {
  assert.deepEqual(L.growDraft({ disk: "40" }, 20 * GIB, 64), { problems: [], args: { diskGb: 40 } });
  for (const disk of ["20", "19"]) assert.deepEqual(L.growDraft({ disk }, 20 * GIB, 64).problems, [{ field: "disk", code: "larger" }]);
  assert.equal(L.growDraft({ disk: "21" }, 20 * GIB + 1, 64).problems.length, 0);
  assert.deepEqual(L.growDraft({ disk: "65" }, 20 * GIB, 64).problems, [{ field: "disk", code: "between", least: 1, most: 64 }]);
  // A workspace's size is not known here: the runtime says so if it is wrong.
  assert.deepEqual(L.growDraft({ disk: "1" }, null, 1024), { problems: [], args: { diskGb: 1 } });
  assert.equal(L.growDraft({ disk: "1025" }, null, 1024).problems.length, 1);
});

const { mainDiskOf, diskUseOf } = require("../ui/logic.js");

test("grow: the size a workspace's disk has now is the runtime's word, or none", () => {
  assert.equal(mainDiskOf({ status: { disk_bytes: 68719476736 } }), 68719476736);
  for (const view of [null, {}, { status: null }, { status: {} }, { status: { disk_bytes: 0 } }]) {
    assert.equal(mainDiskOf(view), null);
    assert.equal(diskUseOf(view), null);
  }
  // What the file takes is another number, and one can be known without it.
  assert.equal(diskUseOf({ status: { disk_bytes: 68719476736 } }), null);
  assert.equal(diskUseOf({ status: { disk_bytes: 68719476736, disk_used_bytes: 1503238553 } }), 1503238553);
  assert.equal(diskUseOf({ status: { disk_bytes: 68719476736, disk_used_bytes: 0 } }), 0);
  assert.equal(diskUseOf({ status: { disk_used_bytes: 5 } }), null);
});

test("grow: offered for a workspace that is stopped, with the reason where it is not", () => {
  const view = (state, more) => ({ list: { name: "dev", state, owner: "agent", ...more }, status: {} });
  for (const state of ["stopped", "failed"]) assert.deepEqual(L.growOffer(view(state), null), { enabled: true, why: null }, state);
  for (const state of ["ready", "starting", "stopping", "checkpointing", "creating"]) assert.deepEqual(L.growOffer(view(state), null), { enabled: false, why: "running" }, state);
  assert.deepEqual(L.growOffer(view("stopped", { suspended: true }), null), { enabled: false, why: "suspended" });
  assert.equal(L.growOffer(view("stopped"), { name: "t1" }), null, "a target's disk is its definition's");
  assert.equal(L.growOffer(null, null), null);
  for (const words of Object.values(dictionaries())) assert.ok(words["grow.menu.running"] && words["grow.menu.suspended"]);
  // The command to run afterwards is taken from the runtime's own note.
  const english = JSON.parse(readFrom("..", "..", "crates", "sysemble-api", "i18n", "en", "runtime.json"));
  const [zh, en] = Object.entries(english).find(([text]) => text.includes("resize2fs"));
  for (const note of [zh, en]) assert.equal(L.notedCommand(note), "sudo resize2fs /dev/vda");
  assert.equal(L.notedCommand("nothing to run"), null);
});

test("install: what can be done follows the state, one thing at a time", () => {
  const can = (more, act) => L.installActions(installing(more), act || null);
  assert.deepEqual(can({ state: "running" }), { busy: false, stop: true, start: false, finish: "yes", abandon: true, disks: false, attach: false });
  assert.deepEqual(can({ state: "stopped" }), { busy: false, stop: false, start: true, finish: "yes", abandon: true, disks: true, attach: true });
  // Being made into an image, nothing else is done to it.
  assert.deepEqual(can({ state: "finishing" }), { busy: true, stop: false, start: false, finish: null, abandon: false, disks: false, attach: false });
  assert.equal(can({ state: "running" }, "stop").busy, true);
  const disk = (kind) => ({ id: "d1", kind, bytes: GIB, readonly: false });
  assert.equal(can({ disks: [disk("blank")] }).finish, "blank");
  assert.equal(can({ disks: [disk("removable")] }).finish, "yes", "a stick is no part of the image");
  assert.equal(can({ disks: Array(4).fill(disk("removable")) }).attach, false);
});

test("install: its window has the buttons every machine's has", () => {
  const window = L.saidWindow(installing({}).window);
  assert.deepEqual(window, { known: true, open: false, fullscreen: false, asOf: "2026-01-01T00:00:00Z" });
  assert.equal(L.saidWindow(undefined), null);
  assert.deepEqual(L.windowControls({ window, mine: true, running: true, sending: null, busy: false }).buttons.map((button) => button.act), ["open"]);
  assert.equal(L.windowControls({ window, mine: true, running: false, sending: null, busy: false }), null);
});

test("install: sizes as an installer gives them, and a refusal in the form's own words", () => {
  assert.equal(L.decimalSize(20 * GIB), "21.5 GB");
  assert.equal(L.decimalSize(737456128), "737 MB");
  assert.equal(L.decimalSize(undefined), "0 MB");
  const labels = { iso: "安装盘", name: "名字" };
  assert.equal(L.fieldNamed("iso：`/x.iso` 不在，或者到不了", labels), "安装盘：`/x.iso` 不在，或者到不了");
  assert.equal(L.fieldNamed("iso: `/x.iso` is not there", { iso: "Disc" }), "Disc: `/x.iso` is not there");
  // Only the beginning, and only what is a field of this form.
  assert.equal(L.fieldNamed("disk：太小", labels), "disk：太小");
  assert.equal(L.fieldNamed("名字 `debian` 已经有一份本机镜像在用", labels), "名字 `debian` 已经有一份本机镜像在用");
  assert.equal(L.fieldNamed("constructor: x", labels), "constructor: x");
  assert.equal(L.fieldNamed(undefined, labels), "");
});

test("install: progress, the memory it takes, and what draws the page again", () => {
  assert.equal(L.installProgress(installing({})), null);
  assert.deepEqual(L.installProgress(installing({ progress: { done_bytes: GIB, total_bytes: 3 * GIB } })), { done: GIB, total: 3 * GIB, percent: 33 });
  assert.equal(L.installProgress({ progress: { done_bytes: 5, total_bytes: 4 } }).percent, 100);
  assert.equal(L.installProgress({ progress: { done_bytes: 0, total_bytes: 0 } }), null);

  const line = "Workspaces: 1 taking budget (at most 4), memory 2048 / 16384 MiB";
  const used = (installs) => L.machineBudget(line, [null, L.installMachines(installs)]).used;
  assert.equal(used([installing({ state: "running" })]), 2048 + 4096);
  assert.equal(used([installing({ state: "stopped" }), installing({ state: "finishing" })]), 2048, "one that does not run takes none");
  assert.equal(used(undefined), 2048);

  assert.equal(L.machineBudget(line, [L.installMachines([], [{ name: "deb", memory_mb: 4096 }])]).used, 2048 + 4096, "one that is only beginning has its share");

  const seen = (window, more) => L.installsKey({ list: [installing({ window: { ...installing({}).window, ...window }, ...more })] });
  assert.equal(seen({}), seen({ as_of: "2026-01-01T00:00:09Z" }));
  assert.notEqual(seen({}), seen({ open: true }));
  assert.notEqual(seen({}), seen({}, { state: "running" }));
  assert.notEqual(seen({ known: false }), seen({ known: false, as_of: "2026-01-01T00:00:09Z" }), "shown while it is not confirmed");
  assert.notEqual(L.installsKey(null), L.installsKey({ list: [] }));
});

test("install: one whose disc is still being read is shown, once, whoever asked for it", () => {
  const said = (name, more) => ({ name, phase: "reading_disc", since: "2026-01-01T00:00:00Z", cpus: 2, memory_mb: 4096, disk_bytes: 20 * GIB, disc: { path: "/d.iso", file: "d.iso", bytes: 4 * GIB }, progress: { done_bytes: GIB, total_bytes: 4 * GIB }, ...more });
  assert.deepEqual(L.installsBeginning(undefined, new Map(), undefined), []);
  // This page has asked and the runtime has not said anything yet.
  assert.deepEqual(L.installsBeginning([], new Map([["deb", "start"], ["rpm", "stop"], ["image:old", "image_rm"]]), []), [{ name: "deb", said: null }]);
  assert.deepEqual(L.installsBeginning([said("deb")], new Map([["deb", "start"]]), []), [{ name: "deb", said: said("deb") }]);
  // Another window has asked, or this one was opened again meanwhile.
  assert.equal(L.installsBeginning([said("deb")], new Map(), []).length, 1);
  // It is there now: it has a row of its own.
  assert.deepEqual(L.installsBeginning([said("deb")], new Map([["deb", "start"]]), [installing({ name: "deb" })]), []);
  assert.equal(L.installProgress(said("deb")).percent, 25);
  const types = readFrom("..", "..", "crates", "sysemble-api", "src", "methods", "install.rs");
  assert.ok(types.includes("ReadingDisc") && types.includes("Starting"));
});

test("install: what ends, loses or deletes something is asked first, and says so", () => {
  const ask = L.confirmation;
  const cut = ask("install_cut", { running: true });
  assert.deepEqual([cut.danger, cut.effects[0]], [true, "power_cut"]);
  assert.deepEqual(ask("install_abandon", { running: false }), { act: "install_abandon", danger: true, effects: ["install_gone", "install_files_stay"], undo: "none" });
  assert.equal(ask("install_abandon", { running: true }).effects[0], "power_cut");
  const finish = ask("install_finish", { running: true, disc: true });
  assert.deepEqual([finish.danger, finish.effects], [false, ["try_without_disc", "power_off_first", "install_read_through", "install_becomes_image", "install_files_stay"]]);
  assert.deepEqual(ask("install_finish", { running: false, disc: false }).effects, finish.effects.slice(2));
  assert.deepEqual([ask("install_detach").danger, ask("install_detach").undo], [true, "none"]);
  assert.deepEqual([ask("image_rm").danger, ask("image_rm").undo], [true, "none"]);
  for (const [lang, words] of Object.entries(dictionaries())) {
    for (const said of [cut, finish, ask("install_abandon", { running: true }), ask("install_detach"), ask("image_rm")]) {
      for (const key of [`undo.${said.undo}`, `ask.${said.act}.title`, `ask.${said.act}.go`, ...said.effects.map((code) => `effect.${code}`)]) assert.ok(words[key], `${lang} ${key}`);
    }
  }
});

test("quit: an installation machine that would lose its power is named", () => {
  const plan = (more) => ({ needs_confirmation: true, running_envs: [], running_jobs: [], running_installs: [], finishing_installs: [], message: "", ...more });
  assert.deepEqual(L.quitSays(plan({ running_installs: ["deb"] })), { title: "install", stops: false, cuts: ["deb"], breaks: [] });
  assert.deepEqual(L.quitSays(plan({ finishing_installs: ["arch"] })), { title: "finishing", stops: false, cuts: [], breaks: ["arch"] });
  assert.deepEqual(L.quitSays(plan({ running_envs: ["dev"], running_installs: ["deb"] })), { title: "one", stops: true, cuts: ["deb"], breaks: [] });
  assert.equal(L.quitSays(plan({ running_jobs: ["j1"], running_installs: ["deb"] })).stops, true);
  // As it was before: a host that says nothing of them.
  assert.deepEqual(L.quitSays({ running_envs: ["a", "b"], running_jobs: [] }), { title: "many", stops: true, cuts: [], breaks: [] });
  assert.deepEqual(L.quitSays({ running_envs: [], running_jobs: ["j1"] }).title, "jobs");
  for (const [lang, words] of Object.entries(dictionaries())) {
    for (const key of ["one", "many", "jobs", "install", "finishing"]) assert.ok(words[`quit.title.${key}`], `${lang} ${key}`);
    assert.ok(words["quit.cuts"].includes("{names}") && words["quit.breaks"].includes("{names}"), lang);
  }
});

test("records: rows about installations are read from the runtime's own sentences, in both languages", () => {
  const english = JSON.parse(readFrom("..", "..", "crates", "sysemble-api", "i18n", "en", "runtime.json"));
  const words = dictionaries();
  const parts = { name: "deb", file: "debian 13（1）.iso", gb: "20", disk: "d1" };
  const fill = (text) => text.replace(/\{(\w+)\}/g, (whole, name) => parts[name]);
  const acts = new Set();
  for (const [act, zh, en] of L.INSTALL_ROWS) {
    assert.equal(english[zh], en, `the runtime does not say this: ${zh}`);
    acts.add(act);
    const method = act === "env_grow" ? "env.grow" : act.startsWith("image_") ? act.replace("_", ".") : "install.any";
    for (const sentence of [zh, en]) {
      const said = L.installRecord({ method, summary: fill(sentence) });
      assert.equal(said && said.act, act, sentence);
      for (const [whole, name] of sentence.matchAll(/\{(\w+)\}/g)) assert.equal(said[name], parts[name], sentence + whole);
    }
    for (const [lang, all] of Object.entries(words)) {
      for (const form of ["did", "tried"]) {
        const text = all[`install.${form}.${act}`];
        assert.ok(text && text.includes("{who}"), `${lang} ${form} ${act}`);
        // It leaves nothing out that the runtime's own sentence has.
        for (const [whole] of zh.matchAll(/\{(\w+)\}/g)) assert.ok(text.includes(whole), `${lang} ${form} ${act} ${whole}`);
      }
    }
  }
  assert.equal(acts.size, L.INSTALL_ROWS.length);
  // Every sentence the handler can write is among them.
  const handler = readFrom("..", "..", "crates", "sysemble-runtime", "src", "server", "installs.rs");
  const body = handler.slice(handler.indexOf("pub(super) fn sentence("), handler.indexOf("pub(super) fn outcome("));
  const written = [...body.matchAll(/"([^"\n]*[\u4e00-\u9fff][^"\n]*)"/g)].map((found) => found[1]);
  assert.deepEqual(written.filter((text) => !L.INSTALL_ROWS.some(([, zh]) => zh === text)), []);
  assert.equal(new Set(written).size, L.INSTALL_ROWS.length);

  // What came of it stands after the sentence.
  assert.deepEqual({ ...L.installRecord({ method: "install.finish", summary: `finish installation deb as a local image, sha256 ${"a".repeat(64)}` }) }, { act: "finish", name: "deb" });
  assert.equal(L.installRecord({ method: "image.grow", summary: `本机镜像 deb 扩容到 40 GB，sha256 ${"a".repeat(64)}` }).gb, "40");
  // Not such a row, or not as expected.
  assert.equal(L.installRecord({ method: "image.export", summary: "delete local image deb" }), null);
  assert.equal(L.installRecord({ method: "install.start", summary: "start" }), null);
  assert.equal(L.installRecord(null), null);
  // Done in its window or by the system: the runtime's sentence, as for the others.
  assert.deepEqual(L.windowRecord({ method: "install.window", session: "ui:window", summary: "window closed (close button)" }), { text: "window closed (close button)" });
  assert.equal(L.recordKind({ method: "install.window" }), "control");
  assert.equal(L.recordKind({ method: "install.start" }), "machine");
  assert.deepEqual([L.markedPlace("install:deb"), L.markedPlace("image:deb"), L.markedPlace("deb"), L.markedPlace("")], [{ kind: "install", name: "deb" }, { kind: "image", name: "deb" }, null, null]);
});

test("timeline: a grown disk is a row of its workspace", () => {
  const row = { seq: 1, ts: "2026-01-01T00:01:00Z", target: "dev", method: "env.grow", result: "ok", session: "app", summary: "workspace main disk grown to 64 GB" };
  assert.deepEqual(L.machineTimeline({ tree: null, env: "dev", history: [row] }).rows.map((one) => one.key), ["event:1"]);
  for (const words of Object.values(dictionaries())) assert.ok(words["event.env.grow"].includes("{gb}"));
});

test("texts: the pages on installations are whole in both languages", () => {
  const { zh, en } = dictionaries();
  const ours = Object.keys(en).filter((key) => /^(installs|install|limages|grow|place|quit)\./.test(key));
  assert.ok(ours.length > 150, String(ours.length));
  const holes = (text) => [...new Set([...text.matchAll(/\{\w+\}/g)].map((found) => found[0]))].sort();
  for (const key of ours) {
    assert.ok(zh[key], `zh ${key}`);
    assert.deepEqual(holes(zh[key]), holes(en[key]), `zh ${key}`);
  }
  assert.deepEqual(Object.keys(zh).filter((key) => !(key in en)), []);
  // Every word this page says by name is there, too.
  const app = readFrom("ui", "app.js");
  const page = app.slice(app.indexOf("  const installsOf = "), app.indexOf("/* ---------------------------------------------------- Settings: health */"));
  const named = [...page.matchAll(/\bt\((?:[^()"]*\? )?"([\w.]+)"/g)].map((found) => found[1]);
  assert.ok(named.length > 50);
  assert.deepEqual([...new Set(named)].filter((key) => !en[key]), []);
});

test("install: every command is sent from one place, with the names the host takes", () => {
  const app = readFrom("ui", "app.js");
  const shell = readFrom("src-tauri", "src", "shell.rs");
  const count = (text) => app.split(text).length - 1;
  const camel = (name) => name.replace(/_(\w)/g, (whole, letter) => letter.toUpperCase());
  const takes = (command) => {
    const found = new RegExp(`async fn ${command}\\(([^)]*)\\)`).exec(shell);
    assert.ok(found && shell.includes(`            ${command},`), command);
    return [...found[1].matchAll(/^\s+(\w+): (?!tauri)/gm)].map((one) => camel(one[1])).sort();
  };
  const args = (draft, ...more) => [...Object.keys(draft.args), ...more].sort();
  assert.deepEqual(takes("install_start"), args(L.installDraft({}, null)));
  assert.deepEqual(takes("install_attach"), args(L.blankDraft({ size: "1" }), "name"));
  assert.deepEqual(takes("install_attach"), args(L.stickDraft({ image: "/a" }), "name"));
  for (const command of ["install_grow", "image_grow"]) assert.deepEqual(takes(command), args(L.growDraft({ disk: "2" }, 1, 64), "name"));
  assert.deepEqual(takes("env_grow"), args(L.growDraft({ disk: "2" }, 1, 64), "env"));
  assert.deepEqual(takes("install_window"), [...Object.keys(L.windowRequest("open")), "name"].sort());
  assert.deepEqual([takes("install_stop"), takes("install_resume"), takes("install_detach"), takes("install_finish")], [["force", "name"], ["disc", "name"], ["disk", "name"], ["name"]]);
  for (const command of ["install_list", "install_start", "install_window", "install_finish", "install_abandon", "install_grow", "image_list", "env_grow"]) assert.equal(count(`"${command}"`), 1, command);
  // Cutting the power is never what pressing the button turns into.
  assert.equal(count("force: true"), 1);
  assert.ok(app.includes('askAboutInstall(install, "cut", "install_stop", { force: true })'));
  assert.equal(count("logic.installActions("), 1);
});
