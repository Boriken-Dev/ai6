import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../../look.dart';
import 'arrow_keys.dart';
import 'focus_mark.dart';

/// What a person steers a screen with.
enum Steering {
  /// A pointer, a finger or a whole keyboard.
  pointer,

  /// A remote or a pad: four arrows, OK and Back, with no pointer and no Tab.
  arrows,
}

/// From where a person sees a screen and what they steer it with: said once for an app, in a
/// [ShellReachScope].
@immutable
final class ShellReach {
  const ShellReach({
    this.steering = Steering.pointer,
    this.margin = EdgeInsets.zero,
    this.text = 1,
    this.ring = 2,
  }) : assert(text > 0),
       assert(ring >= 0);

  /// A television: arrows, a ring that is seen from across a room, and room at the edges, which some
  /// televisions cut off (5 % of 960 by 540, the size one has in logical pixels).
  const ShellReach.television()
    : this(
        steering: Steering.arrows,
        margin: const EdgeInsets.symmetric(horizontal: 48, vertical: 27),
        ring: 4,
      );

  /// What the nearest [ShellReachScope] says, else the default: a screen at arm's length, with a pointer.
  static ShellReach of(BuildContext context) =>
      context.dependOnInheritedWidgetOfExactType<_Reach>()?.reach ??
      const ShellReach();

  final Steering steering;

  /// Room at the edges of the screen, added to its safe area: grounds and pictures reach the edge, and what
  /// is read or pressed does not.
  final EdgeInsets margin;

  /// How much larger text is, beside what the person chose in the system.
  final double text;

  /// The width of the ring around what has the keyboard focus.
  final double ring;

  ShellReach copyWith({
    Steering? steering,
    EdgeInsets? margin,
    double? text,
    double? ring,
  }) => ShellReach(
    steering: steering ?? this.steering,
    margin: margin ?? this.margin,
    text: text ?? this.text,
    ring: ring ?? this.ring,
  );

  @override
  bool operator ==(Object other) =>
      other is ShellReach &&
      other.steering == steering &&
      other.margin == margin &&
      other.text == text &&
      other.ring == ring;

  @override
  int get hashCode => Object.hash(steering, margin, text, ring);
}

/// Says a [ShellReach] to everything below it. It goes above the app's `Navigator` (the app's `builder`), so
/// that dialogs, sheets and menus have it too, and once.
class ShellReachScope extends StatelessWidget {
  const ShellReachScope({super.key, required this.reach, required this.child});

  final ShellReach reach;
  final Widget child;

  @override
  Widget build(BuildContext context) {
    watchFocus();
    final media = MediaQuery.of(context);
    return _Reach(
      reach: reach,
      // The tree is the same whatever is said, so nothing below loses its state when that changes.
      child: MediaQuery(
        data: media.copyWith(
          padding: media.padding + reach.margin,
          viewPadding: media.viewPadding + reach.margin,
          textScaler: reach.text == 1
              ? media.textScaler
              : _Larger(media.textScaler, reach.text),
        ),
        child: Shortcuts(
          debugLabel: 'ShellReach',
          shortcuts: reach.steering == Steering.arrows ? _remote : const {},
          // Asked before the ones above, so that the arrows in a field stay the field's.
          child: DefaultTextEditingShortcuts(
            child: ArrowKeys(
              arrows: reach.steering == Steering.arrows,
              child: Theme(
                data: reach.steering == Steering.arrows
                    ? _ringed(context, reach.ring)
                    : Theme.of(context),
                child: child,
              ),
            ),
          ),
        ),
      ),
    );
  }
}

