// The two drawings behind the sign-in page, as caney's SignInBackground paints them: the wallpaper
// and its label, in one light and one dark theme. Regenerate with
// `flutter test test/sign_in_backdrop_golden_test.dart --update-goldens`; the test font draws
// layout and colour, not letterforms, and the drawings carry no text.
import 'package:caney/sign_in.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:flutter/services.dart' show PlatformAssetBundle;
import 'package:material_ui/material_ui.dart';
import 'package:outer_office/shell/sign_in_page.dart';
import 'package:outer_office/theme/oo_backdrop.dart';
import 'package:outer_office/theme/oo_theme.dart';

const _window = Size(960, 540);

Future<void> _pump(
  WidgetTester tester,
  OoThemeId id,
  Widget Function(OoTokens tokens) scene,
) async {
  tester.view.physicalSize = _window;
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.reset);
  await tester.pumpWidget(
    MaterialApp(
      debugShowCheckedModeBanner: false,
      theme: ooTheme(id),
      home: DefaultAssetBundle(
        bundle: PlatformAssetBundle(),
        child: RepaintBoundary(child: scene(id.tokens)),
      ),
    ),
  );
  // The drawing is read from the asset bundle, then painted.
  await tester.runAsync(() => Future<void>.delayed(const Duration(seconds: 3)));
  await tester.pump();
  await tester.pump(const Duration(milliseconds: 400));
}

void main() {
  for (final id in [OoThemeId.light, OoThemeId.nightOps]) {
    final mode = id.brightness == Brightness.dark ? 'dark' : 'light';

    testWidgets('the wallpaper in the $mode theme', (tester) async {
      await _pump(tester, id, (tokens) {
        final background = signInBackground(tokens)!;
        return SignInBackdrop(
          background: background,
          brightness: id.brightness,
          base: tokens.bg,
          child: const SizedBox.expand(),
        );
      });
      await expectLater(
        find.byType(RepaintBoundary).first,
        matchesGoldenFile('goldens/sign_in_wallpaper_$mode.png'),
      );
    });

    testWidgets('the wallpaper label in the $mode theme', (tester) async {
      await _pump(tester, id, (tokens) {
        final wallpaper = tokens.backdrop!;
        return ColoredBox(
          color: tokens.bg,
          child: SizedBox.expand(
            child: OoBackdrop.label(_window, SignInPage.panelWidth, wallpaper),
          ),
        );
      });
      await expectLater(
        find.byType(RepaintBoundary).first,
        matchesGoldenFile('goldens/sign_in_wallpaper_label_$mode.png'),
      );
    });
  }
}
