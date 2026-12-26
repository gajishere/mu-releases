# mu phone protocol (version 2)

How the Android app and mu on the PC talk to each other.

Transport: iroh QUIC, ALPN `/mu/remote/1`, one bidi stream, newline-delimited JSON.
Phone hello `{"type":"hello","token","device_name"}` -> desktop `{"type":"welcome","host","peer_id"}` ->
initial `{"type":"snapshot","data":…}`; pushes `{"data":<snapshot>,"type":"snapshot"}` (350 ms ticker when
dirty; a slow phone gets only the newest one). With nothing new for 5 s the desktop sends a blank line: skip it,
but count it as a sign of life. Commands `{"id","action","params"}` -> `{"type":"reply","id","data"}`.
The snapshot is written by `serialize_remote_state_snapshot_json` in `src/ui/app/runtime_perf.rs`; commands are handled in
`src/ui/app/remote_cmds.rs`. Existing snapshot fields stay exactly as they are.

## Rule: changes only add. Old phones must keep working; a new phone must work with an old desktop.

## Versioning
- Phone hello adds `client: {proto: 2, app_version: "x.y.z", caps: [..]}` (desktop ignores unknown keys).
- Desktop `welcome` and every snapshot add: `proto: 2`, `caps: [..]`, `server_now_ms: u64` (epoch ms).
- caps: `"ctx","lead","activity","delegated","git","queue","sessions_meta","models","reply_errors","bypass","attention"`.
- Phone: no `proto` => legacy desktop, hide new UI. Reply `{ok:false,error:"Unknown remote action: X"}` => mark
  that command unsupported for the session.

## Snapshot fields added in version 2
- `sessions[]` gains `status: "idle"|"running"|"needs_approval"|"done"`, `pinned: bool`, `archived: bool`,
  `needs_input: bool`; list capped at 60, ordered pinned first then most recent. (Existing: id, title, project,
  branch, running, updated_at.)
- `active_session` gains:
  - `queued: u32`
  - `context: {used: u64, cap: u64, pct: f32}`
  - `lead: {wait: "tool"|"workers"|"model"|"approval"|null, tool?: {verb, target, since_ms}, model_ms, tool_ms,
    workers_ms, elapsed_ms}`
  - `activity: {total_ms, finished: bool, tracks: [{name, role, model, provider, outcome, model_ms, tool_ms,
    workers_ms, segs: [{kind, start_ms, end_ms|null}]}], tools: [{track, verb, target, start_ms, end_ms|null}]}`
    (max 64 tools, 200 segs total; ms relative to run start)
  - `diff: {files, added, removed, top: [{path, added, removed}]}` (top <= 20)
  - `delegated: [{id, parent_id, prompt_id?, wave, idx, role, model, provider, streaming, body_tail (<= 4 KB, tail of body),
    body_len, thinking: bool, tool_count, last_tool?: {verb, target}, duration, error?: string}]` (max 8, newest
    wave first). These are the worker chat bubbles (AgentTurns with `is_delegated_worker_id`), which stay
    filtered out of `entries`. A lead reuses one turn id for all its replies in a session, so turn ids in `entries`
    repeat and only prompt ids are unique; `prompt_id` is the last prompt before the bubble.
- `active_workers[]` gains `task, duration_ms, tokens, provider, activity: {phase, tool, arg, tool_started_ms,
  phase_started_ms, started_ms, last_event_ms, steps, model_ms, tool_ms, recent: [{tool,arg,ok,ms}] (<=5),
  slowest: [..] (<=3)}` (activity omitted when the worker reports none). Timestamps are desktop epoch ms; the
  phone uses `server_now_ms` as the clock anchor.
- prompt entries gain `id`; turn entries gain `body_truncated: bool`, `body_len`, `tokens_per_sec?`; tools gain
  nothing required here (see `tool_details` below). Turn `body` capped at 64 KB (tail kept, `body_truncated: true`). If the whole snapshot line
  would exceed 1.5 MB, drop oldest entries and set `active_session.truncated_older: true`.
