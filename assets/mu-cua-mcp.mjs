// Mu's computer-use gate: an MCP server (stdio, one JSON-RPC message per line) that sits between an
// agent and Cua Driver (`cua-driver mcp --direct --legacy-mcp`, which runs the driver inside this
// process tree and offers one tool per action: its packed tools hide many actions in one call,
// which the checks below could not see).
//
// - Only the tools listed below are offered; clipboard, browser, process-killing, config and
//   file-writing tools are hidden, and file-output arguments are stripped.
// - Before an agent first sees or acts on an app (by pid), on the whole screen, or opens an app,
//   Mu is asked through its gate (MU_CUA_GATE_URL + MU_CUA_TOKEN), which may show an approval
//   card. An approved app stays approved while this process runs. Bringing a window to the front
//   is asked every time. Anything going wrong refuses the call.
// - record_window records one window with FFmpeg (Windows Graphics Capture) for animation checks.
import { spawn, execFile } from "node:child_process";
import { mkdtempSync, readFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const DRIVER = process.env.MU_CUA_DRIVER;
const GATE = process.env.MU_CUA_GATE_URL;
const TOKEN = process.env.MU_CUA_TOKEN;
const LABEL = process.env.MU_CUA_LABEL || "The agent";

// No card: facts about the screen and the driver's own session bookkeeping.
const FREE = new Set([
	"get_screen_size", "get_cursor_position", "list_apps", "list_windows", "get_guide", "check_permissions",
	"get_session", "list_sessions", "start_session", "end_session",
	"get_agent_cursor_state", "set_agent_cursor_badge", "set_agent_cursor_enabled", "move_cursor",
]);
// Approved once per app (pid), or once for the whole screen when no pid is given.
const PER_APP = new Set([
	"get_window_state", "get_desktop_state", "click", "double_click", "right_click", "drag", "scroll",
	"type_text", "press_key", "hotkey", "set_value", "invoke_menu", "zoom", "verify_state",
	"set_window_frame", "debug_window_info", "record_window",
]);
const EVERY_TIME = new Set(["bring_to_front", "launch_app"]);
const OFFERED = new Set([...FREE, ...PER_APP, ...EVERY_TIME]);

const RECORD_TOOL = {
	name: "record_window",
	description:
		"Record one window for a few seconds (it must not be minimized; behind other windows is fine) to check an animation. " +
		"Returns a picture of 12 frames in order, the frame count, and how evenly frames arrived: the window only sends a frame when it changes, " +
		"so a smooth 60 fps animation gives gaps near 16 ms and a stutter shows as a long gap. Start the animation right after calling, or pass delay_ms." +
		(process.env.MU_CUA_HOST_PID ? ` The Mu window you are running in belongs to pid ${process.env.MU_CUA_HOST_PID}; other Mu windows are the user's.` : ""),
	inputSchema: {
		type: "object",
		properties: {
			pid: { type: "integer", description: "The window's process id (from list_windows)." },
			window_id: { type: "integer", description: "The window_id from list_windows." },
			seconds: { type: "number", description: "How long to record, 0.5 to 10. Default 3." },
		},
		required: ["pid", "window_id"],
		additionalProperties: false,
	},
};

const send = (msg) => process.stdout.write(JSON.stringify(msg) + "\n");
const textResult = (id, text, isError = false) => send({ jsonrpc: "2.0", id, result: { content: [{ type: "text", text }], isError } });

// `--list`: print the tools this server offers (JSON array) and exit. Pi registers its tools
// from this when its extension loads; nothing is decided or run.
const LIST_ONLY = process.argv.includes("--list");

if (!DRIVER || (!LIST_ONLY && (!GATE || !TOKEN))) {
	process.stderr.write("mu-cua-mcp: missing MU_CUA_DRIVER, MU_CUA_GATE_URL or MU_CUA_TOKEN\n");
	process.exit(1);
}

const driver = spawn(DRIVER, ["mcp", "--direct", "--legacy-mcp"], {
	env: { ...process.env, CUA_DRIVER_RS_TELEMETRY_ENABLED: "0", CUA_TELEMETRY_ENABLED: "0" },
	stdio: ["pipe", "pipe", "inherit"],
	windowsHide: true,
});
driver.on("exit", (code) => process.exit(code ?? 1));
driver.on("error", (e) => {
	process.stderr.write(`mu-cua-mcp: could not start the driver: ${e.message}\n`);
	process.exit(1);
});

// Replies from the driver: our own lookups (string ids) and agent requests we rewrite.
const own = new Map();
const rewrite = new Map();
let ownId = 0;
const toDriver = (msg) => driver.stdin.write(JSON.stringify(msg) + "\n");
// Stateless MCP (2026-07-28 on) wants protocol metadata on every request: borrow the agent's.
let agentMeta = null;
const driverCall = (name, args) =>
	new Promise((resolve) => {
		const id = `mu-${++ownId}`;
		own.set(id, resolve);
		toDriver({ jsonrpc: "2.0", id, method: "tools/call", params: { name, arguments: args, ...(agentMeta && { _meta: agentMeta }) } });
	});

function lines(stream, onLine) {
	let buf = "";
	stream.on("data", (d) => {
		buf += d;
		let i;
		while ((i = buf.indexOf("\n")) >= 0) {
			const line = buf.slice(0, i).trim();
			buf = buf.slice(i + 1);
			if (!line) continue;
			let msg;
			try {
				msg = JSON.parse(line);
			} catch {
				continue;
			}
			onLine(msg);
		}
	});
}

lines(driver.stdout, (msg) => {
	if (msg.id !== undefined && own.has(msg.id)) {
		own.get(msg.id)(msg);
		own.delete(msg.id);
	} else if (msg.id !== undefined && rewrite.has(msg.id)) {
		const fix = rewrite.get(msg.id);
		rewrite.delete(msg.id);
		send(fix(msg));
	} else {
		send(msg);
	}
});

// The JSON a driver tool returned (structuredContent, or the first text block).
function payload(reply) {
	const r = reply?.result;
	if (r?.structuredContent) return r.structuredContent;
	try {
		return JSON.parse(r?.content?.find((c) => c.type === "text")?.text ?? "");
	} catch {
		return null;
	}
}

const windowCache = new Map();
async function windowsOf(pid) {
	const p = payload(await driverCall("list_windows", { pid }));
	const list = (p?.windows ?? []).filter((w) => w.pid === pid);
	windowCache.set(pid, list);
	return list;
}
async function appName(pid) {
	const w = (windowCache.get(pid) ?? (await windowsOf(pid)))[0];
	// A busy window can drop out of list_windows; the process list still names it.
	const name = w?.app_name || w?.title || payload(await driverCall("list_apps", {}))?.apps?.find((a) => a.pid === pid)?.name;
	return name ? `${name} (pid ${pid})` : `the app with pid ${pid}`;
}

// Asks Mu. Resolves to null when allowed, or the reason it was refused.
async function askMu(description, readonly = false) {
	try {
		const res = await fetch(GATE, {
			method: "POST",
			headers: { "Content-Type": "application/json", "X-Mu-Token": TOKEN },
			body: JSON.stringify({ tool_name: "MuDesktop", tool_input: { description, readonly } }),
		});
		if (res.status === 403) return "Mu is not running this agent right now.";
		const out = (await res.json())?.hookSpecificOutput;
		return out?.permissionDecision === "allow" ? null : out?.permissionDecisionReason || "Mu refused this.";
	} catch (e) {
		return `Mu's approval gate could not be reached (${e.message}), so this was not done.`;
	}
}

const approvedApps = new Set();
let screenApproved = false;
// Requests the user turned down: not asked again while this agent runs.
const declined = new Map();
// Which app each window read (snapshot) and window belongs to, so an action addressed by
// element_token or window_id alone is still checked against that app.
const snapshotTarget = new Map();
async function target(args) {
	// Desktop coordinates can land in any app, whatever else the call names.
	if (args.scope === "desktop" || args.target?.kind === "desktop") return { pid: null, windowId: null };
	// The app can also be named as target: { kind: "window", pid, window_id }.
	if (args.target && typeof args.target === "object") args = { ...args.target, element_token: args.element_token };
	const snap = typeof args.element_token === "string" ? args.element_token.split(":")[0] : null;
	if (snap && snapshotTarget.has(snap)) return snapshotTarget.get(snap);
	const windowId = Number.isInteger(args.window_id) ? args.window_id : null;
	if (Number.isInteger(args.pid)) return { pid: args.pid, windowId };
	if (windowId !== null) {
		const all = payload(await driverCall("list_windows", {}))?.windows ?? [];
		const w = all.find((x) => x.window_id === windowId);
		if (w && Number.isInteger(w.pid)) return { pid: w.pid, windowId };
	}
	return { pid: null, windowId };
}
// ApplicationFrameHost draws the frame of every Windows Store app (Settings, Store, Calculator…),
// so approving it means one window, never the whole process.
const FRAME_HOST = "applicationframehost.exe";
async function approvalKey({ pid, windowId }) {
	const w = (windowCache.get(pid) ?? (await windowsOf(pid))).find((x) => windowId === null || x.window_id === windowId);
	if (w?.app_name?.toLowerCase() !== FRAME_HOST) return { key: `pid:${pid}`, name: await appName(pid) };
	if (windowId === null) return { key: `pid:${pid}`, name: `every Windows Store app window (pid ${pid})` };
	return { key: `win:${windowId}`, name: `the "${w.title || "untitled"}" window` };
}
const inFlight = new Map();
// One card per app even when calls arrive together; a refusal is remembered.
async function once(key, ask) {
	if (declined.has(key)) return `${declined.get(key)} (already declined while this agent runs)`;
	if (!inFlight.has(key)) inFlight.set(key, ask().finally(() => inFlight.delete(key)));
	const refused = await inFlight.get(key);
	if (refused && /declined/i.test(refused)) declined.set(key, refused);
	return refused;
}

// Whether a call names two apps or windows: approval for one could then reach the other. Windows
// count too, because all Store apps share one process.
function namesTwo(args) {
	const snap = typeof args.element_token === "string" ? snapshotTarget.get(args.element_token.split(":")[0]) : null;
	const several = (...ids) => new Set(ids.filter(Number.isInteger)).size > 1;
	return several(args.pid, args.target?.pid, snap?.pid) || several(args.window_id, args.target?.window_id, snap?.windowId);
}

async function gate(name, args) {
	if (FREE.has(name)) return null;
	if (namesTwo(args)) return "This call names two different apps or windows. Name one.";
	if (name === "launch_app") {
		// "Microsoft.WindowsCalculator_8wekyb3d8bbwe!App" reads as "WindowsCalculator".
		const packaged = (id) => (id && id.includes("!") ? id.split("!")[0].split("_")[0].split(".").pop() : id);
		const what = args.path || args.name || packaged(args.aumid) || packaged(args.bundle_id) || args.launch_path || (args.urls ? `the browser at ${args.urls.join(", ")}` : "an app");
		const extra = args.additional_arguments?.length ? ` with arguments ${JSON.stringify(args.additional_arguments)}` : "";
		return askMu(`let ${LABEL} open ${what}${extra}, then see and control it`);
	}
	const t = await target(args);
	const { key, name: what } = t.pid === null ? { key: "screen", name: "the whole screen" } : await approvalKey(t);
	if (name === "bring_to_front") return askMu(`let ${LABEL} bring ${what} to the front`);
	if (t.pid === null) {
		if (!screenApproved) {
			const refused = await once("screen", () => askMu(`let ${LABEL} see and control the whole screen (until this agent stops)`));
			if (refused) return refused;
			screenApproved = true;
		}
	} else if (!approvedApps.has(key)) {
		const refused = await once(key, () => askMu(`let ${LABEL} see and control ${what} (until this agent stops)`));
		if (refused) return refused;
		approvedApps.add(key);
	}
	if (args.delivery_mode === "foreground") return askMu(`let ${LABEL} bring ${what} to the front for one ${name}`);
	return null;
}

// Arguments that would make the driver write files where the agent says.
function strip(args) {
	const out = { ...args };
	for (const k of Object.keys(out)) if (/(_out_file|_out|out_dir)$/.test(k)) delete out[k];
	return out;
}

function run(file, args, timeoutMs) {
	return new Promise((resolve) => {
		execFile(file, args, { timeout: timeoutMs, windowsHide: true, maxBuffer: 16 * 1024 * 1024 }, (err, stdout, stderr) =>
			resolve({ err, stdout: String(stdout), stderr: String(stderr) }),
		);
	});
}

async function recordWindow(args) {
	const pid = args.pid;
	const hwnd = args.window_id;
	const seconds = Math.min(10, Math.max(0.5, Number(args.seconds) || 3));
	const win = (await windowsOf(pid)).find((w) => w.window_id === hwnd);
	if (!win) return { error: `No window ${hwnd} belongs to pid ${pid}. Call list_windows for the ids.` };
	if (win.minimized) return { error: "That window is minimized, so it draws nothing. Restore it first (behind other windows is fine)." };
	const probe = await run("ffmpeg", ["-hide_banner", "-version"], 15000);
	if (probe.err) return { error: "Recording needs FFmpeg 8 or newer on PATH (for example: winget install Gyan.FFmpeg)." };
	const dir = mkdtempSync(join(tmpdir(), "mu-rec-"));
	const video = join(dir, "recording.mp4");
	const rec = await run(
		"ffmpeg",
		["-hide_banner", "-loglevel", "error", "-y", "-filter_complex",
			`gfxcapture=hwnd=${hwnd}:max_framerate=60:capture_cursor=0:width=-2:height=-2,hwdownload,format=bgra`,
			"-t", String(seconds), "-fps_mode", "passthrough", "-c:v", "libx264", "-pix_fmt", "yuv420p", video],
		(seconds + 30) * 1000,
	);
	if (rec.err) return { error: `Recording failed: ${(rec.stderr || rec.err.message).trim().split("\n").pop()}` };
	const probeFrames = await run("ffprobe", ["-v", "error", "-select_streams", "v:0", "-show_entries", "frame=pts_time", "-of", "csv=p=0", video], 30000);
	const times = probeFrames.stdout.split(/\r?\n/).map(Number).filter((t) => Number.isFinite(t)).sort((a, b) => a - b);
	const gaps = times.slice(1).map((t, i) => (t - times[i]) * 1000).sort((a, b) => a - b);
	const median = gaps.length ? gaps[Math.floor(gaps.length / 2)] : 0;
	const longest = gaps.length ? gaps[gaps.length - 1] : 0;
	const every = Math.max(1, Math.floor(times.length / 12));
	const sheet = join(dir, "frames.png");
	const tile = await run(
		"ffmpeg",
		["-hide_banner", "-loglevel", "error", "-y", "-i", video, "-vf", `select='not(mod(n\\,${every}))',scale=480:-2,tile=4x3:padding=4:color=gray`,
			"-fps_mode", "passthrough", "-frames:v", "1", sheet],
		60000,
	);
	const summary =
		`Recorded ${seconds}s of "${win.title}": ${times.length} frames (a frame arrives only when the window changes). ` +
		(gaps.length ? `Gaps between frames: median ${median.toFixed(1)} ms, longest ${longest.toFixed(1)} ms. ` : "") +
		`The picture shows every ${every === 1 ? "" : `${every}th `}frame in order, left to right, top to bottom. Video: ${video}`;
	const content = [{ type: "text", text: summary }];
	if (!tile.err) content.push({ type: "image", data: readFileSync(sheet).toString("base64"), mimeType: "image/png" });
	return { content };
}

async function onCall(msg) {
	const name = msg.params?.name;
	const args = msg.params?.arguments ?? {};
	if (!OFFERED.has(name)) return textResult(msg.id, `Mu does not offer the ${name} tool.`, true);
	const refused = await gate(name, args);
	if (refused) return textResult(msg.id, refused, true);
	if (name === "record_window") {
		const r = await recordWindow(args);
		return r.error ? textResult(msg.id, r.error, true) : send({ jsonrpc: "2.0", id: msg.id, result: { content: r.content } });
	}
	if (name === "get_window_state" && Number.isInteger(args.pid)) {
		rewrite.set(msg.id, (reply) => {
			const snap = payload(reply)?.snapshot_id;
			if (typeof snap === "string") snapshotTarget.set(snap, { pid: args.pid, windowId: Number.isInteger(args.window_id) ? args.window_id : null });
			return reply;
		});
	}
	if (name === "launch_app") {
		rewrite.set(msg.id, (reply) => {
			// The launch card covered what it opened: its windows (Store apps) or its process.
			const p = payload(reply);
			if (Number.isInteger(p?.pid)) {
				const wins = (p.windows ?? []).filter((w) => Number.isInteger(w.window_id));
				windowCache.delete(p.pid);
				for (const w of wins) approvedApps.add(`win:${w.window_id}`);
				// A Store app ("…!App") reports the shared frame host's pid: never approve all of it.
				if (!String(p.bundle_id ?? "").includes("!")) approvedApps.add(`pid:${p.pid}`);
			}
			return reply;
		});
	}
	toDriver({ ...msg, params: { ...msg.params, arguments: strip(args) } });
}

if (LIST_ONLY) {
	const ask = (id, method, params) =>
		new Promise((resolve) => {
			own.set(id, resolve);
			toDriver({ jsonrpc: "2.0", id, method, params });
		});
	await ask("mu-init", "initialize", { protocolVersion: "2024-11-05", capabilities: {}, clientInfo: { name: "mu", version: "1" } });
	toDriver({ jsonrpc: "2.0", method: "notifications/initialized" });
	const listed = await ask("mu-list", "tools/list", {});
	const tools = (listed.result?.tools ?? []).filter((t) => OFFERED.has(t.name));
	process.stdout.write(JSON.stringify([...tools, RECORD_TOOL]), () => {
		driver.removeAllListeners("exit");
		driver.kill();
		process.exit(0);
	});
} else lines(process.stdin, (msg) => {
	// Only the protocol keys: a progressToken belongs to the agent's own request.
	if (msg.params?._meta) agentMeta = Object.fromEntries(Object.entries(msg.params._meta).filter(([k]) => k.startsWith("io.modelcontextprotocol/")));
	if (msg.method === "tools/list") {
		rewrite.set(msg.id, (reply) => {
			const tools = (reply.result?.tools ?? []).filter((t) => OFFERED.has(t.name));
			return { ...reply, result: { ...reply.result, tools: [...tools, RECORD_TOOL] } };
		});
		toDriver(msg);
	} else if (msg.method === "tools/call") {
		onCall(msg).catch((e) => textResult(msg.id, `Mu's computer-use gate failed: ${e.message}`, true));
	} else {
		toDriver(msg);
	}
});
if (!LIST_ONLY) process.stdin.on("end", () => {
	driver.kill();
	process.exit(0);
});
