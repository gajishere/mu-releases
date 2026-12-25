import 'dart:io';

import 'package:path_provider/path_provider.dart';
import 'package:shared_preferences/shared_preferences.dart';

/// Persistence of the pairing ticket (+ last host name) and small app settings.
abstract class TicketStore {
  Future<String?> loadTicket();
  Future<String?> loadHost();
  Future<void> save(String ticket, {String? host});
  Future<void> clear();

  Future<bool> loadStayConnected();
  Future<void> saveStayConnected(bool on);

  /// Small boolean app settings (notification types). Defaults keep older implementers working.
  Future<bool> loadFlag(String key, {bool fallback = true}) async => fallback;
  Future<void> saveFlag(String key, bool value) async {}

  /// Small text settings (appearance, the last alert handled).
  Future<String> loadText(String key) async => '';
  Future<void> saveText(String key, String value) async {}
}

class MemoryTicketStore implements TicketStore {
  MemoryTicketStore({this.ticket, this.host, this.stayConnected = false});
  String? ticket;
  String? host;
  bool stayConnected;
  final Map<String, bool> flags = {};

  @override
  Future<bool> loadFlag(String key, {bool fallback = true}) async => flags[key] ?? fallback;
  @override
  Future<void> saveFlag(String key, bool value) async => flags[key] = value;

  final Map<String, String> texts = {};
  @override
  Future<String> loadText(String key) async => texts[key] ?? '';
  @override
  Future<void> saveText(String key, String value) async => texts[key] = value;

  @override
  Future<String?> loadTicket() async => ticket;
  @override
  Future<String?> loadHost() async => host;
  @override
  Future<void> save(String t, {String? host}) async {
    ticket = t;
    if (host != null && host.trim().isNotEmpty) this.host = host.trim();
  }

  @override
  Future<void> clear() async {
    ticket = null;
    host = null;
  }

  @override
  Future<bool> loadStayConnected() async => stayConnected;
  @override
  Future<void> saveStayConnected(bool on) async => stayConnected = on;
}

/// SharedPreferences with a file fallback. Keys/file match the pre-release app so existing
/// installs stay paired.
class PrefsTicketStore implements TicketStore {
  @override
  Future<String> loadText(String key) async {
    try {
      return (await SharedPreferences.getInstance()).getString(key) ?? '';
    } catch (_) {
      return '';
    }
  }

  @override
  Future<void> saveText(String key, String value) async {
    try {
      await (await SharedPreferences.getInstance()).setString(key, value);
    } catch (_) {}
  }

  static const prefTicketKey = 'mu_remote_saved_ticket';
  static const prefHostKey = 'mu_remote_saved_host';
  static const prefStayKey = 'mu_stay_connected';
  static const fallbackFileName = 'mu_saved_ticket.txt';

  /// [docsDir] overrides where the fallback file lives (tests).
  PrefsTicketStore({Future<Directory> Function()? docsDir}) : _docsDir = docsDir;
  final Future<Directory> Function()? _docsDir;

  Future<File> _file() async {
    final dd = _docsDir;
    final dir = dd != null ? await dd() : await getApplicationDocumentsDirectory();
    return File('${dir.path}${Platform.pathSeparator}$fallbackFileName');
  }

  @override
  Future<String?> loadTicket() async {
    try {
      final prefs = await SharedPreferences.getInstance();
      final saved = prefs.getString(prefTicketKey);
      if (saved != null && saved.trim().isNotEmpty) return saved.trim();
    } catch (_) {}
    try {
      final f = await _file();
      if (await f.exists()) {
        final raw = (await f.readAsString()).trim();
        if (raw.isNotEmpty) return raw;
      }
    } catch (_) {}
    return null;
  }

  @override
  Future<String?> loadHost() async {
    try {
      final prefs = await SharedPreferences.getInstance();
      final h = prefs.getString(prefHostKey);
      if (h != null && h.trim().isNotEmpty) return h.trim();
    } catch (_) {}
    return null;
  }

  @override
  Future<void> save(String ticket, {String? host}) async {
    try {
      final prefs = await SharedPreferences.getInstance();
      await prefs.setString(prefTicketKey, ticket);
      if (host != null && host.trim().isNotEmpty) {
        await prefs.setString(prefHostKey, host.trim());
      }
    } catch (_) {}
    try {
      await (await _file()).writeAsString(ticket, flush: true);
    } catch (_) {}
  }

  @override
  Future<void> clear() async {
    try {
      final prefs = await SharedPreferences.getInstance();
      await prefs.remove(prefTicketKey);
      await prefs.remove(prefHostKey);
    } catch (_) {}
    try {
      final f = await _file();
      if (await f.exists()) await f.delete();
    } catch (_) {}
  }

  @override
  Future<bool> loadStayConnected() async {
    try {
      return (await SharedPreferences.getInstance()).getBool(prefStayKey) ?? false;
    } catch (_) {
      return false;
    }
  }

  @override
  Future<void> saveStayConnected(bool on) async {
    try {
      await (await SharedPreferences.getInstance()).setBool(prefStayKey, on);
    } catch (_) {}
  }

  @override
  Future<bool> loadFlag(String key, {bool fallback = true}) async {
    try {
      return (await SharedPreferences.getInstance()).getBool(key) ?? fallback;
    } catch (_) {
      return fallback;
    }
  }

  @override
  Future<void> saveFlag(String key, bool value) async {
    try {
      await (await SharedPreferences.getInstance()).setBool(key, value);
    } catch (_) {}
  }
}
