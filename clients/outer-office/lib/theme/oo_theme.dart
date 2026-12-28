import 'package:caney/appearance.dart'
    show Appearance, AppearanceBuilder, MaterialAppearance;
import 'package:caney/shell.dart' show ShellWordsScope;
import 'package:material_ui/material_ui.dart';

import '../shell/oo_notices.dart';
import '../shell/oo_search.dart' show OoSearchWords;
import 'oo_looks.dart';
import 'oo_tokens.dart';

export 'oo_looks.dart';
export 'oo_tokens.dart';

/// The display face of the wordmark and section labels: Cinzel (SIL OFL 1.1), bundled in
/// `assets/fonts/`. Body text stays Roboto.
const ooDisplayFamily = 'Cinzel';

/// A section label such as "RECENT ACTIVITY": Cinzel capitals in `accent`, which reads at
/// 4.5:1 on `surface` and `raised`.
TextStyle ooSectionLabel(BuildContext context) => TextStyle(
  fontFamily: ooDisplayFamily,
  fontWeight: FontWeight.w700,
  fontSize: 13,
  letterSpacing: 2.2,
  color: OoTokens.of(context).accent,
);

/// A filled button for a destructive step: `danger` with the readable one of `bg` and
/// `text` on it.
ButtonStyle ooDangerButton(OoTokens tokens) => FilledButton.styleFrom(
  backgroundColor: tokens.danger,
  foregroundColor: ooReadableOn(tokens.danger, tokens),
  shape: RoundedRectangleBorder(
    borderRadius: BorderRadius.circular(tokens.controlRadius),
  ),
).copyWith(backgroundBuilder: (context, states, child) => child!);

final _instant = PageTransitionsTheme(
  builders: {
    for (final platform in TargetPlatform.values)
      platform: const _InstantTransitions(),
  },
);

class _InstantTransitions extends PageTransitionsBuilder {
  const _InstantTransitions();

  @override
  Duration get transitionDuration => Duration.zero;

  @override
  Widget buildTransitions<T>(
    PageRoute<T> route,
    BuildContext context,
    Animation<double> animation,
    Animation<double> secondaryAnimation,
    Widget child,
  ) => child;
}

/// A [MaterialApp] in the look and mode in force, as [appearance] has them. It shows [home], or,
/// given [routerConfig], the pages of that router.
class OoMaterialApp extends StatelessWidget {
  const OoMaterialApp({
    required this.appearance,
    required this.title,
    this.home,
    this.routerConfig,
    this.around,
    super.key,
  }) : assert((home == null) != (routerConfig == null));

  final Appearance appearance;
  final String title;
  final Widget? home;
  final RouterConfig<Object>? routerConfig;

  /// Wraps what the app shows, below its theme and above its Navigator: the place for what
  /// watches the whole window.
  final Widget Function(Widget child)? around;

  Widget _inside(BuildContext context, Widget? child) {
    final inner = _selectable(
      context,
      ShellWordsScope(
        words: OoSearchWords.instance,
        child: OoNoticeHost(
          main: around != null,
          child: child ?? const SizedBox.shrink(),
        ),
      ),
    );
    final app = around?.call(inner) ?? inner;
    final theme = Theme.of(context);
    // The same tree either way, so that nothing loses its State as the system's setting changes.
    return Theme(
      data: MediaQuery.disableAnimationsOf(context)
          ? theme.copyWith(pageTransitionsTheme: _instant)
          : theme,
      child: app,
    );
  }

  @override
  Widget build(BuildContext context) =>
      AppearanceBuilder(appearance: appearance, builder: _app);

  Widget _app(BuildContext context, MaterialAppearance look) {
    Widget builder(BuildContext context, Widget? child) => look.builder(
      context,
      Builder(builder: (context) => _inside(context, child)),
    );
    if (routerConfig case final routerConfig?) {
      return MaterialApp.router(
        title: title,
        debugShowCheckedModeBanner: false,
        theme: look.theme,
        darkTheme: look.darkTheme,
        highContrastTheme: look.highContrastTheme,
        highContrastDarkTheme: look.highContrastDarkTheme,
        themeMode: look.themeMode,
        routerConfig: routerConfig,
        builder: builder,
      );
    }
    return MaterialApp(
      title: title,
      debugShowCheckedModeBanner: false,
      theme: look.theme,
      darkTheme: look.darkTheme,
      highContrastTheme: look.highContrastTheme,
      highContrastDarkTheme: look.highContrastDarkTheme,
      themeMode: look.themeMode,
      home: home,
      builder: builder,
    );
  }

  /// One selection area per window, around every page and dialog, so any text can be copied
  /// and a drag can cross widgets. Text fields and the terminal keep their own selection. It
  /// sits above the Navigator, so it brings its own overlay for its handles and menu.
  static Widget _selectable(BuildContext context, Widget? child) =>
      Overlay.wrap(
        child: _OoSelectionArea(child: child ?? const SizedBox.shrink()),
      );
}

/// A [SelectionArea] whose focus node is skipped by focus traversal. The browser reports the
/// page's focus as soon as the engine starts, which can be after the first build and before
/// the first layout; the view then picks its first focus by reading every traversable node's
/// size, and the area's node, on a stack that has not been laid out, fails that read with
/// `RenderBox was not laid out`. A tap in the area still focuses it, so copying works.
class _OoSelectionArea extends StatefulWidget {
  const _OoSelectionArea({required this.child});

  final Widget child;

  @override
  State<_OoSelectionArea> createState() => _OoSelectionAreaState();
}

class _OoSelectionAreaState extends State<_OoSelectionArea> {
  final _focus = FocusNode(debugLabel: 'Selection area', skipTraversal: true);

  @override
  void dispose() {
    _focus.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) =>
      SelectionArea(focusNode: _focus, child: widget.child);
}
