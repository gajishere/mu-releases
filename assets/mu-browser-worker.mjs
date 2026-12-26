/**
 * μ (mu) Built-in Browser Engine (Playwright-compatible CDP Worker)
 *
 * Speaks line-delimited JSON over stdin/stdout so both Mu's Live View Drawer
 * and Mu's Pi RPC extension can control a real Chromium/Edge browser, stream
 * live viewport frames, click/type/scroll, and inspect the DOM with zero npm installs.
 */

import { execFileSync, spawn } from "node:child_process";
import * as fs from "node:fs";
import * as http from "node:http";
import * as os from "node:os";
import * as path from "node:path";
import * as readline from "node:readline";

const FRAME_DIR = process.env.MU_LIVE_VIEW_DIR || path.join(os.tmpdir(), "mu-live-view");
fs.mkdirSync(FRAME_DIR, { recursive: true });

/** The hidden browser closes after this long without a command; the next command brings its page back. */
const IDLE_MS = Number(process.env.MU_BROWSER_IDLE_MS) || 10 * 60 * 1000;

/**
 * The only addresses `open` navigates to. The text is normalised like Mu's policy hook does
 * (`trim()` also strips NBSP / BOM / U+2028..., C0 controls are removed, a scheme-less address gets
 * http(s)://) and then PARSED; only the parsed protocol counts: http:, https: and about:blank, plus
 * file: when the caller says the policy approved it (`allowFile`). Everything else (view-source:,
 * data:, javascript:, chrome:, ftp:, blob:, unparseable text) is refused. An empty URL means
 * "just look at the current page".
 */
function checkBrowserUrl(raw, allowFile) {
	let s = String(raw ?? "").trim().replace(/[\u0000-\u001f\u007f]/g, "").trim();
	if (!s) return { ok: true, url: "" };
	if (!/^[a-zA-Z][a-zA-Z0-9+.-]*:/.test(s)) {
		s = s.startsWith("localhost") || s.startsWith("127.0.0.1") ? `http://${s}` : `https://${s}`;
	}
	let u;
	try {
		u = new URL(s);
	} catch {
		return { ok: false, why: "the URL cannot be parsed" };
	}
	if (u.protocol === "http:" || u.protocol === "https:") return { ok: true, url: u.href };
	if (u.protocol === "about:" && u.href === "about:blank") return { ok: true, url: "about:blank" };
	if (u.protocol === "file:" && allowFile) return { ok: true, url: u.href };
	return { ok: false, why: `the ${u.protocol} scheme is not allowed` };
}

function findBrowserBinary() {
	const localAppData = process.env.LOCALAPPDATA || "";
	const programFiles = process.env.ProgramFiles || "C:\\Program Files";
	const programFilesX86 = process.env["ProgramFiles(x86)"] || "C:\\Program Files (x86)";
	const candidates = [
		process.env.MU_BROWSER_BIN,
		path.join(programFiles, "Google\\Chrome\\Application\\chrome.exe"),
		path.join(programFilesX86, "Google\\Chrome\\Application\\chrome.exe"),
		localAppData ? path.join(localAppData, "Google\\Chrome\\Application\\chrome.exe") : "",
		path.join(programFilesX86, "Microsoft\\Edge\\Application\\msedge.exe"),
		path.join(programFiles, "Microsoft\\Edge\\Application\\msedge.exe"),
		localAppData ? path.join(localAppData, "Microsoft\\Edge\\Application\\msedge.exe") : "",
		path.join(programFiles, "BraveSoftware\\Brave-Browser\\Application\\brave.exe"),
	].filter(Boolean);

	for (const p of candidates) {
		if (fs.existsSync(p)) return p;
	}
	return null;
}

function httpGetJson(url) {
	return new Promise((resolve, reject) => {
		const req = http.get(url, (res) => {
			let data = "";
			res.on("data", (c) => (data += c));
			res.on("end", () => {
				try {
					resolve(JSON.parse(data));
				} catch (e) {
					reject(e);
				}
			});
		});
		req.on("error", reject);
		req.setTimeout(3000, () => {
			req.destroy(new Error("CDP HTTP timeout"));
		});
	});
}

function sleep(ms) {
	return new Promise((r) => setTimeout(r, ms));
}

