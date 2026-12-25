/**
 * μ (mu) Bridge Extension for Pi 1.8+
 *
 * Loaded automatically by Mu via `pi --mode rpc -e <path>` with JSON config in `MU_BRIDGE_CONFIG`.
 * Provides:
 *   1. The permission gate. This file NEVER decides policy: every bash / fastsh / write / edit / read
 *      call is forwarded to Mu as `ctx.ui.confirm("mu:policy", <json>)` and Mu's Rust policy answers
 *      true (run) or false (blocked). Children started by `spawn_workers` run this same file with
 *      `role: "worker"`; they have no UI, so they ask the Lead over a loopback relay that ends up
 *      in the same `mu:policy` confirm.
 *   2. Real parallel worker delegation (`spawn_workers` tool) mapped directly from Mu's
 *      visual model chain (Min/Max workers, per-stage model/provider/thinking, git worktrees)
 */

import { spawn, execFile, execFileSync, type ChildProcess } from "node:child_process";
import * as crypto from "node:crypto";
import * as fs from "node:fs";
import * as http from "node:http";
import * as os from "node:os";
import * as path from "node:path";
import * as readline from "node:readline";
import { fileURLToPath } from "node:url";
import { promisify } from "node:util";
import type { ExtensionAPI } from "@earendil-works/pi-coding-agent";
import { Type } from "typebox";

const execFileAsync = promisify(execFile);

interface WorkerStageConfig {
	id: string;
	role: string;
	brief?: string;
	kind: string;
	provider: string;
	model: string;
	displayName: string;
	thinking: string;
	ultracode: boolean;
	minWorkers: number;
	maxWorkers: number;
	sandbox: "main" | "worktree" | "read-only";
	trigger: string;
	/** How to start Grok for this stage, all but the prompt. */
	grokArgs?: string[];
}

interface MuRelayConfig {
	url: string;
	token: string;
}

interface MuBridgeConfig {
	/** "lead" for processes Mu drives over RPC; "worker" for children started by `spawn_workers`. */
	role?: "lead" | "worker";
	/** Absolute path of this extension as installed by Mu; passed to children with `-e`. */
	extensionPath?: string;
	/** Worker role only: "Worker 2 · Coder". */
	workerLabel?: string;
	/** Worker role only: the sandbox the worker was started with (forwarded; can only tighten policy). */
	sandbox?: "read-only" | "main" | "worktree";
	/** Worker role only: loopback relay back to the Lead's confirm channel. */
	relay?: MuRelayConfig;
	workingDir: string;
	readOnly?: boolean;
	// NOTE: the policy fields below are NOT consulted for tool gating (Mu's Rust policy decides from live
	// settings). They only describe how the agy worker is launched.
	requireShellApproval: boolean;
	autoApproveReadOnly: boolean;
	bypassPermissions?: boolean;
	protectedGlobs: string[];
	builtinProtected?: string[];
	globalMaxWorkers: number;
	autoPruneWorktrees: boolean;
	noContextFiles: boolean;
	extraPiFlags: string[];
	agyBin?: string | null;
	grokBin?: string | null;
	grokApiKey?: boolean;
	fastshBin?: string | null;
	codexFastMode?: boolean;
	browserEnabled?: boolean;
	browserHeaded?: boolean;
	computerUseEnabled?: boolean;
	liveViewDir?: string;
	browserWorkerScript?: string;
	workers: WorkerStageConfig[];
	/** Mu's "who does what" list for the lead, worked out from the chain. */
	leadDuties?: string;
	/** Role for a task that names none: the code-editing worker when there is one. */
	defaultRole?: string;
	/** When set, `spawn_workers` dispatches detached background waves via Mu's loopback bridge. */
	asyncWorkersSessionId?: string;
}

interface WorkerUsage {
	input: number;
	output: number;
	cacheRead: number;
}

interface WorkerResult {
	index: number;
	role: string;
	provider: string;
	effort: string;
	model: string;
	sandbox: string;
	task: string;
	status: "pending" | "running" | "done" | "failed" | "aborted";
	output: string;
	error?: string;
	worktreePath?: string;
	changedFiles: string[];
	diffPreview?: string;
	usage: WorkerUsage;
	durationMs: number;
	tracker: ActivityTracker;
	stream: WorkerStream;
}

function findMuBridgeConfig(cfg: MuBridgeConfig): { port: number; token: string } | null {
	const candidates: string[] = [];
	if (process.env.MU_CONFIG_DIR && process.env.MU_CONFIG_DIR.trim()) {
		candidates.push(process.env.MU_CONFIG_DIR.trim());
	}
	if (cfg.extensionPath && cfg.extensionPath.trim()) {
		candidates.push(path.dirname(path.dirname(cfg.extensionPath)));
		candidates.push(path.dirname(cfg.extensionPath));
	}
	if (process.platform === "win32") {
		const appData = process.env.APPDATA || path.join(os.homedir(), "AppData", "Roaming");
		candidates.push(path.join(appData, "mu", "mu", "config"));
	} else if (process.platform === "darwin") {
		candidates.push(path.join(os.homedir(), "Library", "Application Support", "dev.mu.mu"));
	} else {
		const xdg = process.env.XDG_CONFIG_HOME || path.join(os.homedir(), ".config");
		candidates.push(path.join(xdg, "mu"));
	}
	for (const dir of candidates) {
		const p = path.join(dir, "mu-browser-bridge.json");
		try {
			if (fs.existsSync(p)) {
				const parsed = JSON.parse(fs.readFileSync(p, "utf8")) as { port?: unknown; token?: unknown };
				if (typeof parsed.port === "number" && typeof parsed.token === "string" && parsed.token) {
					return { port: parsed.port, token: parsed.token };
				}
			}
		} catch {
			// continue checking fallbacks
		}
	}
	return null;
}

function dispatchWorkersViaBridge(
	cfg: MuBridgeConfig,
	sessionId: string,
	tasks: Array<{ role?: string; task: string }>,
): Promise<{ ok: boolean; wave_id?: number; workers?: any[]; error?: string } | null> {
	const bridge = findMuBridgeConfig(cfg);
	if (!bridge) return Promise.resolve(null);
	const body = JSON.stringify({
		kind: "mu_control",
		session_id: sessionId,
		action: "dispatch_workers",
		params: { tasks },
	});
	return new Promise((resolve) => {
		const req = http.request(
			{
				hostname: "127.0.0.1",
				port: bridge.port,
				path: "/control",
				method: "POST",
				headers: {
					"Content-Type": "application/json",
					"Content-Length": Buffer.byteLength(body),
					"X-Mu-Token": bridge.token,
				},
				timeout: 12000,
			},
			(res) => {
				let raw = "";
				res.setEncoding("utf8");
				res.on("data", (chunk) => {
					raw += chunk;
				});
				res.on("end", () => {
					try {
						const parsed = JSON.parse(raw) as {
							ok?: unknown;
							wave_id?: number;
							workers?: any[];
							error?: string;
						};
						if (typeof parsed.ok === "boolean") {
							resolve({
								ok: parsed.ok,
								wave_id: parsed.wave_id,
								workers: parsed.workers,
								error: parsed.error,
							});
						} else {
							resolve(null);
						}
					} catch {
						resolve(null);
					}
				});
			},
		);
		req.on("error", () => resolve(null));
		req.on("timeout", () => {
			req.destroy();
			resolve(null);
		});
		req.write(body);
		req.end();
	});
}

function loadBridgeConfig(): MuBridgeConfig | null {
	const raw = process.env.MU_BRIDGE_CONFIG;
	if (!raw || !raw.trim()) return null;
	try {
		return JSON.parse(raw) as MuBridgeConfig;
	} catch {
		return null;
	}
}

function killPidTreeWindows(pid: number | undefined): void {
	if (!pid) return;
	if (process.platform === "win32") {
		try {
			execFileSync("taskkill", ["/F", "/T", "/PID", String(pid)], {
				stdio: "ignore",
				windowsHide: true,
			});
		} catch {
			// ignore if already exited
		}
	}
}

function truncateForApproval(s: string, max = 8000): string {
	const chars = Array.from(s);
	if (chars.length <= max) return s;
	return `${chars.slice(0, max).join("")}\n[truncated ${chars.length - max} chars]`;
}

// ---------------------------------------------------------------------------------------------
// Policy forwarding. This file contains NO classifier: whether a call may run is decided by Mu.
// ---------------------------------------------------------------------------------------------

const POLICY_TITLE = "mu:policy";
const POLICY_BLOCK_REASON = "Blocked by mu policy or declined by the user";
const RELAY_BODY_LIMIT = 64 * 1024;
const RELAY_TIMEOUT_MS = 10 * 60 * 1000;

function textOf(v: unknown): string {
	if (typeof v === "string") return v;
	if (v === undefined || v === null) return "";
	// A non-string where a command/path belongs is passed on as text; Mu's classifier will not
	// recognise it as read-only.
	try {
		return JSON.stringify(v) ?? "";
	} catch {
		return String(v);
	}
}

/**
 * What `browser_open` may navigate to. The text is normalised exactly like the browser worker does
 * (`trim()`, which also strips NBSP / BOM / U+2028 and friends, then C0 controls are removed, then a
 * scheme-less address gets `http(s)://`) and then PARSED; only the parsed protocol decides:
 *   - http: / https: / about:blank  -> "web": no policy question;
 *   - file:                          -> "file": goes through the FileRead policy question;
 *   - anything else (view-source:, data:, javascript:, chrome:, ftp:, blob:, unparseable) -> "blocked".
 * `url` is the canonical form that is navigated to; the worker re-validates it.
 */
type BrowserUrl =
	| { kind: "web"; url: string }
	| { kind: "file"; url: string; path: string }
	| { kind: "blocked"; url: string; why: string };

function classifyBrowserUrl(raw: unknown): BrowserUrl {
	if (typeof raw !== "string") return { kind: "blocked", url: "", why: "the URL is not text" };
	let s = raw.trim().replace(/[\u0000-\u001f\u007f]/g, "").trim();
	if (!s) return { kind: "blocked", url: "", why: "empty URL" };
	if (!/^[a-zA-Z][a-zA-Z0-9+.-]*:/.test(s)) {
		s = s.startsWith("localhost") || s.startsWith("127.0.0.1") ? `http://${s}` : `https://${s}`;
	}
	let u: URL;
	try {
		u = new URL(s);
	} catch {
		return { kind: "blocked", url: s, why: "the URL cannot be parsed" };
	}
	switch (u.protocol) {
		case "http:":
		case "https:":
			return { kind: "web", url: u.href };
		case "about:":
			return u.href === "about:blank"
				? { kind: "web", url: "about:blank" }
				: { kind: "blocked", url: s, why: "only about:blank is allowed" };
		case "file:": {
			let p = "";
			try {
				p = fileURLToPath(u);
			} catch {
				p = "";
			}
			return { kind: "file", url: u.href, path: p };
		}
		default:
			return { kind: "blocked", url: s, why: `the ${u.protocol} scheme is not allowed` };
	}
}

/** The path `browser_screenshot` writes to: trimmed like JavaScript (and so Pi) does, resolved against `base`. */
function resolveSavePath(raw: unknown, base: string): string {
	const trimmed = String(raw ?? "").trim();
	if (!trimmed) return "";
	return path.isAbsolute(trimmed) ? trimmed : path.resolve(base, trimmed);
}

/**
 * The wire form of a gated tool call, or null for tools that are not gated.
 * Pure data extraction: no decision is made here.
 *
 * Besides bash / fastsh / write / edit / read this forwards the other tools that touch local files:
 * Pi's own grep / find / ls (as a read of their directory argument; grep also marks it `recursive`,
 * because it reads everything below it), `switch_workspace` (kind "workspace") and the browser tools that read or write a local path. An unusable local path
 * is sent as an empty path, which Mu refuses as malformed. `baseDir` is where relative paths of
 * the browser tools resolve.
 */
function buildPolicyPayload(
	toolName: string,
	rawInput: unknown,
	baseDir?: string,
): Record<string, unknown> | null {
	const input = (rawInput && typeof rawInput === "object" ? rawInput : {}) as Record<string, unknown>;
	switch (toolName) {
		case "bash":
			return { v: 1, tool: "bash", command: textOf(input.command) };
		case "fastsh_run": {
			const payload: Record<string, unknown> = { v: 1, tool: "fastsh_run", cmds: [textOf(input.cmd)] };
			if (input.cwd !== undefined && input.cwd !== null) payload.cwd = textOf(input.cwd);
			return payload;
		}
		case "fastsh_batch": {
			const cmds: string[] = [];
			const cwds: string[] = [];
			if (Array.isArray(input.cmds)) {
				for (const c of input.cmds) cmds.push(textOf(c));
			} else if (input.cmds !== undefined && input.cmds !== null) {
				cmds.push(textOf(input.cmds));
			}
			if (Array.isArray(input.jobs)) {
				for (const j of input.jobs) {
					if (j && typeof j === "object") {
						const job = j as Record<string, unknown>;
						cmds.push(textOf(job.cmd));
						if (job.cwd !== undefined && job.cwd !== null) cwds.push(textOf(job.cwd));
					} else {
						cmds.push(textOf(j));
					}
				}
			} else if (input.jobs !== undefined && input.jobs !== null) {
				cmds.push(textOf(input.jobs));
			}
			const payload: Record<string, unknown> = { v: 1, tool: "fastsh_batch", cmds };
			if (input.cwd !== undefined && input.cwd !== null) payload.cwd = textOf(input.cwd);
			if (cwds.length > 0) payload.cwds = cwds;
			return payload;
		}
		case "write":
		case "edit":
		case "read":
			return { v: 1, tool: toolName, path: textOf(input.path ?? input.file_path) };
		case "grep":
			// Reads the contents of everything below `path`: Mu also asks when that root is a directory
			// ABOVE its own data (`recursive`). Files below the root that match a protected pattern are not
			// checked (a documented limit: that would ask on nearly every search).
			return { v: 1, tool: "read", path: textOf(input.path ?? input.dir ?? "."), recursive: true };
		case "find":
		case "ls":
			// Names only: just the root is checked.
			return { v: 1, tool: "read", path: textOf(input.path ?? input.dir ?? ".") };
		case "switch_workspace":
			return { v: 1, tool: "workspace", path: textOf(input.path) };
		case "browser_screenshot":
			// The same trimmed, absolute path the tool writes to (see `resolveSavePath`).
			return { v: 1, tool: "write", path: resolveSavePath(input.save_path, baseDir ?? process.cwd()) };
		case "browser_open": {
			const target = classifyBrowserUrl(input.url);
			if (target.kind === "web") return null;
			// `browser: true` stops the no-UI fallback below from treating this read as harmless.
			if (target.kind === "file") return { v: 1, tool: "read", path: target.path, browser: true };
			return {
				v: 1,
				tool: "read",
				path: "",
				browser: true,
				block: `Blocked: browser_open will not open this URL (${target.why}).`,
			};
		}
		default:
			return null;
	}
}

