/// The names of languages, a table of its own: a program that calls nothing here does not carry it.
///
/// Names are from the Unicode CLDR, under the Unicode License v3 (https://www.unicode.org/license.txt).
library;

import 'src/app_words.dart';
import 'src/language_table.dart';

/// The name of the language of [code], in [inLanguage] (English or Spanish; another reads English) or, when that is
/// null, in its own. [code] is ISO 639-1, either form of 639-2, the usual of 639-3, or BCP 47 such as `pt-BR` and
/// `zh-Hant`. An unknown code is itself.
String languageName(String code, {String? inLanguage}) {
  final column = switch (inLanguage) {
    null => 2,
    final reader => languageFallbacks(reader).last == 'es' ? 1 : 0,
  };
  String read(String row) {
    final names = row.split('|');
    return names[column].isEmpty ? names[0] : names[column];
  }

  final (first, rest) = _parts(code);
  for (var length = rest.length; length > 0; length--) {
    final row = languageRows[[first, ...rest.take(length)].join('-')];
    if (row != null) return read(row);
  }
  final row = languageRows[first];
  if (row == null) return code;
  return rest.isEmpty ? read(row) : '${read(row)} (${rest.join('-')})';
}

/// The language of [code] by its usual name, and what follows it, with the script a Chinese region implies.
(String, List<String>) _parts(String code) {
  final parts = languageTag(code).split('-');
  var first = languageAliases[parts.first] ?? parts.first;
  // An alias may carry a script: `sh` is `sr-Latn`.
  final rest = [...first.split('-').skip(1), ...parts.skip(1)];
  first = first.split('-').first;
  if (first == 'zh' && rest.isNotEmpty && rest.first.length == 2) {
    final script = const {'TW', 'HK', 'MO'}.contains(rest.first)
        ? 'Hant'
        : 'Hans';
    rest.insert(0, script);
  }
  return (first, rest);
}

/// The names with what a program's packs add or replace.
extension LanguageNames on AppWords {
  /// The language of [code] as the person reads it: the packs' `language.<code>`, else [languageName]. A pack's key is
  /// found by the code as written, by its usual name (`jpn` is `ja`) and by that with less after it: the table's own
  /// name for a region or a script goes first, and what the key does not say follows in parentheses.
  String nameOfLanguage(String code) {
    final (first, rest) = _parts(code);
    if (maybe('language.${languageTag(code)}') case final name?) return name;
    for (var length = rest.length; length >= 0; length--) {
      final tag = [first, ...rest.take(length)].join('-');
      if (maybe('language.$tag') case final name?) {
        if (length == rest.length) return name;
        return '$name (${rest.skip(length).join('-')})';
      }
      if (length > 0 && languageRows.containsKey(tag)) break;
    }
    return languageName(code, inLanguage: language);
  }

  /// The language of [code] as it calls itself: the `language.name` of a pack's text in it, else [languageName].
  String ownNameOfLanguage(String code) {
    final (first, rest) = _parts(code);
    for (final tag in {
      languageTag(code),
      [first, ...rest].join('-'),
    }) {
      final name =
          look?.tables[tag]?['language.name'] ??
          app?.tables[tag]?['language.name'] ??
          base?.tables[tag]?['language.name'];
      if (name != null) return name;
    }
    return languageName(code);
  }
}
