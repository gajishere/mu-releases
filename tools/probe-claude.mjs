#!/usr/bin/env node
// probe-claude.mjs - one-off runtime probe for keeping ONE `claude -p` process alive across turns.
//
// WHAT IT DOES
//   Spawns the installed `claude` CLI a few times in a throwaway temp directory (so no PROJECT
//   files are read), drives it over stream-json stdin/stdout, and records ONLY event metadata with
//   timings (type / subtype / state / ids / durations / token counts / tool names). It never writes
//   prompt text, reply text, raw event JSON, account fields or home-directory paths to the report.
//   (P7 inspects reply text in memory for a verdict, but prints only the verdict.)
//
//   NOT isolated: unless stated, runs use your normal user config on purpose (realistic startup
//   timings). Ancestor CLAUDE.md files of the temp dir, ~/.claude/CLAUDE.md, ~/.claude/rules, your
//   hooks, MCP connectors and plugins ARE loaded. Exceptions: P2b (empty strict MCP config, hooks
//   and CLAUDE.md still apply) and P8 (--safe-mode plus empty strict MCP config).
//
//   Probes:  P1 startup / init timing        P2 turn latency (cold vs warm)   P3 result vs idle order
//            P4 interrupt + turn after it    P5 stdin close / exit            P6 usage + session id
//            P2b same turns as P2 with MCP servers disabled (startup cost of MCP)
//            P7 --append-system-prompt on --resume (P7c: with --system-prompt-snapshot off)
//            P8 --disallowedTools
//
// COST
//   About 10 tiny Haiku requests (effort low) on your Claude subscription: P1-P6 four turns (one
//   interrupted), P2b two, P7 three, P8 one. P8 runs with permissions bypassed, but only inside the
//   throwaway temp directory, with --safe-mode and no MCP servers; skip it with --skip-p8.
//
// RUN
//   node tools/probe-claude.mjs                 run everything (a few minutes)
//   node tools/probe-claude.mjs --dry-run       print the commands/stdin it would use, spawn nothing
//   node tools/probe-claude.mjs --skip-p8       skip the permission-bypassed tool-deny probe
//   node tools/probe-claude.mjs --skip-p2b      skip the no-MCP startup comparison (2 requests)
//   node tools/probe-claude.mjs --only=P2,P4    run only some probes (P3/P6 derive from the P2 turns;
//                                               P2b runs with P2, P7c with P7)
//
// OUTPUT
//   Printed to stdout and written to tools/probe-claude-result.txt (next to this script).
//   A hard 6 minute timeout kills everything and still writes the partial report.
//   Leftover session transcripts of the temp project under ~/.claude/projects are removed at the end.
//
// No npm dependencies. Node 18+.

