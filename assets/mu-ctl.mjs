#!/usr/bin/env node
/**
 * μ (Mu) Live Control CLI — lets any agent (Claude CLI, Gemini 4 agy, Codex CLI, Pi)
 * inspect and update Mu's live in-memory settings, subagent model chain, and saved templates
 * through Mu's authenticated loopback HTTP bridge without race-prone file edits.
 *
 * Usage:
 *   node mu-ctl.mjs --session <id> <action> ['<json-params>']
 *
 * Actions:
 *   state
 *   transcript           '{"from":0,"limit":20,"max_chars":4000,"query":"..."}'
 *   set_chain            '{"nodes":[...]}'
 *   add_stage            '{"preset":"scout"} | {"role":"Scout","model":"gemini-4-hydrogen",...}'
 *   update_stage         '{"match":"Diff Reviewer","trigger":"on_delegate","effort":"high",...}'
 *   remove_stage         '{"match":"Scout"}'
 *   save_template        '{"name":"J'\''s","set_default":true}'
 *   apply_template       '{"name":"Full Squad"}'
 *   delete_template      '{"name":"Old Template"}'
 *   set_default_template '{"name":"J'\''s"}'   (or '{"name":null}' to clear)
 *   update_settings      '{"global_max_workers":6,...}'
 *   ask_question         '{"question":"Which DB?","header":"Database","options":[{"label":"SQLite","description":"Zero setup","recommended":true},"Postgres"],"multi_select":false}'
 *                                               (an option can carry "picture":"C:/full/path.png": the pictures are shown in the
 *                                               card, on this PC and on the phone)
 *   ask_secret           '{"name":"STRIPE_KEY","why":"to test the checkout"}'
 *                                               (a hidden box for a key or password; you get back only that it was saved
 *                                               and how to use it by name. "replace":true asks again for one already saved)
 *   research             '{"question":"Which embedded DB fits us?","skip_plan":false,"depth":"standard","scope":"all","sites":["docs.rs"]}'
 *                                               (drafts a plan the user reviews; skip_plan sends the researchers straight out;
 *                                               depth: quick|standard|deep, scope: all|web|project)
 *   research_ask         '{"text":"Drop the pricing angle"}'   (changes the plan, answers the Lead, or asks about the finished report)
 *   research_start                              (starts the plan on screen)
 *   research_stop
 *   research_check                              (checks the finished report's links and key claims again)
 *   research_pdf                                (saves the finished report as a PDF beside its file)
 *   research_view                               (opens the Research view on screen)
 *   research_status                             (phase, plan, researchers, report path and sources)
 *   show_media           '{"files":["out/a.png","C:/x/film.mp4"],"caption":"before and after"}'
 *                                               (shows up to 12 local pictures/videos in the conversation; relative paths
 *                                               start at the session folder; png jpg webp gif bmp svg mp4 m4v mov webm mkv)
 *   dispatch_workers     '{"tasks":[{"id":"build","role":"Worker","task":"..."},{"role":"Worker","task":"...","after":["build"]}]}'
 *                                               (starts workers in the background, for a lead in Build mode; same fields as
 *                                               a mu_delegate block: id, after, report, max_minutes)
 *   stop_worker          '{"worker":"build"}'   (stops one running or waiting worker of this session: the id of its task,
 *                                               or its number)
 *   make_image           '{"prompt":"a flat orange cat icon","files":["ref.png"],"with":"gpt"}'
 *                                               (makes one picture with the user's GPT or Gemini plan and shows it in the
 *                                               conversation; files = up to 5 pictures to change or follow; with = gpt|gemini,
 *                                               left out: GPT, then Gemini; takes up to a few minutes)
 *   x_search             '{"query":"what people say about X","from":["handle"],"since":"2026-12-01","until":"2026-12-20"}'
 *                                               (what people post on X, with links, through the user's Grok sign-in; from,
 *                                               since and until are optional; takes up to a few minutes)
 *   suggest_task         '{"title":"Speed up search","why":"It reads every file twice","prompt":"full instructions"}'
 *                                               (a separate job for a session of its own: the user gets a card, and Start
 *                                               runs it in the same folder, listed under this session; nothing starts by itself)
 *   switch_folder        '{"folder":"C:/full/path"}'  (asks the user, with a card once the turn ends, to move this session there;
 *                                               if they accept, the agent is started again in that folder)
 *   offer_workers                               (for the Mu Design add-on in a setup without workers: once the turn ends, a card
 *                                               asks the user whether to add some, and the agent is started again)
 *   suggest_reply        '{"text":"Yes, build both"}'   (Tab-to-accept reply in Mu's empty composer)
 *   update_checklist     '{"steps":[{"title":"Inspect auth flow","status":"done"},{"title":"Fix token refresh","status":"in_progress"}]}'
 */

