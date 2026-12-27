import 'dart:async';

import 'package:flutter/services.dart';
import 'package:flutter/widgets.dart';

/// The family of the bundled Source Code Pro (SIL OFL 1.1), which [loadCodeFont] loads. It is
/// named in no `fonts:` entry, so a browser fetches it after the first page is drawn.
const ooCodeFamily = 'OoTerminalMono';

/// The bundled weights of [ooCodeFamily].
const ooCodeFontAssets = [
  'assets/fonts/SourceCodePro-Regular.otf',
  'assets/fonts/SourceCodePro-Bold.otf',
];

/// Code, IDs, paths, commands and diffs, in every theme: the size and colour are the text's
/// around it. A browser page has no `monospace` of its own and draws that name in the
/// proportional face, so it stands here only for a desktop on which the font did not load.
const ooCode = TextStyle(
  fontFamily: ooCodeFamily,
  fontFamilyFallback: ['monospace'],
);

Future<void>? _font;
bool _fontPreloaded = false;

/// Loads the font of [ooCode] and of the terminal; text drawn before it came is laid out again.
Future<void> loadCodeFont() =>
    // A future of its own each time: a test's clock runs only those made under it.
    _fontPreloaded
    ? Future.value()
    : _font ??= () {
        final loader = FontLoader(ooCodeFamily);
        for (final asset in ooCodeFontAssets) {
          loader.addFont(rootBundle.load(asset));
        }
        // Without it the system's faces are tried, and the next terminal asks again.
        return loader.load().catchError((Object _) => _font = null);
      }();

/// For tests, which load the face before any of them: one that arrives during a test lays text
/// out again after the test's widgets are gone.
@visibleForTesting
void codeFontIsLoaded() => _fontPreloaded = true;
