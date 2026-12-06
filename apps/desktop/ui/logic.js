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
  function treeRows(tree, options) {
    const depth = Math.max(1, (options && options.depth) || TREE_DEPTH);
    const all = Boolean(options && options.all);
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
      if (count === 0) {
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

  const api = { redrawKey, newestFirst, treeRows, nodeVerdict, treeOrder, TREE_DEPTH };
  if (typeof module === "object" && module.exports) module.exports = api;
  else root.SysembleLogic = api;
})(typeof window === "undefined" ? globalThis : window);
