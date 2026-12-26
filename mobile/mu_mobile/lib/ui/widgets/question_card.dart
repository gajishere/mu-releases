import 'package:flutter/foundation.dart';

import '../../protocol/protocol.dart';
import '../core_scope.dart';
import '../errors.dart';
import '../material.dart';
import '../theme.dart';
import 'chat_extras.dart';
import 'common.dart';
import 'pressable.dart';

/// Sticky card for a pending multi-question prompt from the agent.
class QuestionCard extends StatelessWidget {
  const QuestionCard({super.key});

  @override
  Widget build(BuildContext context) {
    final store = CoreScope.of(context).store;
    return ValueListenableBuilder<Question?>(
      valueListenable: store.question,
      builder: (context, q, _) => q == null ? const SizedBox.shrink() : QuestionCardBody(question: q, sessionId: store.sessionId),
    );
  }
}

/// The interactive part. Per-question state is reset when the questions themselves change, and the shown
/// question follows the desktop's `active_idx`.
class QuestionCardBody extends StatefulWidget {
  const QuestionCardBody({super.key, required this.question, required this.sessionId});
  final Question question;
  final String sessionId;

  @override
  State<QuestionCardBody> createState() => _QuestionCardBodyState();
}

class _QuestionCardBodyState extends State<QuestionCardBody> {
  late int _idx;
  late List<Set<String>> _picked;
  late List<String> _other;
  final TextEditingController _otherCtl = TextEditingController();
  bool _busy = false;
  String? _error;

  List<QuestionItem> get _items => widget.question.items;

  @override
  void initState() {
    super.initState();
    _resetAll();
  }

  /// The session the question was built for (the guard id of the answer).
  String _sid = '';

  void _resetAll() {
    _sid = widget.sessionId;
    _idx = _clamp(widget.question.activeIdx);
    _picked = [for (final _ in _items) <String>{}];
    _other = [for (final _ in _items) ''];
    _otherCtl.text = '';
    _error = null;
    _busy = false;
  }

  int _clamp(int i) => _items.isEmpty ? 0 : i.clamp(0, _items.length - 1);

  @override
  void didUpdateWidget(QuestionCardBody old) {
    super.didUpdateWidget(old);
    if (old.question.id != widget.question.id || !listEquals(old.question.items, widget.question.items)) {
      _resetAll();
    } else if (old.question.activeIdx != widget.question.activeIdx) {
      _saveOther();
      _idx = _clamp(widget.question.activeIdx);
      _otherCtl.text = _other.length > _idx ? _other[_idx] : '';
    }
  }

  @override
  void dispose() {
    _otherCtl.dispose();
    super.dispose();
  }

  void _saveOther() {
    if (_idx < _other.length) _other[_idx] = _otherCtl.text;
  }

  void _go(int to) {
    _saveOther();
    setState(() {
      _idx = _clamp(to);
      _otherCtl.text = _other[_idx];
    });
  }

  void _toggle(QuestionItem q, String opt) {
    setState(() {
      final s = _picked[_idx];
      if (q.multiSelect) {
        if (!s.remove(opt)) s.add(opt);
      } else {
        s
          ..clear()
          ..add(opt);
      }
    });
  }

  bool _answered(int i) => _picked[i].isNotEmpty || (i == _idx ? _otherCtl.text : _other[i]).trim().isNotEmpty;

  Future<void> _submit() async {
    _saveOther();
    final answers = <Map<String, dynamic>>[];
    for (var i = 0; i < _items.length; i++) {
      final sel = [
        for (final o in _items[i].options)
          if (_picked[i].contains(o)) o,
        if (_other[i].trim().isNotEmpty) _other[i].trim(),
      ];
      answers.add({'question': _items[i].question, 'selected': sel});
    }
    setState(() {
      _busy = true;
      _error = null;
    });
    final store = CoreScope.of(context).store;
    final r = await store.answerQuestion(answers, sessionId: _sid, questionId: widget.question.id);
    if (!mounted) return;
    if (r.ok) {
      setState(() => _busy = false);
    } else {
      refreshIfStale(store, r);
      // Inline only: no snackbar repeating the same message.
      final m = humanError(r);
      setState(() {
        _busy = false;
        _error = m;
      });
    }
  }

  @override
  Widget build(BuildContext context) {
    final conn = CoreScope.of(context).connection;
    return ListenableBuilder(listenable: conn, builder: (context, _) => _card(context, conn.isConnected));
  }