import * as fs from "node:fs";
import * as http from "node:http";
import * as os from "node:os";
import * as path from "node:path";
import { fileURLToPath } from "node:url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));

function configDir() {
	if (process.env.MU_CONFIG_DIR && process.env.MU_CONFIG_DIR.trim()) {
		return process.env.MU_CONFIG_DIR;
	}
	if (fs.existsSync(path.join(__dirname, "mu-browser-bridge.json"))) {
		return __dirname;
	}
	if (process.platform === "win32") {
		const appData = process.env.APPDATA || path.join(os.homedir(), "AppData", "Roaming");
		return path.join(appData, "mu", "mu", "config");
	}
	if (process.platform === "darwin") {
		return path.join(os.homedir(), "Library", "Application Support", "dev.mu.mu");
	}
	const xdg = process.env.XDG_CONFIG_HOME || path.join(os.homedir(), ".config");
	return path.join(xdg, "mu");
}

function loadBridge() {
	const p = path.join(configDir(), "mu-browser-bridge.json");
	if (!fs.existsSync(p)) {
		throw new Error(`Mu live bridge not found at ${p}. Ensure Mu is running.`);
	}
	return JSON.parse(fs.readFileSync(p, "utf8"));
}

function postJson(port, token, body, timeoutMs = 15000) {
	return new Promise((resolve, reject) => {
		const raw = Buffer.from(JSON.stringify(body), "utf8");
		const req = http.request(
			{
				hostname: "127.0.0.1",
				port,
				path: "/control",
				method: "POST",
				headers: {
					"Content-Type": "application/json",
					"Content-Length": raw.length,
					"X-Mu-Token": token,
				},
				timeout: timeoutMs,
			},
			(res) => {
				let out = "";
				res.setEncoding("utf8");
				res.on("data", (chunk) => (out += chunk));
				res.on("end", () => {
					try {
						resolve(JSON.parse(out));
					} catch {
						reject(new Error(`Invalid JSON response (${res.statusCode}): ${out.slice(0, 300)}`));
					}
				});
			},
		);
		req.on("error", reject);
		req.on("timeout", () => {
			req.destroy(new Error("Mu control request timed out"));
		});
		req.write(raw);
		req.end();
	});
}

async function main() {
	const args = process.argv.slice(2);
	let sessionId = "active";
	const rest = [];
	for (let i = 0; i < args.length; i++) {
		if (args[i] === "--session" && args[i + 1]) {
			sessionId = args[++i];
		} else {
			rest.push(args[i]);
		}
	}

	const action = (rest[0] || "state").trim();
	let params = {};
	if (rest.length > 1) {
		let rawParam = rest.slice(1).join(" ").trim();
		if (rawParam === "-") {
			rawParam = fs.readFileSync(0, "utf8").trim();
		}
		if (rawParam) {
			try {
				params = JSON.parse(rawParam);
			} catch (err) {
				console.error(JSON.stringify({ ok: false, error: `Invalid JSON params: ${err.message}` }));
				process.exit(1);
			}
		}
	}

	const bridge = loadBridge();
	const timeoutMs = action === "ask_question" || action === "ask_secret" ? 600000 : action === "make_image" ? 660000 : action === "x_search" ? 300000 : 15000;
	const result = await postJson(
		bridge.port,
		bridge.token,
		{
			kind: "mu_control",
			session_id: sessionId,
			action,
			params,
		},
		timeoutMs,
	);
	console.log(JSON.stringify(result, null, 2));
	if (!result.ok) {
		process.exit(1);
	}
}

main().catch((err) => {
	console.error(JSON.stringify({ ok: false, error: String(err?.message || err) }));
	process.exit(1);
});