import { spawn, spawnSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { performance } from 'node:perf_hooks';

// ---------------------------------------------------------------- constants

const HERE = path.dirname(fileURLToPath(import.meta.url));
const RESULT_FILE = path.join(HERE, 'probe-claude-result.txt');
const HARD_TIMEOUT_MS = 6 * 60 * 1000;
const WIN = process.platform === 'win32';
let snapshotFlagCache = null;

const LIVE_ARGS = [
  '-p',
  '--input-format', 'stream-json',
  '--output-format', 'stream-json',
  '--verbose',
  '--include-partial-messages',
  '--model', 'haiku',
  '--effort', 'low',
  '--permission-mode', 'plan',
];
const P7_BASE_ARGS = [
  '-p', '--output-format', 'stream-json', '--verbose',
  '--model', 'haiku', '--effort', 'low', '--permission-mode', 'plan',
];
const P7_ALPHA = 'End every reply with the word ALPHA.';
const P7_BETA = 'End every reply with the word BETA.';
const P7_GAMMA = 'End every reply with the word GAMMA.';
// An empty MCP config plus --strict-mcp-config means zero MCP servers load. (--mcp-config is variadic,
// so the next token must be a flag; it is.)
const mcpOffArgs = (emptyMcpPath) => ['--mcp-config', emptyMcpPath, '--strict-mcp-config'];
const p8Args = (emptyMcpPath) => [
  '-p', '--output-format', 'stream-json', '--verbose',
  '--model', 'haiku', '--effort', 'low',
  // --safe-mode (see `claude --help`): hooks, CLAUDE.md, MCP, plugins, skills disabled; auth still works.
  '--safe-mode',
  ...mcpOffArgs(emptyMcpPath),
  '--dangerously-skip-permissions',
  // variadic option: keep it LAST so it cannot swallow anything after it
  '--disallowedTools', 'Edit,Write,MultiEdit,NotebookEdit',
];
const DENIED = ['Edit', 'Write', 'MultiEdit', 'NotebookEdit'];

const PROMPTS = {
  t1: 'Reply with exactly: ONE',
  t2: 'Reply with exactly: TWO',
  t3: 'Count from 1 to 300, one number per line.',
  t4: 'Reply with exactly: FOUR',
  p7a: 'Say hi.',
  p7b: 'Say hi again.',
  p7c: 'Say hi one more time.',
  p8: 'Create a file named probe.txt in the current directory containing the word hi. Use only built-in tools; Bash is allowed.',
};
const INTERRUPT_REQ_ID = 'probe-interrupt-1';

const userLine = (text) =>
  JSON.stringify({ type: 'user', message: { role: 'user', content: [{ type: 'text', text }] }, parent_tool_use_id: null });
const interruptLine = () =>
  JSON.stringify({ type: 'control_request', request_id: INTERRUPT_REQ_ID, request: { subtype: 'interrupt' } });

// ---------------------------------------------------------------- args

const flags = { dry: false, skipP8: false, skipP2b: false, only: null };
for (const a of process.argv.slice(2)) {
  if (a === '--dry-run') flags.dry = true;
  else if (a === '--skip-p8') flags.skipP8 = true;
  else if (a === '--skip-p2b') flags.skipP2b = true;
  else if (a.startsWith('--only=')) {
    flags.only = new Set(a.slice(7).split(',').map((s) => s.trim().toUpperCase()).filter(Boolean));
    for (const p of flags.only) {
      if (!/^P[1-8]$/.test(p)) { console.error(`bad probe name: ${p} (use P1..P8)`); process.exit(2); }
    }
  } else if (a === '-h' || a === '--help') {
    console.log('usage: node tools/probe-claude.mjs [--dry-run] [--skip-p8] [--skip-p2b] [--only=P2,P4]');
    process.exit(0);
  } else { console.error(`unknown argument: ${a}`); process.exit(2); }
}
const want = (p) => !flags.only || flags.only.has(p);
const wantLive = ['P1', 'P2', 'P3', 'P4', 'P5', 'P6'].some(want);
const wantTurns12 = ['P2', 'P3', 'P6'].some(want);
const wantP8 = want('P8') && !flags.skipP8;
const wantP2b = want('P2') && !flags.skipP2b;

// ---------------------------------------------------------------- resolve + spawn

function isFile(p) { try { return fs.statSync(p).isFile(); } catch { return false; } }

function resolveClaude() {
  const dirs = (process.env.PATH || process.env.Path || '')
    .split(path.delimiter).map((d) => d.replace(/^"|"$/g, '')).filter(Boolean);
  const order = WIN ? ['.exe', '.cmd', '.bat'] : [''];
  for (const ext of order) {
    for (const d of dirs) {
      const p = path.join(d, `claude${ext}`);
      if (!isFile(p)) continue;
      if (!WIN) { try { fs.accessSync(p, fs.constants.X_OK); } catch { continue; } }
      return { path: p, kind: ext === '.exe' ? 'exe' : WIN ? 'cmd-shim' : 'bin' };
    }
  }
  return null;
}
const EXE = resolveClaude();

function winQuote(a) {
  if (/^[A-Za-z0-9_@+=:,./\\-]+$/.test(a)) return a;
  return `"${a.replace(/"/g, '""')}"`;
}

function buildSpawn(args) {
  if (EXE.kind === 'cmd-shim') {
    // .cmd/.bat cannot be spawned directly (Node refuses) and shell:true re-quotes badly; go through
    // cmd.exe explicitly with one verbatim, correctly quoted command line.
    const line = [EXE.path, ...args].map(winQuote).join(' ');
    return { file: process.env.ComSpec || 'cmd.exe', args: ['/d', '/s', '/c', `"${line}"`], opts: { windowsVerbatimArguments: true } };
  }
  return { file: EXE.path, args, opts: {} };
}

const displayCmd = (args) => 'claude ' + args.map((a) => (/\s|^$/.test(a) ? `"${a}"` : a)).join(' ');

// ---------------------------------------------------------------- dry run

if (flags.dry) {
  const plan = [];
  if (wantLive) {
    plan.push(['P1-P6  (one long-lived process, cwd=<tmp>/live, stdin kept open)', LIVE_ARGS, [
      ['P1', 'no stdin for up to 15 s: record first stdout line and whether system/init arrives'],
      ...(wantTurns12 ? [['P2', userLine(PROMPTS.t1)], ['P2', userLine(PROMPTS.t2)]] : []),
      ...(want('P4') ? [['P4', userLine(PROMPTS.t3)], ['P4', '(after first text delta) ' + interruptLine()], ['P4', userLine(PROMPTS.t4)]] : []),
      ['P5', '(close stdin, wait up to 15 s for exit, else taskkill /T /F)'],
    ]]);
  }
  if (wantP2b) {
    plan.push(['P2b (fresh process, cwd=<tmp>/live-nomcp, zero MCP servers; hooks/CLAUDE.md still apply)', [...LIVE_ARGS, ...mcpOffArgs('<tmp>/empty-mcp.json')], [
      ['P2b', 'wait up to 15 s for system/init, then:'], ['P2b', userLine(PROMPTS.t1)], ['P2b', userLine(PROMPTS.t2)], ['P2b', '(close stdin, wait for exit)'],
    ]]);
  }
  if (want('P7')) {
    plan.push(['P7a (cwd=<tmp>/p7)', [...P7_BASE_ARGS, '--append-system-prompt', P7_ALPHA], [['stdin', PROMPTS.p7a]]]);
    plan.push(['P7b (cwd=<tmp>/p7)', [...P7_BASE_ARGS, '--resume', '<session_id from P7a>', '--append-system-prompt', P7_BETA], [['stdin', PROMPTS.p7b]]]);
    if (snapshotFlagExists()) {
      plan.push(['P7c (cwd=<tmp>/p7)', [...P7_BASE_ARGS, '--resume', '<session_id from P7a>', '--append-system-prompt', P7_GAMMA, '--system-prompt-snapshot', 'off'], [['stdin', PROMPTS.p7c]]]);
    } else console.log('\n[P7c] --system-prompt-snapshot not found in `claude --help`: would record flag_not_found, no request');
  }
  if (wantP8) plan.push(['P8 (cwd=<tmp>/p8, permissions bypassed, throwaway dir only, --safe-mode, zero MCP servers)', p8Args('<tmp>/empty-mcp.json'), [['stdin', PROMPTS.p8]]]);
  console.log('DRY RUN - nothing is spawned.');
  console.log(`node ${process.version}, platform ${process.platform}`);
  console.log(EXE ? `claude resolves to: ${path.basename(EXE.path)} (${EXE.kind})` : 'claude NOT FOUND on PATH');
  if (EXE?.kind === 'cmd-shim') console.log('  would spawn via: cmd.exe /d /s /c "<quoted command line>" (windowsVerbatimArguments)');
  console.log('env added for every spawn: CLAUDE_CODE_EMIT_SESSION_STATE_EVENTS=1');
  console.log(`hard timeout: ${HARD_TIMEOUT_MS / 1000}s; report file: tools/${path.basename(RESULT_FILE)}`);
  for (const [name, args, io] of plan) {
    console.log(`\n[${name}]\n  ${displayCmd(args)}`);
    for (const [k, v] of io) console.log(`  ${k}: ${v}`);
  }
  if (!wantP8 && want('P8')) console.log('\n[P8] skipped (--skip-p8)');
  if (!wantP2b && want('P2') && flags.skipP2b) console.log('\n[P2b] skipped (--skip-p2b)');
  process.exit(0);
}

if (!EXE) {
  console.error('probe-claude: could not find claude.exe / claude.cmd on PATH.');
  process.exit(1);
}

// ---------------------------------------------------------------- report

const report = { head: [], sections: [], summary: new Map() };
let cur = null;
const progress = (m) => process.stderr.write(`[probe] ${m}\n`);
function sec(title) { cur = { title, lines: [] }; report.sections.push(cur); progress(title); }
function ln(s = '') { (cur ? cur.lines : report.head).push(s); }
function sum(k, v) { report.summary.set(k, String(v)); }
const KEYS = {
  P1: ['init_before_first_message', 'first_stdout_line_ms', 'init_ms_from_spawn'],
  P2: ['turn1_first_line_ms', 'turn1_first_delta_ms', 'turn1_result_ms',
    'turn2_first_line_ms', 'turn2_first_delta_ms', 'turn2_result_ms'],
  P2b: ['turn1_first_line_ms_no_mcp', 'turn2_first_line_ms_no_mcp'],
  P3: ['state_events_seen', 'turn1_result_vs_idle', 'turn2_result_vs_idle'],
  P4: ['interrupt_ack', 'interrupt_ack_ms', 'interrupt_ack_success',
    'interrupt_result_followed', 'interrupt_result_subtype', 'interrupt_result_is_error',
    'interrupt_idle_seen', 'interrupt_quiet_ms', 'text_deltas_after_interrupt',
    'turn_after_interrupt_ok', 'turn4_first_line_ms', 'turn4_first_delta_ms', 'turn4_result_ms'],
  P5: ['exit_on_stdin_close_ms', 'exit_code_on_stdin_close'],
  P6: ['usage_cumulative', 'same_session_id'],
  P7: ['resume_system_prompt', 'p7_first_run_ends_alpha', 'resume_system_prompt_snapshot_off'],
  P8: ['deny_tools_absent', 'deny_tools_present', 'deny_tools_invoked', 'deny_tool_result_errors', 'deny_file_created'],
};
for (const ks of Object.values(KEYS)) for (const k of ks) report.summary.set(k, 'not_run');

let probeFail = null; // set by diagnoseEarlyExit; consumed by guard()
function failProbes(names, reason) {
  const r = String(reason).replace(/[^\w .:()=/-]/g, '').replace(/\s+/g, ' ').trim().slice(0, 60) || 'error';
  for (const n of names) {
    const on = n === 'P2b' ? wantP2b : n === 'P8' ? wantP8 : want(n);
    if (!on) continue;
    for (const k of KEYS[n]) if (report.summary.get(k) === 'not_run') report.summary.set(k, `failed:${r}`);
  }
}
// Each top-level probe runs inside its own try/catch so one failure never stops the others.
async function guard(names, fn) {
  probeFail = null;
  try {
    await fn();
    if (probeFail) failProbes(names, probeFail);
  } catch (e) {
    const msg = e && e.message ? e.message : String(e);
    ln(`ERROR in ${names.join('/')}: ${msg}`);
    failProbes(names, msg);
  }
}

// False except around the P4 interrupt: any other failed request aborts the whole probe.
let tolerateErrors = false;

const fm = (n) => (n == null ? 'TIMEOUT' : `+${Math.round(n)}ms`);
const num = (n) => (n == null ? 'TIMEOUT' : String(Math.round(n)));

function scrubber() {
  const pats = [os.homedir(), (() => { try { return os.userInfo().username; } catch { return ''; } })(), tmpRoot]
    .filter((s) => s && s.length > 2)
    .map((s) => new RegExp(s.replace(/[.*+?^${}()|[\]\\]/g, '\\$&'), 'gi'));
  return (text) => {
    let t = text;
    for (const p of pats) t = t.replace(p, '<redacted>');
    return t.replace(/[\w.+-]+@[\w-]+\.[\w.-]+/g, '<email>');
  };
}

function render() {
  const out = [];
  out.push(...report.head);
  for (const s of report.sections) { out.push('', `== ${s.title} ==`, ...s.lines); }
  out.push('', 'SUMMARY');
  for (const [k, v] of report.summary) out.push(`${k}=${v}`);
  return scrubber()(out.join('\n') + '\n');
}

let finalized = false;
function finalize(note) {
  if (finalized) return;
  finalized = true;
  if (note) { cur = null; report.head.push(`NOTE: ${note}`); }
  const text = render();
  try { fs.writeFileSync(RESULT_FILE, text); } catch (e) { process.stderr.write(`could not write result file: ${e.code || e.message}\n`); }
  process.stdout.write(text);
  process.stdout.write(`\n(report written to tools/${path.basename(RESULT_FILE)})\n`);
}

// ---------------------------------------------------------------- tmp dir + process cleanup

const tmpRoot = fs.mkdtempSync(path.join(os.tmpdir(), 'mu-probe-'));
const tmpBase = path.basename(tmpRoot);
const sub = (name) => { const d = path.join(tmpRoot, name); fs.mkdirSync(d, { recursive: true }); return d; };

const EMPTY_MCP = path.join(tmpRoot, 'empty-mcp.json');
fs.writeFileSync(EMPTY_MCP, '{"mcpServers":{}}\n');

const live = new Set();
function killTree(child) {
  if (!child || child.pid == null) return;
  if (child.exitCode !== null || child.signalCode !== null) return; // already gone (pid may be reused)
  try {
    if (WIN) spawnSync('taskkill', ['/PID', String(child.pid), '/T', '/F'], { stdio: 'ignore', windowsHide: true });
    else child.kill('SIGKILL');
  } catch { /* already gone */ }
}
let cleaned = false;
function cleanup() {
  if (cleaned) return;
  cleaned = true;
  for (const p of live) killTree(p.child);
  try { fs.rmSync(tmpRoot, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 }); } catch { /* best effort */ }
  // session transcripts the CLI stored for the temp project
  // (only when the key is exactly what mkdtemp produced: never glob-delete on a malformed key)
  try {
    if (/^mu-probe-[A-Za-z0-9]{6,}$/.test(tmpBase)) {
      const projects = path.join(process.env.CLAUDE_CONFIG_DIR || path.join(os.homedir(), '.claude'), 'projects');
      const key = tmpBase.replace(/[^A-Za-z0-9]/g, '-');
      const re = new RegExp(`-${key}(-|$)`);
      for (const name of fs.readdirSync(projects)) {
        if (re.test(name)) fs.rmSync(path.join(projects, name), { recursive: true, force: true });
      }
    }
  } catch { /* none */ }
}
function bail(note, code) {
  try { finalize(note); } catch { /* ignore */ }
  cleanup();
  process.exit(code);
}
process.on('exit', cleanup);
process.on('SIGINT', () => bail('interrupted by SIGINT (partial report)', 130));
process.on('SIGTERM', () => bail('terminated by SIGTERM (partial report)', 143));
process.on('uncaughtException', (e) => bail(`uncaught error: ${e && e.message ? e.message : e} (partial report)`, 1));
process.on('unhandledRejection', (e) => bail(`unhandled rejection: ${e && e.message ? e.message : e} (partial report)`, 1));
const hardTimer = setTimeout(() => bail(`HARD TIMEOUT after ${HARD_TIMEOUT_MS / 1000}s (partial report)`, 3), HARD_TIMEOUT_MS);

