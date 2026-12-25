import 'package:flutter/services.dart';

import '../../protocol/protocol.dart';
import '../../state/connection_controller.dart';
import '../../state/mu_core.dart';
import '../../state/session_store.dart';
import '../core_scope.dart';
import '../errors.dart';
import '../format.dart';
import '../material.dart';
import '../motion.dart';
import '../theme.dart';
import '../widgets/approval_card.dart';
import '../widgets/bypass_strip.dart';
import '../widgets/chat_extras.dart';
import '../widgets/common.dart';
import '../widgets/connection_banner.dart';
import '../widgets/live_clock.dart';
import '../widgets/pressable.dart';
import '../widgets/session_actions.dart';
import '../widgets/top_bar.dart';
import 'limits_screen.dart';
import 'new_session_sheet.dart';
import 'session_screen.dart';
import 'settings_screen.dart';

/// Sessions to show: archived hidden unless [showArchived], filtered by [query] (title / project / branch,
/// case-insensitive). Pinned ones first, then the desktop's order.
List<SessionSummary> visibleSessions(List<SessionSummary> all, {String query = '', bool showArchived = false}) {
  final q = query.trim().toLowerCase();
  bool match(SessionSummary s) =>
      q.isEmpty || s.title.toLowerCase().contains(q) || s.project.toLowerCase().contains(q) || s.branch.toLowerCase().contains(q);
  final shown = [for (final s in all) if ((showArchived || !s.archived) && match(s)) s];
  return [...shown.where((s) => s.pinned), ...shown.where((s) => !s.pinned)];
}

/// [list] with every session right below the one it was started from, when that one is in the list too. True: a child.
List<(SessionSummary, bool)> nestSessions(List<SessionSummary> list) {
  final out = <(SessionSummary, bool)>[];
  final ids = {for (final s in list) s.id}, done = <String>{};
  void add(SessionSummary s, bool child) {
    if (!done.add(s.id)) return;
    out.add((s, child));
    for (final c in list) {
      if (c.parentId == s.id) add(c, true);
    }
  }

  for (final s in list) {
    if (!ids.contains(s.parentId)) add(s, false);
  }
  for (final s in list) {
    add(s, false); // two that name each other as parent
  }
  return out;
}

/// What the row says below the title: where it works, and in which mode when that is not Build.
String sessionPlace(SessionSummary s) => [
      if (s.chat) 'Chat' else [s.project, s.branch].where((x) => x.isNotEmpty).join(' / '),
      if (s.mode == 'plan') 'Plan',
      if (s.mode == 'research') 'Research',
    ].where((x) => x.isNotEmpty).join('  ·  ');

/// The first screen: what is waiting for the user (answered right here), what is running, then the other sessions.
class HomeScreen extends StatefulWidget {
  const HomeScreen({super.key});

  @override
  State<HomeScreen> createState() => _HomeScreenState();
}

class _HomeScreenState extends State<HomeScreen> {
  final TextEditingController _query = TextEditingController();
  late final FocusNode _focus = FocusNode()
    ..addListener(() {
      if (_focus.hasFocus && !_searching) setState(() => _searching = true);
    });
  late final MuCore _core = CoreScope.of(context);
  bool _searching = false, _showArchived = false;
  Set<String> _seen = {};

  @override
  void initState() {
    super.initState();
    _core.openRequests.addListener(_onTapped);
    _core.store.needsYou.addListener(_onNeedsYou);
    _seen = _waitingIds();
    // The app was started from a notification.
    WidgetsBinding.instance.addPostFrameCallback((_) => _onTapped());
  }

  @override
  void dispose() {
    _core.openRequests.removeListener(_onTapped);
    _core.store.needsYou.removeListener(_onNeedsYou);
    _query.dispose();
    _focus.dispose();
    super.dispose();
  }

  /// A notification was tapped: show its session, above whatever was open.
  void _onTapped() {
    if (!mounted) return;
    final id = _core.takeTapped();
    if (id == null) return;
    Navigator.of(context).popUntil((r) => r.isFirst);
    SessionScreen.open(context, id);
  }

  Set<String> _waitingIds() => {
        for (final n in _core.store.needsYou.value) ...[
          if (n.approval != null) n.approval!.id,
          if (n.question != null) '${n.sessionId}?${n.question!.id}',
        ],
      };

