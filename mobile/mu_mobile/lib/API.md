# Dart core API (for the UI)

Everything below is plain Dart under `lib/protocol`, `lib/transport`, `lib/state`. No state-management package:
use `ValueListenableBuilder` / `Listenable.merge` / `ListenableBuilder`. Wire contract: `mobile/PROTOCOL.md`.

## Wiring (once, in `main`)

```dart
final core = await MuCore.create();      // never throws; core.initError set if the native lib is missing
await core.start();                      // loads settings, restores ticket, connects; registers lifecycle
runApp(MyApp(core: core));
// core.connection  ConnectionController (ChangeNotifier)
// core.store       SessionStore
// core.notifications NotificationService
// core.forget()    disconnect + clear ticket + clear cached state
```
Tests / desktop preview: `MuCore.create(transport: FakeTransport(), tickets: MemoryTicketStore(), notifications: NotificationService(tickets: t, backend: const NoopNotificationBackend()))`.
`FakeTransport.handshake(snapshot: map)` / `emitSnapshot(map)` / `responder = (action, params) => Reply?`.

## ConnectionController (`core.connection`)
- `state`: `ConnState.unpaired | connecting | connected | reconnecting | needsRepair | offline`
  - `unpaired`: show pairing. `needsRepair`: desktop revoked this phone (auth), retries stopped, ask to re-pair.
  - `offline`: not trying (app backgrounded without service, or a non-retryable error); `retryNow()` resumes.
- `host`, `lastError`, `lastErrorKind`, `attempt`, `nextRetryAt`, `isConnected`
- `pair(String ticket)` (QR / pasted), `forget()` (prefer `core.forget()`), `retryNow()`
- Backoff 2,4,8,16,32,60 s. Lifecycle is wired by `MuCore`; `setForeground(bool)`, `setKeepAlive(bool)` exist if you need them.

```dart
ListenableBuilder(listenable: core.connection, builder: (_, __) => switch (core.connection.state) {
  ConnState.unpaired => PairScreen(onTicket: core.connection.pair),
  ConnState.needsRepair => RepairBanner(onRepair: core.connection.pair, message: core.connection.lastError),
  _ => Shell(),
});
```

## SessionStore (`core.store`) - fine-grained `ValueListenable`s
Each one notifies only when its value changed (structural `==`; unchanged objects keep their instance).
`sessions` List<SessionSummary> (id,title,project,branch,status idle|running|needs_approval|done,pinned,archived,needsInput,updatedAt) ·
`activeId` · `header` SessionHeader (title,project,branch,running,reviewing,stoppedByUser,planMode,bypass,queued) ·
`entries` List<MuEntry> (PromptEntry | TurnEntry | NoteEntry; unchanged rows are `identical`, use as ListView keys/`==` to skip) ·
`checklist` (ChecklistItem.status pending|inProgress|done|failed) · `workers` (Worker + `activity`) · `delegated` (worker bubbles) ·
`approval` Approval? (id,title,command,dangerous,origin,queued) · `question` Question? · `nodes` (StageNode) ·
`lead` LeadInfo? · `context` ContextInfo? · `activity` ActivityTimeline? · `diff` DiffSummary? · `quotas` Quotas ·
`attention` Attention? · `caps` Caps (`caps.ctx/lead/activity/delegated/git/queue/sessionsMeta/models/replyErrors/attention/bypass`,
all false on a legacy desktop; hide that UI) · `hasOlder`, `loadingOlder` · `unsupported` Set<String> · `modelCatalog` ·
`snapshot` (whole thing, changes every tick: avoid).
Plain getters: `current` (MuSnapshot, incl. `bypass`, `planMode`, `running`), `sessionId`, `supports(action)`.

Live timers: `store.serverNowMs()` is the desktop clock advanced locally; `store.msSince(worker.activity.phaseStartedMs)`.
Drive a `Ticker`/`Timer.periodic(1s)` in the widget, never rebuild from the store for it.

```dart
ValueListenableBuilder<List<MuEntry>>(
  valueListenable: core.store.entries,
  builder: (_, entries, __) => ListView.builder(
    itemCount: entries.length,
    itemBuilder: (_, i) => switch (entries[i]) {
      PromptEntry e => PromptRow(e), TurnEntry e => TurnRow(e), NoteEntry e => NoteRow(e) },
  ),
);
if (core.store.hasOlder.value) core.store.loadOlder();      // entries_before paging, prepends in `entries`
```

## Commands (all `Future<Reply>`, never throw)
`Reply {ok, error, data}`; helpers `isUnsupported`, `isUnknownAction`, `isTimeout`, `isDisconnected`, `isSessionMismatch`,
`isStaleApproval`, `needsBypassConfirm`, `state`, `text`. There is no optimistic update: keep the composer text until `ok`.
`session_id` is attached automatically (omitted before the first snapshot); `approve` sends the pending `request_id` itself.