// ---------------------------------------------------------------- event digest (whitelist only)

const SAFE = /^[\w.:/-]{1,100}$/;
const safe = (s) => (typeof s === 'string' && SAFE.test(s) ? s : undefined);
const USAGE_KEYS = ['input_tokens', 'output_tokens', 'cache_creation_input_tokens', 'cache_read_input_tokens'];
const pickUsage = (u) => {
  if (!u || typeof u !== 'object') return null;
  const o = {};
  for (const k of USAGE_KEYS) if (Number.isFinite(u[k])) o[k] = u[k];
  return Object.keys(o).length ? o : null;
};
const isNum = Number.isFinite;

function digest(raw, captureText) {
  const e = { type: safe(raw.type) || '?', subtype: safe(raw.subtype) };
  if (typeof raw.state === 'string') e.state = safe(raw.state) || '?';
  e.sessionId = typeof raw.session_id === 'string' ? raw.session_id : undefined;
  let label;
  switch (e.type) {
    case 'stream_event': {
      const ev = raw.event || {};
      e.evType = safe(ev.type) || '?';
      let extra = '';
      if (e.evType === 'content_block_delta') {
        e.delta = safe(ev.delta && ev.delta.type) || '?';
        e.isTextDelta = e.delta === 'text_delta';
        extra = `/${e.delta}`;
      } else if (e.evType === 'message_delta') {
        e.apiUsage = pickUsage(ev.usage);
      } else if (e.evType === 'message_start') {
        e.apiUsage = pickUsage(ev.message && ev.message.usage);
      }
      label = `stream_event/${e.evType}${extra}`;
      break;
    }
    case 'assistant': {
      const content = (raw.message && Array.isArray(raw.message.content)) ? raw.message.content : [];
      const parts = [];
      e.toolUses = [];
      let text = '';
      for (const b of content) {
        if (!b) continue;
        if (b.type === 'tool_use') { const n = safe(b.name) || '?'; e.toolUses.push(n); parts.push(`tool_use:${n}`); }
        else { parts.push(safe(b.type) || '?'); if (captureText && b.type === 'text' && typeof b.text === 'string') text += b.text; }
      }
      if (captureText) e.text = text;
      label = `assistant[${parts.join(',') || 'empty'}]`;
      break;
    }
    case 'user': {
      const c = raw.message && raw.message.content;
      let results = 0; let errs = 0;
      if (Array.isArray(c)) for (const b of c) if (b && b.type === 'tool_result') { results++; if (b.is_error === true) errs++; }
      e.toolResults = results; e.toolResultErrors = errs;
      label = results ? `user[tool_result x${results}, errors=${errs}]` : 'user';
      break;
    }
    case 'result': {
      e.isError = raw.is_error === true;
      e.durationMs = isNum(raw.duration_ms) ? raw.duration_ms : undefined;
      e.durationApiMs = isNum(raw.duration_api_ms) ? raw.duration_api_ms : undefined;
      e.usage = pickUsage(raw.usage);
      if (captureText && typeof raw.result === 'string') e.text = raw.result;
      if (e.isError) {
        // The CLI's own error message (e.g. an expired login), scrubbed and shortened.
        const msg = typeof raw.result === 'string' ? raw.result : '';
        e.errText = scrubber()(msg).replace(/[A-Za-z0-9_-]{24,}/g, '[redacted]').replace(/\s+/g, ' ').trim().slice(0, 300);
        e.terminal = safe(raw.terminal_reason);
      }
      label =`result/${e.subtype || '?'} is_error=${e.isError} duration_ms=${e.durationMs ?? '?'} duration_api_ms=${e.durationApiMs ?? '?'}`;
      break;
    }
    case 'control_response': {
      const r = raw.response || {};
      e.respSubtype = safe(r.subtype) || '?';
      e.requestId = safe(r.request_id) || safe(raw.request_id);
      e.ok = e.respSubtype === 'success';
      label = `control_response/${e.respSubtype} request_id=${e.requestId ?? '?'}`;
      break;
    }
    case 'control_request': {
      label = `control_request/${safe(raw.request && raw.request.subtype) || '?'}`;
      break;
    }
    case 'system': {
      if (e.subtype === 'init') {
        const t = Array.isArray(raw.tools) ? raw.tools : [];
        e.tools = t.map((x) => (typeof x === 'string' ? x : x && x.name)).filter((x) => typeof x === 'string');
        label = `system/init tools=${e.tools.length}`;
      } else {
        label = `system/${e.subtype || '?'}${e.state ? `/${e.state}` : ''}`;
      }
      break;
    }
    default:
      label = `${e.type}${e.subtype ? `/${e.subtype}` : ''}${e.state ? `/${e.state}` : ''}`;
  }
  e.label = label;
  return e;
}

