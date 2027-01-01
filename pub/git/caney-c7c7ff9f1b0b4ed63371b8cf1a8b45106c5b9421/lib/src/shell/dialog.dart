import 'dart:async';
import 'dart:math' as math;

import 'package:flutter/foundation.dart' show kIsWeb;
import 'package:flutter/rendering.dart' show RenderSemanticsAnnotations;
import 'package:flutter/semantics.dart' show SemanticsProperties, SemanticsRole;
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../../look.dart';
import 'arrow_keys.dart';
import 'back_handler.dart';
import 'edges.dart';
import 'first_focus.dart';
import 'held_keys.dart';
import 'menu_back.dart';
import 'selectable_text_area.dart';
import 'shell_words.dart';
import 'tool_button.dart' show compactnessOf;

/// What asks a dialog to close, other than the app itself.
enum ShellDismissal {
  /// A press on the ground around it.
  outside,

  /// The Escape key, when nothing in the dialog took it.
  escape,

  /// Back: the key, the gesture, the browser's button.
  back,

  /// The sheet pulled down, or its handle pressed.
  drag,
}

/// Shows a dialog in the middle of the window, or a sheet at the bottom of one narrower than [sheetBelow],
/// changing between the two with the window while [builder]'s widget keeps its state. Completes with what
/// `Navigator.pop` was given, or null.
///
/// It opens in the window of [context]: a panel out in a window has it there. [builder] gives a
/// [ShellDialog], or content of its own; it sees the theme and the [ShellWords] of [context].
///
/// [dismissible] is asked before a dismissal, with what caused it; false leaves the dialog open. It may show
/// a dialog of its own first ("Discard?"), answer false, and pop this one later. Null: always. The app's own
/// `Navigator.pop` is not asked about.
///
/// [label] is what a screen reader calls it; a [ShellDialog] says its title.
///
/// The words of the dialog can be selected and copied, but not its actions; [selectableText] false for none.
///
/// While it is the top route it keeps the focus: what takes it on a page below gives it back at once, and has
/// it when the dialog closes.
///
/// A key that is down as the dialog opens or closes does not repeat until it is let go, so that one held key
/// opens one dialog. A button that removes or opens something goes in a `HeldBack`.
Future<T?> showShellDialog<T>(
  BuildContext context, {
  required WidgetBuilder builder,
  double maxWidth = 560,
  double sheetBelow = 600,
  bool Function(ShellDismissal cause)? dismissible,
  String? label,
  bool selectableText = true,
}) {
  final navigator = Navigator.of(context, rootNavigator: true);
  final words = ShellWords.of(context);
  spendHeldKeys();
  return navigator.push(
    _ShellDialogRoute<T>(
      builder: (_) => PartText(
        selectable: selectableText,
        child: Builder(builder: builder),
      ),
      maxWidth: maxWidth,
      sheetBelow: sheetBelow,
      dismissible: dismissible,
      label: label,
      words: words,
      themes: InheritedTheme.capture(from: context, to: navigator.context),
      still: MediaQuery.maybeDisableAnimationsOf(context) ?? false,
    ),
  );
}

class _ShellDialogRoute<T> extends PopupRoute<T> {
  _ShellDialogRoute({
    required this.builder,
    required this.maxWidth,
    required this.sheetBelow,
    required this.dismissible,
    required this.label,
    required this.words,
    required this.themes,
    required this.still,
  }) : super(requestFocus: true);

  final WidgetBuilder builder;
  final double maxWidth, sheetBelow;
  final bool Function(ShellDismissal cause)? dismissible;
  final String? label;
  final ShellWords words;
  final CapturedThemes themes;
  final bool still;

  /// The scope of what the dialog holds, while it is built.
  FocusScopeNode? _scope;

  /// The focus was taken back since the last frame.
  bool _tookBack = false;

  /// The field the focus is coming back to, and the selection it had.
  (FocusNode, TextSelection)? _selection;

  @override
  void install() {
    super.install();
    FocusManager.instance.addListener(_focusMoved);
  }

