/// Immutable, tolerant models of the desktop snapshot (legacy + proto 2). See mobile/PROTOCOL.md.
///
/// Parsing never throws: any missing or wrong-typed field falls back to a neutral default.
/// All models have structural equality, so the UI can compare/skip unchanged values.
library;

import 'json_utils.dart';

abstract class MuModel {
  const MuModel();
  List<Object?> get props;

  @override
  bool operator ==(Object other) =>
      identical(this, other) ||
      (other is MuModel && other.runtimeType == runtimeType && deepEq(props, other.props));

  @override
  int get hashCode => Object.hash(runtimeType, deepHash(props));
}

// ---------------------------------------------------------------------------
// capabilities
// ---------------------------------------------------------------------------

/// What the desktop announced. A legacy desktop (no `proto`) reports everything unsupported.
class Caps extends MuModel {
  const Caps({this.proto = 0, this.names = const <String>{}});

  /// Desktop without proto 2: all new features off.
  static const Caps legacy = Caps();

  final int proto;
  final Set<String> names;

  factory Caps.parse(Map<String, dynamic> m) {
    final proto = asInt(m['proto']);
    if (proto <= 0) return Caps.legacy;
    return Caps(proto: proto, names: strList(m['caps']).toSet());
  }

  bool get isLegacy => proto <= 0;
  bool has(String cap) => proto > 0 && names.contains(cap);

  bool get ctx => has('ctx');
  bool get lead => has('lead');
  bool get activity => has('activity');
  bool get delegated => has('delegated');
  bool get git => has('git');
  bool get queue => has('queue');
  bool get sessionsMeta => has('sessions_meta');
  bool get models => has('models');
  bool get replyErrors => has('reply_errors');
  bool get attention => has('attention');
  bool get bypass => has('bypass');

  /// Work in a session without moving the desktop (`view_session`, `target:true`).
  bool get anySession => has('any_session');
  bool get needsYou => has('needs_you');
  bool get folders => has('folders');
  bool get diffs => has('diffs');
  bool get heldQueue => has('held_queue');
  bool get runActions => has('run_actions');

  /// `new_session{chat:true}` and `chat_to_project`.
  bool get chat => has('chat');

  /// `set_mode`: Build, Plan and Research.
  bool get modes => has('modes');
  bool get tasks => has('tasks');
  bool get toolDetails => has('tool_details');
  bool get media => has('media');
  bool get check => has('check');

  @override
  List<Object?> get props => [proto, (names.toList()..sort())];
}

// ---------------------------------------------------------------------------
// sessions
// ---------------------------------------------------------------------------

class SessionSummary extends MuModel {
  const SessionSummary({
    required this.id,
    this.title = '',
    this.project = '',
    this.branch = '',
    this.running = false,
    this.updatedAt = '',
    this.status = 'idle',
    this.pinned = false,
    this.archived = false,
    this.needsInput = false,
    this.chat = false,
    this.mode = '',
    this.parentId = '',
  });

  final String id, title, project, branch, updatedAt;

  /// `build|plan|research|chat` ('' on an older desktop).
  final String mode;

  /// The session this one was started from ('' for none).
  final String parentId;
  final bool chat;

  /// `idle|running|needs_approval|done` (derived from `running` on a legacy desktop).
  final String status;
  final bool running, pinned, archived, needsInput;

  factory SessionSummary.parse(Map<String, dynamic> m) {
    final running = asBool(m['running']);
    final st = asStr(m['status']);
    return SessionSummary(
      id: asStr(m['id']),
      title: asStr(m['title']),
      project: asStr(m['project']),
      branch: _branch(m),
      running: running,
      updatedAt: asStr(m['updated_at']),
      status: st.isNotEmpty ? st : (running ? 'running' : 'idle'),
      pinned: asBool(m['pinned']),
      archived: asBool(m['archived']),
      needsInput: asBool(m['needs_input']),
      chat: asBool(m['chat']),
      mode: asStr(m['mode']),
      parentId: asStr(m['parent_id']),
    );
  }

  @override
  List<Object?> get props =>
      [id, title, project, branch, running, updatedAt, status, pinned, archived, needsInput, chat, mode, parentId];
}

// ---------------------------------------------------------------------------
// entries
// ---------------------------------------------------------------------------

class ToolCall extends MuModel {
  const ToolCall({this.verb = '', this.target = '', this.id = '', this.added = 0, this.removed = 0, this.details = false});
  final String verb, target, id;
  final int added, removed;

  /// Its lines can be read with `tool_details`.
  final bool details;

  factory ToolCall.parse(Map<String, dynamic> m) => ToolCall(
        verb: asStr(m['verb']),
        target: asStr(m['target']),
        id: asStr(m['id']),
        added: asInt(m['added']),
        removed: asInt(m['removed']),
        details: asBool(m['details']),
      );

  @override
  List<Object?> get props => [verb, target, id, added, removed, details];
}

/// A transcript row: [PromptEntry], [TurnEntry] or [NoteEntry].
sealed class MuEntry extends MuModel {
  const MuEntry();

