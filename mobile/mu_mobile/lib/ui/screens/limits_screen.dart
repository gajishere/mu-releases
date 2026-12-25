import '../../protocol/protocol.dart';
import '../core_scope.dart';
import '../material.dart';
import '../squad_logic.dart';
import '../theme.dart';
import '../widgets/chat_extras.dart';
import '../widgets/common.dart';
import '../widgets/connection_banner.dart';
import '../widgets/provider_mark.dart';
import '../widgets/top_bar.dart';

/// How much of each provider's allowance is used. It covers the whole desktop, not one session.
class LimitsScreen extends StatelessWidget {
  const LimitsScreen({super.key});

  static Future<void> open(BuildContext context) =>
      Navigator.of(context).push(MaterialPageRoute<void>(builder: (_) => const LimitsScreen()));

  @override
  Widget build(BuildContext context) {
    final store = CoreScope.of(context).store;
    return Scaffold(
      backgroundColor: MuColors.bg0,
      body: SafeArea(
        bottom: false,
        child: Column(
          children: [
            const MuTopBar(title: 'Usage', back: true),
            const ConnectionBanner(compact: true),
            Expanded(
              child: ListenableBuilder(
                listenable: store.quotas,
                builder: (context, _) {
                  final q = store.quotas.value;
                  return ListView(
                    padding: EdgeInsets.fromLTRB(MuSpace.x3, MuSpace.x2, MuSpace.x3, MuSpace.x6 + MediaQuery.viewPaddingOf(context).bottom),
                    children: [
                      if (q.pace.isNotEmpty) const PaceStrip(),
                      _ProviderCard(name: 'Claude', provider: 'claude', quota: q.claude),
                      const SizedBox(height: MuSpace.x3),
                      _ProviderCard(name: 'Codex', provider: 'openai', quota: q.codex),
                      const SizedBox(height: MuSpace.x3),
                      _ProviderCard(name: 'Gemini', provider: 'gemini', quota: q.gemini, noMeterNote: true),
                      if (q.grok != null) ...[
                        const SizedBox(height: MuSpace.x3),
                        _ProviderCard(name: 'Grok', provider: 'grok', quota: q.grok),
                      ],
                    ],
                  );
                },
              ),
            ),
          ],
        ),
      ),
    );
  }
}

// ---------------------------------------------------------------------------
// shared bits
// ---------------------------------------------------------------------------

/// Horizontal usage bar (static fill): neutral, amber from 65 %, red-orange with a warning icon from 85 %
/// (the same thresholds as the chat context chip, see [usageLevel]). Pink is not used: it means "live".
class UsageBar extends StatelessWidget {
  const UsageBar({super.key, required this.pct, this.height = 5, this.label});
  final double pct;
  final double height;
  final String? label;

  static Color colorFor(double pct) => usageColor(pct);

  @override
  Widget build(BuildContext context) {
    final p = pct.isNaN ? 0.0 : pct.clamp(0, 100).toDouble();
    final hot = usageLevel(p) == UsageLevel.hot;
    final bar = ClipRRect(
      borderRadius: BorderRadius.circular(height / 2),
      child: Container(
        height: height,
        color: MuColors.bg3,
        alignment: Alignment.centerLeft,
        child: FractionallySizedBox(
          widthFactor: p <= 0 ? 0 : (p / 100).clamp(0.02, 1.0),
          child: Container(color: colorFor(p)),
        ),
      ),
    );
    return Semantics(
      label: label,
      value: '${p.toStringAsFixed(0)} percent${hot ? ', close to the limit' : ''}',
      child: ExcludeSemantics(
        child: hot
            ? Row(
                children: [
                  Expanded(child: bar),
                  const SizedBox(width: MuSpace.x2),
                  Icon(Icons.warning_amber_rounded, size: 16, color: MuColors.danger),
                ],
              )
            : bar,
      ),
    );
  }
}

// ---------------------------------------------------------------------------
// providers
// ---------------------------------------------------------------------------

class _ProviderCard extends StatelessWidget {
  const _ProviderCard({required this.name, required this.provider, required this.quota, this.noMeterNote = false});
  final String name, provider;
  final ProviderQuota? quota;

  /// Gemini: a null quota means "no meter", not "no data yet".
  final bool noMeterNote;

  @override
  Widget build(BuildContext context) {
    final q = quota;
    return MuCard(
      header: Row(
        children: [
          ProviderMark(provider: provider, size: 16),
          const SizedBox(width: MuSpace.x2),
          Expanded(child: Text(name, style: MuText.headline)),
          if (q != null && q.plan.isNotEmpty) MuChip(label: q.plan),
        ],
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          if (q == null)
            Text(
              noMeterNote
                  ? 'No usage meter for this plan. Google reports limits only for some plans.'
                  : 'No usage data yet. Sign in to $name on the desktop to see your limits.',
              style: MuText.bodySmall,
            )
          else if (q.fiveHour == null && q.weekly == null && q.monthly == null)
            Text('The desktop reported no usage windows.', style: MuText.bodySmall)
          else ...[
            if (q.fiveHour != null) _Window(label: '5-hour', who: name, w: q.fiveHour!),
            if (q.fiveHour != null && q.weekly != null) const SizedBox(height: MuSpace.x3),
            if (q.weekly != null) _Window(label: 'Weekly', who: name, w: q.weekly!),
            if (q.monthly != null && (q.weekly != null || q.fiveHour != null)) const SizedBox(height: MuSpace.x3),
            if (q.monthly != null) _Window(label: 'Monthly', who: name, w: q.monthly!),
          ],
        ],
      ),
    );
  }
}

class _Window extends StatelessWidget {
  const _Window({required this.label, required this.who, required this.w});
  final String label, who;
  final QuotaWindow w;

  @override
  Widget build(BuildContext context) {
    final pct = w.usedPct.isNaN ? 0.0 : w.usedPct.clamp(0, 100).toDouble();
    final reset = w.reset.trim();
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Wrap(
          alignment: WrapAlignment.spaceBetween,
          spacing: MuSpace.x2,
          children: [
            Text(label, style: MuText.label),
            Text('${pct.toStringAsFixed(0)}% used', style: MuText.tabular.copyWith(color: MuColors.ink1, fontSize: 13)),
          ],
        ),
        const SizedBox(height: 6),
        UsageBar(pct: pct, label: '$who $label window'),
        if (reset.isNotEmpty)
          Padding(
            padding: const EdgeInsets.only(top: 4),
            // "1h 2m" reads as a countdown; anything else ("tomorrow 09:00", "in 3d") is shown as given.
            child: Text(RegExp(r'^\d').hasMatch(reset) ? 'Resets in $reset' : 'Resets $reset', style: MuText.caption),
          ),
      ],
    );
  }
}
