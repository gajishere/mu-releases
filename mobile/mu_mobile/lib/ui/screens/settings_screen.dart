import '../../protocol/protocol.dart';
import '../../state/app_version.dart';
import '../../state/connection_controller.dart';
import '../../state/notification_backend.dart' show NotifPermission;
import '../../state/notification_service.dart' show StayStatus;
import '../../state/session_store.dart';
import '../core_scope.dart';
import '../errors.dart';
import '../material.dart';
import '../theme.dart';
import '../widgets/bypass_strip.dart';
import '../widgets/common.dart';
import '../widgets/forget.dart';
import '../widgets/pressable.dart';
import '../widgets/top_bar.dart';

/// Settings route: background connection and notifications, bypass state, the paired desktop, About.
class SettingsScreen extends StatelessWidget {
  const SettingsScreen({super.key});

  static Future<void> open(BuildContext context) =>
      Navigator.of(context).push(MaterialPageRoute<void>(builder: (_) => const SettingsScreen()));

  @override
  Widget build(BuildContext context) {
    final core = CoreScope.of(context);
    final conn = core.connection;
    final store = core.store;
    final notif = core.notifications;
    return Scaffold(
      backgroundColor: MuColors.bg0,
      body: SafeArea(
        child: Column(
          children: [
            const MuTopBar(title: 'Settings', back: true),
            Expanded(
              child: ListView(
                padding: const EdgeInsets.fromLTRB(MuSpace.x4, MuSpace.x2, MuSpace.x4, MuSpace.x8),
                children: [
                  const SectionLabel('Background'),
                  const SizedBox(height: MuSpace.x2),
                  if (notif.supported)
                    _Card(top: MuSpace.x2,
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.stretch,
                        children: [
                          ValueListenableBuilder<bool>(
                            valueListenable: notif.stayConnected,
                            builder: (context, on, _) => SwitchRow(
                              title: 'Stay connected in background',
                              subtitle:
                                  'Keeps the link to your desktop alive while the phone is locked or you use other apps, so approvals and questions reach you at once. Swiping Mu away stops it.',
                              value: on,
                              onChanged: (v) async {
                                final ok = await notif.setStayConnected(v);
                                if (!ok && v && context.mounted) {
                                  showMuSnack(
                                    context,
                                    notif.permissionDenied.value
                                        ? 'Notifications are blocked. Allow them for Mu in Android Settings.'
                                        : 'Could not start the background connection.',
                                    error: true,
                                  );
                                }
                              },
                            ),
                          ),
                          ValueListenableBuilder<bool>(
                            valueListenable: notif.stayConnected,
                            builder: (context, on, _) => Padding(
                              padding: const EdgeInsets.only(top: MuSpace.x2),
                              child: Text(
                                on
                                    ? 'A persistent notification shows while this is on (Android requires it). It uses a little battery.'
                                    : 'Turning it on asks for notification permission and shows a persistent notification. It uses a little battery.',
                                style: MuText.caption,
                              ),
                            ),
                          ),
                          ValueListenableBuilder<NotifPermission>(
                            valueListenable: notif.permissionState,
                            builder: (_, p, __) => switch (p) {
                              NotifPermission.denied => const _Note(
                                  'Notifications are blocked for Mu. Without them the background link and alerts cannot work. '
                                  'Turn the switch on to be asked again.',
                                ),
                              NotifPermission.permanentlyDenied => const _Note(
                                  'Notifications are blocked for Mu. Android will not ask again: open Android Settings, '
                                  'Apps, Mu, Notifications and allow them there.',
                                ),
                              _ => const SizedBox.shrink(),
                            },
                          ),
                          ValueListenableBuilder<StayStatus>(
                            valueListenable: notif.stayStatus,
                            builder: (_, s, __) => switch (s) {
                              StayStatus.pausedByAndroid => const _Note(
                                  'Android paused the background link (daily limit). It resumes when you open Mu.',
                                ),
                              StayStatus.gaveUpOffline => const _Note('Stopped after 30 minutes offline.'),
                              _ => const SizedBox.shrink(),
                            },
                          ),
                        ],
                      ),
                    )
                  else
                    _Card(
                      child: Text(
                        'Background connection and notifications are available in the Android app.',
                        style: MuText.bodySmall,
                      ),
                    ),
                  if (notif.supported) ...[
                    const SizedBox(height: MuSpace.x5),
                    const SectionLabel('Notify me about'),
                    const SizedBox(height: MuSpace.x2),
                    _Card(top: MuSpace.x2,
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.stretch,
                        children: [
                          ValueListenableBuilder<bool>(
                            valueListenable: notif.notifyApprovals,
                            builder: (_, on, __) => SwitchRow(
                              title: 'Approvals and questions',
                              subtitle: 'When the desktop needs your approval or an answer.',
                              value: on,
                              onChanged: (v) async {
                                await notif.setNotifyApprovals(v);
                                if (v) await notif.ensurePermission();
                              },
                            ),
                          ),
                          const _Divider(),
                          ValueListenableBuilder<bool>(
                            valueListenable: notif.notifyFinished,
                            builder: (_, on, __) => SwitchRow(
                              title: 'Run finished or failed',
                              subtitle: 'When a run completes or stops with an error.',
                              value: on,
                              onChanged: (v) async {
                                await notif.setNotifyFinished(v);
                                if (v) await notif.ensurePermission();
                              },
                            ),
                          ),
                          const _Divider(),
                          Pressable(
                            radius: MuRadius.sm,
                            semanticLabel: 'Send test notification',
                            onTap: () async {
                              final ok = await notif.sendTest();
                              if (context.mounted) {
                                showMuSnack(
                                  context,
                                  ok ? 'Test notification sent.' : 'Could not show it. Check the notification permission.',
                                  error: !ok,
                                );
                              }
                            },
                            child: Container(
                              width: double.infinity,
                              padding: const EdgeInsets.symmetric(vertical: MuSpace.x3),
                              child: Row(
                                children: [
                                  Icon(Icons.notifications_active_outlined, size: 20, color: MuColors.ink2),
                                  const SizedBox(width: MuSpace.x3),
                                  Expanded(child: Text('Send test notification', style: MuText.label)),
                                  Icon(Icons.chevron_right_rounded, size: 20, color: MuColors.ink3),
                                ],
                              ),
                            ),
                          ),
                          Text(
                            'They only appear while Mu is in the background. Turn on "Stay connected" above, or Android soon pauses the link and they stop arriving.',
                            style: MuText.caption,
                          ),
                        ],
                      ),
                    ),
                  ],
                  const SizedBox(height: MuSpace.x5),
                  const SectionLabel('Approvals'),
                  const SizedBox(height: MuSpace.x2),
                  ListenableBuilder(
                    listenable: Listenable.merge([store.header, store.caps]),
                    builder: (context, _) => _ApprovalsCard(store: store),
                  ),
                  const SizedBox(height: MuSpace.x5),
                  const SectionLabel('Appearance'),
                  const SizedBox(height: MuSpace.x2),
                  ValueListenableBuilder<Brightness?>(
                    valueListenable: core.appearance,
                    builder: (_, b, __) => SegmentedButton<Brightness?>(
                      showSelectedIcon: false,
                      segments: const [
                        ButtonSegment(value: null, label: Text('System')),
                        ButtonSegment(value: Brightness.light, label: Text('Light')),
                        ButtonSegment(value: Brightness.dark, label: Text('Dark')),
                      ],
                      selected: {b},
                      onSelectionChanged: (v) => core.setAppearance(v.first),
                    ),
                  ),
                  const SizedBox(height: MuSpace.x5),
                  const SectionLabel('Desktop'),
                  const SizedBox(height: MuSpace.x2),
                  ListenableBuilder(
                    listenable: Listenable.merge([conn, store.caps]),
                    builder: (context, _) {
                      final caps = store.caps.value;
                      return _Card(
                        child: Column(
                          crossAxisAlignment: CrossAxisAlignment.start,
                          children: [
                            _Kv('Name', conn.host.isEmpty ? 'Unknown' : conn.host),
                            _Kv('Status', _stateWord(conn.state)),
                            _Kv('This phone', conn.deviceName),
                            _Kv('Protocol', caps.isLegacy ? 'Legacy (older desktop)' : 'v${caps.proto}'),
                          ],
                        ),
                      );
                    },
                  ),
                  const SizedBox(height: MuSpace.x5),
                  const SectionLabel('About'),
                  const SizedBox(height: MuSpace.x2),
                  _Card(
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: [
                          const _Kv('Mu Mobile', 'Version $kAppVersion'),
                          const SizedBox(height: MuSpace.x2),
                          Row(
                            crossAxisAlignment: CrossAxisAlignment.start,
                            children: [
                              Padding(
                                padding: const EdgeInsets.only(top: 2),
                                child: Icon(Icons.lock_outline_rounded, size: 16, color: MuColors.ok),
                              ),
                              const SizedBox(width: MuSpace.x2),
                              Expanded(
                                child: Text(
                                  'The connection is end-to-end encrypted over iroh. Only this phone and your desktop can read it.',
                                  style: MuText.bodySmall,
                                ),
                              ),
                            ],
                          ),
                        ],
                      ),
                    ),
                  const SizedBox(height: MuSpace.x6),
                  MuButton(
                    label: 'Forget this desktop',
                    icon: Icons.delete_outline_rounded,
                    kind: MuButtonKind.dangerSoft,
                    expand: true,
                    onPressed: () async {
                      final done = await confirmForgetDesktop(context);
                      if (done && context.mounted) Navigator.of(context).maybePop();
                    },
                  ),
                  Padding(
                    padding: const EdgeInsets.only(top: MuSpace.x2),
                    child: Text("You'll need to scan a new QR code.", style: MuText.caption, textAlign: TextAlign.center),
                  ),
                ],
              ),
            ),
          ],
        ),
      ),
    );
  }

  static String _stateWord(ConnState s) => switch (s) {
        ConnState.connected => 'Connected',
        ConnState.connecting => 'Connecting',
        ConnState.reconnecting => 'Reconnecting',
        ConnState.offline => 'Offline',
        ConnState.needsRepair => 'Needs re-pairing',
        ConnState.unpaired => 'Not paired',
      };
}