  @override
  void dispose() {
    FocusManager.instance.removeListener(_focusMoved);
    super.dispose();
  }

  // A page below still takes the focus by an `autofocus` built late, a route put there or a `requestFocus`. It is
  // taken back at once, and that page's scope goes on remembering what had it, for when the dialog closes.
  void _focusMoved() {
    final scope = _scope;
    final now = FocusManager.instance.primaryFocus;
    if (scope == null || now == null) return;
    if (now == scope || now.ancestors.contains(scope)) {
      if (_selection case (final node, final selection) when node == now) {
        fieldOf(now)?.widget.controller.selection = selection;
      }
      _selection = null;
      return;
    }
    // Once a frame: what asks again as it loses the focus is left with it, as neither side would ever give way.
    if (!isCurrent || _tookBack || !_isBelow(now)) return;
    _tookBack = true;
    _takeBack(scope);
    WidgetsBinding.instance
      ..addPostFrameCallback((_) => _tookBack = false)
      ..ensureVisualUpdate();
  }

  /// Whether [node] is on another route of this navigator, or on a page of a navigator within one.
  bool _isBelow(FocusNode node) {
    final at = node.context;
    final owner = navigator;
    if (at == null || !at.mounted || owner == null) return false;
    // What is in a view anchored in a page is not on that page.
    View? view(BuildContext context) =>
        context.findAncestorWidgetOfExactType<View>();
    if (view(at)?.view != view(owner.context)?.view) return false;
    var route = ModalRoute.of(at);
    while (route != null && route.navigator != owner) {
      final around = route.navigator?.context;
      route = around == null ? null : ModalRoute.of(around);
    }
    return route != null && route != this;
  }

  void _takeBack(FocusScopeNode scope) {
    final to = lastIn(scope);
    // A field selects all of its text as the focus comes to it, on a desktop and in a browser.
    final had = fieldOf(to)?.textEditingValue.selection;
    if (had != null && had.isValid) _selection = (to!, had);
    final keys = ArrowKeys.of(scope.context!);
    // Where arrows steer, what rested goes on resting: a field asks for no keyboard.
    if (to != null && to.canRequestFocus && (keys?.rested(to) ?? false)) {
      keys!.rest(to);
    } else {
      scope.requestFocus();
    }
  }

  @override
  void didComplete(T? result) {
    spendHeldKeys();
    super.didComplete(result);
  }

  @override
  Color get barrierColor => Colors.black54;

  // The framework's own dismissal does not say what asked: the barrier, Escape and back are answered here.
  @override
  bool get barrierDismissible => false;

  @override
  String get barrierLabel => words.closeDialog;

  @override
  Duration get transitionDuration =>
      still ? Duration.zero : const Duration(milliseconds: 200);

  void dismiss(ShellDismissal cause) {
    if (!isCurrent || !(dismissible?.call(cause) ?? true)) return;
    if (isCurrent) navigator?.pop();
  }

  @override
  Widget buildModalBarrier() => AnimatedModalBarrier(
    color: animation!.drive(
      ColorTween(begin: barrierColor.withValues(alpha: 0), end: barrierColor),
    ),
    semanticsLabel: barrierLabel,
    barrierSemanticsDismissible: true,
    onDismiss: () => dismiss(ShellDismissal.outside),
  );

  @override
  Widget buildPage(BuildContext context, Animation<double> _, _) =>
      PopScope<Object?>(
        // Held only where it asks: a plain one is popped as any dialog is.
        canPop: dismissible == null,
        onPopInvokedWithResult: (popped, _) {
          // Told of a refusal that is another's, a plain one stays; a step back in it goes first.
          if (!popped &&
              dismissible != null &&
              !menuTakesBack(context) &&
              !stepTakesBack(this)) {
            dismiss(ShellDismissal.back);
          }
        },
        child: CallbackShortcuts(
          bindings: {
            const SingleActivator(LogicalKeyboardKey.escape): () =>
                dismiss(ShellDismissal.escape),
          },
          // Escape comes from the focus, which is in here from the start.
          child: FocusScope(
            autofocus: true,
            child: themes.wrap(
              _Place(
                route: this,
                content: Builder(builder: builder),
              ),
            ),
          ),
        ),
      );

