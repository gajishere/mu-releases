# Changelog

All notable changes to mu are listed here. Versions follow [semantic versioning](https://semver.org).

## 0.1.0 (2026-12-17)

The first public release.

### Agents and models
- Run Claude Code, OpenAI Codex, Gemini CLI, Antigravity and Pi from one app, and switch engines with two clicks.
- Model chains: a lead, parallel workers in their own git worktrees, and a reviewer that checks the diff.
- First-run setup installs the agent CLIs you pick (Node.js too, if it's missing) and opens each one's sign-in.
- Install or update any agent CLI later from the Providers panel.

### Chat
- Live Steps checklist and Activity timeline at the end of the chat, so they never cover the conversation.
- Agent questions with option descriptions and a recommended choice; suggested replies that Tab fills and Enter sends.
- Edit and resend past prompts, Retry failed turns, Regenerate the last answer, copy any prompt.
- `path:line` links open the file at that line.
- Drag files onto the window to attach them.
- Find in chat (`Ctrl+F`).
- A Windows notification when a run finishes while mu is in the background.

### Everyday comfort
- Keyboard shortcuts for new session, switching sessions, stopping a run, zoom and more (`Ctrl+/` lists them all).
- Window size, the last session and unsent drafts are restored after a restart.
- Daily update check with a dot on the update button when a new version is out.
- Custom installer and uninstaller; a portable zip is also available.

### Reliability
- Only one copy of mu runs at a time, so two windows can't overwrite each other's sessions.
- Crashes are written to `crash.log` for bug reports.
- Many fixes to session state, long-output handling, the terminal and the browser worker.
