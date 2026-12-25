import 'dart:convert';
import 'dart:io';

import 'package:file_picker/file_picker.dart';
import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:image_picker/image_picker.dart';

import '../../state/session_store.dart';
import '../core_scope.dart';
import '../errors.dart';
import '../format.dart';
import '../material.dart';
import '../motion.dart';
import '../screens/models_screen.dart';
import '../theme.dart';
import 'chat_extras.dart';
import 'common.dart';
import 'pressable.dart';
import 'provider_mark.dart';
import 'session_actions.dart';
import 'session_menu.dart';

/// Total size of raw attachment bytes: after base64 (x 4/3) and the JSON around it, the message must fit the
/// 32 MiB line limit of the link.
const int kMaxAttachmentBytes = 23 * 1024 * 1024;

const String kMaybeSentText = 'This may have been sent. Check the chat before sending again.';

class PendingAttachment {
  PendingAttachment({required this.name, required this.bytes, required this.isImage}) : mimeType = guessMimeType(name);
  final String name, mimeType;
  final Uint8List bytes;
  final bool isImage;

  Map<String, dynamic> toWire() => {
        'name': name,
        'mime_type': mimeType,
        'is_image': isImage,
        'base64_data': base64Encode(bytes),
      };
}

/// Message composer. Typing only rebuilds the send button (and the TextField itself); the transcript
/// and the rest of the screen are untouched. The draft and attachments are cleared only after the desktop
/// answered ok.
///
/// During a run Send waits for the current step; holding it offers "Send now", which interrupts. While an approval
/// or question is pending the composer collapses to one compact row (no attach button) so the decision card keeps
/// the room. Stop is a separate control, kept 16 dp away from Send, and asks for an inline confirmation.
class Composer extends StatefulWidget {
  const Composer({super.key, this.onSent});

  /// Called after the desktop accepted the prompt.
  final VoidCallback? onSent;

  @override
  State<Composer> createState() => ComposerState();
}

class ComposerState extends State<Composer> {
  final TextEditingController text = TextEditingController();
  final FocusNode _focus = FocusNode();

  final List<PendingAttachment> attachments = [];
  bool _sending = false;
  bool _picking = false;

  bool _confirmStop = false;
  String? _error;

  /// The error says the prompt MAY have been delivered (`Reply.uncertain`), not that it failed.
  bool _errorUncertain = false;

  /// The session the text in [text] belongs to (captured when composing started; sent as the guard id).
  String _sid = '';
  SessionStore? _store;

  /// The request the keyboard was last closed for, so tapping the field afterwards opens it again.
  String _asked = '';

