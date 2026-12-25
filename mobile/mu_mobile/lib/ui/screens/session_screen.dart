import '../../state/connection_controller.dart';
import '../../state/mu_core.dart';
import '../../state/session_store.dart';
import '../core_scope.dart';
import '../errors.dart';
import '../material.dart';
import '../motion.dart';
import '../squad_logic.dart';
import '../theme.dart';
import '../ui_clock.dart';
import '../widgets/bypass_strip.dart';
import '../widgets/common.dart';
import '../widgets/connection_banner.dart';
import '../widgets/lead_status.dart';
import '../widgets/pressable.dart';
import '../widgets/session_actions.dart';
import '../widgets/session_drawer.dart';
import '../widgets/session_menu.dart';
import '../widgets/tab_gate.dart';
import 'changes_screen.dart';
import 'chat_screen.dart';
import 'squad_screen.dart';

/// One session: Chat, Workers (with the run's timeline) and Changes. Opening it does not move the desktop, except on
/// an older desktop, which can only show its own active session.
class SessionScreen extends StatefulWidget {
  const SessionScreen({super.key, required this.sessionId});
  final String sessionId;

  static Route<void> _route(String id) => MaterialPageRoute<void>(builder: (_) => SessionScreen(sessionId: id));

  static Future<void> open(BuildContext context, String sessionId) => Navigator.of(context).push(_route(sessionId));

  /// Puts another session in this one's place: Back still leads home.
  static Future<void> swap(BuildContext context, String sessionId) => Navigator.of(context).pushReplacement(_route(sessionId));

  @override
  State<SessionScreen> createState() => _SessionScreenState();
}

class _SessionScreenState extends State<SessionScreen> with SingleTickerProviderStateMixin {
  late final MuCore _core = CoreScope.of(context);
  late final SessionStore _store = _core.store;
  late final UiClock _clock = UiClock(_store, _core.connection);
  late final TabController _tabs = TabController(length: 3, vsync: this);
  final ValueNotifier<int> _tab = ValueNotifier(ShellScope.chat);
  final Set<int> _visited = {ShellScope.chat};
  bool _opening = false, _reached = false;

  /// The latest session screen: the one it replaces is still fading out.
  static _SessionScreenState? _shown;
  String? _error;

  @override
  void initState() {
    super.initState();
    _shown = this;
    _tabs.addListener(() => _tab.value = _tabs.index);
    _tab.addListener(_onTab);
    _core.connection.addListener(_onConnection);
    _open();
  }

  @override
  void dispose() {
    _core.connection.removeListener(_onConnection);
    _tabs.dispose();
    _tab.dispose();
    _clock.dispose();
    if (identical(_shown, this)) MuSnackAnchor.onChat = false;
    super.dispose();
  }

  Future<void> _open() async {
    setState(() {
      _opening = true;
      _error = null;
    });
    final r = await _store.openSession(widget.sessionId);
    if (!mounted) return;
    setState(() {
      _opening = false;
      _error = r.ok ? null : humanError(r);
    });
  }

  void _onTab() {
    if (_tabs.index != _tab.value) _tabs.index = _tab.value;
    if (_tab.value != ShellScope.chat) FocusManager.instance.primaryFocus?.unfocus();
    setState(() => _visited.add(_tab.value));
  }

  void _onConnection() {
    // The desktop was forgotten: nothing here exists any more.
    if (_core.connection.state == ConnState.unpaired) Navigator.of(context).popUntil((r) => r.isFirst);
  }

  /// Whether the store is showing this session.
  bool get _ready {
    final here = _store.activeId.value == widget.sessionId;
    if (here) _reached = true;
    // An older desktop has one session on screen and the phone follows it.
    // One that is being left must not flash "another phone" on its way out.
    return here || (_reached && (!_store.caps.value.anySession || !identical(_shown, this)));
  }

