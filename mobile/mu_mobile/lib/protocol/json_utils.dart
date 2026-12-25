/// Tolerant JSON accessors: every helper defaults on a wrong shape and never throws.
library;

String asStr(Object? v, [String d = '']) {
  if (v is String) return v;
  if (v is num || v is bool) return v.toString();
  return d;
}

int asInt(Object? v, [int d = 0]) {
  if (v is int) return v;
  if (v is double) return (v.isNaN || v.isInfinite) ? d : v.toInt();
  if (v is String) return int.tryParse(v.trim()) ?? double.tryParse(v.trim())?.toInt() ?? d;
  return d;
}

double asDouble(Object? v, [double d = 0]) {
  if (v is num) {
    final x = v.toDouble();
    return (x.isNaN || x.isInfinite) ? d : x;
  }
  if (v is String) return double.tryParse(v.trim()) ?? d;
  return d;
}

bool asBool(Object? v, [bool d = false]) {
  if (v is bool) return v;
  return d;
}

List<dynamic> asList(Object? v) => v is List ? v : const <dynamic>[];

Map<String, dynamic> asMap(Object? v) {
  if (v is Map<String, dynamic>) return v;
  if (v is Map) {
    final out = <String, dynamic>{};
    v.forEach((k, val) => out[k.toString()] = val);
    return out;
  }
  return const <String, dynamic>{};
}

/// Null when [v] is not a map (so optional objects stay absent).
Map<String, dynamic>? asMapOrNull(Object? v) => v is Map ? asMap(v) : null;

/// The map elements of a list, skipping anything else.
Iterable<Map<String, dynamic>> mapsOf(Object? v) sync* {
  for (final e in asList(v)) {
    if (e is Map) yield asMap(e);
  }
}

List<String> strList(Object? v) => [for (final e in asList(v)) if (e is String) e];

/// Deep equality for the value shapes used by the models (lists nest, everything else uses ==).
bool deepEq(Object? a, Object? b) {
  if (identical(a, b)) return true;
  if (a is List && b is List) {
    if (a.length != b.length) return false;
    for (var i = 0; i < a.length; i++) {
      if (!deepEq(a[i], b[i])) return false;
    }
    return true;
  }
  return a == b;
}

int deepHash(Object? v) {
  if (v is List) return Object.hashAll(v.map(deepHash));
  return v.hashCode;
}

/// Returns [prev] when it equals [next] (keeps instance identity stable across snapshots).
T keep<T>(T? prev, T next) => (prev != null && deepEq(prev, next)) ? prev : next;
