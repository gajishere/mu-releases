/// Replies and the typed command builder for every command in mobile/PROTOCOL.md.
library;

import 'dart:convert';
import 'dart:isolate';
import 'dart:typed_data';

import 'json_utils.dart';

/// A command reply `{ok, error?, ...}`. Never throws; transport failures are `ok:false` replies
/// with `error` in `timeout|disconnected|not_connected|too_large|busy|closed|invalid_json|unsupported`.
class Reply {
  const Reply({
    required this.ok,
    this.error = '',
    this.data = const <String, dynamic>{},
    this.uncertain = false,
  });

  final bool ok;
  final String error;
  final Map<String, dynamic> data;

  /// The command may nevertheless have reached the desktop (timeout / link dropped after the
  /// send). Set by `SessionStore.sendPrompt`: the UI says "may have been sent" instead of "failed".
  final bool uncertain;

  /// A copy marked [uncertain].
  Reply asUncertain() => Reply(ok: ok, error: error, data: data, uncertain: true);

  factory Reply.fromData(Object? raw) {
    if (raw is! Map) return const Reply(ok: false, error: 'bad_reply');
    final m = asMap(raw);
    // `state` replies with the bare snapshot (no `ok` key).
    final ok = m.containsKey('ok') ? asBool(m['ok']) : m.containsKey('active_session_id');
    var err = asStr(m['error']);
    if (!ok && err.isEmpty) err = 'error';
    return Reply(ok: ok, error: ok ? '' : err, data: m);
  }

  factory Reply.failure(String error) =>
      Reply(ok: false, error: error, data: <String, dynamic>{'ok': false, 'error': error});

  /// The desktop does not know this command (older desktop).
  bool get isUnknownAction => !ok && error.startsWith('Unknown remote action');
  bool get isUnsupported => error == 'unsupported' || isUnknownAction;
  bool get isTimeout => error == 'timeout';

  /// Failures after which a mutating command may or may not have been applied.
  bool get isAmbiguousFailure => !ok && (error == 'timeout' || error == 'disconnected' || error == 'closed');
  bool get isDisconnected => error == 'disconnected' || error == 'not_connected' || error == 'closed';
  bool get isSessionMismatch => error == 'session_mismatch';
  bool get isStaleApproval => error == 'stale_approval';

  /// `approve{bypass:true}` must be re-sent with `bypass_confirmed:true` after the user confirms.
  bool get needsBypassConfirm => error == 'bypass_needs_confirm';

  /// The reply carried a fresh snapshot under `state` (select_session, new_session).
  Map<String, dynamic>? get state {
    final s = data['state'];
    if (s is Map) return asMap(s);
    return data.containsKey('active_session_id') ? data : null;
  }

  String? get text => data['text'] is String ? data['text'] as String : null;

  @override
  String toString() => ok ? 'Reply(ok)' : 'Reply($error)';
}

/// Builds one `send_prompt` attachment map. The base64 encoding of a big file (up to ~23 MiB) runs
/// in a worker isolate and the bytes move to it without a copy, so the UI isolate never stalls.
/// Small inputs are encoded inline.
Future<Map<String, dynamic>> encodeAttachment({
  required String name,
  required String mimeType,
  required Uint8List bytes,
  bool isImage = false,
  int inlineLimit = 64 * 1024,
}) async {
  final String b64;
  if (bytes.length <= inlineLimit) {
    b64 = base64Encode(bytes);
  } else {
    final t = TransferableTypedData.fromList([bytes]);
    b64 = await Isolate.run(() => base64Encode(t.materialize().asUint8List()));
  }
  return <String, dynamic>{'name': name, 'mime_type': mimeType, 'is_image': isImage, 'base64_data': b64};
}

/// A wire command: `{action, params}` (the transport adds the id).
class MuCommand {
  const MuCommand(this.action, [this.params = const <String, dynamic>{}]);
  final String action;
  final Map<String, dynamic> params;

  /// Whether the command changes desktop state (and so carries `session_id`).
  bool get mutating => !_readOnly.contains(action);

  @override
  String toString() => 'MuCommand($action, $params)';