  /// Empty for legacy prompts and notes. Only a prompt's id is unique: a lead reuses one id for every reply.
  String get id;
  String get kind;

  static MuEntry? parse(Map<String, dynamic> m) {
    switch (asStr(m['kind'])) {
      case 'prompt':
        return PromptEntry(
          id: asStr(m['id']),
          text: asStr(m['text']),
          time: asStr(m['time']),
          badge: asStr(m['badge']),
          media: strList(m['media']),
        );
      case 'turn':
        return TurnEntry(
          id: asStr(m['id']),
          role: asStr(m['role']),
          model: asStr(m['model']),
          provider: asStr(m['provider']),
          effort: asStr(m['effort']),
          body: asStr(m['body']),
          duration: asStr(m['duration']),
          tokens: asStr(m['tokens']),
          streaming: asBool(m['streaming']),
          thinking: asBool(m['thinking']),
          thinkingMs: asInt(m['thinking_ms']),
          thoughtText: asStr(m['thought_text']),
          tools: [for (final t in mapsOf(m['tools'])) ToolCall.parse(t)],
          bodyTruncated: asBool(m['body_truncated']),
          bodyLen: asInt(m['body_len'], asStr(m['body']).length),
          tokensPerSec: m['tokens_per_sec'] == null ? null : asDouble(m['tokens_per_sec']),
        );
      case 'note':
        return NoteEntry(text: asStr(m['text']), isError: asBool(m['is_error']), media: strList(m['media']));
      default:
        return null;
    }
  }

  /// Parses a list of entry maps, dropping unknown kinds.
  static List<MuEntry> parseList(Object? v) =>
      [for (final m in mapsOf(v)) if (parse(m) case final e?) e];

  /// Re-uses the instances of [prev] for every entry of [next] that did not change, and returns
  /// [prev] itself when nothing changed at all.
  static List<MuEntry> reuse(List<MuEntry> prev, List<MuEntry> next) {
    if (prev.isEmpty) return next;
    final byId = <String, MuEntry>{
      for (final e in prev)
        if (e.id.isNotEmpty) e.id: e,
    };
    final noId = [for (final e in prev) if (e.id.isEmpty) e];
    var allSame = prev.length == next.length;
    final out = <MuEntry>[];
    for (var i = 0; i < next.length; i++) {
      final e = next[i];
      MuEntry? cand;
      if (e.id.isNotEmpty) {
        cand = byId[e.id];
      } else {
        for (final p in noId) {
          if (p == e) {
            cand = p;
            break;
          }
        }
      }
      final r = (cand != null && cand == e) ? cand : e;
      if (allSame && !identical(r, prev[i])) allSame = false;
      out.add(r);
    }
    return allSame ? prev : out;
  }
}

class PromptEntry extends MuEntry {
  const PromptEntry({this.id = '', this.text = '', this.time = '', this.badge = '', this.media = const <String>[]});
  @override
  final String id;
  final String text, time, badge;

  /// Pictures shown with it, as paths on the desktop.
  final List<String> media;
  @override
  String get kind => 'prompt';
  @override
  List<Object?> get props => [id, text, time, badge, media];
}

class TurnEntry extends MuEntry {
  const TurnEntry({
    this.id = '',
    this.role = '',
    this.model = '',
    this.provider = '',
    this.effort = '',
    this.body = '',
    this.duration = '',
    this.tokens = '',
    this.streaming = false,
    this.thinking = false,
    this.thinkingMs = 0,
    this.thoughtText = '',
    this.tools = const <ToolCall>[],
    this.bodyTruncated = false,
    this.bodyLen = 0,
    this.tokensPerSec,
  });

  @override
  final String id;
  final String role, model, provider, effort, body, duration, tokens, thoughtText;
  final bool streaming, thinking, bodyTruncated;
  final int thinkingMs, bodyLen;
  final List<ToolCall> tools;
  final double? tokensPerSec;

  @override
  String get kind => 'turn';
  @override
  List<Object?> get props => [
        id, role, model, provider, effort, body, duration, tokens, streaming, thinking,
        thinkingMs, thoughtText, tools, bodyTruncated, bodyLen, tokensPerSec,
      ];
}

class NoteEntry extends MuEntry {
  const NoteEntry({this.text = '', this.isError = false, this.media = const <String>[]});
  final String text;
  final List<String> media;
  final bool isError;
  @override
  String get id => '';
  @override
  String get kind => 'note';
  @override
  List<Object?> get props => [text, isError, media];
}

// ---------------------------------------------------------------------------
// checklist, workers, delegated
// ---------------------------------------------------------------------------

enum ChecklistStatus { pending, inProgress, done, failed }

class ChecklistItem extends MuModel {
  const ChecklistItem({this.title = '', this.status = ChecklistStatus.pending});
  final String title;
  final ChecklistStatus status;

  factory ChecklistItem.parse(Map<String, dynamic> m) {
    final s = asStr(m['status']).toLowerCase().replaceAll('-', '_');
    return ChecklistItem(
      title: asStr(m['title']),
      status: switch (s) {
        'done' || 'completed' || 'complete' => ChecklistStatus.done,
        'in_progress' || 'inprogress' || 'running' || 'active' => ChecklistStatus.inProgress,
        'failed' || 'error' => ChecklistStatus.failed,
        _ => ChecklistStatus.pending,
      },
    );
  }

