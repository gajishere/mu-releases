import 'dart:async';
import 'dart:convert';

import 'package:flutter/foundation.dart';

import '../protocol/protocol.dart';
import '../transport/scheduler.dart';
import '../transport/transport.dart';

/// Header fields of the active session (small, so a streaming token does not rebuild it).
class SessionHeader extends MuModel {
  const SessionHeader({
    this.id = '',
    this.title = '',
    this.project = '',
    this.branch = '',
    this.running = false,
    this.reviewing = false,
    this.stoppedByUser = false,
    this.planMode = false,
    this.bypass = false,
    this.queued = 0,
    this.mode = 'build',
  });
  static const SessionHeader none = SessionHeader();

  final String id, title, project, branch;

  /// `build|plan|research|chat`; an older desktop only tells Plan from the rest.
  final String mode;
  bool get chat => mode == 'chat';
  final bool running, reviewing, stoppedByUser, planMode, bypass;
  final int queued;

  @override
  List<Object?> get props =>
      [id, title, project, branch, running, reviewing, stoppedByUser, planMode, bypass, queued, mode];
}

class ModelOption extends MuModel {
  const ModelOption({required this.id, this.name = '', this.provider = ''});
  final String id, name, provider;
  @override
  List<Object?> get props => [id, name, provider];
}

class ModelCatalog extends MuModel {
  const ModelCatalog({this.models = const <ModelOption>[], this.efforts = const <String>[]});
  final List<ModelOption> models;
  final List<String> efforts;

  factory ModelCatalog.parse(Map<String, dynamic> m) => ModelCatalog(
        models: [
          for (final x in mapsOf(m['models']))
            if (asStr(x['id']).isNotEmpty)
              ModelOption(id: asStr(x['id']), name: asStr(x['name']), provider: asStr(x['provider'])),
        ],
        efforts: strList(m['efforts']),
      );

  @override
  List<Object?> get props => [models, efforts];
}

/// Extends the desktop clock: `server_now_ms` anchored to the local clock at receive time.
class ClockAnchor {
  const ClockAnchor(this.serverMs, this.localAt);
  final int serverMs;
  final DateTime localAt;
}

/// Holds the latest snapshot and exposes fine-grained listenables plus the command API.
///
/// Every `ValueListenable` only notifies when its value changed (structural equality, and
/// unchanged sub-objects keep their instance), so a streaming token in the transcript does not
/// rebuild the header, the composer or the approval card.
class SessionStore {
  SessionStore({required MuTransport transport, MuScheduler scheduler = const SystemScheduler()})
      : _transport = transport,
        _scheduler = scheduler {
    _sub = _transport.events.listen(_onEvent);
  }

  final MuTransport _transport;
  final MuScheduler _scheduler;
  late final StreamSubscription<TransportEvent> _sub;
  bool _disposed = false;

  // -- listenables ------------------------------------------------------------
  final ValueNotifier<MuSnapshot> _snapshot = ValueNotifier(MuSnapshot.empty);
  final ValueNotifier<Caps> _caps = ValueNotifier(Caps.legacy);
  final ValueNotifier<List<SessionSummary>> _sessions = ValueNotifier(const []);
  final ValueNotifier<String> _activeId = ValueNotifier('');
  final ValueNotifier<SessionHeader> _header = ValueNotifier(SessionHeader.none);
  final ValueNotifier<List<MuEntry>> _entries = ValueNotifier(const []);
  final ValueNotifier<List<ChecklistItem>> _checklist = ValueNotifier(const []);
  final ValueNotifier<List<Worker>> _workers = ValueNotifier(const []);
  final ValueNotifier<List<DelegatedTurn>> _delegated = ValueNotifier(const []);
  final ValueNotifier<Approval?> _approval = ValueNotifier(null);
  final ValueNotifier<Question?> _question = ValueNotifier(null);
  final ValueNotifier<List<StageNode>> _nodes = ValueNotifier(const []);
  final ValueNotifier<LeadInfo?> _lead = ValueNotifier(null);
  final ValueNotifier<ContextInfo?> _context = ValueNotifier(null);
  final ValueNotifier<ActivityTimeline?> _activity = ValueNotifier(null);
  final ValueNotifier<DiffSummary?> _diff = ValueNotifier(null);
  final ValueNotifier<Quotas> _quotas = ValueNotifier(Quotas.none);
  final ValueNotifier<Attention?> _attention = ValueNotifier(null);
  final ValueNotifier<bool> _hasOlder = ValueNotifier(false);
  final ValueNotifier<bool> _loadingOlder = ValueNotifier(false);
  final ValueNotifier<Set<String>> _unsupported = ValueNotifier(const <String>{});
  final ValueNotifier<ModelCatalog?> _catalog = ValueNotifier(null);
  final ValueNotifier<List<NeedsYou>> _needsYou = ValueNotifier(const []);
  final ValueNotifier<List<HeldMessage>> _held = ValueNotifier(const []);
  final ValueNotifier<RunActions> _actions = ValueNotifier(RunActions.none);
  final ValueNotifier<String> _suggestion = ValueNotifier('');
  final ValueNotifier<List<SideTask>> _sideTasks = ValueNotifier(const []);
  final ValueNotifier<CheckInfo?> _check = ValueNotifier(null);

