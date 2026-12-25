import 'dart:convert';
import 'dart:io';

import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:outer_office/forms/form_host.dart';
import 'package:outer_office/main.dart';
import 'package:outer_office/roster/demo_records.dart';
import 'package:outer_office/routes/oo_record_home.dart';

final _forms = jsonDecode(
  File('assets/record_forms.json').readAsStringSync(),
) as Map<String, dynamic>;

/// The preview shows a record of each kind a form opens, so the form and the record as
/// configuration can be looked at; saving stays off.
void main() {
  test(
    'every kind a form opens has a record in the preview, one list has none',
    () {
      for (final home in OoRecordHome.values) {
        final records = demoRecords(home.kind);
        if (home.kind == demoEmptyKind) {
          expect(records, isEmpty, reason: 'the one empty list');
        } else {
          expect(records, isNotEmpty, reason: home.kind);
        }
      }
    },
  );

  test('each record opens in its own form and reads back as it is', () {
    for (final home in OoRecordHome.values) {
      final spec = _forms[home.kind] as Map<String, dynamic>;
      for (final record in demoRecords(home.kind)) {
        final model = ooFormModel(
          schema: spec['schema'] as Map<String, Object?>,
          form: spec['form'] as Map<String, Object?>?,
          value: record.definition.cast<String, Object?>(),
        );
        addTearDown(model.dispose);
        expect(
          model.value(),
          record.definition,
          reason: '${home.kind}/${record.key} is not changed by opening it',
        );
      }
    }
  });

  test('one name is very long, and one secret provider holds a secret', () {
    expect(demoLongName.length, greaterThan(60));
    expect(
      demoRecords('roles').map((record) => record.key),
      contains(demoLongName),
    );
    final provider = demoRecords('secret_providers').single;
    expect(provider.definition['client_secret'], OoFormModel.redacted);
    expect(demoProviders().find('ai6_secret', 'bitwarden')?.schema, isNotNull);
  });

  testWidgets(
    'a record opens for editing in the preview, a held secret shows as set, '
    'and the preview does not save',
    (tester) async {
      tester.view.physicalSize = const Size(1400, 1000);
      tester.view.devicePixelRatio = 1;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);
      tester.binding.platformDispatcher.defaultRouteNameTestValue =
          '/secrets?section=secret_providers';
      addTearDown(
        tester.binding.platformDispatcher.clearDefaultRouteNameTestValue,
      );
      tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(
        SystemChannels.navigation,
        (call) async => null,
      );
      addTearDown(
        () => tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(
          SystemChannels.navigation,
          null,
        ),
      );
      final board = MissionBoard(
        apiOrigin: Uri.parse('https://oo.example'),
        demo: true,
        pollInterval: null,
      );
      addTearDown(board.dispose);
      await tester.pumpWidget(
        OuterOfficeApp(board: board, desktopWindows: false),
      );
      for (var step = 0; step < 6; step++) {
        await tester.runAsync(
          () => Future<void>.delayed(const Duration(milliseconds: 100)),
        );
        await tester.pump(const Duration(milliseconds: 200));
      }
      await tester.tap(find.byTooltip('Edit $demoSecretProvider'));
      for (var step = 0; step < 6; step++) {
        await tester.runAsync(
          () => Future<void>.delayed(const Duration(milliseconds: 100)),
        );
        await tester.pump(const Duration(milliseconds: 200));
      }
      expect(find.textContaining('Client secret'), findsOneWidget);
      expect(find.text('Set; type to replace it'), findsOneWidget);
      expect(
        find.textContaining('https://vault.bitwarden.com', findRichText: true),
        findsOneWidget,
        reason: 'the help names the address as code, without backticks',
      );
      expect(find.textContaining('`', findRichText: true), findsNothing);
      expect(find.textContaining('<redacted>'), findsNothing);
      await tester.tap(find.text('Save'));
      for (var step = 0; step < 6; step++) {
        await tester.runAsync(
          () => Future<void>.delayed(const Duration(milliseconds: 100)),
        );
        await tester.pump(const Duration(milliseconds: 200));
      }
      expect(
        find.textContaining('Roster changes are unavailable in preview'),
        findsOneWidget,
      );
    },
  );
}
