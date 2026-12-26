# mu guide

How mu works in detail. For the short version, the download and how to build it, see the [README](../README.md).

## First run

mu is a GUI app: double-click `mu.exe` (or a shortcut); do not launch it from a terminal. On startup it looks for `pi`, `claude`, `codex`, `agy`, `gemini` and `grok` on `PATH` (and `%LOCALAPPDATA%\agy\bin\agy.exe`). The first time, a setup wizard fills the window: pick your plans and it installs their CLIs with `npm install -g` (Node.js with winget first if needed; Grok with winget) and opens each sign-in, then come the look, optional extras (Lean Claude, computer use, the desktop bots, the phone app) and the first folder or chat. `Ctrl+K` -> **Set up mu again** reopens it. After that it opens a session with a single **Lead** stage. Click the **folder pill** in the top bar to pick the project folder the agent works in. Open **Settings (`Ctrl+,`) -> Providers & CLIs** to check which CLIs were detected, switch engines, or set binary paths.

## Engines, Providers & Cost Notes

- **Pi Default Engine (`engine: Pi`):** Runs `pi` interactively via `--mode rpc --no-context-files --thinking <level>` with automatic `--tools read,grep,find,ls` enforcement in Read-Only sandboxes, `openai-codex` OAuth routing, and persistent `--session-dir` / `--session` multi-turn memory.
- **Bundled Mu Bridge Extension ([assets/mu-pi-extension.ts](../assets/mu-pi-extension.ts)):** Automatically materialized to `<config_dir>/extensions/mu-bridge.ts` and loaded via `-e` to provide live inline approvals, protected-path guards, and parallel worker delegation (`spawn_workers`).
- **Anthropic Claude (`claude_use_native_cli = true`):** Routed through your local official `claude` CLI by default—even when the Pi engine is active—using your existing `claude` authentication and plan. Compiles your visual chain into `--agents <json>` dynamically (no `AGENTS.md` required) with `--resume <session_id>` memory.
- **Google Gemini (`gemini_route = "agy"`):** Auto-detects signed-in `agy` or `gemini` CLIs with `--output-format stream-json` and `--resume` multi-turn memory. Under the Pi engine, you can also switch to **Pi on the Google AI Ultra plan** (requires Pi `1.9.0+` and `/login google-ai-ultra` inside Pi) or use `GEMINI_API_KEY`.
- **Grok:** Always runs through the local `grok` CLI, with either engine, using your SuperGrok or X Premium+ sign-in. The free plan works with small limits.
- **Native CLIs Mode:** Click **`engine: Pi`** in the composer bar anytime to switch between **Pi** and **Native CLIs** (`claude`, `codex exec --json` / `exec resume` / `exec review`, and `agy` / `gemini` and `grok`).
- **Optional OpenAI Codex Fast Mode (off by default):** Stored as `providers.codex_fast_mode = false` in `config.toml`. Enable under *Settings → Providers & CLIs → OpenAI Codex Fast mode* after confirming the inline cost/quota warning—OpenAI priority processing can cost more or consume more quota. Applies only to OpenAI Codex stages and workers on supported Codex models; leaves Claude, Gemini, model selection, effort, safety settings, and `~/.codex/config.toml` unchanged, and evicts warm pooled processes when toggled.

## Safety & Approvals

### Who asks for what

This is what happens in a build session with **Bypass** off and the default settings. Plan mode and read-only stages don't change files.

| Agent | Shell commands | Writes to protected files | What enforces it |
|---|---|---|---|
| Pi | mu asks | mu asks | mu's extension inside Pi |
| Claude Code | mu asks | mu asks | a hook mu loads into Claude Code |
| Antigravity (`agy`) | mu asks | mu asks | mu, through `agy`'s own approval requests |
| Gemini CLI (`gemini`) | Gemini CLI's own rules | not guarded by mu | your Gemini CLI settings; mu passes no approval or sandbox flags, except in plans and read-only stages, where it takes away the tools that write files, run commands or reach MCP servers |
| Codex | run without asking, inside Codex's sandbox | not guarded by mu | Codex's `workspace-write` sandbox |
| Grok | refused when Grok would have to ask | not guarded by mu | Grok's *accept edits* mode |