/** Removes leftover `mu-browser-prof-*` temp profiles older than a day (crashed/killed runs). */
function sweepStaleProfiles(keep) {
	try {
		const tmp = os.tmpdir();
		for (const name of fs.readdirSync(tmp)) {
			if (!name.startsWith("mu-browser-prof-")) continue;
			const full = path.join(tmp, name);
			if (full === keep) continue;
			try {
				if (Date.now() - fs.statSync(full).mtimeMs > 24 * 3600 * 1000) {
					fs.rmSync(full, { recursive: true, force: true });
				}
			} catch {
				// in use or already gone
			}
		}
	} catch {
		// best effort
	}
}

// Runs in the page: what is at a spot, given as a share of the visible width and height.
// Values typed into fields are left out.
const describeElementAt = String((fx, fy) => {
	let el = null;
	let root = document;
	while (root) {
		const hit = root.elementFromPoint(fx * innerWidth, fy * innerHeight);
		if (!hit || hit === el) break;
		el = hit;
		root = hit.shadowRoot;
	}
	if (!el) return null;
	const path = [];
	for (let e = el; e && e.nodeType === 1 && path.length < 6; e = e.parentElement) {
		if (e.id) {
			path.unshift("#" + CSS.escape(e.id));
			break;
		}
		let step = e.tagName.toLowerCase();
		const same = e.parentElement ? [...e.parentElement.children].filter((c) => c.tagName === e.tagName) : [];
		if (same.length > 1) step += `:nth-of-type(${same.indexOf(e) + 1})`;
		path.unshift(step);
	}
	const st = getComputedStyle(el);
	const styles = {};
	for (const k of ["display", "position", "width", "height", "margin", "padding", "color", "background-color", "font-family", "font-size", "font-weight", "line-height", "text-align", "border", "border-radius", "box-shadow", "opacity", "gap", "flex-direction", "align-items", "justify-content", "grid-template-columns", "overflow", "z-index"]) {
		styles[k] = st.getPropertyValue(k);
	}
	// The React components around it say where it is in the code.
	const components = [];
	const key = Object.keys(el).find((k) => k.startsWith("__reactFiber$"));
	for (let f = key && el[key]; f && components.length < 5; f = f.return) {
		const name = typeof f.type === "function" && (f.type.displayName || f.type.name);
		if (name && name.length > 2 && !components.includes(name)) components.push(name);
	}
	const copy = el.cloneNode(true);
	for (const field of [copy, ...copy.querySelectorAll("input,textarea")]) {
		if (field.matches("input,textarea")) field.removeAttribute("value");
		if (field.matches("textarea")) field.textContent = "";
	}
	const html = copy.outerHTML;
	const r = el.getBoundingClientRect();
	return {
		tag: el.tagName.toLowerCase(),
		selector: path.join(" > "),
		text: (el.matches("textarea") ? "" : el.innerText || el.getAttribute("aria-label") || "").trim().replace(/\s+/g, " ").slice(0, 200),
		html: html.length > 3000 ? html.slice(0, 3000) + "\n(cut)" : html,
		styles,
		components,
		box: { x: r.left, y: r.top, width: r.width, height: r.height },
		view: { width: innerWidth, height: innerHeight, scrollX, scrollY },
	};
});

class CdpBrowser {
	constructor() {
		this.proc = null;
		this.ws = null;
		this.port = 0;
		this.headed = false;
		this.nextId = 1;
		this.pending = new Map();
		this.frameSeq = 0;
		this.recentFrames = [];
		this.consoleErrors = [];
		this.profileDir = null;
		this.viewport = { width: 1280, height: 800, deviceScaleFactor: 1, mobile: false };
		this.offline = false;
		/** The page to bring back after an idle close: { url, page, cookies }. */
		this.asleep = null;
		this.woke = false;
	}

	/** Closes an idle hidden browser. Its profile stays, with what only lived in memory kept here. */
	async sleep() {
		// A visible window may be in use by hand, and an offline page could not be loaded again.
		if (this.headed || this.offline || !this.proc || this.ws?.readyState !== WebSocket.OPEN) return;
		const hist = await this.send("Page.getNavigationHistory");
		const url = hist.entries[hist.currentIndex]?.url || "about:blank";
		const { cookies } = await this.send("Network.getAllCookies");
		const page = await this.evalJs(
			"({ origin: location.origin, scroll: [scrollX, scrollY], storage: { ...sessionStorage } })",
		).catch(() => null);
		const proc = this.proc;
		const gone = new Promise((r) => proc.once("exit", r));
		// A normal exit, so the profile is written out in full. It may drop the connection before it answers.
		this.send("Browser.close").catch(() => {});
		await Promise.race([gone, sleep(5000)]);
		await this.close(true);
		// Cookies with an end date are in the profile already.
		this.asleep = { url, page, cookies: cookies.filter((c) => c.session) };
	}

