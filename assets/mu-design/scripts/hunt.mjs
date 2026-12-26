// node hunt.mjs <page.html or address> <output folder> [width ...]
// Uses a page like a curious visitor (every control, and the controls of one section in pairs) and writes what is cut off, covered, crossed or jumping to faults.md, with pictures.
// Does everything in one call, usually in one to five minutes (20 minutes and 3000 states at most). A call on a finished folder starts over.
// SECONDS=80: stop after that time; the same command goes on from there.
// ONLY="<css selector>": use only the controls inside that part, look at it and at what they change. SKIP="<css selector>": leave out the controls inside that part.
// AGAIN=1: in a folder with results, repeat only the states that had faults, also when the page has changed since, and write to again.md what is gone and what is left.
// Runs at the same time share the Chromes this PC can carry (half its threads, 8 at most), at least 2 each. TABS=4: exactly that many, shared with nobody.
import { pathToFileURL, fileURLToPath } from 'node:url'; import { resolve, join } from 'node:path';
import { availableParallelism, tmpdir } from 'node:os'; import { mkdirSync, existsSync, readFileSync, writeFileSync, rmSync, statSync, readdirSync } from 'node:fs';
const [arg, out, ...ws] = process.argv.slice(2);
if (!arg || !out) { console.error('usage: node hunt.mjs <page.html or address> <output folder> [width ...]'); process.exit(1); }
const url = /^(https?|file):/.test(arg) ? arg : pathToFileURL(resolve(arg)).href, widths = ws.length ? ws.map(Number) : [1440, 390];
const began = Date.now(), { SECONDS, AGAIN, TABS } = process.env, MOST = +TABS || Math.max(2, Math.min(8, availableParallelism() >> 1)), { ONLY = '', SKIP = '' } = AGAIN ? {} : process.env, CALL = +SECONDS ? SECONDS * 1000 : 1e9, TOTAL = 1200e3, STATES = 3000, PER_PAIR = 60;

