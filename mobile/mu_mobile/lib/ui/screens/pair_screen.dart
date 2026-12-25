import '../../state/connection_controller.dart';
import '../core_scope.dart';
import '../material.dart';
import '../theme.dart';
import '../widgets/common.dart';
import '../widgets/connection_banner.dart';
import '../widgets/forget.dart';
import '../widgets/live_clock.dart';
import 'qr_scan_screen.dart';

/// Null when [raw] looks like a pairing ticket (bare or `mu-pair://`), else a message for the user.
String? validatePairingTicket(String raw) {
  final t = raw.trim();
  if (t.isEmpty) return 'Paste the pairing ticket first.';
  if (RegExp(r'\s').hasMatch(t) || t.length < 16) {
    return 'That does not look like a pairing ticket. Copy it again from Mu Desktop under Settings, Remote Control (it starts with mu-pair://).';
  }
  return null;
}

/// Pairing / reconnect screen. Shown full screen while there is no snapshot yet (first launch, bad
/// ticket, desktop unreachable at start) and as a route from the "Pair again" banner action.
class PairScreen extends StatefulWidget {
  const PairScreen({super.key, this.asRoute = false});

  /// Pushed on top of the shell: shows a back button and closes itself once connected.
  final bool asRoute;

  @override
  State<PairScreen> createState() => _PairScreenState();
}

class _PairScreenState extends State<PairScreen> {
  final TextEditingController _ticket = TextEditingController();
  bool _paste = false;
  String? _localError;
  bool _popped = false;

  @override
  void dispose() {
    _ticket.dispose();
    super.dispose();
  }

  Future<void> _scan() async {
    final ticket = await Navigator.of(context).push<String>(MaterialPageRoute(builder: (_) => const QrScanScreen()));
    if (!mounted) return;
    if (ticket == null) {
      setState(() => _paste = true); // camera unavailable or dismissed: offer pasting
      return;
    }
    await CoreScope.of(context).connection.pair(ticket);
  }

  Future<void> _submitPaste() async {
    final err = validatePairingTicket(_ticket.text);
    setState(() => _localError = err);
    if (err != null) return;
    await CoreScope.of(context).connection.pair(_ticket.text);
  }

