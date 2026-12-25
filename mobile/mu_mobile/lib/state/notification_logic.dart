import '../protocol/protocol.dart';

enum NotifyChannel {
  /// Approvals and questions: high importance.
  approvals,

  /// Run finished/failed and anything else: default importance.
  runFinished,
}

class NotifyEvent {
  const NotifyEvent({
    required this.channel,
    required this.kind,
    required this.sessionId,
    required this.title,
    required this.body,
  });

  final NotifyChannel channel;

  /// `approval|question|done|failed|<desktop kind>`
  final String kind;
  final String sessionId, title, body;

  /// Lock-screen wording: never contains the command or question text.
  String get publicText => switch (kind) {
        'approval' => 'Mu needs your approval',
        'question' => 'Mu has a question',
        'failed' => 'Run failed',
        _ => channel == NotifyChannel.approvals ? 'Mu needs your attention' : 'Run finished',
      };

  /// Stable per (kind, session): a newer notification replaces the older one of the same kind.
  int get notificationId => Object.hash(kind, sessionId) & 0x7fffffff;

  @override
  String toString() => 'NotifyEvent($kind, $sessionId, "$title")';
}

/// Pure decision logic: feed it snapshots, get the notifications to raise.
///
/// * Desktop with `attention`: raises one event when `attention.seq` increases (deduped by seq),
///   only while the app is not in the foreground. The first snapshot is only a baseline, a lower
///   seq (desktop restarted) re-baselines silently.
/// * Desktop with `attention.epoch` (`missed`): the last handled event is kept across connections and app starts
///   ([handled]), so events from while the phone was away are raised on the next connection.
/// * Legacy desktop: raises on a new approval id, a question appearing, and `running` going
///   true -> false (unless the user stopped it), only while not in the foreground.
class NotificationPolicy {
  bool _baselined = false;
  bool _seqMode = false;
  int _lastSeq = 0;
  String _lastApprovalId = '';
  bool _hadQuestion = false;
  bool _wasRunning = false;

  /// The last event handled, as `epoch seq`. Empty until a desktop with `missed` was seen. The caller stores it.
  String handled = '';

  /// Forget everything (new desktop / forgotten).
  void reset() {
    _baselined = false;
    _seqMode = false;
    _lastSeq = 0;
    _lastApprovalId = '';
    _hadQuestion = false;
    _wasRunning = false;
    handled = '';
  }

  List<NotifyEvent> evaluate(MuSnapshot s, {required bool appInForeground}) {
    final active = s.active;
    final approvalId = active?.approval?.id ?? '';
    final hasQuestion = active?.question != null;
    final running = s.running;
    final att = s.attention;
    _seqMode = _seqMode || att != null || s.caps.attention;

    final out = <NotifyEvent>[];
    if (att != null && att.epoch.isNotEmpty) {
      final prefix = '${att.epoch} ';
      if (handled.startsWith(prefix) && !appInForeground) {
        final since = int.tryParse(handled.substring(prefix.length)) ?? att.seq;
        for (final a in att.recent) {
          if (a.seq > since && (a.seq == att.seq || !_settled(a, s))) out.add(_fromAttention(a, s));
        }
      }
      handled = '$prefix${att.seq}';
      _baselined = true;
      _lastSeq = att.seq;
    } else if (!_baselined) {
      _baselined = true;
      _lastSeq = att?.seq ?? 0;
    } else if (_seqMode) {
      if (att != null) {
        if (att.seq > _lastSeq && !appInForeground) out.add(_fromAttention(att, s));
        _lastSeq = att.seq;
      }
    } else if (!appInForeground) {
      final title = active?.title ?? '';
      if (approvalId.isNotEmpty && approvalId != _lastApprovalId) {
        final ap = active!.approval!;
        out.add(NotifyEvent(
          channel: NotifyChannel.approvals,
          kind: 'approval',
          sessionId: s.activeSessionId,
          title: 'Approval needed',
          body: _clip(ap.title.isNotEmpty ? ap.title : ap.command, title),
        ));
      }
      if (hasQuestion && !_hadQuestion) {
        out.add(NotifyEvent(
          channel: NotifyChannel.approvals,
          kind: 'question',
          sessionId: s.activeSessionId,
          title: 'Mu has a question',
          body: _clip(active!.question!.items.first.question, title),
        ));
      }
      if (_wasRunning && !running && !s.stoppedByUser) {
        out.add(NotifyEvent(
          channel: NotifyChannel.runFinished,
          kind: 'done',
          sessionId: s.activeSessionId,
          title: 'Run finished',
          body: title.isEmpty ? 'The run completed.' : title,
        ));
      }
    }
    _lastApprovalId = approvalId;
    _hadQuestion = hasQuestion;
    _wasRunning = running;
    return out;
  }

  /// A missed request that was answered in the meantime needs no alert.
  static bool _settled(Attention a, MuSnapshot s) {
    if (!a.kind.contains('approval') && !a.kind.contains('question')) return false;
    final session = s.sessions.where((x) => x.id == a.sessionId).firstOrNull;
    return session == null || !(session.needsInput || session.status.startsWith('needs_'));
  }

  static String _clip(String text, String fallback) {
    final t = text.trim().replaceAll(RegExp(r'\s+'), ' ');
    final base = t.isEmpty ? fallback : t;
    return base.length > 140 ? '${base.substring(0, 139)}…' : base;
  }

  static NotifyEvent _fromAttention(Attention a, MuSnapshot s) {
    final k = a.kind.toLowerCase();
    final sid = a.sessionId.isNotEmpty ? a.sessionId : s.activeSessionId;
    final text = _clip(a.text, a.title);
    if (k.contains('approval')) {
      return NotifyEvent(
        channel: NotifyChannel.approvals,
        kind: 'approval',
        sessionId: sid,
        title: a.title.isNotEmpty ? a.title : 'Approval needed',
        body: text,
      );
    }
    if (k.contains('question') || k.contains('input')) {
      return NotifyEvent(
        channel: NotifyChannel.approvals,
        kind: 'question',
        sessionId: sid,
        title: a.title.isNotEmpty ? a.title : 'Mu has a question',
        body: text,
      );
    }
    final failed = k.contains('fail') || k.contains('error');
    return NotifyEvent(
      channel: NotifyChannel.runFinished,
      kind: failed ? 'failed' : (k.isEmpty ? 'done' : k),
      sessionId: sid,
      title: a.title.isNotEmpty ? a.title : (failed ? 'Run failed' : 'Run finished'),
      body: text,
    );
  }
}
