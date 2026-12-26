// node measure.mjs <page.html or address> [output folder] : how smoothly a page scrolls and how fast it opens, at 1440 and 390 wide, and whether it holds up with reduced motion and without WebGL.
// ONLY="<css selector>": only that part of the page, from coming into view to leaving it. Two pictures of its middle go to the output folder (a new temporary one if none is named).
import { mkdirSync, mkdtempSync } from 'node:fs'; import { tmpdir } from 'node:os';
import { pathToFileURL } from 'node:url'; import { resolve, join } from 'node:path';
const [arg, dir] = process.argv.slice(2), { ONLY } = process.env; if (!arg) { console.error('usage: node measure.mjs <page.html or address> [output folder]'); process.exit(1); }
const url = /^(https?|file):/.test(arg) ? arg : pathToFileURL(resolve(arg)).href, out = dir || mkdtempSync(join(tmpdir(), 'mu-design-measure-')); mkdirSync(out, { recursive: true });
const { tab } = await import('./cdp.mjs');
const stop = text => { console.error(text); process.exit(1); };

// ponytail: canvases inside a worker still get WebGL; start Chrome with --disable-3d-apis if a page ever draws there
const noWebGL = () => { for (const C of [HTMLCanvasElement, OffscreenCanvas]) { const get = C.prototype.getContext; C.prototype.getContext = function (type, ...a) { return /^(webgl2?|experimental-webgl)$/.test(type) ? null : get.call(this, type, ...a); }; } };
// the way through the part: where it comes into view, its middle, where it has left; 0 if there is nothing to see
const way = only => { const max = document.documentElement.scrollHeight - innerHeight, y = v => Math.round(Math.max(0, Math.min(max, v))); if (!only) return [0, y(max / 2), y(max)];
  let e; try { e = document.querySelector(only); } catch {} if (!e?.getClientRects().length) return 0; const b = (e.closest('.pin-spacer') || e).getBoundingClientRect(), top = b.top + scrollY; return [y(top - innerHeight), y(top + b.height / 2 - innerHeight / 2), y(top + b.height)]; };
// scrolls by the clock and not by the frame, so a slow page is not scrolled more slowly; gives back the time between frames
const scroll = (from, to, speed) => new Promise(done => { const ms = Math.max(1500, (to - from) / speed * 1000), times = []; let start, last;
  requestAnimationFrame(function step(now) { start ??= now; if (last !== undefined) times.push(now - last); last = now; const part = Math.min(1, (now - start) / ms); scrollTo({ top: from + (to - from) * part, behavior: 'instant' }); part < 1 ? requestAnimationFrame(step) : done(times); }); });

async function open(width, { calm, flat } = {}) {
  const t = await tab('about:blank', { width, height: width < 500 ? 844 : 900, mobile: width < 500 }), errors = new Set();
  t.on(({ method, params: p }) => { if (method === 'Runtime.exceptionThrown') errors.add((p.exceptionDetails.exception?.description || p.exceptionDetails.text).split('\n')[0].slice(0, 160)); });
  await t.cdp('Network.enable'); await t.cdp('Network.setCacheDisabled', { cacheDisabled: true });
  if (calm) await t.cdp('Emulation.setEmulatedMedia', { features: [{ name: 'prefers-reduced-motion', value: 'reduce' }] });
  if (flat) await t.cdp('Page.addScriptToEvaluateOnNewDocument', { source: `(${noWebGL})()` });
  const { errorText } = await t.cdp('Page.navigate', { url }); if (errorText) stop(`${arg} does not open: ${errorText}`);
  for (let i = 0; i < 300 && !(await t.run('location.href!=="about:blank"&&performance.getEntriesByType("navigation")[0]?.loadEventEnd>0').catch(() => false)); i++) await t.sleep(100);
  await t.sleep(2000); // what starts right after the opening
  const find = () => t.run(`(${way})(${JSON.stringify(ONLY || '')})`); let w; for (let i = 0; i < 15 && !(w = await find()); i++) await t.sleep(200);
  if (w) { await t.run(`scrollTo({top:${w[0]},behavior:'instant'})`); await t.sleep(1000); w = await find(); } // what loads on the way can move it
  return { t, errors, find, w, scroll: speed => t.run(`(${scroll})(${w[0]},${w[2]},${speed})`) };
}
const told = errors => errors.size ? `${errors.size} script errors\n    ${[...errors].join('\n    ')}` : 'no script errors', ms = v => v === undefined || v === null ? 'unknown' : `${v.toFixed(v < 100 ? 1 : 0)} ms`;

// opens the page once without measuring, because the first page in a new Chrome appears most of a second late, and asks for the graphics card
const { t: warm } = await open(1440), card = await warm.run(() => { const g = document.createElement('canvas').getContext('webgl'); return g ? g.getParameter(g.getExtension('WEBGL_debug_renderer_info')?.UNMASKED_RENDERER_WEBGL || g.RENDERER) : 'none'; }), soft = /none|swiftshader|llvmpipe|software|basic render/i.test(card); await warm.close();
const lines = []; // one after the other: only the tab in front draws at full speed
for (const width of [1440, 390]) { const { t, errors, w, scroll } = await open(width); if (!w) stop(`${width}: nothing to see on the page matches ONLY="${ONLY}"`);
  const [paint, load] = await t.run(() => [performance.getEntriesByName('first-contentful-paint')[0]?.startTime, performance.getEntriesByType('navigation')[0]?.loadEventEnd || null]);
  const speed = Math.max(600, (w[2] - w[0]) / 20), f = (await scroll(speed)).sort((a, b) => a - b), at = p => f[Math.max(0, Math.ceil(f.length * p) - 1)]; // 600 px a second, 20 seconds at most
  lines.push(`${width}x${width < 500 ? 844 : 900}`, `  opening: first contentful paint ${ms(paint)}, loaded ${ms(load)}`, `  scrolling ${w[0]} to ${w[2]} px: ${f.length} frames, median ${ms(at(.5))}, 95th percentile ${ms(at(.95))}, longest ${ms(at(1))}, over 34 ms: ${f.filter(x => x > 34).length}`, `  ${told(errors)}`); await t.close(); }
for (const [name, file, o] of [['reduced motion', 'reduced-motion.png', { calm: true }], ['without WebGL', 'no-webgl.png', { flat: true }]]) { const { t, errors, find, w, scroll } = await open(1440, o); let seen = 'NOTHING TO SEE of this part, so no picture';
  if (w) { await scroll(Math.max(1500, (w[2] - w[0]) / 10)); const now = await find(); if (now) { await t.run(`scrollTo({top:${now[1]},behavior:'instant'})`); await t.sleep(1500); await t.shot(join(out, file)); seen = `picture of the middle: ${join(out, file)}`; } }
  lines.push(`${name} (1440x900)`, `  ${told(errors)}`, `  ${seen}`); await t.close(); }
console.log([`${arg}, ${ONLY ? `only ${ONLY}` : 'the whole page'}`, ...lines, `Drawn by: ${card}`, soft ? 'This hidden Chrome draws in software: the times are only good for comparing two versions, not what the visitor\'s own screen shows.' : 'This hidden Chrome uses the graphics card of this PC; a weaker device will be slower.'].join('\n')); process.exit(0);