```dart
final r = await store.sendPrompt(text, steer: steer, attachments: [
  {'name': n, 'mime_type': mime, 'is_image': true, 'base64_data': base64Encode(bytes)}]);
if (r.ok) { composer.clear(); } else { toast(r.isTimeout ? 'Desktop did not answer' : r.error); }

final a = await store.approve(true, bypass: wantsBypass);
if (a.needsBypassConfirm && await confirmDialog()) await store.approve(true, bypass: true, bypassConfirmed: true);
```
Methods: `sendPrompt, stop, continueRun, cancelWorker(id), approve(bool,{bypass,bypassConfirmed}), answerQuestion(answers),
selectSession(id), newSession(), renameSession(id,title), pinSession(id,bool), archiveSession(id,bool), compact(),
setPlanMode(bool), workerOutput(id) -> reply.text, setStageModel(stage,modelId,effort), setBypassOff(), loadModels(), refresh(),
send(MuCommand)` (generic). Unsupported commands (legacy desktop, or an "Unknown remote action" reply once) resolve
instantly with `error == 'unsupported'` and are remembered in `unsupported` until the next welcome; check `store.supports('compact')` to hide buttons.
Answers for `answerQuestion`: `[{'question': q, 'selected': ['a','b']}, ...]`.

## Notifications (`core.notifications`)
- `supported` (false on Windows preview/tests: hide the toggle), `stayConnected` ValueNotifier<bool>, `permissionDenied` ValueNotifier<bool>.
- `await setStayConnected(true)` asks `POST_NOTIFICATIONS` then starts the foreground service; returns false if denied/failed
  (explain why in the UI). `setStayConnected(false)` stops it. Nothing is requested at startup.
- Attention notifications (approval/question = high, run finished = default) fire automatically while the app is backgrounded; tapping one
  selects that session (`MuCore.start` wires it).

```dart
ValueListenableBuilder<bool>(valueListenable: core.notifications.stayConnected, builder: (_, on, __) =>
  SwitchListTile(value: on, title: const Text('Stay connected in background'),
    onChanged: (v) async { final ok = await core.notifications.setStayConnected(v); if (!ok && v) toast('Notifications are blocked'); }));
```

### Additions (review round)
- `notifications.permissionState` ValueNotifier<NotifPermission> (`unknown|granted|denied|permanentlyDenied|unsupported`),
  `await ensurePermission()` / `refreshPermission()` (no prompt). Connecting never asks: only the
  "Stay connected" card, the Settings toggles and the test notification do. Settings shows
  `permissionState` and `stayStatus` as explanation lines; the plugins offer no "open notification settings" call, so the
  text points to Android Settings.
- `notifications.stayStatus` ValueNotifier<StayStatus> (`off|running|pausedByAndroid|gaveUpOffline`); `await onForeground()` restarts a paused service.
- Service stops on needsRepair/offline/unpaired, gives up after 30 min reconnecting (one notification), reports Android's timeout.
- `core.openSession(id)` / `core.pendingSession`: notification taps (and the launch notification) wait for the first
  connected snapshot. `core.openRequests` (ValueNotifier<int>) ticks on every call: the shell listens, shows the Chat tab
  and pops pushed routes.
- `connection.lastErrorCode` (`bad_ticket`, `key_corrupt`, `abi_mismatch`, `arg_too_long`, `snapshot_too_large`, ...) drives the
  banner copy (`connectionErrorText(kind, raw, host, code:)`). A malformed pasted ticket -> `needsRepair`, never saved.
  `snapshot_too_large` arrives as an error event while connected and clears with the next snapshot that fits.
- UI helpers: `humanError(reply)` / `humanErrorCode(code)` (every reply code), `refreshIfStale(store, reply)` (refresh after
  `session_mismatch` / `stale_approval`).
- Resume after >30 s in background (no service) probes with `state` (5 s); a failure forces `retryNow`.
- `store.draftFor(sid)`, `setDraft(sid, text)`, `clearDraft(sid)`; every command helper takes `{String? sessionId}` (capture it when the
  user starts composing / when the card is rendered); `approve(..., requestId:, sessionId:)`.
- `Reply.uncertain` (send_prompt timeout/disconnect: "may have been sent"; a refresh is triggered; the composer shows it
  instead of "Not sent"); `SessionStore.promptTimeout(bytes)`.
- `encodeAttachment(name:, mimeType:, bytes:, isImage:)` base64-encodes big files in an isolate.
- `kAppVersion` (`lib/state/app_version.dart`, `--dart-define=MU_APP_VERSION=`).

## Protocol layer
`MuSnapshot.parse(Object?, {previous})` never throws; `Caps.legacy`; `MuCommand.*` builders (every command in PROTOCOL.md);
`asStr/asInt/asDouble/asBool/asList/asMap/mapsOf` tolerant helpers; `FfiTransport(MuRemoteBinding(MuRemoteClient.load()))`.
