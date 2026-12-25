import '../../protocol/protocol.dart';
import '../core_scope.dart';
import '../errors.dart';
import '../format.dart' show providerOf;
import '../material.dart';
import '../theme.dart';
import 'common.dart';
import 'pressable.dart';
import 'provider_mark.dart';

/// How long both decision buttons stay inert after a NEW approval card appears, so a tap that was meant for
/// something else cannot approve a command (the desktop also rejects too-fresh answers).
const Duration kApprovalArmDelay = Duration(milliseconds: 700);

/// Collapsed command height in lines; longer commands get a "Show all N lines" expander.
const int kCommandCollapsedLines = 5;

/// Sticky card above the composer while the desktop waits for an approval.
class ApprovalCard extends StatelessWidget {
  const ApprovalCard({super.key});

  @override
  Widget build(BuildContext context) {
    final store = CoreScope.of(context).store;
    return ValueListenableBuilder<Approval?>(
      valueListenable: store.approval,
      builder: (context, a, _) {
        if (a == null) return const SizedBox.shrink();
        return ApprovalBody(key: ValueKey(a.id), approval: a, sessionId: store.sessionId);
      },
    );
  }
}

/// One approval with its Deny / Approve buttons. In a session it sits above the composer; on the home screen it also
/// names its session ([sessionTitle]) and can open it ([onOpen]).
class ApprovalBody extends StatefulWidget {
  const ApprovalBody({
    super.key,
    required this.approval,
    required this.sessionId,
    this.sessionTitle,
    this.onOpen,
    this.armKey = '',
  });
  final Approval approval;
  final String sessionId;
  final String? sessionTitle;
  final VoidCallback? onOpen;

  /// The buttons go inert again for [kApprovalArmDelay] when this changes: in a list, a card can slide under the
  /// thumb when another one above it goes away.
  final String armKey;

  @override
  State<ApprovalBody> createState() => _ApprovalBodyState();
}

class _ApprovalBodyState extends State<ApprovalBody> with SingleTickerProviderStateMixin {
  late final AnimationController _arm = AnimationController(vsync: this, duration: kApprovalArmDelay)..forward();
  bool _busy = false;

  /// The desktop accepted an answer: the buttons stay off until the card goes away with the next snapshot.
  bool _done = false;
  String? _pending; // 'approve' | 'deny'
  String? _error;
  bool _expanded = false;

  /// The session this card was built for: sent as the guard id, so a tap after the desktop switched
  /// sessions is refused (`session_mismatch`) instead of approving in another session.
  late final String _sid = widget.sessionId;

  @override
  void didUpdateWidget(ApprovalBody old) {
    super.didUpdateWidget(old);
    if (old.armKey != widget.armKey) _arm.forward(from: 0);
  }

  @override
  void dispose() {
    _arm.dispose();
    super.dispose();
  }

  Future<void> _answer(bool approve) async {
    if (_busy || _done || !_arm.isCompleted) return;
    final store = CoreScope.of(context).store;
    setState(() {
      _busy = true;
      _pending = approve ? 'approve' : 'deny';
      _error = null;
    });
    var r =
        await store.approve(approve, requestId: widget.approval.id, sessionId: _sid, command: widget.approval.command);
    if (!mounted) return;
    if (r.needsBypassConfirm) {
      // Should not happen without asking for bypass, but handle it: ask, then re-send confirmed.
      final ok = await _confirmBypass();
      if (!mounted) return;
      if (!ok) {
        setState(() => _busy = false);
        return;
      }
      r = await store.approve(approve,
          bypass: true,
          bypassConfirmed: true,
          requestId: widget.approval.id,
          sessionId: _sid,
          command: widget.approval.command);
      if (!mounted) return;
    }
    _finish(r);
  }

  Future<void> _approveWithBypass() async {
    if (_busy || _done || !_arm.isCompleted || !mounted) return;
    final store = CoreScope.of(context).store;
    // The card may have been replaced or answered on the desktop while the "More" sheet was open.
    bool sameRequest() {
      final id = widget.approval.id;
      return mounted && (store.approval.value?.id == id || store.needsYou.value.any((n) => n.approval?.id == id));
    }

    if (!sameRequest()) return;
    final ok = await _confirmBypass();
    if (!ok || !sameRequest()) return;
    setState(() {
      _busy = true;
      _pending = 'approve';
      _error = null;
    });
    final r = await store.approve(true,
        bypass: true,
        bypassConfirmed: true,
        requestId: widget.approval.id,
        sessionId: _sid,
        command: widget.approval.command);
    if (!mounted) return;
    if (r.ok && r.data['bypass_ignored'] == true) {
      showMuSnack(context, 'Approved, but the desktop did not turn approvals off.');
    }
    _finish(r);
  }

