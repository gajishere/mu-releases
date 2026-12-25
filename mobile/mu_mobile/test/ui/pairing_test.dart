import 'package:flutter_test/flutter_test.dart';
import 'package:mu_mobile/state/connection_controller.dart';
import 'package:mu_mobile/ui/material.dart';
import 'package:mu_mobile/ui/screens/pair_screen.dart';

import 'support/harness.dart';

void main() {
  testWidgets('unpaired: scan + paste actions, no static "connected" text', (t) async {
    final rig = Rig();
    await pumpApp(t, rig);
    expect(find.text('Pair with Mu Desktop'), findsOneWidget);
    expect(find.text('Scan QR code'), findsOneWidget);
    expect(find.text('Paste a ticket instead'), findsOneWidget);
    expect(find.text('Forget this desktop'), findsNothing); // nothing paired yet
    expectNoException(t);
    await rig.shutdown(t);
  });

  testWidgets('pasting garbage shows a clear message and does not connect', (t) async {
    final rig = Rig();
    await pumpApp(t, rig);
    await t.tap(find.text('Paste a ticket instead'));
    await t.pump();
    await t.enterText(find.byType(TextField), 'nope nope');
    await t.tap(find.text('Connect with ticket'));
    await t.pump();
    expect(find.textContaining('does not look like a pairing ticket'), findsOneWidget);
    expect(rig.fake.connectCalls, isEmpty);
    await rig.shutdown(t);
  });

  testWidgets('pasting a valid ticket connects with it', (t) async {
    final rig = Rig();
    await pumpApp(t, rig);
    await t.tap(find.text('Paste a ticket instead'));
    await t.pump();
    await t.enterText(find.byType(TextField), '  mu-pair://AAAAAAAAAAAAAAAAAAAAAAAAAA  ');
    await t.runAsync(() async {
      await t.tap(find.text('Connect with ticket'));
      await Future<void>.delayed(const Duration(milliseconds: 20));
    });
    await t.pump();
    expect(rig.fake.connectCalls.single.ticket, 'mu-pair://AAAAAAAAAAAAAAAAAAAAAAAAAA');
    expect(rig.core.connection.state, ConnState.connecting);
    expect(find.textContaining('Connecting to'), findsWidgets);
    await rig.shutdown(t);
  });

  testWidgets('auth failure: needs re-pair screen with action and forget confirmation', (t) async {
    final rig = Rig();
    await pumpApp(t, rig);
    await t.runAsync(() async {
      await rig.core.connection.pair('mu-pair://AAAAAAAAAAAAAAAAAAAAAAAA');
    });
    await rig.status(t, 'error', kind: 'auth', retryable: false, error: 'rejected');
    expect(rig.core.connection.state, ConnState.needsRepair);
    await t.pump();
    expect(find.text('This code does not work'), findsOneWidget);
    expect(find.text('Scan a new QR code'), findsOneWidget);

    // Forget: confirmation first, nothing happens on cancel.
    await t.tap(find.text('Forget this desktop'));
    await settle(t);
    expect(find.textContaining('deletes its pairing'), findsOneWidget);
    await t.tap(find.text('Cancel'));
    await settle(t);
    expect(rig.core.connection.state, ConnState.needsRepair);

    await t.tap(find.text('Forget this desktop'));
    await settle(t);
    await t.runAsync(() async {
      await t.tap(find.text('Forget'));
      await Future<void>.delayed(const Duration(milliseconds: 20));
    });
    await settle(t);
    expect(rig.core.connection.state, ConnState.unpaired);
    expect(find.text('Pair with Mu Desktop'), findsOneWidget);
    await rig.shutdown(t);
  });

  testWidgets('network failure on first connect: reconnecting with reason and retry', (t) async {
    final rig = Rig();
    await pumpApp(t, rig);
    await t.runAsync(() async {
      await rig.core.connection.pair('mu-pair://AAAAAAAAAAAAAAAAAAAAAAAA');
    });
    await rig.status(t, 'error', kind: 'network', error: 'unreachable');
    expect(rig.core.connection.state, ConnState.reconnecting);
    expect(find.text('Retry now'), findsOneWidget);
    expect(find.textContaining('Could not reach'), findsOneWidget);
    expect(find.textContaining('Trying again'), findsOneWidget);
    expectNoException(t);
    await rig.shutdown(t);
  });

  test('ticket validation', () {
    expect(validatePairingTicket(''), isNotNull);
    expect(validatePairingTicket('short'), isNotNull);
    expect(validatePairingTicket('mu-pair://abc def ghi jkl mno'), isNotNull);
    expect(validatePairingTicket('mu-pair://AAAAAAAAAAAAAAAAAAAAAAAA'), isNull);
    expect(validatePairingTicket('AAAAAAAAAAAAAAAAAAAAAAAA'), isNull); // bare tickets are accepted too
  });
}
