import '../../state/connection_controller.dart';
import '../core_scope.dart';
import '../errors.dart' show humanErrorCode;
import '../format.dart';
import '../material.dart';
import '../screens/pair_screen.dart';
import '../theme.dart';
import 'common.dart';
import 'live_clock.dart';

/// Human sentence for a connection failure [kind] (`auth|network|timeout|stale|protocol|internal`). The raw
/// error text is only shown for a kind this app does not know.
String connectionErrorText(String kind, String? raw, String host, {String code = ''}) {
  final h = host.isEmpty ? 'The desktop' : host;
  // Machine codes win over the kind: they are the precise cause.
  switch (code) {
    case 'abi_mismatch':
      return humanErrorCode(code);
    case 'arg_too_long':
      return 'The pairing code is too long to be valid. Scan the QR code from Mu on the desktop again.';
    case 'snapshot_too_large':
      return humanErrorCode(code);
    case 'bad_ticket':
      return 'That pairing code is not valid. Scan the QR code from Mu on the desktop again.';
  }
  switch (kind) {
    case 'auth':
      return '$h no longer recognises this phone. It was removed or its pairing was reset. Scan a new QR code to pair again.';
    case 'network':
      return 'Could not reach $h. Make sure Mu is running there with Remote Control on, and that this phone has internet.';
    case 'timeout':
      return '$h did not answer in time. It may be asleep or busy.';
    case 'stale':
      return 'Connection went quiet.';
    case 'protocol':
      return '$h uses a different protocol version. Update Mu on the desktop and on this phone.';
    default:
      return raw == null || raw.isEmpty ? 'Connection to $h failed.' : raw;
  }
}

/// Connection status strip driven by [ConnectionController]. Hidden while connected. The first line says
/// what is happening (14-15 sp, semibold); the instruction below it is never truncated.
class ConnectionBanner extends StatelessWidget {
  /// [compact] (another strip is showing below): at most two lines of title and four of detail.
  const ConnectionBanner({super.key, this.compact = false});
  final bool compact;

  @override
  Widget build(BuildContext context) {
    final conn = CoreScope.of(context).connection;
    return ListenableBuilder(
      listenable: conn,
      builder: (context, _) {
        final (key, child) = _content(context, conn);
        return AnimatedSwitcher(
          duration: MuMotion.d(context, MuMotion.base),
          child: KeyedSubtree(key: ValueKey(key), child: child ?? const SizedBox(width: double.infinity)),
        );
      },
    );
  }

  (String, Widget?) _content(BuildContext context, ConnectionController conn) {
    final host = conn.host.isEmpty ? 'desktop' : conn.host;
    final compact = this.compact;
    switch (conn.state) {
      case ConnState.unpaired:
        return ('none', null);
      case ConnState.connected:
        // Linked, but the desktop's last snapshot was too big to show: say so until a good one arrives.
        if (conn.lastErrorCode == 'snapshot_too_large') {
          return (
            'too-large',
            _Strip(
              tone: _Tone.warn,
              leading: Icon(Icons.warning_amber_rounded, size: 20, color: MuColors.warn),
              title: 'Some data is missing',
              detail: connectionErrorText(conn.lastErrorKind, conn.lastError, host, code: conn.lastErrorCode),
              compact: compact,
            ),
          );
        }
        return ('none', null);
      case ConnState.connecting:
        return (
          'connecting',
          _Strip(
            tone: _Tone.info,
            leading: const _Spin(),
            title: 'Connecting to $host…',
            compact: compact,
          ),
        );
      case ConnState.reconnecting:
        return (
          'reconnecting',
          _Strip(
            tone: _Tone.warn,
            leading: const _Spin(),
            compact: compact,
            textBuilder: (_) => LiveClock(
              builder: (_) {
                final at = conn.nextRetryAt;
                final secs = at == null ? 0 : at.difference(muNow()).inSeconds + 1;
                // Compact: one line, the desktop is named in the detail.
                final to = compact ? '' : ' to $host';
                final base = at == null
                    ? 'Reconnecting$to…'
                    : (secs > 0 ? 'Reconnecting$to in ${secs}s' : 'Reconnecting$to…');
                final n = conn.attempt;
                final reason = conn.lastError;
                return _Lines(
                  title: '$base${n > 1 ? ' (try $n)' : ''}',
                  detail: reason != null && reason.isNotEmpty
                      ? connectionErrorText(conn.lastErrorKind, reason, host, code: conn.lastErrorCode)
                      : null,
                  compact: compact,
                );
              },
            ),
            actionLabel: 'Retry now',
            onAction: conn.retryNow,
          ),
        );
      case ConnState.offline:
        return (
          'offline',
          _Strip(
            tone: _Tone.warn,
            leading: Icon(Icons.cloud_off_rounded, size: 20, color: MuColors.warn),
            title: 'Offline',
            detail: conn.lastError != null && conn.lastError!.isNotEmpty
                ? connectionErrorText(conn.lastErrorKind, conn.lastError, host, code: conn.lastErrorCode)
                : 'The phone is not trying to reach $host right now.',
            compact: compact,
            actionLabel: 'Reconnect',
            onAction: conn.retryNow,
          ),
        );
      case ConnState.needsRepair:
        // The desktop revoking this phone is the usual cause; a rejected ticket says so instead.
        final badCode = conn.lastErrorCode == 'bad_ticket' || conn.lastErrorCode == 'arg_too_long';
        return (
          'repair',
          _Strip(
            tone: _Tone.danger,
            leading: Icon(Icons.link_off_rounded, size: 20, color: MuColors.danger),
            title: badCode ? 'Pairing code not valid' : 'Pairing was removed',
            detail: badCode
                ? connectionErrorText('', null, host, code: conn.lastErrorCode)
                : connectionErrorText('auth', null, host),
            compact: compact,
            actionLabel: 'Pair again',
            onAction: () => Navigator.of(context).push(
              MaterialPageRoute<void>(builder: (_) => const PairScreen(asRoute: true)),
            ),
          ),
        );
    }
  }
}

