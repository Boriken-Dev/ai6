// The wallpaper is painted as a picture made once, so a window that changes size costs no repaint of the drawing.
import 'dart:ui' as ui;

import 'package:flutter/rendering.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:http/testing.dart';
import 'package:material_ui/material_ui.dart';
import 'package:outer_office/main.dart';
import 'package:outer_office/theme/oo_backdrop.dart';
import 'package:outer_office/theme/oo_theme.dart';

/// Lets the asset be read and the picture drawn.
Future<void> _draw(WidgetTester tester) async {
  for (var i = 0; i < 10; i++) {
    await tester.runAsync(
      () => Future<void>.delayed(const Duration(milliseconds: 20)),
    );
    await tester.pump();
  }
}

void _window(WidgetTester tester, double width, double height) =>
    tester.view.physicalSize = Size(width, height);

/// The picture painted: the one image larger than any icon.
ui.Image _picture(WidgetTester tester) => tester
    .widgetList<RawImage>(find.byType(RawImage))
    .map((widget) => widget.image)
    .nonNulls
    .singleWhere((image) => image.width > 300);

/// How often a drawing wider than the label is painted while [run] runs.
Future<int> _drawingPaints(Future<void> Function() run) async {
  var paints = 0;
  debugOnProfilePaint = (object) {
    if (object.runtimeType.toString().contains('VectorGraphic') &&
        (object as RenderBox).size.width > 300) {
      paints++;
    }
  };
  try {
    await run();
  } finally {
    debugOnProfilePaint = null;
  }
  return paints;
}

/// Ten sizes a frame apart, none larger than 800 by 600.
Future<void> _shrinkAndGrow(WidgetTester tester) async {
  for (var step = 1; step <= 10; step++) {
    _window(tester, 800 - 20.0 * (step % 4 + 1), 600 - 10.0 * (step % 3 + 1));
    await tester.pump(const Duration(milliseconds: 16));
  }
}

Future<void> _backdrop(
  WidgetTester tester, {
  OoThemeId theme = OoThemeId.nightOps,
  ThemeData? data,
}) async {
  await tester.pumpWidget(
    MaterialApp(
      theme: data ?? ooTheme(theme),
      themeAnimationDuration: Duration.zero,
      // Filled, as the Overview header's is: a loose one is only as large as its panel.
      home: const Scaffold(
        body: SizedBox.expand(child: OoBackdrop(child: Text('panel'))),
      ),
    ),
  );
  await _draw(tester);
}

void main() {
  setUp(() {
    TestWidgetsFlutterBinding.ensureInitialized();
    PaintingBinding.instance.imageCache
      ..clear()
      ..clearLiveImages();
  });

  void start(WidgetTester tester, {double width = 800, double height = 600}) {
    tester.view.devicePixelRatio = 1;
    _window(tester, width, height);
    addTearDown(tester.view.reset);
  }

  testWidgets('a backdrop does not paint the drawing again at a new size', (
    tester,
  ) async {
    start(tester);
    await _backdrop(tester);
    expect(await _drawingPaints(() => _shrinkAndGrow(tester)), 0);
    expect(_picture(tester).width, greaterThanOrEqualTo(800));
  });

  testWidgets('the sign-in page does not paint the drawing again either', (
    tester,
  ) async {
    start(tester);
    final board = MissionBoard(
      apiOrigin: Uri.parse('https://oo.example'),
      pollInterval: null,
      client: MockClient((_) async => http.Response('', 404)),
    );
    addTearDown(board.dispose);
    await tester.pumpWidget(
      OuterOfficeApp(board: board, desktopWindows: false),
    );
    await _draw(tester);
    // The flow shows its loading panel first, then the screen, whose drawings load again.
    await tester.pumpAndSettle();
    await _draw(tester);
    await tester.pumpAndSettle();
    expect(await _drawingPaints(() => _shrinkAndGrow(tester)), 0);
    expect(_picture(tester).width, greaterThanOrEqualTo(800));
  });

  testWidgets(
    'it is drawn again only for a window that outgrew it and stands still',
    (tester) async {
      start(tester);
      await _backdrop(tester);
      final first = _picture(tester).clone();
      addTearDown(first.dispose);
      // It covers the window in the drawing's own proportions, and overhangs it by whole
      // pixels on each side.
      expect((first.width, first.height), (1068, 600));

      _window(tester, 500, 400);
      await tester.pump(const Duration(seconds: 1));
      await _draw(tester);
      expect(_picture(tester).isCloneOf(first), isTrue, reason: 'smaller');

      for (var width = 1100.0; width <= 1600; width += 100) {
        _window(tester, width, 900);
        await tester.pump(const Duration(milliseconds: 100));
        await _draw(tester);
        expect(
          _picture(tester).isCloneOf(first),
          isTrue,
          reason: 'still moving at $width',
        );
      }
      await tester.pump(const Duration(milliseconds: 500));
      await _draw(tester);
      final larger = _picture(tester);
      expect((larger.width, larger.height), (1600, 900));
      expect(
        first.debugGetOpenHandleStackTraces(),
        hasLength(1),
        reason: 'the smaller one is freed: only the test still holds it',
      );
    },
  );

  testWidgets('another theme has its own, and the one before is freed', (
    tester,
  ) async {
    start(tester);
    await _backdrop(tester);
    final dark = _picture(tester).clone();
    addTearDown(dark.dispose);

    await _backdrop(tester, theme: OoThemeId.light);
    final light = _picture(tester);
    expect(light.isCloneOf(dark), isFalse);
    final (darkPixel, lightPixel) = (await tester.runAsync(() async {
      final a = await dark.toByteData();
      final b = await light.toByteData();
      return (a!.getUint32(0), b!.getUint32(0));
    }))!;
    expect(lightPixel, isNot(darkPixel));
    expect(dark.debugGetOpenHandleStackTraces(), hasLength(1));
  });

  testWidgets('a pixel density has its own, as many pixels as the window', (
    tester,
  ) async {
    start(tester);
    await _backdrop(tester);
    tester.view.devicePixelRatio = 2;
    _window(tester, 1600, 1200);
    await tester.pump();
    await _draw(tester);
    expect(_picture(tester).height, 1200);
  });

  testWidgets('its memory is bounded, however large the window', (
    tester,
  ) async {
    start(tester, width: 9000, height: 5000);
    await _backdrop(tester);
    final picture = _picture(tester);
    expect(
      picture.width * picture.height,
      lessThanOrEqualTo(5120 * 2880 + 9000),
    );
    expect(picture.width, 5120);
  });

  for (final (name, tokens) in [
    ('wallpaper off', OoThemeId.nightOps.tokens.copyWith(clearBackdrop: true)),
    ('high contrast', OoThemeId.nightOps.tokens.highContrast()),
  ]) {
    testWidgets('$name paints no picture and frees the one there was', (
      tester,
    ) async {
      start(tester);
      await _backdrop(tester);
      final before = _picture(tester).clone();
      addTearDown(before.dispose);

      await _backdrop(
        tester,
        data: ooTheme(OoThemeId.nightOps).copyWith(extensions: [tokens]),
      );
      _window(tester, 2000, 1400);
      await tester.pump(const Duration(seconds: 1));
      await _draw(tester);
      expect(find.byType(RawImage), findsNothing);
      expect(before.debugGetOpenHandleStackTraces(), hasLength(1));
    });
  }
}
