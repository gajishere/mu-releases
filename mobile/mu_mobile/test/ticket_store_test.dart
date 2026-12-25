import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:mu_mobile/state/ticket_store.dart';
import 'package:shared_preferences/shared_preferences.dart';

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  late Directory dir;
  late PrefsTicketStore s;

  setUp(() async {
    SharedPreferences.setMockInitialValues(<String, Object>{});
    dir = await Directory.systemTemp.createTemp('mu_ticket_test');
    s = PrefsTicketStore(docsDir: () async => dir);
  });

  tearDown(() async {
    if (await dir.exists()) await dir.delete(recursive: true);
  });

  test('empty store', () async {
    expect(await s.loadTicket(), isNull);
    expect(await s.loadHost(), isNull);
    expect(await s.loadStayConnected(), isFalse);
  });

  test('save / load / clear (ticket, host, fallback file)', () async {
    await s.save('  TICKET ', host: ' Desk ');
    expect(await s.loadTicket(), 'TICKET');
    expect(await s.loadHost(), 'Desk');
    final file = File('${dir.path}${Platform.pathSeparator}${PrefsTicketStore.fallbackFileName}');
    expect(await file.exists(), isTrue);

    await s.save('T2'); // no host: keeps the stored one
    expect(await s.loadTicket(), 'T2');
    expect(await s.loadHost(), 'Desk');

    await s.clear();
    expect(await s.loadTicket(), isNull);
    expect(await s.loadHost(), isNull);
    expect(await file.exists(), isFalse);
  });

  test('falls back to the file when preferences are empty (old installs)', () async {
    await File('${dir.path}${Platform.pathSeparator}${PrefsTicketStore.fallbackFileName}')
        .writeAsString('FILE_TICKET\n');
    expect(await s.loadTicket(), 'FILE_TICKET');
  });

  test('blank values are treated as missing; keys match the pre-release app', () async {
    SharedPreferences.setMockInitialValues(<String, Object>{
      'mu_remote_saved_ticket': '   ',
      'mu_remote_saved_host': '  ',
    });
    expect(await s.loadTicket(), isNull);
    expect(await s.loadHost(), isNull);
    SharedPreferences.setMockInitialValues(<String, Object>{'mu_remote_saved_ticket': 'OLD', 'mu_remote_saved_host': 'H'});
    expect(await s.loadTicket(), 'OLD');
    expect(await s.loadHost(), 'H');
  });

  test('stay-connected flag and boolean flags with fallbacks', () async {
    await s.saveStayConnected(true);
    expect(await s.loadStayConnected(), isTrue);
    await s.saveStayConnected(false);
    expect(await s.loadStayConnected(), isFalse);

    expect(await s.loadFlag('k'), isTrue); // default fallback
    expect(await s.loadFlag('k', fallback: false), isFalse);
    await s.saveFlag('k', false);
    expect(await s.loadFlag('k'), isFalse);
    await s.saveFlag('k', true);
    expect(await s.loadFlag('k', fallback: false), isTrue);
  });

  test('clear keeps the settings flags', () async {
    await s.saveStayConnected(true);
    await s.saveFlag('mu_notify_approvals', false);
    await s.save('T');
    await s.clear();
    expect(await s.loadStayConnected(), isTrue);
    expect(await s.loadFlag('mu_notify_approvals'), isFalse);
  });

  test('MemoryTicketStore mirrors the same contract', () async {
    final m = MemoryTicketStore();
    await m.save(' T ', host: ' H ');
    expect(await m.loadHost(), 'H');
    await m.clear();
    expect(await m.loadTicket(), isNull);
  });
}