/// "Approvals": the state of the desktop's approvals and, when they are off, a cream button to turn them on.
class _ApprovalsCard extends StatelessWidget {
  const _ApprovalsCard({required this.store});
  final SessionStore store;

  @override
  Widget build(BuildContext context) {
    final off = store.header.value.bypass;
    final Caps caps = store.caps.value;
    final canTurnOn = store.supports('set_bypass');
    final known = caps.bypass || off;
    return _Card(
      border: off ? MuColors.dangerLine : null,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Row(
            children: [
              Icon(off ? Icons.shield_outlined : Icons.verified_user_outlined, size: 20, color: off ? MuColors.danger : MuColors.ok),
              const SizedBox(width: MuSpace.x2),
              Expanded(
                child: Text(
                  known ? (off ? 'Approvals are off' : 'Approvals are on') : 'Approvals status unknown',
                  style: MuText.label.copyWith(color: off ? MuColors.danger : MuColors.ink1),
                ),
              ),
            ],
          ),
          const SizedBox(height: MuSpace.x2),
          Text(
            off
                ? 'The desktop runs commands without asking you first.'
                : (caps.bypass
                    ? 'The desktop asks before it runs commands.'
                    : 'This desktop version does not report its approval setting.'),
            style: MuText.bodySmall,
          ),
          const SizedBox(height: MuSpace.x2),
          Text(
            'Approvals can only be switched off from an approval request, after a confirmation. You can switch them back on here at any time.',
            style: MuText.caption,
          ),
          if (off && canTurnOn)
            Padding(
              padding: const EdgeInsets.only(top: MuSpace.x3),
              child: MuButton(
                label: 'Turn approvals on',
                kind: MuButtonKind.primary,
                expand: true,
                onPressed: () => turnBypassOff(context),
              ),
            ),
        ],
      ),
    );
  }
}

