import 'dart:async' show scheduleMicrotask;

import 'package:flutter/rendering.dart' show Selectable, SelectionRegistrar;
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
    final transitions = MediaQuery.disableAnimationsOf(context)
        ? _instant
        : theme.pageTransitionsTheme;
    return Theme(
      data: theme.copyWith(
        pageTransitionsTheme: PageTransitionsTheme(
          builders: {
            for (final platform in TargetPlatform.values)
              platform: _PageSelection(
                transitions.builders[platform] ??
                    const ZoomPageTransitionsBuilder(),
              ),
          },
        ),
      ),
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
  /// and a drag can cross widgets. A page takes part in it only while nothing is open over it. Text fields and the terminal keep their own selection. It
  /// sits above the Navigator, so it brings its own overlay for its handles and menu.
  static Widget _selectable(BuildContext context, Widget? child) =>
      Overlay.wrap(
        child: _OoSelectionArea(child: child ?? const SizedBox.shrink()),
      );
}

/// A page's own transitions, around a page that leaves the window's selection while a dialog,
/// a sheet or a menu is open over it: the area finds text by where it is, whatever covers it.
class _PageSelection extends PageTransitionsBuilder {
  const _PageSelection(this.inner);

  final PageTransitionsBuilder inner;

  @override
  DelegatedTransitionBuilder? get delegatedTransition =>
      inner.delegatedTransition;

  @override
  Duration get transitionDuration => inner.transitionDuration;

  @override
  Duration get reverseTransitionDuration => inner.reverseTransitionDuration;

  @override
  Widget buildTransitions<T>(
    PageRoute<T> route,
    BuildContext context,
    Animation<double> animation,
    Animation<double> secondaryAnimation,
    Widget child,
  ) => inner.buildTransitions(
    route,
    context,
    animation,
    secondaryAnimation,
    _SelectableOnTop(child: child),
  );

  @override
  bool operator ==(Object other) =>
      other is _PageSelection && other.inner == inner;

  @override
  int get hashCode => inner.hashCode;
}

/// How many menus are open that are no route of their own, such as a [MenuAnchor]'s.
final _menus = ValueNotifier<int>(0);

/// Stands among the children of a [MenuAnchor]'s menu, which is no route: while it is there,
/// the page under the menu takes no part in the window's selection.
class OoOverPage extends StatefulWidget {
  const OoOverPage({super.key});

  @override
  State<OoOverPage> createState() => _OoOverPageState();
}

class _OoOverPageState extends State<OoOverPage> {
  @override
  void initState() {
    super.initState();
    // Not while the tree is being built: those who listen rebuild.
    scheduleMicrotask(() => _menus.value++);
  }

  @override
  void dispose() {
    scheduleMicrotask(() => _menus.value--);
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => const SizedBox.shrink();
}

class _SelectableOnTop extends StatelessWidget {
  const _SelectableOnTop({required this.child});

  final Widget child;

  @override
  Widget build(BuildContext context) {
    final area = SelectionContainer.maybeOf(context);
    // The same tree either way, so that the page keeps its State.
    final onTop = ModalRoute.isCurrentOf(context) ?? true;
    return ValueListenableBuilder(
      valueListenable: _menus,
      child: child,
      builder: (context, menus, child) => SelectionRegistrarScope(
        registrar: onTop && menus == 0 && area != null
            ? area
            : const _Unselected(),
        child: child!,
      ),
    );
  }
}

/// Takes what would register with a selection area, and selects none of it.
class _Unselected implements SelectionRegistrar {
  const _Unselected();

  @override
  void add(Selectable selectable) {}

  @override
  void remove(Selectable selectable) {}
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