- Commands that only read can run without asking (`auto_approve_readonly = true`). `require_shell_approval = false` turns the shell question off.
- Protected files are the ones that match `protected_globs` (default: `.env*, *.pem, .git/*`).
- OpenAI models used through the Pi engine follow the Pi row, not the Codex row.

### Settings

- **Bypass Permissions Mode (off by default):** Toggleable via the **`Ask` / `Bypass`** pill in the composer footer or *Settings → Safety & Approvals*. When enabled, inline approvals and protected-path guards are bypassed (and native CLIs other than Gemini CLI run with their auto-approve/bypass flags), allowing agents to execute commands and modify files without prompting—including Mu's own config directory and executable.
- **Opt-In Control Surfaces:** Windows desktop computer use (`computer_use_enabled = false`) and peer-to-peer mobile Remote Control (`remote.enabled = false`, via `iroh` + QR pairing) are disabled by default.

## Security: Bypass permissions

> **Warning:** with **Bypass** on (the `Ask` / `Bypass` pill in the composer, or *Settings -> Safety & Approvals*), agents can run **any command and edit any file without asking**, including mu's own config directory and executable. Native CLIs other than Gemini CLI are started with their auto-approve flags. It is off by default; only enable it in folders and sessions you trust, ideally inside a git worktree.

## Features

### Multi-Stage Model Chain & Orchestration
- **Inline Model Chain:** Docked directly in the composer. Click any stage pill to configure:
  - **Role Name & Kind:** `Lead`, `Worker`, or `Reviewer`
  - **Model & Provider:** Built-in catalog for Anthropic, OpenAI, and Google plus custom model ID input and automatic catalog refresh
  - **Effort Level:** `Low` · `Med` · `High` · `XHigh` · `Max`
  - **Ultracode Mode:** Deep verification and max reasoning toggle
  - **Worker Scaling:** `1–8` Min/Max worker steppers per stage
  - **Sandbox & Trigger:** `main` / `worktree` / `read-only` and `on delegate` / `auto on diff` / `manual`
- **Parallel Subagents & Isolated Git Worktrees:** Delegated workers run in detached git worktrees (with optional auto-pruning) across Pi (`spawn_workers`) and native CLIs (`mu_delegate`), with a live expandable **Running Subagents** panel and 1-click **Apply to Main**. Tasks can wait for others: `id` names a task, `after` lists what it waits for (`"build"`, or `"build:first-screen"` for a part the worker announces with a line `mu_ready: first-screen`). `"report":"now"` sends a result to the lead at once, `max_minutes` limits a task. Up to 24 tasks per list; those above your worker limits wait their turn. Ignored files a worktree needs (`.env`, `node_modules`) come along when the project lists them in `.worktreeinclude`, written like a `.gitignore`: `Ctrl+K` → *Choose the files workers get in their worktrees* makes and opens it. `node_modules` folders made by pnpm are not supported.
- **User Templates (`templates.toml`):** Starts empty until you press **+** next to Templates in the left rail; save, pin a default template, and reuse model chains across sessions.