- Details: `lead` and `activity` are `null` when the session has no run log
  (idle, never ran since the app started); `lead.tool.since_ms` is the RUN-RELATIVE start of the open tool
  (compare with `lead.elapsed_ms`); `lead.wait == "approval"` when the active session has a pending approval;
  `truncated_older` is always present (bool); `sessions[].status` is `needs_approval` for a session waiting on
  an approval, else `running` while it runs, else `done`/`idle`; archived sessions stay in the list (flag only);
  the 60-session cap always keeps the active session; `delegated[].error` is the text of the worker's failure
  note without the `Subagent failed: ` prefix.
- Snapshot top level adds `bypass: bool` (the desktop's current `safety.bypass_permissions`) and
  `attention: {seq: u64, kind: "approval"|"question"|"run_finished"|"run_failed"|null, session_id, title,
  text}`. `seq` increases by one for every new attention-worthy event in ANY session (an approval requested, a
  question asked, a run finished, a run failed; a run the user stopped is not an event) and the other fields
  describe the latest one; `seq` 0 / `kind` null / empty strings before the first event. `title` is the
  session title, `text` is single-line, <= 160 chars (approval title or command, the question, the first line
  of the final answer, or the error). The desktop baselines silently when a phone connects: an event only
  counts if it happens while connected, so a phone should treat the first `seq` it sees as its baseline and
  notify when `seq` grows afterwards. A non-active session's event wakes the push immediately.
- `server_now_ms` is the LAST key of the snapshot line.
- `pending_approval` unchanged: `{id, title, command, dangerous, origin}` + `pending_approval_queued`.

## Commands
All mutating commands accept optional `session_id`; if present and not the desktop's active session ->
`{ok:false,error:"session_mismatch"}` and nothing happens.
Every reply is `{ok: bool, error?: string, ...}`; replies that used to return state keep returning it under the
same keys as today.
New:
- `rename_session{session_id,title}` (title trimmed, <= 80 chars)
- `pin_session{session_id,pinned}`
- `archive_session{session_id,archived}` (never deletes)
- `compact{}` (same as the desktop Compact button; refused while running if the desktop refuses)
- `set_plan_mode{on}`
- `worker_output{worker_id}` -> `{ok, text (<= 48 KB), truncated}` read-only; accepts a Subagents row id or a
  delegated bubble id
- `entries_before{id,limit<=40}` -> `{ok, entries:[..same shape..], has_more}` read-only paging of older entries
- `models{}` -> `{ok, models:[{id, name, provider}], efforts:[..]}` read-only catalog
- `set_stage_model{stage: index, model_id, effort}` (only stage model + effort; never sandbox/trigger/bypass;
  refused while a run is active)
Semantics:
- `session_id` is a GUARD (mismatch -> `session_mismatch`) on send_prompt, stop, continue, approve,
  answer_question, cancel_worker, compact, set_plan_mode, set_stage_model. For `rename_session`,
  `pin_session`, `archive_session` it is the TARGET session (any session, required; unknown ->
  `session_not_found`). `new_session`, `select_session`, `upload_file`, `set_bypass`, the read-only commands
  take no guard.
- `rename_session` -> `{ok,title}` (error `empty_title`); `pin_session` -> `{ok,pinned}`; `archive_session` ->
  `{ok,archived}` (error `cannot_archive_only_visible_session` when the desktop refuses; archiving the active
  session moves the desktop's selection); `set_plan_mode` -> `{ok,plan_mode}`; `compact` -> `{ok}` or
  `run_active` while the session runs (the desktop button does not refuse, but compacting under a live run
  clears its memory).
- `entries_before{id}`: `id` is the id of a prompt or turn entry (notes have none; turn ids repeat, so prefer a
  prompt, a turn id means its last occurrence), entries come oldest first,
  `limit` defaults to 40, error `entry_not_found`. `worker_output` error `worker_not_found`.
- `set_stage_model` -> `{ok,stage,model:{id,name,provider},effort}`; errors `run_active`, `stage_not_found`,
  `unknown_model`, `unknown_effort`. `models` ids are the catalog's CLI ids; efforts are
  `low|medium|high|xhigh|max`.
- Attachments over 25 MB total: `{ok:false,error:"Attachments exceed the 25 MB total limit"}` (nothing written).
Changed (security):
- `approve`: `request_id` is REQUIRED (`{ok:false,error:"request_id_required"}`).
- `approve`: a phone never approves a command it was not shown whole. `pending_approval.command` is sent whole up
  to 128 KB (also when the snapshot is over budget); a longer one is refused with `{ok:false,error:<sentence>}`
  and can only be approved on the desktop. The same holds for a command the desktop had already shortened for its
  own card (last line `[truncated N chars]`). Denying always works.
- Bypass can be switched on from the phone, with a confirmation. `approve{approved:true,bypass:true}`
  WITHOUT `bypass_confirmed:true` changes nothing and does not approve: `{ok:false,error:"bypass_needs_confirm"}`
  (the phone shows its dialog and re-sends). With `bypass_confirmed:true` the request is approved, the desktop's
  bypass is switched on and saved, reply `{ok:true,bypass:true}`. `bypass` with `approved:false` is just a
  denial. New command `set_bypass{on:false}` turns bypass OFF (`{ok:true,bypass:false}`); `on:true` ->
  `{ok:false,error:"use_approve_with_confirm"}`. The policy lives in `remote_bypass_allowed()`; if it is ever
  switched off the reply carries `bypass_ignored:true` and the approve applies normally.
  Scope of approve + bypass: only the request whose `request_id` was confirmed is approved. Bypass applies to
  requests that arrive afterwards; any other request already waiting in the desktop's queue (which the phone
  never showed) stays pending and needs its own explicit decision. The phone's confirm dialog must say so.
  (The desktop's own bypass click still auto-approves non-dangerous queued items; the remote path does not.)
- `mu_control` is not available from the phone: it gets the unknown-action error.
- Line cap after handshake: 32 MB per command line (uploads are base64 inline), else close with an error; total
  attachments per prompt <= 25 MB decoded; saved in `<temp>/mu-attachments/mobile-uploads/`,
  pruned to 500 MB / 14 days.

## Sessions-first additions (still proto 2, additive, each behind its own cap)
New caps: `"any_session","needs_you","folders","diffs","held_queue","run_actions","missed"`. A phone uses a feature
only when the desktop lists its cap; an old phone never sends any of this. It sees two changes: a follow-up sent during a run (not
`steer`) is now held like the desktop's own queue (it survives Stop), and events that happen while no phone is
connected raise `attention.seq` too, so its first alert after a reconnect can be about one of those.

### `any_session`: work in a session without moving the desktop
- The SHOWN session is the one `active_session` in the snapshot describes. By default it is the desktop's active
  session. `view_session{session_id}` makes it another one; `view_session{session_id:null}` follows the desktop
  again. Reply `{ok,state}`, error `session_not_found`. The desktop's own selection, composer and scroll position
  do not change. The view is shared by every connected phone and is dropped when the last phone disconnects, when
  the session is deleted, and by `select_session` / `new_session` without `background`. The phone re-sends it
  after a reconnect.
- The snapshot adds top-level `desktop_session_id` (the desktop's own active session).
- Every guarded command, plus `worker_output` and `entries_before`, accepts `target:true` together with
  `session_id`: it then acts on THAT session (`session_not_found` when unknown). Without `target`, commands act on
  the shown session and `session_id` stays the guard it always was (`session_mismatch`).
### `needs_you`
- Snapshot top level adds `needs_you: [{session_id, title, approval, approval_queued, question}]` (<= 20, newest
  first, never an archived-and-idle session): every session with a pending approval or question. `approval` and
  `question` have the shapes of `pending_approval` / `pending_question`, or null. Here `approval.command` is cut
  at 4 KB and `approval.command_truncated` says so.
- `approve` with `target:true` says how much of the command this phone displayed: `command_bytes` (UTF-8 length). If
  that is not the length of the pending command, or it is absent and the command is over 4 KB, the reply is
  `{ok:false,error:"open_session_to_approve"}`: this phone never saw the rest.
  Denying always works. Every other `approve` rule applies unchanged (`request_id`, freshness, bypass confirm).
- `answer_question` accepts `question_id`; when present and not the pending one: `{ok:false,error:"stale_question"}`.
  `pending_question` gains `id`.
### `folders`
- `folders{}` -> `{ok, folders:[{path, name, branch}]}`: existing folders the desktop's own sessions already use,
  most recent first, <= 40.
- `new_session{folder, background:true}` -> `{ok, session_id}`. `folder` must be one that `folders` returns, or
  `""` for no folder; anything else -> `folder_not_allowed`. `background:true` keeps the desktop where it is and
  makes the new session the shown one. `new_session{}` behaves as before.
- `new_chat{}` -> `{ok, state}`: starts a chat (no project) and opens it on the desktop, like `new_session{}`.
  It has no cap: a desktop without it answers with the unknown-action error.
### `diffs` (read-only)
- `diff_files{session_id}` -> `{ok, files:[{path, added, removed, binary}], branch}` (<= 500) from the desktop's
  current diff, and asks the desktop to refresh it.
- `diff_file{session_id, path}` -> `{ok, path, lines:[{k, t}], truncated}`; `k` is `h` header, `c` context, `a`
  added, `r` removed, and `t` keeps git's leading sign (`+`, `-` or a space); <= 200 KB. `path` must equal a path from `diff_files` (`file_not_found`); no other file can be
  read. A path matching the desktop's protected globs -> `protected_file`.
### `held_queue`
- A follow-up sent from the phone during a run is held like the desktop's Queue mode, so it stays editable until
  the run ends. `active_session` adds `held: [{id, text (<= 2 KB), truncated, attachments}]` (<= 20).
- `queue_edit{id,text}`, `queue_remove{id}`, `queue_send_now{}` (only when nothing runs, else `run_active`);
  error `queue_item_not_found`. All three are guarded commands.
### `run_actions`
- `active_session` adds `actions: {review, retry, execute_plan}` (bools: allowed right now).
- `run_action{kind:"review"|"retry"|"execute_plan"}` (guarded) does what the desktop's button does. Errors
  `run_active`, `review_active`, `nothing_to_retry`, `no_plan`, `busy`. `execute_plan` works only in Plan mode and never lifts
  another mode (Research).
- `stop` also stops a background review when no run is active (as the desktop does).
- With the `check` cap, `run_action{kind:"check"}` too (see `check` below).
### `missed`: alerts for what happened while the phone was away
- `attention` adds `epoch` (string, new at each desktop start) and `recent: [{seq, kind, session_id, title, text,
  at_ms}]` (<= 20, oldest first). Events are now also recorded while no phone is connected.
- The phone stores the last `{epoch, seq}` it handled. On reconnect with the same epoch it alerts for `recent`
  items above that seq; with a new epoch, or on first pairing, it takes `seq` as its baseline. Nothing reaches
  the phone while the link is down: this catches up on the next connection, it is not a push service.

## Chats, modes, side tasks, tool details, pictures, checks (proto 2, additive)
New caps: `"chat","modes","tasks","tool_details","media","check"`. As above, a phone uses a feature only when the
desktop lists its cap. `chat_to_project`, `set_mode`, `start_task` and `dismiss_task` are guarded commands
(`session_id` guard, or `target:true`). `tool_details` and `media` are read-only like `worker_output`: they act on
the shown session; to read another one send `session_id` with `target:true`.

Older snapshot fields that are easy to get wrong: `quotas.claude|codex|gemini|grok` are
`{five_hour, weekly, monthly?, plan}` (`monthly` is left out when the plan has none; `grok` is left out until a
Grok account is connected), and top-level `stopped_by_user` is true when the last run can be continued, which
covers a run that was interrupted (mu closed or crashed) as well as one the user stopped.

### Snapshot additions
- `sessions[]` adds `chat: bool`, `mode: "build"|"plan"|"research"|"chat"`, `parent_id` (the session a side task
  was started from; left out when none).
- `active_session` adds:
  - `mode` (same strings).
  - `suggestion: string|null`: the suggested reply. Null while a question or approval is pending or a run is active.
  - `side_tasks: [{id, title, why}]`: tasks the agent suggested, waiting for the user.
  - `check: null | {state: "running"|"passed"|"failed"|"broken", command, headline, stale}`: "Check the work".
    `headline` is the outcome's one line, or why it could not run when `broken`; empty while running. `stale`:
    the changes are different now.
  - `actions.check: bool`: has a folder, no check running, no file operation, and there are changes or an
    earlier check.
- `pending_question.items[]` (also in `needs_you`) adds `header` (string, may be `""`), `descriptions` (parallel
  to `options`, may be empty) and `recommended` (index into `options`, or null). Answers still name options by
  their text. The card "Which folder is this project in?" (`header: "Switch to Code"`) is sent without its
  "Choose another folder…" option, which opens a dialog on the desktop. In `needs_you` a very large question
  loses its `descriptions` first.
- `quotas.pace: [{name, limit, reset, runs_out}]`: limits that run out before they reset at the current pace.
  `name` is `Claude|Codex|Gemini|Grok`, `limit` is `"5-hour"|"weekly"|"monthly"`, `reset` and `runs_out` are
  ready-to-show times. Left out when there are none. A change of the times alone is pushed at most once a minute.
- Tool lines in turn entries add `id`, `added`, `removed`, `details: bool` (there is stored input or output to
  fetch with `tool_details`).
- `pending_question.items[].pictures`: a picture path per option (parallel to `options`, `""` for one without; left
  out when none has one). Fetch each with `media{src: path}` while the question is open.
- Note and prompt entries add `media: [path]`: the pictures shown with them (left out when none). Fetch each with
  `media{src: path}`. `text` is unchanged (a prompt shows file names only). Turn bodies already carry
  `![alt](src)` in their markdown.

### Commands
- `new_session{chat:true, background:true}` -> `{ok, session_id}`: a new chat (no folder; `folder` is ignored)
  without moving the desktop; it becomes the shown session. Without `background` it opens on the desktop, as
  `new_chat{}` does, and replies `{ok, state}`.
- `chat_to_project{session_id, folder}` -> `{ok}`: what "Continue in a project" does; no run is started. `folder`
  must be one that `folders` returns, not `""`. Errors `not_a_chat`, `folder_not_allowed`, `run_active`, `busy`
  (a file operation is running).
- `set_mode{session_id, mode: "build"|"plan"|"research"}` -> `{ok, mode}`: works during a run, as the composer's
  mode button does. Errors `not_in_chat`, `unknown_mode`. `set_plan_mode` on a chat is now `not_in_chat`.
- `start_task{session_id, task_id}` -> `{ok, session_id}` (the new session, which runs the task; the shown
  session does not change). Errors `task_not_found`, `busy`. `dismiss_task{session_id, task_id}` -> `{ok}` or
  `task_not_found`.
- `run_action{kind:"check"}` -> `{ok}`: runs the project's check; follow it in `check`. Errors `no_folder`,
  `busy`.
- `tool_details{session_id, tool_id}` -> `{ok, verb, target, added, removed, lines: [string], truncated}`.
  `target` <= 8 KiB, all `lines` together <= 64 KiB. Errors `tool_not_found`, `protected_file` (the call names a
  file matching the desktop's protected globs). Tool ids of some agents repeat between turns: the latest wins.
  What `lines` holds depends on the agent, so show it as plain text:
  - Claude, Pi: one string, the call's input as JSON (not its output).
  - Codex shell commands: the first 6 lines of output. Codex file changes: the changed paths.
  - Gemini / Antigravity: the first 6 lines of output, or one string of raw output cut at 240 characters.
  - Grok: nothing (`details: false`). Some notices: one line of their own.
  `added` / `removed` count the lines starting with `+` / `-`, so they are 0 unless the text is a diff.
- `media{session_id, src}` -> `{ok, mime, base64, width, height}`: `src` must be exactly the destination of a
  picture in a turn body (without `<>` or title; percent-encoding is accepted), a path from an entry's `media` or
  one from the open question's `pictures`.
  Anything else, a network path, a protected or unreadable file, or a video -> `media_not_found`; a web address
  -> `not_local` (the desktop never fetches one; the phone may open it itself). At most 1600 px on the long side,
  JPEG (PNG when it has transparency); animations give their first frame.

## FFI events (mobile/mu_remote_ffi)
Every event JSON carries `conn: u64` (connection attempt id, increments per connect call). Event queue: bounded by
bytes; consecutive snapshots coalesce (only the newest snapshot is kept), `welcome`/`status`/`error`/`reply`
events are never evicted by snapshots.

## FFI surface (mobile/mu_remote_ffi, ABI 2)
All `*mut c_char` results are Rust-allocated: free with `mu_remote_free_string`. Inputs are borrowed (caller frees;
Dart: `toNativeUtf8()` + `malloc.free`). Invalid UTF-8 -> error code `invalid_utf8`; panics are caught.
```
u32   mu_remote_abi_version()                                    // 2
char* mu_remote_connect_v2(ticket, device_name, key_dir, app_version, caps_json) // ALWAYS returns JSON:
        {"ok":true,"conn":N}  |  {"ok":false,"conn":N,"kind":K,"code":C,"error":"msg"}   (also queued as status error)
char* mu_remote_connect(ticket, device_name, key_dir)            // legacy: NULL ok, else message
char* mu_remote_send(json_cmd)   // NULL ok, else {"ok":false,"error":"too_large|not_connected|invalid_json|busy|closed"}
char* mu_remote_poll_event()     // NULL when empty, else one event JSON
void  mu_remote_disconnect()     // cancels, purges the queue, closes the endpoint; NO events follow (fail your pending locally)
void  mu_remote_free_string(char*)
```
- `caps_json`: JSON array of strings. Hello sent: `{"type":"hello","token","device_name","client":{"proto":2,"app_version","caps"}}`.
- Each `connect` increments `conn` and cancels the previous attempt; the queue is purged and events of older `conn` are
  dropped, so the phone only ever sees the newest connection (the Dart binding also ignores `conn != current`).
- Commands: `{"id","action","params"}`; a line > 32 MB is refused locally (`too_large`). Replies are delivered as
  `{"type":"reply","id","data":{..},"conn"}`. No reply within 15 s -> `data:{"ok":false,"error":"timeout"}`; when the link
  drops every pending id gets `data:{"ok":false,"error":"disconnected"}` before the terminal status. Late replies are dropped.
- Events (all carry `conn`):
  - `{"type":"status","state":"connecting","host"}` (once, at connect)
  - `welcome` / `snapshot` / other desktop lines: passed through unchanged plus `conn`.
  - Desktop `{"type":"error","error"}` is passed through plus `kind`, `code`, `retryable`.
  - Terminal, exactly one per connection: `{"type":"status","state":"error"|"disconnected","kind","code","error","retryable","reason"?}`;
    `state:"error"` = never got `welcome`, `"disconnected"` = was connected. `reason`: `remote_closed|stale|timeout|network|protocol|panic`.
  - `kind`: `auth` (revoked/unauthorized/locked/expired; `retryable:false`: stop retrying and ask to re-pair), `network`,
    `timeout` (20 s dial+handshake budget, or no welcome), `stale` (no bytes for 20 s; desktop sends at least a blank line every <= 5 s),
    `protocol`, `internal` (incl. identity key codes `key_dir_missing|key_corrupt|key_unreadable|key_write_failed`: the key is
    never silently regenerated).
  - `{"type":"error","kind":"internal","code":"queue_overflow"}` if the reply queue (48 MB) overflowed; the dropped reply
    becomes `{"ok":false,"error":"overflow"}`.
- Queue: snapshots coalesce (newest only); welcome/status/error are never evicted.
- A `welcome`/`status`/`error` event over 4 KB is shrunk to a few short fields plus `truncated: true`; readers ignore the flag.
  `{"type":"error","kind":"protocol","code":"snapshot_too_large"}`: a snapshot over the native queue's 8 MiB limit was dropped
  (the link stays up; the next fitting snapshot clears the notice). Connect failures also use `abi_mismatch`
  (library ABI differs from the Dart binding, not retryable) and `arg_too_long` / `invalid_utf8` (bad ticket or
  device-name argument).
- Dart binding (`lib/ffi/mu_remote.dart`, `MuRemoteClient`): `MuRemoteClient.load()` (checks the ABI, throws
  `MuAbiMismatch`), `connect({ticket,deviceName,keyDir,appVersion,caps}) -> String?`, `lastConnectError` /
  `lastConnectFailure`, `sendRaw(String) -> String?` (null or error code), `pollRaw()` / `pollBytes()`, `conn`,
  `disconnect()`. It has no event loop: `FfiTransport` (`lib/transport/ffi_transport.dart`) polls it, matches replies
  to requests (`request(action, params) -> Future<Reply>`, never throws), decodes large lines off the UI isolate in
  event order and exposes `events`.
- Reply errors the phone maps to text: `timeout`, `disconnected`, `closed`, `not_connected`, `too_large`, `busy`,
  `invalid_json`, `overflow` (a dropped reply, also carries `kind:"internal"`), `session_mismatch`,
  `stale_approval`, `approval_too_fresh`, `bypass_needs_confirm`, `run_active`. `timeout`/`disconnected`/`closed` on
  `send_prompt` are AMBIGUOUS (the prompt may have been delivered): the phone says so and refreshes instead of
  offering a blind retry.