enum _Tone { info, warn, danger }

class _Spin extends StatelessWidget {
  const _Spin();
  @override
  Widget build(BuildContext context) =>
      SizedBox(width: 20, height: 20, child: Padding(padding: const EdgeInsets.all(2), child: CircularProgressIndicator(strokeWidth: 2, color: MuColors.warn)));
}

class _Lines extends StatelessWidget {
  const _Lines({required this.title, this.detail, this.compact = false});
  final String title;
  final String? detail;
  final bool compact;

  @override
  Widget build(BuildContext context) {
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      mainAxisSize: MainAxisSize.min,
      children: [
        Text(title, style: MuText.headline, maxLines: compact ? 2 : null, overflow: compact ? TextOverflow.ellipsis : null),
        if (detail != null) ...[
          const SizedBox(height: 2),
          Text(detail!, style: MuText.bodySmall.copyWith(color: MuColors.ink2), maxLines: compact ? 4 : null, overflow: compact ? TextOverflow.ellipsis : null),
        ],
      ],
    );
  }
}

class _Strip extends StatelessWidget {
  const _Strip({
    required this.tone,
    required this.leading,
    this.title,
    this.detail,
    this.textBuilder,
    this.actionLabel,
    this.onAction,
    this.compact = false,
  });

  final bool compact;
  final _Tone tone;
  final Widget leading;
  final String? title, detail;
  final WidgetBuilder? textBuilder;
  final String? actionLabel;
  final VoidCallback? onAction;

  @override
  Widget build(BuildContext context) {
    final (fill, line) = switch (tone) {
      _Tone.info => (MuColors.bg2, MuColors.lineStrong),
      _Tone.warn => (MuColors.bg1, MuColors.warnLine),
      _Tone.danger => (MuColors.dangerSoft, MuColors.dangerLine),
    };
    // Never truncated, but it cannot take over the screen at huge text sizes either: it scrolls past 25%.
    final text = ConstrainedBox(
      constraints: BoxConstraints(maxHeight: MediaQuery.sizeOf(context).height * 0.25),
      child: SingleChildScrollView(
        child: textBuilder != null ? textBuilder!(context) : _Lines(title: title ?? '', detail: detail, compact: compact),
      ),
    );
    final action = actionLabel == null ? null : MuButton(label: actionLabel!, kind: MuButtonKind.secondary, onPressed: onAction);
    // At very large text sizes the action goes under the text instead of squeezing it.
    final stacked = MediaQuery.textScalerOf(context).scale(14) > 14 * 1.35;
    return Semantics(
      liveRegion: true,
      container: true,
      child: Container(
        width: double.infinity,
        padding: const EdgeInsets.fromLTRB(MuSpace.x4, MuSpace.x2, MuSpace.x2, MuSpace.x2),
        decoration: BoxDecoration(color: fill, border: Border(bottom: BorderSide(color: line))),
        child: stacked
            ? Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Row(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Padding(padding: const EdgeInsets.only(top: 2), child: leading),
                      const SizedBox(width: MuSpace.x3),
                      Expanded(child: text),
                    ],
                  ),
                  if (action != null) Align(alignment: Alignment.centerRight, child: action),
                ],
              )
            : Row(
                crossAxisAlignment: CrossAxisAlignment.center,
                children: [
                  leading,
                  const SizedBox(width: MuSpace.x3),
                  Expanded(child: Padding(padding: const EdgeInsets.symmetric(vertical: MuSpace.x1), child: text)),
                  if (action != null) ...[const SizedBox(width: MuSpace.x2), action],
                ],
              ),
      ),
    );
  }
}
