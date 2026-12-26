# Changelog

All notable changes to mu are listed here. Versions follow [semantic versioning](https://semver.org).

## 0.6.0 (2026-12-26)

### New
- **Theme Studio.** Give mu your own look, down to single parts: backgrounds, gradients, pictures, message bubbles, message box, sidebar, cards, buttons, code, fonts, spacing and motion. Everything shows at once beside your chat, with undo, compare and a tool that finds the settings of whatever you point at.
- **Eight ready-made themes**, six chat styles, and a Quick Style that makes a whole theme from five colors or from your picture.
- **Share themes** as `.mutheme` files, and give each project its own.
- **mu keeps text readable.** It checks the contrast and corrects what is hard to read. A broken theme never keeps mu from starting.

- **Mu Design**, an optional add-on, off at first (Settings → MCP & Skills). It designs, builds and polishes web pages in several passes, shows three looks to choose from, and remembers your taste in a file on this PC. More workers make it faster and use more of your plan.

### Better
- **Handed-out work is never lost.** When a lead hands out tasks and the setup has no worker, mu tells you and the lead.
- **The lead sees how many workers are free**, and which roles are meant for visual work.
- **Questions can show a picture for each answer.**

Your present look stays exactly as it is until you choose a theme.

## 0.5.11 (2026-12-26)

### New
- **Give agents a key without showing it.** Type `/secret STRIPE_KEY` and paste the key into a hidden box. Agents use it by name: mu fills it in for the command that needs it and hides it in the output. An agent that needs a key can open the box itself. A key is forgotten when mu closes, or kept encrypted on your PC for that project. This prevents accidental leaks; it can't stop an agent that sets out to read the key.

### Fixes
- **Enter sends your message to Neko.** The chat box kept the key to itself, so nothing was sent.

## 0.5.10 (2026-12-26)

### Better
- **The hidden browser gives its memory back.** After 10 minutes without use it closes, and it reopens on the same page, still logged in, when an agent needs it. Before, it stayed open until you quit mu.

## 0.5.9 (2026-12-26)

### Fixes
- **Pages with 3D no longer keep the processor busy** while an agent looks at them. mu's hidden browser now uses the graphics card.

## 0.5.8 (2026-12-26)

### New
- **Workers can wait for each other.** The lead hands over one task list, and mu starts each task as soon as what it needs is done and a worker is free. A task can also start in the middle of another one, once that worker says a part is ready. What one worker changed is there for the next.
- **Any color as the background.** Settings → Appearance has **Custom** beside Void, Obsidian, Midnight and Paper. Pick or type a color, and text, panels and lines adjust so everything stays readable.
- **The lead can step in.** It can stop one worker, get an important result early, and give a task a time limit.

### Better
- **No task gets lost.** With more tasks than workers, the rest wait for their turn. Before, they were dropped without a word.
- **Each role keeps its own worker limit**, and 12 workers in Settings now really means 12. Before, mu stopped at 8.
- **Waiting workers say what they wait for**, and their time starts when they do.
- **A broken task list is reported to the lead** with what is wrong, instead of being ignored.
- **mu cleans up after workers.** When a worker is done, its build output is deleted. Its code and unsaved changes stay.

## 0.5.7 (2026-12-26)

### New
- **Claude Opus 5.6 and Sonnet 5.6** are in the model list, on the PC and on the phone. Opus and Sonnet 5.5 are still there as older models. Sessions set to the newest Opus or Sonnet now say 5.6.
- **Comment on lines in the changes panel (`Ctrl+D`).** Click a line or drag over several, write a note, and send all notes to the agent at once.
- **Agents can ask to work in another folder.** A card names the folder, and the session moves only when you say yes. A session without a folder has a **Choose folder…** button.

### Better
- **Running sessions are always at the top of the list**, above pinned ones.
- **The dot beside a session is a status light.** It pulses slowly while the agent works. Yellow means it waits for you, green that it finished, red that it failed. Green and red go away once you have opened the session and moved on.
- **A new session is ready to type in.** The message box has the focus right away.
- **Pi's workers get your `.env` files too**, and everything else listed in `.worktreeinclude`.
- **`Ctrl+L` jumps to the message box.** Live View is now `Ctrl+Shift+L`.
- **Check the work** takes one row instead of three.

### Fixes
- Sessions started from the phone get a real name instead of "Session 12".

## 0.5.6 (2026-12-25)

### Fixes
- **Gemini CLI can't change files in Plan mode or in read-only steps.** mu used to rely on your Gemini CLI settings there. Now it takes away the tools that write files or run commands, and doesn't start a Gemini CLI too old for that.
- Neko starts Claude without telemetry, like the rest of mu.
- The installer puts mu's licence files next to the app.

## 0.5.5 (2026-12-25)

### Fixes
- **mu starts on every PC.** Earlier versions could quit right after opening on any PC other than the one they were built on.
- **Claude's web search works when mu asks before commands.** It used to be refused without a word. Now searches run like other read-only tools, and opening a web page shows an approval card.
- The phone app no longer falls behind on a slow connection.

### Faster and lighter
- **The window opens about 12 times faster.** Getting to a working mu takes about half as long as before.
- **Saving writes only what changed**, about 4 KB for a small change instead of the whole history.
- **Claude with computer use starts with a much smaller first message**: about 14,000 tokens instead of 42,000 in our test. It loads the computer tools when it needs them.
- **Live View and pasted pictures give their memory back.** After 400 Live View pictures, mu used 177 MB instead of 2.2 GB.
- **The changes panel and long session lists stay quick**, also with hundreds of changed files or sessions.
- **A connected phone uses almost no data while nothing happens**: 0.06 to 8 MB an hour instead of 119.

> **Going back to an older version?** Quit mu from the tray first, so your latest changes are written where older versions look for them.

## 0.5.4 (2026-12-25)

### New
- **Agents can suggest separate tasks.** When an agent notices work that deserves its own session, it shows a card. Press **Start** and the task opens as its own session, listed under the one it came from and joined to it by a line. Click the arrow to fold the group away. **Dismiss** removes the suggestion.
- **Chats switch to Code by themselves.** When a chat needs your files, it carries on as a Code session. It asks which folder to use, unless you named one of your projects. Tested with Claude only so far.

### Better
- The models under the message box stay on one line. Those that don't fit shrink to their logo, and the lead model always keeps its full name.
- Pinned bots are just the cat and its name, without a box around them.

## 0.5.3 (2026-12-25)

### New
- **A new setup.** The first time you open mu, a cat walks you through it: pick the plans you have and mu installs their tools, sign in, choose your look with a live preview, and turn on extras such as computer use, the desktop bots or the phone app. Every step can be skipped. Already using mu? Press **Ctrl+K** and choose **Set up mu again**.
- **Lean or Full Claude, one click away.** The switch now sits in the message box instead of deep in Settings. Lean is faster and uses less of your plan; Full adds your own skills and MCP servers. It also tells you when a chat uses Full because a skill ran there.
- The installer has the same new look.

### Better
- **Corner radius** in **Settings → Appearance** now changes all of mu. Before, it only reached a few places. If you had picked Sharp or Soft, mu will look different after this update.
- When installing one tool fails, mu carries on with the others and says in plain words what went wrong.

### Removed
- The **Spatial** animation feel. If you used it, mu switches to Fluid and keeps your other settings.

## 0.5.2 (2026-12-25)

### New
- **Check the work.** mu runs your project's own tests and shows beside the changes what passed or failed. If the agent was working on a page on your PC, you also get a picture of it. Press the button in the side panel or type `/check`. `/check with <command>` picks the command, and **Check each time the agent finishes** does it for you.
- **Continue after a usage limit.** When a limit is used up, mu waits for it to reset and then carries on, as long as mu is open. **Stop** ends the wait. This is tested with a simulated Claude limit only so far.
- **Free up space** in **Settings → Keys & Config** removes folders left behind by old workers and by mu's browser. Work that was never added to your project stays unless you delete it yourself.

### Better
- The warning that a limit may run out is now a small alert that opens to show when, instead of a coloured line of text.
- Computer use has a newer driver (Cua Driver 0.85.0). mu downloads it once after the update if computer use is on.

### Fixes
- Computer use refuses a call that names two apps or windows, so approval for one can't reach the other. Clicking a spot on the whole desktop now asks for whole-screen approval.

## 0.5.1 (2026-12-24)

### Fixes
- Minimize, maximize and close work on the first click. Since 0.3.0 they stopped responding when the mouse had been still for a moment. Dragging the window by the top bar had the same problem.

### New
- Ask for a plan or a workflow and the answer holds a map: numbered steps, what leads to what, and one line on each. This works in chats too, and is tested with Claude only so far.

## 0.5.0 (2026-12-24)

### Faster, with fewer tokens
- Claude is ready before you send your first message, and stays open between messages.
- **Lean Claude mode** (on by default) sends Claude only the coding tools, a short system prompt and the MCP servers set up in mu. In our test, "hi" took about 13,000 tokens. Your `CLAUDE.md` still applies, and a chat where you run a `/skill` keeps everything.
- With lean mode on, Claude does not see your own MCP servers, skills and helper agents in other chats. To get them back, turn off **Settings → Providers → Lean Claude mode**.

### Sessions that carry on
- After a restart you chose, mu continues what was running. After a crash, it offers **Continue**.
- Runs recover from a dropped connection or an agent that crashed. This is untested with Grok.

### New
- **Ctrl+Shift+J** jumps to the next session that waits for your answer or approval.
- Usage limits warn you when, at the current pace, a limit runs out before it resets.
- List ignored files in `.worktreeinclude` and workers get them in their own copies of the project.
- Comment on lines in the changes review and send all comments to the agent together, or show only the last turn's changes.
- **Pick element** in the Live View attaches a picture, the HTML and the styles of what you click.

### Fixes
- Approve and Deny work on the first click.
- With approvals on, a Claude tool call that mu cannot check is now refused. Before, it could run.

## 0.4.0 (2026-12-23)

### Neko
- A small pixel cat that lives on your desktop, outside mu. Tell it what you want done, approve the plan once, and it works through it: wait for another app, run a command, ask a mu session, check the result, restart mu, notify you or put the PC to sleep.
- Off until you turn it on: click **Bots** in the sidebar and switch on **Show on the desktop**. Bots then start with Windows and keep working while mu is closed.
- Jobs can repeat at set times. Waiting uses no AI at all.
- Make several bots, each with its own name, coat, model, effort and rules. Pin them to the sidebar to open their chat.
- Commands that can delete something are marked, and Stop names the job it stops.

### Grok
- Connect Grok in **Settings → Providers & CLIs** by signing in through your browser, and use its models like any other. A SuperGrok or X Premium+ plan is recommended; the free plan has small limits. mu never uses a paid API key unless you allow it.
- Once Grok is connected, any agent can search posts on X and link to them. This is new, and has had little testing on the free plan.
- Usage limits on the desktop show your Grok plan.

### Pictures and videos
- Pictures and videos show right in the conversation, with a large view. Agents can show you screenshots, renders and clips.
- Ask any agent for a picture: mu makes it with your GPT, Gemini or Grok plan.

### mu in the background
- Closing the window now keeps mu and its runs going behind an icon beside the clock. To quit, right-click the icon and choose **Quit mu**. To make closing the window quit mu as before, turn off **Settings → Safety → Keep running when closed**. Bots run separately: turn them off in **Bots**.
- Notifications carry mu's name and icon, and clicking one opens its session.

### Smaller improvements
- The mouse wheel glides instead of jumping.
- Wide tables scroll sideways, and **Copy table** pastes into a spreadsheet as cells.
- Shift+Enter in a numbered list continues the numbers.
- Workers stay visible in Activity after the lead is done, and waiting workers are no longer counted as running.
- Softer shadows in light mode.

### Fixes
- Pressing Enter with the cursor in the middle of a message no longer splits it with a line break.
- The Chat icon shows again when the text beside it is long.

## 0.3.0 (2026-12-23)

### Research
- Ask a question and mu drafts a plan you can edit, sends several read-only researchers out at once, and writes a report with contents and linked sources.
- Choose the depth (quick, standard or deep) and where to look: the web, your project or only the sites you name.
- mu opens the report's links and has a fresh agent compare its key claims with the sources.
- Reports can hold charts, are saved in your project's `reports` folder and can be saved as PDF. Automations can run Research on a schedule.

### Chat
- A **Chat** side beside Code, for questions that don't need a project: one model with web search and a calculator. It can't read or change your files. "Continue in a project" turns a chat into a coding session.
- Math is drawn properly in every session.
- Ask how something in your project works and the answer opens with a **code map**: numbered steps that open the code at the right line.
- Every session opens at its newest message, and text you hadn't sent survives a restart.

### Agents and models
- Workers can run in the background while you keep talking to the lead.
- Hand a session to another lead model in the middle of the work, with its context.
- The context gauge shows the real size of the latest request, and automatic compacting can have its own limit for each model.
- New Claude models show up without a mu update.
- A stopped run no longer loses your message, and Claude carries on with a recap when its saved conversation is missing.

### Phone app (Android)
- **Settings → Safety → Phone app (Mu Mobile)** connects an Android phone to mu over an end-to-end encrypted link. It is off until you turn it on.
- The redesigned app opens on your sessions, with search, usage limits, changed files and approvals. A phone can only approve a command it was shown in full.
- Turning it on shows two codes to scan: one downloads the app, the other pairs your phone. The app file is also attached to this release.

### Look and speed
- A floating sidebar with a project filter and full session titles. Inter and Geist Mono are the default fonts.
- A new **Spatial** animation feel: menus and dialogs grow from the button that opened them. Crisp and Snappy are now part of **Fluid**.
- Long chats, switching sessions and animations take much less work to draw.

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