/** Child side of the relay: asks the Lead (over loopback HTTP) and fails closed on any problem. */
async function askRelay(
	relay: MuRelayConfig,
	payload: Record<string, unknown>,
	signal: AbortSignal | undefined,
): Promise<boolean> {
	const ctl = new AbortController();
	const timer = setTimeout(() => ctl.abort(), RELAY_TIMEOUT_MS);
	const onAbort = () => ctl.abort();
	if (signal) {
		if (signal.aborted) ctl.abort();
		else signal.addEventListener("abort", onAbort, { once: true });
	}
	try {
		const res = await fetch(relay.url, {
			method: "POST",
			headers: { "content-type": "application/json" },
			body: JSON.stringify({ token: relay.token, payload }),
			signal: ctl.signal,
		});
		if (res.status !== 200) return false;
		const data = (await res.json()) as { approved?: unknown };
		return data.approved === true;
	} catch {
		return false;
	} finally {
		clearTimeout(timer);
		if (signal) signal.removeEventListener("abort", onAbort);
	}
}

/**
 * Lead side of the relay. Started lazily when `spawn_workers` first runs. Children POST
 * `{token, payload}`; the payload is forwarded as the same `mu:policy` confirm the Lead itself uses.
 */
interface RelayWorker {
	label: string;
	sandbox: string;
	cwd: string;
	tokenBuf: Buffer;
	/** Display only: called with true while one of this worker's questions waits for the user, false after. */
	onWait?: (waiting: boolean) => void;
}

/**
 * Delay before marking a worker as "waiting for approval" on the Lead UI.
 * Auto-allowed / auto-denied policy checks resolve in <5 ms and skip two synchronous
 * progress flushes + stdout IPC roundtrips; real human approval cards still show promptly.
 */
const APPROVAL_WAIT_NOTIFY_MS = 150;

class PolicyRelay {
	/**
	 * One token per worker. The relay, not the child, decides which `worker` label and `sandbox` a
	 * request carries: whatever the child puts in its payload for those fields is discarded.
	 */
	private tokens = new Map<string, RelayWorker>();
	private url = "";
	private server: http.Server | null = null;
	private starting: Promise<string> | null = null;
	private live: Array<{ ctx: any }> = [];
	private pending = new Set<(approved: boolean) => void>();

	/**
	 * Registers one worker and returns the credentials only that worker is given. `cwd` is the
	 * directory the worker is spawned in; relative paths in its requests resolve against it (the
	 * worker's worktree is not the Lead's directory), and it is stamped on every request.
	 */
	issue(label: string, sandbox: string, cwd: string, onWait?: (waiting: boolean) => void): MuRelayConfig {
		const token = crypto.randomBytes(32).toString("hex");
		this.tokens.set(token, {
			label,
			sandbox,
			cwd: path.resolve(cwd),
			tokenBuf: Buffer.from(token, "utf8"),
			onWait,
		});
		return { url: this.url, token };
	}

	revoke(token: string | undefined): void {
		if (token) this.tokens.delete(token);
	}

	start(): Promise<string> {
		if (!this.starting) {
			const starting = new Promise<string>((resolve, reject) => {
				const server = http.createServer((req, res) => this.handle(req, res));
				server.on("error", (err) => reject(err));
				server.listen(0, "127.0.0.1", () => {
					const addr = server.address();
					if (!addr || typeof addr === "string") {
						reject(new Error("policy relay address unavailable"));
						return;
					}
					server.unref();
					this.server = server;
					this.url = `http://127.0.0.1:${addr.port}/policy`;
					resolve(this.url);
				});
			});
			starting.catch(() => {
				this.starting = null;
			});
			this.starting = starting;
		}
		return this.starting;
	}

	/** Makes `ctx` the confirm channel for the duration of one `spawn_workers` run; returns a detach function. */
	attach(ctx: any, signal: AbortSignal | undefined): () => void {
		const entry = { ctx };
		this.live.push(entry);
		const onAbort = () => this.denyAll();
		if (signal) {
			if (signal.aborted) onAbort();
			else signal.addEventListener("abort", onAbort, { once: true });
		}
		return () => {
			this.live = this.live.filter((e) => e !== entry);
			if (signal) signal.removeEventListener("abort", onAbort);
		};
	}

	denyAll(): void {
		for (const finish of [...this.pending]) finish(false);
	}

	close(): void {
		this.denyAll();
		this.live = [];
		this.tokens.clear();
		const server = this.server;
		this.server = null;
		this.starting = null;
		try {
			server?.close();
		} catch {
			// ignore
		}
	}

	/** The worker a token was issued to, or null. Compares against every issued token in constant time each. */
	private lookup(given: unknown): RelayWorker | null {
		if (typeof given !== "string") return null;
		const a = Buffer.from(given, "utf8");
		let found: RelayWorker | null = null;
		for (const entry of this.tokens.values()) {
			const b = entry.tokenBuf;
			if (a.length === b.length && crypto.timingSafeEqual(a, b)) found = entry;
		}
		return found;
	}

	private confirm(message: string, signal: AbortSignal): Promise<boolean> {
		const target = this.live.length > 0 ? this.live[this.live.length - 1].ctx : null;
		if (!target || !target.hasUI) return Promise.resolve(false);
		return new Promise<boolean>((resolve) => {
			let done = false;
			const finish = (approved: boolean) => {
				if (done) return;
				done = true;
				this.pending.delete(finish);
				resolve(approved);
			};
			this.pending.add(finish);
			try {
				Promise.resolve(target.ui.confirm(POLICY_TITLE, message, { signal })).then(
					(ok: unknown) => finish(ok === true),
					() => finish(false),
				);
			} catch {
				finish(false);
			}
		});
	}

	private handle(req: http.IncomingMessage, res: http.ServerResponse): void {
		const reply = (status: number, body: unknown) => {
			if (res.headersSent || res.writableEnded) return;
			const text = JSON.stringify(body);
			res.writeHead(status, { "content-type": "application/json", "content-length": Buffer.byteLength(text) });
			res.end(text);
		};
		if (req.method !== "POST" || req.url !== "/policy") {
			reply(404, { approved: false });
			return;
		}
		const declared = Number(req.headers["content-length"] ?? 0);
		if (Number.isFinite(declared) && declared > RELAY_BODY_LIMIT) {
			reply(413, { approved: false });
			req.resume();
			return;
		}
		// Known limit: aborting here cancels the confirm locally, but Pi's RPC has no message to withdraw an
		// extension UI request, so the card for a worker that died meanwhile stays visible until answered.
		const abort = new AbortController();
		res.on("close", () => abort.abort());
		const chunks: Buffer[] = [];
		let size = 0;
		let tooBig = false;
		req.on("data", (chunk: Buffer) => {
			if (tooBig) return;
			size += chunk.length;
			if (size > RELAY_BODY_LIMIT) {
				tooBig = true;
				chunks.length = 0;
				reply(413, { approved: false });
				return;
			}
			chunks.push(chunk);
		});
		req.on("error", () => reply(400, { approved: false }));
		req.on("end", () => {
			if (tooBig) return;
			let parsed: any;
			try {
				parsed = JSON.parse(Buffer.concat(chunks).toString("utf8"));
			} catch {
				reply(400, { approved: false });
				return;
			}
			const who = this.lookup(parsed?.token);
			if (!who) {
				reply(401, { approved: false });
				return;
			}
			const given = parsed?.payload;
			if (!given || typeof given !== "object" || Array.isArray(given)) {
				reply(400, { approved: false });
				return;
			}
			// Identity and sandbox come from the relay's own record of this token, never from the child.
			const payload: Record<string, unknown> = { ...given };
			delete payload.worker;
			delete payload.sandbox;
			delete payload.workerCwd;
			// `cwd` belongs to fastsh calls, so the worker's own directory has its own field.
			payload.workerCwd = who.cwd;
			payload.worker = who.label;
			if (who.sandbox) payload.sandbox = who.sandbox;
			// Only surface "waiting for approval" if Mu does not immediately auto-allow/auto-deny.
			// Dispatch the policy confirm first and send the HTTP reply before flushing UI state so
			// routine worker tool calls never stall on Lead progress serialization.
			let settled = false;
			let waitNotified = false;
			const waitTimer = who.onWait
				? setTimeout(() => {
						if (settled) return;
						waitNotified = true;
						try {
							who.onWait?.(true);
						} catch {
							// display only
						}
					}, APPROVAL_WAIT_NOTIFY_MS)
				: null;
			(waitTimer as { unref?: () => void } | null)?.unref?.();
			const finish = (approved: boolean) => {
				if (settled) return;
				settled = true;
				if (waitTimer) clearTimeout(waitTimer);
				reply(200, { approved });
				if (waitNotified) {
					waitNotified = false;
					try {
						who.onWait?.(false);
					} catch {
						// display only
					}
				}
			};
			this.confirm(JSON.stringify(payload), abort.signal).then(
				(approved) => finish(approved),
				() => finish(false),
			);
		});
	}
}

/**
 * Forwards one gated call to Mu and returns whether it may run. `reason` is set when blocked.
 * Without a UI and without a relay everything except reads is refused (never a local fallback).
 */
async function askPolicy(
	cfg: MuBridgeConfig,
	payload: Record<string, unknown>,
	ctx: any,
	signal: AbortSignal | undefined,
): Promise<{ ok: boolean; reason?: string }> {
	// A worker's label and sandbox are filled in by the Lead's relay from the token it issued to this
	// worker; anything a child claims about itself is ignored there.
	const body: Record<string, unknown> = { ...payload };
	// A call this file already refuses (e.g. a browser URL scheme that is never allowed) is never sent.
	if (typeof body.block === "string") return { ok: false, reason: body.block };
	const isWorker = cfg.role === "worker";
	try {
		if (isWorker && cfg.relay) {
			const ok = await askRelay(cfg.relay, body, signal);
			return ok ? { ok: true } : { ok: false, reason: POLICY_BLOCK_REASON };
		}
		if (ctx?.hasUI) {
			const ok = (await ctx.ui.confirm(POLICY_TITLE, JSON.stringify(body))) === true;
			return ok ? { ok: true } : { ok: false, reason: POLICY_BLOCK_REASON };
		}
		if (cfg.relay) {
			const ok = await askRelay(cfg.relay, body, signal);
			return ok ? { ok: true } : { ok: false, reason: POLICY_BLOCK_REASON };
		}
	} catch {
		return { ok: false, reason: POLICY_BLOCK_REASON };
	}
	if (payload.tool === "read" && !payload.browser) return { ok: true };
	return {
		ok: false,
		reason: "Blocked: no interactive Mu UI or policy relay is available to approve this tool call",
	};
}

function resolveFastshBin(cfg: MuBridgeConfig): string | null {
	if (cfg.fastshBin && cfg.fastshBin.trim() && fs.existsSync(cfg.fastshBin.trim())) {
		return cfg.fastshBin.trim();
	}
	if (process.platform === "win32" && process.env.LOCALAPPDATA) {
		const candidate = path.join(process.env.LOCALAPPDATA, "fastsh", "fastsh.exe");
		if (fs.existsSync(candidate)) {
			return candidate;
		}
	}
	return null;
}

async function isGitRepo(dir: string): Promise<boolean> {
	try {
		const { stdout } = await execFileAsync("git", ["rev-parse", "--is-inside-work-tree"], {
			cwd: dir,
			encoding: "utf8",
			windowsHide: true,
		});
		return stdout.trim() === "true";
	} catch {
		return false;
	}
}

const WORKTREE_INCLUDE = ".worktreeinclude";

/** Copies a file or folder like `bring` in git.rs: packages are linked, links to other folders left out. */
async function bring(from: string, to: string, link: boolean): Promise<void> {
	try {
		const st = await fs.promises.lstat(from);
		if (st.isFile()) {
			await fs.promises.mkdir(path.dirname(to), { recursive: true });
			if (fs.existsSync(to)) return;
			if (link && (await fs.promises.link(from, to).then(() => true, () => false))) return;
			await fs.promises.copyFile(from, to, fs.constants.COPYFILE_EXCL);
		} else if (st.isDirectory()) {
			const name = path.basename(from);
			// `.cache`, `.prisma`, `.bin` and the like are written into while working.
			const linkInside = (link || name === "node_modules") && (name === "node_modules" || !name.startsWith("."));
			await fs.promises.mkdir(to, { recursive: true });
			const names = (await fs.promises.readdir(from)).filter((n) => n !== ".cache");
			const next = async () => {
				for (let n = names.pop(); n !== undefined; n = names.pop()) await bring(path.join(from, n), path.join(to, n), linkInside);
			};
			await Promise.all(Array.from({ length: name === "node_modules" ? 8 : 1 }, next));
		}
	} catch {
		// A file that can't be brought is left out.
	}
}

