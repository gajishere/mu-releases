/**
 * μ (mu) Bridge Extension for Pi 1.8+
 *
 * Loaded automatically by Mu via `pi --mode rpc -e <path>` with JSON config in `MU_BRIDGE_CONFIG`.
 * Provides:
 *   1. The permission gate. This file NEVER decides policy: every bash / fastsh / write / edit / read
 *      call is forwarded to Mu as `ctx.ui.confirm("mu:policy", <json>)` and Mu's Rust policy answers
 *      true (run) or false (blocked).
 *   2. Worker delegation (`spawn_workers`, `stop_worker`): the list goes to Mu, which runs it.
 */

import { spawn, execFileSync, type ChildProcess } from "node:child_process";
import * as crypto from "node:crypto";
import * as fs from "node:fs";
import * as http from "node:http";
import * as os from "node:os";
import * as path from "node:path";
import * as readline from "node:readline";
import { fileURLToPath } from "node:url";
import type { ExtensionAPI } from "@earendil-works/pi-coding-agent";
import { Type } from "typebox";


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

interface MuBridgeConfig {
	role?: string;
	/** Absolute path of this extension as installed by Mu; where Mu's files are. */
	extensionPath?: string;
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
	/** The session whose workers `spawn_workers` starts and `stop_worker` stops. */
	asyncWorkersSessionId?: string;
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

interface MuReply {
	ok: boolean;
	wave_id?: number;
	workers?: any[];
	error?: string;
	role?: string;
	note?: string;
}

/** Asks Mu to do something with this session's workers. Mu runs them, never this file. */
function muControl(cfg: MuBridgeConfig, action: string, params: Record<string, unknown>): Promise<MuReply> {
	const failed = (error: string): MuReply => ({ ok: false, error });
	const bridge = findMuBridgeConfig(cfg);
	if (!bridge || !cfg.asyncWorkersSessionId) {
		return Promise.resolve(failed("Not done: Mu can't be reached from this session. Do the work yourself or tell the user."));
	}
	const body = JSON.stringify({ kind: "mu_control", session_id: cfg.asyncWorkersSessionId, action, params });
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
				timeout: 30000,
			},
			(res) => {
				let raw = "";
				res.setEncoding("utf8");
				res.on("data", (chunk) => {
					raw += chunk;
				});
				res.on("end", () => {
					try {
						const parsed = JSON.parse(raw) as MuReply;
						resolve(typeof parsed.ok === "boolean" ? parsed : failed("Mu's answer could not be read."));
					} catch {
						resolve(failed("Mu's answer could not be read."));
					}
				});
			},
		);
		req.on("error", (e) => resolve(failed(`Not done: Mu can't be reached (${e.message}).`)));
		req.on("timeout", () => {
			resolve(failed("Mu has not answered yet. It may still have done this: don't send it again, tell the user."));
			req.destroy();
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

// ---------------------------------------------------------------------------------------------
// Policy forwarding. This file contains NO classifier: whether a call may run is decided by Mu.
// ---------------------------------------------------------------------------------------------

const POLICY_TITLE = "mu:policy";
const POLICY_BLOCK_REASON = "Blocked by mu policy or declined by the user";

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

/**
 * Forwards one gated call to Mu and returns whether it may run. `reason` is set when blocked.
 * Without a UI everything except reads is refused (never a local fallback).
 */
async function askPolicy(
	payload: Record<string, unknown>,
	ctx: any,
): Promise<{ ok: boolean; reason?: string }> {
	const body: Record<string, unknown> = { ...payload };
	// A call this file already refuses (e.g. a browser URL scheme that is never allowed) is never sent.
	if (typeof body.block === "string") return { ok: false, reason: body.block };
	try {
		if (ctx?.hasUI) {
			const ok = (await ctx.ui.confirm(POLICY_TITLE, JSON.stringify(body))) === true;
			return ok ? { ok: true } : { ok: false, reason: POLICY_BLOCK_REASON };
		}
	} catch {
		return { ok: false, reason: POLICY_BLOCK_REASON };
	}
	if (payload.tool === "read" && !payload.browser) return { ok: true };
	return {
		ok: false,
		reason: "Blocked: no interactive Mu UI is available to approve this tool call",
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
		const verdict = await askPolicy(payload, ctx);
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

	// 2. Worker delegation, mapped from Mu's visual chain
	if (cfg.workers && cfg.workers.length > 0) {
		const workerSummary = cfg.workers
			.map(
				(w) =>
					`${w.role} (${w.displayName}, workers=${w.minWorkers}..${w.maxWorkers}, sandbox=${w.sandbox}, trigger=${w.trigger})${w.brief && w.brief.trim() ? ` — ${w.brief.trim()}` : ""}`,
			)
			.join("; ");

		pi.on("before_agent_start", async (event) => {
			return {
				systemPrompt: `${event.systemPrompt}\n\n<mu_workers>\nConfigured parallel workers: ${workerSummary}.\nRole boundary: Stay in your lead role. Send each substantive job to the role WHO DOES WHAT names via \`spawn_workers\` (up to ${cfg.globalMaxWorkers} run at once, more wait their turn; put work that depends on other work in the same call with \`after\`) and do the jobs it marks YOURS yourself, stepping in on a delegated job only if its worker failed/errored/returned empty and no other role can cover it (state what failed first). Simple questions or quick single-file checks may be answered directly without spawning workers.${cfg.leadDuties ? `\n${cfg.leadDuties}` : ""}\n</mu_workers>`,
			};
		});

		const roleNames = cfg.workers.map((w) => w.role).join(", ");
		pi.registerTool({
			name: "spawn_workers",
			label: "Spawn Mu Workers",
			description: `Give Mu's workers (${roleNames}) one list of tasks. Up to ${cfg.globalMaxWorkers} run at once, the rest wait; a task with \`after\` starts by itself once what it waits for is done. Each worktree-sandboxed worker runs in its own isolated git worktree.`,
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
						id: Type.Optional(Type.String({ description: "Short name other tasks can wait for, unique in the list." })),
						after: Type.Optional(
							Type.Array(Type.String(), {
								description:
									"What this task waits for: `build` (that task's end) or `build:first-screen` (a part that worker announces while it goes on). It gets their reports and worktree changes.",
							}),
						),
						report: Type.Optional(
							Type.String({ description: "`now`: you get this result as soon as it ends. Otherwise all results come together." }),
						),
						max_minutes: Type.Optional(Type.Number({ description: "Stops the worker this long after its start." })),
					}),
					{
						minItems: 1,
						maxItems: 24,
						description: "The worker tasks. If several are ready, the first in the list starts first.",
					},
				),
			}),
			async execute(_toolCallId, params) {
				const rawTasks = Array.isArray(params.tasks) ? params.tasks : [];
				if (rawTasks.length === 0) {
					return {
						content: [{ type: "text", text: "No worker tasks provided." }],
						details: { workers: [], usage: { input: 0, output: 0, cacheRead: 0 } },
					};
				}

				// Mu checks the list (roles, ids, circles) and says what is wrong with it.
				const reply = await muControl(cfg, "dispatch_workers", { tasks: rawTasks });
				if (!reply.ok) {
					return {
						content: [{ type: "text", text: reply.error || "The workers could not be started." }],
						details: { workers: [], usage: { input: 0, output: 0, cacheRead: 0 } },
					};
				}
				const workers = Array.isArray(reply.workers) ? reply.workers : [];
				const name = (w: any, i: number) =>
					`#${i + 1} ${w?.role || "Worker"}${w?.task_id ? ` "${w.task_id}"` : ""} (${w?.model_name || "default"})${w?.waits_for ? `, waiting for ${w.waits_for}` : ""}`;
				const waveLabel = reply.wave_id !== undefined ? `wave #${reply.wave_id}` : "background wave";
				return {
					content: [
						{
							type: "text",
							text: `Handed ${workers.length} task(s) to background workers (${waveLabel}): ${workers.map(name).join("; ")}. They run detached in Mu's worker pool; their full results and git worktree diffs will be delivered back to you automatically. Give the user a brief update on what you delegated and end your turn now so the user can keep chatting with you while workers run.`,
						},
					],
					details: {
						background: true,
						waveId: reply.wave_id,
						summaryLines: workers.map(
							(w: any, i: number) => `${name(w, i)} — ${String(w?.task || "").replace(/\s+/g, " ").slice(0, 80)}`,
						),
						workers,
					},
				};
			},
		});

		pi.registerTool({
			name: "stop_worker",
			label: "Stop a Mu Worker",
			description:
				"Stop one running or waiting worker of this session. Its files stay. Tasks that wait for it won't start; the others go on.",
			parameters: Type.Object({
				worker: Type.String({ description: "The id of its task, or its number (#2)." }),
			}),
			async execute(_toolCallId, params) {
				const reply = await muControl(cfg, "stop_worker", { worker: params.worker });
				const text = reply.ok ? `Stopped ${reply.role || "the worker"} (${params.worker}). ${reply.note || ""}` : reply.error || "It could not be stopped.";
				return { content: [{ type: "text", text: text.trim() }], details: {} };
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