  /// Errors stay inline on the card (no snackbar on top of the same message).
  void _finish(Reply r) {
    if (r.ok) {
      setState(() {
        _busy = false;
        _done = true;
      });
      return;
    }
    setState(() {
      _busy = false;
      _error = humanError(r);
    });
    // The card is out of date: pull a fresh snapshot so it disappears or updates.
    refreshIfStale(CoreScope.of(context).store, r);
  }

  Future<bool> _confirmBypass() => confirmDialog(
        context,
        title: 'Approve and stop asking?',
        message: '${widget.approval.dangerous ? 'The desktop flagged this command as dangerous. ' : ''}'
            'This turns approvals off on the desktop for ALL sessions, until you switch them on again (from the '
            'strip at the top, in Settings, or on the desktop). Only do this if you trust what the agent is '
            'doing.\n\nOnly this request is approved now. Requests already waiting still need your decision. '
            'New requests will run without asking.',
        confirmLabel: 'Approve and stop asking',
        destructive: true,
      );

  void _more() {
    showModalBottomSheet<void>(
      context: context,
      builder: (ctx) => SafeArea(
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            const SheetHandle(),
            Pressable(
              radius: 0,
              minSize: const Size(48, 64),
              semanticLabel: 'Approve and stop asking. Turns approvals off on the desktop.',
              onTap: () {
                Navigator.pop(ctx);
                _approveWithBypass();
              },
              child: Padding(
                padding: const EdgeInsets.symmetric(horizontal: MuSpace.x5, vertical: MuSpace.x2),
                child: Row(
                  children: [
                    Icon(Icons.shield_outlined, size: 22, color: MuColors.danger),
                    const SizedBox(width: MuSpace.x4),
                    Expanded(
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: [
                          Text('Approve and stop asking…', style: MuText.body),
                          Text('Turns approvals off on the desktop. You confirm first.', style: MuText.caption),
                        ],
                      ),
                    ),
                  ],
                ),
              ),
            ),
            const SizedBox(height: MuSpace.x2),
          ],
        ),
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final core = CoreScope.of(context);
    final a = widget.approval;
    final danger = a.dangerous;
    final cmd = a.command;
    final semCmd = cmd.length > 200 ? '${cmd.substring(0, 200)}…' : cmd;
    return ListenableBuilder(
      listenable: Listenable.merge([core.connection, _arm]),
      builder: (context, _) {
        final connected = core.connection.isConnected;
        final armed = _arm.isCompleted;
        final canAnswer = connected && armed && !_busy && !_done;
        // Only part of a long command is on this screen: it can be denied here, but approved only where it is whole.
        final partial = a.commandTruncated;
        final progress = armed ? null : _arm.value;
        final deny = MuButton(
          label: 'Deny',
          icon: Icons.close_rounded,
          kind: danger ? MuButtonKind.primary : MuButtonKind.secondary,
          expand: true,
          loading: _busy && _pending == 'deny',
          armProgress: progress,
          onPressed: canAnswer ? () => _answer(false) : null,
        );
        final approve = partial
            ? MuButton(
                label: widget.onOpen == null ? 'Approve on desktop' : 'Open to approve',
                kind: MuButtonKind.secondary,
                expand: true,
                onPressed: widget.onOpen,
              )
            : MuButton(
                label: danger ? 'Approve anyway' : 'Approve',
                icon: danger ? null : Icons.check_rounded,
                kind: danger ? MuButtonKind.dangerSoft : MuButtonKind.primary,
                expand: true,
                loading: _busy && _pending == 'approve',
                armProgress: progress,
                onPressed: canAnswer ? () => _answer(true) : null,
              );
        return Semantics(
          container: true,
          liveRegion: true,
          label: '${danger ? 'Dangerous. ' : ''}Approval needed: ${a.title}.'
              '${semCmd.isEmpty ? '' : ' Command: $semCmd.'}'
              '${a.origin.isEmpty ? '' : ' Requested by ${a.origin}.'}',
          child: Container(
            margin: const EdgeInsets.fromLTRB(MuSpace.x3, MuSpace.x2, MuSpace.x3, MuSpace.x2),
            decoration: muSurface(
              MuLevel.floating,
              radius: MuRadius.lg,
              fill: MuColors.bg0,
              border: danger ? MuColors.dangerLine : MuColors.lineStrong,
            ),
            foregroundDecoration: muEdge(radius: MuRadius.lg, border: danger ? MuColors.dangerLine : null),
            clipBehavior: Clip.antiAlias,
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              mainAxisSize: MainAxisSize.min,
              children: [
                if (widget.sessionTitle != null)
                  Container(
                    padding: const EdgeInsets.symmetric(horizontal: MuSpace.x3),
                    decoration: BoxDecoration(color: MuColors.bg1, border: Border(bottom: BorderSide(color: MuColors.line))),
                    child: SessionLink(title: widget.sessionTitle!, onOpen: widget.onOpen),
                  ),
                if (danger)
                  Container(
                    padding: const EdgeInsets.symmetric(horizontal: MuSpace.x3, vertical: MuSpace.x2),
                    decoration: BoxDecoration(
                      color: MuColors.dangerSoft,
                      border: Border(bottom: BorderSide(color: MuColors.dangerLine)),
                    ),
                    child: Row(
                      children: [
                        Icon(Icons.warning_amber_rounded, size: 20, color: MuColors.danger),
                        const SizedBox(width: MuSpace.x2),
                        Expanded(
                          child: Text('Dangerous command', style: MuText.label.copyWith(color: MuColors.danger)),
                        ),
                      ],
                    ),
                  ),
                Padding(
                  padding: const EdgeInsets.all(MuSpace.x3),
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.stretch,
                    mainAxisSize: MainAxisSize.min,
                    children: [
                      Row(
                        crossAxisAlignment: CrossAxisAlignment.center,
                        children: [
                          Expanded(
                            child: Text(a.title.isEmpty ? 'Approval needed' : a.title, style: MuText.headline),
                          ),
                          if (!partial)
                            MuIconButton(
                              icon: Icons.more_horiz_rounded,
                              label: 'More options',
                              color: MuColors.ink2,
                              onPressed: canAnswer ? _more : null,
                            ),
                        ],
                      ),
                      _Meta(approval: a),
                      if (cmd.isNotEmpty) ...[
                        const SizedBox(height: MuSpace.x2),
                        _Command(
                          command: cmd,
                          danger: danger,
                          expanded: _expanded,
                          onToggle: () => setState(() => _expanded = !_expanded),
                        ),
                        if (partial)
                          Padding(
                            padding: const EdgeInsets.only(top: MuSpace.x2),
                            child: Text(
                              widget.onOpen == null
                                  ? 'The command is too long to show here, so it can only be approved on the desktop.'
                                  : 'The command is longer than this. Open the session to read more of it.',
                              style: MuText.caption,
                            ),
                          ),
                      ],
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
                      // The safe answer sits under the thumb (right, wider) for a dangerous command.
                      if (MediaQuery.textScalerOf(context).scale(14) > 14 * 1.35) ...[
                        danger ? approve : deny,
                        const SizedBox(height: MuSpace.x2),
                        danger ? deny : approve,
                      ] else
                        Row(
                          children: [
                            if (danger) ...[
                              // "Approve anyway" needs ~180 dp on one line, so it gets the wider part; Deny stays the only
                              // filled button.
                              Expanded(flex: 4, child: approve),
                              const SizedBox(width: MuSpace.x2),
                              Expanded(flex: 3, child: deny),
                            ] else ...[
                              // Less than two fifths breaks "Deny" in two on a narrow phone with slightly larger text.
                              Expanded(flex: 2, child: deny),
                              const SizedBox(width: MuSpace.x2),
                              Expanded(flex: 3, child: approve),
                            ],
                          ],
                        ),
                    ],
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

/// The session a home-screen card belongs to; tapping it opens the session.
class SessionLink extends StatelessWidget {
  const SessionLink({super.key, required this.title, required this.onOpen});
  final String title;
  final VoidCallback? onOpen;

  @override
  Widget build(BuildContext context) => Pressable(
        radius: MuRadius.sm,
        dimDisabled: false,
        semanticLabel: 'Open session $title',
        onTap: onOpen,
        child: Row(
          children: [
            Expanded(
              child: Text(title,
                  style: MuText.label.copyWith(color: MuColors.ink2), maxLines: 1, overflow: TextOverflow.ellipsis),
            ),
            Icon(Icons.chevron_right_rounded, size: 20, color: MuColors.ink3),
          ],
        ),
      );
}

/// "Requested by [mark] origin" and how many more are waiting.
class _Meta extends StatelessWidget {
  const _Meta({required this.approval});
  final Approval approval;

  @override
  Widget build(BuildContext context) {
    final origin = approval.origin;
    final provider = providerOf('', origin);
    Widget row(String k, Widget v) => Padding(
          padding: const EdgeInsets.only(top: 2),
          child: Row(
            children: [
              SizedBox(
                  width: MediaQuery.textScalerOf(context).scale(12) / 12 * 92, child: Text(k, style: MuText.caption)),
              Expanded(child: v),
            ],
          ),
        );
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        row(
          'Requested by',
          Row(
            children: [
              if (provider.isNotEmpty) ...[ProviderMark(provider: provider, size: 14), const SizedBox(width: 6)],
              Flexible(
                child: Text(
                  origin.isEmpty ? 'Lead agent' : origin,
                  style: MuText.label,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                ),
              ),
            ],
          ),
        ),
        if (approval.queued > 0)
          row(
            'Queue',
            Text('+${approval.queued} waiting', style: MuText.label.copyWith(color: MuColors.warn), maxLines: 1),
          ),
      ],
    );
  }
}

/// The full command, wrapped, in monospace. Collapsed it shows a few lines; every line stays reachable by
/// scrolling, and the expander grows the viewport up to 35% of the screen height.
class _Command extends StatelessWidget {
  const _Command({required this.command, required this.danger, required this.expanded, required this.onToggle});
  final String command;
  final bool danger, expanded;
  final VoidCallback onToggle;

  @override
  Widget build(BuildContext context) {
    final lines = '\n'.allMatches(command).length + 1;
    final long = lines > kCommandCollapsedLines || command.length > 220;
    final cap = MediaQuery.sizeOf(context).height * 0.35;
    final lineH = MediaQuery.textScalerOf(context).scale(13) * 1.45;
    final collapsedH = (lineH * kCommandCollapsedLines + 2 * MuSpace.x3).clamp(0.0, cap);
    final outer = Scrollable.maybeOf(context)?.position;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Container(
          decoration: BoxDecoration(
            color: MuColors.bg1,
            borderRadius: MuRadius.rSm,
            border: Border.all(color: danger ? MuColors.dangerLine : MuColors.line),
          ),
          child: ConstrainedBox(
            constraints: BoxConstraints(maxHeight: long && !expanded ? collapsedH : cap),
            // At its end the command hands the drag to the card. On a short screen it can fill all of the visible
            // card, and the answers below would be out of reach.
            child: NotificationListener<OverscrollNotification>(
              onNotification: (n) {
                outer?.jumpTo((outer.pixels + n.overscroll).clamp(outer.minScrollExtent, outer.maxScrollExtent));
                return outer != null;
              },
              child: Scrollbar(
                child: SingleChildScrollView(
                  padding: const EdgeInsets.all(MuSpace.x3),
                  child: Text(command, softWrap: true, style: MuText.mono),
                ),
              ),
            ),
          ),
        ),
        if (long)
          Align(
            alignment: Alignment.centerLeft,
            child: Pressable(
              radius: MuRadius.sm,
              onTap: onToggle,
              semanticLabel: expanded ? 'Show less of the command' : 'Show the whole command, $lines lines',
              child: Padding(
                padding: const EdgeInsets.symmetric(horizontal: MuSpace.x2),
                child: Row(
                  mainAxisSize: MainAxisSize.min,
                  children: [
                    Flexible(
                      child: Text(
                        expanded ? 'Show less' : (lines > 1 ? 'Show all $lines lines' : 'Show full command'),
                        style: MuText.label,
                      ),
                    ),
                    Icon(expanded ? Icons.expand_less_rounded : Icons.expand_more_rounded,
                        size: 20, color: MuColors.ink2),
                  ],
                ),
              ),
            ),
          ),
      ],
    );
  }
}