  int get _bytes => attachments.fold(0, (a, b) => a + b.bytes.length);

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    if (_store != null) return;
    final store = _store = CoreScope.of(context).store;
    _sid = store.sessionId;
    text.text = store.draftFor(_sid);
    text.addListener(_saveDraft);
    store.activeId.addListener(_onSessionChanged);
    store.approval.addListener(_onAsked);
    store.question.addListener(_onAsked);
  }

  /// A request arriving right after a send finds the keyboard still open, covering its buttons. Close it, unless
  /// a message is being written.
  void _onAsked() {
    final id = _store?.approval.value?.id ?? _store?.question.value?.id ?? '';
    if (id == _asked) return;
    _asked = id;
    if (id.isNotEmpty && text.text.isEmpty) _focus.unfocus();
  }

  /// Whether there is text: the box opens and closes with it, and typing more rebuilds nothing.
  final ValueNotifier<bool> _writing = ValueNotifier(false);

  /// The text while it is a command being typed, else ''.
  final ValueNotifier<String> _slashes = ValueNotifier('');

  void _saveDraft() {
    _slashes.value = text.text.startsWith('/') ? text.text : '';
    _writing.value = text.text.isNotEmpty;
    _store?.setDraft(_sid, text.text);
  }

  /// Each session keeps its own draft: switching never carries text (or attachments) across.
  void _onSessionChanged() {
    final store = _store;
    if (store == null) return;
    final now = store.activeId.value;
    if (now == _sid) return;
    if (_sid.isEmpty) {
      // Before the first snapshot there was no session: the text typed so far belongs to the first one.
      _sid = now;
      _saveDraft();
      return;
    }
    text.removeListener(_saveDraft);
    text.text = store.draftFor(now);
    text.addListener(_saveDraft);
    _sid = now;
    setState(() {
      attachments.clear();
      _error = null;
      _confirmStop = false;
    });
  }

  @override
  void dispose() {
    _store?.activeId.removeListener(_onSessionChanged);
    _store?.approval.removeListener(_onAsked);
    _store?.question.removeListener(_onAsked);
    text.removeListener(_saveDraft);
    text.dispose();
    _focus.dispose();
    _writing.dispose();
    _slashes.dispose();
    super.dispose();
  }

  // -- sending ---------------------------------------------------------------------

  /// `/compact`, `/plan` and `/review` do what they do on the desktop instead of reaching the agent as text.
  Future<bool> _slash(String command, SessionStore store, String sid) async {
    switch (command) {
      case '/compact':
        await compactSession(context, store, sid);
      case '/plan':
        final on = !store.header.value.planMode;
        if (await runAndReport(context, store.setPlanMode(on, sessionId: sid)) && mounted) {
          showMuSnack(context, on ? 'Plan mode is on.' : 'Plan mode is off.');
        }
      case '/check' when store.caps.value.check:
        await runAndReport(context, store.runAction('check', sessionId: sid));
      case '/review' when store.caps.value.runActions:
        await runAndReport(context, store.runAction('review', sessionId: sid));
      default:
        return false;
    }
    return true;
  }

  /// [now]: interrupt the running step instead of waiting for it.
  Future<void> send({bool now = false}) async {
    if (_sending) return;
    final sent = text.text.trim();
    if (sent.isEmpty && attachments.isEmpty) return;
    final store = CoreScope.of(context).store;
    final sid = _sid;
    if (attachments.isEmpty && await _slash(sent.toLowerCase(), store, sid)) {
      if (mounted && text.text.trim() == sent) text.clear();
      return;
    }
    if (!mounted) return;
    final batch = List<PendingAttachment>.of(attachments);
    HapticFeedback.lightImpact();
    setState(() {
      _sending = true;
      _error = null;
    });
    final r = await store.sendPrompt(
      sent,
      steer: now && store.header.value.running,
      attachments: [for (final a in batch) a.toWire()],
      sessionId: sid,
    );
    if (!mounted) return;
    if (r.ok) {
      if (_sid == sid && text.text.trim() == sent) text.clear();
      if (store.draftFor(sid).trim() == sent) store.clearDraft(sid);
      attachments.removeWhere(batch.contains);
      setState(() => _sending = false);
      widget.onSent?.call();
    } else {
      refreshIfStale(store, r);
      setState(() {
        _sending = false;
        _errorUncertain = r.uncertain;
        _error = r.uncertain ? kMaybeSentText : humanError(r);
      });
    }
  }

  // -- attachments -------------------------------------------------------------------

  void _addBytes(String name, Uint8List bytes, {bool? image}) {
    if (bytes.isEmpty) return;
    if (_bytes + bytes.length > kMaxAttachmentBytes) {
      _errorUncertain = false;
      setState(() => _error =
          '"$name" (${fmtBytes(bytes.length)}) would take the attachments to ${fmtBytes(_bytes + bytes.length)}. '
          'The limit is ${fmtBytes(kMaxAttachmentBytes)} in total. Remove something first.');
      return;
    }
    final a = PendingAttachment(name: name, bytes: bytes, isImage: image ?? guessMimeType(name).startsWith('image/'));
    setState(() {
      attachments.add(a);
      _error = null;
    });
  }

  @visibleForTesting
  void addAttachmentForTest(String name, int bytes) => _addBytes(name, Uint8List(bytes));

  Future<void> _guard(Future<void> Function() job, String what) async {
    setState(() => _picking = true);
    try {
      await job();
    } catch (e) {
      _errorUncertain = false;
      if (mounted) setState(() => _error = 'Could not $what: ${e.toString().split('\n').first}');
    } finally {
      if (mounted) setState(() => _picking = false);
    }
  }

  Future<void> _camera() => _guard(() async {
        final p = await ImagePicker().pickImage(source: ImageSource.camera, imageQuality: 85, maxWidth: 2048);
        if (p != null) _addBytes(p.name, await p.readAsBytes(), image: true);
      }, 'take a photo');

  Future<void> _gallery() => _guard(() async {
        final imgs = await ImagePicker().pickMultiImage(imageQuality: 85, maxWidth: 2048);
        for (final i in imgs) {
          if (!mounted) return;
          _addBytes(i.name, await i.readAsBytes(), image: true);
        }
      }, 'pick images');

  Future<void> _files() => _guard(() async {
        final files = await FilePicker.pickFiles();
        for (final f in files) {
          if (!mounted) return;
          Uint8List? bytes;
          try {
            bytes = await f.readAsBytes();
          } catch (_) {
            final p = f.path;
            if (p != null && p.isNotEmpty) bytes = await File(p).readAsBytes();
          }
          if (bytes != null) _addBytes(f.name, bytes);
        }
      }, 'pick files');

  void _attachSheet() => showMuSheet<void>(
        context,
        (ctx) => MuSheet(
          title: 'Add to message',
          child: Column(
            children: [
              SheetAction(Icons.photo_camera_outlined, 'Take photo', () {
                Navigator.pop(ctx);
                _camera();
              }, detail: 'Capture a screenshot or photo'),
              SheetAction(Icons.photo_library_outlined, 'Photo library', () {
                Navigator.pop(ctx);
                _gallery();
              }, detail: 'Attach one or more images'),
              SheetAction(Icons.folder_open_rounded, 'Browse files', () {
                Navigator.pop(ctx);
                _files();
              }, detail: 'Logs, documents, code, anything'),
            ],
          ),
        ),
      );

  /// Held Send during a run: the two ways to send, spelled out.
  void _holdSheet() => showMuSheet<void>(
        context,
        (ctx) => MuSheet(
          title: 'Send while it works',
          child: Column(
            children: [
              SheetAction(Icons.bolt_rounded, 'Send now', () {
                Navigator.pop(ctx);
                send(now: true);
              }, detail: 'Interrupts what the lead is doing'),
              SheetAction(Icons.schedule_rounded, 'Send after this step', () {
                Navigator.pop(ctx);
                send();
              }, detail: 'Waits, and can still be edited'),
            ],
          ),
        ),
      );

  // -- build -------------------------------------------------------------------------

  @override
  Widget build(BuildContext context) {
    final core = CoreScope.of(context);
    return ListenableBuilder(
      listenable: Listenable.merge([_focus, _writing, _slashes, core.store.suggestion, core.store.caps, core.connection, core.store.header, core.store.approval, core.store.question, core.store.nodes]),
      builder: (context, _) {
        final connected = core.connection.isConnected;
        final h = core.store.header.value;
        final running = h.running;
        final stopped = h.stoppedByUser && !running;
        final compact = core.store.approval.value != null || core.store.question.value != null;
        final hint = !connected
            ? 'Offline'
            : running
                ? 'Add a follow-up'
                : 'Message ${core.connection.host.isEmpty ? 'Mu' : core.connection.host}';
        final disabledWhy = !connected ? 'You can write now and send it when the desktop is back.' : null;
        final used = _bytes;
        final reviewing = h.reviewing && !running && core.store.caps.value.runActions;
        final showConfirm = _confirmStop && (running || reviewing);
        // One line while there is nothing to write; the full box with the model once there is.
        final open = !compact && (_focus.hasFocus || text.text.isNotEmpty || attachments.isNotEmpty || h.mode == 'plan' || h.mode == 'research');
        final field = TextField(
          controller: text,
          focusNode: _focus,
          minLines: 1,
          maxLines: compact ? 1 : 6,
          keyboardType: TextInputType.multiline,
          textInputAction: TextInputAction.newline,
          textCapitalization: TextCapitalization.sentences,
          style: MuText.body,
          cursorColor: MuColors.ink1,
          decoration: InputDecoration(
            isCollapsed: true,
            border: InputBorder.none,
            hint: AnimatedSwitcher(
              duration: MuMotion.d(context, MuMotion.base),
              layoutBuilder: (now, before) => Stack(alignment: Alignment.centerLeft, children: [...before, if (now != null) now]),
              child: Text(hint, key: ValueKey(hint), style: MuText.body.copyWith(color: MuColors.ink3), maxLines: 1, overflow: TextOverflow.ellipsis),
            ),
            contentPadding: const EdgeInsets.symmetric(vertical: 13),
          ),
        );
        final stoppable = running || reviewing;
        final buttons = [
          if (stoppable) ...[
            MuIconButton(
              icon: Icons.stop_rounded,
              label: reviewing ? 'Stop the review' : 'Stop the run',
              color: MuColors.danger,
              onPressed: connected ? () => setState(() => _confirmStop = true) : null,
            ),
            // Stop and Send never sit next to each other: a stray thumb must not end the run.
            const SizedBox(width: MuSpace.x4),
          ],
          _sendButton(connected, running),
        ];
        return Padding(
          // Above Android's gesture bar; zero while the keyboard is up.
          padding: EdgeInsets.fromLTRB(MuSpace.x3, MuSpace.x2, MuSpace.x3, MuSpace.x2 + MediaQuery.paddingOf(context).bottom),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              // What comes and goes above the box moves it, never jerks it.
              MuSize(
                duration: MuMotion.d(context, MuMotion.base),
                curve: kSettle,
                alignment: Alignment.bottomCenter,
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: [
              if (_error != null) _ErrorLine(_error!, uncertain: _errorUncertain, onClose: () => setState(() => _error = null)),
              if (disabledWhy != null)
                Padding(
                  padding: const EdgeInsets.fromLTRB(MuSpace.x2, 0, MuSpace.x2, MuSpace.x2),
                  child: Row(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Padding(
                        padding: const EdgeInsets.only(top: 1),
                        child: Icon(Icons.cloud_off_rounded, size: 16, color: MuColors.warn),
                      ),
                      const SizedBox(width: MuSpace.x2),
                      Expanded(child: Text(disabledWhy, style: MuText.caption.copyWith(color: MuColors.warn))),
                    ],
                  ),
                ),
              if (_slashes.value.isNotEmpty && _focus.hasFocus)
                if (slashMatches(_slashes.value, core.store.caps.value, chat: h.chat) case final m when m.isNotEmpty)
                  SlashList(
                    matches: m,
                    onPick: (c) => text.value = TextEditingValue(text: c, selection: TextSelection.collapsed(offset: c.length)),
                  ),
              if (core.store.suggestion.value case final s when s.isNotEmpty && !_writing.value && !compact && !running && !stopped)
                SuggestedReply(s, onUse: () {
                  text.value = TextEditingValue(text: s, selection: TextSelection.collapsed(offset: s.length));
                  _focus.requestFocus();
                }),
              if (stopped && !compact)
                Padding(
                  padding: const EdgeInsets.only(bottom: MuSpace.x2),
                  child: MuButton(
                    label: 'Run stopped. Continue',
                    icon: Icons.play_arrow_rounded,
                    kind: MuButtonKind.primary,
                    expand: true,
                    onPressed: connected ? () => _continue(core.store) : null,
                  ),
                ),
              if (attachments.isNotEmpty)
                Padding(
                  padding: const EdgeInsets.fromLTRB(MuSpace.x2, 0, MuSpace.x2, MuSpace.x2),
                  child: Wrap(
                    spacing: MuSpace.x2,
                    runSpacing: MuSpace.x1,
                    children: [
                      for (final a in attachments)
                        _AttachChip(
                          a,
                          onRemove: _sending ? null : () => setState(() => attachments.remove(a)),
                        ),
                    ],
                  ),
                ),
              if (attachments.isNotEmpty)
                Padding(
                  padding: const EdgeInsets.only(left: MuSpace.x2, bottom: MuSpace.x1),
                  child: Text('${attachments.length} attached · ${fmtBytes(used)} of ${fmtBytes(kMaxAttachmentBytes)}', style: MuText.caption),
                ),
              if (showConfirm)
                _StopConfirm(
                  onStop: () {
                    setState(() => _confirmStop = false);
                    _stop(core.store);
                  },
                  onCancel: () => setState(() => _confirmStop = false),
                ),
                  ],
                ),
              ),
              // Below, always in the same place: attach, model, stop, send. The text sits between them on one line and
              // moves up onto its own lines when the box opens, so nothing jumps.
              Flexible(
                child: AnimatedContainer(
                  duration: MuMotion.d(context, MuMotion.base),
                  curve: kSettle,
                  decoration: muSurface(MuLevel.raised, radius: MuRadius.xl + 2, fill: MuColors.bg1, border: open ? MuColors.lineStrong : MuColors.line),
                  clipBehavior: Clip.antiAlias,
                  child: Stack(
                    children: [
                      AnimatedPadding(
                        duration: MuMotion.d(context, MuMotion.base),
                        curve: kSettle,
                        padding: open
                            ? const EdgeInsets.fromLTRB(MuSpace.x4, 0, MuSpace.x4, 46)
                            : EdgeInsets.only(left: compact ? MuSpace.x4 : 48, right: stoppable ? 48 + MuSpace.x4 + 48 : 48),
                        // Shrinks and scrolls when space is short, so Send stays above the keyboard.
                        child: MuSize(
                          duration: MuMotion.d(context, MuMotion.fast),
                          curve: MuMotion.out,
                          alignment: Alignment.bottomCenter,
                          child: field,
                        ),
                      ),
                      Positioned(
                        left: 0,
                        right: 0,
                        bottom: 0,
                        height: 48,
                        child: Row(
                          children: [
                            if (!compact)
                              MuIconButton(
                                icon: Icons.add_rounded,
                                label: 'Attach a file or photo',
                                size: 24,
                                onPressed: _picking || _sending ? null : _attachSheet,
                              ),
                            Expanded(
                              child: IgnorePointer(
                                ignoring: !open,
                                child: ExcludeSemantics(
                                  excluding: !open,
                                  child: AnimatedOpacity(
                                    opacity: open ? 1 : 0,
                                    duration: MuMotion.d(context, open ? MuMotion.base : MuMotion.fast),
                                    child: Align(alignment: Alignment.centerLeft, child: _modelChip(core.store, h.mode)),
                                  ),
                                ),
                              ),
                            ),
                            ...buttons,
                          ],
                        ),
                      ),
                    ],
                  ),
                ),
              ),
            ],
          ),
        );
      },
    );
  }

  /// What the next message runs on; opens the models.
  Widget _modelChip(SessionStore store, String mode) {
    final extra = switch (mode) { 'plan' => 'Plan', 'research' => 'Research', _ => '' };
    final n = store.nodes.value.firstOrNull;
    if (n == null || n.model.isEmpty) return const SizedBox.shrink();
    return Pressable(
      radius: MuRadius.sm,
      semanticLabel: 'Models. Lead: ${n.model}${n.effort.isEmpty ? '' : ', effort ${n.effort}'}${extra.isEmpty ? '' : ', ${extra.toLowerCase()} mode'}',
      onTap: () => ModelsScreen.open(context),
      child: Container(
        padding: const EdgeInsets.symmetric(horizontal: MuSpace.x3, vertical: 6),
        decoration: BoxDecoration(color: MuColors.bg2, borderRadius: BorderRadius.circular(99)),
        child: Row(
          mainAxisSize: MainAxisSize.min,
          children: [
            ProviderMark(provider: '', model: n.model, size: 14),
            const SizedBox(width: 6),
            Flexible(
              child: Text.rich(
                TextSpan(children: [
                  TextSpan(text: n.model, style: MuText.label),
                  if (n.effort.isNotEmpty) TextSpan(text: '  ${n.effort}', style: MuText.caption),
                  if (extra.isNotEmpty) TextSpan(text: '  $extra', style: MuText.label),
                ]),
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
              ),
            ),
          ],
        ),
      ),
    );
  }

  Widget _sendButton(bool connected, bool running) => ValueListenableBuilder<TextEditingValue>(
        valueListenable: text,
        builder: (context, v, _) {
          final can = connected && !_sending && (v.text.trim().isNotEmpty || attachments.isNotEmpty);
          return Pressable(
            onTap: can ? send : null,
            onLongPress: can && running ? _holdSheet : null,
            semanticLabel: running ? 'Send after this step. Hold to send now' : 'Send message',
            radius: 24,
            dimDisabled: false,
            child: SizedBox(
              width: 48,
              height: 48,
              child: Center(
                child: AnimatedContainer(
                  duration: MuMotion.d(context, MuMotion.fast),
                  width: 34,
                  height: 34,
                  decoration: BoxDecoration(shape: BoxShape.circle, color: can ? MuColors.primary : MuColors.bg3),
                  child: _sending
                      ? Padding(padding: const EdgeInsets.all(9), child: CircularProgressIndicator(strokeWidth: 2, color: MuColors.ink1))
                      : Icon(Icons.arrow_upward_rounded, size: 18, color: can ? MuColors.onPrimary : MuColors.ink3),
                ),
              ),
            ),
          );
        },
      );

  Future<void> _stop(SessionStore store) async {
    final r = await store.stop(sessionId: _sid);
    if (!r.ok) refreshIfStale(store, r);
    if (mounted && !r.ok) showMuSnack(context, humanError(r), error: true);
  }

  Future<void> _continue(SessionStore store) async {
    final r = await store.continueRun(sessionId: _sid);
    if (!r.ok) refreshIfStale(store, r);
    if (mounted && !r.ok) showMuSnack(context, humanError(r), error: true);
  }
}