	/** Loads the page an idle close left behind. */
	async wake({ url, page, cookies }) {
		if (url === "about:blank") return;
		for (const { expires, size, session, ...cookie } of cookies) {
			await this.send("Network.setCookies", { cookies: [cookie] }).catch(() => {});
		}
		let script = null;
		if (page) {
			script = await this.send("Page.addScriptToEvaluateOnNewDocument", {
				source: `if (location.origin === ${JSON.stringify(page.origin)}) Object.assign(sessionStorage, ${JSON.stringify(page.storage)});`,
			});
		}
		await this.send("Page.navigate", { url });
		await sleep(1100);
		if (script) await this.send("Page.removeScriptToEvaluateOnNewDocument", script);
		if (page) await this.evalJs(`scrollTo(${page.scroll.map(Number).join()})`).catch(() => {});
		this.woke = true;
	}

	pushConsoleError(msg) {
		const clean = String(msg || "").replace(/\s+/g, " ").trim().slice(0, 240);
		if (!clean) return;
		this.consoleErrors.push(clean);
		if (this.consoleErrors.length > 30) {
			this.consoleErrors.shift();
		}
	}

	async ensureStarted(headed = false) {
		if (this.ws && this.ws.readyState === WebSocket.OPEN && this.proc && !this.proc.killed) {
			if (this.headed === headed) return;
			// Restart with new headed/headless mode while preserving current URL
			const prevUrl = await this.currentUrl().catch(() => "");
			await this.close();
			await this.launch(headed);
			if (prevUrl && prevUrl !== "about:blank") {
				await this.send("Page.navigate", { url: prevUrl });
				await sleep(900);
			}
			return;
		}
		const left = this.asleep;
		await this.launch(headed);
		if (left) {
			this.consoleErrors = [];
			await this.wake(left);
		}
	}