### Sessions, Memory & Workflow
- **Persistent Sessions & Multi-Turn Memory (`sessions.json`):** Preserves conversations, backend session/thread handles, working folders, and model chains across restarts. Use **`memory · reset`** in the top bar (or `Ctrl+K` → *Reset conversation memory*) to start fresh context in the same session.
- **True Multi-Session Parallel Runs:** Run multiple independent sessions simultaneously across workspaces while switching freely in the left rail.
- **Mid-Run Steer & Follow-Up Queue:** While a Pi RPC session is streaming, send a message with **`Steer`** (interrupts and redirects) or **`Queue`** (queues a follow-up turn).
- **Turn Checkpoints & Revert:** Captures a lightweight Git checkpoint before build turns so you can click **Revert** on a prompt to restore your working tree.
- **Run Dock (Steps / Activity):** The live Steps checklist and the Activity timeline share one card at the end of the chat, so they scroll with the conversation instead of covering it.
- **Agent Questions & Suggested Replies:** Agent questions can carry option descriptions and a recommended choice. When an agent ends on a question it can suggest a reply (`suggest_reply` in [assets/mu-ctl.mjs](../assets/mu-ctl.mjs)): it shows as the empty composer's placeholder, **Tab** fills it in and **Enter** sends it.
- **Edit & Resend:** Hover a past prompt and click **Edit** to change it and resend from that point.
- **Plan / Build Mode:** Toggle **`Plan` / `Build`** in the composer to enforce read-only planning, then click **`Execute Plan`** to switch to Build mode and run it.
- **Research Mode:** Click the same toggle again (or type `/research <question>`) and the Lead drafts a plan of separate angles in a full-width Research view. Edit, remove or add angles, or say what to change, then press **Start research**: the read-only researchers work through the web and your code in parallel, and the finished report opens with its contents and sources beside it. Mu also saves it in the project's `reports/` folder. Under the plan you choose the depth (Quick, Standard, Deep), where to look (web, project or both) and, if you like, the only sites to use; `/research --deep --web --sites docs.rs,sqlite.org <question>` sets the same from the composer. When the report is done, Mu opens every link in it and a separate agent compares its key claims with their sources; what does not hold up is listed in the report and in the saved file, and `/research check` runs that again. When the answer rests on numbers, the report can draw them as bar and line charts. **Save as PDF** (or `/research pdf`) prints the report, charts and check included, to a PDF beside its Markdown file; it uses the Edge or Chrome already on the computer. `/research! <question>` skips the plan; `/research start`, `stop` and `view` do what they say. An automation can run as research too. From a terminal: `node mu-ctl.mjs --session active research '{"question":"..."}'`, then `research_start`, `research_ask` and `research_status` ([assets/mu-ctl.mjs](../assets/mu-ctl.mjs)).
- **Suggested Tasks:** When an agent notices a separate job, or you ask for one to be done on its own, a card above the composer shows it with its full instructions. **Start** runs it in a new session with the same folder and models while this one carries on; **Dismiss** drops it. Sessions started this way are listed under the one they came from, and the arrow beside its name folds them away.
- **Switching Folders:** The folder button beside the session's title picks the folder its agents work in; the conversation stays. An agent can also ask for another folder (`switch_folder`): when its turn ends a card names the folder, and **Switch and carry on** moves the session and lets the agent go on there. It never switches without your click, also with *Bypass* on.
- **Code Maps:** Ask how something in your project works, or for a plan or workflow, in a project or a chat, and the answer holds a map: numbered steps, what leads to what, and one line on each. Click a step with code behind it to open that line; a step whose file or line does not exist says so. **Open map** shows it full size, where you drag to move and scroll to zoom.
- **Chats:** The two-icon switch at the top of the left rail goes between **Chat** and **Code**: each side lists its own sessions, and the *new* button beside it makes one of that kind. A chat (also `Ctrl+Shift+N`, `/chat`, or `Ctrl+K` → *New chat*) is a conversation with one model and no project. A chat has web search and an exact calculator; it cannot read or change your files or run commands, whichever provider answers and whatever *Bypass* is set to. Text files (up to 200 KB) and images you attach are sent with your message. Attach them again after switching model or continuing in a project. **Continue in a project** in the top bar gives the chat a folder and turns it into a normal Build session with its history kept. A chat also does this **by itself**: ask for something that needs your files or commands and it goes on in Code with the same message. If you named a project mu knows, it goes straight there; otherwise a card asks which folder. A chat uses the provider's own CLI when it is installed and Pi otherwise; through Pi it has neither web search nor the calculator.
- **Math:** LaTeX in replies (`$…$`, `$$…$$`, `\(…\)`, `\[…\]`) is typeset in every session, also while it streams. Copying gives the LaTeX source, and a formula mu cannot read stays as source.
- **Turn Forking, `/compact`, Export & Live Telemetry:** Fork any turn into a parallel session, compact long contexts (manual or automatic threshold), export conversations to Markdown, cancel live runs (`Stop`), and monitor live `ctx %`, token usage, and `tok/s` throughput.

