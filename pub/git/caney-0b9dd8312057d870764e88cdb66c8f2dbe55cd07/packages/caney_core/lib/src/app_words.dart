import 'package:intl/intl.dart';

import 'brand.dart';
import 'word_pack.dart';

/// [code] as a language code is written: `es_pr` is `es-PR`, `ZH_hant` is `zh-Hant`.
String languageTag(String code) {
  final parts = code.split(RegExp('[-_]'));
  return [
    parts.first.toLowerCase(),
    for (final part in parts.skip(1))
      switch (part.length) {
        4 => '${part[0].toUpperCase()}${part.substring(1).toLowerCase()}',
        2 || 3 => part.toUpperCase(),
        _ => part.toLowerCase(),
      },
  ].join('-');
}

/// [code] and what it falls back to, the most exact first: `zh-TW`, `zh-Hant-TW`, `zh-Hant`, `zh`. A Chinese region
/// implies a script (TW, HK and MO the traditional one), and `nb`, `nn` and `no` are read for one another: `nb` and
/// `nn` find `no`, `no` finds `nb`.
List<String> languageFallbacks(String code) {
  final tag = languageTag(code);
  final parts = tag.split('-');
  if (parts.first == 'zh') return _chinese(tag, parts.sublist(1));
  List<String> shorter(List<String> parts) => [
    for (var length = parts.length; length > 0; length--)
      parts.take(length).join('-'),
  ];
  final other = switch (parts.first) {
    'nb' || 'nn' => 'no',
    'no' => 'nb',
    _ => null,
  };
  return [
    ...shorter(parts),
    if (other != null) ...shorter([other, ...parts.skip(1)]),
  ];
}

List<String> _chinese(String tag, List<String> rest) {
  String part(bool Function(int length) is_) =>
      rest.firstWhere((part) => is_(part.length), orElse: () => '');
  final region = part((length) => length == 2 || length == 3);
  var script = part((length) => length == 4);
  if (script.isEmpty && region.isNotEmpty) {
    script = const {'TW', 'HK', 'MO'}.contains(region) ? 'Hant' : 'Hans';
  }
  return {
    tag,
    if (script.isNotEmpty && region.isNotEmpty) 'zh-$script-$region',
    if (region.isNotEmpty) 'zh-$region',
    if (script.isNotEmpty) 'zh-$script',
    'zh',
  }.toList();
}

typedef _Table = ({Map<String, String> texts, String language});

/// Every word a program shows, in one language.
///
/// A key is looked up in [look] in that language and then in the look's default one, in [app] in that language and then
/// in the app's base one, in [base] in that language and then in English; a key none of them has reads as itself. A
/// region falls back to its language (`es-PR`, `es`), key by key. `{brand}`, `{short}`, the brand's [AppBrand.names] and
/// the arguments are filled in in one pass.
class AppWords {
  /// Throws [ArgumentError] where the brand's names are not as [AppBrand.names] takes them.
  AppWords(String language, {this.look, this.app, this.base, this.brand})
    : language = languageTag(language),
      _names = brand?.names ?? const {};

  final Map<String, String> _names;

  /// The language the person reads.
  final String language;

  /// The words of the look in force.
  final WordPack? look;

  /// The app's words; a `defaultLanguage` of null is `en`.
  final WordPack? app;

  /// The words under the app's: those of a library it draws with. A `defaultLanguage` of null is `en`.
  final WordPack? base;

  /// What `{brand}`, `{short}` and the application's own names are.
  final AppBrand? brand;

  late final List<_Table> _tables = [
    ..._tablesOf(look, null),
    ..._tablesOf(app, 'en'),
    ..._tablesOf(base, 'en'),
  ];

  Iterable<_Table> _tablesOf(WordPack? pack, String? otherwise) sync* {
    if (pack == null) return;
    final fallback = pack.defaultLanguage ?? otherwise;
    final codes = {
      ...languageFallbacks(language),
      if (fallback != null) ...languageFallbacks(fallback),
    };
    for (final code in codes) {
      final texts = pack.tables[code];
      if (texts != null) yield (texts: texts, language: code);
    }
  }

  /// The text [key] names, with `{name}` in it replaced by `args[name]`; [key] itself when nothing has it.
  String call(String key, [Map<String, Object?> args = const {}]) =>
      _fill(_find(key) ?? key, args);

  /// The same, or null when nothing has [key].
  String? maybe(String key, [Map<String, Object?> args = const {}]) {
    final text = _find(key);
    return text == null ? null : _fill(text, args);
  }

  /// The form of [key] for [count] things: `key.one`, `key.other` and the rest, by the plural rules of the language the
  /// text found is written in; `key.none`, where there is one, for none. `{count}` is [count] unless [args] says.
  String count(String key, num count, [Map<String, Object?> args = const {}]) {
    final filled = {'count': count, ...args};
    for (final (:texts, :language) in _tables) {
      final form = Intl.pluralLogic(
        count,
        zero: 'zero',
        one: 'one',
        two: 'two',
        few: 'few',
        many: 'many',
        other: 'other',
        locale: language,
        useExplicitNumberCases: false,
      );
      final text =
          (count == 0 ? texts['$key.none'] : null) ??
          texts['$key.$form'] ??
          texts['$key.other'];
      if (text != null) return _fill(text, filled);
    }
    return _fill(key, filled);
  }

  /// How the symbol [name] is drawn: by [look], else [app], else [base], with a [LikeSymbol] followed to the one it
  /// names. Null when nothing draws it.
  WordSymbol? symbol(String name) {
    final seen = <String>{};
    var wanted = name;
    while (seen.add(wanted)) {
      final symbol =
          look?.symbols[wanted] ??
          app?.symbols[wanted] ??
          base?.symbols[wanted];
      if (symbol is! LikeSymbol) return symbol;
      wanted = symbol.name;
    }
    return null;
  }

  String? _find(String key) {
    for (final table in _tables) {
      final text = table.texts[key];
      if (text != null) return text;
    }
    return null;
  }

  static final _slot = RegExp(r'\{([A-Za-z0-9_.]+)\}');

  String _fill(String text, Map<String, Object?> args) =>
      text.replaceAllMapped(_slot, (match) {
        final name = match[1]!;
        if (args[name] case final value?) return '$value';
        final named = switch (name) {
          'brand' => brand?.name,
          'short' => brand?.shortName,
          _ => _names[name],
        };
        return named ?? match[0]!;
      });
}