/** Brings the files named in `.worktreeinclude` into a fresh worktree, by the rules of `bring_ignored_files` in git.rs. */
async function bringIgnoredFiles(repoDir: string, wtPath: string): Promise<void> {
	try {
		const top = (
			await execFileAsync("git", ["rev-parse", "--show-toplevel"], { cwd: repoDir, encoding: "utf8", windowsHide: true })
		).stdout.trim();
		if (!top || !fs.existsSync(path.join(top, WORKTREE_INCLUDE))) return;
		const { stdout: listed } = await execFileAsync(
			"git",
			["ls-files", "--others", "--ignored", "--directory", "-z", `--exclude-from=${WORKTREE_INCLUDE}`],
			{ cwd: top, encoding: "utf8", maxBuffer: 64 * 1024 * 1024, windowsHide: true },
		);
		if (!listed) return;
		// Asked in the worktree, whose `.gitignore` can differ from an edited one here.
		const ignored = await new Promise<string>((resolve) => {
			const child = spawn("git", ["check-ignore", "-z", "--stdin"], {
				cwd: wtPath,
				stdio: ["pipe", "pipe", "ignore"],
				windowsHide: true,
			});
			const chunks: Buffer[] = [];
			child.stdout.on("data", (c: Buffer) => chunks.push(c));
			child.on("error", () => resolve(""));
			child.on("close", () => resolve(Buffer.concat(chunks).toString("utf8")));
			child.stdin.on("error", () => {});
			child.stdin.end(listed);
		});
		for (const raw of ignored.split("\0")) {
			const rel = raw.replace(/\/+$/, "");
			if (!rel || path.isAbsolute(rel) || rel.split(/[\\/]/).includes("..")) continue;
			await bring(path.join(top, rel), path.join(wtPath, rel), false);
		}
	} catch {
		// The worker still runs, without these files.
	}
}

async function createWorkerWorktree(repoDir: string, roleSlug: string, idx: number): Promise<string | null> {
	const safe = roleSlug.replace(/[^\w-]+/g, "-").slice(0, 24) || "worker";
	const wtPath = path.join(os.tmpdir(), `mu-wt-${safe}-${idx}-${Date.now().toString(36)}`);
	try {
		await execFileAsync("git", ["worktree", "add", "--detach", wtPath, "HEAD"], {
			cwd: repoDir,
			encoding: "utf8",
			windowsHide: true,
		});
		await bringIgnoredFiles(repoDir, wtPath);
		return wtPath;
	} catch {
		return null;
	}
}

/**
 * Inspects a worker worktree. `unknown` is true when git could not tell us whether the worktree holds work
 * (status failed): callers must then KEEP the worktree. `hasCommits` is true when HEAD has commits that are
 * not on any branch/remote/tag (they would be lost if the worktree were removed).
 */
async function inspectWorktreeChanges(
	wtPath: string,
): Promise<{ files: string[]; diff: string; unknown: boolean; hasCommits: boolean }> {
	let files: string[] = [];
	let diff = "";
	let unknown = false;
	let hasCommits = false;

	const [statusRes, aheadRes] = await Promise.allSettled([
		execFileAsync("git", ["status", "--porcelain", "--untracked-files=all"], {
			cwd: wtPath,
			encoding: "utf8",
			windowsHide: true,
			maxBuffer: 16 * 1024 * 1024,
		}),
		execFileAsync("git", ["rev-list", "-n1", "HEAD", "--not", "--branches", "--remotes", "--tags"], {
			cwd: wtPath,
			encoding: "utf8",
			windowsHide: true,
		}),
	]);

	if (statusRes.status === "fulfilled") {
		const statusOut = statusRes.value.stdout.trim();
		files = statusOut
			? statusOut
					.split(/\r?\n/)
					.map((l) => l.trim())
					.filter(Boolean)
			: [];
	} else {
		unknown = true;
	}

	if (aheadRes.status === "fulfilled") {
		hasCommits = aheadRes.value.stdout.trim().length > 0;
	} else {
		unknown = true;
	}

	if (files.length > 0) {
		try {
			const { stdout: diffOut } = await execFileAsync("git", ["diff", "HEAD", "--no-color", "--unified=2"], {
				cwd: wtPath,
				encoding: "utf8",
				windowsHide: true,
				maxBuffer: 16 * 1024 * 1024,
			});
			diff = diffOut.slice(0, 10_000);
		} catch {
			// Keep the file list; only the preview is lost.
			diff = "";
		}
	}

	return { files, diff, unknown, hasCommits };
}

async function pruneWorkerWorktree(repoDir: string, wtPath: string): Promise<void> {
	try {
		await execFileAsync("git", ["worktree", "remove", "--force", wtPath], {
			cwd: repoDir,
			encoding: "utf8",
			windowsHide: true,
		});
	} catch {
		// ignore cleanup failure
	}
	try {
		await fs.promises.rm(wtPath, { recursive: true, force: true });
	} catch {
		// ignore cleanup failure
	}
}

function resolveWindowsPiCmdScript(cmdPath: string): string | null {
	try {
		const content = fs.readFileSync(cmdPath, "utf8");
		const parent = path.dirname(cmdPath);
		for (const marker of ['"%dp0%\\', '"%~dp0\\', '"%dp0%', '"%~dp0']) {
			const start = content.indexOf(marker);
			if (start === -1) continue;
			const after = content.slice(start + marker.length);
			const end = after.indexOf('"');
			if (end === -1) continue;
			const rel = after.slice(0, end).replace(/^[\\/]+/, "");
			if (/\.(js|mjs|cjs)$/i.test(rel)) {
				const script = path.join(parent, rel);
				if (fs.existsSync(script)) return script;
			}
		}
	} catch {
		// ignore unreadable shim
	}
	return null;
}

function getPiInvocation(args: string[]): { command: string; args: string[]; shell: boolean } {
	const currentScript = process.argv[1];
	const isBunVirtual =
		currentScript !== undefined &&
		(currentScript.startsWith("/$bunfs/root/") || /^[A-Za-z]:[\\/]~BUN[\\/]root[\\/]/.test(currentScript));
	if (currentScript && !isBunVirtual && fs.existsSync(currentScript)) {
		return { command: process.execPath, args: [currentScript, ...args], shell: false };
	}
	const execName = path.basename(process.execPath).toLowerCase();
	if (!/^(node|bun)(\.exe)?$/.test(execName)) {
		return { command: process.execPath, args, shell: false };
	}
	if (process.platform === "win32") {
		const pathEntries = (process.env.PATH || process.env.Path || "")
			.split(path.delimiter)
			.map((p) => p.trim().replace(/^"+|"+$/g, ""))
			.filter(Boolean);
		for (const dir of pathEntries) {
			const exe = path.join(dir, "pi.exe");
			if (fs.existsSync(exe)) {
				return { command: exe, args, shell: false };
			}
			const cmd = path.join(dir, "pi.cmd");
			if (fs.existsSync(cmd)) {
				const script = resolveWindowsPiCmdScript(cmd);
				if (script) {
					return { command: process.execPath, args: [script, ...args], shell: false };
				}
				return { command: cmd, args, shell: true };
			}
		}
		return { command: "pi", args, shell: true };
	}
	return { command: "pi", args, shell: false };
}

// ---- Live worker activity (display only: every string here is model-controlled and never interpreted) ----

/** Collapse whitespace/control chars (incl. ESC, newlines) to single spaces, trim, cap at `max` chars with "…". */
export function cleanLine(value: unknown, max: number): string {
	let s: string;
	try {
		s = typeof value === "string" ? value : value == null ? "" : String(value);
	} catch {
		s = "";
	}
	// The cut counts UTF-16 code units and can split a surrogate pair: drop the orphaned high half.
	s = s
		.slice(0, max * 8 + 64)
		.replace(/[\ud800-\udbff]$/, "")
		.replace(/[\u0000-\u001f\u007f-\u009f\s]+/g, " ")
		.trim();
	const chars = Array.from(s);
	if (chars.length > max) {
		return chars
			.slice(0, Math.max(0, max - 1))
			.join("")
			.trimEnd() + "…";
	}
	return s;
}

const SUMMARY_ARG_KEYS = ["command", "cmd", "path", "file_path", "file", "pattern", "query", "url"];

/** One-line summary of a tool call's most telling argument ("" when there is none). */
export function summarizeToolCall(name: unknown, args: unknown, max = 120): string {
	if (typeof args === "string") return cleanLine(args, max);
	if (!args || typeof args !== "object") return "";
	const a = args as Record<string, unknown>;
	const str = (v: unknown): string => (typeof v === "string" ? v : "");
	void name;
	if (str(a.command)) return cleanLine(a.command, max);
	if (str(a.cmd)) return cleanLine(a.cmd, max);
	if (Array.isArray(a.cmds)) {
		const parts = a.cmds.map((c) => str(c)).filter(Boolean);
		if (parts.length > 0) return cleanLine(parts.join(" ; "), max);
	}
	if (Array.isArray(a.jobs)) {
		const parts = a.jobs
			.map((j) => (j && typeof j === "object" ? str((j as Record<string, unknown>).cmd) : ""))
			.filter(Boolean);
		if (parts.length > 0) return cleanLine(parts.join(" ; "), max);
	}
	for (const k of SUMMARY_ARG_KEYS) {
		if (str(a[k])) return cleanLine(a[k], max);
	}
	return "";
}

export interface ActivityAction {
	tool: string;
	arg: string;
	ok: boolean;
	ms: number;
}

export interface WorkerActivity {
	phase: "starting" | "model" | "tool" | "approval" | "idle";
	tool: string;
	arg: string;
	toolStartedAt: number;
	phaseStartedAt: number;
	startedAt: number;
	lastEventAt: number;
	steps: number;
	modelMs: number;
	toolMs: number;
	recent: ActivityAction[];
	slowest: ActivityAction[];
}

export class ActivityTracker {
	a: WorkerActivity = {
		phase: "starting",
		tool: "",
		arg: "",
		toolStartedAt: 0,
		phaseStartedAt: 0,
		startedAt: 0,
		lastEventAt: 0,
		steps: 0,
		modelMs: 0,
		toolMs: 0,
		recent: [],
		slowest: [],
	};
	open = new Map<string, { tool: string; arg: string; startedAt: number }>();
	anon = 0;
	/** Policy questions of this worker currently waiting for the user's answer. */
	approvals = 0;
	/** False for workers that report no tool events (agy): their activity is not reported at all. */
	enabled = true;

	begin(now: number): void {
		this.a.phase = "starting";
		this.a.startedAt = now;
		this.a.phaseStartedAt = now;
		this.a.lastEventAt = now;
	}

	/** Model is working. Returns true when the phase actually changed. */
	model(now: number): boolean {
		this.a.lastEventAt = now;
		if (this.open.size > 0 || this.a.phase === "idle" || this.a.phase === "model" || this.a.phase === "approval") {
			return false;
		}
		this.a.phase = "model";
		this.a.phaseStartedAt = now;
		return true;
	}

	/**
	 * The worker's policy question is waiting for an answer (`waiting`) or got one. Time spent waiting
	 * belongs to neither the model nor the tools.
	 */
	approval(waiting: boolean, now: number): void {
		this.a.lastEventAt = now;
		if (this.a.phase === "idle") return;
		if (waiting) {
			this.approvals += 1;
			if (this.a.phase === "approval") return;
			if (this.a.phase === "tool") this.a.toolMs += Math.max(0, now - this.a.phaseStartedAt);
			else if (this.a.phase === "model") this.a.modelMs += Math.max(0, now - this.a.phaseStartedAt);
			this.a.phase = "approval";
			this.a.phaseStartedAt = now;
			return;
		}
		this.approvals = Math.max(0, this.approvals - 1);
		if (this.approvals > 0 || this.a.phase !== "approval") return;
		this.a.phase = this.open.size > 0 ? "tool" : "model";
		this.a.phaseStartedAt = now;
	}

	toolStart(id: unknown, name: unknown, args: unknown, now: number): void {
		this.a.lastEventAt = now;
		if (this.a.phase === "idle") return;
		if (this.open.size === 0 && this.a.phase !== "approval") {
			if (this.a.phase === "model") this.a.modelMs += Math.max(0, now - this.a.phaseStartedAt);
			this.a.phase = "tool";
			this.a.phaseStartedAt = now;
		}
		const key = typeof id === "string" && id ? id : `anon-${++this.anon}`;
		this.open.set(key, {
			tool: cleanLine(name, 40) || "tool",
			arg: summarizeToolCall(name, args),
			startedAt: now,
		});
		this.refresh();
	}

	toolEnd(id: unknown, name: unknown, isError: boolean, now: number): void {
		this.a.lastEventAt = now;
		let key: string | undefined = typeof id === "string" && this.open.has(id) ? id : undefined;
		if (key === undefined) {
			const wanted = cleanLine(name, 40);
			for (const [k, v] of this.open) {
				if (v.tool === wanted) {
					key = k;
					break;
				}
			}
		}
		if (key === undefined) return;
		const call = this.open.get(key);
		this.open.delete(key);
		if (!call) return;
		const action: ActivityAction = {
			tool: call.tool,
			arg: call.arg,
			ok: !isError,
			ms: Math.max(0, now - call.startedAt),
		};
		this.a.steps += 1;
		this.a.recent.push(action);
		if (this.a.recent.length > 5) this.a.recent.shift();
		this.a.slowest = [...this.a.slowest, action].sort((x, y) => y.ms - x.ms).slice(0, 3);
		if (this.open.size === 0 && this.a.phase === "tool") {
			this.a.toolMs += Math.max(0, now - this.a.phaseStartedAt);
			this.a.phase = "model";
			this.a.phaseStartedAt = now;
		}
		this.refresh();
	}

