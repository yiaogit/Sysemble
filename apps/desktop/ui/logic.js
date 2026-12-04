// Decisions the main window makes that need no page to check: when to
// redraw, and in what order to list things.
//
// Loaded by index.html before app.js. The tests in ../ui-tests load the same
// file with Node, so nothing here may touch the document.
((root) => {
  "use strict";

  // Views whose text contains relative times ("12 min ago"). Only these are
  // redrawn when the minute changes; the others show no such text.
  const CLOCKED_VIEWS = new Set(["inbox", "stations", "log"]);

  // The page is rebuilt whenever this string changes, and a rebuild closes an
  // open menu and drops the keyboard focus. So it may change only when what
  // is on screen would: the runtime's answer, the view, the language, the
  // set of things waiting for the user (an entry can expire with time alone)
  // and, for views that show relative times, the minute.
  function redrawKey({ snapshot, view, lang, inboxIds, nowMs }) {
    const minute = CLOCKED_VIEWS.has(view) ? Math.floor(nowMs / 60000) : 0;
    return JSON.stringify([snapshot, view, lang, inboxIds, minute]);
  }

  // The runtime lists jobs by id, which says nothing about time.
  function newestFirst(jobs) {
    return [...jobs].sort((a, b) => String(b.created_at).localeCompare(String(a.created_at)));
  }

  const api = { redrawKey, newestFirst };
  if (typeof module === "object" && module.exports) module.exports = api;
  else root.SysembleLogic = api;
})(typeof window === "undefined" ? globalThis : window);
