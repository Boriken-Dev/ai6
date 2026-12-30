import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../plots/plot_words.dart';
import '../shell/reach.dart';
import '../shell/shell_words.dart';
import 'appearance.dart';
import 'first_paint.dart' if (dart.library.js_interop) 'first_paint_web.dart';
import 'in_force.dart';
import 'worded.dart';
import 'words.dart';

/// Builds [builder] again at each change of [appearance], with what a `MaterialApp` takes from it. A window of the
/// app's own, which has a `MaterialApp` of its own, takes another of these.
///
/// The outermost one keeps the mode and the look where a browser page reads them before the app runs.
class AppearanceBuilder extends StatefulWidget {
  const AppearanceBuilder({
    super.key,
    required this.appearance,
    required this.builder,
  });

  final Appearance appearance;
  final Widget Function(BuildContext context, MaterialAppearance look) builder;

  @override
  State<AppearanceBuilder> createState() => _AppearanceBuilderState();
}

class _AppearanceBuilderState extends State<AppearanceBuilder> {
  @override
  void initState() {
    super.initState();
    widget.appearance.addListener(_keep);
    _keep();
  }

  @override
  void didUpdateWidget(AppearanceBuilder old) {
    super.didUpdateWidget(old);
    if (old.appearance == widget.appearance) return;
    old.appearance.removeListener(_keep);
    widget.appearance.addListener(_keep);
    _keep();
  }

  @override
  void dispose() {
    widget.appearance.removeListener(_keep);
    super.dispose();
  }

  // One inside another is a part of the page, a preview, whose mode and look are not the page's.
  void _keep() {
    if (context.getElementForInheritedWidgetOfExactType<_Within>() != null) {
      return;
    }
    final appearance = widget.appearance;
    // The look of the next load: not one that is shown for a while.
    final id = appearance.lockedLook ?? appearance.choice.look;
    final looks = appearance.looks;
    final kept =
        looks.where((look) => look.id == id).firstOrNull ?? looks.first;
    keepForFirstPaint(appearance.mode, kept.id);
  }

  @override
  Widget build(BuildContext context) => _Within(
    child: ListenableBuilder(
      listenable: widget.appearance,
      builder: (context, _) =>
          widget.builder(context, MaterialAppearance._(widget.appearance)),
    ),
  );
}

/// Says that what is below is inside an [AppearanceBuilder].
class _Within extends InheritedWidget {
  const _Within({required super.child});

  @override
  bool updateShouldNotify(_Within old) => false;
}

/// What `MaterialApp` and `MaterialApp.router` take, each under its own name, but [builder], for theirs.
final class MaterialAppearance {
  MaterialAppearance._(this._appearance);

  final Appearance _appearance;

  ThemeData get theme => _appearance.look.theme(Brightness.light);
  ThemeData get darkTheme => _appearance.look.theme(Brightness.dark);
  ThemeData get highContrastTheme =>
      _appearance.look.theme(Brightness.light, highContrast: true);
  ThemeData get highContrastDarkTheme =>
      _appearance.look.theme(Brightness.dark, highContrast: true);
  ThemeMode get themeMode => _appearance.mode;

  /// The language in force, or English where Flutter has no words of its own for it: the app's words stay in it.
  Locale get locale {
    final locale = _locale(_appearance.language);
    return GlobalMaterialLocalizations.delegate.isSupported(locale)
        ? locale
        : const Locale('en');
  }

  List<Locale> get supportedLocales => {
    locale,
    for (final language in _appearance.languages)
      if (GlobalMaterialLocalizations.delegate.isSupported(_locale(language)))
        _locale(language),
  }.toList();

  Iterable<LocalizationsDelegate<dynamic>> get localizationsDelegates =>
      GlobalMaterialLocalizations.delegates;

  /// Around what the app shows: the words, and the system's marks over the look's ground. Where the app has a
  /// `ShellReachScope` in its own builder, it goes outside this one.
  Widget builder(BuildContext context, Widget? child) =>
      // Its own context, so that a scope the caller put around the answer is above what is read here.
      Builder(builder: (context) => _around(context, child));

  Widget _around(BuildContext context, Widget? child) {
    final words = _appearance.words;
    final still =
        !_appearance.fade ||
        MediaQuery.disableAnimationsOf(context) ||
        ShellReach.of(context).steering == Steering.arrows;
    // The same tree either way, so that nothing loses its State as this changes. A theme of its own cuts short the
    // fade MaterialApp draws above.
    final theme = still ? _drawn(context) : Theme.of(context);
    return Theme(
      data: theme,
      child: AnnotatedRegion<SystemUiOverlayStyle>(
        value: systemMarksOver(theme.scaffoldBackgroundColor),
        child: AppWordsScope(
          words: words,
          child: ShellWordsScope(
            words: words.shell,
            child: PlotWordsScope(
              words: words.plots,
              child: child ?? const SizedBox.shrink(),
            ),
          ),
        ),
      ),
    );
  }

  /// The theme `MaterialApp` is on its way to.
  ThemeData _drawn(BuildContext context) {
    final dark = switch (themeMode) {
      ThemeMode.light => false,
      ThemeMode.dark => true,
      ThemeMode.system =>
        MediaQuery.platformBrightnessOf(context) == Brightness.dark,
    };
    // As it is: `Theme.of` gives its text the baseline of the language's script.
    return MediaQuery.highContrastOf(context)
        ? (dark ? highContrastDarkTheme : highContrastTheme)
        : (dark ? darkTheme : theme);
  }

  static Locale _locale(String tag) {
    final parts = tag.split('-');
    String? part(bool Function(String) like) =>
        parts.skip(1).where(like).firstOrNull;
    return Locale.fromSubtags(
      languageCode: parts.first,
      scriptCode: part((p) => p.length == 4),
      countryCode: part((p) => p.length == 2 || p.length == 3),
    );
  }
}