### Workspace Tools & Customization
- **Worktree Diff Lens (`Ctrl+D`):** Per-file stage/discard, comments on lines for the agent (click a line, or drag over several), branch switcher, **Review Diff** (sends `git diff` to your read-only Reviewer), and commit / push / open PR (`gh`) dock. **Changes** opens the full review: switch between **All changes** and **Last turn** (what changed since your last message, new files included), click or drag over lines (or press `C`) to comment on them, and send all comments to the agent at once.
- **File Explorer & `@file` Mentions (`Ctrl+E`):** Searchable workspace tree with line-numbered code preview, 1-click **`@Mention`**, and `@` fuzzy file autocomplete in the composer.
- **Interactive Multi-Tab Terminal (`Ctrl+J`):** Persistent PowerShell tabs (Windows) preserving `cd`/env state, streaming output, ANSI stripping, and Kill/Restart controls.
- **Live Browser & Desktop View (`Ctrl+Shift+L`):** CDP/Playwright browser drawer with URL bar, interactive `Click` / `Type` / `Scroll`, **`Show Window`** toggle, console/network error capture with **`Send to Agent`**, and optional Windows desktop capture/control. **`Pick element`** lets you click something on the page: a picture of it, its HTML and its styles are attached to your next message.
- **MCP Servers, `/slash` Skills & Automations:** Manage MCP servers (`mcp-servers.json`), custom `/slash` prompt skills with live `/` autocomplete, and recurring background jobs in Settings.
- **Appearance & Searchable Settings (`Ctrl+,`):** 4 surface themes (**Void** `#000000` default, **Obsidian**, **Midnight**, **Paper**) or any background color of your own (**Custom**), 7 accent presets + custom `#HEX` (default `#F75275`), text scale, layout density, corner radius, animation feel, code font, and selectable Markdown streaming. Live search spans all 8 Settings categories: `Appearance`, `Providers & CLIs`, `Orchestration`, `Safety & Approvals`, `MCP & Skills`, `Automations`, `Remote Control`, and `Keys & Config`.

### Mu Design (optional)

A skill that designs, builds and polishes web pages in several passes. Turn it on in **Settings → MCP & Skills**, then ask for a page or type `/mu-design`. It works with every provider, and uses more of your plan the more workers it has. A setup without workers is asked once whether to add some.

- **Your taste:** what you choose or say about a page is noted in `mu-design-taste.md` in mu's settings folder, only on this PC. **Open** and **Clear** are beside the switch. Updates never touch it.
- **Needs:** Node 22 or newer and an installed Chrome, Edge or Chromium. mu says what is missing. Set `CHROME_PATH` to use another browser.
- **Your own skill wins:** if you already have a skill called `mu-design`, that one is used.

### Theme Studio

Open it with **Settings → Appearance → Open Theme Studio** or from the command palette (`Ctrl+K`). It sits beside your chat and shows every change at once. Nothing is saved until you press **Apply**.

- **Themes:** eight ready-made looks and the standard ones. Try one with a click, copy it, mark favorites, import and export `.mutheme` files, or give a project its own theme.
- **Quick Style:** choose five colors, or take them from your picture, and mu works out the rest.
- **Colors, Components:** every part has its own colors, corners, edges, shadow and spacing: message bubbles, message box, sidebar, tool cards, code, menus and more. What you leave alone follows the part above it. **Inspect** lets you point at a part of the window to find its settings.
- **Background, Materials:** a color, a gradient with up to eight colors, a pattern or your own picture, for the whole window or for the chat, the sidebar and the new-session card separately. Panels can be solid, see-through or frosted.
- **Typography, Layout, Motion:** fonts and sizes per part, chat width and alignment, six chat styles, and how much moves.
- **Readable text:** mu warns when text is hard to read and adjusts it, unless you switch that off.

