/// Checks for tests of an app or a widget package built on caney. Not exported by `caney.dart`.
library;

import 'package:flutter/painting.dart' show Color;

import 'src/look/look_tokens.dart';
import 'src/sign_in/background.dart' show contrastRatio;

export 'src/files/test_clipboard.dart';
export 'src/files/test_files_io.dart'
    if (dart.library.js_interop) 'src/files/test_files_web.dart'
    show TestDesktopFiles;
export 'src/input/test_input.dart' show TestInput;
export 'src/one_app/test_one_app.dart' show TestOneApp;
export 'src/presence/test_person_here.dart' show TestPersonHere;
export 'src/tray/test_tray.dart' show TestTray, TestTrayMenu;
export 'src/windows/page_address.dart'
    show PageAddress, addressRouteInformationProvider;

/// The pairs of [look] below 4.5:1 (WCAG 2 relative luminance), one line each; empty when all pass.
///
/// The pairs: `text` and `muted` on `bg`, `surface` and `raised`; `onAccent` on `accent`; and
/// `success`, `warning` and `danger` as text on `bg` and `surface`.
List<String> checkContrast(LookTokens look) {
  final grounds = {
    'bg': look.bg,
    'surface': look.surface,
    'raised': look.raised,
  };
  final states = {'bg': look.bg, 'surface': look.surface};
  final lines = <String>[];
  void check(String name, Color foreground, String groundName, Color ground) {
    final ratio = contrastRatio(foreground, ground);
    if (ratio < 4.5) {
      lines.add(
        '$name on $groundName: ${ratio.toStringAsFixed(2)}:1, below 4.5:1',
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
  return lines;
}
