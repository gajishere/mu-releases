import '../state/mu_core.dart';
import 'material.dart';
import 'ui_clock.dart';

/// Hands the (never changing) [MuCore] to the widget tree without any rebuild dependency.
class CoreScope extends InheritedWidget {
  const CoreScope({super.key, required this.core, required super.child});

  final MuCore core;

  static MuCore of(BuildContext context) {
    final w = context.getInheritedWidgetOfExactType<CoreScope>();
    assert(w != null, 'CoreScope missing above ${context.widget}');
    return w!.core;
  }

  @override
  bool updateShouldNotify(CoreScope old) => old.core != core;
}

/// Lets deep widgets switch the bottom-navigation tab (e.g. the workers strip opens Squad).
class ShellScope extends InheritedWidget {
  const ShellScope({super.key, required this.tab, this.clock, required super.child});

  final ValueNotifier<int> tab;

  /// The live-timer clock (freezes while offline).
  final UiClock? clock;

  /// Tab indexes.
  static const int chat = 0, squad = 1, activity = 2, limits = 3;

  static ShellScope? maybeOf(BuildContext context) => context.getInheritedWidgetOfExactType<ShellScope>();

  @override
  bool updateShouldNotify(ShellScope old) => false;
}
