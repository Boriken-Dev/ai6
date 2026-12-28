// The sign-in screen over the wallpaper, as caney paints it with Outer Office's wordmark and the
// wallpaper's label, in one light and one dark theme. Regenerate with
// `flutter test test/sign_in_backdrop_golden_test.dart --update-goldens`; the test font draws
// layout and colour, not letterforms, and the drawings carry no text.
import 'package:caney/sign_in.dart';
import 'package:flutter/services.dart' show PlatformAssetBundle;
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:outer_office/shell/sign_in_page.dart';
import 'package:outer_office/theme/oo_backdrop.dart';
import 'package:outer_office/theme/oo_decor.dart';
import 'package:outer_office/theme/oo_theme.dart';

const _window = Size(1280, 720);

void main() {
  for (final id in [OoThemeId.light, OoThemeId.nightOps]) {
    final mode = id.brightness == Brightness.dark ? 'dark' : 'light';

    testWidgets('the sign-in screen over the wallpaper in the $mode theme', (
      tester,
    ) async {
      tester.view.physicalSize = _window;
      tester.view.devicePixelRatio = 1;
      addTearDown(tester.view.reset);
      final tokens = id.tokens;
      await tester.pumpWidget(
        MaterialApp(
          debugShowCheckedModeBanner: false,
          theme: ooTheme(id),
          home: DefaultAssetBundle(
            bundle: PlatformAssetBundle(),
            child: RepaintBoundary(
              child: OoWallpaperBuilder(
                tokens: tokens,
                builder: (context, wallpaper) => SignInScreen(
                  methods: const [
                    SignInMethod(SignInMethodKind.password, 'Password'),
                  ],
                  callbacks: SignInCallbacks(
                    password: (_, _) => const SignInRefused('Not here.'),
                  ),
                  brand: SignInBrand(
                    name: 'Outer Office',
                    wordmark: const OoWordmark(size: 34),
                    accent: tokens.accent,
                  ),
                  background: signInBackground(tokens, wallpaper),
                ),
              ),
            ),
          ),
        ),
      );
      // The drawings are read from the asset bundle, the wallpaper's made into a picture, then
      // both painted.
      for (var i = 0; i < 10; i++) {
        await tester.runAsync(
          () => Future<void>.delayed(const Duration(milliseconds: 100)),
        );
        await tester.pump();
      }
      await tester.pump(const Duration(milliseconds: 400));
      await expectLater(
        find.byType(RepaintBoundary).first,
        matchesGoldenFile('goldens/sign_in_page_$mode.png'),
      );
    });
  }
}
