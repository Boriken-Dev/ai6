# Appearance: looks, brand, words and the person's choice

`package:caney/appearance.dart` (also in `caney.dart`), over the `LookTokens`, `ShellLook` and `ShellWords` of
[../shell/AGENTS.md](../shell/AGENTS.md), which an app that uses nothing here goes on using as before. One word for one thing:
a **look** is the theme, the **mode** is system, light or dark, and no value or stored text joins two of look, mode and language.

## Looks

```dart
class AppLook {
  AppLook({required String id, required String label, required LookSide light, required LookSide dark,
      String? description, WordPack? words, bool brandable = true, bool componentThemes = true,
      ThemeData Function(ThemeData theme, Brightness brightness, {required bool highContrast})? refine});
  factory AppLook.fromSeed(String id, String label, Color seed);
  LookSide side(Brightness brightness);
  ThemeData theme(Brightness brightness, {bool highContrast = false});   // the same object each time it is asked for
  AppLook branded(AppBrand brand, {LookAccent? accent});
  Map<String, Object?> toJson();
  factory AppLook.fromJson(Object? json, {required AppLook base, String? id, bool trustWords = false,
      void Function(String path, Object? value)? onUnknown});
}
final class LookSide {
  const LookSide({required LookTokens tokens, ShellLook? shell, List<ThemeExtension> extensions = const [],
      String? fontFamily, List<String>? fontFamilyFallback, LookScenePainter? scene, LookContrast? highContrast,
      bool strict = false});
  ShellLook get shellLook;    // shell, else ShellLook.fromLook(tokens)
  LookSide copyWith({...});
}
final class LookContrast { const LookContrast({LookTokens? tokens, ShellLook? shell, List<ThemeExtension>? extensions, LookScenePainter? scene,
      bool? componentThemes}); }   // componentThemes null: the look's
typedef LookScenePainter = void Function(Canvas canvas, Size size, String place, LookTokens tokens);
abstract final class BasicLooks { static final AppLook neutral, paper, slate, terminal, contrast; static final List<AppLook> all; }
// package:caney/testing.dart
List<String> checkLook(AppLook look, {double minimum = 4.5});   // one line per thing wrong, empty when nothing is
```

- `id` is what is stored and never changes; `label` may. `description` is a key of the words.
- A look has both sides; it cannot be made with one.
- `theme` gives a whole `ThemeData`: a `ColorScheme` from the tokens and the themes of fields, buttons, segmented buttons, tabs,
  menus, dialogs, sheets, drawers, cards, list tiles, switches, checkboxes, radios, chips, tooltips, progress, sliders, selection,
  scrollbars, app bars, dividers, date and time pickers, snack bars and data tables. A button with the keyboard focus has a ring
  in `focus`, while the focus is marked ([../shell/AGENTS.md](../shell/AGENTS.md), `ring`). Its extensions: `LookTokens`, `ShellLook`, `TerminalLook`, then the side's own (one of the same type takes caney's
  place).
- **An app with component themes of its own** gives `componentThemes: false`: the theme has the `ColorScheme`, the text theme,
  the density, the extensions and what `refine` adds (where the app puts its own themes), and none of the list above, so Flutter's
  widgets have no ring of caney's either. caney's own pieces read the tokens and look right without them. `branded` and `fromJson`
  (of its `base`) keep it.
- **High contrast may say otherwise**: a side's `highContrast: LookContrast(componentThemes: true)` gives a look with none of its own caney's component themes while the system asks
  for high contrast, and `false` takes them from one that has them. `refine` still comes after them there (`highContrast: true`), so it sets none of the app's own themes over them.
  `LookSide.copyWith`, `branded` and `fromJson` keep it.
- **What is off** is drawn faint, `muted` at half strength, as a `ToolButton` that is off: it is not meant to read at 4.5:1. The
  text typed in a field that is off, and a slider or chip that is off, are Flutter's own (`text` at 38%).
- `refine` gets the finished theme, the high contrast ones too: a colour it sets there undoes them. Its extensions carry the look: keep them when adding to them
  (`theme.copyWith(extensions: [...theme.extensions.values, mine])`).