  /// The whole snapshot. Changes on every tick: prefer the specific listenables below.
  ValueListenable<MuSnapshot> get snapshot => _snapshot;
  ValueListenable<Caps> get caps => _caps;
  ValueListenable<List<SessionSummary>> get sessions => _sessions;
  ValueListenable<String> get activeId => _activeId;
  ValueListenable<SessionHeader> get header => _header;

  /// Transcript: older pages (from [loadOlder]) followed by the live window. Unchanged rows keep
  /// their instance (`identical`), so a `ListView` can skip them.
  ValueListenable<List<MuEntry>> get entries => _entries;
  ValueListenable<List<ChecklistItem>> get checklist => _checklist;
  ValueListenable<List<Worker>> get workers => _workers;
  ValueListenable<List<DelegatedTurn>> get delegated => _delegated;
  ValueListenable<Approval?> get approval => _approval;
  ValueListenable<Question?> get question => _question;
  ValueListenable<List<StageNode>> get nodes => _nodes;
  ValueListenable<LeadInfo?> get lead => _lead;
  ValueListenable<ContextInfo?> get context => _context;
  ValueListenable<ActivityTimeline?> get activity => _activity;
  ValueListenable<DiffSummary?> get diff => _diff;
  ValueListenable<Quotas> get quotas => _quotas;
  ValueListenable<Attention?> get attention => _attention;
  ValueListenable<bool> get hasOlder => _hasOlder;
  ValueListenable<bool> get loadingOlder => _loadingOlder;

  /// Actions the connected desktop rejected as unknown (hide the matching UI).
  ValueListenable<Set<String>> get unsupported => _unsupported;
  ValueListenable<ModelCatalog?> get modelCatalog => _catalog;

  /// Every session waiting for the user, newest first. On a desktop without `needs_you` it is built from the shown
  /// session, so the home screen works the same (other sessions then only show their status).
  ValueListenable<List<NeedsYou>> get needsYou => _needsYou;
  ValueListenable<List<HeldMessage>> get held => _held;
  ValueListenable<RunActions> get actions => _actions;

  /// A likely next message, offered above the message box.
  ValueListenable<String> get suggestion => _suggestion;
  ValueListenable<List<SideTask>> get sideTasks => _sideTasks;
  ValueListenable<CheckInfo?> get check => _check;

  MuSnapshot get current => _snapshot.value;
  String get sessionId => _activeId.value;

  // -- clock -------------------------------------------------------------------
  ClockAnchor? _anchor;

  /// When the last snapshot arrived (local clock); null before the first one. Drives "Last update 2m ago".
  DateTime? get lastUpdateAt => _anchor?.localAt;

  /// Desktop "now" in epoch ms, advanced locally since the last snapshot (live timers).
  int serverNowMs() {
    final a = _anchor;
    final local = _scheduler.now();
    if (a == null) return local.millisecondsSinceEpoch;
    return a.serverMs + local.difference(a.localAt).inMilliseconds;
  }

  /// Milliseconds elapsed since desktop epoch time [serverEpochMs] (clamped at 0).
  int msSince(int serverEpochMs) {
    if (serverEpochMs <= 0) return 0;
    final d = serverNowMs() - serverEpochMs;
    return d < 0 ? 0 : d;
  }

  // -- ingest --------------------------------------------------------------------
  /// Everything shown once older pages were loaded (pages + live window); empty before that.
  List<MuEntry> _loaded = const [];
  bool _noMoreOlder = false;
  List<MuEntry>? _lastLive;