  @override
  Widget buildTransitions(_, _, _, Widget child) => child;
}

/// Where the dialog is: in the middle, or along the bottom.
class _Place extends StatefulWidget {
  const _Place({required this.route, required this.content});

  final _ShellDialogRoute<Object?> route;
  final Widget content;

  @override
  State<_Place> createState() => _PlaceState();
}

class _PlaceState extends State<_Place> with SingleTickerProviderStateMixin {
  final _content = GlobalKey();

  /// How far the sheet is pulled down, in its own height.
  late final _pulled = AnimationController(vsync: this);

  late final _shown = CurvedAnimation(
    parent: widget.route.animation!,
    curve: Curves.easeOutCubic,
    reverseCurve: Curves.easeInCubic,
  );

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    widget.route._scope = FocusScope.of(context, createDependency: false);
  }

  @override
  void dispose() {
    widget.route._scope = null;
    _shown.dispose();
    _pulled.dispose();
    super.dispose();
  }

  /// The title of the [ShellDialog] in it, which a browser takes for the name of a dialog only from the dialog itself.
  /// VoiceOver goes to the title by its own mark, so there it stays without.
  String? _title;

  /// Called as the content is built: what a screen reader is told comes after, in the same frame.
  void _call(String title) {
    if (title == _title) return;
    _title = title;
    (_content.currentContext?.findRenderObject() as RenderSemanticsAnnotations?)
            ?.properties =
        _said;
  }

  SemanticsProperties get _said {
    final apple =
        !kIsWeb &&
        switch (Theme.of(context).platform) {
          TargetPlatform.iOS || TargetPlatform.macOS => true,
          _ => false,
        };
    final label = widget.route.label ?? (apple ? null : _title);
    return SemanticsProperties(
      role: SemanticsRole.dialog,
      scopesRoute: true,
      namesRoute: label != null,
      label: label,
      textDirection: Directionality.of(context),
    );
  }

  double get _height => math.max(1, _content.currentContext?.size?.height ?? 1);

  void _pull(DragUpdateDetails drag) =>
      _pulled.value += drag.primaryDelta! / _height;

  void _letGo(DragEndDetails drag) {
    if (_pulled.value > .3 || drag.primaryVelocity! > 700) {
      widget.route.dismiss(ShellDismissal.drag);
    }
    // Left open, it goes back up, under a question of the app's too.
    if (widget.route.isActive) _back();
  }

  void _back() => _pulled.animateTo(
    0,
    duration: const Duration(milliseconds: 150),
    curve: Curves.easeOut,
  );

  @override
  Widget build(BuildContext context) {
    final route = widget.route;
    final look = LookTokens.of(context);
    final media = MediaQuery.of(context);
    final sheet = media.size.width < route.sheetBelow;
    final keyboard = media.viewInsets.bottom;
    final corner = Radius.circular(look.radius + 4);
    final edge = media.size.height < 480 ? 12.0 : 24.0;
    final dialog = Semantics.fromProperties(
      key: _content,
      properties: _said,
      container: true,
      explicitChildNodes: true,
      child: Material(
        color: look.raised,
        elevation: 6,
        clipBehavior: Clip.antiAlias,
        shape: RoundedRectangleBorder(
          side: BorderSide(color: look.border),
          borderRadius: sheet
              ? BorderRadius.vertical(top: corner)
              : BorderRadius.all(corner),
        ),
        child: _Sheet(
          state: sheet ? this : null,
          child: SafeArea(
            top: false,
            left: sheet,
            right: sheet,
            bottom: sheet && keyboard == 0,
            // Kept clear of here: a list tile or a list in it would do so once more.
            child: MediaQuery.removePadding(
              context: context,
              removeLeft: true,
              removeTop: true,
              removeRight: true,
              removeBottom: true,
              child: widget.content,
            ),
          ),
        ),
      ),
    );
    // The room the keyboard and the window's edges leave.
    return Padding(
      padding: sheet
          ? EdgeInsets.only(top: media.padding.top + 24, bottom: keyboard)
          : media.padding.copyWith(
                  bottom: math.max(media.padding.bottom, keyboard),
                ) +
                EdgeInsets.all(edge),
      child: Align(
        alignment: sheet ? Alignment.bottomCenter : Alignment.center,
        child: ConstrainedBox(
          constraints: BoxConstraints(
            maxWidth: sheet ? double.infinity : route.maxWidth,
            minWidth: sheet ? double.infinity : 0,
          ),
          child: AnimatedBuilder(
            animation: Listenable.merge([_shown, _pulled]),
            child: dialog,
            builder: (context, child) => Opacity(
              opacity: sheet ? 1 : _shown.value,
              child: FractionalTranslation(
                translation: Offset(
                  0,
                  sheet ? 1 - _shown.value + _pulled.value : 0,
                ),
                child: child,
              ),
            ),
          ),
        ),
      ),
    );
  }
}

