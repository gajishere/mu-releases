import 'package:flutter/services.dart';
import 'package:flutter/widgets.dart';

import 'state/mu_core.dart';
import 'ui/app.dart';

Future<void> main() async {
  WidgetsFlutterBinding.ensureInitialized();
  // Draw behind the status and navigation bars; every screen pads for the insets (SafeArea / viewPadding).
  await SystemChrome.setEnabledSystemUIMode(SystemUiMode.edgeToEdge);
  final core = await MuCore.create(); // never throws; core.initError is set if the native lib is missing
  // Restores the saved ticket and starts connecting (returns as soon as the attempt is started), so the
  // first frame already shows "connecting" instead of flashing the pairing screen.
  await core.start();
  runApp(MuApp(core: core));
}
