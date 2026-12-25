import 'dart:convert';

import '../../protocol/protocol.dart';
import '../../state/session_store.dart';
import '../core_scope.dart';
import '../errors.dart';
import '../material.dart';
import '../motion.dart';
import '../screens/session_screen.dart';
import '../theme.dart';
import 'common.dart';
import 'live_clock.dart';
import 'pressable.dart';
import 'session_actions.dart';

// -- slash commands -------------------------------------------------------------------------------------------------

/// Commands that work from the phone, as (command, what it does). [text]: what is typed so far.
List<(String, String)> slashMatches(String text, Caps caps, {required bool chat}) {
  final q = text.toLowerCase();
  if (!q.startsWith('/') || q.contains(RegExp(r'\s'))) return const [];
  return [
    ('/compact', 'Free up context'),
    if (!chat) ('/plan', 'Plan first, change nothing'),
    if (!chat && caps.modes) ('/research ', 'Research a question'),
    if (!chat && caps.runActions) ('/review', 'Review the changes'),
    if (!chat && caps.check) ('/check', 'Run the project\'s tests'),
  ].where((c) => c.$1.startsWith(q)).toList();
}

/// The commands that match, above the message box. A tap writes the command.
class SlashList extends StatelessWidget {
  const SlashList({super.key, required this.matches, required this.onPick});
  final List<(String, String)> matches;
  final ValueChanged<String> onPick;

  @override
  Widget build(BuildContext context) => Container(
        margin: const EdgeInsets.only(bottom: MuSpace.x2),
        decoration: muSurface(MuLevel.floating, radius: MuRadius.xl),
        clipBehavior: Clip.antiAlias,
        child: Column(
          children: [
            for (final (command, what) in matches)
              Pressable(
                radius: 0,
                semanticLabel: '$command. $what',
                onTap: () => onPick(command),
                child: Padding(
                  padding: const EdgeInsets.symmetric(horizontal: MuSpace.x4),
                  child: Row(
                    children: [
                      Text(command.trim(), style: MuText.label),
                      const SizedBox(width: MuSpace.x3),
                      Expanded(child: Text(what, style: MuText.caption, maxLines: 1, overflow: TextOverflow.ellipsis)),
                    ],
                  ),
                ),
              ),
          ],
        ),
      );
}

/// What the user would likely say next. A tap puts it in the message box; nothing is sent by itself.
class SuggestedReply extends StatelessWidget {
  const SuggestedReply(this.text, {super.key, required this.onUse});
  final String text;
  final VoidCallback onUse;

  @override
  Widget build(BuildContext context) => Padding(
        padding: const EdgeInsets.only(bottom: MuSpace.x2),
        child: Align(
          alignment: Alignment.centerLeft,
          child: Pressable(
            radius: 99,
            semanticLabel: 'Suggested reply: $text',
            onTap: onUse,
            child: Container(
              padding: const EdgeInsets.symmetric(horizontal: MuSpace.x4, vertical: MuSpace.x2),
              decoration: BoxDecoration(color: MuColors.bg2, borderRadius: BorderRadius.circular(20)),
              child: Text(text, style: MuText.bodySmall.copyWith(color: MuColors.ink1), maxLines: 2, overflow: TextOverflow.ellipsis),
            ),
          ),
        ),
      );
}

// -- suggested tasks ------------------------------------------------------------------------------------------------

/// Work the lead suggests for a session of its own: start it or wave it away.
class SideTasks extends StatelessWidget {
  const SideTasks({super.key});

  @override
  Widget build(BuildContext context) {
    final core = CoreScope.of(context);
    return ListenableBuilder(
      listenable: Listenable.merge([core.store.sideTasks, core.connection]),
      builder: (context, _) => Column(
        children: [
          for (final t in core.store.sideTasks.value)
            _SideTaskCard(t, key: ValueKey(t.id), store: core.store, online: core.connection.isConnected),
        ],
      ),
    );
  }
}

class _SideTaskCard extends StatefulWidget {
  const _SideTaskCard(this.t, {super.key, required this.store, required this.online});
  final SideTask t;
  final SessionStore store;
  final bool online;

