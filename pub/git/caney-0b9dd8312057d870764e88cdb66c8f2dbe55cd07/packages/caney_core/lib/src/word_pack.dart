import 'dart:convert';

import 'app_words.dart';

/// How a look or an app draws one named symbol. The names are the app's; a program may add kinds of its own.
abstract class WordSymbol {
  const WordSymbol();

  /// [text] drawn where the symbol goes, such as `>` or `$`.
  const factory WordSymbol.glyph(String text) = GlyphSymbol;

  /// What the symbol [name] is drawn as, by a pack that draws it.
  const factory WordSymbol.like(String name) = LikeSymbol;

  /// A symbol from JSON: a text, `{"glyph": text}` or `{"like": name}`; null for anything else.
  static WordSymbol? parse(Object? json) {
    final Object? glyph = json is Map ? json['glyph'] : json;
    if (glyph is String && glyph.isNotEmpty) return WordSymbol.glyph(glyph);
    final like = json is Map ? json['like'] : null;
    return like is String && like.isNotEmpty ? WordSymbol.like(like) : null;
  }
}

/// A symbol that is text.
final class GlyphSymbol extends WordSymbol {
  const GlyphSymbol(this.text);

  final String text;

  @override
  bool operator ==(Object other) => other is GlyphSymbol && other.text == text;

  @override
  int get hashCode => text.hashCode;

  @override
  String toString() => 'WordSymbol.glyph($text)';
}

/// A symbol drawn as another one is.
final class LikeSymbol extends WordSymbol {
  const LikeSymbol(this.name);

  final String name;

  @override
  bool operator ==(Object other) => other is LikeSymbol && other.name == name;

  @override
  int get hashCode => name.hashCode;

  @override
  String toString() => 'WordSymbol.like($name)';
}

/// Words and symbols of an app or a look: any subset of the keys, in any languages.
final class WordPack {
  const WordPack({
    this.strings = const {},
    this.symbols = const {},
    this.defaultLanguage,
  });

  /// `language -> key -> text`, a language written as `es` or `es-PR`.
  final Map<String, Map<String, String>> strings;

  /// `name -> how it is drawn`.
  final Map<String, WordSymbol> symbols;

  /// The language tried after the person's: the one the pack's own text is written in.
  final String? defaultLanguage;

  /// The languages there is text in.
  Iterable<String> get languages => tables.keys;

  /// [strings] with each language written as [languageTag] writes it, those that are then the same one joined, and
  /// none that is empty or has no text: what is looked in.
  Map<String, Map<String, String>> get tables => _read[this] ??= _join(strings);

  static final _read = Expando<Map<String, Map<String, String>>>();

  static Map<String, Map<String, String>> _join(
    Map<String, Map<String, String>> strings,
  ) {
    final joined = <String, Map<String, String>>{};
    for (final MapEntry(key: language, value: texts) in strings.entries) {
      if (texts.isEmpty || language.split(RegExp('[-_]')).first.isEmpty) {
        continue;
      }
      (joined[languageTag(language)] ??= {}).addAll(texts);
    }
    return joined;
  }

  /// A pack from JSON, as text or decoded: `{"default_language": "en", "strings": {"en": {key: text}}, "symbols":
  /// {name: symbol}}`, a symbol as [WordSymbol.parse] reads it. What it does not know is skipped; null when nothing is left.
  static WordPack? parse(Object? json) {
    if (json is String) {
      try {
        json = jsonDecode(json);
      } on FormatException {
        return null;
      }
    }
    if (json is! Map) return null;
    final strings = <String, Map<String, String>>{};
    if (json['strings'] case final Map tables) {
      for (final MapEntry(key: language, value: table) in tables.entries) {
        if (language is! String || table is! Map) continue;
        final texts = <String, String>{
          for (final MapEntry(:key, :value) in table.entries)
            if (key is String && value is String) key: value,
        };
        strings[language] = texts;
      }
    }
    final read = _join(strings);
    final symbols = <String, WordSymbol>{};
    if (json['symbols'] case final Map named) {
      for (final MapEntry(key: name, :value) in named.entries) {
        final symbol = WordSymbol.parse(value);
        if (name is String && symbol != null) symbols[name] = symbol;
      }
    }
    if (read.isEmpty && symbols.isEmpty) return null;
    final language = json['default_language'];
    return WordPack(
      strings: read,
      symbols: symbols,
      defaultLanguage: language is String && language.isNotEmpty
          ? languageTag(language)
          : null,
    );
  }
}