  @override
  List<Object?> get props => [title, status];
}

class WorkerAction extends MuModel {
  const WorkerAction({this.tool = '', this.arg = '', this.ok = true, this.ms = 0});
  final String tool, arg;
  final bool ok;
  final int ms;

  factory WorkerAction.parse(Map<String, dynamic> m) => WorkerAction(
        tool: asStr(m['tool']),
        arg: asStr(m['arg']),
        ok: asBool(m['ok'], true),
        ms: asInt(m['ms']),
      );

  @override
  List<Object?> get props => [tool, arg, ok, ms];
}

class WorkerActivity extends MuModel {
  const WorkerActivity({
    this.phase = '',
    this.tool = '',
    this.arg = '',
    this.toolStartedMs = 0,
    this.phaseStartedMs = 0,
    this.startedMs = 0,
    this.lastEventMs = 0,
    this.steps = 0,
    this.modelMs = 0,
    this.toolMs = 0,
    this.recent = const <WorkerAction>[],
    this.slowest = const <WorkerAction>[],
  });

  /// `starting|model|tool|approval|idle`
  final String phase, tool, arg;

  /// Desktop epoch ms; compare against the snapshot clock (`SessionStore.serverNowMs`).
  final int toolStartedMs, phaseStartedMs, startedMs, lastEventMs;
  final int steps, modelMs, toolMs;
  final List<WorkerAction> recent, slowest;

  factory WorkerActivity.parse(Map<String, dynamic> m) => WorkerActivity(
        phase: asStr(m['phase']),
        tool: asStr(m['tool']),
        arg: asStr(m['arg']),
        toolStartedMs: asInt(m['tool_started_ms']),
        phaseStartedMs: asInt(m['phase_started_ms']),
        startedMs: asInt(m['started_ms']),
        lastEventMs: asInt(m['last_event_ms']),
        steps: asInt(m['steps']),
        modelMs: asInt(m['model_ms']),
        toolMs: asInt(m['tool_ms']),
        recent: [for (final a in mapsOf(m['recent'])) WorkerAction.parse(a)],
        slowest: [for (final a in mapsOf(m['slowest'])) WorkerAction.parse(a)],
      );

  @override
  List<Object?> get props => [
        phase, tool, arg, toolStartedMs, phaseStartedMs, startedMs, lastEventMs, steps, modelMs,
        toolMs, recent, slowest,
      ];
}

class Worker extends MuModel {
  const Worker({
    required this.id,
    this.role = '',
    this.model = '',
    this.status = '',
    this.preview = '',
    this.changedFiles = 0,
    this.task = '',
    this.durationMs = 0,
    this.tokens = 0,
    this.provider = '',
    this.activity,
  });

  final String id, role, model, status, preview, task, provider;
  final int changedFiles, durationMs, tokens;
  final WorkerActivity? activity;

  factory Worker.parse(Map<String, dynamic> m) => Worker(
        id: asStr(m['id']),
        role: asStr(m['role']),
        model: asStr(m['model']),
        status: asStr(m['status']),
        preview: asStr(m['preview']),
        changedFiles: asInt(m['changed_files']),
        task: asStr(m['task']),
        durationMs: asInt(m['duration_ms']),
        tokens: asInt(m['tokens']),
        provider: asStr(m['provider']),
        activity: m['activity'] is Map ? WorkerActivity.parse(asMap(m['activity'])) : null,
      );

  @override
  List<Object?> get props =>
      [id, role, model, status, preview, changedFiles, task, durationMs, tokens, provider, activity];
}

/// A delegated worker chat bubble (filtered out of `entries` by the desktop).
class DelegatedTurn extends MuModel {
  const DelegatedTurn({
    required this.id,
    this.parentId = '',
    this.promptId = '',
    this.wave = 0,
    this.idx = 0,
    this.role = '',
    this.model = '',
    this.provider = '',
    this.streaming = false,
    this.bodyTail = '',
    this.bodyLen = 0,
    this.thinking = false,
    this.toolCount = 0,
    this.lastTool,
    this.duration = '',
    this.error = '',
  });

  /// The last prompt before this bubble ('' on older desktops).
  final String promptId;
  final String id, parentId, role, model, provider, bodyTail, duration, error;
  final int wave, idx, bodyLen, toolCount;
  final bool streaming, thinking;
  final ToolCall? lastTool;

  bool get hasError => error.isNotEmpty;

  factory DelegatedTurn.parse(Map<String, dynamic> m) => DelegatedTurn(
        id: asStr(m['id']),
        parentId: asStr(m['parent_id']),
        promptId: asStr(m['prompt_id']),
        wave: asInt(m['wave']),
        idx: asInt(m['idx']),
        role: asStr(m['role']),
        model: asStr(m['model']),
        provider: asStr(m['provider']),
        streaming: asBool(m['streaming']),
        bodyTail: asStr(m['body_tail']),
        bodyLen: asInt(m['body_len']),
        thinking: asBool(m['thinking']),
        toolCount: asInt(m['tool_count']),
        lastTool: m['last_tool'] is Map ? ToolCall.parse(asMap(m['last_tool'])) : null,
        duration: asStr(m['duration']),
        error: asStr(m['error']),
      );

