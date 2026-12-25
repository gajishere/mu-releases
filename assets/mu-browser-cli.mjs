#!/usr/bin/env node
/**
 * μ (mu) Built-in Browser CLI Client
 *
 * Bridges any CLI agent (agy / Gemini 4, Claude CLI, Codex CLI) directly into
 * Mu's live Chromium CDP browser + Live View pane over loopback HTTP.
 */
import * as fs from "node:fs";
import * as http from "node:http";
import * as path from "node:path";
import { fileURLToPath } from "node:url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const bridgeFile = path.join(__dirname, "mu-browser-bridge.json");

function fail(msg) {
	console.error(JSON.stringify({ ok: false, error: msg }));
	process.exit(1);
}

if (!fs.existsSync(bridgeFile)) {
	fail("Mu browser bridge is not running. Make sure Mu is open with Built-in Browser enabled.");
}

let bridge;
try {
	bridge = JSON.parse(fs.readFileSync(bridgeFile, "utf8"));
} catch (err) {
	fail(`Failed to read Mu browser bridge config: ${err.message}`);
}

const rawArgs = process.argv.slice(2);
let sessionId = process.env.MU_SESSION_ID || "default";
let headed = process.env.MU_BROWSER_HEADED === "1";
let submit = false;
let fullPage = false;
const args = [];

for (let i = 0; i < rawArgs.length; i++) {
	const a = rawArgs[i];
	if (a === "--session" && i + 1 < rawArgs.length) {
		sessionId = rawArgs[++i];
	} else if (a === "--headed") {
		headed = true;
	} else if (a === "--headless") {
		headed = false;
	} else if (a === "--submit") {
		submit = true;
	} else if (a === "--full") {
		fullPage = true;
	} else {
		args.push(a);
	}
}

const action = (args[0] || "snapshot").toLowerCase();
let payload = { action, headed };

switch (action) {
	case "open":
	case "goto":
	case "navigate": {
		const url = args[1];
		if (!url) fail("Usage: mu-browser.mjs open <url>");
		payload = { action: "open", url, headed };
		break;
	}
	case "click": {
		if (args.length >= 3 && !Number.isNaN(Number(args[1])) && !Number.isNaN(Number(args[2]))) {
			payload = { action: "click", x: Number(args[1]), y: Number(args[2]), headed };
		} else {
			const selector = args.slice(1).join(" ").trim();
			if (!selector) fail("Usage: mu-browser.mjs click <css-selector-or-text> | <x> <y>");
			payload = { action: "click", selector, headed };
		}
		break;
	}
	case "type":
	case "fill": {
		const selector = args[1];
		const text = args.slice(2).join(" ");
		if (!selector) fail("Usage: mu-browser.mjs type <css-selector-or-placeholder> <text> [--submit]");
		payload = { action: "type", selector, text, submit, headed };
		break;
	}
	case "scroll": {
		const dy = Number(args[1] ?? 500);
		payload = { action: "scroll", deltaY: Number.isNaN(dy) ? 500 : dy, headed };
		break;
	}
	case "snapshot":
	case "screenshot": {
		payload = { action: "snapshot", fullPage, headed };
		break;
	}
	case "eval":
	case "js": {
		const script = args.slice(1).join(" ");
		if (!script) fail("Usage: mu-browser.mjs eval <javascript>");
		payload = { action: "eval", script, headed };
		break;
	}
	case "back":
	case "reload":
	case "close": {
		payload = { action, headed };
		break;
	}
	case "viewport":
	case "set_viewport": {
		const w = Number(args[1] ?? 1280);
		const h = Number(args[2] ?? 800);
		payload = { action: "set_viewport", width: w, height: h, headed };
		break;
	}
	case "json": {
		try {
			payload = JSON.parse(args.slice(1).join(" "));
		} catch (err) {
			fail(`Invalid JSON payload: ${err.message}`);
		}
		break;
	}
	default:
		fail(`Unknown action "${action}". Supported: open, click, type, scroll, snapshot, eval, back, reload, viewport, close, json`);
}

const body = JSON.stringify({ session_id: sessionId, payload });

const req = http.request(
	{
		hostname: "127.0.0.1",
		port: bridge.port,
		path: "/action",
		method: "POST",
		headers: {
			"Content-Type": "application/json",
			"Content-Length": Buffer.byteLength(body),
			"X-Mu-Token": bridge.token,
		},
		timeout: 50000,
	},
	(res) => {
		let data = "";
		res.on("data", (chunk) => (data += chunk));
		res.on("end", () => {
			process.stdout.write(data.trim() + "\n");
			try {
				const parsed = JSON.parse(data);
				if (!parsed.ok) process.exit(1);
			} catch {
				if (res.statusCode && res.statusCode >= 400) process.exit(1);
			}
		});
	},
);

req.on("error", (err) => fail(`Bridge request failed: ${err.message}`));
req.on("timeout", () => {
	req.destroy();
	fail("Bridge request timed out");
});
req.write(body);
req.end();
