/// Checks for tests of an app or a widget package built on caney. Not exported by `caney.dart`.
library;

import 'package:material_ui/material_ui.dart';

import 'src/appearance/app_look.dart';
import 'src/appearance/colors.dart';
import 'src/look/look_tokens.dart';
import 'src/shell/shell_look.dart';
import 'src/shell/wash.dart' show overPicture;
import 'src/sign_in/background.dart' show contrastRatio;

export 'src/anywhere_keys/test_anywhere_keys.dart' show TestAnywhereKeys;
export 'src/appearance/first_paint_page.dart' show pageWithLookGrounds;
export 'src/files/test_clipboard.dart';
export 'src/files/test_files_io.dart'
    if (dart.library.js_interop) 'src/files/test_files_web.dart'
    show TestDesktopFiles;
export 'src/input/test_input.dart' show TestInput;
export 'src/login_start/test_login_start.dart' show TestLoginStart;
export 'src/one_app/test_one_app.dart' show TestOneApp;
export 'src/playback/test_playback.dart' show TestKeepAwake, TestNowPlaying;
export 'src/presence/test_person_here.dart' show TestPersonHere;
export 'src/shell/test_arrow_walk.dart' show ArrowWalk, walkWithArrows;
export 'src/tray/test_tray.dart' show TestTray, TestTrayMenu;
export 'src/windows/page_address.dart'
    show PageAddress, addressRouteInformationProvider;
export 'src/windows/seam.dart' show TestWindowOpening;
export 'src/windows/test_page_address.dart' show TestPageAddress;

/// The pairs of [look] below [minimum] (WCAG 2 relative luminance), one line each; empty when all pass.
///
/// The pairs: `text` and `muted` on `bg`, `surface` and `raised`; `onAccent` on `accent`; and
/// `success`, `warning` and `danger` as text on `bg` and `surface`. With the [shell]'s grounds too: `text` and `muted`
/// on `rail` and `bar`; `onSelected` and `muted` on `selected`; and `accent` as text on
/// `bg`, `surface`, `raised`, `rail`, `bar` and `selected`.
List<String> checkContrast(
  LookTokens look, {
  ShellLook? shell,
  double minimum = 4.5,
}) {
  final grounds = {
    'bg': look.bg,
    'surface': look.surface,
    'raised': look.raised,
  };
  final states = {'bg': look.bg, 'surface': look.surface};
  final lines = <String>[];
  void check(String name, Color foreground, String groundName, Color ground) {
    final ratio = contrastRatio(foreground, ground);
    if (ratio < minimum) {
      lines.add(
        '$name on $groundName: ${ratio.toStringAsFixed(2)}:1, '
        'below ${_number(minimum)}:1',
      );
    }
  }

  for (final ground in grounds.entries) {
    check('text', look.text, ground.key, ground.value);
    check('muted', look.muted, ground.key, ground.value);
  }
  check('onAccent', look.onAccent, 'accent', look.accent);
  for (final ground in states.entries) {
    check('success', look.success, ground.key, ground.value);
    check('warning', look.warning, ground.key, ground.value);
    check('danger', look.danger, ground.key, ground.value);
  }
  if (shell == null) return lines;
  final bars = {'rail': shell.rail, 'bar': shell.bar};
  final selected = Color.alphaBlend(shell.selected, shell.rail);
  for (final ground in bars.entries) {
    check('text', look.text, ground.key, ground.value);
    check('muted', look.muted, ground.key, ground.value);
  }
  check('onSelected', shell.onSelected, 'selected', selected);
  check('muted', look.muted, 'selected', selected);
  for (final ground in {...grounds, ...bars, 'selected': selected}.entries) {
    check('accent', look.accent, ground.key, ground.value);
  }
  return lines;
}

/// The colours a decoration draws as a ground: its gradient's, else its one colour; none for another kind, or
/// under a picture.
List<Color> _grounds(Decoration? decoration) => switch (decoration) {
  BoxDecoration(image: null, :final gradient?) => gradient.colors,
  BoxDecoration(image: null, :final color?) => [color],
  ShapeDecoration(image: null, :final gradient?) => gradient.colors,
  ShapeDecoration(image: null, :final color?) => [color],
  _ => const [],
};

String _number(double value) =>
    value == value.roundToDouble() ? '${value.round()}' : '$value';