  void _onEvent(TransportEvent e) {
    switch (e) {
      case SnapshotEvent():
        applySnapshot(e.data);
      case WelcomeEvent():
        // A new connection may reach a newer/older desktop: forget what it rejected before.
        if (_unsupported.value.isNotEmpty) _unsupported.value = const <String>{};
        _reView = _viewing.isNotEmpty;
        _holdView = false;
      default:
        break;
    }
  }

  /// Applies a raw snapshot map (from the stream or a `state` reply).
  void applySnapshot(Map<String, dynamic> data) {
    if (_disposed) return;
    final prev = _snapshot.value;
    var next = MuSnapshot.parse(data, previous: prev);
    // The desktop drops the phone's view when the link drops, so the first snapshots of a new connection show the
    // desktop's own session. Ask for ours again and keep it on screen until the answer, so the composer and the
    // scroll position survive. Never on an older desktop: there it would move the PC's own screen.
    if (_reView) {
      _reView = false;
      if (next.caps.anySession && next.activeSessionId != _viewing) {
        _holdView = prev.activeSessionId == _viewing;
        final asked = _viewing;
        unawaited(openSession(asked).then((r) {
          if (!_holdView || _disposed) return;
          _holdView = false;
          if (!r.ok) unawaited(refresh());
        }));
      }
    }
    if (_holdView) {
      if (next.activeSessionId == _viewing) {
        _holdView = false;
      } else {
        next = next.keepingView(prev);
      }
    }
    if (next.serverNowMs != null) _anchor = ClockAnchor(next.serverNowMs!, _scheduler.now());
    final active = next.active;
    if (next.activeSessionId != prev.activeSessionId) {
      _loaded = const [];
      _noMoreOlder = false;
      _lastLive = null;
    }
    _snapshot.value = next;
    _caps.value = next.caps;
    _sessions.value = next.sessions;
    _activeId.value = next.activeSessionId;
    _header.value = SessionHeader(
      id: next.activeSessionId,
      title: active?.title ?? '',
      project: active?.project ?? '',
      branch: active?.branch ?? '',
      running: next.running,
      reviewing: next.reviewing,
      stoppedByUser: next.stoppedByUser,
      planMode: next.planMode,
      bypass: next.bypass,
      queued: active?.queued ?? 0,
      mode: switch (active?.mode ?? '') { '' => next.planMode ? 'plan' : 'build', final m => m },
    );
    final live = active?.entries ?? const <MuEntry>[];
    _entries.value = _merged(live);
    _checklist.value = active?.checklist ?? const [];
    _workers.value = active?.workers ?? const [];
    _delegated.value = active?.delegated ?? const [];
    _approval.value = active?.approval;
    _question.value = active?.question;
    _nodes.value = active?.nodes ?? const [];
    _lead.value = active?.lead;
    _context.value = active?.context;
    _activity.value = active?.activity;
    _diff.value = active?.diff;
    _quotas.value = next.quotas;
    _attention.value = next.attention;
    _hasOlder.value = _computeHasOlder(live, active?.truncatedOlder ?? false);
    _held.value = active?.held ?? const [];
    _actions.value = active?.actions ?? RunActions.none;
    _suggestion.value = active?.suggestion ?? '';
    _sideTasks.value = active?.sideTasks ?? const [];
    _check.value = active?.check;
    final listed = next.caps.needsYou ? next.needsYou : const <NeedsYou>[];
    _needsYou.value = [
            ...listed,
            // Also when an over-budget snapshot had to leave the list out.
            if (active != null &&
                (active.approval != null || active.question != null) &&
                !listed.any((n) => n.sessionId == active.id))
              NeedsYou(
                  sessionId: active.id, title: active.title, approval: active.approval, question: active.question),
          ];
  }

  /// The session the user opened on this phone ('' = whatever the desktop shows).
  String _viewing = '';
  bool _reView = false, _holdView = false;

  List<MuEntry> _merged(List<MuEntry> live) {
    if (_loaded.isEmpty) return live;
    if (identical(live, _lastLive)) return _loaded;
    _lastLive = live;
    // Line the live window up with what is loaded at its first prompt: turn ids repeat, prompt ids do not.
    // ponytail: a window without any prompt (40 notes in one run) drops the older pages; they load again.
    final k = live.indexWhere(_isPrompt);
    final j = k < 0 ? -1 : _loaded.lastIndexWhere((e) => _isPrompt(e) && e.id == live[k].id);
    _loaded = j < 0 ? const [] : [..._loaded.take(j - k < 0 ? 0 : j - k), ...live];
    if (_loaded.isEmpty) _noMoreOlder = false;
    return _loaded.isEmpty ? live : _loaded;
  }