/// Inline "Stop now? · Stop · Cancel" strip.
class _StopConfirm extends StatelessWidget {
  const _StopConfirm({required this.onStop, required this.onCancel});
  final VoidCallback onStop, onCancel;

  @override
  Widget build(BuildContext context) {
    return Semantics(
      liveRegion: true,
      container: true,
      child: Container(
        margin: const EdgeInsets.only(bottom: MuSpace.x2),
        padding: const EdgeInsets.fromLTRB(MuSpace.x4, MuSpace.x1, MuSpace.x2, MuSpace.x1),
        decoration: BoxDecoration(
          color: MuColors.bg2,
          borderRadius: MuRadius.rMd,
          border: Border.all(color: MuColors.dangerLine),
        ),
        child: Wrap(
          alignment: WrapAlignment.spaceBetween,
          crossAxisAlignment: WrapCrossAlignment.center,
          runSpacing: MuSpace.x1,
          children: [
            Padding(
              padding: const EdgeInsets.only(right: MuSpace.x3),
              child: Text('Stop now?', style: MuText.headline),
            ),
            Row(
              mainAxisSize: MainAxisSize.min,
              children: [
                MuButton(label: 'Stop', icon: Icons.stop_rounded, kind: MuButtonKind.danger, onPressed: onStop),
                const SizedBox(width: MuSpace.x2),
                MuButton(label: 'Cancel', kind: MuButtonKind.ghost, onPressed: onCancel),
              ],
            ),
          ],
        ),
      ),
    );
  }
}