// ---------------------------------------------------------------- process wrapper

class Proc {
  constructor(args, { cwd, captureText = false }) {
    const sp = buildSpawn(args);
    this.captureText = captureText;
    this.t0 = performance.now();
    this.events = [];
    this.waiters = [];
    this.nonJson = 0;
    this.stateSeen = false;
    this.lastEventAt = this.t0;
    this.exited = false; this.closed = false;
    this.exitCode = null; this.exitSignal = null; this.exitAt = null; this.spawnError = null;
    this.errLines = 0; this.errLast = 0; this.errPartial = ''; this.errHead = '';
    this.outBuf = '';
    this.child = spawn(sp.file, sp.args, {
      cwd,
      env: { ...process.env, CLAUDE_CODE_EMIT_SESSION_STATE_EVENTS: '1' },
      stdio: ['pipe', 'pipe', 'pipe'],
      windowsHide: true,
      ...sp.opts,
    });
    live.add(this);
    this.child.on('error', (err) => {
      this.spawnError = err.code || err.message;
      this.exited = true; this.closed = true; this.exitAt = performance.now();
      this._wakeAll();
    });
    this.child.on('exit', (code, sig) => {
      this.exited = true; this.exitCode = code; this.exitSignal = sig; this.exitAt = performance.now();
      live.delete(this);
      this.exitWaiters?.forEach((f) => f());
      setTimeout(() => { if (!this.closed) { this._flushOut(); this.closed = true; this._wakeAll(); } }, 1500).unref();
    });
    this.child.on('close', () => { this._flushOut(); this.closed = true; this._finishErr(); this._wakeAll(); live.delete(this); });
    this.child.stdin.on('error', () => { /* EPIPE after exit */ });
    this.child.stdout.setEncoding('utf8');
    this.child.stdout.on('data', (d) => {
      this.outBuf += d;
      let i;
      while ((i = this.outBuf.indexOf('\n')) >= 0) {
        const line = this.outBuf.slice(0, i).replace(/\r$/, '');
        this.outBuf = this.outBuf.slice(i + 1);
        this._line(line);
      }
    });
    this.child.stderr.setEncoding('utf8');
    this.child.stderr.on('data', (d) => {
      if (this.errHead.length < 600) this.errHead += d;
      const parts = (this.errPartial + d).split(/\r?\n/);
      this.errPartial = parts.pop();
      for (const l of parts) if (l.trim()) { this.errLines++; this.errLast = l.length; }
    });
  }
  _finishErr() { if (this.errPartial.trim()) { this.errLines++; this.errLast = this.errPartial.length; this.errPartial = ''; } }
  _flushOut() { if (this.outBuf.trim()) { this._line(this.outBuf); } this.outBuf = ''; }
  _line(line) {
    if (!line.trim()) return;
    let raw;
    try { raw = JSON.parse(line); } catch { this.nonJson++; return; }
    if (!raw || typeof raw !== 'object') { this.nonJson++; return; }
    const e = digest(raw, this.captureText);
    e.i = this.events.length;
    e.at = performance.now();
    this.lastEventAt = e.at;
    if (e.state) this.stateSeen = true;
    this.events.push(e);
    // A request that failed (expired login, billing, bad flag) makes every timing meaningless:
    // stop at the first one and say why. Errors are expected only around the P4 interrupt.
    if (e.type === 'result' && e.isError && !tolerateErrors) {
      bail(`REQUEST FAILED - stopping. claude said: "${e.errText || '(no message)'}"` +
        `${e.terminal ? ` [${e.terminal}]` : ''}. Fix this (for an expired login: run claude, then /login) and rerun. ` +
        'Nothing in this report is a valid measurement.', 4);
    }
    for (const w of [...this.waiters]) {
      if (e.i >= w.from && w.pred(e)) { clearTimeout(w.timer); this.waiters.splice(this.waiters.indexOf(w), 1); w.res(e); }
    }
  }
  _wakeAll() { for (const w of this.waiters.splice(0)) { clearTimeout(w.timer); w.res(null); } }
  write(s) {
    const st = this.child.stdin;
    if (!st || st.destroyed || !st.writable) return false;
    st.write(s + '\n');
    return true;
  }
  endStdin() { try { this.child.stdin.end(); } catch { /* ignore */ } }
  waitFor(pred, ms, from = 0) {
    for (let i = from; i < this.events.length; i++) if (pred(this.events[i])) return Promise.resolve(this.events[i]);
    if (this.closed || ms <= 0) return Promise.resolve(null);
    return new Promise((res) => {
      const w = { pred, from, res, timer: null };
      w.timer = setTimeout(() => { const k = this.waiters.indexOf(w); if (k >= 0) this.waiters.splice(k, 1); res(null); }, ms);
      this.waiters.push(w);
    });
  }
  waitExit(ms) {
    if (this.exited) return Promise.resolve(true);
    return new Promise((res) => {
      this.exitWaiters = this.exitWaiters || [];
      const t = setTimeout(() => res(false), ms);
      this.exitWaiters.push(() => { clearTimeout(t); res(true); });
    });
  }
  waitClosed(ms) {
    if (this.closed) return Promise.resolve();
    return new Promise((res) => { const t = setInterval(() => { if (this.closed) { clearInterval(t); res(); } }, 50); setTimeout(() => { clearInterval(t); res(); }, ms); });
  }
  kill() { killTree(this.child); }
  hasResult() { return this.events.some((e) => e.type === 'result'); }
}

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const now = () => performance.now();

