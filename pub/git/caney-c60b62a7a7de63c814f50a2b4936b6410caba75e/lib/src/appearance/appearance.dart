import 'dart:collection';

import 'package:caney_core/caney_core.dart'
    show AppBrand, WordPack, languageFallbacks, languageTag;
import 'package:material_ui/material_ui.dart';

import 'app_look.dart';
import 'caney_packs.dart';
import 'choice.dart';
import 'words.dart';

/// The brand, the looks offered, the words and the person's choice, told to what draws the app when any of them
/// changes.
class Appearance extends ChangeNotifier with WidgetsBindingObserver {
  /// The first of [looks] is the app's default, and [defaultMode] its mode. [words] is the app's pack; its languages are
  /// the ones offered, caney's where its tables are all empty, and English alone where it has no table or there is no
  /// pack. [onChanged] is told what the person chose, to keep, and [onChangedFrom] that with the choice before it, for
  /// an app that keeps each of the three by itself. [accentFor] is asked once of each look: null for the
  /// brand's accent, else the one [AppLook.branded] takes in its place, with a [brand] or without.
  Appearance({
    required List<AppLook> looks,
    this.brand,
    this.accentFor,
    WordPack? words,
    this._choice = const AppearanceChoice(),
    this.onChanged,
    this.onChangedFrom,
    this._lockedLook,
    this._lockedMode,
    this._lockedLanguage,
    this.defaultMode = ThemeMode.system,
    this.fade = true,
  }) : _pack = words {
    _offer(looks);
    WidgetsFlutterBinding.ensureInitialized().addObserver(this);
  }

  final AppBrand? brand;
  final LookAccent? Function(AppLook look)? accentFor;
  final WordPack? _pack;
  final void Function(AppearanceChoice choice)? onChanged;
  final void Function(AppearanceChoice choice, AppearanceChoice before)?
  onChangedFrom;

  /// The mode while the person has chosen none.
  final ThemeMode defaultMode;

  /// False: a change of look or mode is at once, as it is with reduced motion and with a remote.
  final bool fade;

  AppearanceChoice _choice;
  final _pendingChoices = Queue<(AppearanceChoice, AppearanceChoice)>();
  String? _lockedLook;
  ThemeMode? _lockedMode;
  String? _lockedLanguage;
  String? _shownLook;
  List<String>? _languages;
  List<AppLook> _looks = const [];
  // Weakly, so that a look a server sends again is not kept once it is offered no more.
  final _branded = Expando<AppLook>();
  AppWords? _words;

  /// The looks offered, each with its accent: the brand's, or what [accentFor] says.
  List<AppLook> get looks => _looks;

  /// Other looks, as when a server's arrive; a chosen one among them takes the default's place.
  set looks(List<AppLook> looks) {
    _offer(looks);
    _changed();
  }

  void _offer(List<AppLook> looks) {
    if (looks.isEmpty) throw ArgumentError.value(looks, 'looks', 'none');
    final ids = <String>{};
    for (final look in looks) {
      // The second could never be chosen.
      if (!ids.add(look.id)) {
        throw ArgumentError.value(look.id, 'looks', 'two have this id');
      }
    }
    _looks = List.unmodifiable([
      for (final look in looks) _branded[look] ??= _accented(look),
    ]);
  }

  AppLook _accented(AppLook look) {
    final accent = accentFor?.call(look);
    if (brand == null && accent == null) return look;
    return look.branded(brand ?? const AppBrand(name: ''), accent: accent);
  }

  /// What the person chose.
  AppearanceChoice get choice => _choice;

  /// A choice made elsewhere, as one read from a file or another window: neither callback is told of it.
  set choice(AppearanceChoice choice) {
    if (choice == _choice) return;
    _choice = choice;
    _changed();
  }

  /// The person's choice, told to [onChanged] and [onChangedFrom]. What the organisation set is not changed.
  void choose({String? look, ThemeMode? mode, String? language}) {
    final next = _choice.copyWith(
      look: _lockedLook == null ? look : null,
      mode: _lockedMode == null ? mode : null,
      language: _lockedLanguage == null ? language : null,
    );
    final before = _choice;
    if (next == before) return;
    final first = _pendingChoices.isEmpty;
    _pendingChoices.addLast((next, before));
    try {
      choice = next;
      if (!first) return;
      // A listener can choose again before the first choice reaches the store.
      while (_pendingChoices.isNotEmpty) {
        final (choice, before) = _pendingChoices.first;
        onChanged?.call(choice);
        onChangedFrom?.call(choice, before);
        _pendingChoices.removeFirst();
      }
    } finally {
      if (first) _pendingChoices.clear();
    }
  }

  /// The id of the look the organisation set, which the person sees and cannot change; null for none.
  String? get lockedLook => _lockedLook;