  @override
  List<Object?> get props => [
        id, parentId, promptId, wave, idx, role, model, provider, streaming, bodyTail, bodyLen, thinking,
        toolCount, lastTool, duration, error,
      ];
}

// ---------------------------------------------------------------------------
// approval, question, nodes
// ---------------------------------------------------------------------------

class Approval extends MuModel {
  const Approval({
    required this.id,
    this.title = '',
    this.command = '',
    this.dangerous = false,
    this.origin = '',
    this.queued = 0,
    this.commandTruncated = false,
  });

  final String id, title, command, origin;
  final bool dangerous;

  /// Further approvals waiting behind this one (`pending_approval_queued`).
  final int queued;

  /// Only part of the command is here (`needs_you`): it can be denied, but must be opened to be approved.
  final bool commandTruncated;
  static final RegExp _cutMark = RegExp(r'\n\[(truncated \d+ chars|cut: approve this on the desktop)\]$');

  static Approval? parse(Object? v, int queued) {
    if (v is! Map) return null;
    final m = asMap(v);
    final id = asStr(m['id']);
    if (id.isEmpty) return null;
    return Approval(
      id: id,
      title: asStr(m['title']),
      command: asStr(m['command']),
      dangerous: asBool(m['dangerous']),
      origin: asStr(m['origin']),
      queued: queued,
      // The desktop may also have shortened it before sending; its last line says so.
      commandTruncated: asBool(m['command_truncated']) || _cutMark.hasMatch(asStr(m['command'])),
    );
  }

  @override
  List<Object?> get props => [id, title, command, origin, dangerous, queued, commandTruncated];
}

class QuestionItem extends MuModel {
  const QuestionItem({
    this.question = '',
    this.options = const <String>[],
    this.multiSelect = false,
    this.header = '',
    this.descriptions = const <String>[],
    this.recommended,
    this.secret = false,
    this.pictures = const <String>[],
  });
  final String question, header;

  /// [descriptions] goes with them one by one, or is empty.
  final List<String> options, descriptions;

  /// One per option, '' for one without; empty when none has one.
  final List<String> pictures;
  final bool multiSelect;
  final int? recommended;

  /// A key or password: what is typed stays hidden.
  final bool secret;

  @override
  List<Object?> get props => [question, options, multiSelect, header, descriptions, recommended, secret, pictures];
}

class Question extends MuModel {
  const Question({this.id = '', this.activeIdx = 0, this.items = const <QuestionItem>[]});

  /// Empty on a desktop without `any_session`.
  final String id;
  final int activeIdx;
  final List<QuestionItem> items;

  static Question? parse(Object? v) {
    if (v is! Map) return null;
    final m = asMap(v);
    final items = [
      for (final i in mapsOf(m['items']))
        QuestionItem(
          question: asStr(i['question']),
          options: strList(i['options']),
          multiSelect: asBool(i['multi_select']),
          header: asStr(i['header']),
          descriptions: [for (final d in asList(i['descriptions'])) asStr(d)],
          recommended: i['recommended'] == null ? null : asInt(i['recommended']),
          secret: asBool(i['secret']),
          pictures: [for (final p in asList(i['pictures'])) asStr(p)],
        ),
    ];
    if (items.isEmpty) return null;
    return Question(id: asStr(m['id']), activeIdx: asInt(m['active_idx']), items: items);
  }

  @override
  List<Object?> get props => [id, activeIdx, items];
}

/// One session waiting for the user (`needs_you`): an approval, a question or both.
class NeedsYou extends MuModel {
  const NeedsYou({required this.sessionId, this.title = '', this.approval, this.question});
  final String sessionId, title;
  final Approval? approval;
  final Question? question;

  factory NeedsYou.parse(Map<String, dynamic> m) => NeedsYou(
        sessionId: asStr(m['session_id']),
        title: asStr(m['title']),
        approval: Approval.parse(m['approval'], asInt(m['approval_queued'])),
        question: Question.parse(m['question']),
      );

  @override
  List<Object?> get props => [sessionId, title, approval, question];
}

/// A message held on the desktop until the current run ends.
class HeldMessage extends MuModel {
  const HeldMessage({required this.id, this.text = '', this.truncated = false, this.attachments = 0});
  final String id, text;

  /// Only the start of the text is here, so it cannot be edited from the phone.
  final bool truncated;
  final int attachments;

  factory HeldMessage.parse(Map<String, dynamic> m) => HeldMessage(
        id: asStr(m['id']),
        text: asStr(m['text']),
        truncated: asBool(m['truncated']),
        attachments: asInt(m['attachments']),
      );

  @override
  List<Object?> get props => [id, text, truncated, attachments];
}

/// What the desktop would accept as a `run_action` right now.
class RunActions extends MuModel {
  const RunActions({this.review = false, this.retry = false, this.executePlan = false, this.check = false});
  static const RunActions none = RunActions();
  final bool review, retry, executePlan, check;