	async launch(headed) {
		const bin = findBrowserBinary();
		if (!bin) {
			throw new Error("No Chromium/Chrome/Edge browser found on this machine.");
		}
		this.headed = Boolean(headed);
		this.port = 0;
		if (!this.asleep) this.profileDir = path.join(os.tmpdir(), `mu-browser-prof-${process.pid}-${Date.now().toString(36)}`);
		this.asleep = null;
		sweepStaleProfiles(this.profileDir);
		fs.mkdirSync(this.profileDir, { recursive: true });
		// A reused profile still names the port of its last run.
		fs.rmSync(path.join(this.profileDir, "DevToolsActivePort"), { force: true });

		const args = [
			"--remote-debugging-port=0",
			`--user-data-dir=${this.profileDir}`,
			"--no-first-run",
			"--no-default-browser-check",
			"--disable-background-networking",
			"--disable-popup-blocking",
			"--window-size=1280,800",
		];
		if (!this.headed) {
			args.push(
				"--headless=new",
				"--mute-audio",
				"--disable-extensions",
				"--disable-sync",
				"--hide-scrollbars",
				"--window-position=-32000,-32000",
				"--disable-features=Translate,MediaRouter",
			);
		}
		args.push("about:blank");

		const proc = spawn(bin, args, {
			stdio: "ignore",
			windowsHide: true,
		});
		this.proc = proc;

		proc.on("exit", () => {
			if (this.proc !== proc) return;
			this.ws = null;
			this.proc = null;
		});

		let targetWs = null;
		for (let i = 0; i < 40; i++) {
			await sleep(150);
			try {
				if (!this.port) {
					// Chromium writes the port it actually bound here: never guess one.
					const first = fs.readFileSync(path.join(this.profileDir, "DevToolsActivePort"), "utf8").split(/\r?\n/)[0];
					this.port = Number(first) || 0;
					if (!this.port) continue;
				}
				const list = await httpGetJson(`http://127.0.0.1:${this.port}/json/list`);
				const page = list.find((t) => t.type === "page" && t.webSocketDebuggerUrl);
				if (page) {
					targetWs = page.webSocketDebuggerUrl;
					break;
				}
			} catch {
				// wait for CDP port to bind
			}
		}
		if (!targetWs) {
			await this.close();
			throw new Error("Browser launched but DevTools WebSocket did not respond.");
		}

		await new Promise((resolve, reject) => {
			const ws = new WebSocket(targetWs);
			ws.addEventListener("open", () => {
				this.ws = ws;
				resolve();
			});
			ws.addEventListener("error", (ev) => {
				reject(new Error(`CDP WebSocket error: ${ev?.message ?? "failed"}`));
			});
			ws.addEventListener("message", (ev) => {
				try {
					const msg = JSON.parse(String(ev.data));
					if (msg.id && this.pending.has(msg.id)) {
						const { resolve: res, reject: rej } = this.pending.get(msg.id);
						this.pending.delete(msg.id);
						if (msg.error) {
							rej(new Error(msg.error.message || "CDP error"));
						} else {
							res(msg.result);
						}
					} else if (msg.method === "Runtime.consoleAPICalled") {
						const t = msg.params?.type;
						if (t === "error" || t === "warning") {
							const text = (msg.params?.args || [])
								.map((a) => a.value ?? a.description ?? "")
								.join(" ");
							this.pushConsoleError(`[console.${t}] ${text}`);
						}
					} else if (msg.method === "Runtime.exceptionThrown") {
						const d = msg.params?.exceptionDetails;
						const txt = d?.exception?.description || d?.text || "Uncaught exception";
						this.pushConsoleError(`[exception] ${txt}`);
					} else if (msg.method === "Network.responseReceived") {
						const r = msg.params?.response;
						if (r && Number(r.status) >= 400) {
							this.pushConsoleError(`[HTTP ${r.status}] ${r.url}`);
						}
					} else if (msg.method === "Network.loadingFailed") {
						const err = msg.params?.errorText || "Network error";
						this.pushConsoleError(`[network] ${err}`);
					}
				} catch {
					// ignore malformed
				}
			});
			ws.addEventListener("close", () => {
				for (const [, p] of this.pending) {
					p.reject(new Error("Browser connection closed"));
				}
				this.pending.clear();
				this.ws = null;
			});
		});

		await this.send("Page.enable");
		await this.send("Runtime.enable");
		await this.send("Network.enable").catch(() => {});
		await this.send("Log.enable").catch(() => {});
		await this.send("Emulation.setDeviceMetricsOverride", this.viewport).catch(() => {});
		if (this.offline) {
			await this.send("Network.emulateNetworkConditions", {
				offline: true,
				latency: 0,
				downloadThroughput: -1,
				uploadThroughput: -1,
			}).catch(() => {});
		}
	}

	send(method, params = {}) {
		if (!this.ws || this.ws.readyState !== WebSocket.OPEN) {
			return Promise.reject(new Error("Browser is not connected"));
		}
		const id = this.nextId++;
		return new Promise((resolve, reject) => {
			const timer = setTimeout(() => {
				if (this.pending.has(id)) {
					this.pending.delete(id);
					reject(new Error(`CDP command timed out: ${method}`));
				}
			}, 15000);
			this.pending.set(id, {
				resolve: (v) => {
					clearTimeout(timer);
					resolve(v);
				},
				reject: (e) => {
					clearTimeout(timer);
					reject(e);
				},
			});
			this.ws.send(JSON.stringify({ id, method, params }));
		});
	}

	async evalJs(expression) {
		const res = await this.send("Runtime.evaluate", {
			expression,
			returnByValue: true,
			awaitPromise: true,
		});
		if (res?.exceptionDetails) {
			throw new Error(res.exceptionDetails.text || "JavaScript evaluation error");
		}
		return res?.result?.value;
	}

	async currentUrl() {
		return String((await this.evalJs("window.location.href")) || "about:blank");
	}

	async currentTitle() {
		return String((await this.evalJs("document.title || ''")) || "");
	}