  @override
  State<_SideTaskCard> createState() => _SideTaskCardState();
}

class _SideTaskCardState extends State<_SideTaskCard> {
  bool _busy = false;

  Future<void> _start() async {
    setState(() => _busy = true);
    final nav = Navigator.of(context);
    final r = await widget.store.startTask(widget.t.id);
    if (mounted) setState(() => _busy = false);
    if (!nav.mounted) return;
    if (!r.ok) return showMuSnack(nav.context, humanError(r), error: true);
    final id = asStr(r.data['session_id']);
    showMuSnack(nav.context, 'Started in its own session.',
        action: id.isEmpty ? null : SnackBarAction(label: 'Open', onPressed: () => SessionScreen.swap(nav.context, id)));
  }

  @override
  Widget build(BuildContext context) => Container(
        margin: const EdgeInsets.fromLTRB(MuSpace.x3, MuSpace.x2, MuSpace.x3, 0),
        padding: const EdgeInsets.fromLTRB(MuSpace.x3, MuSpace.x2, MuSpace.x1, MuSpace.x2),
        decoration: muSurface(MuLevel.raised, radius: MuRadius.lg),
        child: Row(
          children: [
            Expanded(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text('Suggested task', style: MuText.caption),
                  Text(widget.t.title, style: MuText.label, maxLines: 2, overflow: TextOverflow.ellipsis),
                  if (widget.t.why.isNotEmpty) Text(widget.t.why, style: MuText.caption, maxLines: 2, overflow: TextOverflow.ellipsis),
                ],
              ),
            ),
            const SizedBox(width: MuSpace.x2),
            MuButton(label: 'Start', loading: _busy, onPressed: widget.online && !_busy ? _start : null),
            MuIconButton(
              icon: Icons.close_rounded,
              label: 'Dismiss the suggested task',
              size: 18,
              onPressed: widget.online && !_busy ? () => runAndReport(context, widget.store.dismissTask(widget.t.id)) : null,
            ),
          ],
        ),
      );
}

// -- check ----------------------------------------------------------------------------------------------------------

/// The result of the project's own tests, in one line. A tap shows all of it.
class CheckStrip extends StatelessWidget {
  const CheckStrip({super.key});

  @override
  Widget build(BuildContext context) {
    final core = CoreScope.of(context);
    final store = core.store;
    return ListenableBuilder(
      listenable: Listenable.merge([store.check, store.actions, core.connection]),
      builder: (context, _) {
        final c = store.check.value;
        if (c == null) return const SizedBox.shrink();
        final (icon, color, title) = switch (c.state) {
          'running' => (null, MuColors.signal, 'Checking the work'),
          'passed' => (Icons.check_circle_rounded, c.stale ? MuColors.ink3 : MuColors.ok, 'Check passed'),
          'failed' => (Icons.error_outline_rounded, c.stale ? MuColors.ink3 : MuColors.danger, 'Check failed'),
          _ => (Icons.help_outline_rounded, MuColors.ink3, 'Not checked'),
        };
        final more = [if (c.stale) 'files changed since', c.headline.isEmpty ? c.command : c.headline].join('  ·  ');
        return Container(
          margin: const EdgeInsets.fromLTRB(MuSpace.x3, MuSpace.x2, MuSpace.x3, 0),
          decoration: muSurface(MuLevel.raised, radius: MuRadius.lg),
          clipBehavior: Clip.antiAlias,
          child: Pressable(
            radius: 0,
            semanticLabel: '$title. $more',
            onTap: () => showMuSheet<void>(
              context,
              (ctx) => MuSheet(
                title: title,
                footer: MuButton(
                  label: 'Check again',
                  kind: MuButtonKind.primary,
                  expand: true,
                  onPressed: store.actions.value.check && core.connection.isConnected
                      ? () {
                          Navigator.pop(ctx);
                          runAndReport(context, store.runAction('check'));
                        }
                      : null,
                ),
                child: Padding(
                  padding: const EdgeInsets.symmetric(horizontal: MuSpace.x5, vertical: MuSpace.x2),
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      if (c.headline.isNotEmpty) Text(c.headline, style: MuText.body),
                      if (c.command.isNotEmpty) ...[
                        const SizedBox(height: MuSpace.x2),
                        Text(c.command, style: MuText.mono.copyWith(fontSize: 12.5, color: MuColors.ink2)),
                      ],
                      if (c.stale) ...[
                        const SizedBox(height: MuSpace.x2),
                        Text('Files changed after this check.', style: MuText.bodySmall),
                      ],
                    ],
                  ),
                ),
              ),
            ),
            child: Padding(
              padding: const EdgeInsets.symmetric(horizontal: MuSpace.x3, vertical: MuSpace.x2),
              child: Row(
                children: [
                  SizedBox(width: 16, child: Center(child: icon == null ? PulseDot(color: color) : Icon(icon, size: 16, color: color))),
                  const SizedBox(width: MuSpace.x2),
                  Text(title, style: MuText.label),
                  const SizedBox(width: MuSpace.x2),
                  Expanded(child: Text(more, style: MuText.caption, maxLines: 1, overflow: TextOverflow.ellipsis)),
                ],
              ),
            ),
          ),
        );
      },
    );
  }
}

