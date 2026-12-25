/// Small pure formatting helpers (no widgets).
library;

/// Wall clock used by countdown / "ago" texts. Tests (goldens) replace it with a fixed one.
DateTime Function() muNow = DateTime.now;

/// `m:ss` (or `h:mm:ss`) from milliseconds.
String fmtClock(int ms) {
  final s = (ms < 0 ? 0 : ms) ~/ 1000;
  final h = s ~/ 3600, m = (s % 3600) ~/ 60, sec = s % 60;
  final ss = sec.toString().padLeft(2, '0');
  if (h > 0) return '$h:${m.toString().padLeft(2, '0')}:$ss';
  return '$m:$ss';
}

/// `just now`, `40s ago`, `2m ago`, `3h ago`, `5d ago` for an age.
String fmtAgo(Duration d) {
  final s = d.inSeconds;
  if (s < 10) return 'just now';
  if (s < 60) return '${s}s ago';
  if (s < 3600) return '${s ~/ 60}m ago';
  if (s < 48 * 3600) return '${s ~/ 3600}h ago';
  return '${s ~/ 86400}d ago';
}

/// Compact duration for time splits: `3.2s`, `1m 05s`.
String fmtSplit(int ms) {
  if (ms < 0) ms = 0;
  if (ms < 10000) return '${(ms / 1000).toStringAsFixed(1)}s';
  final s = ms ~/ 1000;
  if (s < 60) return '${s}s';
  return '${s ~/ 60}m ${(s % 60).toString().padLeft(2, '0')}s';
}

String fmtBytes(int bytes) {
  if (bytes >= 1024 * 1024) return '${(bytes / (1024 * 1024)).toStringAsFixed(1)} MB';
  if (bytes >= 1024) return '${(bytes / 1024).round()} KB';
  return '$bytes B';
}

String fmtTokens(int n) {
  if (n >= 1000000) return '${(n / 1000000).toStringAsFixed(1)}M';
  if (n >= 1000) return '${(n / 1000).toStringAsFixed(n >= 100000 ? 0 : 1)}k';
  return '$n';
}

String guessMimeType(String name) {
  final dot = name.lastIndexOf('.');
  final ext = dot >= 0 ? name.substring(dot + 1).toLowerCase() : '';
  return switch (ext) {
    'png' => 'image/png',
    'jpg' || 'jpeg' => 'image/jpeg',
    'webp' => 'image/webp',
    'gif' => 'image/gif',
    'heic' || 'heif' => 'image/heic',
    'pdf' => 'application/pdf',
    'txt' || 'log' => 'text/plain',
    'md' => 'text/markdown',
    'json' => 'application/json',
    'csv' => 'text/csv',
    'zip' => 'application/zip',
    _ => 'application/octet-stream',
  };
}

/// Last non-empty line of [s], trimmed to [max] characters.
String lastLine(String s, {int max = 140}) {
  final lines = s.split('\n');
  for (var i = lines.length - 1; i >= 0; i--) {
    final t = lines[i].trim();
    if (t.isNotEmpty) return t.length > max ? '${t.substring(0, max)}…' : t;
  }
  return '';
}

/// Which provider a model belongs to: `claude|openai|gemini|grok|''`.
String providerOf(String provider, [String model = '']) {
  final p = provider.toLowerCase();
  if (p.contains('claude') || p.contains('anthropic')) return 'claude';
  if (p.contains('openai') || p.contains('codex') || p.contains('gpt')) return 'openai';
  if (p.contains('gemini') || p.contains('google')) return 'gemini';
  if (p.contains('grok') || p.contains('xai')) return 'grok';
  final m = model.toLowerCase();
  if (m.contains('claude') || m.contains('opus') || m.contains('sonnet') || m.contains('haiku')) return 'claude';
  if (m.contains('gpt') || m.contains('codex') || m.startsWith('o1') || m.startsWith('o3') || m.startsWith('o4')) {
    return 'openai';
  }
  if (m.contains('gemini')) return 'gemini';
  if (m.contains('grok')) return 'grok';
  return '';
}