  static const Set<String> _readOnly = {
    'state', 'worker_output', 'entries_before', 'models', 'folders', 'diff_files', 'diff_file', 'tool_details', 'media',
  };

  /// Commands that act on the session they name when sent with `target:true` (cap `any_session`).
  bool get targetable => _targetable.contains(action);
  static const Set<String> _targetable = {
    'send_prompt', 'stop', 'continue', 'approve', 'answer_question', 'cancel_worker', 'compact', 'set_plan_mode',
    'set_stage_model', 'queue_edit', 'queue_remove', 'queue_send_now', 'run_action', 'worker_output', 'entries_before',
    'chat_to_project', 'set_mode', 'start_task', 'dismiss_task',
  };

  /// Actions introduced by proto 2: unsupported on a legacy desktop.
  static const Set<String> proto2Only = {
    'rename_session',
    'pin_session',
    'archive_session',
    'compact',
    'set_plan_mode',
    'worker_output',
    'entries_before',
    'models',
    'set_stage_model',
    'set_bypass',
  };

  // -- existing commands ----------------------------------------------------

  static MuCommand state() => const MuCommand('state');

  static MuCommand selectSession(String sessionId) =>
      MuCommand('select_session', {'session_id': sessionId});

  /// With [folder] (one that `folders` returned, '' for none) the desktop stays where it is.
  static MuCommand newSession({String? folder}) =>
      MuCommand('new_session', {if (folder != null) 'folder': folder, if (folder != null) 'background': true});

  /// [attachments]: `{name, mime_type, is_image, base64_data}` maps (<= 25 MB decoded in total).
  static MuCommand sendPrompt(
    String text, {
    required String sessionId,
    bool steer = false,
    List<Map<String, dynamic>> attachments = const [],
  }) =>
      MuCommand('send_prompt', {
        'session_id': sessionId,
        'text': text,
        'steer': steer,
        if (attachments.isNotEmpty) 'attachments': attachments,
      });

  static MuCommand uploadFile({
    required String name,
    required String mimeType,
    required String base64Data,
    bool isImage = false,
  }) =>
      MuCommand('upload_file', {
        'name': name,
        'mime_type': mimeType,
        'is_image': isImage,
        'base64_data': base64Data,
      });

  static MuCommand stop({required String sessionId}) => MuCommand('stop', {'session_id': sessionId});

  static MuCommand continueRun({required String sessionId}) =>
      MuCommand('continue', {'session_id': sessionId});

  static MuCommand cancelWorker(String workerId, {required String sessionId}) =>
      MuCommand('cancel_worker', {'session_id': sessionId, 'worker_id': workerId});

  /// [requestId] (the pending approval id) is required by the desktop. [bypass] asks to also turn on
  /// bypass-permissions; it is only honoured with [bypassConfirmed] (after an explicit user confirm).
  static MuCommand approve({
    required String requestId,
    required bool approved,
    required String sessionId,
    bool bypass = false,
    bool bypassConfirmed = false,
    String? command,
  }) =>
      MuCommand('approve', {
        'session_id': sessionId,
        'request_id': requestId,
        'approved': approved,
        // What this phone displayed: the desktop refuses when its command is longer.
        if (command != null) 'command_bytes': utf8.encode(command).length,
        if (bypass) 'bypass': true,
        if (bypass && bypassConfirmed) 'bypass_confirmed': true,
      });

  /// [answers]: `[{question, selected: [..]}]`, one per question item.
  static MuCommand answerQuestion(List<Map<String, dynamic>> answers,
          {required String sessionId, String questionId = ''}) =>
      MuCommand('answer_question', {
        'session_id': sessionId,
        'answers': answers,
        if (questionId.isNotEmpty) 'question_id': questionId,
      });

  // -- proto 2 commands -----------------------------------------------------

  static MuCommand renameSession(String sessionId, String title) =>
      MuCommand('rename_session', {'session_id': sessionId, 'title': title.trim()});

  static MuCommand pinSession(String sessionId, bool pinned) =>
      MuCommand('pin_session', {'session_id': sessionId, 'pinned': pinned});