  @override
  Widget build(BuildContext context) {
    final core = CoreScope.of(context);
    final conn = core.connection;
    return ListenableBuilder(
      listenable: conn,
      builder: (context, _) {
        if (widget.asRoute && conn.state == ConnState.connected && !_popped) {
          _popped = true;
          WidgetsBinding.instance.addPostFrameCallback((_) {
            if (mounted && Navigator.of(context).canPop()) Navigator.of(context).pop();
          });
        }
        final s = conn.state;
        final host = conn.host.isEmpty ? 'your desktop' : conn.host;
        final hostCap = conn.host.isEmpty ? 'Your desktop' : conn.host;
        final busy = s == ConnState.connecting;
        final (title, body) = switch (s) {
          ConnState.unpaired => ('Pair with Mu Desktop', 'Open Settings, Remote Control in Mu Desktop and scan the QR code. Everything is end-to-end encrypted.'),
          ConnState.connecting => ('Connecting to $host', 'Setting up the encrypted link. This usually takes a few seconds.'),
          ConnState.reconnecting => ('Looking for $host', 'Make sure Mu is open on the desktop with Remote Control enabled.'),
          ConnState.offline => ('Not connected', 'The phone is not trying to reach $host right now.'),
          ConnState.needsRepair when conn.firstPairing => (
              'This code does not work',
              'It expired, was already used, or was copied only in part. Open Settings, Remote Control in Mu Desktop and scan the code shown there now.',
            ),
          ConnState.needsRepair => ('Pairing was removed', '$hostCap no longer recognises this phone. Scan a fresh QR code to pair again.'),
          ConnState.connected => ('Connected', 'Connected to $host.'),
        };
        final showError = s != ConnState.unpaired &&
            s != ConnState.connected &&
            s != ConnState.needsRepair && // the body above already says it
            (conn.lastError ?? '').isNotEmpty;
        final canRetry = conn.hasTicket && (s == ConnState.reconnecting || s == ConnState.offline);
        return Scaffold(
          backgroundColor: MuColors.bg0,
          body: SafeArea(
            child: Column(
              children: [
                if (widget.asRoute)
                  Align(
                    alignment: Alignment.centerLeft,
                    child: MuIconButton(icon: Icons.arrow_back_rounded, label: 'Back', color: MuColors.ink1, onPressed: () => Navigator.of(context).maybePop()),
                  ),
                Expanded(
                  child: Center(
                    child: SingleChildScrollView(
                      padding: const EdgeInsets.symmetric(horizontal: MuSpace.x6, vertical: MuSpace.x6),
                      child: ConstrainedBox(
                        constraints: const BoxConstraints(maxWidth: 420),
                        child: Column(
                          crossAxisAlignment: CrossAxisAlignment.stretch,
                          children: [
                            const Center(child: MuLogo(size: 64)),
                            const SizedBox(height: MuSpace.x5),
                            Semantics(header: true, child: Text(title, textAlign: TextAlign.center, style: MuText.display)),
                            const SizedBox(height: MuSpace.x3),
                            Text(body, textAlign: TextAlign.center, style: MuText.bodySmall.copyWith(height: 1.6)),
                            if (core.initError != null) ...[
                              const SizedBox(height: MuSpace.x4),
                              _Notice(core.initError!),
                            ],
                            if (showError) ...[
                              const SizedBox(height: MuSpace.x4),
                              _Notice(connectionErrorText(conn.lastErrorKind, conn.lastError, conn.host, code: conn.lastErrorCode)),
                            ],
                            if (s == ConnState.reconnecting && conn.nextRetryAt != null) ...[
                              const SizedBox(height: MuSpace.x3),
                              LiveClock(
                                builder: (_) {
                                  final secs = conn.nextRetryAt!.difference(DateTime.now()).inSeconds + 1;
                                  return Text(
                                    secs > 0 ? 'Trying again in ${secs}s' : 'Trying again…',
                                    textAlign: TextAlign.center,
                                    style: MuText.caption.copyWith(color: MuColors.warn),
                                  );
                                },
                              ),
                            ],
                            const SizedBox(height: MuSpace.x6),
                            if (busy)
                              const MuButton(label: 'Connecting…', loading: true, expand: true, kind: MuButtonKind.primary, onPressed: null)
                            else if (canRetry) ...[
                              MuButton(label: 'Retry now', icon: Icons.refresh_rounded, kind: MuButtonKind.primary, expand: true, onPressed: conn.retryNow),
                              const SizedBox(height: MuSpace.x2),
                              MuButton(label: 'Scan a new QR code', icon: Icons.qr_code_scanner_rounded, expand: true, onPressed: _scan),
                            ] else
                              MuButton(
                                label: s == ConnState.needsRepair ? 'Scan a new QR code' : 'Scan QR code',
                                icon: Icons.qr_code_scanner_rounded,
                                kind: MuButtonKind.primary,
                                expand: true,
                                onPressed: _scan,
                              ),
                            const SizedBox(height: MuSpace.x2),
                            MuButton(
                              label: _paste ? 'Hide ticket field' : 'Paste a ticket instead',
                              kind: MuButtonKind.ghost,
                              expand: true,
                              onPressed: () => setState(() => _paste = !_paste),
                            ),
                            if (_paste) ...[
                              const SizedBox(height: MuSpace.x2),
                              TextField(
                                controller: _ticket,
                                minLines: 2,
                                maxLines: 4,
                                style: MuText.mono,
                                cursorColor: MuColors.ink1,
                                onChanged: (_) {
                                  if (_localError != null) setState(() => _localError = null);
                                },
                                decoration: InputDecoration(
                                  hintText: 'mu-pair://…',
                                  hintStyle: MuText.mono.copyWith(color: MuColors.ink3),
                                  filled: true,
                                  fillColor: MuColors.bg1,
                                  contentPadding: const EdgeInsets.all(MuSpace.x3),
                                  enabledBorder: OutlineInputBorder(borderRadius: MuRadius.rMd, borderSide: BorderSide(color: MuColors.lineStrong)),
                                  focusedBorder: OutlineInputBorder(borderRadius: MuRadius.rMd, borderSide: BorderSide(color: MuColors.ink1)),
                                ),
                              ),
                              if (_localError != null)
                                Padding(
                                  padding: const EdgeInsets.only(top: MuSpace.x2),
                                  child: Text(_localError!, style: MuText.caption.copyWith(color: MuColors.danger)),
                                ),
                              const SizedBox(height: MuSpace.x2),
                              MuButton(label: 'Connect with ticket', expand: true, onPressed: busy ? null : _submitPaste),
                            ],
                            if (conn.hasTicket) ...[
                              const SizedBox(height: MuSpace.x6),
                              MuButton(
                                label: 'Forget this desktop',
                                icon: Icons.delete_outline_rounded,
                                kind: MuButtonKind.ghost,
                                expand: true,
                                onPressed: () async {
                                  final done = await confirmForgetDesktop(context);
                                  if (done && context.mounted && widget.asRoute) Navigator.of(context).maybePop();
                                },
                              ),
                            ],
                          ],
                        ),
                      ),
                    ),
                  ),
                ),
              ],
            ),
          ),
        );
      },
    );
  }
}

class _Notice extends StatelessWidget {
  const _Notice(this.text);
  final String text;

  @override
  Widget build(BuildContext context) {
    return Semantics(
      liveRegion: true,
      child: Container(
        padding: const EdgeInsets.all(MuSpace.x3),
        decoration: BoxDecoration(
          color: MuColors.dangerSoft,
          borderRadius: MuRadius.rMd,
          border: Border.all(color: MuColors.dangerLine),
        ),
        child: Row(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Padding(padding: const EdgeInsets.only(top: 1), child: Icon(Icons.error_outline_rounded, size: 18, color: MuColors.danger)),
            const SizedBox(width: MuSpace.x2),
            Expanded(child: Text(text, style: MuText.bodySmall.copyWith(color: MuColors.danger))),
          ],
        ),
      ),
    );
  }
}
