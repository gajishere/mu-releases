import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:mu_mobile/protocol/protocol.dart';
import 'package:mu_mobile/state/connection_controller.dart';
import 'package:mu_mobile/state/mu_core.dart';
import 'package:mu_mobile/state/notification_backend.dart';
import 'package:mu_mobile/state/notification_service.dart';
import 'package:mu_mobile/state/session_store.dart';
import 'package:mu_mobile/state/ticket_store.dart';
import 'package:mu_mobile/transport/fake_transport.dart';
import 'package:mu_mobile/transport/scheduler.dart';
import 'package:mu_mobile/ui/app.dart';
import 'package:mu_mobile/ui/core_scope.dart';
import 'package:mu_mobile/ui/material.dart';
import 'package:mu_mobile/ui/screens/home_screen.dart';
import 'package:mu_mobile/ui/screens/session_screen.dart';
import 'package:mu_mobile/ui/theme.dart';

Map<String, dynamic> fixture(String name) =>
    jsonDecode(File('test/fixtures/$name.json').readAsStringSync()) as Map<String, dynamic>;

/// The snapshot as a desktop from before sessions-first would send it: none of the new caps.
Map<String, dynamic> oldDesktop(Map<String, dynamic> snap) {
  const added = ['any_session', 'needs_you', 'folders', 'diffs', 'held_queue', 'run_actions', 'missed'];
  final m = cloneMap(snap);
  m['caps'] = [for (final c in m['caps'] as List) if (!added.contains(c)) c];
  m.remove('needs_you');
  m.remove('desktop_session_id');
  return m;
}

Map<String, dynamic> cloneMap(Map<String, dynamic> m) => jsonDecode(jsonEncode(m)) as Map<String, dynamic>;

class Rig {
  Rig._(this.fake, this.core, this.scheduler);
  final FakeTransport fake;
  final MuCore core;

  /// The store's clock when the rig was built with [scheduler]; advance it with [tick].
  final FakeScheduler? scheduler;

  /// Moves the store's clock and the widget tree's time forward together.
  Future<void> tick(WidgetTester t, Duration d) async {
    scheduler?.advance(d);
    await t.pump(d);
  }

  /// [backend] defaults to the no-op notification backend (unsupported platform).
  factory Rig({NotificationBackend? backend, MemoryTicketStore? tickets, FakeScheduler? scheduler}) {
    final fake = FakeTransport(host: 'Studio PC');
    tickets ??= MemoryTicketStore();
    final core = MuCore(
      transport: fake,
      connection: ConnectionController(transport: fake, tickets: tickets, keyDir: () async => '/keys'),
      store: scheduler == null ? SessionStore(transport: fake) : SessionStore(transport: fake, scheduler: scheduler),
      notifications: NotificationService(tickets: tickets, backend: backend ?? const NoopNotificationBackend()),
      tickets: tickets,
    );
    return Rig._(fake, core, scheduler);
  }

  /// Pairs and delivers welcome + [snapshot] like a real desktop handshake, then opens the snapshot's session on
  /// top of the home screen (unless [open] is false).
  Future<void> connect(WidgetTester t, Map<String, dynamic> snapshot, {bool open = true}) async {
    await t.runAsync(() async {
      await core.connection.pair('mu-pair://AAAAAAAAAAAAAAAAAAAAAAAA');
      fake.handshake(snapshot: snapshot, caps: Caps.parse(snapshot));
      await Future<void>.delayed(const Duration(milliseconds: 20));
    });
    await t.pump();
    final home = find.byType(HomeScreen);
    if (!open || core.store.activeId.value.isEmpty || home.evaluate().isEmpty) return;
    unawaited(SessionScreen.open(t.element(home), core.store.activeId.value));
    await t.pump();
    // Only the page transition: a fresh approval card stays locked for 700 ms.
    await t.pump(const Duration(milliseconds: 500));
    await t.pump();
  }

  Future<void> emit(WidgetTester t, Map<String, dynamic> snapshot) async {
    await t.runAsync(() async {
      fake.emitSnapshot(snapshot);
      await Future<void>.delayed(const Duration(milliseconds: 10));
    });
    await t.pump();
  }

  Future<void> status(WidgetTester t, String state, {String kind = '', bool retryable = true, String error = ''}) async {
    await t.runAsync(() async {
      fake.emitStatus(state, kind: kind, retryable: retryable, error: error);
      await Future<void>.delayed(const Duration(milliseconds: 10));
    });
    await t.pump();
  }

  /// Unmounts the UI first (so listeners detach), then disposes the core (cancels retry timers).
  Future<void> shutdown(WidgetTester t) async {
    await t.pumpWidget(const SizedBox());
    core.dispose();
  }
}

/// Mounts the whole app at [size] logical pixels (device pixel ratio [dpr]) and text scale [textScale].
Future<void> pumpApp(
  WidgetTester t,
  Rig rig, {
  Size size = const Size(360, 740),
  double dpr = 1,
  double textScale = 1,
}) async {
  t.view.physicalSize = size * dpr;
  t.view.devicePixelRatio = dpr;
  t.platformDispatcher.textScaleFactorTestValue = textScale;
  t.platformDispatcher.platformBrightnessTestValue = Brightness.dark; // the test default is light
  addTearDown(() {
    t.view.resetPhysicalSize();
    t.view.resetDevicePixelRatio();
    t.platformDispatcher.clearAllTestValues();
  });
  await t.pumpWidget(MuApp(core: rig.core));
  await t.pump();
}

/// Pumps any widget under the app theme + CoreScope (for focused widget tests).
Future<void> pumpWidgetUnderCore(WidgetTester t, Rig rig, Widget child, {Size size = const Size(360, 740)}) async {
  t.view.physicalSize = size;
  t.view.devicePixelRatio = 1;
  addTearDown(() {
    t.view.resetPhysicalSize();
    t.view.resetDevicePixelRatio();
  });
  await t.pumpWidget(
    CoreScope(
      core: rig.core,
      child: MaterialApp(theme: buildMuTheme(), home: Scaffold(body: child)),
    ),
  );
  await t.pump();
}

/// Fails the test if a framework exception (e.g. RenderFlex overflow) was reported.
/// pumpAndSettle never settles with repeating pulse animations; advance time in fixed steps instead.
Future<void> settle(WidgetTester t) async {
  for (var i = 0; i < 6; i++) {
    await t.pump(const Duration(milliseconds: 100));
  }
}

void expectNoException(WidgetTester t) {
  final e = t.takeException();
  expect(e, isNull, reason: 'a framework exception was reported');
}