- `fromSeed` draws both sides from a `ColorScheme.fromSeed`, the accent moved until it reads.
- **A font.** `terminal`'s `monospace` is the system's. A browser page has none until it starts with
  `caneyStart({ monospace: true })` ([FONTS.md](../../../tool/web/FONTS.md)). Another face is named in a copy of the look: each
  side's `fontFamily`, and for a terminal screen a `TerminalLook` among the side's extensions
  ([../terminal/AGENTS.md](../terminal/AGENTS.md)).
- **High contrast** follows the system (`MaterialApp.highContrastTheme`): `BasicLooks.contrast`'s colours at the look's sizes, with
  the look's extensions, words and fonts, and no scene; a side's `highContrast` changes any of that (an app turns its wallpaper off
  there). A brand does not reach it.
- **A `strict` side**, as both of `contrast`'s are, is held to 7:1 in its terminal's colours and in what `branded` makes of it;
  a copy of the side keeps it.
- **The basic looks**: `neutral` (plain greys, small corners), `paper` (warm), `slate` (cool), `terminal` (monospace, compact,
  square) and `contrast` (everything at 7:1). Each passes `checkLook` on both sides. An app offers the ones it lists, in its order.
  Each light side has a `plate`, a grey that a white mark and a black one both read on; the dark sides have none. In the dark,
  `contrast`'s cards and panels are a step off its black ground.
