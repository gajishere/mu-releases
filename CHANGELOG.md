# Changelog

All notable changes to mu are listed here. Versions follow [semantic versioning](https://semver.org).

## 0.2.0 (2026-12-18)

### Computer use
- Agents can now work in desktop apps: open one, read its window, click and type, without taking over your mouse or keyboard. Off by default; turn it on in Settings and mu downloads the driver (Cua Driver, MIT) once.
- Every app needs your approval first, on the same cards as other agent actions: once per app, and every time for launching an app or bringing a window to the front.
- Agents can record a window and check the frames, to test an animation or a flow in a running app.

### Motion
- A new opt-in **Fluid** animation feel beside Crisp, Snappy and Instant: composer focus and the Send-to-Stop morph, a thinking wave that hands off to the first words, streamed words that fade in, message arrival, tool cards that expand and collapse, and open and close transitions for menus, dialogs, Settings and notices.
- For every feel: the sessions sidebar, inspector and the Diff, Files and Live View drawers slide on a per-frame track. They reverse mid-slide, and the chat glides with them at a fixed width.
- Animations follow your display's refresh rate, or 60 FPS if you prefer.

### Chat
- A message rail beside the transcript to jump between your prompts, with floating jump controls and a Latest button that shows when the agent is working.
- When a reply ends on a yes/no offer, Tab fills "Yes, go ahead".

### Agents and models
- Agent Setup is a compact panel: grouped role menu, searchable model picker with custom ids, sliding effort control, and move left/right.
- Project Lead: one lead role whose jobs adapt to the rest of the setup.
- Claude stages use mu's approval cards.
- The lead is told when a worker diff it reviews was cut short.
- Redesigned provider shelf.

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