/// What is wrong with [look], one line each; empty when nothing is. On each side at [minimum], and on each in high
/// contrast at 7:1: the pairs of [checkContrast] with the shell's grounds, and `accent`, `onSelected` and `muted` on a
/// selected row under the pointer. The focus colour at 3:1 on every ground, and on the accent either that or the page's
/// ground at 3:1 there (the gap a ring leaves); a focus colour the look gives not to be taken for the accent; the words
/// over a scrim over any picture; `text`, `muted` and `accent` at 4.5:1 on the dark side's bar of a `PictureFrame` over
/// any picture, which in high contrast lets none through; a white mark and a black one at 3:1 on the plate, where the look gives one; the light
/// side light, the dark one dark; and both with the same types of extensions.
List<String> checkLook(AppLook look, {double minimum = 4.5}) {
  final lines = <String>[];
  for (final side in Brightness.values.reversed) {
    for (final highContrast in const [false, true]) {
      final theme = look.theme(side, highContrast: highContrast);
      final where =
          '${look.id} ${side.name}${highContrast ? ' high contrast' : ''}: ';
      final tokens = theme.extension<LookTokens>()!;
      final shell = theme.extension<ShellLook>()!;
      final least = highContrast && minimum < 7 ? 7.0 : minimum;
      void check(String what, Color of, Color on, double least) {
        final ratio = contrastRatio(of, on);
        if (ratio < least) {
          lines.add(
            '$where$what: ${ratio.toStringAsFixed(2)}:1, below ${_number(least)}:1',
          );
        }
      }

      lines.addAll(
        checkContrast(
          tokens,
          shell: shell,
          minimum: least,
        ).map((line) => '$where$line'),
      );
      if (ThemeData.estimateBrightnessForColor(tokens.bg) != side ||
          theme.brightness != side) {
        final found = side == Brightness.dark ? 'light' : 'dark';
        lines.add('${where}the ground is $found on the ${side.name} side');
      }
      final selected = Color.alphaBlend(shell.selected, shell.rail);
      for (final MapEntry(key: name, value: ground) in {
        'bg': tokens.bg,
        'surface': tokens.surface,
        'raised': tokens.raised,
        'rail': shell.rail,
        'bar': shell.bar,
        'selected': selected,
      }.entries) {
        check('focus on $name', tokens.focus, ground, 3);
      }
      for (final colour in _grounds(shell.selectedDecoration)) {
        final ground = Color.alphaBlend(colour, shell.rail);
        for (final under in [ground, underPointer(ground, side)]) {
          check(
            'onSelected on the selected decoration',
            shell.onSelected,
            under,
            least,
          );
        }
      }
      final hovered = underPointer(selected, side);
      for (final (name, colour) in [
        ('accent', tokens.accent),
        ('onSelected', shell.onSelected),
        ('muted', tokens.muted),
      ]) {
        check(
          '$name on the selected row under the pointer',
          colour,
          hovered,
          least,
        );
      }
      if (hasOwnFocus(tokens) && lookAlike(tokens.focus, tokens.accent)) {
        lines.add('${where}focus looks like the accent');
      }
      final onAccent = contrastRatio(tokens.focus, tokens.accent);
      if (onAccent < 3 && contrastRatio(tokens.bg, tokens.accent) < 3) {
        lines.add(
          '${where}focus on accent: ${onAccent.toStringAsFixed(2)}:1, below 3:1, '
          'and the gap around it too',
        );
      }
      for (final (name, picture) in const [
        ('white', Color(0xFFFFFFFF)),
        ('black', Color(0xFF000000)),
      ]) {
        final under = Color.alphaBlend(tokens.scrim, picture);
        check(
          'onScrim on a scrim over $name',
          tokens.onScrim,
          under,
          highContrast ? 7 : 4.5,
        );
        if (side == Brightness.light || highContrast) continue;
        final bar = Color.alphaBlend(overPicture(tokens.raised), picture);
        for (final (what, colour) in [
          ('text', tokens.text),
          ('muted', tokens.muted),
          ('accent', tokens.accent),
        ]) {
          check('$what on a bar over $name', colour, bar, 4.5);
        }
      }
      // A mark is a picture, not text: 3:1, whatever is asked of the text.
      if (tokens.plate case final plate?) {
        for (final (name, mark) in const [
          ('white', Color(0xFFFFFFFF)),
          ('black', Color(0xFF000000)),
        ]) {
          final worst = [tokens.bg, tokens.surface, tokens.raised]
              .map((under) => Color.alphaBlend(plate, under))
              .reduce(
                (a, b) =>
                    contrastRatio(mark, a) <= contrastRatio(mark, b) ? a : b,
              );
          check('a $name mark on the plate', mark, worst, 3);
        }
      }
    }
  }
  Set<Object> types(Iterable<ThemeExtension<dynamic>> extensions) => {
    for (final extension in extensions) extension.type,
  };
  final light = types(look.light.extensions);
  final dark = types(look.dark.extensions);
  for (final (side, only) in [
    ('light', light.difference(dark)),
    ('dark', dark.difference(light)),
  ]) {
    for (final type in only) {
      lines.add('${look.id}: the $side side alone has $type');
    }
  }
  return lines;
}
