// from Sources/Search/Fork/MCP/Page.swift:138 Page.helper
// Linux: installer, run before every page/* call (idempotent: returns at once when window.__copper exists).
function () {
  if (window.__copper) return true;
  var refs = new Map(), byRef = new Map(), next = 1;

  function ref(el) {
    var r = refs.get(el);
    if (!r) { r = 'e' + (next++); refs.set(el, r); byRef.set(r, el); }
    return r;
  }
  function find(spec) {
    if (!spec) return null;
    if (spec.indexOf('ref:') === 0) {
      var el = byRef.get(spec.slice(4));
      return el && el.isConnected ? el : null;
    }
    if (spec.indexOf('css:') === 0) spec = spec.slice(4);
    try { return document.querySelector(spec); } catch (e) { return null; }
  }
  function visible(el) {
    if (!(el instanceof Element)) return false;
    var s = getComputedStyle(el);
    if (s.display === 'none' || s.visibility === 'hidden' || s.opacity === '0') return false;
    var r = el.getBoundingClientRect();
    return r.width > 0 || r.height > 0 || el.tagName === 'OPTION';
  }
  var interactiveTags = { A: 1, BUTTON: 1, INPUT: 1, SELECT: 1, TEXTAREA: 1, SUMMARY: 1, OPTION: 1, LABEL: 1 };
  function role(el) {
    var explicit = el.getAttribute('role');
    if (explicit) return explicit;
    var t = el.tagName, type = (el.getAttribute('type') || '').toLowerCase();
    switch (t) {
      case 'A': return el.hasAttribute('href') ? 'link' : 'generic';
      case 'BUTTON': return 'button';
      case 'INPUT':
        if (type === 'checkbox') return 'checkbox';
        if (type === 'radio') return 'radio';
        if (type === 'range') return 'slider';
        if (type === 'submit' || type === 'button' || type === 'reset' || type === 'image') return 'button';
        if (type === 'search') return 'searchbox';
        if (type === 'hidden') return '';
        return 'textbox';
      case 'SELECT': return el.multiple ? 'listbox' : 'combobox';
      case 'TEXTAREA': return 'textbox';
      case 'OPTION': return 'option';
      case 'IMG': return el.alt === '' ? 'presentation' : 'img';
      case 'H1': case 'H2': case 'H3': case 'H4': case 'H5': case 'H6': return 'heading';
      case 'NAV': return 'navigation';
      case 'MAIN': return 'main';
      case 'HEADER': return 'banner';
      case 'FOOTER': return 'contentinfo';
      case 'ASIDE': return 'complementary';
      case 'FORM': return 'form';
      case 'UL': case 'OL': return 'list';
      case 'LI': return 'listitem';
      case 'TABLE': return 'table';
      case 'TR': return 'row';
      case 'TD': case 'TH': return 'cell';
      case 'DIALOG': return 'dialog';
      case 'ARTICLE': return 'article';
      case 'SECTION': return 'region';
      case 'SUMMARY': return 'button';
      case 'DETAILS': return 'group';
      case 'LABEL': return 'label';
      case 'P': case 'SPAN': case 'DIV': case 'STRONG': case 'EM': case 'B': case 'I': case 'SMALL': case 'CODE': case 'PRE': case 'BLOCKQUOTE': return 'text';
      default: return 'generic';
    }
  }
  function isInteractive(el) {
    if (el.hasAttribute('contenteditable') && el.getAttribute('contenteditable') !== 'false') return true;
    if (el.tagName in interactiveTags && role(el) !== '') return true;
    var r = el.getAttribute('role');
    if (r && /button|link|checkbox|radio|tab|menuitem|option|switch|slider|textbox|combobox|searchbox|treeitem/.test(r)) return true;
    if (el.hasAttribute('onclick') || (el.tabIndex >= 0 && el.tagName !== 'BODY' && el.tagName !== 'HTML')) return true;
    return getComputedStyle(el).cursor === 'pointer' && el.children.length < 4;
  }
  function name(el) {
    var aria = el.getAttribute('aria-label'); if (aria) return aria.trim();
    var by = el.getAttribute('aria-labelledby');
    if (by) { var parts = by.split(/\s+/).map(function (id) { var n = document.getElementById(id); return n ? n.textContent.trim() : ''; }).filter(Boolean); if (parts.length) return parts.join(' '); }
    if (el.tagName === 'INPUT' || el.tagName === 'TEXTAREA' || el.tagName === 'SELECT') {
      if (el.labels && el.labels.length) return Array.prototype.map.call(el.labels, function (l) { return l.textContent.trim(); }).join(' ');
      if (el.placeholder) return el.placeholder;
      if (el.title) return el.title;
      if (el.name) return el.name;
      if (el.value && el.type === 'submit') return el.value;
      return '';
    }
    if (el.tagName === 'IMG') return el.alt || el.title || '';
    var text = (el.innerText || el.textContent || '').replace(/\s+/g, ' ').trim();
    if (!text && el.title) text = el.title;
    return text.length > 120 ? text.slice(0, 117) + '…' : text;
  }
  // Secret redaction: a box whose value is a secret — a password box, one
  // whose autocomplete promises a password, a one-time code or a card's
  // number or code, or one Copper filled with a secret (forms/relay.js keeps
  // those in window.__copperSecretFields). Its value is never read out: it
  // says SECRET (copper_mcp::secrets::PLACEHOLDER).
  var SECRET = '\u2022\u2022\u2022\u2022 (secret, hidden)';
  function secretField(el) {
    if (!el || el.nodeType !== 1) return false;
    try {
      var w = el.ownerDocument && el.ownerDocument.defaultView, kept = w && w.__copperSecretFields;
      if (kept && typeof kept.has === 'function' && kept.has(el)) return true;
    } catch (e) {}
    // The same mark, read from Copper's own world (forms/relay.js's set is the page world's).
    if (el.hasAttribute('data-copper-secret')) return true;
    if (el.tagName === 'INPUT' && (String(el.type).toLowerCase() === 'password' || String(el.getAttribute('type') || '').toLowerCase() === 'password')) return true;
    return /(^|\s)(current-password|new-password|one-time-code|cc-number|cc-csc)(\s|$)/i.test(el.getAttribute('autocomplete') || '');
  }
  function attrs(el) {
    var out = [];
    var r = role(el);
    if (el.tagName === 'A' && el.href) out.push('/url: ' + el.getAttribute('href'));
    if (r === 'heading') out.push('[level=' + (el.getAttribute('aria-level') || el.tagName.slice(1)) + ']');
    if (r === 'checkbox' || r === 'radio' || r === 'switch') out.push('[checked=' + (el.checked || el.getAttribute('aria-checked') === 'true') + ']');
    if ((r === 'textbox' || r === 'searchbox' || r === 'combobox') && el.value) out.push('[value=' + JSON.stringify(secretField(el) ? SECRET : String(el.value).slice(0, 80)) + ']');
    else if (el.value && secretField(el)) out.push('[value=' + JSON.stringify(SECRET) + ']');
    if (el.disabled || el.getAttribute('aria-disabled') === 'true') out.push('[disabled]');
    if (el.getAttribute('aria-expanded')) out.push('[expanded=' + el.getAttribute('aria-expanded') + ']');
    if (el.getAttribute('aria-selected') === 'true') out.push('[selected]');
    if (document.activeElement === el) out.push('[active]');
    return out.join(' ');
  }
  // `prefix`: the frame's name on every ref (f2:e7), '' in the page itself.
  // Answers the text and which of its lines are frames (`at`: the place
  // among this document's frames), so each frame's own snapshot can go
  // under its line (copper_mcp::frames::stitch).
  function snapshot(selector, interactiveOnly, limit, prefix) {
    var root = selector ? find(selector.indexOf(':') > 0 ? selector : 'css:' + selector) : document.body;
    if (!root) return { text: 'nothing matches ' + selector, frames: [] };
    var lines = [], count = 0, frames = [];
    function walk(el, depth) {
      if (count >= limit) return;
      if (!(el instanceof Element)) return;
      var tag = el.tagName;
      if (tag === 'SCRIPT' || tag === 'STYLE' || tag === 'NOSCRIPT' || tag === 'TEMPLATE' || tag === 'SVG' || tag === 'PATH') return;
      if (el.getAttribute('aria-hidden') === 'true') return;
      var r = role(el);
      var shown = visible(el);
      var inter = shown && isInteractive(el);
      var nm = shown ? name(el) : '';
      var ownText = '';
      for (var i = 0; i < el.childNodes.length; i++) { var n = el.childNodes[i]; if (n.nodeType === 3) ownText += n.textContent; }
      ownText = ownText.replace(/\s+/g, ' ').trim();
      var landmark = /navigation|main|banner|contentinfo|complementary|form|dialog|region|article|list|table|heading/.test(r);
      var framed = shown && (tag === 'IFRAME' || tag === 'FRAME') ? frameIndex(el) : -1;
      // A frame too small to show anything is a tracker or a bridge, not part of the page.
      if (framed >= 0) { var box = el.getBoundingClientRect(); if (box.width < 8 || box.height < 8) return; }
      if (framed >= 0) {
        var title = el.getAttribute('title') || el.getAttribute('aria-label') || el.getAttribute('name') || '';
        frames.push({ line: lines.length, at: framed });
        lines.push('  '.repeat(Math.min(depth, 12)) + '- iframe' + (title ? ' ' + JSON.stringify(title.slice(0, 120)) : ''));
        count++;
        return;
      }
      var emit = inter || (!interactiveOnly && shown && (landmark || (ownText && r === 'text') || (r === 'img' && nm)));
      if (emit) {
        var line = '  '.repeat(Math.min(depth, 12)) + '- ' + (r || 'generic');
        var label = inter || r === 'heading' || r === 'img' ? nm : landmark ? (el.getAttribute('aria-label') || '') : ownText;
        if (label) line += ' ' + JSON.stringify(label.length > 120 ? label.slice(0, 117) + '…' : label);
        if (inter) line += ' [ref=' + (prefix || '') + ref(el) + ']';
        var a = attrs(el); if (a) line += ' ' + a;
        if (!inter && r === 'text' && !landmark && lines.length && lines[lines.length - 1].endsWith(line.trim())) { /* skip duplicate */ } else { lines.push(line); count++; }
      }
      // A box's own inner tree is its value drawn as text; a secret box's is never walked.
      var kids = el.shadowRoot && !secretField(el) ? Array.prototype.slice.call(el.shadowRoot.children) : [];
      kids = kids.concat(Array.prototype.slice.call(el.children));
      for (var k = 0; k < kids.length; k++) walk(kids[k], emit ? depth + 1 : depth);
    }
    walk(root, 0);
    if (count >= limit) lines.push('… (truncated at ' + limit + ' nodes; pass a selector or interactive: true for less)');
    return { text: lines.join('\n'), frames: frames };
  }
  // Frames. Windows compare across origins, so a frame can say where it
  // is and its parent which element holds it without reading each other.
  function frameIndex(el) {
    try { for (var i = 0; i < window.length; i++) if (window[i] === el.contentWindow) return i; } catch (e) {}
    return -1;
  }
  // This document's place: its index among its parent's frames, at each level from the top. [] for the page.
  function where() {
    var path = [];
    try {
      for (var w = window; w !== w.parent; w = w.parent) {
        var at = -1;
        for (var i = 0; i < w.parent.length; i++) if (w.parent[i] === w) { at = i; break; }
        if (at < 0) return [];
        path.unshift(at);
      }
    } catch (e) { return []; }
    return path;
  }
  // Where frame `at`'s viewport starts in this one's, after bringing the
  // point (x, y of the frame's viewport) into view; with `hitTest`, the
  // frame must be what is at that point here.
  function frameBox(at, x, y, hitTest) {
    var el = null;
    // Through open shadow roots too: a component can hold the frame.
    (function look(root) {
      var all = root.querySelectorAll('iframe, frame');
      for (var i = 0; i < all.length && !el; i++) if (frameIndex(all[i]) === at) el = all[i];
      if (el) return;
      var every = root.querySelectorAll('*');
      for (var j = 0; j < every.length && !el; j++) if (every[j].shadowRoot) look(every[j].shadowRoot);
    })(document);
    if (!el) return { error: 'its frame is not on the page any more' };
    function box() {
      var r = el.getBoundingClientRect(), cs = getComputedStyle(el);
      return { x: r.left + el.clientLeft + (parseFloat(cs.paddingLeft) || 0), y: r.top + el.clientTop + (parseFloat(cs.paddingTop) || 0) };
    }
    var b = box(), px = b.x + x, py = b.y + y;
    if (px < 0 || py < 0 || px >= innerWidth || py >= innerHeight) {
      el.scrollIntoView({ block: 'nearest', inline: 'nearest', behavior: 'instant' });
      b = box(); px = b.x + x; py = b.y + y;
      if (px < 0 || py < 0 || px >= innerWidth || py >= innerHeight) { window.scrollBy({ left: px - innerWidth / 2, top: py - innerHeight / 2, behavior: 'instant' }); b = box(); px = b.x + x; py = b.y + y; }
    }
    if (!hitTest) return b;
    var hit = px >= 0 && py >= 0 && px < innerWidth && py < innerHeight ? deepAt(px, py) : null;
    if (hit === el) return b;
    if (!hit) return { error: 'its frame is outside the visible page', blocked: true };
    return { error: 'covered by ' + describe(hit) + ' (it is on top of the frame, and would get the click)', blocked: true, cover: describe(hit) };
  }
  // browser_evaluate runs in the page's world, which has no refs: the
  // element is handed over by an attribute the function's wrapper takes
  // off again (page/element.js).
  function mark(spec, token) {
    var el = find(spec);
    if (!el) return false;
    el.setAttribute('data-copper-eval', token);
    return true;
  }
  // The element at a point, through open shadow roots.
  function deepAt(x, y) {
    var hit = document.elementFromPoint(x, y);
    while (hit && hit.shadowRoot) { var inner = hit.shadowRoot.elementFromPoint(x, y); if (!inner || inner === hit) break; hit = inner; }
    return hit;
  }
  function inside(node, el) {
    for (var n = node; n; n = n.parentNode || (n instanceof ShadowRoot ? n.host : null)) if (n === el) return true;
    return false;
  }
  function describe(el) {
    var s = el.tagName.toLowerCase() + (el.id ? '#' + el.id : '');
    if (!el.id && typeof el.className === 'string' && el.className.trim()) s += '.' + el.className.trim().split(/\s+/).slice(0, 2).join('.');
    var t = (el.innerText || el.textContent || '').replace(/\s+/g, ' ').trim();
    return t ? s + ' ' + JSON.stringify(t.length > 60 ? t.slice(0, 57) + '…' : t) : s;
  }
  function hidden(el) {
    var s = getComputedStyle(el);
    if (s.display === 'none') return 'display: none';
    if (s.visibility === 'hidden') return 'visibility: hidden';
    if (s.opacity === '0') return 'opacity: 0';
    var r = el.getBoundingClientRect();
    return r.width === 0 && r.height === 0 ? 'no size' : '';
  }
  // With hitTest (anything about to be clicked or typed into), the point at
  // its middle must be the element's own: what covers or hides it is an error.
  function rect(spec, hitTest) {
    var el = find(spec);
    if (!el) return { error: 'no element for ' + spec };
    // Linux: behavior 'instant'. The default ('auto') follows CSS
    // scroll-behavior, so on a smooth-scrolling page the box below was read
    // before the scroll ran and the click landed where the element used to be.
    if (el.scrollIntoView) el.scrollIntoView({ block: 'center', inline: 'center', behavior: 'instant' });
    var r = el.getBoundingClientRect();
    // A tiny or offscreen box means a wrapper; the first sized child is the thing.
    if ((r.width < 2 || r.height < 2) && el.firstElementChild) r = el.firstElementChild.getBoundingClientRect();
    var out = { x: r.left, y: r.top, width: r.width, height: r.height, at: where() };
    if (!hitTest || el.tagName === 'OPTION') return out;
    var x = r.left + r.width / 2, y = r.top + r.height / 2;
    var hit = x >= 0 && y >= 0 && x < innerWidth && y < innerHeight ? deepAt(x, y) : null;
    // Its own, or its label's (a styled checkbox is often only its label).
    if (hit && (inside(hit, el) || Array.prototype.some.call(el.labels || [], function (l) { return inside(hit, l); }))) return out;
    var why = hidden(el);
    if (why) return { error: 'not visible (' + why + ')', blocked: true };
    if (!hit) return { error: 'outside the visible page, at ' + Math.round(x) + ',' + Math.round(y), blocked: true };
    return { error: 'covered by ' + describe(hit) + ' (it is on top, and would get the click)', blocked: true, cover: describe(hit) };
  }
  function fire(el, type, init) { el.dispatchEvent(new (type.indexOf('key') === 0 ? KeyboardEvent : type.indexOf('mouse') === 0 || type === 'click' || type === 'dblclick' || type === 'contextmenu' ? MouseEvent : Event)(type, Object.assign({ bubbles: true, cancelable: true, composed: true }, init || {}))); }
  // A field the user can't change either: an error, never a quiet write.
  function locked(el) {
    if (el.disabled || el.getAttribute('aria-disabled') === 'true') return 'not editable: ' + el.tagName + ' is disabled';
    if (el.readOnly && (el.tagName === 'INPUT' || el.tagName === 'TEXTAREA')) return 'not editable: ' + el.tagName + ' is read-only (a picker may open when you click it)';
    return '';
  }
  function setValue(spec, value) {
    var el = find(spec);
    if (!el) return 'no element for ' + spec;
    if (locked(el)) return locked(el);
    el.focus && el.focus();
    if (el.isContentEditable) {
      el.textContent = value;
      el.dispatchEvent(new InputEvent('input', { bubbles: true, data: value, inputType: 'insertText' }));
      return 'ok';
    }
    if (el.tagName !== 'INPUT' && el.tagName !== 'TEXTAREA') {
      var inner = el.querySelector('input, textarea, [contenteditable]');
      if (inner) return setValue('css:' + cssPath(inner), value);
      return 'not editable: ' + el.tagName;
    }
    var proto = el.tagName === 'TEXTAREA' ? HTMLTextAreaElement.prototype : HTMLInputElement.prototype;
    var d = Object.getOwnPropertyDescriptor(proto, 'value');
    if (d && d.set) d.set.call(el, value); else el.value = value;
    fire(el, 'input'); fire(el, 'change');
    return 'ok';
  }
  function cssPath(el) {
    if (el.id) return '#' + CSS.escape(el.id);
    var path = [];
    while (el && el.nodeType === 1 && el !== document.body) {
      var i = 1, s = el.previousElementSibling;
      while (s) { if (s.tagName === el.tagName) i++; s = s.previousElementSibling; }
      path.unshift(el.tagName.toLowerCase() + ':nth-of-type(' + i + ')');
      el = el.parentElement;
    }
    return 'body > ' + path.join(' > ');
  }
  function select(spec, values) {
    var el = find(spec);
    if (!el) return 'no element for ' + spec;
    if (el.tagName !== 'SELECT') { el = el.querySelector('select') || el; }
    if (el.tagName !== 'SELECT') return 'not a select';
    if (locked(el)) return locked(el);
    var hit = 0;
    for (var i = 0; i < el.options.length; i++) {
      var o = el.options[i];
      var on = values.indexOf(o.value) >= 0 || values.indexOf(o.label) >= 0 || values.indexOf(o.textContent.trim()) >= 0;
      if (el.multiple) o.selected = on; else if (on) { el.selectedIndex = i; hit++; break; }
      if (on) hit++;
    }
    fire(el, 'input'); fire(el, 'change');
    return hit ? 'selected ' + hit : 'no option matched ' + JSON.stringify(values);
  }
  function fill(spec, kind, value) {
    var el = find(spec);
    if (!el) return 'no element for ' + spec;
    if (locked(el)) return locked(el);
    if (kind === 'checkbox' || kind === 'radio') {
      var want = value === 'true' || value === 'on' || value === '1' || value === 'checked';
      if (el.checked !== want) el.click();
      return 'ok';
    }
    if (kind === 'combobox' && el.tagName === 'SELECT') return select(spec, [value]);
    if (kind === 'slider') { var d = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value'); d.set.call(el, value); fire(el, 'input'); fire(el, 'change'); return 'ok'; }
    return setValue(spec, value);
  }
  function click(spec, dbl, button) {
    var el = find(spec);
    if (!el) return 'no element for ' + spec;
    el.scrollIntoView && el.scrollIntoView({ block: 'center', behavior: 'instant' });
    el.focus && el.focus();
    var b = button === 'right' ? 2 : button === 'middle' ? 1 : 0;
    var r = el.getBoundingClientRect(), init = { clientX: r.left + r.width / 2, clientY: r.top + r.height / 2, button: b, buttons: 1 << b };
    fire(el, 'pointerdown', init); fire(el, 'mousedown', init); fire(el, 'pointerup', init); fire(el, 'mouseup', init);
    if (b === 2) { fire(el, 'contextmenu', init); return 'ok'; }
    if (b === 0) { el.click(); if (dbl) fire(el, 'dblclick', init); }
    return 'ok';
  }
  function hover(spec) { var el = find(spec); if (!el) return 'no element for ' + spec; var r = el.getBoundingClientRect(); var init = { clientX: r.left + r.width / 2, clientY: r.top + r.height / 2 }; fire(el, 'pointerover', init); fire(el, 'mouseover', init); fire(el, 'mouseenter', init); fire(el, 'mousemove', init); return 'ok'; }
  function focus(spec) { var el = find(spec); if (!el) return 'no element for ' + spec; if (locked(el)) return locked(el); if (el.focus) el.focus(); return 'ok'; }
  function submit(spec) { var el = find(spec); if (!el) return 'no element'; var f = el.tagName === 'FORM' ? el : el.form || el.closest('form'); if (!f) { fire(el, 'keydown', { key: 'Enter', code: 'Enter', keyCode: 13 }); fire(el, 'keyup', { key: 'Enter', code: 'Enter', keyCode: 13 }); return 'enter'; } if (f.requestSubmit) f.requestSubmit(); else f.submit(); return 'ok'; }
  function key(k) { var el = document.activeElement || document.body; var init = { key: k, code: k.length === 1 ? 'Key' + k.toUpperCase() : k, keyCode: k === 'Enter' ? 13 : k === 'Escape' ? 27 : k === 'Tab' ? 9 : k.length === 1 ? k.charCodeAt(0) : 0 }; fire(el, 'keydown', init); if (k.length === 1 && (el.tagName === 'INPUT' || el.tagName === 'TEXTAREA')) { setValue('css:' + cssPath(el), el.value + k); } fire(el, 'keyup', init); if (k === 'Enter') submit('css:' + cssPath(el)); return 'ok'; }
  function drag(a, b) {
    var from = find(a), to = find(b);
    if (!from || !to) return 'no element';
    var dt = new DataTransfer();
    var fr = from.getBoundingClientRect(), tr = to.getBoundingClientRect();
    from.dispatchEvent(new DragEvent('dragstart', { bubbles: true, cancelable: true, dataTransfer: dt, clientX: fr.left + fr.width / 2, clientY: fr.top + fr.height / 2 }));
    to.dispatchEvent(new DragEvent('dragenter', { bubbles: true, cancelable: true, dataTransfer: dt, clientX: tr.left + tr.width / 2, clientY: tr.top + tr.height / 2 }));
    to.dispatchEvent(new DragEvent('dragover', { bubbles: true, cancelable: true, dataTransfer: dt, clientX: tr.left + tr.width / 2, clientY: tr.top + tr.height / 2 }));
    to.dispatchEvent(new DragEvent('drop', { bubbles: true, cancelable: true, dataTransfer: dt, clientX: tr.left + tr.width / 2, clientY: tr.top + tr.height / 2 }));
    from.dispatchEvent(new DragEvent('dragend', { bubbles: true, cancelable: true, dataTransfer: dt }));
    return 'ok';
  }
  // Files dropped as from a file manager (browser_file_upload with ref): real
  // File objects in one DataTransfer, dragenter → dragover → drop.
  function drop(spec, files) {
    var el = find(spec);
    if (!el) return { error: 'no element for ' + spec };
    if (el.scrollIntoView) el.scrollIntoView({ block: 'center', inline: 'center' });
    var dt = new DataTransfer();
    files.forEach(function (f) {
      var bin = atob(f.data), bytes = new Uint8Array(bin.length);
      for (var i = 0; i < bin.length; i++) bytes[i] = bin.charCodeAt(i);
      dt.items.add(new File([bytes], f.name, { type: f.type }));
    });
    var r = el.getBoundingClientRect(), x = r.left + r.width / 2, y = r.top + r.height / 2;
    var hit = document.elementFromPoint(x, y), over = hit && el.contains(hit) ? hit : el;
    function send(type) {
      var ev = new DragEvent(type, { bubbles: true, cancelable: type !== 'dragleave', composed: true, dataTransfer: dt, clientX: x, clientY: y });
      over.dispatchEvent(ev);
      return ev;
    }
    send('dragenter');
    var accepted = send('dragover').defaultPrevented;
    send(accepted ? 'drop' : 'dragleave');
    return { accepted: accepted };
  }
  // The nearest box around el that scrolls the way asked; null for the page.
  function scroller(el, dx, dy) {
    for (var n = el; n && n !== document.body && n !== document.documentElement; n = n.parentElement || (n.getRootNode().host || null)) {
      var s = getComputedStyle(n);
      if (dy && /auto|scroll|overlay/.test(s.overflowY) && n.scrollHeight > n.clientHeight) return n;
      if (dx && /auto|scroll|overlay/.test(s.overflowX) && n.scrollWidth > n.clientWidth) return n;
    }
    return null;
  }
  function scroll(spec, dx, dy) {
    var el = spec ? find(spec) : null;
    if (spec && !el) return 'no element for ' + spec;
    (el && scroller(el, dx, dy) || window).scrollBy({ left: dx, top: dy, behavior: 'instant' });
    return 'ok';
  }
  function text(spec) {
    var el = spec ? find(spec) : (document.querySelector('main, article, [role=main]') || document.body);
    if (!el) return 'no element for ' + spec;
    if (secretField(el)) return el.value ? SECRET : '';
    var t = (el.innerText || el.textContent || '').replace(/[ \t]+\n/g, '\n').replace(/\n{3,}/g, '\n\n').trim();
    return t.length > 60000 ? t.slice(0, 60000) + '\n… (truncated)' : t;
  }
  function findText(needle) {
    var n = needle.toLowerCase(), out = [];
    var all = document.body.querySelectorAll('*');
    for (var i = 0; i < all.length && out.length < 40; i++) {
      var el = all[i];
      if (!visible(el)) continue;
      var own = '';
      for (var j = 0; j < el.childNodes.length; j++) if (el.childNodes[j].nodeType === 3) own += el.childNodes[j].textContent;
      if (own.toLowerCase().indexOf(n) < 0) continue;
      var target = el.closest('a, button, [role=button], [role=link], input, label, [tabindex]') || el;
      out.push('- ' + role(target) + ' ' + JSON.stringify(own.replace(/\s+/g, ' ').trim().slice(0, 100)) + ' [ref=' + ref(target) + ']');
    }
    return out.length ? out.join('\n') : 'no visible text matches ' + JSON.stringify(needle);
  }
  window.__copper = { snapshot: snapshot, find: find, rect: rect, setValue: setValue, select: select, fill: fill, click: click, hover: hover, focus: focus, submit: submit, key: key, drag: drag, drop: drop, scroll: scroll, text: text, findText: findText, where: where, frameBox: frameBox, mark: mark };
  return true;
}