  factory RunActions.parse(Object? v) {
    final m = asMap(v);
    return RunActions(
        review: asBool(m['review']),
        retry: asBool(m['retry']),
        executePlan: asBool(m['execute_plan']),
        check: asBool(m['check']));
  }

  @override
  List<Object?> get props => [review, retry, executePlan, check];
}

/// Work the lead suggests doing in a session of its own.
class SideTask extends MuModel {
  const SideTask({required this.id, this.title = '', this.why = ''});
  final String id, title, why;

  factory SideTask.parse(Map<String, dynamic> m) =>
      SideTask(id: asStr(m['id']), title: asStr(m['title']), why: asStr(m['why']));

  @override
  List<Object?> get props => [id, title, why];
}

/// The project's own tests, run by the desktop to prove the work.
class CheckInfo extends MuModel {
  const CheckInfo({this.state = '', this.command = '', this.headline = '', this.stale = false});

  /// `running|passed|failed|broken`
  final String state;
  final String command, headline;

  /// The files changed after it ran.
  final bool stale;

  static CheckInfo? parse(Object? v) {
    if (v is! Map) return null;
    final m = asMap(v);
    return CheckInfo(
        state: asStr(m['state']), command: asStr(m['command']), headline: asStr(m['headline']), stale: asBool(m['stale']));
  }

  @override
  List<Object?> get props => [state, command, headline, stale];
}

/// A limit that runs out before it resets if the work goes on like this.
class PaceWarning extends MuModel {
  const PaceWarning({this.name = '', this.limit = '', this.reset = '', this.runsOut = ''});
  final String name, limit, reset, runsOut;

  factory PaceWarning.parse(Map<String, dynamic> m) => PaceWarning(
      name: asStr(m['name']), limit: asStr(m['limit']), reset: asStr(m['reset']), runsOut: asStr(m['runs_out']));

  @override
  List<Object?> get props => [name, limit, reset, runsOut];
}

class StageNode extends MuModel {
  const StageNode({
    this.role = '',
    this.model = '',
    this.effort = '',
    this.sandbox = '',
    this.trigger = '',
  });
  final String role, model, effort, sandbox, trigger;

  factory StageNode.parse(Map<String, dynamic> m) => StageNode(
        role: asStr(m['role']),
        model: asStr(m['model']),
        effort: asStr(m['effort']),
        sandbox: asStr(m['sandbox']),
        trigger: asStr(m['trigger']),
      );

  @override
  List<Object?> get props => [role, model, effort, sandbox, trigger];
}

// ---------------------------------------------------------------------------
// quotas, context, lead, activity, diff
// ---------------------------------------------------------------------------

class QuotaWindow extends MuModel {
  const QuotaWindow({this.usedPct = 0, this.reset = ''});
  final double usedPct;
  final String reset;

  static QuotaWindow? parse(Object? v) =>
      v is Map ? QuotaWindow(usedPct: asDouble(asMap(v)['used_pct']), reset: asStr(asMap(v)['reset'])) : null;

  @override
  List<Object?> get props => [usedPct, reset];
}

class ProviderQuota extends MuModel {
  const ProviderQuota({this.fiveHour, this.weekly, this.monthly, this.plan = ''});
  final QuotaWindow? fiveHour, weekly, monthly;
  final String plan;

  static ProviderQuota? parse(Object? v) {
    if (v is! Map) return null;
    final m = asMap(v);
    return ProviderQuota(
      fiveHour: QuotaWindow.parse(m['five_hour']),
      weekly: QuotaWindow.parse(m['weekly']),
      monthly: QuotaWindow.parse(m['monthly']),
      plan: asStr(m['plan']),
    );
  }

  @override
  List<Object?> get props => [fiveHour, weekly, monthly, plan];
}

class Quotas extends MuModel {
  const Quotas({this.claude, this.codex, this.gemini, this.grok, this.pace = const <PaceWarning>[]});
  static const Quotas none = Quotas();
  final ProviderQuota? claude, codex, gemini, grok;
  final List<PaceWarning> pace;

  bool get isEmpty => claude == null && codex == null && gemini == null && grok == null;

  factory Quotas.parse(Object? v) {
    final m = asMap(v);
    return Quotas(
      claude: ProviderQuota.parse(m['claude']),
      codex: ProviderQuota.parse(m['codex']),
      gemini: ProviderQuota.parse(m['gemini']),
      grok: ProviderQuota.parse(m['grok']),
      pace: [for (final p in mapsOf(m['pace'])) PaceWarning.parse(p)],
    );
  }

  @override
  List<Object?> get props => [claude, codex, gemini, grok, pace];
}

class ContextInfo extends MuModel {
  const ContextInfo({this.used = 0, this.cap = 0, this.pct = 0});
  final int used, cap;
  final double pct;

  static ContextInfo? parse(Object? v) {
    if (v is! Map) return null;
    final m = asMap(v);
    return ContextInfo(used: asInt(m['used']), cap: asInt(m['cap']), pct: asDouble(m['pct']));
  }

