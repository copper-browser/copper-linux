// from Sources/Search/Fork/MCP/Page.swift:610 Page.console
// The recorder's log (page/console_early.js, the page's world) as JSON text,
// read defensively: the list sits where the page can put anything in it.
() => { try {
  var logs = window.__copperLogs; if (!Array.isArray(logs)) return '[]';
  return JSON.stringify(Array.prototype.slice.call(logs, -200).map(function (l) {
    return { level: String(l && l.level).slice(0, 10), text: String(l && l.text).slice(0, 4000) }; }));
} catch (e) { return '[]'; } }
