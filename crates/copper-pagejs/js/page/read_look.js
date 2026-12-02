// from Sources/Search/Fork/MCP/Read.swift:685 Tools.Read.look
// browser_read: where the page stands; a DOM watcher and the document's own mark go in with the first look.
() => {
  if (!window.__copperReadQuiet) {
    const q = window.__copperReadQuiet = { t: performance.now(), id: Math.random().toString(36).slice(2) + ':' + performance.timeOrigin };
    try { new MutationObserver(() => { q.t = performance.now(); }).observe(document, { subtree: true, childList: true, characterData: true }); } catch (e) {}
  }
  const type = document.contentType || 'text/html';
  return { href: location.href, state: document.readyState, title: document.title || '',
           html: /html|xml/.test(type), quiet: performance.now() - window.__copperReadQuiet.t, doc: window.__copperReadQuiet.id };
}
