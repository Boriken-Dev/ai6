import 'package:guatiao_serde/guatiao_serde.dart' as serde;
import 'package:flutter/foundation.dart' show listEquals;

import 'oo_settings.g.dart';

class OoPreferencesChanged implements Exception {
  const OoPreferencesChanged();

  @override
  String toString() =>
      'Your settings changed elsewhere. Reload the settings and try again.';
}

/// `[oo]` as its declaration states it ([ooSettingsJson]): which tables and keys there are, what
/// each holds, and its default. The Guatiao binding reads the same declaration for the
/// configuration reader and the settings form.
abstract final class OoSchema {
  static final Map<String, Object?> _declared =
      (serde.parse(ooSettingsJson) as Map).cast<String, Object?>();

  /// The JSON Schema of `[oo]`.
  static Map<String, Object?> get schema =>
      (_declared['schema'] as Map).cast<String, Object?>();

  /// The form over [schema].
  static Map<String, Object?> get form =>
      (_declared['form'] as Map).cast<String, Object?>();

  static Map<String, Object?> _properties(Map<String, Object?> node) =>
      (node['properties'] as Map).cast<String, Object?>();

  /// The tables of `[oo]`.
  static Set<String> get tables => _properties(schema).keys.toSet();

  static Map<String, Object?> _table(String table) =>
      (_properties(schema)[table] as Map).cast<String, Object?>();

  /// The keys of `[oo.table]`.
  static Set<String> keysOf(String table) =>
      _properties(_table(table)).keys.toSet();

  /// The schema of `[oo.table] key`, an optional value's arm with the words kept.
  static Map<String, Object?> field(String table, String key) {
    final node = (_properties(_table(table))[key] as Map)
        .cast<String, Object?>();
    final arms = node['anyOf'];
    if (arms is! List) return node;
    final held = arms.whereType<Map>().firstWhere(
      (arm) => arm['type'] != 'null',
    );
    return {...held.cast<String, Object?>(), ...node}..remove('anyOf');
  }

  /// The default of `[oo.table] key`, `null` for one that has none.
  static Object? defaultOf(String table, String key) =>
      field(table, key)['default'];

  /// What is wrong with [value] at `[oo.table] key`, worded to follow its name; `null` when it
  /// fits. It never quotes the value.
  static String? refusal(String table, String key, Object? value) {
    final node = field(table, key);
    if (node['enum'] case final List<Object?> choices
        when !choices.contains(value)) {
      return 'is not a declared choice';
    }
    final minimum = node['minimum'] as num?;
    final maximum = node['maximum'];
    final type = node['type'];
    switch (type is List ? type.firstWhere((one) => one != 'null') : type) {
      case 'integer':
        final least = minimum ?? 0;
        return value is int &&
                value >= least &&
                (maximum is! num || value <= maximum) &&
                (maximum is! BigInt || BigInt.from(value) <= maximum)
            ? null
            : 'is not a whole number of $least or more';
      case 'number':
        final seconds = node['format'] == 'seconds';
        final positive = minimum != null && minimum > 0;
        if (value is num && value.isFinite && value >= (minimum ?? 0)) {
          return null;
        }
        if (!seconds) return 'is not a positive number';
        return 'is not a number of seconds, ${positive ? 'more than 0' : '0 or more'}';
      case 'string':
        return value is String ? null : 'is not text';
      case 'boolean':
        return value is bool ? null : 'is not true or false';
      case 'array':
        if (value is! List) return 'is not a list';
        if (node['items'] case {'type': 'string'}) {
          return value.every((item) => item is String)
              ? null
              : 'must list text';
        }
        return null;
      default:
        return null;
    }
  }

  /// Checks the sparse settings against the declaration before decoding the typed value.
  static void validate(Map<String, Object?> settings) {
    for (final MapEntry(key: table, value: held) in settings.entries) {
      if (!tables.contains(table)) {
        throw FormatException('ai6.cfg: unknown table [oo.$table]');
      }
      if (held == null) continue;
      if (held is! Map) {
        throw FormatException('ai6.cfg: [oo.$table] is not a table');
      }
      final keys = keysOf(table);
      for (final key in held.keys) {
        if (!keys.contains(key)) {
          throw FormatException('ai6.cfg: unknown key oo.$table.$key');
        }
      }
      for (final MapEntry(:key, :value) in held.entries) {
        if (value == null) continue;
        if (refusal(table, key as String, value) case final why?) {
          throw FormatException('ai6.cfg: oo.$table.$key $why');
        }
      }
    }
  }

  /// The deployment's settings with the person's explicit fields applied over them.
  static Map<String, Object?> overlay(
    Map<String, Object?> base,
    Map<String, Object?> overrides,
  ) => {
    ...base,
    for (final MapEntry(key: table, value: held) in overrides.entries)
      table: held is Map
          ? {
              ...?(base[table] as Map?)?.cast<String, Object?>(),
              ...held.cast<String, Object?>(),
            }
          : held,
  };

  /// The settings that differ from the deployment's defaults, or the schema's defaults.
  static Map<String, Object?> withoutDefaults(
    Map<String, Object?> oo, {
    Map<String, Object?> baseline = const {},
  }) => {
    for (final MapEntry(key: table, value: keys) in oo.entries)
      if (keys is Map && tables.contains(table))
        if (_changed(
              table,
              keys.cast<String, Object?>(),
              baseline[table] as Map?,
            )
            case final kept when kept.isNotEmpty)
          table: kept,
  };

  static Map<String, Object?> _changed(
    String table,
    Map<String, Object?> keys,
    Map? baseline,
  ) => {
    for (final MapEntry(:key, :value) in keys.entries)
      if (value != null &&
          !_same(value, baseline?[key] ?? defaultOf(table, key)))
        key: value,
  };

  static bool _same(Object? left, Object? right) =>
      left is List && right is List ? listEquals(left, right) : left == right;
}
