import 'package:flutter/services.dart';

import '../state/connection_controller.dart';
import '../state/mu_core.dart';
import 'core_scope.dart';
import 'material.dart';
import 'screens/home_screen.dart';
import 'screens/pair_screen.dart';
import 'theme.dart';

/// Root widget: wires [MuCore] into the tree, applies light or dark, and picks pairing vs. the sessions.
class MuApp extends StatefulWidget {
  const MuApp({super.key, required this.core});

  final MuCore core;

  @override
  State<MuApp> createState() => _MuAppState();
}

class _MuAppState extends State<MuApp> with WidgetsBindingObserver {
  Brightness get _brightness =>
      widget.core.appearance.value ?? WidgetsBinding.instance.platformDispatcher.platformBrightness;

  @override
  void initState() {
    super.initState();
    MuColors.use(_brightness);
    WidgetsBinding.instance.addObserver(this);
    widget.core.appearance.addListener(_apply);
  }

  @override
  void dispose() {
    widget.core.appearance.removeListener(_apply);
    WidgetsBinding.instance.removeObserver(this);
    super.dispose();
  }

  @override
  void didChangePlatformBrightness() => _apply();

  /// [MuColors] is read directly in build methods, not through an inherited widget, so everything is rebuilt when
  /// the palette changes. That happens only when the user or the system switches between light and dark.
  void _apply() {
    if (!mounted || !MuColors.use(_brightness)) return;
    void rebuild(Element e) {
      e.markNeedsBuild();
      e.visitChildren(rebuild);
    }

    setState(() {});
    context.visitChildElements(rebuild);
  }

  @override
  Widget build(BuildContext context) {
    final icons = MuColors.isLight ? Brightness.dark : Brightness.light;
    return CoreScope(
      core: widget.core,
      child: MaterialApp(
        title: 'μ',
        debugShowCheckedModeBanner: false,
        theme: buildMuTheme(),
        builder: (_, child) => AnnotatedRegion<SystemUiOverlayStyle>(
          value: SystemUiOverlayStyle(
            statusBarColor: const Color(0x00000000),
            statusBarIconBrightness: icons,
            systemNavigationBarColor: const Color(0x00000000),
            systemNavigationBarDividerColor: const Color(0x00000000),
            systemNavigationBarContrastEnforced: false,
            systemNavigationBarIconBrightness: icons,
          ),
          child: child!,
        ),
        home: const AppRoot(),
      ),
    );
  }
}

/// Shows the sessions once the phone has data (connected, or a cached snapshot while reconnecting);
/// otherwise the pairing / reconnect screen.
class AppRoot extends StatelessWidget {
  const AppRoot({super.key});

  @override
  Widget build(BuildContext context) {
    final core = CoreScope.of(context);
    final store = core.store;
    return ListenableBuilder(
      listenable: Listenable.merge([core.connection, store.activeId, store.sessions]),
      builder: (context, _) {
        final conn = core.connection;
        final hasData = store.activeId.value.isNotEmpty || store.sessions.value.isNotEmpty;
        final home = conn.state != ConnState.unpaired && (conn.isConnected || hasData);
        return AnimatedSwitcher(
          duration: MuMotion.d(context, MuMotion.base),
          child: home ? const HomeScreen(key: ValueKey('home')) : const PairScreen(key: ValueKey('pair')),
        );
      },
    );
  }
}
