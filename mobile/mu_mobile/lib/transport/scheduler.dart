import 'dart:async';

/// Time seam so timeouts/backoff can be tested with fake time.
abstract class MuScheduler {
  DateTime now();
  Timer timer(Duration d, void Function() cb);
  Timer periodic(Duration d, void Function() cb);
}

class SystemScheduler implements MuScheduler {
  const SystemScheduler();
  @override
  DateTime now() => DateTime.now();
  @override
  Timer timer(Duration d, void Function() cb) => Timer(d, cb);
  @override
  Timer periodic(Duration d, void Function() cb) => Timer.periodic(d, (_) => cb());
}

/// Manual-time scheduler for tests and previews: nothing fires until [advance] is called.
class FakeScheduler implements MuScheduler {
  FakeScheduler([DateTime? start]) : _now = start ?? DateTime.utc(2026, 1, 1);

  DateTime _now;
  final List<_FakeTimer> _timers = [];

  @override
  DateTime now() => _now;

  /// Pending (not cancelled, not yet fired) timers.
  int get pending => _timers.where((t) => t.isActive).length;

  /// Delays of the pending one-shot timers, soonest first.
  List<Duration> get pendingDelays {
    final active = _timers.where((t) => t.isActive && t.period == null).toList()
      ..sort((a, b) => a.due.compareTo(b.due));
    return [for (final t in active) t.due.difference(_now)];
  }

  @override
  Timer timer(Duration d, void Function() cb) {
    final t = _FakeTimer(_now.add(d), cb, null);
    _timers.add(t);
    return t;
  }

  @override
  Timer periodic(Duration d, void Function() cb) {
    final t = _FakeTimer(_now.add(d), cb, d);
    _timers.add(t);
    return t;
  }

  /// Moves time forward, firing due timers in order (timers created by callbacks included).
  void advance(Duration by) {
    final target = _now.add(by);
    while (true) {
      _FakeTimer? next;
      for (final t in _timers) {
        if (!t.isActive || t.due.isAfter(target)) continue;
        if (next == null || t.due.isBefore(next.due)) next = t;
      }
      if (next == null) break;
      _now = next.due.isAfter(_now) ? next.due : _now;
      next.fire();
    }
    _now = target;
    _timers.removeWhere((t) => !t.isActive);
  }
}

class _FakeTimer implements Timer {
  _FakeTimer(this.due, this._cb, this.period);
  DateTime due;
  final void Function() _cb;
  final Duration? period;
  bool _cancelled = false;
  bool _fired = false;

  void fire() {
    if (period != null) {
      due = due.add(period!);
    } else {
      _fired = true;
    }
    _cb();
  }

  @override
  bool get isActive => !_cancelled && !_fired;

  @override
  int get tick => 0;

  @override
  void cancel() {
    _cancelled = true;
  }
}