/// The app's theme with a ring around a button or a switch that has the focus, whose tint alone is not seen from across a room.
ThemeData _ringed(BuildContext context, double width) {
  final theme = Theme.of(context), look = LookTokens.of(context);
  final over = focusOnAccent(look);
  // Where the theme's own ring is in the focus colour and stands off the button by a gap, as around a filled one,
  // this one stands there too. Any other outline has the ring inside it.
  BorderSide? ring(Set<WidgetState> states, Color color, [BorderSide? own]) =>
      focusSide(
        states,
        color,
        width,
        strokeAlign:
            own != null &&
                own.color == look.focus &&
                own.strokeAlign > BorderSide.strokeAlignOutside
            ? own.strokeAlign
            : BorderSide.strokeAlignInside,
      );
  ButtonStyle button(ButtonStyle? style, Color color) =>
      (style ?? const ButtonStyle()).copyWith(
        side: WidgetStateProperty.resolveWith((states) {
          final own = style?.side?.resolve(states);
          return ring(states, color, own) ?? own;
        }),
      );
  final toggle = theme.switchTheme;
  return theme.copyWith(
    filledButtonTheme: FilledButtonThemeData(
      style: button(theme.filledButtonTheme.style, over),
    ),
    elevatedButtonTheme: ElevatedButtonThemeData(
      style: button(theme.elevatedButtonTheme.style, over),
    ),
    outlinedButtonTheme: OutlinedButtonThemeData(
      style: button(theme.outlinedButtonTheme.style, look.focus),
    ),
    textButtonTheme: TextButtonThemeData(
      style: button(theme.textButtonTheme.style, look.focus),
    ),
    iconButtonTheme: IconButtonThemeData(
      style: button(theme.iconButtonTheme.style, look.focus),
    ),
    switchTheme: toggle.copyWith(
      trackOutlineColor: WidgetStateProperty.resolveWith(
        (states) =>
            ring(states, over)?.color ??
            toggle.trackOutlineColor?.resolve(states),
      ),
      trackOutlineWidth: WidgetStateProperty.resolveWith(
        (states) =>
            ring(states, over)?.width ??
            toggle.trackOutlineWidth?.resolve(states),
      ),
    ),
  );
}

/// A remote's keys, where Flutter has others: in a browser its arrows scroll, and its OK presses nothing.
const _remote = <ShortcutActivator, Intent>{
  SingleActivator(LogicalKeyboardKey.arrowUp): DirectionalFocusIntent(
    TraversalDirection.up,
  ),
  SingleActivator(LogicalKeyboardKey.arrowDown): DirectionalFocusIntent(
    TraversalDirection.down,
  ),
  SingleActivator(LogicalKeyboardKey.arrowLeft): DirectionalFocusIntent(
    TraversalDirection.left,
  ),
  SingleActivator(LogicalKeyboardKey.arrowRight): DirectionalFocusIntent(
    TraversalDirection.right,
  ),
  SingleActivator(LogicalKeyboardKey.select): ActivateIntent(),
  SingleActivator(LogicalKeyboardKey.gameButtonA): ActivateIntent(),
};

/// Whether arrows are all a person has here.
bool byArrows(BuildContext context) =>
    ShellReach.of(context).steering == Steering.arrows;

/// The keys that do nothing alone.
final modifierKeys = <LogicalKeyboardKey>{
  LogicalKeyboardKey.controlLeft,
  LogicalKeyboardKey.controlRight,
  LogicalKeyboardKey.metaLeft,
  LogicalKeyboardKey.metaRight,
  LogicalKeyboardKey.altLeft,
  LogicalKeyboardKey.altRight,
  LogicalKeyboardKey.altGraph,
  LogicalKeyboardKey.shiftLeft,
  LogicalKeyboardKey.shiftRight,
  LogicalKeyboardKey.capsLock,
  LogicalKeyboardKey.fn,
};

/// Whether [key] presses what has the focus: Enter, or a remote's or a pad's own.
bool isOk(LogicalKeyboardKey key) =>
    key == LogicalKeyboardKey.enter ||
    key == LogicalKeyboardKey.numpadEnter ||
    key == LogicalKeyboardKey.select ||
    key == LogicalKeyboardKey.gameButtonA;

class _Reach extends InheritedWidget {
  const _Reach({required this.reach, required super.child});

  final ShellReach reach;

  @override
  bool updateShouldNotify(_Reach old) => old.reach != reach;
}

/// The person's own scaler, whose sizes are then [by] times as large.
final class _Larger extends TextScaler {
  const _Larger(this.own, this.by);

  final TextScaler own;
  final double by;

  @override
  double scale(double fontSize) => own.scale(fontSize) * by;

  @override
  // ignore: deprecated_member_use
  double get textScaleFactor => own.textScaleFactor * by;

  @override
  bool operator ==(Object other) =>
      other is _Larger && other.own == own && other.by == by;

  @override
  int get hashCode => Object.hash(own, by);
}