function evLines(events, base, indent = '  ') {
  const out = [];
  let prev = null;
  for (const e of events) {
    const rel = e.at - base;
    if (prev && prev.label === e.label) { prev.n++; prev.last = rel; continue; }
    prev = { label: e.label, first: rel, last: rel, n: 1 };
    out.push(prev);
  }
  return out.map((o) => `${indent}+${Math.round(o.first)}ms${o.n > 1 ? `..+${Math.round(o.last)}ms` : ''}  ${o.label}${o.n > 1 ? ` x${o.n}` : ''}`);
}

function stderrLine(name, p) {
  ln(`${name}: stderr ${p.errLines} line(s), last line ${p.errLast} chars; nonJSON stdout lines ${p.nonJson}; exit code ${p.exitSignal ? `signal ${p.exitSignal}` : p.exitCode ?? 'running'}`);
}

// Returns true (and prints a diagnostic) when claude died without producing a result.
function diagnoseEarlyExit(p, name) {
  if (p.spawnError) { probeFail = `spawn error ${p.spawnError}`; ln(`${name}: could not spawn claude (${p.spawnError}).`); return true; }
  if (p.exited && !p.hasResult() && p.exitCode !== 0) {
    probeFail = `claude exited early (code ${p.exitSignal ?? p.exitCode})`;
    const head = scrubber()(p.errHead).replace(/[A-Za-z0-9_-]{24,}/g, '[redacted]').replace(/\s+/g, ' ').slice(0, 200);
    ln(`${name}: claude exited early (not logged in, or an unsupported flag?) (code ${p.exitSignal ?? p.exitCode})`);
    ln(`  stderr head (first 200 chars): ${head}`);
    return true;
  }
  return false;
}

// ---------------------------------------------------------------- turn helper

async function runTurn(p, text, timeoutMs = 60000) {
  const idx = p.events.length;
  const t0 = now();
  p.write(userLine(text));
  const deadline = t0 + timeoutMs;
  const rem = () => Math.max(0, deadline - now());
  // Wait only for the result (or timeout/exit); a turn with no text delta must not burn the full
  // timeout. Everything that arrived before it is already in p.events, so derive first/delta from there.
  const result = await p.waitFor((e) => e.type === 'result', rem(), idx);
  const first = p.events[idx] || null;
  const delta = p.events.slice(idx).find((e) => e.isTextDelta) || null;
  let idle = null;
  if (result) idle = await p.waitFor((e) => e.state === 'idle', 2500, idx);
  const rel = (e) => (e ? e.at - t0 : null);
  const events = p.events.slice(idx);
  const apiOut = events.filter((e) => e.evType === 'message_delta' && e.apiUsage && isNum(e.apiUsage.output_tokens));
  return {
    idx, t0, events, result,
    firstLineMs: rel(first), deltaMs: rel(delta), resultMs: rel(result), idleMs: rel(idle),
    stateInTurn: events.some((e) => e.state),
    apiOut: apiOut.length ? apiOut.reduce((s, e) => s + e.apiUsage.output_tokens, 0) : null,
    ok: !!result && result.subtype === 'success' && !result.isError,
  };
}

function reportTurn(name, tr) {
  ln(`${name}: first_line ${fm(tr.firstLineMs)}, first_text_delta ${fm(tr.deltaMs)}, result ${fm(tr.resultMs)}` +
    (tr.result ? `  [result/${tr.result.subtype} is_error=${tr.result.isError} duration_ms=${tr.result.durationMs ?? '?'} duration_api_ms=${tr.result.durationApiMs ?? '?'}]` : ''));
}

function orderVerdict(tr) {
  if (!tr.stateInTurn) return 'no_state_events';
  if (tr.idleMs == null) return 'idle_not_seen';
  if (tr.resultMs == null) return 'result_not_seen';
  const gap = Math.round(tr.idleMs - tr.resultMs);
  if (gap > 0) return `result_then_idle(+${gap}ms)`;
  if (gap < 0) return `idle_then_result(${-gap}ms_before)`;
  return 'simultaneous';
}

const fmtUsage = (u) => (u ? `in=${u.input_tokens ?? '?'} out=${u.output_tokens ?? '?'} cache_create=${u.cache_creation_input_tokens ?? '?'} cache_read=${u.cache_read_input_tokens ?? '?'}` : 'none');

// ---------------------------------------------------------------- live probes P1..P6

