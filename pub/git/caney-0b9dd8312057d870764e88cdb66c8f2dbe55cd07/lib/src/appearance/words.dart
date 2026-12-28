import 'package:caney_core/caney_core.dart' as core;
import 'package:material_ui/material_ui.dart';

import 'caney_packs.dart';

/// `caney_core`'s words with caney's own under the app's, and had from a context.
class AppWords extends core.AppWords {
  AppWords(
    super.language, {
    super.look,
    super.app,
    super.base = caneyWords,
    super.brand,
  });

  /// The words in scope at [context], else caney's in English.
  static AppWords of(BuildContext context) =>
      context.dependOnInheritedWidgetOfExactType<AppWordsScope>()?.words ??
      (_english ??= AppWords('en'));

  static AppWords? _english;
}

extension ContextWords on BuildContext {
  /// The words in scope: `context.words('app.title')`, `context.words.count('files', 3)`.
  AppWords get words => AppWords.of(this);
}

/// Puts [words] in scope for what is below, its dialogs, menus and panel windows.
class AppWordsScope extends InheritedTheme {
  const AppWordsScope({super.key, required this.words, required super.child});

  final AppWords words;

  @override
  Widget wrap(BuildContext context, Widget child) =>
      AppWordsScope(words: words, child: child);

  @override
  bool updateShouldNotify(AppWordsScope oldWidget) => words != oldWidget.words;
}