  /// Haptic tick when something new waits for the user.
  void _onNeedsYou() {
    final now = _waitingIds();
    if (now.difference(_seen).isNotEmpty) HapticFeedback.heavyImpact();
    _seen = now;
  }

  void _stopSearch() => setState(() {
        _searching = false;
        _query.clear();
        _focus.unfocus();
      });

  @override
  Widget build(BuildContext context) {
    final store = _core.store;
    final conn = _core.connection;
    return PopScope(
      canPop: !_searching,
      onPopInvokedWithResult: (didPop, _) {
        if (!didPop) _stopSearch();
      },
      child: Scaffold(
        backgroundColor: MuColors.bg0,
        floatingActionButton: ListenableBuilder(
          listenable: conn,
          builder: (context, _) => AnimatedSwitcher(
            duration: MuMotion.d(context, MuMotion.page),
            transitionBuilder: (child, a) => FadeTransition(
              opacity: a,
              child: ScaleTransition(scale: Tween(begin: 0.9, end: 1.0).animate(CurvedAnimation(parent: a, curve: MuMotion.out)), child: child),
            ),
            child: conn.isConnected && !_searching
                ? MuButton(
                    label: 'New session',
                    icon: Icons.add_rounded,
                    kind: MuButtonKind.primary,
                    pill: true,
                    onPressed: () => startNewSession(context),
                  )
                : const SizedBox.shrink(),
          ),
        ),
        body: SafeArea(
          bottom: false,
          child: Column(
            children: [
              // The title folds away and the field takes its place at the top.
              MuSize(
                duration: MuMotion.d(context, MuMotion.base),
                child: _searching ? const SizedBox(width: double.infinity) : _titleBar(conn),
              ),
              if (_searching) const SizedBox(height: MuSpace.x2),
              _searchField(),
              const ConnectionBanner(),
              const BypassStrip(),
              Expanded(
                child: RefreshIndicator(
                  color: MuColors.ink1,
                  backgroundColor: MuColors.bg2,
                  onRefresh: () async {
                    final r = await store.refresh();
                    if (!r.ok && context.mounted) showMuSnack(context, humanError(r), error: true);
                  },
                  child: ListenableBuilder(
                    listenable: Listenable.merge([store.sessions, store.needsYou, store.caps]),
                    builder: (context, _) => _list(context, store),
                  ),
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }

  Widget _titleBar(ConnectionController conn) => ListenableBuilder(
        listenable: conn,
        builder: (context, _) => MuTopBar(
          title: 'Sessions',
          subtitle: conn.host,
          leading: const MuLogo(size: 24),
          actions: [
            MuIconButton(icon: Icons.speed_rounded, label: 'Usage', onPressed: () => LimitsScreen.open(context)),
            MuIconButton(icon: Icons.settings_outlined, label: 'Settings', onPressed: () => SettingsScreen.open(context)),
          ],
        ),
      );

  /// One field in both states: tapping it opens the keyboard and turns the icon into Back.
  Widget _searchField() => Padding(
        padding: const EdgeInsets.fromLTRB(MuSpace.x3, MuSpace.x1, MuSpace.x3, MuSpace.x2),
        child: Container(
          constraints: const BoxConstraints(minHeight: 48),
          decoration: BoxDecoration(color: MuColors.bg2, borderRadius: BorderRadius.circular(24)),
          child: Row(
            children: [
              AnimatedSwitcher(
                duration: MuMotion.d(context, MuMotion.page),
                child: _searching
                    ? MuIconButton(
                        key: const ValueKey('back'),
                        icon: Icons.arrow_back_rounded,
                        label: 'Close search',
                        color: MuColors.ink1,
                        onPressed: _stopSearch,
                      )
                    : SizedBox(
                        key: const ValueKey('icon'),
                        width: 48,
                        height: 48,
                        child: Icon(Icons.search_rounded, size: 20, color: MuColors.ink3),
                      ),
              ),
              Expanded(
                child: TextField(
                  controller: _query,
                  focusNode: _focus,
                  style: MuText.body,
                  cursorColor: MuColors.ink1,
                  onChanged: (_) => setState(() {}),
                  textInputAction: TextInputAction.search,
                  decoration: InputDecoration(
                    border: InputBorder.none,
                    hintText: 'Search sessions',
                    hintStyle: MuText.body.copyWith(color: MuColors.ink3),
                  ),
                ),
              ),
              if (_query.text.isNotEmpty)
                MuIconButton(icon: Icons.close_rounded, label: 'Clear search', onPressed: () => setState(_query.clear))
              else
                const SizedBox(width: MuSpace.x3),
            ],
          ),
        ),
      );

  Widget _list(BuildContext context, SessionStore store) {
    final all = store.sessions.value;
    final query = _query.text;
    final pad = EdgeInsets.fromLTRB(0, MuSpace.x2, 0, 88 + MediaQuery.viewPaddingOf(context).bottom);
    Widget row(SessionSummary s, {bool child = false}) => _SessionRow(key: ValueKey('row-${s.id}'), s: s, child: child);

    if (query.trim().isNotEmpty) {
      final hits = visibleSessions(all, query: query, showArchived: true);
      return ListView(
        padding: pad,
        children: [
          if (hits.isEmpty) _Message('No session matches "${query.trim()}".'),
          for (final s in hits) row(s),
        ],
      );
    }

    if (_searching) {
      final projects = {for (final s in all) if (s.project.isNotEmpty && !s.chat) s.project}.toList()
        ..sort((a, b) => a.toLowerCase().compareTo(b.toLowerCase()));
      return ListView(
        padding: pad,
        children: [
          if (projects.isNotEmpty) const _Section('Projects'),
          Padding(
            padding: const EdgeInsets.symmetric(horizontal: MuSpace.x4, vertical: MuSpace.x2),
            child: Wrap(
              spacing: MuSpace.x2,
              runSpacing: MuSpace.x2,
              children: [
                for (final p in projects)
                  MuChip(
                    label: p,
                    onTap: () => setState(() {
                      _query.text = p;
                      _focus.unfocus();
                    }),
                  ),
              ],
            ),
          ),
        ],
      );
    }

    final cards = store.needsYou.value;
    final carded = {for (final n in cards) n.sessionId};
    final shown = [for (final s in visibleSessions(all)) if (!carded.contains(s.id)) s];
    final waiting = shown.where(sessionNeedsYou).toList();
    final running = shown.where((s) => !sessionNeedsYou(s) && s.running).toList();
    final rest = nestSessions(shown.where((s) => !sessionNeedsYou(s) && !s.running).toList());
    // A child goes with the session above it, whenever it was last used.
    final groups = <String, List<(SessionSummary, bool)>>{};
    var group = '';
    for (final r in rest) {
      if (!r.$2) group = _when(r.$1);
      (groups[group] ??= []).add(r);
    }
    final archived = [for (final s in all) if (s.archived && !carded.contains(s.id)) s];
    // When the list of cards changes, every card may have moved: see [ApprovalBody.armKey].
    final armKey = cards.map((n) => '${n.sessionId}:${n.approval?.id}').join('|');
    return ListView(
      padding: pad,
      children: [
        if (all.isEmpty) const _Message('No sessions yet. Start one and it runs on your desktop.'),
        const _StayOffer(),
        Padding(padding: const EdgeInsets.symmetric(horizontal: MuSpace.x3), child: PaceStrip(onTap: () => LimitsScreen.open(context))),
        if (cards.isNotEmpty || waiting.isNotEmpty) _Section('Needs you', count: cards.length + waiting.length),
        for (final n in cards) _NeedsYouCard(key: ValueKey('needs-${n.sessionId}'), item: n, armKey: armKey),
        for (final s in waiting) row(s),
        if (running.isNotEmpty) const _Section('Running'),
        for (final s in running) row(s),
        for (final group in const ['Pinned', 'Today', 'Yesterday', 'Earlier'])
          for (final (i, (s, child)) in (groups[group] ?? const []).indexed) ...[if (i == 0) _Section(group), row(s, child: child)],
        if (archived.isNotEmpty)
          Pressable(
            onTap: () => setState(() => _showArchived = !_showArchived),
            radius: 0,
            semanticLabel: _showArchived ? 'Hide archived sessions' : 'Show ${archived.length} archived ${archived.length == 1 ? 'session' : 'sessions'}',
            child: Padding(
              padding: const EdgeInsets.symmetric(horizontal: MuSpace.x4, vertical: MuSpace.x3),
              child: Row(
                children: [
                  Expanded(child: Text('ARCHIVED (${archived.length})', style: MuText.overline)),
                  AnimatedRotation(
                    turns: _showArchived ? 0.5 : 0,
                    duration: MuMotion.d(context, MuMotion.base),
                    curve: MuMotion.out,
                    child: Icon(Icons.expand_more_rounded, size: 20, color: MuColors.ink3),
                  ),
                ],
              ),
            ),
          ),
        MuExpand(
          open: _showArchived && archived.isNotEmpty,
          builder: (_) => Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [for (final s in archived) row(s)]),
        ),
      ],
    );
  }
}

/// The desktop's list headings. A session without a readable date counts as earlier.
String _when(SessionSummary s) {
  if (s.pinned) return 'Pinned';
  final at = DateTime.tryParse(s.updatedAt)?.toLocal();
  if (at == null) return 'Earlier';
  final now = muNow().toLocal();
  final days = DateTime.utc(now.year, now.month, now.day).difference(DateTime.utc(at.year, at.month, at.day)).inDays;
  return days <= 0 ? 'Today' : (days == 1 ? 'Yesterday' : 'Earlier');
}

/// Asked once after pairing: without the background link nothing can reach a locked phone.
class _StayOffer extends StatefulWidget {
  const _StayOffer();

  @override
  State<_StayOffer> createState() => _StayOfferState();
}

class _StayOfferState extends State<_StayOffer> {
  static const _pref = 'mu_stay_offer';
  late final MuCore _core = CoreScope.of(context);
  bool _show = false;

  @override
  void initState() {
    super.initState();
    final n = _core.notifications;
    if (!n.supported || n.stayConnected.value) return;
    _core.tickets.loadFlag(_pref).then((v) {
      if (mounted) setState(() => _show = v);
    });
  }

  Future<void> _answer(bool on) async {
    setState(() => _show = false);
    await _core.tickets.saveFlag(_pref, false);
    if (on && !await _core.notifications.setStayConnected(true) && mounted) {
      showMuSnack(context, 'Notifications are blocked. Allow them for Mu in Android Settings.', error: true);
    }
  }

  @override
  Widget build(BuildContext context) {
    if (!_show) return const SizedBox.shrink();
    return Container(
      margin: const EdgeInsets.symmetric(horizontal: MuSpace.x3, vertical: MuSpace.x2),
      padding: const EdgeInsets.all(MuSpace.x4),
      decoration: muSurface(MuLevel.raised),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Text('Get asked while the phone is locked?', style: MuText.headline),
          const SizedBox(height: MuSpace.x1),
          Text(
            'Mu stays connected in the background and alerts you when a session needs you. Android shows a permanent notification for it.',
            style: MuText.bodySmall,
          ),
          const SizedBox(height: MuSpace.x3),
          Wrap(
            spacing: MuSpace.x2,
            runSpacing: MuSpace.x2,
            children: [
              MuButton(label: 'Stay connected', kind: MuButtonKind.primary, onPressed: () => _answer(true)),
              MuButton(label: 'Not now', kind: MuButtonKind.ghost, onPressed: () => _answer(false)),
            ],
          ),
        ],
      ),
    );
  }
}

class _Section extends StatelessWidget {
  const _Section(this.text, {this.count = 0});
  final String text;
  final int count;

  @override
  Widget build(BuildContext context) => Padding(
        padding: const EdgeInsets.fromLTRB(MuSpace.x4, MuSpace.x4, MuSpace.x4, MuSpace.x1),
        child: Semantics(
          header: true,
          label: count > 0 ? '$text, $count' : text,
          excludeSemantics: true,
          child: Row(
            children: [
              Text(text.toUpperCase(), style: MuText.overline),
              if (count > 0) ...[const SizedBox(width: MuSpace.x2), CountBadge(count: count)],
            ],
          ),
        ),
      );
}

class _Message extends StatelessWidget {
  const _Message(this.text);
  final String text;

  @override
  Widget build(BuildContext context) => Padding(
        padding: const EdgeInsets.symmetric(horizontal: MuSpace.x8, vertical: 72),
        child: Text(text, textAlign: TextAlign.center, style: MuText.body.copyWith(color: MuColors.ink2)),
      );
}

/// An approval (answered here) or a question (answered in its session, where there is room for it).
class _NeedsYouCard extends StatelessWidget {
  const _NeedsYouCard({super.key, required this.item, required this.armKey});
  final NeedsYou item;
  final String armKey;

  @override
  Widget build(BuildContext context) {
    final title = item.title.isEmpty ? 'Untitled session' : item.title;
    void open() => SessionScreen.open(context, item.sessionId);
    final a = item.approval;
    if (a != null) {
      return ApprovalBody(
        key: ValueKey(a.id),
        approval: a,
        sessionId: item.sessionId,
        sessionTitle: title,
        onOpen: open,
        armKey: armKey,
      );
    }
    final items = item.question?.items ?? const <QuestionItem>[];
    return MuCard(
      margin: const EdgeInsets.symmetric(horizontal: MuSpace.x3, vertical: MuSpace.x2),
      header: SessionLink(title: title, onOpen: open),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Text(items.isEmpty ? 'The lead has a question.' : items.first.question, style: MuText.headline, maxLines: 4, overflow: TextOverflow.ellipsis),
          if (items.length > 1)
            Padding(
              padding: const EdgeInsets.only(top: MuSpace.x1),
              child: Text('and ${items.length - 1} more', style: MuText.caption),
            ),
          const SizedBox(height: MuSpace.x3),
          MuButton(label: 'Answer', kind: MuButtonKind.primary, expand: true, onPressed: open),
        ],
      ),
    );
  }
}

/// Tap opens the session, long press shows rename / pin / archive (also in the session's own menu).
class _SessionRow extends StatelessWidget {
  const _SessionRow({super.key, required this.s, this.child = false});
  final SessionSummary s;

  /// Started from the session above it.
  final bool child;

  @override
  Widget build(BuildContext context) {
    final waiting = sessionNeedsYou(s);
    final (Color? color, String word) = switch (s.status) {
      'needs_approval' => (MuColors.signal, 'Needs approval'),
      _ when waiting => (MuColors.signal, 'Needs your answer'),
      _ when s.running => (MuColors.signal, 'Running'),
      'done' => (MuColors.ok, 'Finished'),
      _ => (null, ''),
    };
    final at = DateTime.tryParse(s.updatedAt);
    final title = s.title.isEmpty ? 'Untitled session' : s.title;
    final where = sessionPlace(s);
    final age = at == null || s.running ? '' : fmtAgo(muNow().difference(at));
    return Pressable(
      radius: 0,
      minSize: const Size(48, 64),
      semanticLabel: [
        title,
        if (word.isNotEmpty) word,
        if (where.isNotEmpty) where,
        if (age.isNotEmpty) age,
        if (s.pinned) 'pinned',
        if (s.archived) 'archived',
      ].join(', '),
      onTap: () => SessionScreen.open(context, s.id),
      onLongPress: () => showSessionActions(context, s),
      // Two lines like the desktop's list: title and age, then where it runs and how it is doing.
      child: Padding(
        padding: EdgeInsets.fromLTRB(child ? MuSpace.x8 : MuSpace.x4, MuSpace.x3, MuSpace.x4, MuSpace.x3),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            Row(
              children: [
                Expanded(child: Text(title, style: MuText.headline, maxLines: 1, overflow: TextOverflow.ellipsis)),
                if (s.pinned) ...[const SizedBox(width: MuSpace.x2), Icon(Icons.push_pin_rounded, size: 14, color: MuColors.ink3)],
                if (age.isNotEmpty) ...[const SizedBox(width: MuSpace.x2), Text(age, style: MuText.caption)],
              ],
            ),
            const SizedBox(height: MuSpace.x1),
            Row(
              children: [
                Expanded(child: Text(where, style: MuText.caption, maxLines: 1, overflow: TextOverflow.ellipsis)),
                if (color != null) ...[
                  const SizedBox(width: MuSpace.x2),
                  if (waiting)
                    ConstrainedBox(constraints: const BoxConstraints(maxWidth: 220), child: MuChip(label: word, color: color, fill: MuColors.signalSoft))
                  else ...[
                    s.running ? PulseDot(color: color, size: 7) : StatusDot(color: color, size: 7),
                    const SizedBox(width: 6),
                    Text(word, style: MuText.caption),
                  ],
                ],
              ],
            ),
          ],
        ),
      ),
    );
  }
}