  static bool _isPrompt(MuEntry e) => e is PromptEntry && e.id.isNotEmpty;

  bool _computeHasOlder(List<MuEntry> live, bool truncated) {
    if (_noMoreOlder || !supports('entries_before')) return false;
    if (current.caps.isLegacy) return false;
    return truncated || live.length >= 40 || _loaded.isNotEmpty;
  }

  // -- commands --------------------------------------------------------------------

  /// Whether the desktop is expected to understand [action] (legacy desktop: new commands no;
  /// otherwise until it answered "Unknown remote action").
  bool supports(String action) {
    if (_unsupported.value.contains(action)) return false;
    if (current.caps.isLegacy && MuCommand.proto2Only.contains(action)) return false;
    return true;
  }

  /// Sends any command. Resolves with the reply; the composer should keep its text until
  /// `reply.ok` and show `reply.error` otherwise. A snapshot in the reply (`state`) is applied.
  Future<Reply> send(MuCommand cmd, {Duration timeout = const Duration(seconds: 20)}) async {
    if (_disposed) return Reply.failure('closed');
    if (!supports(cmd.action)) return Reply.failure('unsupported');
    var params = cmd.params;
    if (params['session_id'] == '') {
      params = Map.of(params)..remove('session_id');
    } else if (cmd.targetable && current.caps.anySession) {
      params = {...params, 'target': true};
    }
    final r = await _transport.request(cmd.action, params, timeout: timeout);
    if (_disposed) return r;
    if (r.isUnknownAction) {
      _unsupported.value = {..._unsupported.value, cmd.action};
    }
    final st = r.ok ? r.state : null;
    if (st != null) applySnapshot(st);
    return r;
  }

  Future<Reply> refresh() => send(MuCommand.state());

  /// Dart-side timeout of a `send_prompt` whose line is about [payloadBytes] long: never shorter
  /// than the native one (15 s + 1 s per 100 KB, capped at 180 s) plus a 10 s grace, so the
  /// native reply (`timeout`) wins and the desktop's late answer is not misreported.
  static Duration promptTimeout(int payloadBytes) {
    final native = (15 + (payloadBytes + 102399) ~/ 102400).clamp(15, 180);
    final secs = native + 10;
    return Duration(seconds: secs < 20 ? 20 : secs);
  }

  /// [sessionId] is the guard id: pass the one captured when the user STARTED composing (the
  /// desktop answers `session_mismatch` if the active session moved meanwhile). Defaults to the
  /// current one. A timeout/disconnect reply comes back with `uncertain: true` (the prompt may
  /// have been delivered) and triggers a state refresh.
  Future<Reply> sendPrompt(
    String text, {
    bool steer = false,
    List<Map<String, dynamic>> attachments = const [],
    String? sessionId,
  }) async {
    var bytes = text.length + 256;
    for (final a in attachments) {
      final b = a['base64_data'];
      bytes += (b is String ? b.length : 0) + 128;
    }
    final r = await send(
      MuCommand.sendPrompt(text, sessionId: sessionId ?? this.sessionId, steer: steer, attachments: attachments),
      timeout: promptTimeout(bytes),
    );
    if (!r.isAmbiguousFailure) return r;
    if (!_disposed) unawaited(refresh());
    return r.asUncertain();
  }

  Future<Reply> stop({String? sessionId}) => send(MuCommand.stop(sessionId: sessionId ?? this.sessionId));
  Future<Reply> continueRun({String? sessionId}) =>
      send(MuCommand.continueRun(sessionId: sessionId ?? this.sessionId));
  Future<Reply> cancelWorker(String workerId, {String? sessionId}) =>
      send(MuCommand.cancelWorker(workerId, sessionId: sessionId ?? this.sessionId));

