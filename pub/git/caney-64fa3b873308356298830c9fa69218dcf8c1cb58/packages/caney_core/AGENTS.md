# caney_core: API header

Words, brand and link measurement in plain Dart (no Flutter, no `dart:ui`). A Flutter app gets words and brand through
`package:caney/appearance.dart` and `package:caney/language_names.dart`; a plain Dart program depends on this package
(`path: packages/caney_core` of caney's repository).

## `package:caney_core/caney_core.dart`

```dart
final class WordPack {
  const WordPack({Map<String, Map<String, String>> strings = const {},   // language -> key -> text; `es`, `es-PR`
                  Map<String, WordSymbol> symbols = const {}, String? defaultLanguage});
  static WordPack? parse(Object? json);   // JSON text or decoded; skips what it does not know; null when nothing is left
  Iterable<String> get languages;                  // of `tables`
  Map<String, Map<String, String>> get tables;     // `strings` as looked in: tags written one way, the same ones joined, empty ones left out
}

abstract class WordSymbol {               // a program may extend it with kinds of its own
  const factory WordSymbol.glyph(String text);   // GlyphSymbol(text)
  const factory WordSymbol.like(String name);    // LikeSymbol(name)
  static WordSymbol? parse(Object? json);        // "text" | {"glyph": text} | {"like": name}
}

class AppWords {
  AppWords(String language, {WordPack? look, WordPack? app, WordPack? base, AppBrand? brand});
  final String language;                                              // as languageTag writes it
  String call(String key, [Map<String, Object?> args = const {}]);     // words('a.key', {'name': x}); the key when nothing has it
  String? maybe(String key, [Map<String, Object?> args = const {}]);   // null when nothing has it
  String count(String key, num count, [Map<String, Object?> args = const {}]);
  WordSymbol? symbol(String name);                                    // null when no pack draws it
}

String languageTag(String code);                 // es_pr -> es-PR, zh_hant -> zh-Hant
List<String> languageFallbacks(String code);     // zh-TW -> [zh-TW, zh-Hant-TW, zh-Hant, zh]
```

A pack's JSON:

```json
{"default_language": "en",
 "strings": {"en": {"files.one": "{count} file", "files.other": "{count} files"}},
 "symbols": {"prompt": ">", "send": {"like": "prompt"}}}
```

### The lookup

1. `look` in the person's language, then in the look's `defaultLanguage`;
2. `app` in the person's language, then in the app's base language (`defaultLanguage`, `en` when null);
3. `base` (the words of a library under the app: caney's own in a Flutter app) in the person's language, then in `en`;
4. the key itself.

- Each step is key by key: a language with text for some keys reads the others further down, never as a whole pack.
- A region falls back to its language (`es-PR`, `es`) within each step. A Chinese region implies its script (TW, HK and MO
  `Hant`, others `Hans`), and Norwegian is read by either name: `nb` and `nn` find `no`, `no` finds `nb`.
- `{brand}` and `{short}` are the brand's, and so is each of its `names`; other `{name}`s are the call's arguments, which also
  win over the brand's. One pass: a value with braces in it is not filled again. What there is nothing for, an argument that
  is null too, stays as written.
- `count(key, n)` takes `key.zero`, `.one`, `.two`, `.few`, `.many`, `.other` by the CLDR rules (`package:intl`) of the language
  the text found is written in. `key.zero` is that language's own form of that name alone (Latvian's is also 10 and 11);
  `key.none`, where there is one, is used for exactly 0 in every language. `{count}` is `n` unless given.
- `symbol(name)` asks `look`, `app`, `base`, and follows `like` to what a pack draws for the other name; a loop is null.

## `AppBrand`

```dart
final class AppBrand {
  const AppBrand({required String name, String? shortName, Object? accent, Object? accentOnDark, Object? mark,
      Map<String, String> names = const {}});
  factory AppBrand.ofBuild({required AppBrand or});
  String get shortName;      // name when none is given
  int? get accent;           // opaque 0xFFRRGGBB
  int? get accentOnDark;     // accent when none is given
  Map<String, String> get names;   // the application's own: {'cli': 'acme'} fills {cli}
}
```

- A colour is `#RRGGBB` or an integer `0xRRGGBB`; anything else throws `ArgumentError` when read.
- `mark` is for the program's drawing: nothing here reads it.
- `names` fill the `{name}`s of texts as `{brand}` is filled, a name being letters, digits, `_` and `.`. A call's argument wins.
  One called `brand` or `short` is an `ArgumentError` when `names` is read, as `AppWords` does when it is made.
- `ofBuild` reads `BRAND_NAME`, `BRAND_SHORT_NAME`, `BRAND_ACCENT`, `BRAND_ACCENT_ON_DARK` and `BRAND_NAMES`, so a build is renamed
  with Flutter's own `--dart-define-from-file=brand.json` (or `dart --define`), no tool:
  `{"BRAND_NAME": "Acme Studio", "BRAND_SHORT_NAME": "Acme", "BRAND_ACCENT": "#9A5B1E", "BRAND_ACCENT_ON_DARK": "#D9A066",
  "BRAND_NAMES": "{\"cli\": \"acme\"}"}`. A new name without a short one is also the short one; a new accent without a dark one is
  also the dark one. `BRAND_NAMES` is a JSON object of texts, written in that file as a text (Flutter passes an object there on as
  no JSON): each replaces the one of `or` with its name, or adds one; a value that is no text is skipped, as are the names
  `brand` and `short`. A definition that is not of its kind changes nothing.

## `package:caney_core/language_names.dart`

```dart
String languageName(String code, {String? inLanguage});   // inLanguage null: the language's own name
extension LanguageNames on AppWords {
  String nameOfLanguage(String code);      // the packs' `language.<code>` first (`jpn` finds `language.ja`), then languageName
  String ownNameOfLanguage(String code);   // the `language.name` of a pack's text in that language first, then languageName
}
```

- `code`: ISO 639-1, both forms of 639-2 (`fre`, `fra`), the usual of 639-3 (`cmn`, `yue`), BCP 47 (`pt-BR`, `zh-Hant`, `zh-TW`
  as `zh-Hant`). A region with no name of its own is shown after the language: `Spanish (PR)`. An unknown code is itself.
- A pack's shorter key answers for a longer code only where the table has no name of its own for more of it, and what the key does
  not say follows: with `language.pt`, `pt-BR` is still `Brazilian Portuguese`; with `language.ja`, `ja-JP` is `japonais (JP)`.
- `inLanguage` is English or Spanish; another reads the English names, unless a pack gives `language.<code>`. A language CLDR has
  no own name for reads its English one.
- The table is Dart text, about 16 KB of minified JavaScript (7.4 KB gzipped); only a program that calls these carries it.
- `tool/language_names.mjs` writes `lib/src/language_table.dart` again from a newer Node's CLDR.

## `package:caney_core/links.dart`

```dart
final class PlayerLink {                      // value equality, public const constructor
  const PlayerLink({required Duration? lag, required double bitsPerSecond, required DateTime measured});
}

final class LinkMeasure {
  LinkMeasure({PlayerLink? begin});
  void piece({required DateTime asked, required DateTime firstByte, required DateTime lastByte,
      required int bytes, bool serverWaited = false});
  PlayerLink? get link;
}

sealed class PieceLength;                     // PieceOf(Duration length), NoLengthKeepsUp(), LagUnknown()
PieceLength pieceLength({required PlayerLink link, required double bitrate, required Duration fragment,
    required Duration least, required Duration most, double share = 0.8, Duration? inUse});
```

- **Speed:** total bytes of the newest 8 speed-eligible pieces divided by the union of their `[firstByte, lastByte]` stretches, so
  concurrent picture and sound transfers share one link. A piece whose stretch is under 20 ms (cache hits, single-packet bursts,
  event-loop jitter) counts for no speed. So a link that brings every whole piece in under 20 ms gives no speed: `link` stays
  null there, or `begin`'s. One that is here in under 20 ms from the asking counts for no lag either: it may be a cache's.
- **Lag:** median of `firstByte - asked` over the newest 8 pieces without `serverWaited`; null when there is none, and `begin`'s
  until one arrives.
- **`begin`** answers until measured and is blended geometrically with the weight of one piece against the measured speed until 8
  speed-eligible pieces arrive, after which it is dropped. `measured` is the `lastByte` of the newest piece in the speed, `begin`'s
  until there is one: a new lag alone does not make an old speed look new. No clock is read and nothing expires by age.
- **Ordering and bad inputs:** pieces may arrive late and out of order (windows keep the newest by `lastByte`). Non-positive bytes
  or backwards timestamps are ignored without throwing.
- **`pieceLength`:** shortest `L` in whole `fragment`s with `lag + L * bitrate / speed <= share * L`, not under `least` and not
  over `most`. Returns `NoLengthKeepsUp` when `bitrate / speed >= share` or no whole-fragment length up to `most` keeps up, checked
  before `LagUnknown`. Returns `LagUnknown` when `link.lag` is null and speed alone keeps up. Keeps `inUse` unless the new length
  differs by more than one `fragment`, provided `inUse` lies in `[least, most]` and still satisfies
  `lag + L * bitrate / speed <= L`. Invalid arguments throw `ArgumentError`.

## Gotchas

- `flutter analyze` at caney's root leaves this package's tests out: run `dart pub get` and `dart analyze` here.
- `test/no_flutter_test.dart` fails when the library or a dependency reaches Flutter or `dart:ui`.
