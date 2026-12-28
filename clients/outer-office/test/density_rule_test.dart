import 'package:caney/shell.dart' show TabStrip, ToolButton;
import 'package:flutter/foundation.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:outer_office/theme/oo_theme.dart';
import 'package:outer_office/widgets/oo_data_table.dart';

import 'looks.dart';

/// One rule: the person's row density is caney's `LookTokens.density`, and so the height of
/// tab strips, tool buttons, panel bars, rail entries and rows alike.
void main() {
  tearDown(() {
    OoTablePreferences.density.value = OoDensity.comfortable;
    debugDefaultTargetPlatformOverride = null;
  });

  Future<(double, double)> measures(
    WidgetTester tester,
    OoDensity density,
    TargetPlatform platform,
  ) async {
    debugDefaultTargetPlatformOverride = platform;
    OoTablePreferences.density.value = density;
    late double strip, button;
    await tester.pumpWidget(
      OoMaterialApp(
        appearance: ooAppearance(OoSide.officeLight, wallpaper: false),
        title: 't',
        home: Builder(
          builder: (context) {
            strip = TabStrip.heightOf(context);
            button = ToolButton.sizeOf(context);
            return const SizedBox();
          },
        ),
      ),
    );
    debugDefaultTargetPlatformOverride = null;
    return (strip, button);
  }

  testWidgets('comfortable is a finger\'s height on every device', (
    tester,
  ) async {
    final pointer = await measures(
      tester,
      OoDensity.comfortable,
      TargetPlatform.windows,
    );
    final finger = await measures(
      tester,
      OoDensity.comfortable,
      TargetPlatform.android,
    );
    expect(pointer, (44.0, 40.0));
    expect(finger, pointer);
  });

  testWidgets('compact is caney\'s own: tight for a pointer, a finger\'s '
      'height on a touch screen', (tester) async {
    final pointer = await measures(
      tester,
      OoDensity.compact,
      TargetPlatform.windows,
    );
    final finger = await measures(
      tester,
      OoDensity.compact,
      TargetPlatform.android,
    );
    expect(pointer, (35.0, 28.0));
    expect(finger, (44.0, 40.0), reason: 'never below a finger on a screen');
  });

  testWidgets('choosing a density changes the open app at once', (
    tester,
  ) async {
    debugDefaultTargetPlatformOverride = TargetPlatform.windows;
    late double strip;
    Widget app() => OoMaterialApp(
      appearance: ooAppearance(OoSide.officeLight, wallpaper: false),
      title: 't',
      home: Builder(
        builder: (context) {
          strip = TabStrip.heightOf(context);
          return const SizedBox();
        },
      ),
    );
    await tester.pumpWidget(app());
    expect(strip, 44);
    await OoTablePreferences.choose(OoDensity.compact);
    await tester.pumpAndSettle();
    expect(strip, 35);
    debugDefaultTargetPlatformOverride = null;
  });
}
