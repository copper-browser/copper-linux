// from Sources/Search/Fork/MCP/Read.swift:708 Tools.Read.capture
// browser_read: address, title, text (main part or head and tail) and links in one evaluation.
({ cap, main, links, results }) => {
  const fold = (s) => (s || '').replace(/[ \t\u00a0]+/g, ' ').replace(/ ?\n[\s]*/g, '\n').trim();
  const all = fold(document.body ? document.body.innerText : (document.documentElement || {}).textContent);
  // The page's main part: <main> or role=main; an <article> only when it is the only one (a list of them is the page).
  const articles = document.querySelectorAll('article');
  const m = document.querySelector('main, [role=main]') || (articles.length === 1 ? articles[0] : null);
  const part = m ? fold(m.innerText) : '';
  let t = main && part.length >= 500 ? part : all;
  if (t.length > cap) {
    // For values, the end too: key facts often sit after a long main text.
    t = main ? t.slice(0, cap) + ' …' : t.slice(0, Math.floor(cap * 2 / 3)) + '\n…\n' + t.slice(-Math.floor(cap / 3));
  }
  const found = [], seen = new Set([location.href.split('#')[0]]);
  for (const a of links > 0 ? (m || document.body || document).querySelectorAll('a[href]') : []) {
    if (found.length >= links) break;
    if (!m && a.closest('nav, header, footer, [role=navigation], [role=banner], [role=contentinfo]')) continue;
    const url = a.href, words = fold(a.innerText || a.getAttribute('aria-label') || '').split('\n')[0];
    if (!/^https?:/.test(url) || url.length > 600 || !words || seen.has(url.split('#')[0]) || !a.getClientRects().length) continue;
    seen.add(url.split('#')[0]);
    found.push([words.slice(0, 80), url]);
  }
  // A results page's results (`results`): links titled by a heading, each
  // with the largest block around it that holds no other; an ad's block says so first.
  if (results) {
    const heads = 'a[href] h1, a[href] h2, a[href] h3, h1 a[href], h2 a[href], h3 a[href]';
    for (const h of document.querySelectorAll('h1, h2, h3')) {
      const a = h.closest('a[href]') || h.querySelector('a[href]');
      if (!a || !/^https?:/.test(a.href) || seen.has(a.href)) continue;
      seen.add(a.href);
      let box = a;
      while (box.parentElement && box.parentElement !== document.body && box.parentElement.querySelectorAll(heads).length <= 1) box = box.parentElement;
      const block = fold(box.innerText).slice(0, 600);
      if (/^(sponsored|ads?)\b/i.test(block)) continue;
      found.push([fold(h.innerText).split('\n')[0].slice(0, 120), a.href, block]);
      if (found.length >= 20) break;
    }
  }
  const q = window.__copperReadQuiet;
  return { doc: q ? q.id : '', href: location.href, title: document.title || '', text: t, links: found };
}