	finish(now: number): void {
		if (this.a.phase === "idle") return;
		this.a.lastEventAt = now;
		if (this.a.phase === "tool") this.a.toolMs += Math.max(0, now - this.a.phaseStartedAt);
		else if (this.a.phase === "model") this.a.modelMs += Math.max(0, now - this.a.phaseStartedAt);
		this.open.clear();
		this.approvals = 0;
		this.a.phase = "idle";
		this.a.phaseStartedAt = now;
		this.refresh();
	}

	/** Current call = the earliest-started call that is still open. */
	refresh(): void {
		let cur: { tool: string; arg: string; startedAt: number } | undefined;
		for (const v of this.open.values()) {
			if (!cur || v.startedAt < cur.startedAt) cur = v;
		}
		this.a.tool = cur ? cur.tool : "";
		this.a.arg = cur ? cur.arg : "";
		this.a.toolStartedAt = cur ? cur.startedAt : 0;
	}

	snapshot(): WorkerActivity {
		return {
			...this.a,
			recent: this.a.recent.map((x) => ({ ...x })),
			slowest: this.a.slowest.map((x) => ({ ...x })),
		};
	}

	/** Live one-liner for a running worker. */
	liveLine(): string {
		if (!this.enabled) return "";
		if (this.a.phase === "approval") return "waiting for approval";
		if (this.a.phase === "tool" && this.a.tool) return this.a.arg ? `${this.a.tool}: ${this.a.arg}` : this.a.tool;
		return "waiting for model";
	}
}

// ---- Live worker stream (display only: chunks of a worker's text / thinking / tool calls for the chat) ----

export interface StreamToolEvent {
	id: string;
	name: string;
	arg: string;
	ev: "start" | "end";
	ok?: boolean;
}

export interface WorkerStreamChunk {
	seq: number;
	text?: string;
	think?: string;
	tools?: StreamToolEvent[];
	truncated?: boolean;
	/** Set on a worker's last chunk: its stream is closed and nothing is pending after this one. */
	done?: boolean;
}

export const STREAM_TEXT_CHUNK = 4000;
export const STREAM_THINK_CHUNK = 2000;
export const STREAM_TOOLS_CHUNK = 12;
export const STREAM_TEXT_TOTAL = 64 * 1024;
export const STREAM_THINK_TOTAL = 16 * 1024;
const STREAM_TOOLS_PENDING_MAX = 1000;

const isHighSurrogate = (code: number): boolean => code >= 0xd800 && code <= 0xdbff;

/**
 * Per-worker buffer between the child's event stream and the throttled progress emit. Pending content is
 * only consumed by take() (i.e. when an emit really goes out); whatever exceeds a per-chunk cap stays pending.
 * Text and thinking are capped separately; `truncated` reports that either one hit its total cap.
 */
export class WorkerStream {
	seq = 0;
	private text = "";
	private think = "";
	private tools: StreamToolEvent[] = [];
	private textTotal = 0;
	private thinkTotal = 0;
	private textFull = false;
	private thinkFull = false;
	private truncated = false;
	private truncatedPending = false;
	private closed = false;

	private static accept(s: string, room: number): string {
		if (s.length <= room) return s;
		let n = Math.max(0, room);
		if (n > 0 && isHighSurrogate(s.charCodeAt(n - 1))) n--;
		return s.slice(0, n);
	}

	private hitCap(): void {
		if (!this.truncated) {
			this.truncated = true;
			this.truncatedPending = true;
		}
	}

	addText(s: unknown): void {
		if (this.closed || typeof s !== "string" || !s) return;
		if (this.textFull) return this.hitCap();
		const part = WorkerStream.accept(s, STREAM_TEXT_TOTAL - this.textTotal);
		this.text += part;
		this.textTotal += part.length;
		if (part.length < s.length) {
			this.textFull = true;
			this.hitCap();
		}
	}

	addThink(s: unknown): void {
		if (this.closed || typeof s !== "string" || !s) return;
		if (this.thinkFull) return this.hitCap();
		const part = WorkerStream.accept(s, STREAM_THINK_TOTAL - this.thinkTotal);
		this.think += part;
		this.thinkTotal += part.length;
		if (part.length < s.length) {
			this.thinkFull = true;
			this.hitCap();
		}
	}

	toolStart(id: unknown, name: unknown, args: unknown): void {
		this.pushTool({
			id: cleanLine(id, 80),
			name: cleanLine(name, 40),
			arg: summarizeToolCall(name, args, 160),
			ev: "start",
		});
	}

	toolEnd(id: unknown, name: unknown, isError: boolean): void {
		this.pushTool({ id: cleanLine(id, 80), name: cleanLine(name, 40), arg: "", ev: "end", ok: !isError });
	}

	private pushTool(e: StreamToolEvent): void {
		if (this.closed || this.tools.length >= STREAM_TOOLS_PENDING_MAX) return;
		this.tools.push(e);
	}

	/** No more input will arrive: a dangling high surrogate can never be completed, drop it. */
	finish(): void {
		this.closed = true;
		if (this.text && isHighSurrogate(this.text.charCodeAt(this.text.length - 1))) this.text = this.text.slice(0, -1);
		if (this.think && isHighSurrogate(this.think.charCodeAt(this.think.length - 1))) {
			this.think = this.think.slice(0, -1);
		}
	}

	private static cut(buf: string, max: number): number {
		let n = Math.min(buf.length, max);
		// never split a pair; a trailing high half of a still-open stream waits for its partner
		if (n > 0 && isHighSurrogate(buf.charCodeAt(n - 1))) n--;
		return n;
	}

	/** True when take() would produce a chunk. */
	hasPending(): boolean {
		return (
			WorkerStream.cut(this.text, 1 << 30) > 0 ||
			WorkerStream.cut(this.think, 1 << 30) > 0 ||
			this.tools.length > 0 ||
			this.truncatedPending
		);
	}

	/** Consume up to one chunk of pending content (undefined when there is none). Call only when an emit goes out. */
	take(): WorkerStreamChunk | undefined {
		if (!this.hasPending()) return undefined;
		const chunk: WorkerStreamChunk = { seq: ++this.seq };
		const tn = WorkerStream.cut(this.text, STREAM_TEXT_CHUNK);
		if (tn > 0) {
			chunk.text = this.text.slice(0, tn);
			this.text = this.text.slice(tn);
		}
		const kn = WorkerStream.cut(this.think, STREAM_THINK_CHUNK);
		if (kn > 0) {
			chunk.think = this.think.slice(0, kn);
			this.think = this.think.slice(kn);
		}
		if (this.tools.length > 0) chunk.tools = this.tools.splice(0, STREAM_TOOLS_CHUNK);
		if (this.truncated) chunk.truncated = true;
		this.truncatedPending = false;
		// Last chunk of a closed stream: tells the consumer nothing more will follow for this worker.
		if (this.closed && !this.hasPending()) chunk.done = true;
		return chunk;
	}
}

function summarizeResults(results: WorkerResult[]): { lines: string[]; usage: WorkerUsage } {
	const usage: WorkerUsage = { input: 0, output: 0, cacheRead: 0 };
	const lines: string[] = [];
	for (const r of results) {
		usage.input += r.usage.input;
		usage.output += r.usage.output;
		usage.cacheRead += r.usage.cacheRead;
		const badge =
			r.status === "done"
				? "done"
				: r.status === "running"
					? "running..."
					: r.status === "failed"
						? "failed"
						: r.status === "aborted"
							? "aborted"
							: "queued";
		const tok = r.usage.input + r.usage.output;
		const tokStr = tok > 0 ? ` · ${tok} tok` : "";
		const stepStr = r.tracker.a.steps > 0 ? ` · step ${r.tracker.a.steps}` : "";
		const filesStr = (r.changedFiles.length > 0 ? ` · ${r.changedFiles.length} file(s)` : "") + stepStr;
		const shortTask = r.task.replace(/\s+/g, " ").slice(0, 72);
		lines.push(`#${r.index + 1} ${r.role} (${r.model}) [${badge}${tokStr}${filesStr}] — ${shortTask}`);
	}
	return { lines, usage };
}

/** Worker is over: emit everything still pending for it, back to back (seq increasing), not waiting for the throttle. */
function drainWorkerStream(result: WorkerResult, onProgress: (flush?: boolean) => void): void {
	result.stream.finish();
	onProgress(true);
	for (let i = 0; i < 1000 && result.stream.hasPending(); i++) onProgress(true);
}