- **Words on a wash of the accent** (a highlight of the app's own): up to 15 % of the accent over `bg`, `surface` or `raised`,
  `muted` text reads on every side of the basic looks, under the pointer too (4.5:1, on `contrast` 7:1). A stronger wash does
  not on all of them.
- **`checkLook`**: on each side at `minimum`, and in high contrast on each at 7:1 at least: `checkContrast` with the shell's
  grounds; `accent`, `onSelected` and `muted` on a selected row under the pointer; `onSelected` on a `selectedDecoration`
  of one colour or a gradient, one of another kind (a picture, say) not being read; `focus` at 3:1 on `bg`, `surface`, `raised`,
  `rail`, `bar` and `selected`, and on `accent` unless `bg` is at 3:1 there (a filled button's ring stands off it by a gap); a
  `focus` the look gives that a person could take for the accent, by how far apart they are in lightness and hue; `onScrim` on
  `scrim` over white and over black (4.5:1, in high contrast 7:1); on the dark side `text`, `muted` and `accent` at 4.5:1 on a
  `PictureFrame`'s bar over white and over black, not in high contrast, where that bar is solid; a white mark and a black one at 3:1 on `plate` over `bg`,
  `surface` and `raised`, where a look gives a plate; the light side light and the dark one dark; and both sides with
  the same types of extensions. An app's test calls it over its own looks, branded as it ships them.
- **`toJson`**: `{"id", "label", "description"?, "light": side, "dark": side}`, a side `{"colors": {bg, surface, raised,
  border, text, muted, accent, onAccent, success, warning, danger, focus, scrim, onScrim, plate?}, "shell": {rail, bar,
  selected, onSelected, selectedIcon?}, "sizes": {radius, controlRadius, gap, padding, iconRailWidth, namedRailWidth,
  railWidth, barHeight, rowHeight?, rowGap, toolIconSize?}, "density": "adaptive" or {"horizontal", "vertical"}, "strict"}`, colours
  `#RRGGBB` or `#AARRGGBB`.
- **`fromJson`** reads that, over a `base` look; a server or a document may give it.
  - `json` is an object, decoded or as text. One that is none (other JSON, text that is no JSON, null) is a
    `FormatException`; **nothing else in it throws**.
  - Every entry may be missing and comes from `base`, as does what a JSON does not say: `refine`, `brandable`, and each
    side's extensions, fonts, scene and high contrast.
  - `onUnknown` is told, by its path (`light.colors.bg`), each entry it does not know and each value it does not take: it
    is `base`'s then. A colour is `#RRGGBB` or `#AARRGGBB`, and opaque except `border`, `scrim`, `plate` and `selected`.
  - `label` is its first line, trimmed, of at most 60 characters; `description`, a key of the words, the same of at most 200.
  - A size is a number, held to these: `radius`, `controlRadius`, `gap`, `padding` 0 to 64; `iconRailWidth` 40 to 160;
    `namedRailWidth` 56 to 240; `railWidth` 120 to 480; `barHeight` 32 to 128; `rowHeight` 24 to 96; `rowGap` 0 to 32; `toolIconSize` 12 to 32.
    A density is held to -4 to 4.
  - A `focus` that is the accent follows the accent. A side of `base` with no `shell` of its own keeps the shell derived
    from the colours read, unless something of a shell is given. Where a colour is given, the `selectedDecoration` and the
    side text styles of `base`'s shell are dropped: they are drawn in colours of their own.
  - Nothing in it is used as a path or an address. **Contrast is not checked**: run `checkLook` over a look from outside.
- **A look's words are words from outside**: a pack as `words`, else `text`, as `WordPack.parse` reads it. They are drawn
  in place of the app's while the look is in force, so **whoever writes the JSON writes on the app's screen**.
  - Left out, and told to `onUnknown` (`words.strings.en.appearance.system`): an empty text, which would leave a button
    with no words, and what caney says itself (`appearance.`, `shell.`, `signin.`, `elsewhere.`, `plot.`, `language.`, and
    `look.` of another id than this one). `look.<id>.name` and the word the `description` names are bounded as those are.
  - **The app's own keys go through**, as a look may word an app: a JSON can reword any of them, a warning among them.
    An app that must not have that removes `words` and `text` from the object before it reads it.
  - `trustWords: true`, for a source the app trusts as itself, takes the pack as it is.
- **An id from outside may be one the app has** (a JSON with none takes `base`'s), and `Appearance` refuses two looks of
  one id. `id:` gives the look the app's own, over the text's; or the app leaves the second out:

  ```dart
  final looks = [...BasicLooks.all];
  final taken = {for (final look in looks) look.id};
  for (final json in sent) {
    final look = AppLook.fromJson(json, base: BasicLooks.neutral);
    if (taken.add(look.id)) looks.add(look);
  }
  ```

## Brand

`AppBrand` is [caney_core's](../../../packages/caney_core/AGENTS.md): `name`, `shortName`, `accent`, `accentOnDark`, `mark`,
the app's own `names` for its words (`{cli}`), and `AppBrand.ofBuild(or:)`, so that `--dart-define-from-file=brand.json` renames a build:
`{"BRAND_NAME": "Acme Studio", "BRAND_SHORT_NAME": "Acme", "BRAND_ACCENT": "#9A5B1E", "BRAND_ACCENT_ON_DARK": "#D9A066"}`.

```dart
AppLook branded(AppBrand brand, {LookAccent? accent});   // on AppLook
final class LookAccent {
  const LookAccent(Color light, {Color? dark});           // dark is light where not given
  const LookAccent.own();                                 // the look's own accent
}
extension BrandWidgets on AppBrand { SignInBrand signIn(); }   // mark: an ImageProvider, or a widget as the wordmark
```

- `branded` takes `accent` for the light side and `accentOnDark` for the dark one, with black or white on it, whichever reads.
- **The brand's accent wins.** One at 4.5:1 or better (7:1 on a `strict` side) on every ground of the side, its selected row and
  that row under the pointer among them, and on the dark side at 4.5:1 on a `PictureFrame`'s bar over a white picture, is drawn
  exactly as given. One that is not is moved toward black or white, its hue kept,
  no further than it takes; where no colour reads on all (a light page with a dark rail) it stays as given, and `checkLook` names
  the ground.
- The side gives way to it: an accent's wash that would leave the accent, the text or `muted` below that figure on a selected row
  is made thinner (`ShellLook.fromLook` does this for any accent), and a
  `focus` of the side's own that could be taken for the accent, or that no longer rings (3:1, on a `strict` side 7:1), is moved,
  in lightness first and then in hue.
- `terminal` and `contrast` keep their own (`brandable: false`), as does a look with nothing to change (the same object).
- **On some looks only, or one for each**: the app says it where the look is branded, not in the `AppBrand`. `accent` is drawn
  in place of the brand's, opaque and moved until it reads as the brand's is, and on a look that is not `brandable` too;
  `LookAccent.own()` leaves the look as it is. `Appearance(accentFor:)` is asked once of each look, those that come later too:
  null is the brand's accent. It needs no `brand`: without one, the looks it answers null for stay as they are.

  ```dart
  Appearance(looks: BasicLooks.all, brand: brand,
      accentFor: (look) => switch (look.id) {
        'neutral' => null,                                                   // the brand's
        'paper' => const LookAccent(Color(0xFF7A1F1F), dark: Color(0xFFFFB4A8)),
        _ => const LookAccent.own(),
      });
  ```
- `signIn()` leaves the sign-in screen's accent to the theme, which has the moved one.

## Parts of the app

```dart
class LookScene extends StatelessWidget { const LookScene({required String place, required Widget child}); }
class LookSideOf extends StatelessWidget { const LookSideOf({AppLook? look, Brightness? brightness, required Widget child}); }
class LookScenes extends StatelessWidget { const LookScenes({required bool enabled, required Widget child}); }
SystemUiOverlayStyle systemMarksOver(Color ground);
```

- `LookScene` draws what the side in force has for `place` under `child`: no pointer, no focus, not read out, still, in a layer of
  its own, so what changes above does not draw it again. Nothing where the look has none.
- `LookScenes(enabled: false)` turns every `LookScene` below it off, for a part whose ground is something else, as a picture that
  plays. One below cannot turn on again what one above turned off. What is below keeps its State as `enabled` changes.
- `LookSideOf` gives what is below the other side of the look, or another look, in the same mode: `LookSideOf(brightness:
  Brightness.dark, child: player)` keeps a player on black in a light look, its dialogs and menus too, and the system's marks.
  `LookSideOf(look: BasicLooks.terminal, child: terminal)` gives one terminal a look of its own.
- A terminal (`terminal.dart`) takes its colours from the look in force: ground, accent as the cursor, the look's text on a dark
  side and black on a light one, and the sixteen colours moved until they read on the ground at 4.5:1, at 7:1 in high contrast and
  on a `strict` side (black on a dark ground stays black). A program also lays its default text on these colours: on a light side that
  reads at 4.2:1 or better, in high contrast at about 3:1; on a dark side nothing is promised of it. A change of look or side
  reaches an open session. A side's own `TerminalLook` among its extensions takes their place.
- `systemMarksOver(ground)`: a telephone's clock and battery follow the ground they stand on, not the mode. `AppBar` does it from
  its bar; a page with a ground of its own wraps itself in `AnnotatedRegion(value: systemMarksOver(ground), ...)`.

## The person's choice

```dart
final class AppearanceChoice {
  const AppearanceChoice({String look = '', String mode = '', String language = ''});   // each '' where nothing was chosen
  factory AppearanceChoice.fromMap(Map<String, Object?> map);      // what is missing or not text is ''
  Map<String, String> toMap();                                     // {'look', 'mode', 'language'}
  ThemeMode get themeMode;                                         // '' and unknown words are system
  AppearanceChoice copyWith({String? look, ThemeMode? mode, String? language});   // ThemeMode.system is 'system'
}
class Appearance extends ChangeNotifier {
  Appearance({required List<AppLook> looks, AppBrand? brand, LookAccent? Function(AppLook look)? accentFor,
      WordPack? words, AppearanceChoice choice = const AppearanceChoice(),
      void Function(AppearanceChoice)? onChanged, void Function(AppearanceChoice choice, AppearanceChoice before)? onChangedFrom,
      String? lockedLook, ThemeMode? lockedMode, String? lockedLanguage,
      ThemeMode defaultMode = ThemeMode.system, bool fade = true});
  List<AppLook> get looks;   set looks(List<AppLook>);              // with their accents; throws ArgumentError when empty
  AppearanceChoice get choice;   set choice(AppearanceChoice);      // from outside: neither callback is told
  void choose({String? look, ThemeMode? mode, String? language});   // the person's: told to onChanged and onChangedFrom
  String? lockedLook;   ThemeMode? lockedMode;   String? lockedLanguage;   // the organisation's, settable
  String? shownLook;                                                // in force over the chosen one, settable
  AppLook get look;   ThemeMode get mode;   String get language;    // in force
  List<String> get languages;   String? offered(String tag);
  AppWords get words;                                              // for what has no context
}
```

- **Stored keys.** `toMap` has `look` (a look's id), `mode` (`system`, `light`, `dark`) and `language` (a tag as `es`,
  `pt-BR`), each `''` where nothing was chosen. The app keeps them in its own configuration in `onChanged`, as three values
  or under one key of its own, never joined. What it does not know is kept as written and shown as the default, never an
  error.
- **Which of the three changed**: `onChangedFrom` is told the choice and the one before it, after `onChanged` where both
  are given. An app that keeps each by itself writes what differs, and two may differ at once:

  ```dart
  onChangedFrom: (choice, before) {
    if (choice.look != before.look) store.look = choice.look;
    if (choice.mode != before.mode) store.mode = choice.mode;
    if (choice.language != before.language) store.language = choice.language;
  },
  ```

  The one before is what was in `choice`, one set from outside included. If a listener or callback chooses again, both
  callbacks finish hearing about the earlier choice before they hear about the later one.
- **The defaults** are the first of `looks`, `defaultMode` and the system's language: what there is before anybody is signed
  in, with nothing stored and no `onChanged`. A person who chooses System has `system` stored, whatever `defaultMode` is.
  A press on the segment that is marked stores nothing: **an app that changes its `defaultMode` later writes `system`
  for who has `''` stored**, where they are to keep following the system.
- **Looks** may come later (`looks =`): a chosen one that arrives takes the default's place. Each is branded once. An empty list,
  or two with one id, is an `ArgumentError`.
- **What the organisation set** (`lockedLook`, `lockedMode`, `lockedLanguage`) is in force, is shown as set and cannot be
  changed by `choose`; the person's own choice stays stored.
- **A look shown for a while** (`shownLook`, say the one an open document brings) is in force with its theme, words and
  symbols in place of the chosen one. `choice` and what is stored stay the person's, and so does what the settings mark.
  `lockedLook` wins over it; an id no look has is as null, until a look with it arrives.
- **The language** is the organisation's or the chosen one where offered, else the system's first that the app itself has,
  with its region, else the app pack's `defaultLanguage`. Offered (`languages`) are the app pack's languages and those of
  the pack of the look in force. **An app that gives no words is in English**, caney's own too, with no language to choose:
  no pack, or one with no table (symbols alone). An app that has only caney's words and wants them in both gives
  `words: const WordPack(strings: {'en': {}, 'es': {}})`: a pack whose tables are all empty offers caney's languages.
  **A language that only a look has is for a person to ask for**: the system's language alone never picks it, and when the look goes, the choice stays stored and the language
  falls back. A code is offered by what it falls back to ([caney_core's](../../../packages/caney_core/AGENTS.md)): `zh-TW`
  reads `zh-Hant`, `nb-NO` reads `no`; and a pack written `zh-TW` is also for who reads `zh-Hant` elsewhere. The app
  follows a change of the system's language while running.

## Into the app

```dart
class AppearanceBuilder extends StatelessWidget {
  const AppearanceBuilder({required Appearance appearance, required Widget Function(BuildContext, MaterialAppearance) builder});
}
final class MaterialAppearance {   // theme, darkTheme, highContrastTheme, highContrastDarkTheme, themeMode, locale,
  Widget builder(BuildContext context, Widget? child);   // supportedLocales, localizationsDelegates, and this
}
```

```dart
AppearanceBuilder(
  appearance: appearance,
  builder: (context, look) => MaterialApp.router(
    theme: look.theme, darkTheme: look.darkTheme,
    highContrastTheme: look.highContrastTheme, highContrastDarkTheme: look.highContrastDarkTheme,
    themeMode: look.themeMode, locale: look.locale, supportedLocales: look.supportedLocales,
    localizationsDelegates: look.localizationsDelegates, builder: look.builder, routerConfig: router,
  ),
)
```

- `look.builder` puts `AppWordsScope`, `ShellWordsScope` and `PlotWordsScope` around what the app shows, and the system's marks over
  the look's ground. An app with a builder of its own calls it from there; a `ShellReachScope` goes around the call.
- `locale` is English where Flutter has no words of its own for the language; the app's words stay in the language.
  `localizationsDelegates` are Flutter's, so its dialogs and right-to-left follow the language.
- **No fade** from one look or mode to another with reduced motion, with `Steering.arrows`, and with `fade: false`.
- **Panels out in a window** have the scopes and the theme of the app. **A window of the app's own** (its `builder`, which runs
  above the app's `MaterialApp`) takes an `AppearanceBuilder` and a `MaterialApp` of its own, and follows a change while open.

## Words

```dart
class AppWords extends /* caney_core's */ AppWords {   // base: caney's own words
  static AppWords of(BuildContext context);            // caney's in English where nothing is in scope
}
extension ContextWords on BuildContext { AppWords get words; }          // context.words('app.title')
class AppWordsScope extends InheritedTheme { const AppWordsScope({required AppWords words, required Widget child}); }
extension CaneyWords on AppWords { ShellWords get shell; PlotWords get plots; SignInStrings get signInStrings; }
```

- **The lookup** (all of it in [caney_core's](../../../packages/caney_core/AGENTS.md)): the look's pack in the person's language,
  then in the look's `defaultLanguage`; the app's pack in the person's language, then in its base one; caney's own in the person's
  language, then in English; the key. Key by key, so a language with text for some keys reads the others further down.
- **caney's own** are in English and Spanish, under `shell.<member>`, `plot.<member>` and `signin.<member>` for each member of the
  three classes (`shell.more`, `plot.missing`, `signin.submit`), a count with `.one` and `.other`; `appearance.*`,
  `elsewhere.*` (what caney_player says of playing on another device),
  `look.<id>.name` and `language.name`. A pack replaces any of them by writing the key. `caney_packs.dart` lists them.
- A look's name is the word `look.<id>.name`, else its `label`; its line is the word its `description` names.
- **Sign in** takes its words as an argument: `strings: context.words.signInStrings`.
- `AppNotifier.lastProblem` ([../notify/AGENTS.md](../notify/AGENTS.md)) is for the app's log and stays English.
- **Where no context is at hand**: `appearance.words`, or in plain Dart `AppWords('es', app: pack)` from `caney_core`.
- **Names of languages**: `languageName`, `context.words.nameOfLanguage('ja')` and `ownNameOfLanguage`
  ([caney_core's](../../../packages/caney_core/AGENTS.md)).

### A typed class of the app's words

```dart
class Words {
  const Words(this._words);
  final AppWords _words;
  String get title => _words('app.title');
  String files(int count) => _words.count('app.files', count);
}
```

Read it with `Words(context.words)`. An app that has such a class with its English in it moves in steps, each of which runs:

1. Make a `WordPack` with an `'en'` table and give it to `Appearance(words:)`.
2. Give the class the field and the constructor above, and have the app build it from `context.words`.
3. Move one getter at a time: its text to the table under a key, the getter to `_words('key')`.
4. A text with a value in it: `'Hello, {name}'` and `_words('app.hello', {'name': name})`. A sentence is one text with slots, never
   two texts joined.
5. A count: the forms as `key.one`, `key.other` (and `.zero`, `.two`, `.few`, `.many` as the language has them; `.none` for
   exactly none), and `_words.count(key, n)` in place of the `if (n == 1)`.
6. A test that every key the class reads is in `'en'`, and in each other language; then add the languages.

## Settings

```dart
class AppearanceSettings extends StatelessWidget {
  const AppearanceSettings({required Appearance appearance, Widget? lookNote, Widget? modeNote, Widget? languageNote,
      List<Widget> children = const []});
}
class AppearanceButton extends StatelessWidget { const AppearanceButton({required Appearance appearance}); }
```

- `AppearanceSettings` is one `SettingsGroup`: the look (tiles with a picture of both sides, the name and its line; a menu where
  narrow; no row for one look), the mode (System, Light, Dark), the language (each by its own name, and System; no row for one,
  whatever is stored),
  then `children`, the app's own rows. A choice shows at once. Marked are what the organisation set, else what the person
  chose, else the default: with nothing stored, `defaultMode`.
- **`lookNote`, `modeNote`, `languageNote`** are the app's widgets under a row's name, in small muted text, read out with the
  name: where a value comes from, or a button that puts it back. A button there is used by keys and a remote as any other
  (with arrows, on the way down, or left from a control at the row's end). A row with a note is shown though there is only
  one to choose, and the language's also with a `lockedLanguage`.
- **A look or language that was chosen or set and is not there** is named under its row ("Acme night is not available",
  the word `appearance.unavailable`), and the default is in force and marked. A look's name is the word `look.<id>.name`,
  else its id. The look's row is shown for it though there is one look; where there is one language, one that was only
  chosen and is not there is left stored and nothing is said.
- `AppearanceButton` is a `ToolButton` whose menu holds the same three, for a bar, with no notes.
- Both are used by keys alone, a screen reader, touch and a remote. Tab or an arrow that comes into the looks' tiles, or a
  `SegmentedChoice`, from outside lands on the chosen one.
- **In a test**: the looks' tiles take a second row from about six looks on, so a test that taps further down the page
  scrolls there first (`tester.ensureVisible`).

## Symbols

```dart
final class IconSymbol extends WordSymbol { const IconSymbol(IconData icon); }
final class PaintedSymbol extends WordSymbol { const PaintedSymbol(void Function(Canvas canvas, Size size, Color color) paint); }
class AppSymbol extends StatelessWidget { const AppSymbol(String name, {IconData? icon, double? size, Color? color, String? semanticsLabel}); }
```

`AppSymbol` draws what the look's pack, else the app's, has for `name` (a text, an icon, a painter, or what another name is drawn
as); `icon` where neither has one; and without `icon` nothing, which takes no room. The names are the app's: caney keeps none. It is
read out only with `semanticsLabel`.

## The first paint on the web

The outermost `AppearanceBuilder` keeps the mode in force and the look in the browser's storage, as they come and as they
change, and `caney_mode.js` in the page's `<head>` marks the page with them before anything is drawn. The look kept is the
organisation's, else the chosen one, else the first: not one `shownLook` shows for a while.

- **The mode**: a person who chose dark, or an app whose `defaultMode` is dark, is not shown a light splash. **The very first
  visit has nothing kept**: an app with such a default writes `<html data-caney-mode="dark">` in its `index.html`, else that
  visit's splash is in the system's colours.
- **The look's ground**: `caney_mode.js` cannot read a look, so the page lists the grounds (each side's `tokens.bg`) of the
  looks it offers, and a look whose ground differs from the splash's does not flash. The app's test writes them in and
  keeps them:

  ```dart
  import 'package:caney/testing.dart';   // String pageWithLookGrounds(String page, List<AppLook> looks);

  test('the page has the grounds of the looks', () {
    final page = File('web/index.html');
    final written = pageWithLookGrounds(page.readAsStringSync(), looks);   // the app's default first
    if (const bool.fromEnvironment('write')) page.writeAsStringSync(written);
    expect(page.readAsStringSync(), written);
  });
  // once, and after a change of looks: flutter test --dart-define=write=true test/page_test.dart
  ```

  It puts one `<meta name="caney-looks">` before the script, in place of one that is there, and throws an `ArgumentError`
  where the page loads no `caney_mode.js` or there is no look. A look the list does not have (one a server sends) is drawn
  in the first one's ground, as is the first visit. `dart run caney:web` does not write it: the looks are Dart.

An `Appearance` alone writes nothing, nor does a builder inside another, as around a preview. See [the web page's
settings](../../../tool/web/AGENTS.md).

## Moving from a theme setting of the app's own

Once, where the app reads its configuration, write the new keys and remove the old one.

**A setting that was only system, light or dark** is the mode, and no look was chosen:

```dart
if (stored['theme'] case final String old) {   // 'system', 'light' or 'dark'
  choice = AppearanceChoice(mode: old, language: choice.language);   // look: ''
  // Remove 'theme' from what is stored.
}
```

**A theme id with a brightness in it** is mapped to a look and a mode:

```dart
const moved = {'light': ('neutral', 'light'), 'dark': ('neutral', 'dark'), 'sepia': ('paper', 'light'), 'system': ('', 'system')};
if (stored['theme'] case final String old) {
  final (look, mode) = moved[old] ?? ('', '');
  choice = AppearanceChoice(look: look, mode: mode, language: choice.language);
  // Remove 'theme' from what is stored.
}
```

## What stays the app's

The looks it offers and their order, its brand, its words and their keys, where the choice is kept, what an organisation sets, the
places of its scenes and the names of its symbols. caney keeps no configuration of its own.