class _Card extends StatelessWidget {
  const _Card({required this.child, this.border, this.top = MuSpace.x4});
  final Widget child;
  final Color? border;

  /// Smaller above a [SwitchRow], which brings its own.
  final double top;

  @override
  Widget build(BuildContext context) => Container(
        width: double.infinity,
        padding: EdgeInsets.fromLTRB(MuSpace.x4, top, MuSpace.x4, MuSpace.x4),
        decoration: muSurface(MuLevel.raised, border: border),
        child: child,
      );
}

/// A small explanation line under a setting (warn tone).
class _Note extends StatelessWidget {
  const _Note(this.text);
  final String text;

  @override
  Widget build(BuildContext context) => Padding(
        padding: const EdgeInsets.only(top: MuSpace.x2),
        child: Semantics(liveRegion: true, child: Text(text, style: MuText.caption.copyWith(color: MuColors.warn))),
      );
}

class _Divider extends StatelessWidget {
  const _Divider();
  @override
  Widget build(BuildContext context) => Container(height: 1, color: MuColors.line);
}

class _Kv extends StatelessWidget {
  const _Kv(this.k, this.v);
  final String k, v;

  @override
  Widget build(BuildContext context) {
    final value = Text(v, style: MuText.bodySmall.copyWith(color: MuColors.ink1));
    // At large text sizes (or a narrow card) the key goes above the value instead of squeezing it: no broken words.
    final stacked = MediaQuery.textScalerOf(context).scale(12) > 12 * 1.25;
    return Padding(
      padding: const EdgeInsets.symmetric(vertical: 3),
      child: stacked
          ? Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [Text(k, style: MuText.caption), value],
            )
          : Row(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                SizedBox(width: 96, child: Text(k, style: MuText.caption)),
                Expanded(child: value),
              ],
            ),
    );
  }
}