// -- tool details ---------------------------------------------------------------------------------------------------

/// What one tool call did: its whole target, and the lines the desktop kept of it.
Future<void> showToolDetails(BuildContext context, ToolCall t) {
  final reply = CoreScope.of(context).store.toolDetails(t.id);
  return showMuSheet<void>(
    context,
    (_) => FutureBuilder<Reply>(
      future: reply,
      builder: (context, snap) {
        final r = snap.data;
        final target = r != null && r.ok ? asStr(r.data['target'], t.target) : t.target;
        // The command is already the line above.
        final lines = r == null ? const <String>[] : [for (final l in toolLines(strList(r.data['lines']))) if (l != 'command: $target') l];
        return MuTallSheet(
          title: t.verb,
          slivers: [
            SliverPadding(
              padding: const EdgeInsets.fromLTRB(MuSpace.x5, MuSpace.x2, MuSpace.x5, MuSpace.x3),
              sliver: SliverToBoxAdapter(child: SelectableText(target, style: MuText.mono.copyWith(fontSize: 12.5, color: MuColors.ink2))),
            ),
            if (r == null)
              const SliverToBoxAdapter(
                child: Padding(padding: EdgeInsets.all(MuSpace.x8), child: Center(child: CircularProgressIndicator(strokeWidth: 2))),
              )
            else if (!r.ok || lines.isEmpty)
              SliverToBoxAdapter(
                child: Padding(
                  padding: const EdgeInsets.all(MuSpace.x5),
                  child: Text(r.ok ? 'There is nothing more to show.' : humanError(r), style: MuText.bodySmall),
                ),
              )
            else
              SliverList.builder(
                itemCount: lines.length + (asBool(r.data['truncated']) ? 1 : 0),
                itemBuilder: (_, i) => i < lines.length
                    ? _DetailLine(lines[i])
                    : Padding(
                        padding: const EdgeInsets.all(MuSpace.x5),
                        child: Text('The rest is only on the desktop.', style: MuText.caption),
                      ),
              ),
          ],
        );
      },
    ),
  );
}

/// Readable lines of a tool call. Some agents store its input as one JSON object: an edit becomes removed and added
/// lines, everything else `name: value`.
List<String> toolLines(List<String> raw) {
  final flat = [for (final l in raw) ...l.split('\n')];
  final Object? v;
  try {
    v = jsonDecode(raw.join('\n'));
  } on FormatException {
    return flat;
  }
  if (v is! Map) return flat;
  final out = <String>[];
  void edit(Map<dynamic, dynamic> m) {
    if (out.isNotEmpty) out.add('');
    out.addAll([for (final l in asStr(m['old_string']).split('\n')) '-$l', for (final l in asStr(m['new_string']).split('\n')) '+$l']);
  }

  for (final MapEntry(:key, :value) in v.entries) {
    if (key == 'old_string' || key == 'new_string') continue;
    if (key == 'edits' && value is List) {
      value.whereType<Map<dynamic, dynamic>>().forEach(edit);
    } else {
      final text = value is String ? value : jsonEncode(value);
      out.addAll(text.contains('\n') ? ['$key:', ...text.split('\n')] : ['$key: $text']);
    }
  }
  if (v.containsKey('old_string')) edit(v);
  return out;
}