If a theme makes mu unusable, start it with `mu.exe --safe-theme`, or choose **Use standard look** in Settings. Your theme is kept. Themes are plain data: an imported file can't run anything.

## Keyboard Shortcuts

| Shortcut | Action |
|---|---|
| `Ctrl + Shift + N` | New chat |
| `Ctrl + B` | Toggle Sessions & Templates rail |
| `Ctrl + I` | Toggle Workspace Inspector |
| `Ctrl + Shift + F` | Toggle Focus Mode |
| `Ctrl + D` | Toggle Worktree Diff lens |
| `Ctrl + Shift + J` | Jump to a session waiting for you |
| `Ctrl + J` | Toggle Interactive Multi-Tab Terminal |
| `Ctrl + L` | Type in the message box |
| `Ctrl + Shift + L` | Toggle Live Browser & Desktop View |
| `Ctrl + E` | Toggle File Explorer & Code Previewer |
| `Ctrl + Shift + V` | Paste clipboard image into composer (Windows) |
| `Ctrl + Shift + M` | Voice-to-Prompt dictation (Windows) |
| `Ctrl + K` | Command Palette |
| `Ctrl + ,` | Open Settings |
| `Enter` / `Shift + Enter` | Send prompt / New line |
| `Esc` | Close active popover or overlay |

## Mobile companion

`mobile/` contains a Flutter Android app that pairs with the desktop app over a peer-to-peer iroh connection, so you can follow and steer sessions from your phone. On the desktop, enable it under **Settings -> Remote Control** and scan the QR code from the phone. See [mobile/](../mobile/) for the source, [mobile/PROTOCOL.md](../mobile/PROTOCOL.md) for the wire protocol, and [mobile/RELEASE.md](../mobile/RELEASE.md) for signing the APK.

## Platform Support

- **Windows (primary target):** Full feature set, including GUI subsystem, embedded app icon, direct `.cmd` npm shim resolution (`node <script.js>` with `CREATE_NO_WINDOW`), built-in multi-tab PowerShell terminal (`Ctrl+J`), native toast notifications, clipboard image paste (`Ctrl+Shift+V`), offline `System.Speech` voice dictation (`Ctrl+Shift+M`), and desktop capture/control.
- **macOS & Linux (unverified / experimental):** Not yet verified to build or run; several desktop integrations (PowerShell terminal tabs, native toasts, clipboard image paste, voice dictation, and desktop capture) are currently Windows-only.

## Uninstall / reset

Installed with `mu-setup`: use *Settings → Apps → Installed apps → mu → Uninstall* (or `uninstall.exe --uninstall` in the install folder). Portable zip: delete `mu.exe` (and the unzipped folder). To remove all settings, sessions and logs as well, close mu and delete `%APPDATA%\mu\mu` (or your `MU_CONFIG_DIR`). To reset only the settings, delete `config.toml` in the config folder.

## Configuration & Data Files

Mu stores its files in your OS config directory (for example `%APPDATA%\mu\mu\config` on Windows), or in `MU_CONFIG_DIR` if that environment variable is set:

- `theme.json`, `theme-settings.json`, `themes/` — your theme, the library and the pictures they use
- `mu-design/`, `mu-design-taste.md` — the Mu Design add-on and what it noted about your taste
- `config.toml` — Appearance, providers, orchestration, safety, and remote settings
- `sessions.json` — Saved sessions, transcripts, and backend memory handles
- `sessions.journal` — What changed since `sessions.json` was last written (folded into it on quit)
- `templates.toml` — User-saved model chain templates
- `mcp-servers.json` — Configured MCP servers
- `pi-sessions/` — Persistent Pi RPC session files
- `extensions/mu-bridge.ts` — Auto-materialized Pi bridge extension
