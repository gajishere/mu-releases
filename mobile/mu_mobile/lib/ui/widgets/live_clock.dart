import 'dart:async';

import '../material.dart';
import '../theme.dart';

/// Rebuilds [builder] once a second (only this subtree). Stops while the tab is hidden.
class LiveClock extends StatefulWidget {
  const LiveClock({super.key, required this.builder, this.active = true, this.interval = const Duration(seconds: 1)});

  final WidgetBuilder builder;
  final bool active;
  final Duration interval;

  @override
  State<LiveClock> createState() => _LiveClockState();
}

class _LiveClockState extends State<LiveClock> {
  Timer? _t;

  @override
  void initState() {
    super.initState();
    _sync();
  }

  @override
  void didUpdateWidget(LiveClock old) {
    super.didUpdateWidget(old);
    _sync();
  }

  void _sync() {
    if (widget.active && _t == null) {
      _t = Timer.periodic(widget.interval, (_) {
        if (mounted && TickerMode.valuesOf(context).enabled) setState(() {});
      });
    } else if (!widget.active) {
      _t?.cancel();
      _t = null;
    }
  }

  @override
  void dispose() {
    _t?.cancel();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => widget.builder(context);
}

/// The beat every pulsing mark shares: ten steps a second. An animation controller would make the phone draw 60 to 120
/// frames a second for as long as an agent works. It only runs while something listens.
class _Beat extends ChangeNotifier {
  static final _Beat instance = _Beat();
  static const _step = Duration(milliseconds: 100);
  Timer? _t;
  int _n = 0;

  @override
  void addListener(VoidCallback listener) {
    super.addListener(listener);
    _t ??= Timer.periodic(_step, (_) {
      _n++;
      notifyListeners();
    });
  }

  @override
  void removeListener(VoidCallback listener) {
    super.removeListener(listener);
    if (hasListeners) return;
    _t?.cancel();
    _t = null;
    _n = 0;
  }

  /// Up from [low] to 1 and back, [half] each way.
  double opacity(double low, Duration half) {
    final t = (_n * _step.inMilliseconds / half.inMilliseconds) % 2;
    return low + (1 - low) * (t < 1 ? t : 2 - t);
  }
}

/// Fades [child] on the shared beat; static in a hidden tab and when the system asks to reduce motion.
class _Pulse extends StatelessWidget {
  const _Pulse({required this.low, required this.half, required this.child});
  final double low;
  final Duration half;
  final Widget child;

  @override
  Widget build(BuildContext context) {
    if (MediaQuery.maybeDisableAnimationsOf(context) == true || !TickerMode.valuesOf(context).enabled) return child;
    return ListenableBuilder(
      listenable: _Beat.instance,
      builder: (_, child) => Opacity(opacity: _Beat.instance.opacity(low, half), child: child),
      child: child,
    );
  }
}

/// A dot that gently pulses (opacity only).
class PulseDot extends StatelessWidget {
  const PulseDot({super.key, required this.color, this.size = 8});
  final Color color;
  final double size;

  @override
  Widget build(BuildContext context) => _Pulse(
        low: 0.35,
        half: const Duration(milliseconds: 1100),
        child: Container(width: size, height: size, decoration: BoxDecoration(color: color, shape: BoxShape.circle)),
      );
}

/// Blinking block caret shown at the end of a streaming reply.
class StreamCaret extends StatelessWidget {
  const StreamCaret({super.key});

  @override
  Widget build(BuildContext context) => Padding(
        padding: const EdgeInsets.only(top: 2),
        child: Align(
          alignment: Alignment.centerLeft,
          widthFactor: 1,
          child: Semantics(
            label: 'Reply is streaming',
            child: _Pulse(
              low: 0.15,
              half: const Duration(milliseconds: 700),
              child: Container(
                width: 8,
                height: 16,
                decoration: BoxDecoration(color: MuColors.signal, borderRadius: BorderRadius.circular(2)),
              ),
            ),
          ),
        ),
      );
}