/// Tells a [ShellDialog] the sheet it is in, or null in the middle of the window.
class _Sheet extends InheritedWidget {
  const _Sheet({required this.state, required super.child});

  final _PlaceState? state;

  static _PlaceState? of(BuildContext context) =>
      context.dependOnInheritedWidgetOfExactType<_Sheet>()?.state;

  @override
  bool updateShouldNotify(_Sheet old) => state != old.state;
}

/// A dialog's content for [showShellDialog]: a title, a body that scrolls, and the actions, in view however
/// long the body is.
///
/// To follow something that changes while it is open, build it again: put a `ListenableBuilder` around it in
/// the dialog's builder.
///
/// Where arrows steer a control in it has the focus as it opens, a field with no keyboard until OK: it has a
/// `FirstFocus` of its own. A dialog that removes something gives the button that keeps it `autofocus`.
class ShellDialog extends StatelessWidget {
  const ShellDialog({
    super.key,
    required this.title,
    required this.body,
    this.leading,
    this.actions = const [],
    this.scrolls = true,
  });

  final String title;

  /// Before the title: an icon.
  final Widget? leading;
  final Widget body;

  /// At the end, the main one last; where they do not fit beside each other, on lines of their own with the
  /// main one first.
  final List<Widget> actions;

  /// Whether the dialog scrolls [body]. False for one that scrolls itself (a list): it gets the height
  /// that is left.
  final bool scrolls;