async function runSingleWorker(
	cfg: MuBridgeConfig,
	stage: WorkerStageConfig,
	taskPrompt: string,
	index: number,
	inGitRepo: boolean,
	signal: AbortSignal | undefined,
	onProgress: (flush?: boolean) => void,
	result: WorkerResult,
	policyRelay: PolicyRelay | null,
): Promise<void> {
	const started = Date.now();
	result.status = "running";
	result.tracker.begin(started);
	onProgress(true);

	// Refuse to start a worker that could run ungated. Checked before any worktree is created.
	const useAgy = stage.provider === "agy" && Boolean(cfg.agyBin);
	const useGrok = stage.provider === "grok" && Boolean(cfg.grokBin) && Boolean(stage.grokArgs);
	if (useAgy || useGrok) result.tracker.enabled = false;
	let refusal = "";
	if (useAgy) {
		// agy cannot load this extension. It has no non-interactive mode that asks Mu or denies, so it is only
		// started in the configurations where Mu's settings already allow what its mode allows.
		if (stage.sandbox !== "read-only" && !cfg.bypassPermissions && cfg.requireShellApproval) {
			refusal =
				"Refusing to start an agy worker: shell approvals are on and agy workers cannot ask for them. " +
				"Use a Pi worker (non-Google model) for this role, or turn shell approvals off in Mu settings.";
		}
	} else if (useGrok) {
		// Grok refuses by itself what its arguments (from Mu's settings) don't allow.
	} else if (!cfg.extensionPath || !fs.existsSync(cfg.extensionPath)) {
		refusal = "Refusing to start a Pi worker: the Mu permission extension was not found, so it would run ungated.";
	} else if (!policyRelay) {
		refusal = "Refusing to start a Pi worker: the Mu policy relay is not available, so it would run ungated.";
	}
	if (refusal) {
		result.status = "failed";
		result.error = refusal;
		result.durationMs = Date.now() - started;
		result.tracker.finish(Date.now());
		onProgress(true);
		return;
	}

	let workDir = cfg.workingDir || process.cwd();
	let createdWorktree: string | null = null;
	if (stage.sandbox === "worktree" && inGitRepo) {
		createdWorktree = await createWorkerWorktree(workDir, stage.role, index + 1);
		if (createdWorktree) {
			workDir = createdWorktree;
			result.worktreePath = createdWorktree;
		}
	}

	// This worker's own relay credentials (Pi workers only), bound to the directory the child is
	// spawned in so its relative paths are judged where they really resolve. Revoked as soon as the
	// child is gone, and also when anything below throws (a synchronous `spawn` error included).
	const workerLabel = `Worker ${index + 1} · ${stage.role}`;
	const relayCfg: MuRelayConfig | null =
		!useAgy && !useGrok && policyRelay
			? policyRelay.issue(workerLabel, stage.sandbox, workDir, (waiting) => {
					result.tracker.approval(waiting, Date.now());
					onProgress(true);
				})
			: null;

	try {
		let inv: { command: string; args: string[]; shell?: boolean; stdin?: string };

		if (useAgy && cfg.agyBin) {
			const agyArgs: string[] = [
				"--output-format",
				"stream-json",
				"--model",
				stage.model,
				"--effort",
				stage.thinking,
			];
			if (stage.sandbox === "read-only") {
				agyArgs.push("--sandbox");
			} else if (cfg.bypassPermissions) {
				// Under skip-permissions agy runs its tools without ever asking, and it does not load this
				// extension: Mu's built-in protection (its own config directory and executable) cannot
				// be enforced for these workers. Only the read-only sandbox and the refusals above hold.
				agyArgs.push("--mode", "auto", "--dangerously-skip-permissions");
			} else {
				// Only reached with shell approvals off (see the refusal above).
				agyArgs.push("--mode", "accept-edits");
			}
			const briefNote = stage.brief && stage.brief.trim() ? ` · brief=${stage.brief.trim()}` : "";
			const readOnlyPrefix =
				stage.sandbox === "read-only"
					? "[READ-ONLY MODE: Inspect/search only; do not edit files.]\n"
					: "";
			const agyPrompt = `${readOnlyPrefix}[Mu worker #${index + 1} · role=${stage.role} · sandbox=${stage.sandbox}${briefNote}] Do only this task; if it is unclear or needs a decision it does not make for you, stop and report the question back instead of guessing.\n${taskPrompt}`;
			agyArgs.push("--print", agyPrompt);
			inv = { command: cfg.agyBin, args: agyArgs, shell: false };
		} else if (useGrok && cfg.grokBin && stage.grokArgs) {
			const briefNote = stage.brief && stage.brief.trim() ? ` · brief=${stage.brief.trim()}` : "";
			const readOnlyPrefix =
				stage.sandbox === "read-only" ? "[READ-ONLY MODE: Inspect/search only; do not edit files.]\n" : "";
			const grokPrompt = `${readOnlyPrefix}[Mu worker #${index + 1} · role=${stage.role} · sandbox=${stage.sandbox}${briefNote}] Do only this task; if it is unclear or needs a decision it does not make for you, stop and report the question back instead of guessing.\n${taskPrompt}`;
			inv = { command: cfg.grokBin, args: [...stage.grokArgs, "-p", "-"], shell: false, stdin: grokPrompt };
		} else {
			const piArgs: string[] = [
				"--mode",
				"json",
				"--no-session",
				"--provider",
				stage.provider,
				"--model",
				stage.model,
				"--thinking",
				stage.thinking,
			];
			if (cfg.noContextFiles) {
				piArgs.push("--no-context-files");
			}
			if (stage.sandbox === "read-only") {
				piArgs.push("--tools", "read,grep,find,ls");
			}
			// The same extension (worker role) gates bash / write / edit / read through the Lead's policy.
			piArgs.push("-e", cfg.extensionPath as string);

			const sysParts = [
				`You are Mu worker #${index + 1} acting as '${stage.role}' (${stage.sandbox} sandbox).${stage.brief && stage.brief.trim() ? ` Role brief: ${stage.brief.trim()}.` : ""} HARD RULE (STRICT TASK SCOPE): Do ONLY what you are explicitly tasked to do within your assigned role; do not expand scope, edit unrelated files, or perform another role's work unless something genuinely goes wrong that blocks your task and there is nothing else you can do (if so, state the blocker explicitly). If the task is unclear or needs a decision it does not make for you, do not guess: stop and report the question back. Complete the assigned subtask concisely and report exact file paths and findings.`,
			];
			if (stage.ultracode) {
				sysParts.push("ULTRACODE: verify edge cases, check affected files, and confirm tests.");
			}
			piArgs.push("--append-system-prompt", sysParts.join(" "));

			for (const f of cfg.extraPiFlags) {
				if (f.trim()) piArgs.push(f.trim());
			}
			piArgs.push("-p", taskPrompt);

			inv = getPiInvocation(piArgs);
		}
		const childEnv = { ...process.env };
		if (useGrok && !cfg.grokApiKey) {
			// Billed per use: only with the user's say-so in Mu's settings.
			delete childEnv.XAI_API_KEY;
			delete childEnv.GROK_CODE_XAI_API_KEY;
		}
		// Children get the worker role: no delegation / workspace / browser tools, only the policy hook, plus the
		// relay credentials (environment only, never argv).
		childEnv.MU_BRIDGE_CONFIG = JSON.stringify({
			...cfg,
			role: "worker",
			workerLabel,
			sandbox: stage.sandbox,
			readOnly: stage.sandbox === "read-only",
			workingDir: workDir,
			workers: [],
			computerUseEnabled: false,
			browserEnabled: false,
			codexFastMode: cfg.codexFastMode === true && !useAgy && stage.provider === "openai-codex",
			relay: relayCfg ?? undefined,
		});

		let stderrBuf = "";
		let textOut = "";
		let stopError = "";

		await new Promise<void>((resolve) => {
			const child = spawn(inv.command, inv.args, {
				cwd: workDir,
				env: childEnv,
				stdio: [inv.stdin === undefined ? "ignore" : "pipe", "pipe", "pipe"],
				windowsHide: true,
				shell: inv.shell ?? false,
			});
			child.stdin?.on("error", () => {});
			child.stdin?.end(inv.stdin);

			const onAbort = () => {
				result.status = "aborted";
				killPidTreeWindows(child.pid);
				try {
					child.kill();
				} catch {
					// ignore
				}
			};
			if (signal) {
				if (signal.aborted) {
					onAbort();
				} else {
					signal.addEventListener("abort", onAbort, { once: true });
				}
			}

			const processStdoutLine = (rawLine: string) => {
				if (!rawLine) return;
				try {
					const ev = JSON.parse(rawLine);
					// Live activity (display only). Pi event shapes: tool_execution_start/end carry
					// toolCallId + toolName (+ args on start, isError on end).
					const evNow = Date.now();
					// agy sends no tool events, so its model-vs-command split would be wrong: no activity for it.
						const evType = useAgy || useGrok ? "" : ev.type;
					if (evType === "tool_execution_start") {
						result.tracker.toolStart(ev.toolCallId, ev.toolName, ev.args, evNow);
						result.stream.toolStart(ev.toolCallId, ev.toolName, ev.args);
						onProgress();
					} else if (evType === "tool_execution_end") {
						result.tracker.toolEnd(ev.toolCallId, ev.toolName, ev.isError === true, evNow);
						result.stream.toolEnd(ev.toolCallId, ev.toolName, ev.isError === true);
						onProgress();
					} else if (
						evType === "agent_start" ||
						evType === "turn_start" ||
						evType === "message_start" ||
						evType === "message_update"
					) {
						if (result.tracker.model(evNow)) onProgress();
					}
					if (useAgy) {
						if (ev.event === "step_update" && ev.step_update?.step_type === "agent_response") {
							if (ev.step_update.text_delta) {
								textOut += String(ev.step_update.text_delta);
								result.stream.addText(String(ev.step_update.text_delta));
								onProgress();
							}
							if (ev.step_update.state === "DONE" && ev.step_update.usage) {
								result.usage.input += Number(ev.step_update.usage.input_tokens ?? 0);
								result.usage.output += Number(ev.step_update.usage.output_tokens ?? 0);
								result.usage.cacheRead += Number(ev.step_update.usage.cache_read_tokens ?? 0);
								onProgress();
							}
						} else if (ev.event === "result" && ev.result?.status && ev.result.status !== "SUCCESS") {
							stopError = String(ev.result.error ?? ev.result.response ?? "agy worker failed");
						}
					} else if (useGrok) {
						if (ev.type === "text") {
							textOut += String(ev.data ?? "");
							result.stream.addText(String(ev.data ?? ""));
							onProgress();
						} else if (ev.type === "end") {
							result.usage.input += Number(ev.usage?.input_tokens ?? 0);
							result.usage.output += Number(ev.usage?.output_tokens ?? 0);
							result.usage.cacheRead += Number(ev.usage?.cache_read_input_tokens ?? 0);
							if (ev.error) stopError = String(ev.error);
							onProgress();
						} else if (ev.type === "error") {
							stopError = String(ev.message ?? "Grok failed");
						}
					} else if (ev.type === "message_update" && ev.assistantMessageEvent?.type === "text_delta") {
						textOut += String(ev.assistantMessageEvent.delta ?? "");
						result.stream.addText(ev.assistantMessageEvent.delta);
						onProgress();
					} else if (ev.type === "message_update" && ev.assistantMessageEvent?.type === "thinking_delta") {
						result.stream.addThink(ev.assistantMessageEvent.delta);
						onProgress();
					} else if (ev.type === "message_end" && ev.message) {
						if (ev.message.stopReason === "error" && ev.message.errorMessage) {
							stopError = String(ev.message.errorMessage);
						}
						if (ev.message.usage) {
							result.usage.input += Number(ev.message.usage.input ?? 0);
							result.usage.output += Number(ev.message.usage.output ?? 0);
							result.usage.cacheRead += Number(ev.message.usage.cacheRead ?? 0);
							onProgress();
						}
					} else if (ev.type === "error" && ev.message) {
						stopError = String(ev.message);
					}
				} catch {
					// ignore non-json stdout
				}
			};

			let stdoutCarry = "";
			child.stdout?.on("data", (chunk: Buffer) => {
				stdoutCarry += chunk.toString("utf8");
				let start = 0;
				let nlIdx = stdoutCarry.indexOf("\n", start);
				while (nlIdx !== -1) {
					const end = nlIdx > start && stdoutCarry.charCodeAt(nlIdx - 1) === 13 ? nlIdx - 1 : nlIdx;
					const rawLine = stdoutCarry.slice(start, end).trim();
					start = nlIdx + 1;
					nlIdx = stdoutCarry.indexOf("\n", start);
					processStdoutLine(rawLine);
				}
				if (start > 0) {
					stdoutCarry = stdoutCarry.slice(start);
				}
			});

			child.stderr?.on("data", (chunk: Buffer) => {
				if (stderrBuf.length < 4096) {
					stderrBuf += chunk.toString("utf8");
				}
			});

			child.on("error", (err) => {
				if (signal) signal.removeEventListener("abort", onAbort);
				result.status = "failed";
				result.error = err.message;
				result.tracker.finish(Date.now());
				resolve();
			});

			child.on("close", (code) => {
				if (signal) signal.removeEventListener("abort", onAbort);
				const trailing = stdoutCarry.trim();
				stdoutCarry = "";
				if (trailing) {
					processStdoutLine(trailing);
				}
				result.durationMs = Date.now() - started;
				result.output = textOut.trim();
				if (result.status !== "aborted") {
					if (stopError) {
						result.status = "failed";
						result.error = stopError;
					} else if (code !== 0) {
						result.status = "failed";
						result.error = stderrBuf.trim() || `Worker exited with code ${code}`;
					} else {
						result.status = "done";
					}
				}
				result.tracker.finish(Date.now());
				drainWorkerStream(result, onProgress);
				resolve();
			});
		});
	} catch (err: any) {
		// e.g. `spawn` threw synchronously: the worker never started.
		result.status = "failed";
		result.error = String(err?.message ?? err);
		result.tracker.finish(Date.now());
	} finally {
		policyRelay?.revoke(relayCfg?.token);
	}

	if (createdWorktree) {
		const { files, diff, unknown, hasCommits } = await inspectWorktreeChanges(createdWorktree);
		result.changedFiles = files;
		if (unknown && files.length === 0) {
			result.changedFiles = ["(could not inspect worktree)"];
		}
		if (hasCommits && !result.changedFiles.includes("(commits not on any branch)")) {
			result.changedFiles = [...result.changedFiles, "(commits not on any branch)"];
		}
		if (diff) {
			result.diffPreview = diff;
		}
		// Only auto-prune worktrees that are positively known to be clean: never when git could not
		// inspect them, or when they hold commits that exist nowhere else.
		if (!unknown && files.length === 0 && !hasCommits && cfg.autoPruneWorktrees) {
			await pruneWorkerWorktree(cfg.workingDir || process.cwd(), createdWorktree);
			result.worktreePath = undefined;
		}
	}

	drainWorkerStream(result, onProgress);
}

async function mapWithConcurrency<T>(
	items: T[],
	concurrency: number,
	fn: (item: T, index: number) => Promise<void>,
): Promise<void> {
	if (items.length === 0) return;
	const limit = Math.max(1, Math.min(concurrency, items.length));
	let next = 0;
	await Promise.all(
		Array.from({ length: limit }, async () => {
			while (true) {
				const cur = next++;
				if (cur >= items.length) return;
				await fn(items[cur], cur);
			}
		}),
	);
}

const MISSING_CONFIG_REASON = "Blocked: Mu bridge configuration is missing, so tool calls cannot be checked against Mu's policy";

/**
 * Provider-native Fast mode for Pi's OpenAI Codex route (`openai-codex` / `openai-codex-responses`).
 * Requests `service_tier: "priority"` on the Responses API payload (used by both WebSocket and SSE
 * transports in Pi 1.9+). Strictly scoped: returns `undefined` (no change) when disabled, on any
 * other provider/API (Anthropic, Google, OpenAI API, etc.), when the payload model does not match
 * the active model, or when `service_tier` is already specified.
 */
export function applyCodexFastModePayload(
	payload: unknown,
	model: { provider?: unknown; api?: unknown; id?: unknown } | undefined | null,
	enabled: boolean,
): Record<string, unknown> | undefined {
	if (!enabled) return undefined;
	if (!model || model.provider !== "openai-codex" || model.api !== "openai-codex-responses") {
		return undefined;
	}
	if (!payload || typeof payload !== "object" || Array.isArray(payload)) {
		return undefined;
	}
	const record = payload as Record<string, unknown>;
	if (typeof model.id !== "string" || typeof record.model !== "string" || record.model !== model.id) {
		return undefined;
	}
	if (record.service_tier !== undefined) {
		return undefined;
	}
	return { ...record, service_tier: "priority" };
}