  @override
  List<Object?> get props => [used, cap, pct];
}

class LeadInfo extends MuModel {
  const LeadInfo({
    this.wait,
    this.toolVerb = '',
    this.toolTarget = '',
    this.toolSinceMs,
    this.modelMs = 0,
    this.toolMs = 0,
    this.workersMs = 0,
    this.elapsedMs = 0,
  });

  /// `tool|workers|model|approval` or null.
  final String? wait;
  final String toolVerb, toolTarget;

  /// Run-relative start of the open tool (compare with [elapsedMs]).
  final int? toolSinceMs;
  final int modelMs, toolMs, workersMs, elapsedMs;

  static LeadInfo? parse(Object? v) {
    if (v is! Map) return null;
    final m = asMap(v);
    final tool = asMapOrNull(m['tool']);
    final w = asStr(m['wait']);
    return LeadInfo(
      wait: w.isEmpty ? null : w,
      toolVerb: tool == null ? '' : asStr(tool['verb']),
      toolTarget: tool == null ? '' : asStr(tool['target']),
      toolSinceMs: tool == null ? null : asInt(tool['since_ms']),
      modelMs: asInt(m['model_ms']),
      toolMs: asInt(m['tool_ms']),
      workersMs: asInt(m['workers_ms']),
      elapsedMs: asInt(m['elapsed_ms']),
    );
  }

  @override
  List<Object?> get props =>
      [wait, toolVerb, toolTarget, toolSinceMs, modelMs, toolMs, workersMs, elapsedMs];
}

class ActivitySeg extends MuModel {
  const ActivitySeg({this.kind = '', this.startMs = 0, this.endMs});
  final String kind;
  final int startMs;
  final int? endMs;

  @override
  List<Object?> get props => [kind, startMs, endMs];
}

class ActivityTrack extends MuModel {
  const ActivityTrack({
    this.name = '',
    this.role = '',
    this.model = '',
    this.provider = '',
    this.outcome = '',
    this.modelMs = 0,
    this.toolMs = 0,
    this.workersMs = 0,
    this.segs = const <ActivitySeg>[],
  });
  final String name, role, model, provider, outcome;
  final int modelMs, toolMs, workersMs;
  final List<ActivitySeg> segs;

  @override
  List<Object?> get props => [name, role, model, provider, outcome, modelMs, toolMs, workersMs, segs];
}

class ActivityTool extends MuModel {
  const ActivityTool({this.track = 0, this.verb = '', this.target = '', this.startMs = 0, this.endMs});
  final int track, startMs;
  final String verb, target;
  final int? endMs;

  @override
  List<Object?> get props => [track, verb, target, startMs, endMs];
}

class ActivityTimeline extends MuModel {
  const ActivityTimeline({
    this.totalMs = 0,
    this.finished = false,
    this.tracks = const <ActivityTrack>[],
    this.tools = const <ActivityTool>[],
  });
  final int totalMs;
  final bool finished;
  final List<ActivityTrack> tracks;
  final List<ActivityTool> tools;

  static int? _optInt(Object? v) => v == null ? null : asInt(v);

  static ActivityTimeline? parse(Object? v) {
    if (v is! Map) return null;
    final m = asMap(v);
    return ActivityTimeline(
      totalMs: asInt(m['total_ms']),
      finished: asBool(m['finished']),
      tracks: [
        for (final t in mapsOf(m['tracks']))
          ActivityTrack(
            name: asStr(t['name']),
            role: asStr(t['role']),
            model: asStr(t['model']),
            provider: asStr(t['provider']),
            outcome: asStr(t['outcome']),
            modelMs: asInt(t['model_ms']),
            toolMs: asInt(t['tool_ms']),
            workersMs: asInt(t['workers_ms']),
            segs: [
              for (final s in mapsOf(t['segs']))
                ActivitySeg(
                  kind: asStr(s['kind']),
                  startMs: asInt(s['start_ms']),
                  endMs: _optInt(s['end_ms']),
                ),
            ],
          ),
      ],
      tools: [
        for (final t in mapsOf(m['tools']))
          ActivityTool(
            track: asInt(t['track']),
            verb: asStr(t['verb']),
            target: asStr(t['target']),
            startMs: asInt(t['start_ms']),
            endMs: _optInt(t['end_ms']),
          ),
      ],
    );
  }

  @override
  List<Object?> get props => [totalMs, finished, tracks, tools];
}

class DiffFile extends MuModel {
  const DiffFile({this.path = '', this.added = 0, this.removed = 0, this.binary = false});
  final String path;
  final int added, removed;
  final bool binary;

  factory DiffFile.parse(Map<String, dynamic> m) => DiffFile(
        path: asStr(m['path']),
        added: asInt(m['added']),
        removed: asInt(m['removed']),
        binary: asBool(m['binary']),
      );

  @override
  List<Object?> get props => [path, added, removed, binary];
}

enum DiffLineKind { header, context, added, removed }

class DiffLine {
  const DiffLine(this.kind, this.text);
  final DiffLineKind kind;
  final String text;