  @override
  Widget build(BuildContext context) {
    MuSnackAnchor.onChat = _tab.value == ShellScope.chat;
    return ShellScope(
      tab: _tab,
      clock: _clock,
      child: PopScope(
        // Back from another tab goes to Chat first.
        canPop: _tab.value == ShellScope.chat,
        onPopInvokedWithResult: (didPop, _) {
          if (!didPop) _tab.value = ShellScope.chat;
        },
        child: MuDrawer(
          drawer: (context) => SessionDrawer(current: widget.sessionId),
          child: Scaffold(
          backgroundColor: MuColors.bg0,
          // The keyboard slides over it.
          bottomNavigationBar: ListenableBuilder(
            listenable: Listenable.merge([_store.activeId, _store.caps, _store.header]),
            // A chat has no workers and no changes, so nothing to switch between.
            builder: (context, _) => _ready && !_store.header.value.chat
                ? _Dock(tabs: _tabs, store: _store)
                : SizedBox(height: MediaQuery.viewPaddingOf(context).bottom),
          ),
          body: SafeArea(
            bottom: false,
            child: ListenableBuilder(
              listenable: Listenable.merge([_store.activeId, _store.sessions, _store.caps, _core.connection]),
              builder: (context, _) {
                final ready = _ready;
                return Column(
                  children: [
                    _Header(store: _store, sessionId: widget.sessionId, ready: ready),
                    const ConnectionBanner(compact: true),
                    const BypassStrip(),
                    Expanded(child: ready ? _pages() : _waiting()),
                  ],
                );
              },
            ),
          ),
        ),
        ),
      ),
    );
  }

  Widget _pages() => MuTabStack(
        index: _tab.value,
        pages: [
          for (final (i, page) in const [(0, ChatScreen()), (1, SquadScreen()), (2, ChangesScreen())])
            _visited.contains(i)
                ? TickerMode(
                    enabled: i == _tab.value,
                    child: TabActive(active: i == _tab.value, child: page),
                  )
                : null,
        ],
      );

  /// Opening, gone, taken over by another phone, or not reachable.
  Widget _waiting() {
    final connected = _core.connection.isConnected;
    final sessions = _store.sessions.value;
    final gone = connected && sessions.isNotEmpty && !sessions.any((s) => s.id == widget.sessionId);
    if (connected && _opening && !gone) {
      return Center(
        child: Semantics(label: 'Opening the session', child: const CircularProgressIndicator(strokeWidth: 2)),
      );
    }
    final (text, label, action) = gone && !_opening
        ? ('This session was deleted on the desktop.', 'Back to sessions', () => Navigator.of(context).pop())
        : !connected
            ? ('This session opens when the desktop is back.', 'Retry now', _core.connection.retryNow)
            : (_error ?? 'Another phone is showing a different session.', 'Open here', _open);
    return Center(
      child: SingleChildScrollView(
        padding: const EdgeInsets.all(MuSpace.x8),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            Text(text, textAlign: TextAlign.center, style: MuText.body.copyWith(color: MuColors.ink2)),
            const SizedBox(height: MuSpace.x4),
            MuButton(label: label, kind: MuButtonKind.secondary, onPressed: action),
          ],
        ),
      ),
    );
  }
}

/// Back (with how many OTHER sessions wait for the user), title, one status line, and the session menu.
class _Header extends StatelessWidget {
  const _Header({required this.store, required this.sessionId, required this.ready});
  final SessionStore store;
  final String sessionId;
  final bool ready;

  @override
  Widget build(BuildContext context) {
    return ListenableBuilder(
      listenable: Listenable.merge([store.header, store.sessions]),
      builder: (context, _) {
        final id = ready ? store.sessionId : sessionId;
        final summary = store.sessions.value.where((s) => s.id == id).firstOrNull;
        final title = summary?.title ?? (ready ? store.header.value.title : '');
        final others = store.sessions.value.where((s) => s.id != id && !s.archived && sessionNeedsYou(s)).length;
        return ConstrainedBox(
          constraints: const BoxConstraints(minHeight: 56),
          child: Row(
            children: [
              const SizedBox(width: MuSpace.x1),
              Stack(
                clipBehavior: Clip.none,
                children: [
                  MuIconButton(
                    icon: Icons.arrow_back_rounded,
                    label: others > 0 ? 'Back to sessions, $others waiting for you' : 'Back to sessions',
                    color: MuColors.ink1,
                    filled: true,
                    // Straight home, whichever tab is open.
                    onPressed: () => Navigator.of(context).pop(),
                  ),
                  if (others > 0)
                    Positioned(right: 2, top: 2, child: ExcludeSemantics(child: IgnorePointer(child: CountBadge(count: others)))),
                ],
              ),
              const SizedBox(width: MuSpace.x1),
              Expanded(
                child: Pressable(
                  radius: MuRadius.sm,
                  semanticLabel: '${title.isEmpty ? 'Untitled session' : title}. Switch session',
                  onTap: () => MuDrawer.of(context)?.open(),
                  child: SizedBox(
                    width: double.infinity,
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      mainAxisSize: MainAxisSize.min,
                      children: [
                        Row(
                          children: [
                            Flexible(
                              child: AnimatedSwitcher(
                                duration: MuMotion.d(context, MuMotion.base),
                                layoutBuilder: (now, before) => Stack(alignment: Alignment.centerLeft, children: [...before, if (now != null) now]),
                                child: Text(title.isEmpty ? 'Untitled session' : title,
                                    key: ValueKey(title), style: MuText.headline, maxLines: 1, overflow: TextOverflow.ellipsis),
                              ),
                            ),
                            Icon(Icons.unfold_more_rounded, size: 16, color: MuColors.ink3),
                          ],
                        ),
                        const SizedBox(height: 2),
                        if (ready) const SessionStatusLine() else Text(summary?.project ?? '', style: MuText.caption),
                      ],
                    ),
                  ),
                ),
              ),
              if (ready)
                Builder(
                  builder: (anchor) => MuIconButton(
                    icon: Icons.more_vert_rounded,
                    label: 'Session menu',
                    filled: true,
                    color: MuColors.ink1,
                    onPressed: () => showSessionMenu(context, anchor, summary),
                  ),
                ),
              const SizedBox(width: MuSpace.x1),
            ],
          ),
        );
      },
    );
  }
}