	async captureFrame(includeBase64 = false, opts = {}) {
		const cdpParams = { format: "png" };
		if (opts.fullPage) {
			cdpParams.captureBeyondViewport = true;
		}
		const shot = await this.send("Page.captureScreenshot", cdpParams);
		const b64 = shot?.data || "";
		const buf = Buffer.from(b64, "base64");
		this.frameSeq += 1;
		const fname = `browser-${process.pid}-${Date.now().toString(36)}-${this.frameSeq}.png`;
		const framePath = path.join(FRAME_DIR, fname);
		fs.writeFileSync(framePath, buf);
		this.recentFrames.push(framePath);
		while (this.recentFrames.length > 4) {
			const old = this.recentFrames.shift();
			try {
				if (old && fs.existsSync(old)) fs.unlinkSync(old);
			} catch {
				// ignore
			}
		}
		let savedPath = undefined;
		if (opts.savePath) {
			const abs = path.resolve(String(opts.savePath));
			fs.mkdirSync(path.dirname(abs), { recursive: true });
			fs.writeFileSync(abs, buf);
			savedPath = abs;
		}
		return { framePath, savedPath, base64: includeBase64 ? b64 : undefined };
	}

	async extractDomSummary() {
		const js = `(() => {
			const visible = (el) => {
				const r = el.getBoundingClientRect();
				if (r.width < 2 || r.height < 2) return false;
				const st = getComputedStyle(el);
				return st.visibility !== 'hidden' && st.display !== 'none';
			};
			const items = [];
			const els = document.querySelectorAll('a,button,input,textarea,select,[role="button"],[role="link"],[contenteditable="true"]');
			for (const el of els) {
				if (!visible(el)) continue;
				const r = el.getBoundingClientRect();
				const tag = el.tagName.toLowerCase();
				const label = (el.innerText || el.getAttribute('aria-label') || el.getAttribute('placeholder') || el.getAttribute('name') || el.getAttribute('href') || '').trim().replace(/\\s+/g, ' ').slice(0, 64);
				items.push(\`<\${tag}> "\${label}" @(\${Math.round(r.left + r.width/2)},\${Math.round(r.top + r.height/2)})\`);
				if (items.length >= 35) break;
			}
			const docEl = document.documentElement;
			const scrollWidth = docEl ? docEl.scrollWidth : 0;
			const clientWidth = docEl ? docEl.clientWidth : window.innerWidth;
			const text = (document.body?.innerText || '').replace(/\\s+/g, ' ').trim().slice(0, 1400);
			return {
				title: document.title || '',
				url: location.href,
				interactive: items,
				text,
				overflow: {
					scrollWidth,
					clientWidth,
					hasHorizontalOverflow: scrollWidth > clientWidth + 1,
				},
			};
		})()`;
		return await this.evalJs(js);
	}