  /// The desktop sends git's own line, sign included; the screen draws the sign itself.
  factory DiffLine.parse(Map<String, dynamic> m) {
    final (kind, sign) = switch (asStr(m['k'])) {
      'h' => (DiffLineKind.header, ''),
      'a' => (DiffLineKind.added, '+'),
      'r' => (DiffLineKind.removed, '-'),
      _ => (DiffLineKind.context, ' '),
    };
    final t = asStr(m['t']);
    return DiffLine(kind, t.startsWith(sign) ? t.substring(sign.length) : t);
  }
}

/// A folder the desktop's sessions already use (`folders`).
class MuFolder {
  const MuFolder({this.path = '', this.name = '', this.branch = ''});
  final String path, name, branch;

  factory MuFolder.parse(Map<String, dynamic> m) =>
      MuFolder(path: asStr(m['path']), name: asStr(m['name']), branch: asStr(m['branch']));
}

class DiffSummary extends MuModel {
  const DiffSummary({this.files = 0, this.added = 0, this.removed = 0, this.top = const <DiffFile>[]});
  final int files, added, removed;
  final List<DiffFile> top;

  static DiffSummary? parse(Object? v) {
    if (v is! Map) return null;
    final m = asMap(v);
    return DiffSummary(
      files: asInt(m['files']),
      added: asInt(m['added']),
      removed: asInt(m['removed']),
      top: [
        for (final f in mapsOf(m['top']))
          DiffFile.parse(f),
      ],
    );
  }

  @override
  List<Object?> get props => [files, added, removed, top];
}

// ---------------------------------------------------------------------------
// attention
// ---------------------------------------------------------------------------

class Attention extends MuModel {
  const Attention({
    this.seq = 0,
    this.kind = '',
    this.sessionId = '',
    this.title = '',
    this.text = '',
    this.epoch = '',
    this.recent = const <Attention>[],
  });

  /// Strictly increasing per desktop run; a higher value than last seen means a new event.
  final int seq;

  /// e.g. `approval|question|done|failed` (open set: unknown kinds are kept verbatim).
  final String kind, sessionId, title, text;

  /// Changes at each desktop start, when `seq` starts over. Empty on a desktop without `missed`.
  final String epoch;

  /// The latest events, oldest first, including those from while this phone was away.
  final List<Attention> recent;

  static Attention? parse(Object? v) {
    if (v is! Map) return null;
    final m = asMap(v);
    return Attention(
      seq: asInt(m['seq']),
      kind: asStr(m['kind']),
      sessionId: asStr(m['session_id']),
      title: asStr(m['title']),
      text: asStr(m['text']),
      epoch: asStr(m['epoch']),
      recent: [for (final r in mapsOf(m['recent'])) if (parse(r) case final a?) a],
    );
  }

  @override
  List<Object?> get props => [seq, kind, sessionId, title, text, epoch, recent];
}

// ---------------------------------------------------------------------------
// active session + snapshot
// ---------------------------------------------------------------------------

class ActiveSession extends MuModel {
  const ActiveSession({
    required this.id,
    this.title = '',
    this.project = '',
    this.workingDir = '',
    this.branch = '',
    this.entries = const <MuEntry>[],
    this.checklist = const <ChecklistItem>[],
    this.workers = const <Worker>[],
    this.approval,
    this.question,
    this.nodes = const <StageNode>[],
    this.queued = 0,
    this.context,
    this.lead,
    this.activity,
    this.diff,
    this.delegated = const <DelegatedTurn>[],
    this.truncatedOlder = false,
    this.held = const <HeldMessage>[],
    this.actions = RunActions.none,
    this.mode = '',
    this.suggestion = '',
    this.sideTasks = const <SideTask>[],
    this.check,
  });

  final String id, title, project, workingDir, branch, mode;

  /// What the user would likely answer next ('' for none).
  final String suggestion;
  final List<SideTask> sideTasks;
  final CheckInfo? check;
  final List<MuEntry> entries;
  final List<ChecklistItem> checklist;
  final List<Worker> workers;
  final Approval? approval;
  final Question? question;
  final List<StageNode> nodes;
  final int queued;
  final ContextInfo? context;
  final LeadInfo? lead;
  final ActivityTimeline? activity;
  final DiffSummary? diff;
  final List<DelegatedTurn> delegated;
  final bool truncatedOlder;
  final List<HeldMessage> held;
  final RunActions actions;