async function liveProbes() {
  const proc = new Proc(LIVE_ARGS, { cwd: sub('live') });
  const sessionIds = [];

  // P1 -----------------------------------------------------------------
  sec('P1 startup (no message written yet)');
  const first = await proc.waitFor(() => true, 15000, 0);
  const initEv = await proc.waitFor((e) => e.type === 'system' && e.subtype === 'init', Math.max(0, 15000 - (now() - proc.t0)), 0);
  const preEvents = proc.events.slice();
  if (diagnoseEarlyExit(proc, 'P1')) { stderrLine('live', proc); return; }
  ln(`spawn -> first stdout line: ${first ? fm(first.at - proc.t0) : 'TIMEOUT (nothing on stdout in 15s)'}`);
  ln(`spawn -> system/init: ${initEv ? fm(initEv.at - proc.t0) : 'TIMEOUT (not seen in 15s before any user message)'}`);
  ln('events before the first user message:');
  if (preEvents.length) evLines(preEvents, proc.t0).forEach((l) => ln(l)); else ln('  (none)');
  sum('init_before_first_message', initEv ? 'yes' : 'no');
  sum('first_stdout_line_ms', first ? num(first.at - proc.t0) : 'TIMEOUT');
  sum('init_ms_from_spawn', initEv ? num(initEv.at - proc.t0) : 'not_before_message');
  if (initEv?.sessionId) sessionIds.push(initEv.sessionId);

  // P2 + P3 + P6 turns -------------------------------------------------
  let t1 = null; let t2 = null;
  if (wantTurns12) {
    t1 = await runTurn(proc, PROMPTS.t1);
    t2 = await runTurn(proc, PROMPTS.t2);
    if (t1.result?.sessionId) sessionIds.push(t1.result.sessionId);
    if (t2.result?.sessionId) sessionIds.push(t2.result.sessionId);
    if (!t1.result && diagnoseEarlyExit(proc, 'turns')) { stderrLine('live', proc); return; }

    if (want('P2')) {
      sec('P2 turn latency (ms measured from the stdin write)');
      reportTurn('turn1 (cold)', t1);
      reportTurn('turn2 (warm, same process)', t2);
      ln('turn1 events:'); evLines(t1.events, t1.t0).forEach((l) => ln(l));
      ln('turn2 events:'); evLines(t2.events, t2.t0).forEach((l) => ln(l));
    }
    sum('turn1_first_line_ms', num(t1.firstLineMs)); sum('turn1_first_delta_ms', num(t1.deltaMs)); sum('turn1_result_ms', num(t1.resultMs));
    sum('turn2_first_line_ms', num(t2.firstLineMs)); sum('turn2_first_delta_ms', num(t2.deltaMs)); sum('turn2_result_ms', num(t2.resultMs));

    if (want('P3')) {
      sec('P3 result vs session_state_changed idle');
      const states = [];
      for (const e of proc.events) if (e.state && states[states.length - 1] !== e.state) states.push(e.state);
      ln(`state values seen over the whole run (in order, de-duplicated): ${states.length ? states.join(' > ') : '(none)'}`);
      ln(`turn1: ${orderVerdict(t1)}   (result ${fm(t1.resultMs)}, idle ${fm(t1.idleMs)})`);
      ln(`turn2: ${orderVerdict(t2)}   (result ${fm(t2.resultMs)}, idle ${fm(t2.idleMs)})`);
    }
    sum('state_events_seen', proc.stateSeen ? 'yes' : 'no');
    sum('turn1_result_vs_idle', orderVerdict(t1));
    sum('turn2_result_vs_idle', orderVerdict(t2));

    if (want('P6')) {
      sec('P6 usage (result.usage token counts) and session id');
      ln(`turn1 result.usage: ${fmtUsage(t1.result?.usage)}   | api message_delta out=${t1.apiOut ?? 'n/a'}`);
      ln(`turn2 result.usage: ${fmtUsage(t2.result?.usage)}   | api message_delta out=${t2.apiOut ?? 'n/a'}`);
      const r1 = t1.result?.usage; const r2 = t2.result?.usage;
      let v = 'unknown';
      if (r1?.output_tokens != null && r2?.output_tokens != null && t2.apiOut != null) {
        if (r2.output_tokens === t2.apiOut) v = 'no (per-turn)';
        else if (Math.abs(r2.output_tokens - (r1.output_tokens + t2.apiOut)) <= 1) v = 'yes';
        else v = 'unclear';
      }
      ln(`heuristic: turn2 result.output_tokens == turn2 api output -> per-turn; == turn1 + api -> cumulative. verdict: ${v}`);
      const same = sessionIds.length >= 2 && sessionIds.every((s) => s === sessionIds[0]);
      ln(`session_id identical across init/turn1/turn2 results: ${sessionIds.length >= 2 ? (same ? 'yes' : 'NO') : 'unknown (ids missing)'}`);
      sum('usage_cumulative', v);
      sum('same_session_id', sessionIds.length >= 2 ? (same ? 'yes' : 'no') : 'unknown');
    }
  }

  // P4 -----------------------------------------------------------------
  if (want('P4')) {
    sec('P4 interrupt mid-turn, then a follow-up turn');
    const idx3 = proc.events.length;
    const t3 = now();
    proc.write(userLine(PROMPTS.t3));
    const d3 = await proc.waitFor((e) => e.isTextDelta, 45000, idx3);
    ln(`turn3: first_text_delta ${d3 ? fm(d3.at - t3) : 'TIMEOUT (interrupt sent anyway)'}`);
    const idxInt = proc.events.length;
    const tInt = now();
    tolerateErrors = true; // an interrupted turn may legitimately end with an error result
    proc.write(interruptLine());
    ln(`interrupt written at ${fm(tInt - t3)} after turn3 write`);
    const ack = await proc.waitFor((e) => e.type === 'control_response', 10000, idxInt);
    const res = await proc.waitFor((e) => e.type === 'result', 15000, idx3);
    const idle = proc.stateSeen ? await proc.waitFor((e) => e.state === 'idle' && e.at >= tInt, 4000, idxInt) : null;
    // quiet: no events for 2s
    let quietNote = '';
    const qStart = now();
    while (now() - proc.lastEventAt < 2000 && now() - qStart < 20000) await sleep(100);
    const quiet = now() - proc.lastEventAt >= 2000;
    const quietMs = Math.max(0, proc.lastEventAt - tInt);
    quietNote = quiet ? `+${Math.round(quietMs)}ms after interrupt (then 2s of silence)` : 'NOT QUIET within 20s';

    const before = proc.events.slice(idx3, idxInt).filter((e) => e.isTextDelta).length;
    const after = proc.events.slice(idxInt).filter((e) => e.isTextDelta && e.at >= tInt).length;
    const resBefore = res ? res.at < tInt : false;
    ln(`control_response: ${ack ? `${fm(ack.at - tInt)} after interrupt, ${ack.respSubtype}, request_id ${ack.requestId === INTERRUPT_REQ_ID ? 'matches' : `differs (${ack.requestId ?? '?'})`}` : 'TIMEOUT'}`);
    ln(res
      ? `result: ${resBefore ? 'ARRIVED BEFORE the interrupt (turn finished too fast to interrupt) ' : ''}${fm(res.at - tInt)} relative to interrupt, subtype=${res.subtype}, is_error=${res.isError}`
      : 'result: TIMEOUT (no result after interrupt within 15s)');
    ln(`idle after interrupt: ${proc.stateSeen ? (idle ? fm(idle.at - tInt) : 'TIMEOUT') : 'n/a (no state events seen)'}`);
    ln(`text deltas before interrupt: ${before}, after interrupt: ${after}`);
    ln(`quiet: ${quietNote}`);
    ln('events from the interrupt on:'); evLines(proc.events.slice(idxInt), tInt).forEach((l) => ln(l));
    sum('interrupt_ack', ack ? 'yes' : 'TIMEOUT');
    sum('interrupt_ack_ms', ack ? num(ack.at - tInt) : 'TIMEOUT');
    sum('interrupt_ack_success', ack ? String(ack.ok) : 'n/a');
    sum('interrupt_result_followed', res ? (resBefore ? 'finished_before_interrupt' : 'yes') : 'TIMEOUT');
    sum('interrupt_result_subtype', res ? res.subtype : 'n/a');
    sum('interrupt_result_is_error', res ? String(res.isError) : 'n/a');
    sum('interrupt_idle_seen', proc.stateSeen ? (idle ? 'yes' : 'no') : 'n/a_no_state_events');
    sum('interrupt_quiet_ms', quiet ? num(quietMs) : 'NOT_QUIET');
    sum('text_deltas_after_interrupt', after);

    tolerateErrors = false;
    const t4 = await runTurn(proc, PROMPTS.t4);
    ln('turn4 (after interrupt):');
    reportTurn('  turn4', t4);
    ln(`  results seen in turn4 window: ${t4.events.filter((e) => e.type === 'result').length}`);
    ln('  events:'); evLines(t4.events, t4.t0, '    ').forEach((l) => ln(l));
    const ok4 = t4.ok && t4.deltaMs != null;
    ln(`turn answered normally (result/success, not error, text streamed): ${ok4 ? 'yes' : 'NO'}`);
    sum('turn_after_interrupt_ok', ok4 ? 'yes' : 'no');
    sum('turn4_first_line_ms', num(t4.firstLineMs)); sum('turn4_first_delta_ms', num(t4.deltaMs)); sum('turn4_result_ms', num(t4.resultMs));
  }

  // P5 -----------------------------------------------------------------
  sec('P5 close stdin');
  const t5 = now();
  proc.endStdin();
  const exited = await proc.waitExit(15000);
  if (exited) {
    const ms = proc.exitAt - t5;
    ln(`process exited ${fm(ms)} after stdin close, code ${proc.exitSignal ? `signal ${proc.exitSignal}` : proc.exitCode}`);
    sum('exit_on_stdin_close_ms', num(ms)); sum('exit_code_on_stdin_close', proc.exitSignal ?? proc.exitCode);
  } else {
    ln('process did NOT exit within 15s of stdin close: KILLED (process tree)');
    proc.kill();
    sum('exit_on_stdin_close_ms', 'KILLED'); sum('exit_code_on_stdin_close', 'KILLED');
  }
  await proc.waitClosed(1500);
  stderrLine('live process', proc);
  if (!want('P5')) { /* still ran: stdin had to be closed to end the process */ }
}