  /// Approves/denies a pending approval (its id is sent as `request_id`; default: the CURRENT one).
  /// Pass the [requestId] and [sessionId] that were on screen when the card was rendered, so a
  /// tap after the desktop moved on is refused (`stale_approval` / `session_mismatch`) instead of
  /// approving something else. Pass [bypass] to also request bypass-permissions; the desktop
  /// answers `bypass_needs_confirm` until you re-send with [bypassConfirmed] after the user confirmed.
  Future<Reply> approve(
    bool approved, {
    bool bypass = false,
    bool bypassConfirmed = false,
    String? requestId,
    String? sessionId,
    String? command,
  }) {
    final id = requestId ?? _approval.value?.id ?? '';
    if (id.isEmpty) return Future.value(Reply.failure('no_pending_approval'));
    return send(MuCommand.approve(
      requestId: id,
      approved: approved,
      sessionId: sessionId ?? this.sessionId,
      bypass: bypass,
      bypassConfirmed: bypassConfirmed,
      command: command ?? _approval.value?.command,
    ));
  }

  Future<Reply> answerQuestion(List<Map<String, dynamic>> answers, {String? sessionId, String questionId = ''}) =>
      send(MuCommand.answerQuestion(answers, sessionId: sessionId ?? this.sessionId, questionId: questionId));

  // -- drafts (in memory, per session) ------------------------------------------------

  final Map<String, String> _drafts = {};

  /// The unsent composer text of [sessionId] ('' if none).
  String draftFor(String sessionId) => _drafts[sessionId] ?? '';

  /// Remembers (or, for empty text, forgets) the draft of [sessionId].
  void setDraft(String sessionId, String text) {
    if (text.isEmpty) {
      _drafts.remove(sessionId);
    } else {
      _drafts[sessionId] = text;
    }
  }

  void clearDraft(String sessionId) => _drafts.remove(sessionId);

  /// Shows session [id] here. With `any_session` the desktop stays where it is; an older desktop can only show
  /// its own active session, so it switches too.
  Future<Reply> openSession(String id) {
    _viewing = id;
    if (!current.caps.anySession && id == sessionId) return Future.value(const Reply(ok: true));
    return send(current.caps.anySession ? MuCommand.viewSession(id) : MuCommand.selectSession(id));
  }

  /// Creates a session and shows it. Pass [folder] only when the desktop has `folders`.
  Future<Reply> newSession({String? folder}) async {
    final r = await send(MuCommand.newSession(folder: folder));
    if (r.ok) _viewing = asStr(r.data['session_id'], sessionId);
    return r;
  }

  /// Creates a chat (cap `chat`) and shows it.
  Future<Reply> newChat() async {
    final r = await send(MuCommand.newChat());
    if (r.ok) _viewing = asStr(r.data['session_id'], sessionId);
    return r;
  }

  Future<Reply> chatToProject(String id, String folder) => send(MuCommand.chatToProject(id, folder));
  Future<Reply> setMode(String mode, {String? sessionId}) =>
      send(MuCommand.setMode(mode, sessionId: sessionId ?? this.sessionId));
  Future<Reply> startTask(String taskId) => send(MuCommand.startTask(taskId, sessionId: sessionId));
  Future<Reply> dismissTask(String taskId) => send(MuCommand.dismissTask(taskId, sessionId: sessionId));
  Future<Reply> toolDetails(String toolId, {String? sessionId}) =>
      send(MuCommand.toolDetails(toolId, sessionId: sessionId ?? this.sessionId));

  /// Pictures already fetched, newest last. Only a few: they are up to 1600 px wide.
  final Map<String, Future<Uint8List?>> _media = {};

  /// A picture shown in the open session; null when the desktop does not hand it out.
  Future<Uint8List?> media(String src) {
    final sid = sessionId, key = '$sid|$src';
    final known = _media.remove(key);
    if (known != null) return _media[key] = known;
    if (_media.length >= 24) _media.remove(_media.keys.first);
    return _media[key] = () async {
      final r = await send(MuCommand.media(src, sessionId: sid), timeout: const Duration(seconds: 40));
      if (r.ok) return base64Decode(asStr(r.data['base64']));
      // A lost link is not an answer: ask again next time.
      if (r.isAmbiguousFailure || r.isDisconnected) unawaited(_media.remove(key));
      return null;
    }();
  }

  Future<List<MuFolder>?> folders() async {
    final r = await send(MuCommand.folders());
    return r.ok ? [for (final f in mapsOf(r.data['folders'])) MuFolder.parse(f)] : null;
  }