  @override
  Widget build(BuildContext context) {
    context.findAncestorStateOfType<_PlaceState>()?._call(title);
    final sheet = _Sheet.of(context);
    final look = LookTokens.of(context);
    final head = Padding(
      // A body that scrolls has the rest of the space above it in its own part, where a field's label reaches over its edge.
      padding: EdgeInsets.fromLTRB(
        20,
        sheet == null ? 20 : 4,
        20,
        scrolls ? 4 : 12,
      ),
      child: Row(
        children: [
          if (leading case final leading?) ...[
            ExcludeSemantics(child: leading),
            const SizedBox(width: 12),
          ],
          Expanded(
            child: Semantics(
              container: true,
              header: true,
              namesRoute: true,
              child: Text(
                title,
                style: compactnessOf(context) > .5
                    ? Theme.of(context).textTheme.titleMedium
                    : Theme.of(context).textTheme.titleLarge,
              ),
            ),
          ),
        ],
      ),
    );
    const sides = EdgeInsets.symmetric(horizontal: 20);
    return FirstFocus(
      child: LayoutBuilder(
        builder: (context, box) {
          // In a very low window the title and the actions give way too, each scrolling in its part.
          BoxConstraints part(double share) =>
              BoxConstraints(maxHeight: box.maxHeight * share);
          return Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              GestureDetector(
                behavior: HitTestBehavior.opaque,
                excludeFromSemantics: true,
                onVerticalDragUpdate: sheet?._pull,
                onVerticalDragEnd: sheet?._letGo,
                onVerticalDragCancel: sheet?._back,
                child: Column(
                  mainAxisSize: MainAxisSize.min,
                  children: [
                    if (sheet != null) _Handle(sheet: sheet),
                    ConstrainedBox(
                      constraints: part(.35),
                      child: SingleChildScrollView(primary: false, child: head),
                    ),
                  ],
                ),
              ),
              // Tab goes by places on the page, and a field scrolled out of sight has one below the actions.
              Flexible(
                child: FocusTraversalGroup(
                  child: scrolls
                      ? _MoreLines(
                          child: SingleChildScrollView(
                            primary: false,
                            padding:
                                sides +
                                const EdgeInsets.only(top: 8, bottom: 16),
                            child: DefaultTextStyle.merge(
                              style: Theme.of(context).textTheme.bodyMedium
                                  ?.copyWith(color: look.text),
                              child: body,
                            ),
                          ),
                        )
                      : body,
                ),
              ),
              if (actions.isNotEmpty)
                ConstrainedBox(
                  constraints: part(.4),
                  child: FocusTraversalGroup(
                    child: SingleChildScrollView(
                      primary: false,
                      padding:
                          sides + const EdgeInsets.only(top: 4, bottom: 16),
                      child: SelectionContainer.disabled(
                        child: OverflowBar(
                          alignment: MainAxisAlignment.end,
                          overflowAlignment: OverflowBarAlignment.end,
                          spacing: 8,
                          // On lines of their own the main one is first, in view in a low window too.
                          overflowDirection: VerticalDirection.up,
                          overflowSpacing: 4,
                          children: actions,
                        ),
                      ),
                    ),
                  ),
                ),
            ],
          );
        },
      ),
    );
  }
}

/// A line at the edge of what scrolls in [child] where it goes on past it.
class _MoreLines extends StatefulWidget {
  const _MoreLines({required this.child});

  final Widget child;

  @override
  State<_MoreLines> createState() => _MoreLinesState();
}

class _MoreLinesState extends State<_MoreLines> {
  var _above = false, _below = false;

  bool _see(ScrollMetrics now, int depth) {
    if (depth != 0 || now.axis != Axis.vertical) return false;
    final above = now.extentBefore > .5, below = now.extentAfter > .5;
    if (above != _above || below != _below) {
      setState(() {
        _above = above;
        _below = below;
      });
    }
    return false;
  }

  @override
  Widget build(BuildContext context) {
    final color = LookTokens.of(context).border;
    Widget line(String key, {double? top, double? bottom}) => Positioned(
      key: ValueKey(key),
      left: 0,
      right: 0,
      top: top,
      bottom: bottom,
      height: 1,
      child: IgnorePointer(child: ColoredBox(color: color)),
    );
    return NotificationListener<ScrollMetricsNotification>(
      onNotification: (now) => _see(now.metrics, now.depth),
      child: NotificationListener<ScrollUpdateNotification>(
        onNotification: (now) => _see(now.metrics, now.depth),
        child: Stack(
          children: [
            widget.child,
            if (_above) line('more above', top: 0),
            if (_below) line('more below', bottom: 0),
          ],
        ),
      ),
    );
  }
}

class _Handle extends StatelessWidget {
  const _Handle({required this.sheet});

  final _PlaceState sheet;

  @override
  Widget build(BuildContext context) => Semantics(
    container: true,
    button: true,
    label: ShellWords.of(context).closeDialog,
    onTap: () => sheet.widget.route.dismiss(ShellDismissal.drag),
    child: SizedBox(
      height: 20,
      child: Center(
        child: DecoratedBox(
          decoration: BoxDecoration(
            color: Theme.of(context).colorScheme.outline,
            borderRadius: BorderRadius.circular(2),
          ),
          child: const SizedBox(width: 32, height: 4),
        ),
      ),
    ),
  );
}