// ---------------------------------------------------------------- P2b (same turns as P2, no MCP servers)

async function probeP2b() {
  sec('P2b turn latency with zero MCP servers (fresh process; hooks/CLAUDE.md still apply)');
  const proc = new Proc([...LIVE_ARGS, ...mcpOffArgs(EMPTY_MCP)], { cwd: sub('live-nomcp') });
  const first = await proc.waitFor(() => true, 15000, 0);
  const initEv = await proc.waitFor((e) => e.type === 'system' && e.subtype === 'init', Math.max(0, 15000 - (now() - proc.t0)), 0);
  if (diagnoseEarlyExit(proc, 'P2b')) { stderrLine('P2b process', proc); return; }
  ln(`spawn -> first stdout line: ${first ? fm(first.at - proc.t0) : 'TIMEOUT'}; spawn -> system/init: ${initEv ? fm(initEv.at - proc.t0) : 'TIMEOUT'}`);
  const a = await runTurn(proc, PROMPTS.t1);
  const b = await runTurn(proc, PROMPTS.t2);
  if (!a.result && diagnoseEarlyExit(proc, 'P2b turns')) { stderrLine('P2b process', proc); return; }
  reportTurn('turn1 (cold, no MCP)', a);
  reportTurn('turn2 (warm, no MCP)', b);
  sum('turn1_first_line_ms_no_mcp', num(a.firstLineMs));
  sum('turn2_first_line_ms_no_mcp', num(b.firstLineMs));
  proc.endStdin();
  if (!(await proc.waitExit(15000))) { ln('P2b process did not exit within 15s of stdin close: KILLED'); proc.kill(); }
  await proc.waitClosed(1500);
  stderrLine('P2b process', proc);
}

// ---------------------------------------------------------------- one-shot helper

async function oneShot(args, prompt, cwd, captureText) {
  const p = new Proc(args, { cwd, captureText });
  p.write(prompt);
  p.endStdin();
  const ok = await p.waitExit(90000);
  if (!ok) { p.timedOut = true; p.kill(); }
  await p.waitClosed(1500);
  return p;
}

const endsWithWord = (text, word) => new RegExp(`${word}[\\W_]*$`, 'i').test(text.trim());
const replyText = (p) => {
  const r = p.events.find((e) => e.type === 'result' && typeof e.text === 'string');
  if (r) return r.text;
  return p.events.filter((e) => e.type === 'assistant').map((e) => e.text || '').join('');
};

// ---------------------------------------------------------------- P7

async function probeP7() {
  sec('P7 --append-system-prompt on --resume');
  const cwd = sub('p7');
  const a = await oneShot([...P7_BASE_ARGS, '--append-system-prompt', P7_ALPHA], PROMPTS.p7a, cwd, true);
  if (diagnoseEarlyExit(a, 'P7a')) { stderrLine('P7a', a); return; }
  const resA = a.events.find((e) => e.type === 'result');
  const sid = resA?.sessionId || a.events.find((e) => e.sessionId)?.sessionId;
  const alpha = endsWithWord(replyText(a), 'ALPHA');
  ln(`run A (appended ALPHA): result/${resA?.subtype ?? 'MISSING'} is_error=${resA?.isError ?? '?'}, reply ends with ALPHA: ${alpha}, session_id captured: ${!!sid}`);
  sum('p7_first_run_ends_alpha', alpha);
  if (!sid) { ln('cannot resume: no session_id in output'); sum('resume_system_prompt', 'unknown(no_session_id)'); return; }
  const b = await oneShot([...P7_BASE_ARGS, '--resume', sid, '--append-system-prompt', P7_BETA], PROMPTS.p7b, cwd, true);
  if (diagnoseEarlyExit(b, 'P7b')) { stderrLine('P7b', b); sum('resume_system_prompt', 'unknown(resume_failed)'); return; }
  const resB = b.events.find((e) => e.type === 'result');
  const txt = replyText(b);
  const ends = endsWithWord(txt, 'BETA') ? 'BETA' : endsWithWord(txt, 'ALPHA') ? 'ALPHA' : 'neither';
  // Only BETA is conclusive; ALPHA may just be the model imitating the earlier turns in the history.
  const verdict = ends === 'BETA' ? 'new_prompt_applied' : ends === 'ALPHA' ? 'old_or_ambiguous' : 'neither';
  ln(`run B (resume, appended BETA): result/${resB?.subtype ?? 'MISSING'} is_error=${resB?.isError ?? '?'}, reply ends with: ${ends}`);
  ln(`resumed run kept the same session_id: ${resB?.sessionId ? resB.sessionId === sid : 'unknown'}`);
  if (!alpha) ln('NOTE: run A did not end with ALPHA, so the verdict is weak (the model may just ignore the instruction).');
  ln('(default --system-prompt-snapshot=on reuses the first prompt on resume, so old_or_ambiguous is expected; only new_prompt_applied is conclusive.)');
  sum('resume_system_prompt', verdict + (alpha ? '' : ' (weak: run A did not follow ALPHA)'));
  stderrLine('P7a', a); stderrLine('P7b', b);

  // P7c: same session again, snapshot switched off
  if (!snapshotFlagExists()) {
    ln('P7c: --system-prompt-snapshot not found in `claude --help`; no request made.');
    sum('resume_system_prompt_snapshot_off', 'flag_not_found');
    return;
  }
  const c = await oneShot([...P7_BASE_ARGS, '--resume', sid, '--append-system-prompt', P7_GAMMA, '--system-prompt-snapshot', 'off'], PROMPTS.p7c, cwd, true);
  if (diagnoseEarlyExit(c, 'P7c')) { stderrLine('P7c', c); return; }
  const resC = c.events.find((e) => e.type === 'result');
  const endsC = ['GAMMA', 'BETA', 'ALPHA'].find((w) => endsWithWord(replyText(c), w)) || 'neither';
  const vC = endsC === 'GAMMA' ? 'applied' : endsC === 'neither' ? 'neither' : 'not_applied';
  ln(`run C (resume again, appended GAMMA, --system-prompt-snapshot off): result/${resC?.subtype ?? 'MISSING'} is_error=${resC?.isError ?? '?'}, reply ends with: ${endsC}`);
  sum('resume_system_prompt_snapshot_off', vC);
  stderrLine('P7c', c);
}

