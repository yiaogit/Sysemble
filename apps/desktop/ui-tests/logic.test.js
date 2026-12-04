// Run with: node --test apps/desktop/ui-tests/logic.test.js
"use strict";

const test = require("node:test");
const assert = require("node:assert/strict");
const { redrawKey, newestFirst } = require("../ui/logic.js");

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
  for (const view of ["inbox", "stations", "log"]) {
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
  assert.equal(app.split("logic.newestFirst(").length - 1, 1, "the to-do list orders jobs in one place");
  assert.ok(!/Math\.floor\(now\.getTime\(\) \/ 60000\)/.test(app), "no second clock-based redraw rule in app.js");

  const logicAt = page.indexOf('<script src="logic.js">');
  const appAt = page.indexOf('<script src="app.js">');
  assert.ok(logicAt > 0 && appAt > logicAt, "index.html loads logic.js before app.js");
});
