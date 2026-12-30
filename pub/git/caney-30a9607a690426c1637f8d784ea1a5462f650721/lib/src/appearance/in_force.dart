import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../look/look_tokens.dart';
import 'app_look.dart';
import 'look_side.dart';

/// The look a theme was made of, carried by the theme to wherever it goes: a dialog, a menu, another window.
@immutable
final class LookInForce extends ThemeExtension<LookInForce> {
  const LookInForce(this.look, {required this.highContrast});

  final AppLook look;
  final bool highContrast;

  @override
  LookInForce copyWith() => this;

  @override
  LookInForce lerp(LookInForce? other, double t) =>
      other == null || t < .5 ? this : other;
}

/// The scene of the side a theme was made of.
@immutable
final class LookSceneOf extends ThemeExtension<LookSceneOf> {
  const LookSceneOf(this.painter, this.tokens);

  final LookScenePainter painter;
  final LookTokens tokens;

  @override
  LookSceneOf copyWith() => this;

  @override
  LookSceneOf lerp(LookSceneOf? other, double t) =>
      other == null || t < .5 ? this : other;
}

/// The system's own marks (a telephone's clock and battery) over [ground]: light ones on a dark ground, whatever the
/// mode. An app gives it to an `AnnotatedRegion` around a page whose ground differs from the look's.
SystemUiOverlayStyle systemMarksOver(Color ground) {
  final under = ThemeData.estimateBrightnessForColor(ground);
  final marks = under == Brightness.dark ? Brightness.light : Brightness.dark;
  return SystemUiOverlayStyle(
    statusBarColor: Colors.transparent,
    statusBarIconBrightness: marks,
    statusBarBrightness: under,
    systemNavigationBarIconBrightness: marks,
  );
}

/// Gives what is below another side of the look, or another look, in the same mode: caney's tokens, Flutter's theme
/// and the system's marks, and so do the dialogs and menus opened from there. Without a look in the theme above, and
/// none given, [child] is left as it is.
class LookSideOf extends StatelessWidget {
  const LookSideOf({
    super.key,
    this.look,
    this.brightness,
    required this.child,
  });

  /// Null: the look in force.
  final AppLook? look;

  /// Null: the side in force. A player stays dark in a light look with [Brightness.dark].
  final Brightness? brightness;

  final Widget child;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final inForce = theme.extension<LookInForce>();
    final wanted = look ?? inForce?.look;
    if (wanted == null) return child;
    final next = wanted.theme(
      brightness ?? theme.brightness,
      highContrast: inForce?.highContrast ?? false,
    );
    return AnnotatedRegion<SystemUiOverlayStyle>(
      value: systemMarksOver(next.scaffoldBackgroundColor),
      child: Theme(
        data: next,
        // Text and ink take the new side's colour too.
        child: Material(type: MaterialType.transparency, child: child),
      ),
    );
  }
}

/// Turns every [LookScene] below it off where [enabled] is false, for a part whose ground is something else, as a
/// picture that plays. One below cannot turn on again what one above turned off. What is below keeps its State either way.
class LookScenes extends StatelessWidget {
  const LookScenes({super.key, required this.enabled, required this.child});

  final bool enabled;
  final Widget child;

  static bool _drawnAt(BuildContext context) =>
      context.dependOnInheritedWidgetOfExactType<_Scenes>()?.enabled ?? true;

  @override
  Widget build(BuildContext context) =>
      _Scenes(enabled: enabled && _drawnAt(context), child: child);
}

class _Scenes extends InheritedWidget {
  const _Scenes({required this.enabled, required super.child});

  final bool enabled;

  @override
  bool updateShouldNotify(_Scenes old) => old.enabled != enabled;
}

/// [child] over what the look in force draws for [place], where it draws anything: under the child, taking no pointer
/// and no focus, not read out, and in a layer of its own.
class LookScene extends StatelessWidget {
  const LookScene({super.key, required this.place, required this.child});

  /// The app's name for the place, as `home` or `sheet`.
  final String place;

  final Widget child;

  @override
  Widget build(BuildContext context) {
    final scene = LookScenes._drawnAt(context)
        ? Theme.of(context).extension<LookSceneOf>()
        : null;
    // The same tree with a scene and without, so that the child keeps its State through a change of look.
    return Stack(
      fit: StackFit.passthrough,
      children: [
        Positioned.fill(
          child: scene == null
              ? const SizedBox.shrink()
              : ExcludeSemantics(
                  child: IgnorePointer(
                    child: RepaintBoundary(
                      child: CustomPaint(painter: _ScenePainter(scene, place)),
                    ),
                  ),
                ),
        ),
        child,
      ],
    );
  }
}

class _ScenePainter extends CustomPainter {
  const _ScenePainter(this.scene, this.place);

  final LookSceneOf scene;
  final String place;

  @override
  void paint(Canvas canvas, Size size) {
    canvas.clipRect(Offset.zero & size);
    scene.painter(canvas, size, place, scene.tokens);
  }

  @override
  bool shouldRepaint(_ScenePainter old) =>
      old.place != place ||
      old.scene.painter != scene.painter ||
      old.scene.tokens != scene.tokens;
}