	async handle(cmd) {
		const action = String(cmd.action || "");
		if (action === "close") {
			await this.close();
			return { ok: true, action: "Closed browser", consoleErrors: [] };
		}
		if (action === "clear_errors") {
			this.consoleErrors = [];
			return { ok: true, action: "Cleared console errors", consoleErrors: [] };
		}

		const wantHeaded = typeof cmd.headed === "boolean" ? cmd.headed : this.headed;
		await this.ensureStarted(wantHeaded);

		if (action === "set_viewport") {
			const width = Math.max(240, Math.min(3840, Math.round(Number(cmd.width || 1280))));
			const height = Math.max(320, Math.min(2160, Math.round(Number(cmd.height || 800))));
			const mobile = typeof cmd.mobile === "boolean" ? cmd.mobile : width <= 500;
			const deviceScaleFactor = Number(cmd.deviceScaleFactor || (mobile ? 2 : 1));
			this.viewport = { width, height, mobile, deviceScaleFactor };
			await this.send("Emulation.setDeviceMetricsOverride", this.viewport);
			await sleep(250);
			const dom = await this.extractDomSummary().catch(() => ({ title: "", url: "", interactive: [], text: "" }));
			const { framePath, base64 } = await this.captureFrame(Boolean(cmd.includeBase64));
			return {
				ok: true,
				url: dom.url,
				title: dom.title,
				framePath,
				base64,
				interactive: dom.interactive || [],
				text: dom.text || "",
				overflow: dom.overflow,
				viewport: this.viewport,
				offline: this.offline,
				consoleErrors: [...this.consoleErrors],
				headed: this.headed,
				action: `Viewport ${width}x${height}${mobile ? " (mobile)" : " (desktop)"}`,
			};
		}

		if (action === "set_offline") {
			this.offline = Boolean(cmd.offline);
			await this.send("Network.emulateNetworkConditions", {
				offline: this.offline,
				latency: 0,
				downloadThroughput: -1,
				uploadThroughput: -1,
			});
			const dom = await this.extractDomSummary().catch(() => ({ title: "", url: "", interactive: [], text: "" }));
			const { framePath, base64 } = await this.captureFrame(Boolean(cmd.includeBase64));
			return {
				ok: true,
				url: dom.url,
				title: dom.title,
				framePath,
				base64,
				viewport: this.viewport,
				offline: this.offline,
				consoleErrors: [...this.consoleErrors],
				headed: this.headed,
				action: this.offline ? "Network set to OFFLINE" : "Network restored ONLINE",
			};
		}

		if (action === "screenshot") {
			const dom = await this.extractDomSummary().catch(() => ({ title: "", url: "", interactive: [], text: "" }));
			const { framePath, savedPath, base64 } = await this.captureFrame(Boolean(cmd.includeBase64), {
				savePath: cmd.savePath,
				fullPage: Boolean(cmd.fullPage),
			});
			return {
				ok: true,
				url: dom.url,
				title: dom.title,
				framePath,
				savedPath,
				base64,
				overflow: dom.overflow,
				viewport: this.viewport,
				offline: this.offline,
				consoleErrors: [...this.consoleErrors],
				headed: this.headed,
				action: savedPath ? `Saved screenshot -> ${savedPath}` : "Captured screenshot",
			};
		}

		if (action === "open") {
			const checked = checkBrowserUrl(cmd.url, cmd.allowFile === true);
			if (!checked.ok) {
				throw new Error(`Blocked: ${checked.why}`);
			}
			const url = checked.url;
			this.consoleErrors = [];
			if (url) {
				await this.send("Page.navigate", { url });
				await sleep(1100);
			}
			const dom = await this.extractDomSummary().catch(() => ({ title: "", url, interactive: [], text: "" }));
			const { framePath, base64 } = await this.captureFrame(Boolean(cmd.includeBase64));
			return {
				ok: true,
				url: dom.url || url,
				title: dom.title || "",
				framePath,
				base64,
				interactive: dom.interactive || [],
				text: dom.text || "",
				overflow: dom.overflow,
				viewport: this.viewport,
				offline: this.offline,
				consoleErrors: [...this.consoleErrors],
				headed: this.headed,
				action: `Opened ${dom.url || url}`,
			};
		}

		if (action === "back") {
			const hist = await this.send("Page.getNavigationHistory");
			if (hist.currentIndex > 0) {
				const entry = hist.entries[hist.currentIndex - 1];
				await this.send("Page.navigateToHistoryEntry", { entryId: entry.id });
				await sleep(700);
			}
			const dom = await this.extractDomSummary().catch(() => ({ title: "", url: "", interactive: [], text: "" }));
			const { framePath, base64 } = await this.captureFrame(Boolean(cmd.includeBase64));
			return { ok: true, url: dom.url, title: dom.title, framePath, base64, headed: this.headed, action: "Navigated back" };
		}

		if (action === "reload") {
			await this.send("Page.reload", { ignoreCache: false });
			await sleep(800);
			const dom = await this.extractDomSummary().catch(() => ({ title: "", url: "", interactive: [], text: "" }));
			const { framePath, base64 } = await this.captureFrame(Boolean(cmd.includeBase64));
			return { ok: true, url: dom.url, title: dom.title, framePath, base64, headed: this.headed, action: "Reloaded page" };
		}

		if (action === "snapshot") {
			const dom = await this.extractDomSummary().catch(() => ({ title: "", url: "", interactive: [], text: "" }));
			const { framePath, savedPath, base64 } = await this.captureFrame(Boolean(cmd.includeBase64), {
				savePath: cmd.savePath,
				fullPage: Boolean(cmd.fullPage),
			});
			return {
				ok: true,
				url: dom.url,
				title: dom.title,
				framePath,
				savedPath,
				base64,
				interactive: dom.interactive || [],
				text: dom.text || "",
				overflow: dom.overflow,
				viewport: this.viewport,
				offline: this.offline,
				consoleErrors: [...this.consoleErrors],
				headed: this.headed,
				action: savedPath ? `Saved snapshot -> ${savedPath}` : "Captured snapshot",
			};
		}

		if (action === "click") {
			let label = "";
			if (cmd.selector) {
				const selJson = JSON.stringify(String(cmd.selector));
				const pt = await this.evalJs(`(() => {
					const q = ${selJson};
					let el = null;
					try { el = document.querySelector(q); } catch {}
					if (!el) {
						const low = q.toLowerCase();
						for (const cand of document.querySelectorAll('a,button,input,[role="button"],[role="link"]')) {
							const t = (cand.innerText || cand.getAttribute('aria-label') || cand.value || '').trim().toLowerCase();
							if (t && t.includes(low)) { el = cand; break; }
						}
					}
					if (!el) return null;
					el.scrollIntoView({ block: 'center' });
					const r = el.getBoundingClientRect();
					return { x: Math.round(r.left + r.width/2), y: Math.round(r.top + r.height/2) };
				})()`);
				if (!pt) throw new Error(`Element not found: ${cmd.selector}`);
				await this.clickAt(pt.x, pt.y);
				label = `Clicked ${cmd.selector}`;
			} else if (typeof cmd.x === "number" && typeof cmd.y === "number") {
				await this.clickAt(cmd.x, cmd.y);
				label = `Clicked (${Math.round(cmd.x)}, ${Math.round(cmd.y)})`;
			} else {
				throw new Error("Provide either selector or x/y coordinates.");
			}
			await sleep(600);
			const dom = await this.extractDomSummary().catch(() => ({ title: "", url: "", interactive: [], text: "" }));
			const { framePath, base64 } = await this.captureFrame(Boolean(cmd.includeBase64));
			return {
				ok: true,
				url: dom.url,
				title: dom.title,
				framePath,
				base64,
				interactive: dom.interactive || [],
				text: dom.text || "",
				overflow: dom.overflow,
				viewport: this.viewport,
				offline: this.offline,
				consoleErrors: [...this.consoleErrors],
				headed: this.headed,
				action: label,
			};
		}

		if (action === "pick") {
			const found = await this.evalJs(`(${describeElementAt})(${Number(cmd.fx)}, ${Number(cmd.fy)})`);
			if (!found) throw new Error("There is nothing at that spot.");
			const { framePath } = await this.captureFrame();
			const b = found.box;
			const pad = 12;
			const x = Math.max(0, b.x - pad);
			const y = Math.max(0, b.y - pad);
			const clip = {
				x: x + found.view.scrollX,
				y: y + found.view.scrollY,
				width: Math.max(1, Math.min(found.view.width, b.x + b.width + pad) - x),
				height: Math.max(1, Math.min(found.view.height, b.y + b.height + pad) - y),
				scale: 1,
			};
			const shot = await this.send("Page.captureScreenshot", { format: "png", clip });
			const elementPath = path.join(FRAME_DIR, `picked-${found.tag.replace(/[^a-z0-9-]/g, "")}-${Date.now().toString(36)}.png`);
			fs.writeFileSync(elementPath, Buffer.from(shot?.data || "", "base64"));
			return {
				ok: true,
				url: await this.currentUrl().catch(() => ""),
				title: await this.currentTitle().catch(() => ""),
				framePath,
				elementPath,
				element: found,
				consoleErrors: [...this.consoleErrors],
				headed: this.headed,
				action: `Picked ${found.selector}`,
			};
		}

		if (action === "type") {
			const text = String(cmd.text ?? "");
			if (cmd.selector) {
				const selJson = JSON.stringify(String(cmd.selector));
				const ok = await this.evalJs(`(() => {
					const q = ${selJson};
					let el = null;
					try { el = document.querySelector(q); } catch {}
					if (!el) {
						const low = q.toLowerCase();
						for (const cand of document.querySelectorAll('input,textarea,[contenteditable="true"]')) {
							const t = (cand.getAttribute('placeholder') || cand.getAttribute('aria-label') || cand.getAttribute('name') || '').toLowerCase();
							if (t.includes(low)) { el = cand; break; }
						}
					}
					if (!el) return false;
					el.scrollIntoView({ block: 'center' });
					el.focus();
					if ('value' in el) el.value = '';
					return true;
				})()`);
				if (!ok) throw new Error(`Input not found: ${cmd.selector}`);
			}
			if (text) {
				await this.send("Input.insertText", { text });
			}
			if (cmd.submit) {
				await this.send("Input.dispatchKeyEvent", { type: "keyDown", key: "Enter", code: "Enter", windowsVirtualKeyCode: 13 });
				await this.send("Input.dispatchKeyEvent", { type: "keyUp", key: "Enter", code: "Enter", windowsVirtualKeyCode: 13 });
				await sleep(700);
			} else {
				await sleep(250);
			}
			const dom = await this.extractDomSummary().catch(() => ({ title: "", url: "", interactive: [], text: "" }));
			const { framePath, base64 } = await this.captureFrame(Boolean(cmd.includeBase64));
			return {
				ok: true,
				url: dom.url,
				title: dom.title,
				framePath,
				base64,
				overflow: dom.overflow,
				viewport: this.viewport,
				offline: this.offline,
				consoleErrors: [...this.consoleErrors],
				headed: this.headed,
				action: `Typed into ${cmd.selector || "focused element"}`,
			};
		}

		if (action === "scroll") {
			const dy = Number(cmd.deltaY ?? 500);
			await this.evalJs(`window.scrollBy(0, ${dy})`);
			await sleep(300);
			const dom = await this.extractDomSummary().catch(() => ({ title: "", url: "", interactive: [], text: "" }));
			const { framePath, base64 } = await this.captureFrame(Boolean(cmd.includeBase64));
			return {
				ok: true,
				url: dom.url,
				title: dom.title,
				framePath,
				base64,
				overflow: dom.overflow,
				viewport: this.viewport,
				offline: this.offline,
				consoleErrors: [...this.consoleErrors],
				headed: this.headed,
				action: `Scrolled ${dy > 0 ? "down" : "up"} ${Math.abs(dy)}px`,
			};
		}

		if (action === "eval") {
			const value = await this.evalJs(String(cmd.script || "undefined"));
			const { framePath, base64 } = await this.captureFrame(Boolean(cmd.includeBase64));
			return {
				ok: true,
				url: await this.currentUrl().catch(() => ""),
				title: await this.currentTitle().catch(() => ""),
				framePath,
				base64,
				value,
				viewport: this.viewport,
				offline: this.offline,
				consoleErrors: [...this.consoleErrors],
				headed: this.headed,
				action: "Evaluated JS",
			};
		}

		throw new Error(`Unknown browser action: ${action}`);
	}