  set lockedLook(String? id) {
    if (id == _lockedLook) return;
    _lockedLook = id;
    _changed();
  }

  /// The mode the organisation set; null for none.
  ThemeMode? get lockedMode => _lockedMode;

  set lockedMode(ThemeMode? mode) {
    if (mode == _lockedMode) return;
    _lockedMode = mode;
    _changed();
  }

  /// The language the organisation set, as a tag; null for none.
  String? get lockedLanguage => _lockedLanguage;

  set lockedLanguage(String? tag) {
    if (tag == _lockedLanguage) return;
    _lockedLanguage = tag;
    _changed();
  }

  /// The id of a look in force in place of the chosen one, as one that an open document brings; null for none. The
  /// person's choice stays as it is. [lockedLook] wins over it, and while no look has the id it is as null.
  String? get shownLook => _shownLook;

  set shownLook(String? id) {
    if (id == _shownLook) return;
    _shownLook = id;
    _changed();
  }

  /// The look in force: the organisation's, else the shown one, else the chosen one, else the first; an id nothing has
  /// reads as the first.
  AppLook get look =>
      (_lockedLook == null ? _find(_shownLook) : null) ??
      _find(_lockedLook ?? _choice.look) ??
      _looks.first;

  AppLook? _find(String? id) =>
      _looks.where((look) => look.id == id).firstOrNull;

  /// The organisation's mode, else the chosen one; [defaultMode] where none is, or a word this does not know.
  ThemeMode get mode =>
      _lockedMode ??
      switch (_choice.mode) {
        'system' || 'light' || 'dark' => _choice.themeMode,
        _ => defaultMode,
      };

  // An app that gives no table of words is written in English, and caney's words are not to differ from it.
  late final bool _worded = _pack?.strings.isNotEmpty ?? false;

  // The app's own, of which the system's language may pick one. Where its tables are all empty, caney's.
  late final List<String> _own = List.unmodifiable(
    !_worded
        ? const ['en']
        : ({
            if (_pack!.defaultLanguage case final language?
                when _pack.languages.isNotEmpty)
              languageTag(language),
            ...(_pack.languages.isEmpty ? caneyWords : _pack).languages,
          }.toList()..sort()),
  );

  /// The languages a person can choose: the app's, and those of the pack of the look in force.
  List<String> get languages => _languages ??= switch (look.words?.languages) {
    final brought? when brought.isNotEmpty => List.unmodifiable(
      {..._own, ...brought}.toList()..sort(),
    ),
    _ => _own,
  };

  String get _fallback => switch (_pack?.defaultLanguage) {
    final language? when _worded => languageTag(language),
    _ => _own.contains('en') ? 'en' : _own.first,
  };

  /// The one of [languages] that [tag] falls back to, else one written in the script it reads; or null.
  String? offered(String tag) => _match(tag, languages);

  static String? _match(String tag, List<String> among) {
    for (final candidate in languageFallbacks(tag)) {
      if (among.contains(candidate)) return candidate;
      // `zh-TW` is for who reads `zh-Hant` anywhere.
      if (!candidate.startsWith('zh-Han')) continue;
      for (final language in among) {
        if (languageFallbacks(language).contains(candidate)) return language;
      }
    }
    return null;
  }

  // [tag] with its region, where its words are found by that; else the language of [among] for it.
  static String? _read(String tag, List<String> among) {
    final found = _match(tag, among);
    if (found == null) return null;
    return languageFallbacks(tag).contains(found) ? languageTag(tag) : found;
  }

  /// The language in force: the organisation's or the chosen one where it is offered, else the system's first that the
  /// app itself has, each with its region; else the app's base one.
  String get language {
    final chosen = _lockedLanguage ?? _choice.language;
    if (chosen.isNotEmpty) {
      if (_read(chosen, languages) case final language?) return language;
    }
    // One that only a look has leaves the app half translated: that is for a person to ask for.
    for (final locale in WidgetsBinding.instance.platformDispatcher.locales) {
      if (_read(locale.toLanguageTag(), _own) case final language?) {
        return language;
      }
    }
    return _fallback;
  }

  /// The words in force, for what has no context.
  AppWords get words {
    final language = this.language;
    final pack = look.words;
    final kept = _words;
    if (kept != null &&
        kept.language == language &&
        identical(kept.look, pack)) {
      return kept;
    }
    return _words = AppWords(language, look: pack, app: _pack, brand: brand);
  }

  void _changed() {
    _words = null;
    _languages = null;
    notifyListeners();
  }

  @override
  void didChangeLocales(List<Locale>? locales) => _changed();

  @override
  void dispose() {
    WidgetsBinding.instance.removeObserver(this);
    super.dispose();
  }
}