class _DetailLine extends StatelessWidget {
  const _DetailLine(this.line);
  final String line;

  @override
  Widget build(BuildContext context) => Container(
        width: double.infinity,
        color: line.startsWith('+')
            ? MuColors.addedSoft
            : line.startsWith('-')
                ? MuColors.dangerSoft
                : null,
        padding: const EdgeInsets.symmetric(horizontal: MuSpace.x5, vertical: 1),
        child: Text(line, style: MuText.mono.copyWith(fontSize: 12)),
      );
}

// -- pictures -------------------------------------------------------------------------------------------------------

/// A picture from the desktop, fetched when it is first shown. Tap to see it whole.
class MuPicture extends StatefulWidget {
  const MuPicture(this.src, {super.key, this.alt = ''});
  final String src, alt;

  @override
  State<MuPicture> createState() => _MuPictureState();
}

class _MuPictureState extends State<MuPicture> {
  late final SessionStore _store = CoreScope.of(context).store;
  late final _bytes = _store.caps.value.media ? _store.media(widget.src) : null;

  @override
  Widget build(BuildContext context) {
    final name = widget.alt.isEmpty ? widget.src.split(RegExp(r'[\\/]')).last : widget.alt;
    Widget missing() => Row(
          mainAxisSize: MainAxisSize.min,
          children: [
            Icon(Icons.image_outlined, size: 18, color: MuColors.ink3),
            const SizedBox(width: MuSpace.x2),
            Flexible(child: Text(name, style: MuText.bodySmall, maxLines: 1, overflow: TextOverflow.ellipsis)),
          ],
        );
    return FutureBuilder(
      future: _bytes,
      builder: (context, snap) {
        final data = snap.data;
        if (data == null) {
          final loading = _bytes != null && snap.connectionState != ConnectionState.done;
          return loading
              ? Container(
                  height: 160,
                  decoration: BoxDecoration(color: MuColors.bg1, borderRadius: MuRadius.rLg),
                  child: const Center(child: CircularProgressIndicator(strokeWidth: 2)),
                )
              : missing();
        }
        final image = Image.memory(data, semanticLabel: name, fit: BoxFit.contain, gaplessPlayback: true, errorBuilder: (_, __, ___) => missing());
        return Align(
          alignment: Alignment.centerLeft,
          child: ConstrainedBox(
            constraints: const BoxConstraints(maxHeight: 320),
            child: Pressable(
              radius: MuRadius.lg,
              semanticLabel: 'Picture: $name. Open',
              onTap: () => Navigator.of(context).push(MaterialPageRoute<void>(builder: (_) => _PicturePage(name: name, child: image))),
              child: ClipRRect(borderRadius: MuRadius.rLg, child: image),
            ),
          ),
        );
      },
    );
  }
}

class _PicturePage extends StatelessWidget {
  const _PicturePage({required this.name, required this.child});
  final String name;
  final Widget child;

  @override
  Widget build(BuildContext context) => Scaffold(
        backgroundColor: MuColors.bg0,
        body: SafeArea(
          child: Stack(
            children: [
              Positioned.fill(child: InteractiveViewer(maxScale: 6, child: Center(child: child))),
              Positioned(
                left: MuSpace.x1,
                top: MuSpace.x1,
                child: MuIconButton(
                  icon: Icons.close_rounded,
                  label: 'Close',
                  color: MuColors.ink1,
                  filled: true,
                  onPressed: () => Navigator.of(context).pop(),
                ),
              ),
            ],
          ),
        ),
      );
}

// -- research plan --------------------------------------------------------------------------------------------------

/// The angles of a research plan the lead proposed, as (title, task); null when it cannot be read (yet).
({String summary, List<(String, String)> angles})? parseResearchPlan(String json) {
  try {
    final m = asMap(jsonDecode(json));
    final angles = [
      for (final a in mapsOf(m['angles']))
        if (asStr(a['task']).trim().isNotEmpty) (asStr(a['title']).trim(), asStr(a['task']).trim()),
    ];
    return angles.isEmpty ? null : (summary: asStr(m['summary']).trim(), angles: angles);
  } on FormatException {
    return null;
  }
}