	async clickAt(x, y) {
		await this.send("Input.dispatchMouseEvent", { type: "mouseMoved", x, y });
		await this.send("Input.dispatchMouseEvent", { type: "mousePressed", x, y, button: "left", clickCount: 1 });
		await this.send("Input.dispatchMouseEvent", { type: "mouseReleased", x, y, button: "left", clickCount: 1 });
	}

	async close(keepProfile = false) {
		this.asleep = null;
		try {
			if (this.ws) this.ws.close();
		} catch {}
		this.ws = null;
		try {
			if (this.proc && !this.proc.killed) {
				if (process.platform === "win32" && this.proc.pid) {
					try {
						execFileSync("taskkill", ["/F", "/T", "/PID", String(this.proc.pid)], {
							stdio: "ignore",
							windowsHide: true,
						});
					} catch {}
				}
				this.proc.kill();
			}
		} catch {}
		this.proc = null;
		if (this.profileDir && !keepProfile) {
			try {
				fs.rmSync(this.profileDir, { recursive: true, force: true });
			} catch {}
			this.profileDir = null;
		}
	}
}

const browser = new CdpBrowser();
const rl = readline.createInterface({ input: process.stdin, crlfDelay: Infinity });

let commandQueue = Promise.resolve();
let idleTimer;

rl.on("line", (line) => {
	const trimmed = line.trim();
	if (!trimmed) return;
	let req;
	try {
		req = JSON.parse(trimmed);
	} catch {
		return;
	}
	const id = req.id;
	clearTimeout(idleTimer);
	commandQueue = commandQueue.then(async () => {
		try {
			const res = await browser.handle(req);
			if (browser.woke) {
				browser.woke = false;
				res.action = `${res.action} (the page was reloaded after an idle break: logins are kept, unsaved input is not)`;
			}
			if (!res.consoleErrors) res.consoleErrors = [...browser.consoleErrors];
			process.stdout.write(JSON.stringify({ id, ...res }) + "\n");
		} catch (err) {
			process.stdout.write(
				JSON.stringify({ id, ok: false, error: err instanceof Error ? err.message : String(err) }) + "\n",
			);
		}
		clearTimeout(idleTimer);
		idleTimer = setTimeout(() => {
			commandQueue = commandQueue.then(() => browser.sleep()).catch(() => {});
		}, IDLE_MS);
	});
});

rl.on("close", () => {
	commandQueue.finally(async () => {
		await browser.close();
		process.exit(0);
	});
});
