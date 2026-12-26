#!/usr/bin/env node
/**
 * Runs one command with secrets the user saved in mu, without showing their values.
 *
 * Usage:
 *   node mu-secret.mjs --session <id> NAME[,NAME2] -- '<command>'
 *
 * The values come from mu over its authenticated loopback bridge, are set as environment variables
 * for this command only, and are replaced by [NAME] in what it prints.
 */

import { spawn } from "node:child_process";
import * as fs from "node:fs";
import * as http from "node:http";
import * as os from "node:os";
import * as path from "node:path";
import { StringDecoder } from "node:string_decoder";
import { fileURLToPath } from "node:url";

function fail(message) {
	console.error(`mu-secret: ${message}`);
	process.exit(1);
}

function loadBridge() {
	const here = path.dirname(fileURLToPath(import.meta.url));
	const dir = process.env.MU_CONFIG_DIR?.trim() || here;
	const p = path.join(dir, "mu-browser-bridge.json");
	if (!fs.existsSync(p)) throw new Error("mu is not running");
	return JSON.parse(fs.readFileSync(p, "utf8"));
}

function ask(bridge, body) {
	return new Promise((resolve, reject) => {
		const raw = Buffer.from(JSON.stringify(body), "utf8");
		const req = http.request(
			{
				hostname: "127.0.0.1",
				port: bridge.port,
				path: "/control",
				method: "POST",
				headers: { "Content-Type": "application/json", "Content-Length": raw.length, "X-Mu-Token": bridge.token },
				timeout: 15000,
			},
			(res) => {
				let out = "";
				res.setEncoding("utf8");
				res.on("data", (chunk) => (out += chunk));
				res.on("end", () => {
					try {
						resolve(JSON.parse(out));
					} catch {
						// Never quote the answer: it may hold a value.
						reject(new Error(`mu gave an unreadable answer (${res.statusCode})`));
					}
				});
			},
		);
		req.on("error", reject);
		req.on("timeout", () => req.destroy(new Error("mu did not answer in time")));
		req.end(raw);
	});
}

/** Git Bash where there is one (not System32's bash, which is WSL), else PowerShell; sh elsewhere. */
function shell(command) {
	if (process.platform !== "win32") return ["/bin/sh", ["-c", command]];
	const roots = [process.env.ProgramFiles, process.env["ProgramFiles(x86)"], process.env.LOCALAPPDATA && path.join(process.env.LOCALAPPDATA, "Programs")]
		.filter(Boolean)
		.map((dir) => path.join(dir, "Git"));
	for (const dir of (process.env.PATH || "").split(path.delimiter)) {
		if (dir && fs.existsSync(path.join(dir, "git.exe"))) roots.push(path.dirname(dir), path.dirname(path.dirname(dir)));
	}
	const bash = roots.map((root) => path.join(root, "bin", "bash.exe")).find((p) => fs.existsSync(p));
	return bash ? [bash, ["-c", command]] : ["powershell.exe", ["-NoProfile", "-NonInteractive", "-Command", command]];
}

/** Passes text on with the values hidden, holding back an end that could be the start of one. */
function hider(hide, out) {
	const decoder = new StringDecoder("utf8");
	let held = "";
	const push = (text, last) => {
		held += text;
		for (const [value, shown] of hide) held = held.split(value).join(shown);
		let keep = 0;
		if (!last) {
			for (const [value] of hide) {
				for (let n = Math.min(value.length - 1, held.length); n > keep; n--) {
					if (held.endsWith(value.slice(0, n))) {
						keep = n;
						break;
					}
				}
			}
		}
		out.write(held.slice(0, held.length - keep));
		held = held.slice(held.length - keep);
	};
	return { data: (chunk) => push(decoder.write(chunk), false), end: () => push(decoder.end(), true) };
}

async function main() {
	const args = process.argv.slice(2);
	const split = args.indexOf("--");
	const before = split < 0 ? args : args.slice(0, split);
	const command = split < 0 ? "" : args.slice(split + 1).join(" ").trim();
	const at = before.indexOf("--session");
	const session = at < 0 ? "" : before.splice(at, 2)[1];
	const names = before.join(",").split(",").map((n) => n.trim()).filter(Boolean);
	if (!session || !names.length || !command) fail("use: node mu-secret.mjs --session <id> NAME[,NAME2] -- '<command>'");

	const reply = await ask(loadBridge(), { kind: "mu_secret", session_id: session, names });
	if (!reply.ok) fail(reply.error || "mu refused");

	const [file, argv] = shell(command);
	const child = spawn(file, argv, { env: { ...process.env, ...reply.env }, stdio: ["ignore", "pipe", "pipe"], windowsHide: true });
	const out = hider(reply.hide, process.stdout);
	const err = hider(reply.hide, process.stderr);
	child.stdout.on("data", out.data);
	child.stderr.on("data", err.data);
	child.on("error", (e) => fail(e.message));
	child.on("close", (code) => {
		out.end();
		err.end();
		process.exitCode = code ?? 1;
	});
}

main().catch((e) => fail(e?.message || e));