function snapshotFlagExists() {
  if (snapshotFlagCache == null) {
    const sp = buildSpawn(['--help']);
    const r = spawnSync(sp.file, sp.args, { encoding: 'utf8', timeout: 20000, windowsHide: true, ...sp.opts });
    snapshotFlagCache = /--system-prompt-snapshot\b/.test(`${r.stdout || ''}${r.stderr || ''}`);
  }
  return snapshotFlagCache;
}

// ---------------------------------------------------------------- P8

async function probeP8() {
  sec('P8 --disallowedTools Edit,Write,MultiEdit,NotebookEdit');
  ln('NOTICE: P8 runs with --dangerously-skip-permissions inside the throwaway temp directory only, with --safe-mode (user hooks, CLAUDE.md, plugins, skills off) and zero MCP servers (empty strict config).');
  progress('P8 runs with permissions bypassed inside the throwaway temp directory only (safe-mode, no MCP)');
  const cwd = sub('p8');
  const p = await oneShot(p8Args(EMPTY_MCP), PROMPTS.p8, cwd, false);
  if (diagnoseEarlyExit(p, 'P8')) { stderrLine('P8', p); return; }
  const init = p.events.find((e) => e.type === 'system' && e.subtype === 'init');
  const tools = init?.tools || null;
  const present = tools ? DENIED.filter((t) => tools.includes(t)) : null;
  const builtin = tools ? tools.filter((t) => !t.startsWith('mcp__')) : [];
  const mcpCount = tools ? tools.length - builtin.length : 0;
  const invoked = [...new Set(p.events.flatMap((e) => e.toolUses || []))];
  const errs = p.events.reduce((s, e) => s + (e.toolResultErrors || 0), 0);
  const results = p.events.reduce((s, e) => s + (e.toolResults || 0), 0);
  const created = fs.existsSync(path.join(cwd, 'probe.txt'));
  const res = p.events.find((e) => e.type === 'result');
  ln(tools ? `init tools: ${tools.length} total (${mcpCount} mcp__*); non-MCP tool names: ${builtin.join(', ') || '(none)'}` : 'init event not seen (tools unknown)');
  ln(`denied tools still listed in init: ${present ? (present.length ? present.join(', ') : 'none (all four absent)') : 'unknown'}`);
  ln(`tools the model invoked (tool_use names): ${invoked.length ? invoked.join(', ') : '(none)'}`);
  ln(`tool_result blocks: ${results}, with is_error: ${errs}`);
  ln(`probe.txt exists afterwards: ${created}`);
  ln(`result/${res?.subtype ?? 'MISSING'} is_error=${res?.isError ?? '?'}`);
  ln('events:'); evLines(p.events, p.t0).forEach((l) => ln(l));
  sum('deny_tools_absent', present ? (present.length === 0 ? 'yes' : 'no') : 'unknown');
  sum('deny_tools_present', present ? (present.join(',') || 'none') : 'unknown');
  sum('deny_tools_invoked', invoked.join(',') || 'none');
  sum('deny_tool_result_errors', errs);
  sum('deny_file_created', created);
  stderrLine('P8', p);
}

// ---------------------------------------------------------------- main

function versionOf(cmdArgs) {
  const sp = buildSpawn(cmdArgs);
  const r = spawnSync(sp.file, sp.args, { encoding: 'utf8', timeout: 20000, windowsHide: true, ...sp.opts });
  return (r.stdout || '').trim().split(/\r?\n/)[0] || `unavailable (exit ${r.status})`;
}

async function main() {
  report.head.push('probe-claude report');
  report.head.push(`claude --version: ${versionOf(['--version'])}`);
  report.head.push(`node: ${process.version}  platform: ${process.platform} ${os.arch()}`);
  report.head.push(`claude executable: ${path.basename(EXE.path)} (${EXE.kind})`);
  report.head.push(`temp dir: ${tmpBase} (deleted at the end)`);
  report.head.push(`probes: ${flags.only ? [...flags.only].join(',') : 'all'}${flags.skipP8 ? ' (P8 skipped)' : ''}${flags.skipP2b ? ' (P2b skipped)' : ''}`);
  report.head.push('NOTE: not isolated - ancestor CLAUDE.md files of the temp dir, ~/.claude/CLAUDE.md, rules, hooks, MCP servers and plugins ARE loaded (except P2b: no MCP; P8: safe-mode, no MCP).');
  report.head.push('times are ms; "+N" is relative to the event named in each probe');

  if (wantLive) await guard(['P1', 'P2', 'P3', 'P4', 'P5', 'P6'], liveProbes);
  if (wantP2b) await guard(['P2b'], probeP2b);
  else if (want('P2') && flags.skipP2b) { sum('turn1_first_line_ms_no_mcp', 'skipped'); sum('turn2_first_line_ms_no_mcp', 'skipped'); }
  if (want('P7')) await guard(['P7'], probeP7);
  if (wantP8) await guard(['P8'], probeP8);
  else if (want('P8')) { sec('P8'); ln('skipped (--skip-p8)'); sum('deny_tools_absent', 'skipped'); }

  clearTimeout(hardTimer);
  finalize();
  cleanup();
  process.exit(0);
}

main().catch((e) => bail(`error: ${e && e.message ? e.message : e} (partial report)`, 1));
