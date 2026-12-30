# caney_core: API header

Words, brand, text that cannot hide and link measurement in plain Dart (no Flutter, no `dart:ui`). A Flutter app gets words and
brand through `package:caney/appearance.dart` and `package:caney/language_names.dart`, and the text functions through
`package:caney/text.dart`; a plain Dart program depends on this package (`path: packages/caney_core` of caney's repository).

## `package:caney_core/text.dart`

```dart
String showHidden(String text, {int marks = 5, bool spellTags = false});
String oneLine(String text, {int most = 160, bool keepEnd = false, int marks = 5});
```

- `showHidden` writes each character that draws nothing, turns the order of a text or acts on a screen as `<U+XXXX>`, and leaves
  tabs and line ends. `spellTags`: a run of tag characters is the ASCII it spells, `<tags: obey>`.
- `oneLine` is for a name, a title or a notice from somebody else: what would be shown is left out (a control or a line separator
  is a space), runs of spaces and line ends are one space, the ends are trimmed, and a text over `most` code points is cut with
  `…`. What is left is judged again until `showHidden` would change nothing in it. `keepEnd` cuts the start, for an address or a
  path, and leaves no combining mark on the `…`. Only the first (or last) `4 * most` code points are looked at. Text that is all
  hidden is empty. `most < 1` or `marks < 0` throws.
- **One list**, of Unicode 17.0: `Default_Ignorable_Code_Point`, `Bidi_Control`, `Cc` but tab and line feed, `Zl`, `Zp`, the
  format controls of the Egyptian hieroglyphs, U+2800 (the Braille blank), U+FFF9 to U+FFFB and U+1D159. Left where they
  belong: U+FE0E or U+FE0F after an emoji; a selector of an ideograph's or a Mongolian letter's form; the joiner between
  emoji; a joiner after a virama; the joiners between letters of a script that joins (Arabic, Syriac, the Indic scripts and
  the others named); U+200C before such a letter after a digit, a closing quote or bracket or a Latin letter; the tags of a
  well formed flag; the joiner after U+0647, which writes the Hijri year; a carriage return before a line feed. Any other joiner at the end of a word is shown. Right-to-left
  letters and points are ordinary text.
- A character with more than `marks` combining marks (Mn, Me) has the rest shown. Five is what real text was found to need.
- Half of a surrogate pair is shown, and left out of a line.
- **Every range, rule and sample** is in `test/hidden_text.json`, readable by a program in another language: `dangerous` is the
  list (what a program that refuses such text takes), `exceptions` what a reader leaves alone, `stacked_marks`, `one_line`,
  `samples`, `line_samples` (with `most` and `keep_end`) and `utf16_only`. The tests hold the code to it.
  `node tool/hidden_text.mjs` writes it and `lib/src/hidden_ranges.dart` from the Unicode properties of that Node: the rules
  and samples are changed in the tool, never in the file.

## `package:caney_core/measures.dart`

```dart
String clockText(Duration time);                       // 1:02:03, 2:05
extension Measures on AppWords {
  String ago(DateTime then, {required DateTime now, Duration justNow = const Duration(minutes: 1)});   // 3 min ago, in 5 min
  String span(Duration time, {int units = 2});         // 1 h 20 min, 3 days 4 h, 45 s
  String dayTime(DateTime at, {required DateTime now,
      String Function(DateTime at)? writeDate, String Function(DateTime at)? writeTime}); // today at 12:02, 2026-03-01 at 12:02
  String byteSize(int bytes, {bool thousands = false}); // 512 bytes, 4.2 MiB; thousands: 4.4 MB
  String compactCount(num count);                      // 950, 1.5k, 120k, 2.4M; no number: ArgumentError
}
```

- **No clock is read**: `now` is given.
- **Words** are `measure.` keys, key by key from the look, the app, a library's base, then caney's English and Spanish, so any
  `AppWords` says them, one with no packs too: `justNow`, `soon`, `ago` and `ahead` (`{time}`), `seconds`, `minutes`, `hours`,
  `days` and `bytes` (with `.one` or `.other`), `pair` (`{first}`, `{second}`), `today`, `tomorrow`, `yesterday` (`{time}`), `date`
  (`{date}`, `{time}`), `KiB` to `PiB` and `kB` to `PB`, `thousand`, `million`, `billion`, `trillion` (`{n}`).
- `ago` and `span` floor: 119 s is `1 min`. `byteSize` and `compactCount` round, one decimal under 100 of a unit, and go to the
  next unit where that rounds to a whole one. The decimal mark is the language's (`4,2` in `es`, `4.2` in `es-PR`).
- `dayTime` is in the zone `now` is written in, on a 24 hour clock, the date as `YYYY-MM-DD`, unless `writeTime` and `writeDate` write them. In a
  Flutter app `dayTimeOf(context, at)` of `package:caney/measures.dart` writes both as the person does.
- `span` of a negative time is `0 s`; `units < 1` throws.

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
