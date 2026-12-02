// from Sources/Search/Fork/MCP/Tools.swift:744 Tools.evaluate
// browser_evaluate, in the page's own world. `f` is the agent's function, or
// a plain expression, spliced in by page::evaluate. The element (page/mark.js
// put `token` on it) is found through open shadow roots, and unmarked. A
// function is called (with the element); an expression is its own value.
// Either way a Promise is awaited, and the answer is text: a string as it
// is, anything else as JSON.
async ({ token, label }, f) => {
  const pick = (root) => {
    const hit = root.querySelector('[data-copper-eval="' + token + '"]');
    if (hit) return hit;
    for (const n of root.querySelectorAll('*')) { const inner = n.shadowRoot && pick(n.shadowRoot); if (inner) return inner; }
    return null;
  };
  const el = token ? pick(document) : undefined;
  if (el) el.removeAttribute('data-copper-eval');
  if (token && !el) throw new Error(label + ' is not on the page any more; take a fresh browser_snapshot');
  const v = await (typeof f === 'function' ? f(el) : f);
  if (v === undefined) return 'undefined';
  if (typeof v === 'string') return v;
  try { const s = JSON.stringify(v); if (s !== undefined) return s; } catch (e) {}
  return String(v);
}
