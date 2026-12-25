/// A refusal of the library, worded for a person: from the keyword that refused and its limit,
/// not from the library's English sentence.
library;

import 'package:guatiao_flutter/guatiao_flutter.dart';

/// The unit the schema's `format` names, spelled for a number ("seconds", "bytes"), or `null`.
String? unitOfFormat(String? format) => switch (format) {
  'seconds' => 'seconds',
  'bytes' => 'bytes',
  _ => null,
};

/// What a person reads when the library refused what `field` holds, or an entry or member of it,
/// as `refusal` says: the keyword's own words ("At most 64 characters", "Between 1 and 100
/// seconds"), with the unit the field's format names. A keyword not known here, or a refusal no
/// keyword stands behind, keeps the library's sentence.
///
/// The refusal's `expected` is `null` when it is of an entry or a member: its keyword and limit
/// are then that one's, and the field's own other limits do not belong to it.
String refusalWords(FieldSchema field, FormRefusal refusal) {
  final keyword = refusal.keyword;
  final limit = refusal.limit;
  // A refusal with no `expected` is of an entry or a member, or of a number typed into a field that
  // has neither: that one is the field's own, and its other bound belongs to it.
  final own =
      refusal.expected != null || (field.items == null && field.values == null);
  final inner = own ? field : (field.items ?? field.values ?? field);
  final unit = unitOfFormat(inner.format);
  final spaced = unit == null ? '' : ' $unit';
  String number(Object? value) => _number(value);

  String? words;
  switch (keyword) {
    case 'minimum' || 'maximum':
      words = _bounded(keyword!, limit, inner, own, spaced);
    case 'exclusiveMinimum' when limit is num:
      words = 'More than ${number(limit)}$spaced';
    case 'exclusiveMaximum' when limit is num:
      words = 'Less than ${number(limit)}$spaced';
    case 'multipleOf' when limit is num:
      words = 'A multiple of ${number(limit)}$spaced';
    case 'minLength' || 'maxLength':
      words = _bounded(keyword!, limit, inner, own, ' characters');
    case 'minItems' || 'maxItems':
      words = _bounded(keyword!, limit, inner, own, ' entries');
    case 'uniqueItems':
      words = 'Each entry once only';
    case 'type':
      words = _typeWords(limit, unit);
    case 'enum' when limit is List && limit.isNotEmpty:
      words =
          'One of: ${[for (final one in limit) inner.labelOf(one)].join(', ')}';
    case 'const' when limit != null:
      words = 'Only ${inner.labelOf(limit)}';
    case 'x-variant-tag' when limit is List && limit.isNotEmpty:
      words = 'One of: ${limit.join(', ')}';
    case 'required' when limit is String:
      final member = field.member(limit)?.title ?? '';
      words = '${member.isEmpty ? limit : member} is needed';
    case 'additionalProperties' when limit == false:
      words = 'Not a setting this takes';
    case 'anyOf' || 'oneOf':
      words = 'None of the forms this takes';
    case 'not':
      words = 'Not a value this takes';
    case 'items':
      words = 'More entries than this takes';
    case 'propertyNames':
      words = 'Not a name this takes';
    case 'pattern' when limit is String:
      // A pattern is for a program: where the field's help describes what it takes, the help is
      // what a person is pointed to.
      words = field.description.isNotEmpty || inner.description.isNotEmpty
          ? 'Not in the form described above'
          : 'Must match $limit';
  }
  if (words == null || words.isEmpty) return _library(refusal);
  return '$words.';
}

String _library(FormRefusal refusal) {
  final expected = refusal.expected;
  return expected != null && expected.isNotEmpty
      ? 'Expects $expected.'
      : refusal.message;
}

/// "At least 2", "At most 64", or "Between 1 and 100" where the refusal is of the field itself
/// and the schema holds both bounds. `tail` is the unit after the number; one is a singular.
String? _bounded(
  String keyword,
  Object? limit,
  FieldSchema at,
  bool own,
  String tail,
) {
  if (limit is! num) return null;
  final isLow = keyword.startsWith('min');
  final other = own
      ? _bound(
          at,
          isLow
              ? keyword.replaceFirst('min', 'max')
              : keyword.replaceFirst('max', 'min'),
        )
      : null;
  final low = isLow ? limit : other;
  final high = isLow ? other : limit;
  final shown = limit == 1 ? _singular(tail) : tail;
  if (low != null && high != null) {
    return 'Between ${_number(low)} and ${_number(high)}${high == 1 ? _singular(tail) : tail}';
  }
  return isLow
      ? 'At least ${_number(limit)}$shown'
      : 'At most ${_number(limit)}$shown';
}

String _singular(String tail) => switch (tail) {
  ' characters' => ' character',
  ' entries' => ' entry',
  ' seconds' => ' second',
  ' bytes' => ' byte',
  _ => tail,
};

num? _bound(FieldSchema field, String keyword) {
  final value = field.node[keyword];
  return value is num ? value : null;
}

String _number(Object? value) {
  if (value is double &&
      value == value.truncateToDouble() &&
      value.abs() < 1e15) {
    return value.toInt().toString();
  }
  return '$value';
}

String _typeWords(Object? limit, String? unit) {
  final names = switch (limit) {
    final String one => [one],
    final List<Object?> many => many.whereType<String>().toList(),
    _ => const <String>[],
  };
  if (names.isEmpty) return '';
  final words = <String>[
    for (final name in names)
      switch (name) {
        'integer' =>
          unit == null ? 'A whole number' : 'A whole number of $unit',
        'number' => unit == null ? 'A number' : 'A number of $unit',
        'boolean' => 'On or off',
        'string' => 'Text',
        'bytes' => 'Bytes, written in base64',
        'array' => 'A list',
        'object' => 'A group of settings',
        'null' => 'nothing',
        final other => other,
      },
  ];
  return words.length == 1
      ? words.single
      : '${words.take(words.length - 1).join(', ')} or ${words.last[0].toLowerCase()}${words.last.substring(1)}';
}