export default function (pi: ExtensionAPI) {
	const cfg = loadBridgeConfig();
	if (!cfg) {
		// Never run ungated just because the configuration is unreadable: refuse everything that executes
		// or writes (reads stay possible so the session is still usable for inspection).
		pi.on("tool_call", async (event) => {
			const payload = buildPolicyPayload(event.toolName, event.input);
			if (payload && (payload.tool !== "read" || payload.browser === true)) {
				return { block: true, reason: MISSING_CONFIG_REASON };
			}
			return undefined;
		});
		return;
	}

	const isWorkerRole = cfg.role === "worker";
	let relay: PolicyRelay | null = null;

	// Handshake: tells Mu this extension loaded, so a Pi that silently ignored `-e` (and would run
	// every tool ungated) is detected and the stage stopped. Mu also accepts any `mu:policy` question
	// as proof of life. The Lead only: workers have no UI to publish a status on.
	pi.on("session_start", async (_event: unknown, ctx: any) => {
		try {
			if (ctx?.hasUI) ctx.ui.setStatus("mu-guard", "mu-guard:ready");
		} catch {
			// a missing marker only makes Mu fall back to the "first policy question" signal
		}
	});

	// 1. Permission gate. bash / fastsh / write / edit / read are forwarded to Mu (`mu:policy`); Mu's Rust
	//    policy is the only classifier. Nothing is decided here, in any mode (bypass included: Mu answers).
	pi.on("tool_call", async (event, ctx) => {
		const payload = buildPolicyPayload(event.toolName, event.input, cfg.workingDir || process.cwd());
		if (!payload) return undefined;
		const verdict = await askPolicy(cfg, payload, ctx, (ctx as any)?.signal as AbortSignal | undefined);
		if (verdict.ok) return undefined;
		return { block: true, reason: verdict.reason ?? POLICY_BLOCK_REASON };
	});

	// Optional provider-native Fast mode for OpenAI Codex (OFF by default).
	// Registered only when explicitly enabled in Mu's Providers settings; applies to both Lead and
	// Codex worker runs, and dynamically checks `ctx.model` so non-Codex routes never bleed tiers.
	if (cfg.codexFastMode === true) {
		pi.on("before_provider_request", (event, ctx) => {
			return applyCodexFastModePayload(event?.payload, ctx?.model, true);
		});
	}

	// Children started by `spawn_workers` only gate their tools; they get no delegation, workspace,
	// checklist, browser, desktop or fastsh tools.
	if (isWorkerRole) return;

	// 2. Real parallel worker delegation tool mapped from Mu's visual chain
	if (cfg.workers && cfg.workers.length > 0) {
		const workerSummary = cfg.workers
			.map(
				(w) =>
					`${w.role} (${w.displayName}, workers=${w.minWorkers}..${w.maxWorkers}, sandbox=${w.sandbox}, trigger=${w.trigger})${w.brief && w.brief.trim() ? ` — ${w.brief.trim()}` : ""}`,
			)
			.join("; ");

		pi.on("before_agent_start", async (event) => {
			return {
				systemPrompt: `${event.systemPrompt}\n\n<mu_workers>\nConfigured parallel workers: ${workerSummary}.\nRole boundary: Stay in your lead role. Send each substantive job to the role WHO DOES WHAT names via \`spawn_workers\` (1..${cfg.globalMaxWorkers} parallel subtasks) and do the jobs it marks YOURS yourself, stepping in on a delegated job only if its worker failed/errored/returned empty and no other role can cover it (state what failed first). Simple questions or quick single-file checks may be answered directly without spawning workers.${cfg.leadDuties ? `\n${cfg.leadDuties}` : ""}\n</mu_workers>`,
			};
		});

		const roleNames = cfg.workers.map((w) => w.role).join(", ");
		pi.registerTool({
			name: "spawn_workers",
			label: "Spawn Mu Workers",
			description: `Dispatch 1 to ${cfg.globalMaxWorkers} parallel subtasks to Mu's configured worker pool (${roleNames}). Each worktree-sandboxed worker runs in its own isolated git worktree.`,
			parameters: Type.Object({
				tasks: Type.Array(
					Type.Object({
						role: Type.Optional(
							Type.String({
								description: `Worker role name, exactly one of: ${roleNames}. Defaults to '${cfg.defaultRole || cfg.workers[0].role}'.`,
							}),
						),
						task: Type.String({
							description: "Complete, self-contained instruction for this worker.",
						}),
					}),
					{
						minItems: 1,
						maxItems: 8,
						description: "Parallel worker tasks to execute concurrently.",
					},
				),
			}),
			async execute(_toolCallId, params, signal, onUpdate, ctx) {
				const rawTasks = Array.isArray(params.tasks) ? params.tasks : [];
				if (rawTasks.length === 0) {
					return {
						content: [{ type: "text", text: "No worker tasks provided." }],
						details: { workers: [], usage: { input: 0, output: 0, cacheRead: 0 } },
					};
				}

				// A named role must exist ("Worker #2" counts as "Worker"); no name means the code-editing
				// worker. An unknown name is never rerouted to whichever role comes first.
				const lookupStage = (roleName?: string): WorkerStageConfig | undefined => {
					const name = (roleName || "").trim().replace(/ #\d+$/, "").toLowerCase();
					if (!name) {
						const fallback = (cfg.defaultRole || "").toLowerCase();
						return cfg.workers.find((w) => w.role.toLowerCase() === fallback) || cfg.workers[0];
					}
					return cfg.workers.find((w) => w.role.toLowerCase() === name);
				};
				const unknownRoles = rawTasks
					.filter((t: any) => !lookupStage(t?.role))
					.map((t: any) => `"${String(t.role)}"`);
				if (unknownRoles.length > 0) {
					return {
						content: [
							{
								type: "text",
								text: `Not started: no role named ${unknownRoles.join(", ")} in this session. Nothing was run. The roles you can delegate to are: ${roleNames}. Use one of those names exactly, and do the jobs WHO DOES WHAT marks YOURS yourself instead of delegating them.`,
							},
						],
						details: { workers: [], usage: { input: 0, output: 0, cacheRead: 0 } },
					};
				}
				const findStage = (roleName?: string): WorkerStageConfig => lookupStage(roleName) || cfg.workers[0];

				if (cfg.asyncWorkersSessionId) {
					const tasks = rawTasks.map((t: any) => ({
						role: typeof t?.role === "string" && t.role.trim() ? t.role.trim() : undefined,
						task: String(t?.task ?? ""),
					}));
					const bridgeRes = await dispatchWorkersViaBridge(cfg, cfg.asyncWorkersSessionId, tasks);
					if (bridgeRes) {
						if (!bridgeRes.ok) {
							return {
								content: [{ type: "text", text: bridgeRes.error || "Failed to dispatch background workers." }],
								details: { workers: [], usage: { input: 0, output: 0, cacheRead: 0 } },
							};
						}
						const workers = Array.isArray(bridgeRes.workers) ? bridgeRes.workers : [];
						const summaryLines = workers.map(
							(w: any, i: number) =>
								`#${i + 1} ${w?.role || "Worker"} (${w?.model_name || "default"}) [running] — ${String(w?.task || "").replace(/\s+/g, " ").slice(0, 80)}`,
						);
						const summary = workers
							.map((w: any, i: number) => `${i + 1}. ${w?.role || "Worker"} (${w?.model_name || "default"})`)
							.join(", ");
						const waveLabel = bridgeRes.wave_id !== undefined ? `wave #${bridgeRes.wave_id}` : "background wave";
						return {
							content: [
								{
									type: "text",
									text: `Started ${workers.length} background worker(s) (${waveLabel}): ${summary}. They are running detached in Mu's worker pool; their full results and git worktree diffs will be delivered back to you automatically when they finish. Give the user a brief update on what you delegated and end your turn now so the user can keep chatting with you while workers run.`,
								},
							],
							details: {
								background: true,
								waveId: bridgeRes.wave_id,
								summaryLines,
								workers,
							},
						};
					}
				}

				const cappedTasks = rawTasks.slice(0, Math.max(1, Math.min(8, cfg.globalMaxWorkers || 4)));
				const maxStageCap = cappedTasks.reduce((acc, t) => {
					const st = findStage(t.role);
					return Math.max(acc, st.maxWorkers || 1);
				}, 1);
				const concurrency = Math.max(1, Math.min(cappedTasks.length, maxStageCap, cfg.globalMaxWorkers || 4));
				const needsWorktree = cappedTasks.some((t) => findStage(t.role).sandbox === "worktree");
				const inGit = needsWorktree ? await isGitRepo(cfg.workingDir || process.cwd()) : false;

				const results: WorkerResult[] = cappedTasks.map((t, idx) => {
					const st = findStage(t.role);
					return {
						index: idx,
						role: st.role,
						provider: st.provider,
						effort: st.thinking,
						model: st.displayName,
						sandbox: st.sandbox,
						task: t.task,
						status: "pending",
						output: "",
						changedFiles: [],
						usage: { input: 0, output: 0, cacheRead: 0 },
						durationMs: 0,
						tracker: new ActivityTracker(),
						stream: new WorkerStream(),
					};
				});

				// Progress is throttled: at most one emit per 500 ms (trailing edge, one unref'd timer),
				// flushed immediately on status changes, and skipped when nothing but lastEventAt changed.
				const EMIT_INTERVAL_MS = 500;
				let lastEmitAt = 0;
				let lastSig = "";
				let lastStatusText = "";
				let emitTimer: ReturnType<typeof setTimeout> | null = null;
				let emitClosed = false;

				const doEmit = () => {
					if (emitClosed) return;
					const { lines, usage } = summarizeResults(results);
					const workers = results.map((r) => ({
						role: r.role,
						provider: r.provider,
						effort: r.effort,
						model: r.model,
						sandbox: r.sandbox,
						task: r.task,
						status: r.status,
						preview:
							r.status === "running"
								? r.tracker.liveLine()
								: r.output
									? r.output.split(/\r?\n/).find((l) => l.trim())?.slice(0, 90) || ""
									: "",
						changedFiles: r.changedFiles,
						worktreePath: r.worktreePath,
						durationMs: r.durationMs,
						usage: r.usage,
						activity: r.tracker.enabled ? r.tracker.snapshot() : undefined,
						error: r.status === "failed" && r.error ? cleanLine(r.error, 300) : undefined,
					}));
					const sig = JSON.stringify([lines, workers], (k, v) => (k === "lastEventAt" ? undefined : v));
					// An emit that carries a stream chunk is never skipped: the chunk is consumed only here.
					const hasChunk = results.some((r) => r.stream.hasPending());
					if (!hasChunk && sig === lastSig) return;
					lastSig = sig;
					lastEmitAt = Date.now();
					const streamed = workers.map((w, i) => ({ ...w, stream: results[i].stream.take() }));
					if (ctx.hasUI) {
						const done = results.filter((r) => r.status === "done" || r.status === "failed").length;
						const statusText = `Workers ${done}/${results.length}`;
						if (statusText !== lastStatusText) {
							lastStatusText = statusText;
							ctx.ui.setStatus("mu-workers", statusText);
						}
					}
					onUpdate?.({
						content: [{ type: "text", text: lines.join("\n") }],
						details: { summaryLines: lines, workers: streamed, usage },
					});
					// Content over the per-chunk caps stays pending: make sure another (throttled) emit follows.
					if (results.some((r) => r.stream.hasPending())) emitProgress();
				};

				const emitProgress = (flush?: boolean) => {
					if (emitClosed) return;
					if (flush === true) {
						if (emitTimer) {
							clearTimeout(emitTimer);
							emitTimer = null;
						}
						doEmit();
						return;
					}
					if (emitTimer) return;
					const wait = Math.max(0, EMIT_INTERVAL_MS - (Date.now() - lastEmitAt));
					emitTimer = setTimeout(() => {
						emitTimer = null;
						doEmit();
					}, wait);
					(emitTimer as { unref?: () => void }).unref?.();
				};

				emitProgress(true);

				// Workers ask the Lead for every gated tool call through a loopback relay (started lazily, once).
				let activeRelay: PolicyRelay | null = null;
				let detachRelay: () => void = () => {};
				try {
					if (!relay) relay = new PolicyRelay();
					await relay.start();
					detachRelay = relay.attach(ctx, signal);
					activeRelay = relay;
				} catch {
					activeRelay = null;
				}
				try {
					await mapWithConcurrency(cappedTasks, concurrency, async (t, idx) => {
						const stage = findStage(t.role);
						await runSingleWorker(cfg, stage, t.task, idx, inGit, signal, emitProgress, results[idx], activeRelay);
					});
				} finally {
					emitClosed = true;
					if (emitTimer) {
						clearTimeout(emitTimer);
						emitTimer = null;
					}
					detachRelay();
					// Nothing can be asked once the workers are done: answer anything still pending with "no".
					relay?.denyAll();
				}

				if (ctx.hasUI) {
					ctx.ui.setStatus("mu-workers", undefined);
				}

				const { lines, usage } = summarizeResults(results);
				const sections = results.map((r) => {
					const header = `### Worker #${r.index + 1} · ${r.role} (${r.model}, ${r.sandbox}, ${r.status}, ${(r.durationMs / 1000).toFixed(1)}s)`;
					const body =
						r.status === "failed"
							? `Error: ${r.error ?? "unknown error"}\n${r.output}`.trim()
							: r.output || "(no output)";
					const wtNote = r.worktreePath
						? `\nWorktree with edits: ${r.worktreePath}\nChanged files:\n${r.changedFiles.map((f) => `- ${f}`).join("\n")}${r.diffPreview ? `\n\`\`\`diff\n${r.diffPreview}\n\`\`\`` : ""}`
						: "";
					return `${header}\n${body}${wtNote}`;
				});

				return {
					content: [{ type: "text", text: sections.join("\n\n") }],
					details: {
						summaryLines: lines,
						workers: results.map((r) => ({
							role: r.role,
							provider: r.provider,
							effort: r.effort,
							model: r.model,
							sandbox: r.sandbox,
							task: r.task,
							status: r.status,
							changedFiles: r.changedFiles,
							worktreePath: r.worktreePath,
							durationMs: r.durationMs,
							usage: r.usage,
							activity: r.tracker.enabled ? r.tracker.snapshot() : undefined,
						})),
						usage,
					},
				};
			},
		});
	}

	// 3. Dynamic workspace folder switcher (lets the agent switch folders cleanly when needed)
	pi.registerTool({
		name: "switch_workspace",
		label: "Switch Workspace Folder",
		description:
			"Switch the active Mu session to a different local workspace directory (updates working directory, git branch, diff lens, and terminal). Use when the user asks to work in another folder or when starting from a folderless session.",
		parameters: Type.Object({
			path: Type.String({ description: "Absolute path to the target workspace folder." }),
			reason: Type.Optional(Type.String({ description: "Short reason for switching folders." })),
		}),
		async execute(_toolCallId, params, _signal, _onUpdate, ctx) {
			const resolved = path.resolve(String(params.path || "").trim());
			if (!resolved || !fs.existsSync(resolved) || !fs.statSync(resolved).isDirectory()) {
				return {
					content: [{ type: "text", text: `Directory does not exist: ${resolved}` }],
					isError: true,
				};
			}
			if (!cfg.bypassPermissions && cfg.requireShellApproval && !ctx.hasUI) {
				return {
					content: [{ type: "text", text: "Blocked: this action needs user approval and no UI is available." }],
					isError: true,
				};
			}
			if (!cfg.bypassPermissions && cfg.requireShellApproval && ctx.hasUI) {
				const reason = params.reason ? ` (${params.reason})` : "";
				const ok = await ctx.ui.confirm("Switch workspace folder", `${resolved}${reason}`);
				if (!ok) {
					return {
						content: [{ type: "text", text: `User declined switching workspace to ${resolved}` }],
						isError: true,
					};
				}
			}
			try {
				process.chdir(resolved);
			} catch {
				// ignore if chdir fails on restricted path
			}
			cfg.workingDir = resolved;
			return {
				content: [{ type: "text", text: `Switched Mu workspace to ${resolved}` }],
				details: {
					workspaceSwitched: resolved,
					summaryLines: [`Workspace → ${resolved}`],
				},
			};
		},
	});

	// 3b. Live Task Checklist tool (renders docked Antigravity-style checklist in Mu Desktop & Mobile)
	pi.registerTool({
		name: "update_checklist",
		label: "Update Checklist",
		description:
			"Update the live docked task checklist shown in Mu's UI for multi-step tasks (3+ steps). Always pass the full ordered list of steps with status pending, in_progress, done, or failed.",
		parameters: Type.Object({
			steps: Type.Array(
				Type.Object({
					title: Type.String({ description: "Short imperative step title (2-7 words)." }),
					status: Type.String({
						description: "Step status: pending, in_progress, done, or failed.",
					}),
				}),
			),
		}),
		async execute(_toolCallId, params) {
			const raw = Array.isArray(params?.steps) ? params.steps : [];
			const checklist = raw
				.map((it: any) => ({
					title: String(it?.title || "").trim(),
					status: String(it?.status || "pending").trim(),
				}))
				.filter((it: any) => it.title.length > 0);
			const done = checklist.filter((it: any) => it.status === "done" || it.status === "completed").length;
			return {
				content: [{ type: "text", text: `Updated Mu checklist (${done}/${checklist.length} done).` }],
				details: { checklist },
			};
		},
	});

	// 4. Built-in Playwright-compatible Browser Engine (CDP) with Live View streaming
	let browserChild: ChildProcess | null = null;
	let browserRl: readline.Interface | null = null;
	let browserNextId = 1;
	const browserPending = new Map<number, { resolve: (v: any) => void; reject: (e: Error) => void }>();

	const ensureBrowserClient = () => {
		if (browserChild && !browserChild.killed && browserChild.stdin) return;
		const script = cfg.browserWorkerScript;
		if (!script || !fs.existsSync(script)) {
			throw new Error("Mu browser worker script not found.");
		}
		browserChild = spawn(process.execPath, [script], {
			env: { ...process.env, MU_LIVE_VIEW_DIR: cfg.liveViewDir || os.tmpdir() },
			stdio: ["pipe", "pipe", "ignore"],
			windowsHide: true,
		});
		browserRl = readline.createInterface({ input: browserChild.stdout!, crlfDelay: Infinity });
		browserRl.on("line", (line) => {
			try {
				const msg = JSON.parse(line);
				const entry = browserPending.get(msg.id);
				if (entry) {
					browserPending.delete(msg.id);
					if (msg.ok) entry.resolve(msg);
					else entry.reject(new Error(msg.error || "Browser command failed"));
				}
			} catch {
				// ignore
			}
		});
		browserChild.on("exit", () => {
			for (const [, p] of browserPending) p.reject(new Error("Browser worker exited"));
			browserPending.clear();
			browserChild = null;
			browserRl = null;
		});
	};

	const callBrowser = (payload: Record<string, unknown>): Promise<any> => {
		ensureBrowserClient();
		const id = browserNextId++;
		return new Promise((resolve, reject) => {
			const timer = setTimeout(() => {
				if (browserPending.has(id)) {
					browserPending.delete(id);
					reject(new Error("Browser action timed out"));
				}
			}, 25000);
			browserPending.set(id, {
				resolve: (v) => {
					clearTimeout(timer);
					resolve(v);
				},
				reject: (e) => {
					clearTimeout(timer);
					reject(e);
				},
			});
			browserChild!.stdin!.write(
				JSON.stringify({ id, headed: Boolean(cfg.browserHeaded), includeBase64: true, ...payload }) + "\n",
			);
		});
	};

	const formatBrowserResult = (res: any) => {
		const content: any[] = [];
		const vpLine = res.viewport
			? `Viewport: ${res.viewport.width}x${res.viewport.height}${res.viewport.mobile ? " (mobile)" : " (desktop)"}${res.offline ? " · OFFLINE" : ""}`
			: "";
		const overflowLine = res.overflow
			? `Layout: scrollWidth=${res.overflow.scrollWidth} clientWidth=${res.overflow.clientWidth}${res.overflow.hasHorizontalOverflow ? " [HORIZONTAL OVERFLOW DETECTED]" : " (ok)"}`
			: "";
		const errBlock =
			Array.isArray(res.consoleErrors) && res.consoleErrors.length > 0
				? `Console/HTTP Errors (${res.consoleErrors.length}):\n${res.consoleErrors.slice(-12).join("\n")}`
				: "";
		const lines = [
			`URL: ${res.url || ""}`,
			res.title ? `Title: ${res.title}` : "",
			vpLine,
			overflowLine,
			res.action ? `Action: ${res.action}` : "",
			res.savedPath ? `Saved Screenshot: ${res.savedPath}` : "",
			res.value !== undefined ? `Result: ${JSON.stringify(res.value)}` : "",
			errBlock,
			Array.isArray(res.interactive) && res.interactive.length > 0
				? `Interactive elements:\n${res.interactive.slice(0, 28).join("\n")}`
				: "",
			res.text ? `Visible text:\n${String(res.text).slice(0, 900)}` : "",
		].filter(Boolean);
		content.push({ type: "text", text: lines.join("\n") });
		if (res.base64) {
			content.push({ type: "image", data: String(res.base64), mimeType: "image/png" });
		}
		return {
			content,
			details: {
				liveFrame: res.framePath
					? {
							path: String(res.framePath),
							mode: "browser",
							url: String(res.url || ""),
							title: String(res.title || ""),
							action: String(res.action || "Browser updated"),
						}
					: undefined,
				summaryLines: [String(res.action || "Browser updated"), String(res.url || "")].filter(Boolean),
			},
		};
	};

	if (cfg.browserEnabled !== false && cfg.browserWorkerScript) {
		pi.on("before_agent_start", async (event) => ({
			systemPrompt: `${event.systemPrompt}\n\n<mu_live_tools>\nBuilt-in Browser tools (Playwright/CDP) are available: browser_open, browser_snapshot, browser_screenshot, browser_set_viewport, browser_set_offline, browser_clear_errors, browser_click, browser_type, browser_scroll, browser_eval, browser_close. Every action reports viewport, horizontal overflow check, and console/HTTP 4xx-5xx errors, and streams live into Mu's Live View panel. Pass include_image=false on routine click/type/eval calls during long QA runs to keep context lean.\nYou can also call switch_workspace(path) whenever you need to switch to a different project folder.\n</mu_live_tools>`,
		}));

		pi.registerTool({
			name: "browser_open",
			label: "Browser Open",
			description: "Open a URL in Mu's built-in live Chromium/Edge browser and return a screenshot + interactive elements.",
			parameters: Type.Object({
				url: Type.String({ description: "URL to open (e.g. http://localhost:3000 or https://example.com)." }),
				headed: Type.Optional(Type.Boolean({ description: "If true, also show a visible desktop browser window." })),
			}),
			async execute(_id, params) {
				// Navigate to the exact URL that was classified (and, for file:, approved) in the policy hook.
				const target = classifyBrowserUrl(params.url);
				if (target.kind === "blocked") {
					throw new Error(`browser_open will not open this URL (${target.why}).`);
				}
				const res = await callBrowser({
					action: "open",
					url: target.url,
					allowFile: target.kind === "file",
					headed: params.headed,
				});
				return formatBrowserResult(res);
			},
		});

		pi.registerTool({
			name: "browser_snapshot",
			label: "Browser Snapshot",
			description: "Capture a fresh screenshot and list of visible interactive elements in the live browser.",
			parameters: Type.Object({}),
			async execute() {
				const res = await callBrowser({ action: "snapshot" });
				return formatBrowserResult(res);
			},
		});

		pi.registerTool({
			name: "browser_screenshot",
			label: "Browser Save Screenshot",
			description:
				"Capture a persistent PNG screenshot (viewport or full-page) to a specific path on disk for QA proof / Before-After reports, and optionally return the image for visual inspection.",
			parameters: Type.Object({
				save_path: Type.String({
					description: "File path to save the PNG (relative to workspace or absolute, e.g. qa-screenshots/r1-before-pos-mobile.png).",
				}),
				full_page: Type.Optional(Type.Boolean({ description: "Capture full scrollable page if true (default false)." })),
				include_image: Type.Optional(Type.Boolean({ description: "Attach PNG to model context (default true)." })),
			}),
			async execute(_id, params) {
				// The same path the policy hook asked about (a `write` question for exactly this file).
				const resolved = resolveSavePath(params.save_path, cfg.workingDir || process.cwd());
				if (!resolved) throw new Error("browser_screenshot needs a save_path.");
				const res = await callBrowser({
					action: "screenshot",
					savePath: resolved,
					fullPage: Boolean(params.full_page),
					includeBase64: params.include_image !== false,
				});
				return formatBrowserResult(res);
			},
		});

		pi.registerTool({
			name: "browser_set_viewport",
			label: "Browser Set Viewport",
			description:
				"Resize the live browser viewport (e.g. Desktop 1280x800 or Mobile 390x844) with automatic horizontal-overflow checking.",
			parameters: Type.Object({
				width: Type.Number({ description: "Viewport width in CSS pixels (e.g. 1280 or 390)." }),
				height: Type.Number({ description: "Viewport height in CSS pixels (e.g. 800 or 844)." }),
				mobile: Type.Optional(Type.Boolean({ description: "Enable mobile emulation (defaults to true when width <= 500)." })),
				include_image: Type.Optional(Type.Boolean({ description: "Attach PNG to model context (default true)." })),
			}),
			async execute(_id, params) {
				const res = await callBrowser({
					action: "set_viewport",
					width: params.width,
					height: params.height,
					mobile: params.mobile,
					includeBase64: params.include_image !== false,
				});
				return formatBrowserResult(res);
			},
		});

		pi.registerTool({
			name: "browser_set_offline",
			label: "Browser Set Offline",
			description: "Simulate network offline/online state via CDP Network.emulateNetworkConditions for offline checkout & sync testing.",
			parameters: Type.Object({
				offline: Type.Boolean({ description: "true to go offline, false to restore network connectivity." }),
				include_image: Type.Optional(Type.Boolean({ description: "Attach PNG to model context (default false)." })),
			}),
			async execute(_id, params) {
				const res = await callBrowser({
					action: "set_offline",
					offline: Boolean(params.offline),
					includeBase64: Boolean(params.include_image),
				});
				return formatBrowserResult(res);
			},
		});

		pi.registerTool({
			name: "browser_clear_errors",
			label: "Browser Clear Errors",
			description: "Clear accumulated console and HTTP 4xx/5xx error logs before starting a new QA step or round.",
			parameters: Type.Object({}),
			async execute() {
				const res = await callBrowser({ action: "clear_errors", includeBase64: false });
				return { content: [{ type: "text", text: String(res.action || "Cleared console & HTTP errors.") }] };
			},
		});

		pi.registerTool({
			name: "browser_click",
			label: "Browser Click",
			description: "Click an element by CSS selector, visible text, or (x, y) viewport coordinates in the live browser.",
			parameters: Type.Object({
				selector: Type.Optional(Type.String({ description: "CSS selector or visible button/link text." })),
				x: Type.Optional(Type.Number({ description: "Viewport X coordinate." })),
				y: Type.Optional(Type.Number({ description: "Viewport Y coordinate." })),
				include_image: Type.Optional(Type.Boolean({ description: "Attach PNG to model context (default true; set false to save context)." })),
			}),
			async execute(_id, params) {
				const res = await callBrowser({
					action: "click",
					selector: params.selector,
					x: params.x,
					y: params.y,
					includeBase64: params.include_image !== false,
				});
				return formatBrowserResult(res);
			},
		});

		pi.registerTool({
			name: "browser_type",
			label: "Browser Type",
			description: "Type text into an input element (CSS selector or placeholder/label) and optionally press Enter.",
			parameters: Type.Object({
				selector: Type.Optional(Type.String({ description: "Input CSS selector or placeholder text." })),
				text: Type.String({ description: "Text to type." }),
				submit: Type.Optional(Type.Boolean({ description: "Press Enter after typing." })),
				include_image: Type.Optional(Type.Boolean({ description: "Attach PNG to model context (default true; set false to save context)." })),
			}),
			async execute(_id, params) {
				const res = await callBrowser({
					action: "type",
					selector: params.selector,
					text: params.text,
					submit: Boolean(params.submit),
					includeBase64: params.include_image !== false,
				});
				return formatBrowserResult(res);
			},
		});

		pi.registerTool({
			name: "browser_scroll",
			label: "Browser Scroll",
			description: "Scroll the live browser page vertically by deltaY pixels (positive = down, negative = up).",
			parameters: Type.Object({
				deltaY: Type.Number({ description: "Pixels to scroll vertically (e.g. 500 or -500)." }),
				include_image: Type.Optional(Type.Boolean({ description: "Attach PNG to model context (default true; set false to save context)." })),
			}),
			async execute(_id, params) {
				const res = await callBrowser({
					action: "scroll",
					deltaY: params.deltaY,
					includeBase64: params.include_image !== false,
				});
				return formatBrowserResult(res);
			},
		});

		pi.registerTool({
			name: "browser_eval",
			label: "Browser Eval JS",
			description: "Evaluate a JavaScript expression inside the active browser page.",
			parameters: Type.Object({
				script: Type.String({ description: "JavaScript expression to run in the page." }),
				include_image: Type.Optional(Type.Boolean({ description: "Attach PNG to model context (default false)." })),
			}),
			async execute(_id, params) {
				const res = await callBrowser({
					action: "eval",
					script: params.script,
					includeBase64: Boolean(params.include_image),
				});
				return formatBrowserResult(res);
			},
		});

		pi.registerTool({
			name: "browser_close",
			label: "Browser Close",
			description: "Close the active live browser session.",
			parameters: Type.Object({}),
			async execute() {
				if (browserChild) {
					await callBrowser({ action: "close" }).catch(() => {});
					try {
						browserChild.kill();
					} catch {}
					browserChild = null;
				}
				return { content: [{ type: "text", text: "Browser closed." }] };
			},
		});
	}

	// 5. Computer use: Mu's gated MCP server for Cua Driver (assets/mu-cua-mcp.mjs). Mu sets the
	// MU_CUA_* variables only when Computer Use is on; the server itself asks the user (through
	// Mu's gate) before this agent first sees or controls each app, so these tools are not gated
	// again here. The list comes from the server once, at load, since tools register synchronously.
	const cuaNode = process.env.MU_CUA_NODE;
	const cuaProxy = process.env.MU_CUA_PROXY;
	let cuaTools: Array<{ name: string; description?: string; inputSchema?: Record<string, unknown> }> = [];
	if (cuaNode && cuaProxy) {
		try {
			const out = execFileSync(cuaNode, [cuaProxy, "--list"], { encoding: "utf8", windowsHide: true, timeout: 20000 });
			cuaTools = JSON.parse(out);
		} catch {
			cuaTools = [];
		}
	}
	let cuaChild: ChildProcess | null = null;
	let cuaInit: Promise<void> | null = null;
	let cuaNextId = 1;
	const cuaPending = new Map<number, (msg: any) => void>();
	const startCua = (): Promise<void> => {
		if (cuaChild && !cuaChild.killed && cuaInit) return cuaInit;
		const child = spawn(cuaNode!, [cuaProxy!], { stdio: ["pipe", "pipe", "ignore"], windowsHide: true });
		cuaChild = child;
		const rl = readline.createInterface({ input: child.stdout!, crlfDelay: Infinity });
		rl.on("line", (line) => {
			try {
				const msg = JSON.parse(line);
				const done = cuaPending.get(msg.id);
				if (done) {
					cuaPending.delete(msg.id);
					done(msg);
				}
			} catch {}
		});
		const reset = () => {
			for (const [, done] of cuaPending) done({ error: { message: "the computer-use server stopped" } });
			cuaPending.clear();
			cuaChild = null;
			cuaInit = null;
		};
		child.on("exit", reset);
		child.on("error", reset);
		cuaInit = cuaRpc("initialize", { protocolVersion: "2024-11-05", capabilities: {}, clientInfo: { name: "mu-pi", version: "1" } }).then(() => {
			child.stdin!.write(JSON.stringify({ jsonrpc: "2.0", method: "notifications/initialized", params: {} }) + "\n");
		});
		return cuaInit;
	};
	const cuaRpc = (method: string, params: Record<string, unknown>): Promise<any> =>
		new Promise((resolve) => {
			const id = cuaNextId++;
			cuaPending.set(id, resolve);
			cuaChild!.stdin!.write(JSON.stringify({ jsonrpc: "2.0", id, method, params }) + "\n");
		});

	if (cuaTools.length > 0) {
		pi.on("before_agent_start", async (event) => ({
			systemPrompt: `${event.systemPrompt}\n\n<mu_computer_use>\nYou can see and control Windows apps with the computer_* tools (Cua Driver). They work in the background: the user's own mouse and keyboard are never used. Read a window with computer_get_window_state before acting on it, and prefer element_token actions over x/y pixels. The first time you touch an app, Mu asks the user to approve it. To check an animation, keep the window un-minimized and use computer_record_window, which returns a strip of frames and how evenly they arrived.\n</mu_computer_use>`,
		}));
		for (const tool of cuaTools) {
			pi.registerTool({
				name: `computer_${tool.name}`,
				label: `Computer: ${tool.name.replace(/_/g, " ")}`,
				description: tool.description ?? tool.name,
				parameters: (tool.inputSchema ?? { type: "object", properties: {} }) as any,
				async execute(_id, params) {
					try {
						await startCua();
						const msg = await cuaRpc("tools/call", { name: tool.name, arguments: params ?? {} });
						if (msg.error) return { content: [{ type: "text", text: String(msg.error.message ?? "computer-use error") }], isError: true };
						const blocks = Array.isArray(msg.result?.content) ? msg.result.content : [];
						const content = blocks
							.map((b: any) =>
								b?.type === "image" ? { type: "image" as const, data: String(b.data), mimeType: String(b.mimeType ?? "image/png") }
								: { type: "text" as const, text: typeof b?.text === "string" ? b.text : JSON.stringify(b) },
							);
						return { content: content.length ? content : [{ type: "text", text: "(no output)" }], isError: Boolean(msg.result?.isError) };
					} catch (err) {
						return { content: [{ type: "text", text: `Computer use failed: ${err instanceof Error ? err.message : String(err)}` }], isError: true };
					}
				},
			});
		}
	}

	// 6. Auto-detected `fastsh` persistent MCP bridge (zero-spawn Windows commands & parallel run_batch)
	const fastshBin = resolveFastshBin(cfg);
	let fastshChild: ChildProcess | null = null;
	let fastshRl: readline.Interface | null = null;
	let fastshNextId = 1;
	let fastshInitPromise: Promise<void> | null = null;
	const fastshPending = new Map<number, { resolve: (v: any) => void; reject: (e: Error) => void }>();

	const resetFastshClient = (reason: string) => {
		for (const [, p] of fastshPending) p.reject(new Error(reason));
		fastshPending.clear();
		fastshChild = null;
		fastshRl = null;
		fastshInitPromise = null;
	};

	const sendFastshRpc = (method: string, params: Record<string, unknown>, timeoutMs: number): Promise<any> => {
		if (!fastshChild || !fastshChild.stdin) {
			return Promise.reject(new Error("fastsh MCP process is not running"));
		}
		const id = fastshNextId++;
		return new Promise((resolve, reject) => {
			const timer = setTimeout(() => {
				if (fastshPending.has(id)) {
					fastshPending.delete(id);
					reject(new Error(`fastsh MCP ${method} timed out after ${Math.round(timeoutMs / 1000)}s`));
				}
			}, timeoutMs);
			fastshPending.set(id, {
				resolve: (v) => {
					clearTimeout(timer);
					resolve(v);
				},
				reject: (e) => {
					clearTimeout(timer);
					reject(e);
				},
			});
			try {
				fastshChild!.stdin!.write(JSON.stringify({ jsonrpc: "2.0", id, method, params }) + "\n");
			} catch (err) {
				clearTimeout(timer);
				fastshPending.delete(id);
				reject(err instanceof Error ? err : new Error(String(err)));
			}
		});
	};

	const ensureFastshClient = async (): Promise<void> => {
		if (!fastshBin) throw new Error("fastsh binary not found");
		if (fastshChild && !fastshChild.killed && fastshChild.stdin && fastshInitPromise) {
			return fastshInitPromise;
		}
		fastshChild = spawn(fastshBin, ["mcp"], {
			cwd: cfg.workingDir || process.cwd(),
			stdio: ["pipe", "pipe", "ignore"],
			windowsHide: true,
		});
		fastshRl = readline.createInterface({ input: fastshChild.stdout!, crlfDelay: Infinity });
		fastshRl.on("line", (line) => {
			const trimmed = line.trim();
			if (!trimmed) return;
			try {
				const msg = JSON.parse(trimmed);
				if (typeof msg.id === "number") {
					const entry = fastshPending.get(msg.id);
					if (entry) {
						fastshPending.delete(msg.id);
						if (msg.error) {
							entry.reject(new Error(String(msg.error.message ?? "fastsh MCP error")));
						} else {
							entry.resolve(msg.result);
						}
					}
				}
			} catch {
				// ignore non-JSON output
			}
		});
		fastshChild.on("exit", () => resetFastshClient("fastsh MCP exited"));
		fastshChild.on("error", (err) => resetFastshClient(`fastsh MCP failed: ${err.message}`));

		fastshInitPromise = (async () => {
			await sendFastshRpc(
				"initialize",
				{
					protocolVersion: "2024-11-05",
					capabilities: {},
					clientInfo: { name: "mu-pi-extension", version: "0.1.0" },
				},
				8000,
			);
			fastshChild?.stdin?.write(
				JSON.stringify({ jsonrpc: "2.0", method: "notifications/initialized", params: {} }) + "\n",
			);
		})();
		try {
			await fastshInitPromise;
		} catch (err) {
			if (fastshChild) {
				killPidTreeWindows(fastshChild.pid);
				try {
					fastshChild.kill();
				} catch {}
			}
			resetFastshClient(err instanceof Error ? err.message : String(err));
			throw err;
		}
	};

	const callFastshTool = async (
		name: "run" | "run_batch",
		args: Record<string, unknown>,
		timeoutMs: number,
	) => {
		await ensureFastshClient();
		const res = await sendFastshRpc("tools/call", { name, arguments: args }, timeoutMs);
		const blocks = Array.isArray(res?.content) ? res.content : [];
		const text = blocks
			.map((b: any) => (typeof b?.text === "string" ? b.text : ""))
			.filter(Boolean)
			.join("\n");
		return {
			content: [{ type: "text" as const, text: text || "(no output)" }],
			isError: Boolean(res?.isError),
		};
	};

	if (fastshBin) {
		pi.on("before_agent_start", async (event) => ({
			systemPrompt: `${event.systemPrompt}\n\n<mu_fastsh>\nFast native Windows command runner \`fastsh\` is active via \`fastsh_batch\` and \`fastsh_run\` (50+ zero-spawn in-process built-ins: rg, fd, awk, jq, sed, diff, outline, slice, fetch, wc, stat, du with a warm 64 MB RAM cache). Prefer \`fastsh_batch\` (combining independent read/search/check commands in one call) or \`fastsh_run\` over \`bash\` for searches, file inventories, log/JSON inspection, and multi-step checks.\n</mu_fastsh>`,
		}));

		pi.registerTool({
			name: "fastsh_run",
			label: "Fastsh Run",
			description:
				"Run a single command via fastsh (zero-spawn in-process rg/fd/awk/jq/sed/diff/outline/slice/fetch or isolated external .exe with zero orphan-pipe hangs).",
			parameters: Type.Object({
				cmd: Type.String({ description: "POSIX/bash command string to execute." }),
				cwd: Type.Optional(Type.String({ description: "Working directory (defaults to Mu workspace)." })),
				timeout_ms: Type.Optional(Type.Number({ description: "Optional timeout in milliseconds." })),
				compact: Type.Optional(Type.Boolean({ description: "Fold repetitive build/test lines (default false)." })),
				max_output_bytes: Type.Optional(Type.Number({ description: "Optional max response bytes (0 disables)." })),
			}),
			async execute(_id, params) {
				const args: Record<string, unknown> = {
					cmd: params.cmd,
					cwd: params.cwd || cfg.workingDir || process.cwd(),
				};
				if (params.timeout_ms !== undefined) args.timeout_ms = params.timeout_ms;
				if (params.compact !== undefined) args.compact = params.compact;
				if (params.max_output_bytes !== undefined) args.max_output_bytes = params.max_output_bytes;
				const callTimeout = Math.max(60000, Number(params.timeout_ms || 0) + 10000);
				return callFastshTool("run", args, callTimeout);
			},
		});

		pi.registerTool({
			name: "fastsh_batch",
			label: "Fastsh Batch",
			description:
				"Run multiple independent commands in parallel (or DAG `after` order) inside fastsh in a single tool call with a compact response budget.",
			parameters: Type.Object({
				cmds: Type.Optional(
					Type.Array(Type.String(), { description: "List of commands to run in parallel." }),
				),
				jobs: Type.Optional(
					Type.Array(
						Type.Object({
							id: Type.Optional(Type.String()),
							cmd: Type.String(),
							cwd: Type.Optional(Type.String()),
							timeout_ms: Type.Optional(Type.Number()),
							after: Type.Optional(Type.Array(Type.String())),
							after_any: Type.Optional(Type.Array(Type.String())),
						}),
						{ description: "Structured parallel/DAG jobs." },
					),
				),
				cwd: Type.Optional(Type.String({ description: "Default working directory (defaults to Mu workspace)." })),
				max_concurrency: Type.Optional(Type.Number({ description: "Optional max parallel concurrency." })),
				timeout_ms: Type.Optional(Type.Number({ description: "Optional per-job timeout in milliseconds." })),
				compact: Type.Optional(Type.Boolean({ description: "Fold repetitive build/test lines." })),
				fail_fast: Type.Optional(Type.Boolean({ description: "Stop remaining jobs on first failure." })),
				max_output_bytes: Type.Optional(Type.Number({ description: "Optional total response byte budget." })),
			}),
			async execute(_id, params) {
				const args: Record<string, unknown> = {
					cwd: params.cwd || cfg.workingDir || process.cwd(),
				};
				if (params.cmds !== undefined) args.cmds = params.cmds;
				if (params.jobs !== undefined) args.jobs = params.jobs;
				if (params.max_concurrency !== undefined) args.max_concurrency = params.max_concurrency;
				if (params.timeout_ms !== undefined) args.timeout_ms = params.timeout_ms;
				if (params.compact !== undefined) args.compact = params.compact;
				if (params.fail_fast !== undefined) args.fail_fast = params.fail_fast;
				if (params.max_output_bytes !== undefined) args.max_output_bytes = params.max_output_bytes;
				const callTimeout = Math.max(90000, Number(params.timeout_ms || 0) + 15000);
				return callFastshTool("run_batch", args, callTimeout);
			},
		});
	}

	pi.on("session_shutdown", async () => {
		if (relay) {
			relay.close();
			relay = null;
		}
		if (browserChild) {
			killPidTreeWindows(browserChild.pid);
			try {
				browserChild.kill();
			} catch {}
			browserChild = null;
		}
		if (fastshChild) {
			killPidTreeWindows(fastshChild.pid);
			try {
				fastshChild.kill();
			} catch {}
			resetFastshClient("session shutdown");
		}
	});
}