/// Chat, Workers and Changes, under the thumb.
class _Dock extends StatelessWidget {
  const _Dock({required this.tabs, required this.store});
  final TabController tabs;
  final SessionStore store;

  @override
  Widget build(BuildContext context) {
    // Short labels in a fixed-height row: cap how far they grow with the system text size.
    return MediaQuery.withClampedTextScaling(
      maxScaleFactor: 1.4,
      child: ListenableBuilder(
        listenable: Listenable.merge([store.workers, store.diff, tabs]),
        builder: (context, _) {
          final failed = failedWorkers(store.workers.value);
          final live = store.workers.value.where((w) => workerLive(workerStatus(w.status))).length;
          final files = store.diff.value?.files ?? 0;
          return SafeArea(
            top: false,
            minimum: const EdgeInsets.fromLTRB(MuSpace.x3, MuSpace.x1, MuSpace.x3, MuSpace.x2),
            child: TabBar(
              controller: tabs,
              indicator: ShapeDecoration(color: MuColors.bg3, shape: const StadiumBorder()),
              indicatorPadding: const EdgeInsets.symmetric(vertical: 4),
              // As wide as the icon and its count; the whole third of the row stays tappable.
              indicatorSize: TabBarIndicatorSize.label,
              splashBorderRadius: BorderRadius.circular(24),
              labelPadding: EdgeInsets.zero,
              labelStyle: MuText.label,
              unselectedLabelStyle: MuText.label,
              labelColor: MuColors.ink1,
              unselectedLabelColor: MuColors.ink3,
              dividerHeight: 0,
              tabs: [
                _IconTab(tabs.index == 0 ? Icons.chat_bubble_rounded : Icons.chat_bubble_outline_rounded, 'Chat'),
                _IconTab(
                  tabs.index == 1 ? Icons.groups_rounded : Icons.groups_outlined,
                  'Workers',
                  count: live,
                  detail: '${live > 0 ? ', $live running' : ''}${failed > 0 ? ', $failed failed' : ''}',
                  alert: failed > 0,
                ),
                _IconTab(
                  tabs.index == 2 ? Icons.difference_rounded : Icons.difference_outlined,
                  'Changes',
                  count: files,
                  detail: files > 0 ? ', $files ${files == 1 ? 'file' : 'files'}' : '',
                ),
              ],
            ),
          );
        },
      ),
    );
  }
}

/// A tab shown as an icon and a count. Its name is read by TalkBack and shown on a long press.
class _IconTab extends StatelessWidget {
  const _IconTab(this.icon, this.name, {this.count = 0, this.detail = '', this.alert = false});
  final IconData icon;
  final String name, detail;
  final int count;
  final bool alert;

  @override
  Widget build(BuildContext context) => Tooltip(
        message: name,
        excludeFromSemantics: true,
        child: Container(
          height: 48,
          constraints: const BoxConstraints(minWidth: 64),
          padding: const EdgeInsets.symmetric(horizontal: MuSpace.x4),
          child: Row(
            mainAxisSize: MainAxisSize.min,
            mainAxisAlignment: MainAxisAlignment.center,
            children: [
              Icon(icon, size: 22, semanticLabel: '$name$detail'),
              if (count > 0) ...[
                const SizedBox(width: MuSpace.x2),
                ExcludeSemantics(child: Text('$count', maxLines: 1)),
              ],
              if (alert) const Padding(padding: EdgeInsets.only(left: 6), child: DotBadge()),
            ],
          ),
        ),
      );
}