class _ErrorLine extends StatelessWidget {
  const _ErrorLine(this.message, {required this.uncertain, required this.onClose});
  final String message;
  final bool uncertain;
  final VoidCallback onClose;

  @override
  Widget build(BuildContext context) {
    return Semantics(
      liveRegion: true,
      child: Container(
        margin: const EdgeInsets.only(bottom: MuSpace.x2),
        padding: const EdgeInsets.only(left: MuSpace.x3),
        decoration: BoxDecoration(
          color: MuColors.dangerSoft,
          borderRadius: MuRadius.rSm,
          border: Border.all(color: MuColors.dangerLine),
        ),
        child: Row(
          children: [
            Icon(Icons.error_outline_rounded, size: 16, color: MuColors.danger),
            const SizedBox(width: MuSpace.x2),
            Expanded(
              child: Padding(
                padding: const EdgeInsets.symmetric(vertical: MuSpace.x2),
                child: Text(
                    uncertain ? '$message Your draft is kept.' : 'Not sent. $message Your draft is kept.',
                    style: MuText.caption.copyWith(color: MuColors.danger)),
              ),
            ),
            MuIconButton(icon: Icons.close_rounded, label: 'Dismiss error', onPressed: onClose, size: 18),
          ],
        ),
      ),
    );
  }
}

class _AttachChip extends StatelessWidget {
  const _AttachChip(this.a, {required this.onRemove});
  final PendingAttachment a;
  final VoidCallback? onRemove;

  @override
  Widget build(BuildContext context) {
    return Container(
      constraints: const BoxConstraints(maxWidth: 260),
      padding: const EdgeInsets.only(left: MuSpace.x3),
      decoration: BoxDecoration(
        color: MuColors.bg2,
        borderRadius: MuRadius.rSm,
        border: Border.all(color: MuColors.lineStrong),
      ),
      child: Row(
        mainAxisSize: MainAxisSize.min,
        children: [
          Icon(a.isImage ? Icons.image_outlined : Icons.insert_drive_file_outlined, size: 16, color: MuColors.ink2),
          const SizedBox(width: 6),
          Flexible(
            child: Text('${a.name}  ${fmtBytes(a.bytes.length)}', style: MuText.caption.copyWith(color: MuColors.ink1), maxLines: 1, overflow: TextOverflow.ellipsis),
          ),
          MuIconButton(icon: Icons.close_rounded, label: 'Remove ${a.name}', onPressed: onRemove, size: 16),
        ],
      ),
    );
  }
}