// ---------- everything in here runs inside the page ----------
const inPage = (ONLY, SKIP) => {
  const H = window.__hunt = {}, $$ = (s, r = document) => [...r.querySelectorAll(s)], quiet = new CSSStyleSheet(); quiet.replaceSync('*{pointer-events:auto!important}');
  // the page's own clock stands still; H.pass(ms) plays that time at once, frame by frame, so there is nothing to wait for
  const frame0 = requestAnimationFrame.bind(window), timer0 = setTimeout.bind(window), start = Date.now() - performance.now(), timers = new Map(), port = new MessageChannel(); let now = performance.now(), frames = new Map(), ids = 0;
  performance.now = () => now += .002; Date.now = () => Math.floor(start + performance.now()); // creeps, or a page that counts on it would hang
  const later = every => (f, ms, ...a) => { ms = Math.max(every ? 4 : 1, +ms || 0); timers.set(++ids, { f, a, ms, due: now + ms, every: every && ms }); return ids; }, forget = id => { timers.delete(id); frames.delete(id); };
  window.setTimeout = later(false); window.setInterval = later(true); window.requestAnimationFrame = f => { frames.set(++ids, f); return ids; }; window.clearTimeout = window.clearInterval = window.cancelAnimationFrame = forget;
  const turn = () => new Promise(r => { port.port1.onmessage = r; port.port2.postMessage(0); }), call = (f, ...a) => { try { typeof f === 'function' ? f.apply(window, a) : (0, eval)(f); } catch (e) { reportError(e); } };
  H.pass = async ms => { const end = now + ms; let ran = 0; for (let next = now + 33; ; ran++) { let id, t; for (const [i, x] of timers) if (!t || x.due < t.due) id = i, t = x;
    if (t && t.due <= Math.min(end, frames.size ? next : end)) { now = Math.max(now, t.due); if (t.every) t.due = now + t.every; else timers.delete(id); call(t.f, ...t.a); }
    else if (frames.size && next <= end) { now = Math.max(now, next); next += 33; const fs = frames; frames = new Map(); for (const f of fs.values()) call(f, now); } else { now = Math.max(now, end); return ran; } await turn(); } };
  // what is still being fetched or made ready
  let open = 0, patience = 300; const done = new WeakSet(); for (const k of ['load', 'error']) document.addEventListener(k, e => done.add(e.target), true);
  for (const [o, k] of [[window, 'fetch'], [window, 'createImageBitmap'], [HTMLImageElement.prototype, 'decode'], [FontFaceSet.prototype, 'load']]) { const f = o[k]; o[k] = function (...a) { const p = f.apply(this, a); open++; const end = () => { open--; }; p.then(end, end); return p; }; }
  const loading = () => open > 0 || [...document.scripts].some(s => s.src && !done.has(s)) || [...timers.values()].some(t => !t.every && t.ms < 20);
  // a scene that has come into view gets time to load, about six seconds per opened page
  H.ready = async () => { for (let still = loading() ? 0 : 12; patience > 0 && still < 12; patience--) { still = loading() ? 0 : still + 1; await H.pass(20); await new Promise(r => timer0(r, 15)); } };
  const shown = () => new Promise(r => { timer0(r, 200); frame0(() => timer0(r)); }); // one real frame: scrolling and coming into view are told then
  for (const [o, k] of [[window, 'scrollTo'], [window, 'scrollBy'], [window, 'scroll'], [Element.prototype, 'scrollTo'], [Element.prototype, 'scrollBy'], [Element.prototype, 'scroll'], [Element.prototype, 'scrollIntoView']]) { const f = o[k]; o[k] = function (...a) { return f.apply(this, a[0] && typeof a[0] === 'object' ? [{ ...a[0], behavior: 'instant' }] : k === 'scrollIntoView' ? [{ block: a[0] === false ? 'end' : 'start', behavior: 'instant' }] : a.length > 1 ? [{ left: a[0], top: a[1], behavior: 'instant' }] : a); }; }
  window.open = () => null; HTMLFormElement.prototype.submit = () => {}; // never leave the page, never send a form
  addEventListener('submit', e => e.preventDefault());
  addEventListener('click', e => { const a = e.target.closest?.('a[href]'); if (a && a.href.split('#')[0] !== location.href.split('#')[0]) e.preventDefault(); });
  const CONTROL = 'button,select,textarea,summary,a[href],input:not([type=hidden]),[role=button],[role=radio],[role=tab],[role=switch],[role=checkbox],[role=option],[role=menuitem]';
  const SHAPE = 'path,line,polyline,polygon,circle,ellipse,rect', NOT_DRAWN = 'defs,clipPath,mask,symbol,pattern,marker';
  const clean = s => (s || '').replace(/\s+/g, ' ').trim(), cut = (s, n = 46) => s.length > n ? s.slice(0, n - 1) + '…' : s;
  const path = e => { const p = []; for (; e && e !== document.documentElement; e = e.parentElement) p.unshift(`${CSS.escape(e.localName)}:nth-child(${[...e.parentElement.children].indexOf(e) + 1})`); return 'html>' + p.join('>'); };
  const loose = p => p.replace(/:nth-child\(\d+\)/g, '');
  const find = p => document.querySelector(p), face = e => e.labels?.[0] && /radio|checkbox/.test(e.type) ? e.labels[0] : e;
  const name = e => cut(clean(e.getAttribute('aria-label') || (e.labels?.[0] || e).innerText || e.title || e.name || e.querySelector?.('title')?.textContent || e.alt) || e.localName, 36);
  const where = e => { const end = section(e); for (let a = e; a; a = a === end ? null : a.parentElement) { const h = a.querySelector('h1,h2,h3'); if (h && clean(h.innerText)) return ` near "${cut(clean(h.innerText), 30)}"`; } return ` in the ${end.localName}`; };
  const say = e => { const c = e.closest(CONTROL), svg = e.closest('svg'); if (c) return `the control "${name(c)}"`; if (svg) return `the drawing${svg.id ? ' #' + svg.id : ''}${where(svg)}`; if (e.localName === 'img') return `the picture${e.alt ? ` "${cut(e.alt)}"` : where(e)}`; const t = clean(e.innerText); return t ? `"${cut(t)}"` : `<${e.localName}${e.classList[0] ? '.' + e.classList[0] : ''}>${where(e)}`; };
  const section = e => ONLY && e.closest(ONLY) || e.closest('dialog,[role=dialog],section,header,footer,article,main') || document.body;

  // what a style makes of an element, remembered during one look
  let memo; const style = e => { let m = memo.get(e); if (!m) memo.set(e, m = { s: getComputedStyle(e) }); return m; };
  const chain = e => { const m = style(e); if (m.o === undefined) { const up = e.parentElement ? chain(e.parentElement) : { o: 1, blend: false, moves: false }; m.o = up.o * m.s.opacity; m.blend = up.blend || m.s.mixBlendMode !== 'normal'; m.moves = up.moves || endless.has(e); } return m; };
  let endless; const seen = e => e.checkVisibility({ visibilityProperty: true }) && chain(e).o > .15;
  const alpha = c => c === 'transparent' ? 0 : /^rgba|\//.test(c) ? parseFloat(c.match(/([\d.]+)\)$/)[1]) : 1;
  const opaque = e => { const { s, o, blend } = chain(e); if (o < .6 || blend || s.visibility !== 'visible') return false;
    if (e.closest('svg') && e.localName !== 'svg') return s.fill !== 'none' ? alpha(s.fill) * s.fillOpacity > .6 : e.matches('text') || (s.stroke !== 'none' && parseFloat(s.strokeWidth) > 5);
    return /^(img|video)$/.test(e.localName) || alpha(s.backgroundColor) > .6 || /url\(/.test(s.backgroundImage); };
  let first = new WeakSet(), spots = [];
  // menus, dialogs, bars that stay while scrolling and boxes that have just opened may lie over the page
  const popup = e => { for (let a = e; a; a = a.parentElement) { if (a.matches('dialog,[popover],[role=dialog],[role=menu],[aria-modal]')) return true; const p = style(a).s.position; if (p === 'fixed' || p === 'sticky' || (p === 'absolute' && !first.has(a) && !a.closest('svg'))) return true; } return false; };
  const meet = (a, b) => a.left < b.right && a.right > b.left && a.top < b.bottom && a.bottom > b.top;
  const inView = r => r.width > 0 && r.height > 0 && r.bottom > 0 && r.top < innerHeight;
  let tested; const at = (x, y) => { if (x < 0 || y < 0 || x >= innerWidth || y >= innerHeight) return []; const k = x + '|' + y; let l = tested.get(k); if (!l) tested.set(k, l = document.elementsFromPoint(x, y)); return l; };
  // the box something may show in: every ancestor that hides what sticks out, and the window; null inside something that scrolls
  const frame = (e, self) => { const f = { l: 0, r: innerWidth, t: -scrollY, b: 1e9, by: null }; let pos = self ? 'static' : style(e).s.position;
    for (let a = self ? e : e.parentElement; a && a !== document.body && a !== document.documentElement; a = a.parentElement) { const s = style(a).s;
      if (pos === 'fixed') break; if (pos === 'absolute' && s.position === 'static' && s.transform === 'none') continue; pos = s.position;
      const X = s.overflowX, Y = s.overflowY; if ((/auto|scroll/.test(X) && a.scrollWidth > a.clientWidth + 1) || (/auto|scroll/.test(Y) && a.scrollHeight > a.clientHeight + 1)) return null;
      if (X === 'visible' && Y === 'visible') continue; const r = a.getBoundingClientRect(); if (r.width < 3 || r.height < 3) return null; // text for screen readers only
      if (X !== 'visible') { if (r.left > f.l) f.l = r.left, f.by = a; if (r.right < f.r) f.r = r.right, f.by = a; } if (Y !== 'visible') { if (r.top > f.t) f.t = r.top, f.by = a; if (r.bottom < f.b) f.b = r.bottom, f.by = a; } }
    return f; };
  const past = (r, f) => { const o = { left: f.l - r.left, right: r.right - f.r, top: f.t - r.top, bottom: r.bottom - f.b }, k = Object.keys(o).sort((a, b) => o[b] - o[a])[0]; return { side: k, px: o[k], x: Math.max(o.left, o.right), y: Math.max(o.top, o.bottom) }; };
  // slid out of view on purpose: a box that can move by a transform, has been moved over this edge by it and would fit without it (a box centred by half its size is not that)
  const slid = (e, f, side) => { const across = /left|right/.test(side), sign = /left|top/.test(side) ? -1 : 1; for (let a = e; a && a !== document.body; a = a.parentElement) { const s = style(a).s; if (s.transform === 'none' || !(/transform/.test(s.willChange) || (/transform|all/.test(s.transitionProperty) && parseFloat(s.transitionDuration) > 0))) continue;
    const m = new DOMMatrix(s.transform), b = a.getBoundingClientRect(), by = sign * (across ? m.e : m.f), part = by / (across ? b.width : b.height); if (by > 3 && Math.abs(part - .5) > .02 && past({ left: b.left - m.e, right: b.right - m.e, top: b.top - m.f, bottom: b.bottom - m.f }, f).px <= 1) return true; } return false; };
  const shows = (r, f) => Math.min(r.right, f.r) - Math.max(r.left, f.l) > 2 && Math.min(r.bottom, f.b) - Math.max(r.top, f.t) > 2;
  // is it really painted inside its frame, or hidden for screen readers in some other way?
  const painted = (e, r, f) => { const l = Math.max(r.left, f.l), w = Math.min(r.right, f.r) - l, t = Math.max(r.top, f.t), h = Math.min(r.bottom, f.b) - t; return [.2, .5, .8].some(k => at(l + w * k, t + h / 2).some(x => x === e || e.contains(x))); };
  const bounds = ps => { const x = ps.map(p => p[0]), y = ps.map(p => p[1]), l = Math.min(...x), t = Math.min(...y); return { left: l, top: t, width: Math.max(...x) - l, height: Math.max(...y) - t }; };
  const outline = (e, step) => { const m = e.getScreenCTM(); if (!m) return []; let L; try { L = e.getTotalLength(); } catch { return []; } const k = Math.hypot(m.a, m.b) || 1, n = Math.max(6, Math.min(400, Math.round(L * k / step))), ps = [];
    for (let i = 0; i <= n; i++) { const p = e.getPointAtLength(L * i / n); ps.push([p.x * m.a + p.y * m.c + m.e, p.x * m.b + p.y * m.d + m.f]); } return ps; };
  const undrawn = (e, s) => { const L = +e.getAttribute('pathLength') || e.getTotalLength(), d = parseFloat(s.strokeDasharray), o = Math.abs(parseFloat(s.strokeDashoffset)); return d >= L * .98 && o >= L * .98; };

  const running = () => document.getAnimations().filter(a => a.effect?.getComputedTiming().endTime === Infinity).map(a => a.effect.target).filter(Boolean);
  // one look at what is in the window now; after a step only at things a change reaches, everything else was looked at before
  H.look = () => { if (hot && scrollY !== from) { hot.push(...compare(rows())); from = scrollY; } // what only appeared on the way here counts as well
    memo = new Map(); tested = new Map(); endless = new Set(running()); const near0 = hot?.map(b => b.fix ? b : { ...b, top: b.top - scrollY, bottom: b.bottom - scrollY }), touched = r => !near0 || near0.some(b => meet(b, r));
    if (!document.adoptedStyleSheets.includes(quiet)) document.adoptedStyleSheets = [...document.adoptedStyleSheets, quiet]; const found = new Map();
    const add = (kind, thing, by, box, px, text, more = {}) => { const key = [kind, path(thing), by ? loose(path(by)) : ''].join('|'), old = found.get(key); if (!old || px > old.px) found.set(key, { kind, key, px: Math.round(px), text, box: { x: box.left + scrollX, y: box.top + scrollY, w: box.width, h: box.height }, ...more }); };
      const over = document.documentElement.scrollWidth - innerWidth;
      if (over > 1) { const e = $$('body *').filter(seen).map(e => [e.getBoundingClientRect().right + scrollX, e]).sort((a, b) => b[0] - a[0])[0]; if (e) add('sideways', document.body, null, e[1].getBoundingClientRect(), over, `The page scrolls sideways by ${over} px; ${say(e[1])} reaches furthest`); }
      const every = $$('body *').map(e => [e, e.getBoundingClientRect()]), boxes = new Map(every), close = e => { const b = boxes.get(e); return e === document.body || (!!b && b.bottom > -400 && b.top < innerHeight + 400); }; // nothing further away can show in the window
      const controls = $$(CONTROL).filter(e => close(face(e)) && !e.closest('svg') && seen(e) && inView(e.getBoundingClientRect())), texts = [], walk = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
      for (let n; (n = walk.nextNode());) { const e = n.parentElement; if (!close(e) || !n.data.trim() || /^(script|style|title|desc|option|noscript)$/.test(e.localName) || !seen(e)) continue;
        const g = document.createRange(); g.selectNodeContents(n); const rs = [...g.getClientRects()].filter(r => r.width > 2 && r.height > 2); if (rs.some(inView)) texts.push({ e, rs, word: clean(n.data) }); }

      // solid things that could cover something, with their boxes: a point outside all of them needs no test
      const solid = every.filter(([e, b]) => b.bottom > -40 && b.top < innerHeight + 40 && b.width + b.height > 0 && e.checkVisibility() && opaque(e) && !popup(e)).map(([e, b]) => { const m = e.ownerSVGElement && style(e).s.stroke !== 'none' && e.getScreenCTM?.(), p = m ? 2 + Math.hypot(m.a, m.b) * parseFloat(style(e).s.strokeWidth) : 1; return { e, left: b.left - p, right: b.right + p, top: b.top - p, bottom: b.bottom + p }; }); // a box leaves out the thickness of a line
      const near = (root, r) => solid.filter(q => meet(q, r) && !q.e.contains(root) && !root.contains(q.e)), under = (list, [x, y]) => list.some(q => x >= q.left && x <= q.right && y >= q.top && y <= q.bottom);
      // a thing under a neighbour: test points on it and see what is painted above
      const above = (root, x, y) => { const e = document.elementFromPoint(x, y); if (e && (root === e || root.contains(e))) return { top: null }; let top = null, here = false; for (const t of at(x, y)) { if (root === t || root.contains(t)) { here = true; break; } if (!top && !t.contains(root) && opaque(t) && !t.closest('label')?.contains(root)) top = t; } return here ? { top: top && !popup(top) ? top : null, popup: !!top && popup(top) } : null; };
      const covered = (kind, e, root, ps, text, more, sx = 0, sy = 0) => { const b0 = bounds(ps), by = new Map(), list = near(root, { ...b0, right: b0.left + b0.width, bottom: b0.top + b0.height }), rest = []; if (!list.length) return; let free = 0, all = 0; const test = ([x, y]) => { const a = above(root, x, y); if (!a || a.popup) return; all++; if (a.top) by.set(a.top, [...(by.get(a.top) || []), [x, y]]); else free++; };
        for (const p of ps) if (under(list, p)) test(p); else rest.push(p); if (by.size) rest.forEach(test); if (!free) return; for (const [t, hit] of by) { const b = bounds(hit); if (hit.length < 2 && all > 6) continue; b.left -= sx / 2; b.width += sx; b.top -= sy / 2; b.height += sy; add(kind, e, t, b, Math.max(4, Math.min(b.width, b.height)), `${text} is covered by ${say(t)}: ${Math.round(b.width)} × ${Math.round(b.height)} px of it`, more?.(b) || {}); } };
      const grid = (r, nx, ny, ix, iy) => { const ps = []; for (let i = 0; i < nx; i++) for (let j = 0; j < ny; j++) ps.push([r.left + ix + (r.width - 2 * ix) * i / (nx - 1), r.top + iy + (r.height - 2 * iy) * j / (ny - 1)]); return ps; };
      for (const { e, rs, word } of texts) { if (chain(e).moves || !rs.some(touched)) continue; const inside = e.closest('svg');
        covered('covered text', e, e, rs.flatMap(r => grid(r, Math.max(3, Math.min(30, Math.round(r.width / 8))), 3, 2, r.height * .28)), `The text "${cut(word)}"`, null, 8, rs[0].height * .22);
        if (inside) continue; const f = frame(e, true), clamp = style(e).s; if (!f || /ellipsis/.test(clamp.textOverflow) || clamp.webkitLineClamp !== 'none' || !rs.some(r => shows(r, f))) continue; const real = () => rs.some(r => shows(r, f) && painted(e, r, f));
        for (const r of rs) { const p = past(r, f); if (p.x > 3 || p.y > r.height * .3) { if (!real() || slid(e, f, p.side)) break; add('cut text', e, f.by, r, p.px, `The text "${cut(word)}" is cut off by ${f.by && p.px > 0 && Math.abs(p.side === 'left' ? f.l : p.side === 'right' ? f.r - innerWidth : 1) > .5 ? 'its box ' + say(f.by).replace(/^"/, 'around "') : 'the edge of the window'}: ${Math.round(p.px)} px at the ${p.side}`); break; } }
        const c = e.closest(CONTROL); if (c && !e.closest('[aria-hidden=true]') && (opaque(c) || parseFloat(style(c).s.borderLeftWidth) > 0)) { const b = c.getBoundingClientRect(); for (const r of rs) { const p = past(r, { l: b.left, r: b.right, t: b.top, b: b.bottom }); if (p.x > 2 || p.y > r.height * .3) { if (!real()) break; add('text out of its box', c, null, r, p.px, `The text "${cut(word)}" sticks out of its control: ${Math.round(p.px)} px at the ${p.side}`); break; } } }
      }
      for (const c of controls) { const e = face(c), r = e.getBoundingClientRect(); if (chain(e).moves || r.width < 6 || r.height < 6 || !seen(e) || !touched(r)) continue;
        const nx = Math.max(4, Math.min(30, Math.round(r.width / 9))), ny = Math.max(4, Math.min(8, Math.round(r.height / 9))); covered('covered control', c, e, grid(r, nx, ny, 3, 3), `The control "${name(c)}"`, null, (r.width - 6) / (nx - 1), (r.height - 6) / (ny - 1));
        const f = frame(e); if (f && shows(r, f)) { const p = past(r, f); if (p.px > 3 && painted(e, r, f) && !slid(e, f, p.side)) add('cut control', c, f.by, r, p.px, `The control "${name(c)}" is cut off: ${Math.round(p.px)} px at the ${p.side}`); } }
      for (const e of $$('img,video')) { const r = e.getBoundingClientRect(); if (inView(r) && touched(r) && seen(e) && !chain(e).moves) covered('covered picture', e, e, grid(r, 12, 8, 4, 4), say(e), () => ({ soft: true })); } // text on a picture is normal: only counts when a control brought it about

      // text over text
      const flat = texts.filter(t => !chain(t.e).moves).flatMap(({ e, rs, word }) => rs.filter(inView).map(r => ({ e, word, l: r.left + 1, r: r.right - 1, t: r.top + r.height * .27, b: r.bottom - r.height * .27 }))).sort((a, b) => a.t - b.t);
      flat.forEach((a, i) => { for (let j = i + 1; j < flat.length && flat[j].t < a.b; j++) { const b = flat[j], l = Math.max(a.l, b.l), r = Math.min(a.r, b.r), t = Math.max(a.t, b.t), d = Math.min(a.b, b.b); if (a.e === b.e || a.word === b.word || r - l < 4 || d - t < 3 || !touched({ left: l, right: r, top: t, bottom: d }) || (a.e.closest('svg') && a.e.closest('svg') === b.e.closest('svg'))) continue;
        const list = at((l + r) / 2, (t + d) / 2), ia = list.indexOf(a.e), ib = list.indexOf(b.e); if (ia < 0 || ib < 0 || list.slice(0, Math.max(ia, ib)).some(x => x !== a.e && x !== b.e && opaque(x)) || opaque(list[Math.min(ia, ib)])) continue;
        add('text over text', a.e, b.e, { left: l, top: t, width: r - l, height: d - t }, r - l, `The texts "${cut(a.word)}" and "${cut(b.word)}" lie over each other: ${Math.round(r - l)} × ${Math.round(d - t)} px`); } });

      // drawings: their outlines under a neighbour, past an edge, or running across something they don't belong to
      const targets = [...controls.map(c => ({ e: c, r: face(c).getBoundingClientRect(), control: true })), ...texts.flatMap(t => t.rs.filter(inView).map(r => ({ e: t.e, r: { left: r.left, right: r.right, top: r.top + r.height * .25, bottom: r.bottom - r.height * .25 }, word: t.word })))];
      const crossing = (line, svg, ps, gap, whole) => { const ends = [ps[0], ps.at(-1)], near = r => ends.some(([x, y]) => x > r.left - 16 && x < r.right + 16 && y > r.top - 16 && y < r.bottom + 16);
        for (const t of targets) { const own = t.e.closest(CONTROL) || t.e; if (!(whole || touched(t.r)) || svg.contains(t.e) || own.contains(svg) || near(t.r) || near(own.getBoundingClientRect())) continue;
          const on = ps.filter(([x, y]) => x > t.r.left + 2 && x < t.r.right - 2 && y > t.r.top + 1 && y < t.r.bottom - 1); if (on.length * gap < 10) continue; const hit = on.filter(([x, y]) => { const l = at(x, y), i = l.indexOf(line); return i >= 0 && !l.slice(0, i).some(opaque) && l.some(q => q === t.e || own.contains(q)); });
          if (hit.length * gap >= 10) add('line across', own, line, bounds(hit), hit.length * gap, `A line (${say(line)}) runs across ${t.control ? `the control "${name(t.e)}"` : `the text "${cut(t.word)}"`} for ${Math.round(hit.length * gap)} px and doesn't belong to it`); } };
      for (const svg of $$('svg')) { if ((!close(svg) && !$$(SHAPE, svg).some(close)) || svg.parentElement.closest('svg') || !seen(svg) || chain(svg).moves) continue; const shapes = $$(SHAPE, svg).filter(e => !e.closest(NOT_DRAWN)), changed = !hot || shapes.some(e => touched(boxes.get(e))); if (!changed && !targets.some(t => touched(t.r))) continue; const hidden = [], cutOff = [], rest = [], r0 = svg.getBoundingClientRect(), f = frame(svg), s0 = style(svg).s; let whole = 0;
        const inside = ([x, y]) => x > r0.left && x < r0.right && y > r0.top && y < r0.bottom, test = p => { const a = above(svg, ...p); if (!a || a.popup) return; whole++; if (a.top) hidden.push([p, a.top]); };
        if (f && s0.overflowX !== 'visible') { f.l = Math.max(f.l, r0.left); f.r = Math.min(f.r, r0.right); f.t = Math.max(f.t, r0.top); f.b = Math.min(f.b, r0.bottom); }
        for (const e of shapes) { if (!close(e) || !seen(e) || chain(e).moves) continue; const s = style(e).s, r = boxes.get(e); if (r.bottom < 0 || r.top > innerHeight || Math.max(r.width, r.height) < 3) continue;
          const filled = s.fill !== 'none' && alpha(s.fill) > .1, stroked = s.stroke !== 'none' && parseFloat(s.strokeWidth) > 0 && !undrawn(e, s); if (!filled && !stroked) continue;
          const box = { left: r.left - 9, right: r.right + 9, top: r.top - 9, bottom: r.bottom + 9 }, list = changed ? near(svg, box) : [], line = !filled && Math.max(r.width, r.height) > 40 && targets.some(t => meet(t.r, box) && (changed || touched(t.r)) && !svg.contains(t.e)), pick = ps => ps.filter((p, i) => i % (inside(p) ? 6 : filled ? 1 : 3) === 0);
          if (list.length || line) { const ps = outline(e, filled ? 10 : 4); if (line && ps.length) crossing(e, svg, ps, e.getTotalLength() * Math.hypot(e.getScreenCTM().a, e.getScreenCTM().b) / (ps.length - 1), changed); if (changed) for (const p of pick(ps)) if (under(list, p)) test(p); else rest.push(() => test(p)); } else if (changed) rest.push(() => pick(outline(e, filled ? 10 : 4)).forEach(test));
          if (f && filled && changed) { const p = past(r, f), both = (r.left < f.l && r.right > f.r) || (r.top < f.t && r.bottom > f.b); if (p.px > 3 && !both && shows(r, f)) cutOff.push([p, r]); } }
        if (hidden.length) for (const t of rest) t();
        // a drawing as a background is normal; one that sticks out of its own box and vanishes there is not
        const outside = hidden.filter(([[x, y]]) => x < r0.left - 2 || x > r0.right + 2 || y < r0.top - 2 || y > r0.bottom + 2);
        for (const [hits, soft] of [[outside, false], [hidden, true]]) { const by = new Map(); for (const [p, t] of hits) by.set(t, [...(by.get(t) || []), p]); const big = [...by].filter(([q, ps]) => { const r = q.getBoundingClientRect(); return ps.length > 2 && Math.min(r.width, r.height) > 15; }).sort((a, b) => b[1].length - a[1].length); if (!big.length || hits.length >= whole) continue;
          const b = bounds(big.flatMap(x => x[1])), px = Math.min(b.width, b.height); if (px < 3) continue; add('covered drawing', svg, big[0][0], b, px, `Part of ${say(svg)} is covered by ${big.slice(0, 3).map(x => say(x[0])).join(' and ')}: ${Math.round(b.width)} × ${Math.round(b.height)} px of it`, { soft }); break; }
        const worst = cutOff.sort((a, b) => b[0].px - a[0].px)[0]; if (worst) add('cut drawing', svg, null, worst[1], worst[0].px, `Part of ${say(svg)} is cut off at the ${worst[0].side}: ${Math.round(worst[0].px)} px of a shape`); }
      for (const [e, r] of every) { if (Math.min(r.width, r.height) > 6 || Math.max(r.width, r.height) < 40 || !inView(r) || style(e).s.position !== 'absolute' || !opaque(e)) continue; const wide = r.width > r.height, n = Math.round(Math.max(r.width, r.height) / 4);
        crossing(e, e, Array.from({ length: n + 1 }, (_, i) => wide ? [r.left + r.width * i / n, r.top + r.height / 2] : [r.left + r.width / 2, r.top + r.height * i / n]), 4, touched(r)); }
    const own = [...found.values()].filter(f => f.kind === 'covered control'); // a control and its words under the same thing are one fault
    return [...found.values()].filter(f => f.kind !== 'covered text' || !own.some(o => o.key.split('|')[2] === f.key.split('|')[2] && f.key.split('|')[1].startsWith(o.key.split('|')[1]))); };

  // remembers what the page showed and where its controls and headings stood
  const fixed = e => { for (; e; e = e.parentElement) if (/fixed|sticky/.test(getComputedStyle(e).position)) return true; return false; };
  const place = e => { const r = face(e).getBoundingClientRect(); let x = r.left, y = r.top; for (let a = e.parentElement; a; a = a.parentElement) { x += a.scrollLeft; y += a.scrollTop; } return { x, y, w: r.width, h: r.height, r }; };
  H.mark = () => { first = new WeakSet($$('*').filter(e => e.checkVisibility({ visibilityProperty: true, opacityProperty: true }))); H.places(); };
  H.places = () => { spots = $$(CONTROL + ',h1,h2,h3,legend').filter(e => !e.closest('svg') && first.has(e) && !fixed(e)).map(e => ({ e, ...place(e) })); };
  H.jumps = p => { const used = find(p); if (!used) return []; const box = section(used), out = [];
    for (const s of spots) { if (!s.e.isConnected || !box.contains(s.e) || !s.e.checkVisibility({ visibilityProperty: true })) continue; const { r, x, y } = place(s.e), dx = x - s.x, dy = y - s.y, d = Math.max(Math.abs(dx), Math.abs(dy));
      if (r.width && d > (s.e === used ? 4 : 10) && Math.abs(r.width - s.w) < 2 && Math.abs(r.height - s.h) < 2) out.push({ s, r, d, same: s.e === used, mate: s.e !== used && loose(path(s.e)) === loose(p) }); }
    const w = out.sort((a, b) => b.same - a.same || b.d - a.d)[0]; if (!w || (!w.same && out.some(o => o.mate))) return []; // a list that unfolds pushes its other entries down, as it should
    return [{ kind: w.same ? 'control jumps' : 'page jumps', key: 'jump|' + path(box) + '|' + w.same, px: Math.round(w.d), text: w.same ? `The control "${name(w.s.e)}" moves ${Math.round(w.d)} px when it is used` : `Up to ${out.length} other controls and headings of the section move by ${Math.round(w.d)} px, the first of them ${say(w.s.e)}`, box: { x: w.r.left + scrollX, y: w.r.top + scrollY, w: w.r.width, h: w.r.height } }]; };

  // the controls that can be used now, in groups that belong together
  const LONG = 'Maximiliana Featherstonehaugh-Cholmondeley van der Westhuizen', MAIL = 'maximiliana.featherstonehaugh-cholmondeley@westhuizen-and-daughters.example';
  H.groups = () => { const groups = new Map(), put = (k, e, type, steps) => { const g = groups.get(k) || { type, sec: path(section(e)), at: clean([...section(e).querySelectorAll('h1,h2,h3')].find(h => h.checkVisibility())?.innerText), steps: [] }; g.steps.push(...steps); groups.set(k, g); };
    for (const e of $$(CONTROL)) { const f = face(e), r = f.getBoundingClientRect(); if (!f.checkVisibility({ visibilityProperty: true }) || r.width < 4 || r.right < 0 || r.bottom + scrollY < 0 || e.disabled || e.ariaDisabled === 'true' || e.closest('[inert],svg') || (ONLY && !e.closest(ONLY)) || (SKIP && e.closest(SKIP))) continue;
      const p = path(e), n = name(e), t = e.type, sec = path(section(e)), step = { p, id: `${e.localName}|${n}|${e.name || ''}|${/radio|checkbox/.test(t) ? e.value : ''}` };
      if (e.localName === 'a') { const h = e.getAttribute('href'); if (h.length > 1 && h[0] === '#') put('links', e, 'link', [{ ...step, id: h, do: 'click', say: `follow the link "${n}"` }]); }
      else if (e.localName === 'select') put(p, e, 'choice', [...e.options].filter(o => !o.disabled).map(o => ({ ...step, id: step.id + o.value, do: 'set', v: o.value, say: `choose "${clean(o.text)}" in "${e.getAttribute('aria-label') || clean(e.labels[0]?.firstChild?.textContent) || e.name || 'the list'}"` })));
      else if (t === 'radio') put('radio' + e.name + sec, e, 'choice', [{ ...step, do: 'click', say: `choose "${n}"` }]);
      else if (t === 'checkbox') put(p, e, 'choice', [true, false].map(v => ({ ...step, id: step.id + v, do: 'tick', v, say: `${v ? 'tick' : 'untick'} "${n}"` })));
      else if (t === 'range' || t === 'number') { const a = +(e.min || 0), b = +(e.max || (t === 'range' ? 100 : 9999)), st = +e.step || 1; put(p, e, 'range', (t === 'range' ? [0, .25, .5, .75, 1] : [0, 1]).map(k => { const v = String(+(a + Math.round((b - a) * k / st) * st).toFixed(6)); return { ...step, id: step.id + v, do: 'set', v, say: `set "${n}" to ${v}` }; })); }
      else if (e.localName === 'textarea' || (e.localName === 'input' && !/^(submit|button|reset|image|file)$/.test(t))) { const k = 'text' + sec, was = groups.get(k)?.steps, v = t === 'email' ? MAIL : /tel/.test(t) ? '+44 7700 900 123 ext 45678' : t === 'url' ? 'https://a-rather-long-address.example/with/a/path' : /date|time|month|week|color/.test(t) ? null : LONG; if (v === null) continue;
        if (was) { was[0].all.push([p, v]); was[1].all.push([p, '']); } else put(k, e, 'text', [{ ...step, do: 'fill', all: [[p, v]], say: 'put long text in every text field' }, { ...step, id: step.id + 0, do: 'fill', all: [[p, '']], say: 'empty every text field' }]); }
      else { const f0 = t === 'submit' && e.form, k = f0 ? 'submit' + p : 'button' + loose(p) + sec; put(k, e, 'button', [{ ...step, do: 'click', submit: !!f0, details: e.localName === 'summary', say: `${e.localName === 'summary' ? 'open' : 'click'} "${n}"` }]);
        if (f0) put('all' + p, e, 'form', [{ p, id: step.id + 'all', do: 'complete', say: `fill in the whole form (long text) and click "${n}"` }]); } }
    return [...groups.values()]; };

  const set = (e, v) => { e.focus({ preventScroll: true }); Object.getOwnPropertyDescriptor(Object.getPrototypeOf(e), 'value').set.call(e, v); for (const t of ['input', 'change']) e.dispatchEvent(new Event(t, { bubbles: true })); };
  // does a step, or says where the mouse has to click for it
  let from = 0; H.act = async s => { document.adoptedStyleSheets = document.adoptedStyleSheets.filter(s => s !== quiet); let e = find(s.p); if (!e || e.disabled || !face(e).checkVisibility({ visibilityProperty: true })) return null;
    { const r = face(e).getBoundingClientRect(), far = r.top < 90 || r.bottom > innerHeight - 20; if (far) { face(e).scrollIntoView({ block: 'center' }); await H.settle(100); } if (far || !was) was = rows(); from = scrollY; }
    if (s.do === 'complete') { const f = e.form; for (const i of f.elements) { if (i.disabled) continue; if (i.type === 'checkbox' && !i.checked) i.click(); if (i.type === 'radio' && ![...f.elements].some(x => x.name === i.name && x.checked)) i.click(); if (i.type === 'email') set(i, MAIL); else if (/^(text|search|textarea)$/.test(i.type)) set(i, LONG); else if (i.type === 'tel') set(i, '+44 7700 900 123'); } }
    if (s.do === 'set') return set(e, s.v), {}; if (s.do === 'fill') return s.all.forEach(([p, v]) => find(p) && set(find(p), v)), {}; if (s.do === 'tick' && e.checked === s.v) return {};
    e = face(e); const r = e.getBoundingClientRect(), x = r.left + r.width / 2, y = r.top + r.height / 2, t = document.elementFromPoint(x, y); if (t && (e.contains(t) || t.contains(e))) return { x, y }; e.click(); return {}; };
  // true when this step left nothing behind: the next choice of the group simply replaces it
  H.replaces = s => { if (s.do !== 'click') return s.do !== 'complete'; const e = find(s.p); if (!e) return false; if (e.type === 'radio' || e.localName === 'a') return true; const on = x => ['aria-pressed', 'aria-selected', 'aria-checked', 'aria-current'].some(a => x.getAttribute(a) && x.getAttribute(a) !== 'false'), mates = $$(e.localName).filter(x => loose(path(x)) === loose(s.p)); return mates.length > 1 && on(e) && mates.filter(on).length === 1; };
  // plays time until movements have ended; what never ends is left alone
  H.settle = async (ms = 150) => { const print = () => scrollY + '|' + document.documentElement.scrollHeight + $$(CONTROL + ',h1,h2,h3,p,svg').map(e => { const r = e.getBoundingClientRect(); return (r.x | 0) + ',' + (r.y | 0) + ',' + (r.height | 0); }).join() + $$('svg path').map(e => e.getAttribute('d')).join();
    await shown(); if (canvas()) await H.ready();
    for (let i = 0, a = '', b; i < 14; i++, a = b) { if (i) await shown(); let busy = await H.pass(i ? 150 : ms); for (const x of document.getAnimations()) if (x.effect && x.effect.getComputedTiming().endTime !== Infinity && x.playState !== 'finished' && x.timeline === document.timeline) try { x.finish(); busy++; } catch {} if (!busy) return; b = print(); if (a === b) return; } };
  H.see = async y => { if (Math.abs(scrollY - y) > 1) await H.scroll(y); return H.look(); };
  H.scroll = async y => { scrollTo({ top: y }); await H.settle(300); };

  // What every element shows and where. Comparing two of these tells what a step has changed; a box without paint of its own only counts through what is in it
  let was, hot = null; const rows = () => { const m = new Map(), skip = new WeakSet(), stays = new WeakSet(), endless = new Set(running());
    for (const e of document.body.getElementsByTagName('*')) { if (skip.has(e.parentElement) || endless.has(e)) { skip.add(e); continue; } if (/^(script|style|title|desc)$/.test(e.localName) || !e.checkVisibility()) continue; // what never stops moving is left alone
      const s = getComputedStyle(e), b = e.getBoundingClientRect(), fix = s.position === 'fixed' || stays.has(e.parentElement), y = fix ? 0 : scrollY; if (fix) stays.add(e);
      const own = !e.firstElementChild || e.ownerSVGElement || alpha(s.backgroundColor) > 0 || s.backgroundImage !== 'none' || parseFloat(s.borderTopWidth) + parseFloat(s.borderBottomWidth) + parseFloat(s.borderLeftWidth) > 0 || s.overflowX !== 'visible' || ['::before', '::after'].some(p => !/^(none|normal)$/.test(getComputedStyle(e, p).content));
      const row = [s.opacity, s.visibility, s.transform, s.clipPath, s.zIndex, s.position, ...[...e.childNodes].map(n => n.nodeType === 3 ? n.data : ''), ...(own ? [b.left | 0, b.top + y | 0, b.width | 0, b.height | 0, e.value, e.checked, s.color, s.backgroundColor, s.fill, s.strokeDashoffset, ...[...e.attributes].map(a => a.value)] : [])].join('|'); m.set(e, { row, fix, left: b.left, right: b.right, top: b.top + y, bottom: b.bottom + y }); }
    return m; };
  const compare = (is, sec) => { const list = []; for (const [e, n] of is) { const o = was.get(e); if (!o) list.push(n); else if (o.row !== n.row) list.push(o, n); } for (const [e, o] of was) if (!is.has(e)) list.push(o); was = is; const [a, b] = sec ? H.span(sec) : [0, 1e9];
    const size = q => (q.right - q.left) * (q.bottom - q.top), keep = []; for (const q of list.filter(q => q.right - q.left > 1 && q.bottom - q.top > 1 && (q.fix || (q.top < b && q.bottom > a))).sort((x, y) => size(y) - size(x)))
      if (!keep.some(k => k.fix === q.fix && k.left <= q.left && k.right >= q.right && k.top <= q.top && k.bottom >= q.bottom)) keep.push(q); return keep; }; // a box inside another adds nothing
  // the windows needed to see all these boxes
  const windows = list => { const h = innerHeight, max = Math.max(0, document.documentElement.scrollHeight - h), ys = []; if (list.every(q => q.fix || (q.top >= scrollY && q.bottom <= scrollY + h))) return list.length ? [scrollY] : [];
    let done = -1; for (const q of list.filter(q => !q.fix).sort((a, b) => a.top - b.top)) for (let t = Math.max(q.top, done - 170); done < q.bottom && t < max + h; t = done - 170) { const y = Math.max(0, Math.min(max, Math.round(t - 90))); ys.push(y); done = y === max ? 1e9 : y + h; } return ys; };
  const canvas = () => $$('canvas').some(c => { const r = c.getBoundingClientRect(); return r.width > 40 && inView(r) && c.checkVisibility(); });
  H.all = sec => { hot = null; const [top, bottom] = H.span(sec); return { ys: windows([{ top, bottom }]) }; };
  // a short number for what the changed places of a window show now: the same number, the same faults
  const print = (is, y) => { let p = 7, q = 9; const end = y + innerHeight, near = hot.filter(b => b.fix || (b.top < end && b.bottom > y)); for (const x of is.values()) if ((x.fix || (x.top < end && x.bottom > y)) && near.some(b => meet(b, x))) for (let i = 0; i < x.row.length; i++) { const c = x.row.charCodeAt(i); p = Math.imul(p ^ c, 0x9E3779B1); q = Math.imul(q ^ c, 0x5F356495) + p | 0; } return y + ',' + p + ',' + q; };
  // everything to know after a step
  H.did = (s, { sec, type, all, first }) => { const landed = Math.abs(scrollY - from) > 500 ? H.under() : sec, clean = H.replaces(s), is = rows(); hot = compare(is, all ? null : landed); from = scrollY; const ys = windows(hot);
    const jumps = type !== 'link' && (/choice|range/.test(type) || (type === 'button' && clean)) ? H.jumps(s.p) : []; return { clean, jumps, groups: first && s.do === 'click' ? H.groups() : [], ys, ids: ys.map(y => print(is, y)), canvas: canvas() }; };
  H.span = p => { const e = p ? find(p) : null, all = document.documentElement.scrollHeight, r = e?.checkVisibility() ? e.getBoundingClientRect() : null; return r && getComputedStyle(e).position !== 'fixed' && r.height > 60 && !e.matches('body') ? [Math.max(0, r.top + scrollY), Math.min(all, r.bottom + scrollY), all] : [e && e.localName !== 'body' ? scrollY : 0, e && e.localName !== 'body' ? scrollY + innerHeight : all, all]; };
  H.under = () => { const e = document.elementsFromPoint(innerWidth / 2, innerHeight / 2)[0]; return e ? path(section(e)) : null; };
  // Chrome only takes a picture when something is drawn: a dot in the corner changes until the picture is there
  let dot; H.poke = on => { dot?.remove(); if (!on) return; const d = dot = document.createElement('i'); d.style.cssText = 'position:fixed;left:0;top:0;width:1px;height:1px;z-index:9;background:#888'; document.documentElement.append(d); let n = 0; const f = () => { d.style.opacity = n++ % 2 ? .01 : .02; if (d.isConnected) frame0(f); }; f(); };
  // the same control on a page that may have changed since: by its kind, name and value, the one in the same place first
  H.again = s => { const same = H.groups().flatMap(g => g.steps.filter(x => x.id === s.id && x.do === s.do).map(x => ({ ...x, sec: g.sec }))); return same.find(x => x.p === s.p) || same.find(x => loose(x.p) === loose(s.p)) || same[0]; };
  H.parts = () => $$(ONLY).map(path); H.y = () => scrollY; H.outline = b => { const d = document.createElement('div'); d.id = 'hunt-outline'; d.style.cssText = `position:absolute;z-index:2147483647;pointer-events:none;border:4px solid #f0f;box-shadow:0 0 0 2px #fff;left:${Math.max(0, b.x - 8)}px;top:${b.y - 8}px;width:${Math.min(b.w + 16, innerWidth - Math.max(0, b.x - 8))}px;height:${b.h + 16}px;box-sizing:border-box`; (document.querySelector('dialog:modal') || document.documentElement).append(d); const r = d.getBoundingClientRect(); d.style.left = parseFloat(d.style.left) + Math.max(0, b.x - 8) - r.left - scrollX + 'px'; d.style.top = parseFloat(d.style.top) + b.y - 8 - r.top - scrollY + 'px'; };
};

// ---------- out here: the plan, the visit and the list ----------
const stamp = url.startsWith('file:') ? (() => { const f = fileURLToPath(url.split(/[?#]/)[0]), html = readFileSync(f, 'utf8'); return [f, ...[...html.matchAll(/(?:src|href)="([^":#?]+)/g)].map(m => resolve(f, '..', m[1]))].filter(existsSync).map(x => statSync(x).mtimeMs).join(); })() : ''; // a changed page starts from the beginning
const file = join(out, 'progress.json'), key = [url, widths, stamp, ONLY, SKIP].join(); let P = existsSync(file) && JSON.parse(readFileSync(file, 'utf8'));
if (!AGAIN && (!P || P.key !== key || P.finished)) { if (P) for (const d of ['states', 'faults']) rmSync(join(out, d), { recursive: true, force: true }); P = { key, spent: 0, n: 0, queue: widths.map(w => ({ w, prio: 0, before: [], steps: [null] })), base: {}, known: {}, faults: {}, left: [], blocked: [] }; }
// AGAIN: only the states that had faults, two of the ways each fault came about; pictures of what is left go to again/
const last = AGAIN && P, ways = c => [c.go, ...(c.more || [])].slice(0, 2), tries = [], bare = t => t.replace(/\d+/g, '#'), same = (c, kind, f) => f.kind === kind && (f.key === c.key || bare(f.text) === bare(c.text)); if (AGAIN) { const all = Object.values(last?.faults || {}); if (!last || all.some(l => !l.cases[0].go)) { console.error('AGAIN needs a folder in which this script has finished or stopped before.'); process.exit(1); }
  const jobs = new Map(); for (const l of all) for (const c of l.cases) for (const go of ways(c)) { const k = l.w + (go.steps.length ? go.say : ''), j = jobs.get(k) || { w: l.w, before: go.steps.slice(0, -1), steps: go.steps.length ? go.steps.slice(-1) : [null], go: go.steps.length && go, seek: [] }; j.seek.push([c, l.kind]); jobs.set(k, j); }
  P = { spent: 0, n: 0, base: last.base, known: {}, faults: {}, left: [], blocked: [], queue: [...jobs.values()] }; rmSync(join(out, 'again'), { recursive: true, force: true }); }
const sub = last ? 'again/' : '';
for (const d of last ? ['faults'] : ['states', 'faults']) mkdirSync(join(out, sub, d), { recursive: true });
const pad = n => String(n).padStart(3, '0'), time = () => Date.now() - began, stop = () => time() > CALL || P.spent + time() > TOTAL || P.n >= STATES;

// controls -> jobs. A job starts from a fresh page, does `before`, then tries `steps` one after another.
function plan(w, groups, before) {
  const known = P.known[w] ||= {}, fresh = groups.map(g => ({ ...g, steps: g.steps.filter(s => !known[s.id + s.do]) })).filter(g => g.steps.length); fresh.forEach(g => g.steps.forEach(s => { known[s.id + s.do] = 1; }));
  const deep = before.length ? 2 : 0, rank = { choice: 0, button: 0, form: 0, link: 0, text: 1, range: 1 };
  for (const g of fresh) for (let i = 0; i < g.steps.length; i += 6) P.queue.push({ w, prio: 1 + deep + rank[g.type], before, steps: g.steps.slice(i, i + 6), sec: g.sec, at: g.at, type: g.type, all: !before.length && g.type !== 'link' });
  const mix = fresh.filter(g => /choice|range|text/.test(g.type) || (g.type === 'button' && (g.steps.length > 1 || g.steps[0].submit) && !g.steps[0].details));
  mix.forEach((a, i) => mix.slice(i + 1).forEach(b => { if (a.sec !== b.sec) return; if (a.type === 'button' && b.type !== 'button') [a, b] = [b, a]; if (b.steps[0].submit && a.type !== 'text') return;
    const size = a.steps.length * b.steps.length; if (size > PER_PAIR) P.left.push(`${w}: ${size - PER_PAIR} of ${size} pairs of "${a.steps[0].say}…" with "${b.steps[0].say}…"`); let room = PER_PAIR;
    for (const s of a.steps) { const steps = b.steps.slice(0, room); room -= steps.length; if (steps.length) P.queue.push({ w, prio: 2 + deep + rank[a.type] + rank[b.type], before: [...before, s], steps, sec: b.sec, at: b.at, type: b.type }); } }));
  P.queue.sort((a, b) => a.prio - b.prio);
}
const isNew = (w, f) => { const b = P.base[w + '|' + f.key]; return b === undefined || f.px >= b * 1.5 + 8; }; // else the page as it opens has it too
// go: the steps that lead to the state, `go.say` in words
function note(w, state, go, found, base) { const news = [];
  for (const f of found) { const k = w + '|' + f.key; if (base) { P.base[k] = f.px; if (f.soft) continue; } else if (!isNew(w, f)) continue;
    const l = P.faults[k] ||= { w, kind: f.kind, cases: [] }, near = !!go.sec && f.key.split('|')[1].startsWith(go.sec), twin = l.cases.find(c => c.go.say === go.say || (c.text === f.text && Math.abs(c.box?.w - f.box?.w) < 2 && Math.abs(c.box?.h - f.box?.h) < 2));
    if (twin) { if (twin.go.say !== go.say) { let other = go; if (near && !twin.near) { twin.near = near; other = twin.go; twin.go = go; } if (!(twin.more ||= []).some(g => g.say === other.say)) twin.more.push(other); } continue; } // looks the same: told once, with the steps nearest to it
    const c = { ...f, go, state, near }; l.cases.push(c); news.push([l, c]); }
  return news; }

async function visit(w, i) {
  const { tab } = await import('./cdp.mjs?' + i), t = await tab('about:blank', { width: w, height: w < 600 ? 844 : 900, mobile: w < 600 }), H = async (f, ...a) => { const r = await t.run(`__hunt.${f}(${a.map(x => JSON.stringify(x)).join()})`); v.beat = Date.now(); return r; }, errors = [], h = w < 600 ? 844 : 900; let loaded = false; const v = { t, beat: Date.now() }, send = t.cdp;
  t.on(({ method, params: p }) => {
    if (method === 'Runtime.exceptionThrown') errors.push((p.exceptionDetails.exception?.description || p.exceptionDetails.text).split('\n')[0].slice(0, 140));
    if (method === 'Page.javascriptDialogOpening') t.cdp('Page.handleJavaScriptDialog', { accept: true }).catch(() => {});
    if (method === 'Fetch.requestPaused') { const { url: u, method: m } = p.request, no = !/^(GET|HEAD|OPTIONS)$/.test(m) || (loaded && p.resourceType === 'Document' && p.frameId === main); if (no) { const b = `${m} ${u.slice(0, 90)}`; if (!P.blocked.includes(b)) P.blocked.push(b); } t.cdp(no ? 'Fetch.failRequest' : 'Fetch.continueRequest', { requestId: p.requestId, ...(no && { errorReason: 'Aborted' }) }).catch(() => {}); } });
  t.shot = async f => { const wait = send('Page.captureScreenshot', { format: f.endsWith('jpg') ? 'jpeg' : 'png', optimizeForSpeed: true }); H('poke', true).catch(() => {}); const { data } = await wait; H('poke').catch(() => {}); v.beat = Date.now(); writeFileSync(f, Buffer.from(data, 'base64')); };
  const main = (await t.cdp('Page.getFrameTree')).frameTree.frame.id;
  await t.cdp('Fetch.enable', { patterns: [{ urlPattern: 'http*' }] }); await t.cdp('Page.addScriptToEvaluateOnNewDocument', { source: `(${inPage})(${JSON.stringify([ONLY, SKIP]).slice(1, -1)})` });
  const open = async wait => { loaded = false; await t.cdp('Page.navigate', { url }); for (let i = 0; i < 500 && !(await t.run('document.readyState==="complete"&&!!window.__hunt&&location.href!=="about:blank"').catch(() => false)); i++) await t.sleep(20); loaded = true; await H('settle', wait); };
  const act = async s => { const r = await H('act', s); if (!r) return false; if (r.x) { const m = (type, x, y) => t.cdp('Input.dispatchMouseEvent', { type, x, y, button: type === 'mouseMoved' ? 'none' : 'left', clickCount: 1 }); await Promise.all([m('mouseMoved', r.x, r.y), m('mousePressed', r.x, r.y), m('mouseReleased', r.x, r.y), m('mouseMoved', 0, h - 1)]); } await H('settle', s.id && /^(button|summary)/.test(s.id) ? 700 : 300); return true; };
  // looks at some windows of the page and takes a picture of each; a window that looks the same as in an earlier state has the same faults
  const look = async ({ ys, ids, canvas }, n) => { const best = new Map(), shoot = async i => last || t.shot(join(out, 'states', `${pad(n)}${i ? '-' + (i + 1) : ''}.jpg`)); let pics = 0, like = 0;
    for (const [i, y] of ys.entries()) { const k = w + ' ' + ids?.[i]; let old = ids && seen.get(k); if (!old) { old = { n, found: await H('see', y) }; if (ids) seen.set(k, old); await shoot(pics++); } like = Math.max(like, old.n); for (const f of old.found) if (!best.has(f.key) || best.get(f.key).px < f.px) best.set(f.key, f); }
    if (!pics && canvas) await shoot(pics++); return { found: [...best.values()], like: pics ? '.jpg' : ys.length ? ` looks like ${pad(like)}.jpg` : ' changes nothing' }; };
  const picture = async (l, c) => { if (l.cases.length > 8 && l.cases.some(x => x !== c && x.pic && x.px >= c.px)) return; c.pic = `${sub}faults/${pad(c.state)}-${l.kind.replaceAll(' ', '-')}-${Object.keys(P.faults).indexOf(c.line) + 1}.png`; const y = await H('y'); if (c.box.y < y + 70 || c.box.y + c.box.h > y + h - 10) await H('scroll', Math.max(0, c.box.y + c.box.h / 2 - h / 2)); await H('outline', c.box); await t.shot(join(out, c.pic)); await t.run('document.getElementById("hunt-outline")?.remove()'); };
  const finish = async (n, go, found, base, like) => { for (const e of errors.splice(0)) found.push({ kind: 'script error', key: 'error|' + e, px: 1, text: 'Script error: ' + e }); P.states.push(`${pad(n)}${like}  ${w}: ${go.say}`); for (const [l, c] of note(w, n, go, found, base)) { c.line = w + '|' + c.key; if (c.box) await picture(l, c); } };
  return Object.assign(v, { async job(j) {
    if (!j.steps[0]) { await open(3000); const max = await t.run('document.documentElement.scrollHeight'); for (let y = 0; y < max; y += 500) await H('scroll', y); await H('scroll', 0); await H('mark'); const n = P.n++, { found } = await look(await H('all', ''), n), parts = ONLY && await H('parts'); if (ONLY) { if (!parts.length) P.left.push(`${w}: nothing on the page matches ONLY="${ONLY}"`); for (const f of found) f.soft ||= !parts.some(p => f.key.split('|')[1].startsWith(p)); } await finish(n, { say: 'as the page opens', steps: [] }, found, true, '.jpg'); await H('scroll', 0); j.steps = []; if (last) tries.push({ w, say: 'as the page opens', found }); else plan(w, await H('groups'), []); return; }
    const start = async () => { await open(700); await H('mark'); for (const s of j.before) if (!(await act(s))) return false; await H('places'); errors.length = 0; return true; }; // an error on the way was noted when that step was tried alone
    if (j.go) { await open(700); await H('mark'); const g = j.go; let s; for (const x of g.steps) { s = await H('again', x); if (x === g.steps.at(-1)) await H('places'); if (!s || !(await act(s))) { tries.push({ w, say: g.say, gone: x.say }); j.steps = []; return; } if (x !== g.steps.at(-1)) await H('settle'); }
      const n = P.n++, go = { ...g, sec: s.sec }, d = await H('did', s, { ...go, all: true }), found = d.jumps, seek = () => j.seek.some(([c, kind]) => !/jumps/.test(kind) && !found.some(f => same(c, kind, f))); if (seek()) found.push(...(await look(d, n)).found); if (seek()) found.push(...(await look(await H('all', s.sec), n)).found); tries.push({ w, say: g.say, found: found.filter(f => isNew(w, f)) }); await finish(n, go, found, false, '.jpg'); j.steps = []; return; }
    if (!(await start())) { j.steps = []; return; }
    while (j.steps.length && !stop()) { const s = j.steps[0]; if (!(await act(s))) { j.steps.shift(); continue; } const n = P.n++, say = [...j.before, s].map(x => x.say).join(', then ') + (j.at && !j.before[0]?.say.includes(j.at) ? ` (in "${j.at.slice(0, 40)}")` : ''), go = { say, steps: [...j.before, s], sec: j.sec, type: j.type }, d = await H('did', s, { ...go, all: j.all, first: !j.before.length }), { clean, groups: more } = d, { found, like } = await look(d, n);
      await finish(n, go, [...found, ...d.jumps], false, like);
      j.steps.shift(); j.tried = 0; if (more.length) plan(w, more, [s]); if (j.steps.length && !clean && !(await start())) j.steps = []; }
  } });
}

const seen = new Map(); P.states ||= []; P.queue.forEach(j => { j.busy = false; });
// every run has a file named after its process in one folder (one per user, because Linux shares /tmp); `share` is how many visitors this run may have now
const runs = join(tmpdir(), 'mu-design-hunts' + (process.getuid?.() ?? '')), mine = join(runs, String(process.pid)), alive = pid => { try { return process.kill(+pid, 0); } catch { rmSync(join(runs, pid), { force: true }); } };
const share = () => TABS ? MOST : Math.max(2, Math.floor(MOST / Math.max(1, readdirSync(runs).filter(alive).length)));
if (!TABS) { mkdirSync(runs, { recursive: true }); process.on('exit', () => rmSync(mine, { force: true })); writeFileSync(mine, ''); }
process.setMaxListeners(0); // every Chrome adds some
// each visitor has a Chrome of its own: in one Chrome only the tab in front draws at full speed, the others once a second
const visitors = Promise.all(Array.from({ length: MOST }, async (_, i) => { let v, w, naps = 0; await new Promise(r => setTimeout(r, i * 150));
  for (;;) { if (stop()) break;
    if (i >= share()) { if (!P.queue.length) break; if (v) { v.t.cdp('Browser.close').catch(() => {}); v = null; w = 0; naps++; } await new Promise(r => setTimeout(r, 500)); continue; } // the first two never wait, so somebody always works on the queue
    const k = P.queue.findIndex(j => !j.busy && (j.w === w || !v)) , any = k < 0 ? P.queue.findIndex(j => !j.busy) : k; if (any < 0) { if (P.queue.some(j => j.busy)) { await new Promise(r => setTimeout(r, 200)); continue; } break; }
    const j = P.queue[any], from = Date.now(); let watch; j.busy = true;
    const go = async () => { if (w !== j.w) { if (v) v.t.close(); v = null; v = await visit(w = j.w, `${i}-${naps}`); } v.beat = Date.now(); await v.job(j); };
    try { await Promise.race([go(), new Promise((_, no) => { watch = setInterval(() => Date.now() - Math.max(from, v?.beat || 0) > 15e3 && no(Error('the page stopped answering')), 1000); })]); }
    catch (e) { j.tried = (j.tried || 0) + 1; if (j.tried > 1) P.left.push(`${j.w}: ${[...j.before, j.steps[0]].map(s => s?.say || 'the page as it opens').join(', then ')} (${e.message.split('\n')[0].slice(0, 100)})`), j.steps[0] ? (j.steps.shift(), j.tried = 0) : (j.steps = []); v?.t.close(); v = null; w = 0; }
    clearInterval(watch);
    j.busy = false; if (!j.steps.length) P.queue.splice(P.queue.indexOf(j), 1); } }));
await Promise.race([visitors, new Promise(r => setTimeout(r, Math.min(CALL, TOTAL) + 25e3))]); // whoever is still stuck then is left behind

if (last) { // what is left of the old list
  const old = Object.values(last.faults).flatMap(l => l.cases.map(c => { const mine = tries.filter(t => t.w === l.w && ways(c).some(g => g.say === t.say)), now = mine.flatMap(t => t.found || []).filter(f => same(c, l.kind, f)).sort((a, b) => b.px - a.px)[0], gone = mine.find(t => t.gone);
    return { state: now ? 'STILL THERE' : !mine.length ? 'NOT TRIED' : mine.every(t => t.gone) ? 'NO SUCH CONTROL NOW' : 'GONE', text: `[${l.kind}] ${l.w} wide, ${c.go.say}: ${now ? now.text : gone && mine.every(t => t.gone) ? `couldn't "${gone.gone}"` : c.text}` }; }));
  const more = Object.values(P.faults).flatMap(l => l.cases.filter(c => c.go.steps.length && !Object.values(last.faults).some(o => o.w === l.w && o.cases.some(x => same(x, o.kind, { ...c, kind: l.kind })))).map(c => ({ state: 'NEW in these states', text: `[${l.kind}] ${l.w} wide, ${c.go.say}: ${c.text}. Picture: ${c.pic}` })));
  const list = ['STILL THERE', 'NEW in these states', 'NOT TRIED', 'NO SUCH CONTROL NOW', 'GONE'].map(k => [k, [...old, ...more].filter(x => x.state === k)]).filter(([, l]) => l.length).map(([k, l]) => `${k} (${l.length}):\n${l.map(x => '- ' + x.text).join('\n')}`), text = `# Faults of the last run, tried again on ${arg}\n\n${list.join('\n\n') || 'The last run had no faults.'}\n\n${P.n} states tried again in ${Math.round(time() / 1000)} seconds, pictures of what is left in again/. Other states may have new faults: only a full run shows those.\n`;
  writeFileSync(join(out, 'again.md'), text); console.log(text); process.exit(0); }
P.spent += time(); const rest = P.queue.reduce((n, j) => n + j.steps.length, 0), limit = P.spent >= TOTAL - 1000 || P.n >= STATES; P.finished = !rest || limit; writeFileSync(file, JSON.stringify(P));
const WEIGHT = { 'script error': 100, sideways: 95, 'covered control': 80, 'line across': 80, 'covered text': 80, 'covered drawing': 76, 'text over text': 76, 'cut text': 74, 'cut control': 72, 'text out of its box': 66, 'control jumps': 50, 'covered picture': 40, 'cut drawing': 34, 'page jumps': 20 };
const lines = Object.values(P.faults).map(l => { l.cases.sort((a, b) => b.px - a.px); return { ...l, score: WEIGHT[l.kind] + Math.min(l.cases[0].px, 120) / 10 }; }).sort((a, b) => b.score - a.score);
const others = c => c.more ? `; the same after ${c.more.slice(0, 2).map(g => g.say).join(' or ')}${c.more.length > 2 ? ` and ${c.more.length - 2} other ways` : ''}` : '';
const text = lines.map((l, i) => { const [c, ...more] = l.cases; return `${i + 1}. [${l.kind}] ${l.w} wide, ${c.go.say}: ${c.text}${others(c)}.${c.pic ? ` Picture: ${c.pic}` : ''}${more.length ? `\n   Also: ${more.slice(0, 11).map(m => `${m.go.say} (${m.px} px${m.more ? `, and ${m.more.length} other ways` : ''}${m.pic ? ', ' + m.pic : ''})`).join('; ')}${more.length > 11 ? `; and ${more.length - 11} more` : ''}` : ''}`; });
const tail = [`${P.n} states tried in ${Math.round(P.spent / 1000)} seconds. Pictures of what each of them changed are in states/, named in states/list.txt (012-2.jpg is the next window of 012.jpg).`, ...(rest ? [P.finished ? `Left out because of the limit: ${rest} states, among them ${P.queue.slice(0, 5).map(j => `${j.w}: ${[...j.before, j.steps[0]].map(s => s?.say).join(', then ')}`).join('; ')}` : `NOT FINISHED, ${rest} states or more to go: run the same command again.`] : []), ...(P.left.length ? ['Left out: ' + P.left.join('; ')] : []), ...(P.blocked.length ? ['Stopped from leaving the page: ' + P.blocked.join('; ')] : []), 'Not looked at: the middle of movements, hover, what is inside canvas, pictures, frames and closed components, links to other pages, three or more choices together. Look through the pictures yourself.'];
writeFileSync(join(out, 'states/list.txt'), P.states.sort().join('\n') + '\n'); writeFileSync(join(out, 'faults.md'), `# Faults in ${arg}\n\n${text.join('\n') || 'None found.'}\n\n${tail.join('\n')}\n`);
console.log([...text.slice(0, 25), ...(text.length > 25 ? [`... ${text.length - 25} more in ${join(out, 'faults.md')}`] : []), '', ...tail].join('\n')); process.exit(0);
