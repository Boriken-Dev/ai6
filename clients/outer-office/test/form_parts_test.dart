import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';

import 'record_editor_harness.dart';

/// What a person gets from a provider's settings being parts of the record's form.
void main() {
  Finder box(String path) => find.descendant(
    of: fieldAt(path),
    matching: find.byType(EditableText),
    matchRoot: true,
  );

  String text(WidgetTester tester, String path) =>
      tester.widget<EditableText>(box(path)).controller.text;

  Future<Map<String, dynamic>> save(
    WidgetTester tester,
    Roster roster,
    String id,
  ) async {
    await tester.tap(find.text('Save'));
    await tester.pumpAndSettle();
    return roster.records[id]!;
  }

  group(
    'what a person typed for each provider stays until the form closes',
    () {
      testWidgets('beside the provider\'s name', (tester) async {
        final roster = await openRecord(tester, 'secret_providers', {
          'provider': 'vault',
          'address': 'a',
        });
        await chooseIn(tester, 'provider', 'Other (other)');
        expect(box('region'), findsOneWidget);
        expect(box('address'), findsNothing);
        await typeInto(tester, 'region', 'eu');
        await chooseIn(tester, 'provider', 'Vault (vault)');
        expect(text(tester, 'address'), 'a', reason: 'what is stored');
        await typeInto(tester, 'address', 'b');
        await chooseIn(tester, 'provider', 'Other (other)');
        expect(text(tester, 'region'), 'eu', reason: 'what was typed for it');
        await chooseIn(tester, 'provider', 'Vault (vault)');
        expect(text(tester, 'address'), 'b');
        expect(await save(tester, roster, 'secret_providers/k'), {
          'provider': 'vault',
          'address': 'b',
        });
      });

      testWidgets('under the settings field', (tester) async {
        final roster = await openRecord(tester, 'theaters', {
          'access': {
            'transport': {
              'provider': 'ssh',
              'config': {'keepalive_secs': 45},
            },
          },
        });
        const keepalive = 'access.transport.config.keepalive_secs';
        const image = 'access.transport.config.image';
        await chooseIn(tester, 'access.transport.provider', 'QEMU (qemu)');
        await typeInto(tester, image, 'a.img');
        await chooseIn(tester, 'access.transport.provider', 'SSH (ssh)');
        expect(text(tester, keepalive), '45');
        await typeInto(tester, keepalive, '90');
        await chooseIn(tester, 'access.transport.provider', 'QEMU (qemu)');
        expect(text(tester, image), 'a.img');
        await chooseIn(tester, 'access.transport.provider', 'SSH (ssh)');
        expect(text(tester, keepalive), '90');
        expect(await save(tester, roster, 'theaters/k'), {
          'access': {
            'transport': {
              'provider': 'ssh',
              'config': {'keepalive_secs': 90},
            },
          },
        });
      });
    },
  );

  group('a secret the gateway holds back', () {
    const kept = {'provider': 'vault', 'address': 'a', 'token': '<redacted>'};

    testWidgets('shows as set and is never shown', (tester) async {
      final roster = await openRecord(tester, 'secret_providers', kept);
      expect(find.text('Set; type to replace it'), findsOneWidget);
      expect(find.textContaining('<redacted>'), findsNothing);
      expect(await save(tester, roster, 'secret_providers/k'), kept);
    });

    testWidgets('takes a new value', (tester) async {
      final roster = await openRecord(tester, 'secret_providers', kept);
      await typeInto(tester, 'token', 'a-new-one');
      expect(await save(tester, roster, 'secret_providers/k'), {
        ...kept,
        'token': 'a-new-one',
      });
    });

    testWidgets('can be cleared', (tester) async {
      final roster = await openRecord(tester, 'secret_providers', kept);
      await tester.ensureVisible(find.byKey(const Key('form-clear-token')));
      await tester.tap(find.byKey(const Key('form-clear-token')));
      await tester.pumpAndSettle();
      expect(find.text('Set; type to replace it'), findsNothing);
      expect(await save(tester, roster, 'secret_providers/k'), {
        'provider': 'vault',
        'address': 'a',
      });
    });

    testWidgets('can be cleared and kept after all', (tester) async {
      final roster = await openRecord(tester, 'secret_providers', kept);
      await tester.ensureVisible(find.byKey(const Key('form-clear-token')));
      await tester.tap(find.byKey(const Key('form-clear-token')));
      await tester.pumpAndSettle();
      await tester.ensureVisible(find.byKey(const Key('form-keep-token')));
      await tester.tap(find.byKey(const Key('form-keep-token')));
      await tester.pumpAndSettle();
      expect(await save(tester, roster, 'secret_providers/k'), kept);
    });

    testWidgets('inside a pool\'s account is held too', (tester) async {
      const account = {
        'account': {
          'one': {
            'provider': 'anthropic_accounts',
            'kind': 'anthropic-api-key',
            'settings': {'base_url': 'https://x', 'api_key': '<redacted>'},
          },
        },
      };
      final roster = await openRecord(tester, 'pools', account);
      expect(find.textContaining('<redacted>'), findsNothing);
      expect(await save(tester, roster, 'pools/k'), account);
    });
  });

  group('a choice no longer offered', () {
    testWidgets('is marked, stays, and is saved as it was', (tester) async {
      final roster = await openRecord(tester, 'secret_providers', {
        'provider': 'gone',
      });
      expect(find.text('gone (not offered now)'), findsWidgets);
      expect(await save(tester, roster, 'secret_providers/k'), {
        'provider': 'gone',
      });
    });
  });
}