  Future<Reply> diffFiles(String sessionId) => send(MuCommand.diffFiles(sessionId));
  Future<Reply> diffFile(String sessionId, String path) => send(MuCommand.diffFile(sessionId, path));
  Future<Reply> queueEdit(String id, String text) => send(MuCommand.queueEdit(id, text, sessionId: sessionId));
  Future<Reply> queueRemove(String id) => send(MuCommand.queueRemove(id, sessionId: sessionId));
  Future<Reply> queueSendNow() => send(MuCommand.queueSendNow(sessionId: sessionId));
  Future<Reply> runAction(String kind, {String? sessionId}) =>
      send(MuCommand.runAction(kind, sessionId: sessionId ?? this.sessionId));
  Future<Reply> renameSession(String id, String title) => send(MuCommand.renameSession(id, title));
  Future<Reply> pinSession(String id, bool pinned) => send(MuCommand.pinSession(id, pinned));
  Future<Reply> archiveSession(String id, bool archived) => send(MuCommand.archiveSession(id, archived));
  Future<Reply> compact({String? sessionId}) =>
      send(MuCommand.compact(sessionId: sessionId ?? this.sessionId));
  Future<Reply> setPlanMode(bool on, {String? sessionId}) =>
      send(MuCommand.setPlanMode(on, sessionId: sessionId ?? this.sessionId));
  Future<Reply> workerOutput(String workerId) => send(MuCommand.workerOutput(workerId, sessionId: sessionId));
  Future<Reply> setStageModel(int stage, String modelId, String effort, {String? sessionId}) =>
      send(MuCommand.setStageModel(stage, modelId, effort, sessionId: sessionId ?? this.sessionId));
  Future<Reply> setBypassOff() => send(MuCommand.setBypassOff());

  /// Fetches (and caches) the model catalog; null when unsupported or failed.
  Future<ModelCatalog?> loadModels({bool force = false}) async {
    if (!force && _catalog.value != null) return _catalog.value;
    final r = await send(MuCommand.models());
    if (!r.ok || _disposed) return _disposed ? null : _catalog.value;
    return _catalog.value = ModelCatalog.parse(r.data);
  }

  /// Pages one more block of older entries (`entries_before`). Returns the reply (null if
  /// nothing to do / already loading).
  Future<Reply?> loadOlder() async {
    if (_loadingOlder.value || !_hasOlder.value) return null;
    final shown = _entries.value;
    var at = shown.indexWhere(_isPrompt);
    if (at < 0) at = shown.indexWhere((e) => e.id.isNotEmpty);
    if (at < 0) return null;
    final first = shown[at];
    final sid = sessionId;
    _loadingOlder.value = true;
    try {
      final r = await send(MuCommand.entriesBefore(first.id, sessionId: sid));
      if (_disposed || sid != sessionId) return r; // disposed / session changed meanwhile
      if (r.ok) {
        final page = MuEntry.parseList(r.data['entries']);
        // The page ends right before [first]; what is shown above it is in the page again.
        final now = _entries.value;
        final cut = now.indexWhere((e) => e.id == first.id && e.kind == first.kind);
        final live = current.active?.entries ?? const <MuEntry>[];
        if (page.isNotEmpty && cut >= 0) {
          _loaded = [...page, ...now.skip(cut)];
          _lastLive = live;
          _entries.value = _loaded;
        }
        _noMoreOlder = !asBool(r.data['has_more']) || page.isEmpty;
        _hasOlder.value = _computeHasOlder(live, current.active?.truncatedOlder ?? false);
      }
      return r;
    } finally {
      if (!_disposed) _loadingOlder.value = false;
    }
  }

  /// Back to the empty state (call after forgetting the desktop).
  void reset() {
    if (_disposed) return;
    _drafts.clear();
    _media.clear();
    _viewing = '';
    _reView = _holdView = false;
    _loaded = const [];
    _noMoreOlder = false;
    _lastLive = null;
    _anchor = null;
    _unsupported.value = const <String>{};
    _catalog.value = null;
    applySnapshot(const <String, dynamic>{});
  }

  void dispose() {
    if (_disposed) return;
    _disposed = true;
    unawaited(_sub.cancel());
    for (final n in <ChangeNotifier>[
      _snapshot, _caps, _sessions, _activeId, _header, _entries, _checklist, _workers, _delegated,
      _approval, _question, _nodes, _lead, _context, _activity, _diff, _quotas, _attention,
      _hasOlder, _loadingOlder, _unsupported, _catalog, _needsYou, _held, _actions,
      _suggestion, _sideTasks, _check,
    ]) {
      n.dispose();
    }
  }
}
