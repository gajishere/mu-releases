import '../../protocol/protocol.dart';
import '../core_scope.dart';
import '../material.dart';
import '../motion.dart';
import '../screens/home_screen.dart' show nestSessions, sessionPlace, visibleSessions;
import '../screens/limits_screen.dart';
import '../screens/new_session_sheet.dart';
import '../screens/session_screen.dart';
import '../screens/settings_screen.dart';
import '../theme.dart';
import 'common.dart';
import 'live_clock.dart';
import 'pressable.dart';
import 'session_actions.dart';

/// The other sessions, one swipe away from any session.
class SessionDrawer extends StatelessWidget {
  const SessionDrawer({super.key, required this.current});
  final String current;

  @override
  Widget build(BuildContext context) {
    final core = CoreScope.of(context);
    final store = core.store;
    void close() => MuDrawer.of(context)?.close();
    return SafeArea(
      right: false,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Padding(
            padding: const EdgeInsets.fromLTRB(MuSpace.x4, MuSpace.x2, MuSpace.x2, MuSpace.x2),
            child: Row(
              children: [
                const MuLogo(size: 24),
                const SizedBox(width: MuSpace.x3),
                Expanded(child: Text('Sessions', style: MuText.title, maxLines: 1, overflow: TextOverflow.ellipsis)),
                MuIconButton(
                  icon: Icons.add_rounded,
                  label: 'New session',
                  color: MuColors.ink1,
                  filled: true,
                  onPressed: core.connection.isConnected
                      ? () {
                          close();
                          // The drawer is gone before the sheet is answered.
                          startNewSession(Navigator.of(context).context, replace: true);
                        }
                      : null,
                ),
              ],
            ),
          ),
          Expanded(
            child: ValueListenableBuilder<List<SessionSummary>>(
              valueListenable: store.sessions,
              builder: (context, all, _) {
                final shown = visibleSessions(all);
                final asking = shown.where(sessionNeedsYou);
                return ListView(
                  padding: const EdgeInsets.symmetric(horizontal: MuSpace.x2),
                  children: [
                    for (final (s, child) in [for (final s in asking) (s, false), ...nestSessions(shown.where((s) => !sessionNeedsYou(s)).toList())])
                      _Row(
                        s,
                        child: child,
                        here: s.id == current,
                        onTap: () {
                          close();
                          if (s.id != current) SessionScreen.swap(context, s.id);
                        },
                      ),
                  ],
                );
              },
            ),
          ),
          Container(height: 1, color: MuColors.line),
          Padding(
            padding: const EdgeInsets.symmetric(horizontal: MuSpace.x2, vertical: MuSpace.x1),
            child: Row(
              children: [
                Expanded(
                  child: Padding(
                    padding: const EdgeInsets.only(left: MuSpace.x2),
                    child: Text(core.connection.host, style: MuText.caption, maxLines: 1, overflow: TextOverflow.ellipsis),
                  ),
                ),
                MuIconButton(icon: Icons.speed_rounded, label: 'Usage', onPressed: () => LimitsScreen.open(context)),
                MuIconButton(icon: Icons.settings_outlined, label: 'Settings', onPressed: () => SettingsScreen.open(context)),
              ],
            ),
          ),
        ],
      ),
    );
  }
}

class _Row extends StatelessWidget {
  const _Row(this.s, {required this.child, required this.here, required this.onTap});
  final SessionSummary s;
  final bool child, here;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final asks = sessionNeedsYou(s);
    final title = s.title.isEmpty ? 'Untitled session' : s.title;
    final place = sessionPlace(s);
    final state = asks ? 'needs you' : (s.running ? 'running' : '');
    return Pressable(
      radius: MuRadius.lg,
      selected: here,
      semanticLabel: [title, if (place.isNotEmpty) place, if (state.isNotEmpty) state].join(', '),
      onTap: onTap,
      child: Container(
        width: double.infinity,
        padding: EdgeInsets.fromLTRB(child ? MuSpace.x8 : MuSpace.x3, MuSpace.x2 + 2, MuSpace.x3, MuSpace.x2 + 2),
        decoration: BoxDecoration(color: here ? MuColors.bg2 : null, borderRadius: MuRadius.rLg),
        child: Row(
          children: [
            Expanded(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(title, style: MuText.body.copyWith(height: 1.3), maxLines: 1, overflow: TextOverflow.ellipsis),
                  if (place.isNotEmpty) Text(place, style: MuText.caption, maxLines: 1, overflow: TextOverflow.ellipsis),
                ],
              ),
            ),
            if (state.isNotEmpty) ...[
              const SizedBox(width: MuSpace.x2),
              asks ? const CountBadge(count: 1) : PulseDot(color: MuColors.signal, size: 7),
            ],
          ],
        ),
      ),
    );
  }
}