class ResearchPlanCard extends StatelessWidget {
  const ResearchPlanCard(this.json, {super.key});
  final String json;

  @override
  Widget build(BuildContext context) {
    final plan = parseResearchPlan(json);
    return Container(
      padding: const EdgeInsets.all(MuSpace.x4),
      decoration: muSurface(MuLevel.raised, radius: MuRadius.lg),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Text('Research plan', style: MuText.headline),
          if (plan == null)
            Padding(padding: const EdgeInsets.only(top: MuSpace.x2), child: Text('Writing the plan…', style: MuText.bodySmall))
          else ...[
            if (plan.summary.isNotEmpty) Padding(padding: const EdgeInsets.only(top: MuSpace.x2), child: Text(plan.summary, style: MuText.bodySmall)),
            for (final (i, (title, task)) in plan.angles.indexed)
              Padding(
                padding: const EdgeInsets.only(top: MuSpace.x3),
                child: Row(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    SizedBox(width: 24, child: Text('${i + 1}', style: MuText.label.copyWith(color: MuColors.ink3))),
                    Expanded(
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: [
                          if (title.isNotEmpty) Text(title, style: MuText.label),
                          Text(task, style: MuText.caption, maxLines: 3, overflow: TextOverflow.ellipsis),
                        ],
                      ),
                    ),
                  ],
                ),
              ),
          ],
        ],
      ),
    );
  }
}

// -- usage warning --------------------------------------------------------------------------------------------------

/// "Claude weekly limit runs out in 3h": shown before it happens, tap for the numbers.
class PaceStrip extends StatelessWidget {
  const PaceStrip({super.key, this.onTap});
  final VoidCallback? onTap;

  @override
  Widget build(BuildContext context) {
    final store = CoreScope.of(context).store;
    return ValueListenableBuilder<Quotas>(
      valueListenable: store.quotas,
      builder: (context, q, _) => Column(
        children: [
          for (final p in q.pace)
            Padding(
              padding: const EdgeInsets.only(bottom: MuSpace.x3),
              child: Pressable(
                radius: MuRadius.lg,
                dimDisabled: false,
                semanticLabel: _text(p),
                onTap: onTap,
                child: Container(
                  width: double.infinity,
                  padding: const EdgeInsets.symmetric(horizontal: MuSpace.x4, vertical: MuSpace.x3),
                  decoration: BoxDecoration(color: MuColors.bg2, borderRadius: MuRadius.rLg),
                  child: Row(
                    children: [
                      Icon(Icons.speed_rounded, size: 18, color: MuColors.warn),
                      const SizedBox(width: MuSpace.x3),
                      Expanded(child: Text(_text(p), style: MuText.bodySmall.copyWith(color: MuColors.ink1))),
                    ],
                  ),
                ),
              ),
            ),
        ],
      ),
    );
  }

  static String _text(PaceWarning p) =>
      'At this pace the ${p.name} ${p.limit} limit runs out ${p.runsOut}${p.reset.isEmpty ? '' : ', before it resets ${p.reset}'}.';
}

// -- moving a chat --------------------------------------------------------------------------------------------------

/// The modes a project session can be in, as (wire name, label, what it does).
const kModes = [
  ('build', 'Build', 'Works on the project'),
  ('plan', 'Plan', 'Plans first and changes nothing'),
  ('research', 'Research', 'Looks things up and writes a report'),
];

Future<void> pickMode(BuildContext context, SessionStore store, String sid) => showMuSheet<void>(
      context,
      (ctx) => MuSheet(
        title: 'Mode',
        child: Column(
          children: [
            for (final (mode, label, what) in kModes)
              SheetAction(
                store.header.value.mode == mode ? Icons.radio_button_checked_rounded : Icons.radio_button_unchecked_rounded,
                label,
                () {
                  Navigator.pop(ctx);
                  runAndReport(context, store.setMode(mode, sessionId: sid));
                },
                detail: what,
              ),
          ],
        ),
      ),
    );