  static MuCommand archiveSession(String sessionId, bool archived) =>
      MuCommand('archive_session', {'session_id': sessionId, 'archived': archived});

  static MuCommand compact({required String sessionId}) =>
      MuCommand('compact', {'session_id': sessionId});

  static MuCommand setPlanMode(bool on, {required String sessionId}) =>
      MuCommand('set_plan_mode', {'session_id': sessionId, 'on': on});

  /// Read-only: `{ok, text (<= 48 KB), truncated}`.
  static MuCommand workerOutput(String workerId, {String sessionId = ''}) =>
      MuCommand('worker_output', {'worker_id': workerId, if (sessionId.isNotEmpty) 'session_id': sessionId});

  /// Read-only paging of older entries: `{ok, entries, has_more}`.
  static MuCommand entriesBefore(String id, {int limit = 40, String sessionId = ''}) =>
      MuCommand('entries_before', {'id': id, 'limit': limit.clamp(1, 40), if (sessionId.isNotEmpty) 'session_id': sessionId});

  /// Read-only: `{ok, models:[{id,name,provider}], efforts:[..]}`.
  static MuCommand models() => const MuCommand('models');

  static MuCommand setStageModel(int stage, String modelId, String effort, {required String sessionId}) =>
      MuCommand('set_stage_model', {
        'session_id': sessionId,
        'stage': stage,
        'model_id': modelId,
        'effort': effort,
      });

  /// Turning bypass OFF is always allowed from the phone (turning it on goes through [approve]).
  static MuCommand setBypassOff() => const MuCommand('set_bypass', {'on': false});

  // -- sessions-first (each behind its own cap) ------------------------------

  /// Shows [sessionId] on the phone without moving the desktop.
  static MuCommand viewSession(String sessionId) => MuCommand('view_session', {'session_id': sessionId});

  static MuCommand folders() => const MuCommand('folders');
  static MuCommand diffFiles(String sessionId) => MuCommand('diff_files', {'session_id': sessionId});
  static MuCommand diffFile(String sessionId, String path) =>
      MuCommand('diff_file', {'session_id': sessionId, 'path': path});
  static MuCommand queueEdit(String id, String text, {required String sessionId}) =>
      MuCommand('queue_edit', {'session_id': sessionId, 'id': id, 'text': text});
  static MuCommand queueRemove(String id, {required String sessionId}) =>
      MuCommand('queue_remove', {'session_id': sessionId, 'id': id});
  static MuCommand queueSendNow({required String sessionId}) =>
      MuCommand('queue_send_now', {'session_id': sessionId});

  // -- chats, modes, tasks, details (each behind its own cap) ------------------

  /// A chat: one model, no folder. The desktop stays where it is.
  static MuCommand newChat() => const MuCommand('new_session', {'chat': true, 'background': true});
  static MuCommand chatToProject(String sessionId, String folder) =>
      MuCommand('chat_to_project', {'session_id': sessionId, 'folder': folder});

  /// [mode]: `build|plan|research`.
  static MuCommand setMode(String mode, {required String sessionId}) =>
      MuCommand('set_mode', {'session_id': sessionId, 'mode': mode});
  static MuCommand startTask(String taskId, {required String sessionId}) =>
      MuCommand('start_task', {'session_id': sessionId, 'task_id': taskId});
  static MuCommand dismissTask(String taskId, {required String sessionId}) =>
      MuCommand('dismiss_task', {'session_id': sessionId, 'task_id': taskId});

  /// Read-only: `{ok, verb, target, added, removed, lines, truncated}`.
  static MuCommand toolDetails(String toolId, {required String sessionId}) =>
      MuCommand('tool_details', {'session_id': sessionId, 'tool_id': toolId});

  /// Read-only: a picture the session shows, `{ok, mime, base64, width, height}`.
  static MuCommand media(String src, {required String sessionId}) =>
      MuCommand('media', {'session_id': sessionId, 'src': src});

  /// [kind]: `review|retry|execute_plan|check`.
  static MuCommand runAction(String kind, {required String sessionId}) =>
      MuCommand('run_action', {'session_id': sessionId, 'kind': kind});
}