  Widget _card(BuildContext context, bool connected) {
    if (_items.isEmpty) return const SizedBox.shrink();
    final q = _items[_idx];
    final last = _idx == _items.length - 1;
    final allDone = [for (var i = 0; i < _items.length; i++) _answered(i)].every((x) => x);
    return MuCard(
      margin: const EdgeInsets.fromLTRB(MuSpace.x3, MuSpace.x2, MuSpace.x3, MuSpace.x2),
      header: Row(
        children: [
          Icon(Icons.help_outline_rounded, size: 18, color: MuColors.signal),
          const SizedBox(width: MuSpace.x2),
          Expanded(
            child: Text(_items.length == 1 ? 'Question' : 'Question ${_idx + 1} of ${_items.length}', style: MuText.label),
          ),
          if (q.multiSelect) Text('Pick any', style: MuText.caption),
        ],
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        mainAxisSize: MainAxisSize.min,
        children: [
          if (q.header.isNotEmpty) Text(q.header, style: MuText.caption),
          Text(q.question, style: MuText.headline),
          const SizedBox(height: MuSpace.x2),
          for (final (i, o) in q.options.indexed) ...[
            if (i < q.pictures.length && q.pictures[i].isNotEmpty)
              Padding(
                key: ValueKey(q.pictures[i]),
                padding: const EdgeInsets.only(top: MuSpace.x1, bottom: MuSpace.x2),
                child: MuPicture(q.pictures[i], alt: o),
              ),
            _Option(
              label: o,
              detail: i < q.descriptions.length ? q.descriptions[i] : '',
              recommended: i == q.recommended,
              multi: q.multiSelect,
              selected: _picked[_idx].contains(o),
              onTap: _busy || !connected ? null : () => _toggle(q, o),
            ),
          ],
          Padding(
            padding: const EdgeInsets.only(top: MuSpace.x1),
            child: TextField(
              controller: _otherCtl,
              enabled: !_busy && connected,
              style: MuText.body,
              cursorColor: MuColors.ink1,
              obscureText: q.secret,
              autocorrect: !q.secret,
              enableSuggestions: !q.secret,
              onChanged: (_) => setState(() {}),
              decoration: InputDecoration(
                hintText: q.secret ? 'Paste the key or password' : 'Or type your own answer',
                hintStyle: MuText.body.copyWith(color: MuColors.ink3),
                isDense: true,
                filled: true,
                fillColor: MuColors.bg1,
                contentPadding: const EdgeInsets.symmetric(horizontal: MuSpace.x3, vertical: MuSpace.x3),
                enabledBorder: OutlineInputBorder(borderRadius: MuRadius.rSm, borderSide: BorderSide(color: MuColors.lineStrong)),
                focusedBorder: OutlineInputBorder(borderRadius: MuRadius.rSm, borderSide: BorderSide(color: MuColors.ink1)),
                disabledBorder: OutlineInputBorder(borderRadius: MuRadius.rSm, borderSide: BorderSide(color: MuColors.line)),
              ),
            ),
          ),
          if (!connected)
            Padding(
              padding: const EdgeInsets.only(top: MuSpace.x2),
              child: Row(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Padding(
                    padding: const EdgeInsets.only(top: 1),
                    child: Icon(Icons.cloud_off_rounded, size: 16, color: MuColors.warn),
                  ),
                  const SizedBox(width: MuSpace.x2),
                  Expanded(
                    child: Text(
                      'Reconnecting — this may already be handled on the desktop',
                      style: MuText.caption.copyWith(color: MuColors.warn),
                    ),
                  ),
                ],
              ),
            ),
          if (_error != null)
            Padding(
              padding: const EdgeInsets.only(top: MuSpace.x2),
              child: Row(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Padding(
                    padding: const EdgeInsets.only(top: 1),
                    child: Icon(Icons.error_outline_rounded, size: 16, color: MuColors.danger),
                  ),
                  const SizedBox(width: MuSpace.x2),
                  Expanded(child: Text(_error!, style: MuText.caption.copyWith(color: MuColors.danger))),
                ],
              ),
            ),
          const SizedBox(height: MuSpace.x3),
          Row(
            children: [
              if (_idx > 0)
                Padding(
                  padding: const EdgeInsets.only(right: MuSpace.x2),
                  child: MuButton(
                    label: 'Back',
                    kind: MuButtonKind.secondary,
                    onPressed: _busy || !connected ? null : () => _go(_idx - 1),
                  ),
                ),
              Expanded(
                child: last
                    ? MuButton(
                        label: 'Send answers',
                        kind: MuButtonKind.primary,
                        expand: true,
                        loading: _busy,
                        onPressed: _busy || !connected || !allDone ? null : _submit,
                      )
                    : MuButton(
                        label: 'Next',
                        kind: MuButtonKind.primary,
                        expand: true,
                        onPressed: _busy || !connected || !_answered(_idx) ? null : () => _go(_idx + 1),
                      ),
              ),
            ],
          ),
        ],
      ),
    );
  }
}

class _Option extends StatelessWidget {
  const _Option({required this.label, required this.detail, required this.recommended, required this.multi, required this.selected, required this.onTap});
  final String label, detail;
  final bool recommended, multi, selected;
  final VoidCallback? onTap;

  @override
  Widget build(BuildContext context) {
    final icon = multi
        ? (selected ? Icons.check_box_rounded : Icons.check_box_outline_blank_rounded)
        : (selected ? Icons.radio_button_checked_rounded : Icons.radio_button_unchecked_rounded);
    return Padding(
      padding: const EdgeInsets.only(bottom: MuSpace.x1),
      child: Pressable(
        onTap: onTap,
        selected: selected,
        semanticLabel: '$label${recommended ? ', recommended' : ''}${detail.isEmpty ? '' : '. $detail'}, ${selected ? 'selected' : 'not selected'}',
        child: Container(
          width: double.infinity,
          padding: const EdgeInsets.symmetric(horizontal: MuSpace.x3, vertical: MuSpace.x2),
          decoration: BoxDecoration(
            color: selected ? MuColors.bg3 : MuColors.bg0,
            borderRadius: MuRadius.rSm,
            border: Border.all(color: selected ? MuColors.ink2 : MuColors.line),
          ),
          child: Row(
            children: [
              Icon(icon, size: 20, color: selected ? MuColors.ink1 : MuColors.ink3),
              const SizedBox(width: MuSpace.x3),
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text.rich(
                      TextSpan(children: [
                        TextSpan(text: label),
                        if (recommended) TextSpan(text: '  Recommended', style: MuText.caption.copyWith(color: MuColors.ink2)),
                      ]),
                      style: MuText.body,
                    ),
                    if (detail.isNotEmpty) Text(detail, style: MuText.caption),
                  ],
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }
}
