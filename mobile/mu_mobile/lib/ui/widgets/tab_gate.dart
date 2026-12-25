import '../material.dart';

/// Tells a tab's subtree whether it is the visible tab. Hidden tabs stay mounted (scroll position, expanded
/// cards, selected lane survive) but must not rebuild on store changes: see [GatedBuilder].
class TabActive extends InheritedWidget {
  const TabActive({super.key, required this.active, required super.child});

  final bool active;

  /// True outside a tab host (tests, routes).
  static bool of(BuildContext context) => context.dependOnInheritedWidgetOfExactType<TabActive>()?.active ?? true;

  @override
  bool updateShouldNotify(TabActive old) => old.active != active;
}

/// A [ListenableBuilder] that skips rebuilds while its tab is hidden and catches up when it is shown again.
class GatedBuilder extends StatefulWidget {
  const GatedBuilder({super.key, required this.listenable, required this.builder});

  final Listenable listenable;
  final WidgetBuilder builder;

  @override
  State<GatedBuilder> createState() => _GatedBuilderState();
}

class _GatedBuilderState extends State<GatedBuilder> {
  @override
  void initState() {
    super.initState();
    widget.listenable.addListener(_changed);
  }

  @override
  void didUpdateWidget(GatedBuilder old) {
    super.didUpdateWidget(old);
    if (old.listenable != widget.listenable) {
      old.listenable.removeListener(_changed);
      widget.listenable.addListener(_changed);
    }
  }

  @override
  void dispose() {
    widget.listenable.removeListener(_changed);
    super.dispose();
  }

  void _changed() {
    // Hidden: skip. Showing the tab again flips TabActive, which rebuilds this with the latest values.
    if (mounted && (context.getInheritedWidgetOfExactType<TabActive>()?.active ?? true)) setState(() {});
  }

  @override
  Widget build(BuildContext context) {
    TabActive.of(context); // dependency: rebuild when the tab is shown / hidden
    return widget.builder(context);
  }
}