  factory ActiveSession.parse(Map<String, dynamic> m, {ActiveSession? previous}) {
    final entries = MuEntry.parseList(m['entries']);
    return ActiveSession(
      id: asStr(m['id']),
      title: asStr(m['title']),
      project: asStr(m['project']),
      workingDir: asStr(m['working_dir']),
      branch: _branch(m),
      entries: previous == null ? entries : MuEntry.reuse(previous.entries, entries),
      checklist: keep(previous?.checklist, [for (final c in mapsOf(m['checklist'])) ChecklistItem.parse(c)]),
      workers: keep(previous?.workers, [for (final w in mapsOf(m['active_workers'])) Worker.parse(w)]),
      approval: keep(
          previous?.approval, Approval.parse(m['pending_approval'], asInt(m['pending_approval_queued']))),
      question: keep(previous?.question, Question.parse(m['pending_question'])),
      nodes: keep(previous?.nodes, [for (final n in mapsOf(m['nodes'])) StageNode.parse(n)]),
      queued: asInt(m['queued']),
      context: keep(previous?.context, ContextInfo.parse(m['context'])),
      lead: keep(previous?.lead, LeadInfo.parse(m['lead'])),
      activity: keep(previous?.activity, ActivityTimeline.parse(m['activity'])),
      diff: keep(previous?.diff, DiffSummary.parse(m['diff'])),
      delegated: keep(previous?.delegated, [for (final d in mapsOf(m['delegated'])) DelegatedTurn.parse(d)]),
      truncatedOlder: asBool(m['truncated_older']),
      held: keep(previous?.held, [for (final h in mapsOf(m['held'])) HeldMessage.parse(h)]),
      actions: keep(previous?.actions, RunActions.parse(m['actions'])),
      mode: asStr(m['mode']),
      suggestion: asStr(m['suggestion']),
      sideTasks: keep(previous?.sideTasks, [for (final t in mapsOf(m['side_tasks'])) SideTask.parse(t)]),
      check: keep(previous?.check, CheckInfo.parse(m['check'])),
    );
  }

  @override
  List<Object?> get props => [
        id, title, project, workingDir, branch, entries, checklist, workers, approval, question,
        nodes, queued, context, lead, activity, diff, delegated, truncatedOlder, held, actions,
        mode, suggestion, sideTasks, check,
      ];
}

class MuSnapshot extends MuModel {
  const MuSnapshot({
    this.caps = Caps.legacy,
    this.serverNowMs,
    this.activeSessionId = '',
    this.running = false,
    this.reviewing = false,
    this.stoppedByUser = false,
    this.planMode = false,
    this.bypass = false,
    this.sessions = const <SessionSummary>[],
    this.active,
    this.quotas = Quotas.none,
    this.attention,
    this.desktopSessionId = '',
    this.needsYou = const <NeedsYou>[],
  });

  static const MuSnapshot empty = MuSnapshot();

  final Caps caps;

  /// Desktop epoch ms at serialization time (null on a legacy desktop).
  final int? serverNowMs;
  final String activeSessionId;
  final bool running, reviewing, stoppedByUser, planMode, bypass;
  final List<SessionSummary> sessions;
  final ActiveSession? active;
  final Quotas quotas;
  final Attention? attention;

  /// The session on the desktop's own screen (may differ from the one shown here).
  final String desktopSessionId;
  final List<NeedsYou> needsYou;

  bool get isLegacy => caps.isLegacy;

  /// This snapshot with the shown session of [prev] (its transcript, run state and so on).
  MuSnapshot keepingView(MuSnapshot prev) => MuSnapshot(
        caps: caps,
        serverNowMs: serverNowMs,
        activeSessionId: prev.activeSessionId,
        running: prev.running,
        reviewing: prev.reviewing,
        stoppedByUser: prev.stoppedByUser,
        planMode: prev.planMode,
        bypass: bypass,
        sessions: sessions,
        active: prev.active,
        quotas: quotas,
        attention: attention,
        desktopSessionId: desktopSessionId,
        needsYou: needsYou,
      );

  /// Tolerant parse of a snapshot map; pass [previous] to keep unchanged sub-objects (identical).
  factory MuSnapshot.parse(Object? raw, {MuSnapshot? previous}) {
    final m = asMap(raw);
    final activeMap = asMapOrNull(m['active_session']);
    final caps = keep(previous?.caps, Caps.parse(m));
    final active = activeMap == null
        ? null
        : keep(previous?.active, ActiveSession.parse(activeMap, previous: previous?.active));
    return MuSnapshot(
      caps: caps,
      serverNowMs: m['server_now_ms'] == null ? null : asInt(m['server_now_ms']),
      activeSessionId: asStr(m['active_session_id'], active?.id ?? ''),
      running: asBool(m['running']),
      reviewing: asBool(m['reviewing']),
      stoppedByUser: asBool(m['stopped_by_user']),
      planMode: asBool(m['plan_mode']),
      bypass: asBool(m['bypass']),
      sessions: keep(previous?.sessions, [for (final s in mapsOf(m['sessions'])) SessionSummary.parse(s)]),
      active: active,
      quotas: keep(previous?.quotas, Quotas.parse(m['quotas'])),
      attention: keep(previous?.attention, Attention.parse(m['attention'])),
      desktopSessionId: asStr(m['desktop_session_id']),
      needsYou: keep(previous?.needsYou, [for (final n in mapsOf(m['needs_you'])) NeedsYou.parse(n)]),
    );
  }

  @override
  List<Object?> get props => [
        caps, serverNowMs, activeSessionId, running, reviewing, stoppedByUser, planMode, bypass,
        sessions, active, quotas, attention, desktopSessionId, needsYou,
      ];
}

/// The desktop puts "no folder" in the branch of a session without one; its project name already says so.
String _branch(Map<String, dynamic> m) {
  final b = asStr(m['branch']);
  return b == 'no folder' ? '' : b;
}
