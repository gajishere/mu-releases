<div align="center">

<img src="docs/images/mu-icon.png" width="88" alt="mu logo">

# mu

**Run Claude Code, Codex, Gemini CLI, Grok and Pi side by side, in one calm desktop app.**

[![Latest release](https://img.shields.io/github/v/release/gajishere/mu?label=release&color=F75275&style=flat-square)](https://github.com/gajishere/mu/releases/latest)
[![Downloads](https://img.shields.io/github/downloads/gajishere/mu/total?color=2b2b2b&style=flat-square)](https://github.com/gajishere/mu/releases)
[![Windows 10 / 11](https://img.shields.io/badge/Windows-10%20%7C%2011-2b2b2b?style=flat-square)](#requirements)
[![License: MIT](https://img.shields.io/badge/license-MIT-2b2b2b?style=flat-square)](LICENSE)

### [⬇ Download for Windows](https://github.com/gajishere/mu/releases/latest)

</div>

<p align="center">
  <img src="docs/images/chat.png" alt="mu: an answer that opens with a code map of numbered steps, next to the session list and the project panel" width="900">
</p>

mu is a native Windows app for directing coding agents. You pick the models, chain them (a lead, workers, a reviewer), point them at a project folder and watch the work happen: every command, every edit, every step, in one place. mu uses the agents' own command-line tools and your existing subscriptions, so there is no extra API bill and nothing to proxy.

It is open source, written in Rust on GPUI: one native exe, no Electron, no browser runtime.

## Highlights

- **Every major agent in one window.** Claude Code, OpenAI Codex, Gemini CLI, Grok and Pi, with one-click switching. mu can install them for you, Node.js included.
- **Model chains.** Put a lead, parallel workers and a reviewer in a row. Workers run in their own git worktrees, and the reviewer checks the diff before you see it.
- **Neko, a cat that does jobs.** A pixel cat on your desktop waits for other apps, runs commands and hands work to your sessions, at set times if you like. You approve the plan once.
- **Research with sources.** mu drafts a plan you can edit, sends several read-only researchers out at once and writes a report whose links and key claims are checked.
- **Chat when you don't need a project.** One model with web search and a calculator that can't touch your files. When it needs them, it carries on as a coding session and asks which folder to use.
- **Code maps.** Ask how something works and the answer opens with numbered steps that open the code at the right line. Plans and workflows get a map too.
- **Pictures and videos in the chat.** Agents show you screenshots, renders and clips, and can make pictures with your GPT, Gemini or Grok plan.
- **Make it yours.** The Theme Studio changes every part of mu, from the background and the message bubbles to a single button: eight ready-made themes, five colors, or your own picture. Share a theme as a file, or give a project its own.
- **Web pages with taste.** Switch on the add-on Mu Design, and agents design a page in several passes, show you three looks to choose from and remember what you like.
- **Your sessions on your phone.** An optional Android app to follow runs, reply and approve commands over an end-to-end encrypted link.
- **See the run, not just the reply.** A live Steps checklist and an Activity timeline sit at the end of the chat and scroll with it, so nothing covers the conversation.
- **Questions with one-tap answers.** Agents ask with options and a recommended choice. When they end on a question, mu suggests a reply: **Tab** fills it, **Enter** sends.
- **Change your mind.** Edit and resend any past prompt, Retry a failed turn, Regenerate the last answer, or revert the working tree to the checkpoint before a turn.
- **Proof, not promises.** Press **Check the work** and mu runs your project's own tests and shows what passed or failed beside the changes.
- **Workspace built in.** Diff lens with stage, commit, push and pull request; file explorer with `path:line` links that jump straight to the line; PowerShell terminal tabs; a live browser view.
- **You stay in charge.** With Claude, Pi and Antigravity (`agy`), shell commands and writes to protected files ask first. Codex, Gemini CLI and Grok follow their own limits instead: [who asks for what](docs/guide.md#who-asks-for-what). Bypass mode, which turns the asking off, is off until you choose it.
- **Light on tokens.** Lean Claude mode sends Claude only what coding needs, and Claude is ready before your first message. Turn it off to use your own Claude skills and MCP servers everywhere.
- **Picks up where you left off.** Running work continues after a restart, a dropped connection or a used-up usage limit, and mu offers to continue it after a crash. Your window, session and unsent drafts come back too.

<p align="center">
  <img src="docs/images/themes.jpg" alt="mu in its eight ready-made themes: Glacier, After Hours, Sakura, Terminal, Matcha, Blueprint, Workshop and Solar" width="900">
</p>

<p align="center">
  <img src="docs/images/setup.png" alt="mu's setup: a pixel cat on a line of five steps, asking which AI plans you have" width="900">
</p>

## Install

1. Download **`mu-setup-<version>-x64.exe`** from the [latest release](https://github.com/gajishere/mu/releases/latest).
2. Run it. It installs for your user only, so no administrator rights are needed, and adds mu to the Start menu.
3. Open mu. If no agent CLI is installed yet, mu offers to install the ones you want (or all of them) and opens each one's sign-in.

Prefer no installer? Each release also has a **`.zip`** with a portable `mu.exe`.

**Android app (optional):** in mu, turn on **Settings → Safety → Phone app (Mu Mobile)** and scan the two codes: one downloads `mu-mobile-<version>.apk` from the same release, the other pairs your phone. It needs Android 7 or newer, and Android asks once before it installs an app from your browser.

> **"Windows protected your PC"?** mu is not code-signed yet, so SmartScreen may warn on first run. Click **More info → Run anyway**. Every release lists its files' SHA-256 so you can check what you downloaded.

Updates: mu checks this page once a day. When a new version is out, the update button at the bottom left gets a dot; click it to open the release. Let running sessions finish, then run the new installer over the old one. If mu is still open, the installer asks to close it. Your sessions and settings stay.

## Requirements

- **Windows 10 or 11**, 64-bit.
- **An account with at least one agent**: a Claude subscription (Claude Code), a ChatGPT plan (Codex), a Google account (Gemini CLI), a Grok sign-in (SuperGrok or X Premium+ recommended; the free plan has small limits), or any provider Pi supports.
- **Git** for checkpoints, worktrees and the diff lens. **GitHub CLI** (`gh`) is optional, for one-click pull requests.
- Node.js is needed by the agent CLIs; mu installs it for you if it's missing.

## Keyboard shortcuts

| Shortcut | Action | | Shortcut | Action |
|---|---|---|---|---|
| `Ctrl + N` | New session | | `Ctrl + K` | Command palette |
| `Ctrl + Tab` | Next session | | `Ctrl + F` | Find in chat |
| `Ctrl + 1…9` | Jump to session | | `Ctrl + D` | Diff lens |
| `Ctrl + Shift + J` | Next session waiting for you | | | |
| `Esc` / `Ctrl + .` | Stop the run | | `Ctrl + E` | Files |
| `Ctrl + =` / `-` / `0` | Zoom | | `Ctrl + J` | Terminal |
| `Ctrl + ,` | Settings | | `Ctrl + /` | All shortcuts |

## Your data

Sessions, settings and logs stay on your machine, in `%APPDATA%\mu\mu\config` (Settings → Keys & Config → Open config folder). Your prompts go only to the agent CLIs you run, under your own accounts. mu itself has no account, no telemetry and no server.

Besides what the agents do, mu goes online for these things:

- **Updates:** it asks GitHub once a day whether a newer release exists. The update check in the Providers panel also asks npm about Pi.
- **Installing:** agents and Node.js come from npm and winget when you choose them. Computer use downloads [Cua Driver](https://github.com/trycua/cua) from GitHub, and mu checks the file before running it.
- **Research:** mu opens the links in a finished report to see whether they work.
- **Continuing interrupted work:** it checks that the provider can be reached before it carries on.
- **Git and browser:** pushing and pull requests contact your Git host, and the browser view loads the pages you open.
- **Phone app:** off until you turn it on. Its page asks GitHub for the download link. The link to your phone is end-to-end encrypted and uses the public [iroh](https://www.iroh.computer) relays when your phone and PC can't reach each other directly.

mu starts Claude Code and Cua Driver with their telemetry switched off.

## Uninstall

**Settings → Apps → Installed apps → mu → Uninstall**, or run `uninstall.exe` in mu's install folder. You choose whether to keep your sessions and settings.

## Feedback

Found a bug or want something? [Open an issue](https://github.com/gajishere/mu/issues/new/choose). If mu crashed, attach `crash.log` from the data folder. Read through it first: it holds the technical error, which can include file paths or bits of text.

See the [changelog](CHANGELOG.md) for what changed in each version, and the [guide](docs/guide.md) for how everything works in detail.

## Build from source

You need Windows 10 or 11, Git and [Rust](https://rustup.rs) 1.91 or newer with the Visual Studio C++ build tools (*Desktop development with C++*).

```powershell
git clone https://github.com/gajishere/mu
cd mu
cargo run --release --locked
```

| Folder | What is in it |
|---|---|
| `src/` | The desktop app: `ui/` is the window, `backend/` runs the agents, `storage/` saves sessions, `bots/` is Neko |
| `src/bin/mu-setup.rs` | The installer; `tools/build-installer.ps1` builds it together with the zip |
| `mobile/` | The Android app (Flutter), its link to the PC, the [protocol](mobile/PROTOCOL.md) between them and [how to build it](mobile/README.md) |
| `assets/` | Fonts, icons and the scripts mu gives to agents |
| `vendor/` | Two GPUI crates with fixes and additions, listed in [Cargo.toml](Cargo.toml) |
| `examples/playground/` | A window for trying out interface pieces without the rest of mu |

Want to change something? Start with [CONTRIBUTING.md](CONTRIBUTING.md). To report a security problem, see [SECURITY.md](SECURITY.md).

## License

mu is released under the [MIT License](LICENSE). Third-party components are listed in [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md), with the licences of all Rust crates in [THIRD_PARTY_LICENSES.txt](THIRD_PARTY_LICENSES.txt). Claude, Codex, Gemini, Grok and Pi are trademarks of their respective owners; mu is an independent project and is not affiliated with them.
