import 'dart:convert';

import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:outer_office/roster/record_text.dart';

import 'record_editor_harness.dart';

const _typed = 'typed-secret-value';
const _held = '<redacted>';

/// Presses Save, and the review's own Save when the editor shows what changes first.
Future<void> _save(WidgetTester tester) async {
  await tester.ensureVisible(find.text('Save').last);
  await tester.tap(find.text('Save').last);
  await tester.pumpAndSettle();
}

/// Opens what stands behind the Sources' More settings, where there is one.
Future<void> _more(WidgetTester tester) async {
  final button = find.byKey(const Key('form-more-sources-false'));
  if (button.evaluate().isEmpty) return;
  await tester.ensureVisible(button);
  await tester.tap(button);
  await tester.pumpAndSettle();
}

/// Every text on the screen, a field's own included.
String _screen(WidgetTester tester) => [
  for (final text in tester.widgetList<Text>(find.byType(Text)))
    text.data ?? text.textSpan?.toPlainText() ?? '',
  for (final text in tester.widgetList<SelectableText>(
    find.byType(SelectableText),
  ))
    text.data ?? text.textSpan?.toPlainText() ?? '',
].join('\n');

void main() {
  /// Where a record keeps a provider's settings: beside its name, under a field, in a map's entry.
  final records = <String, (String, Map<String, Object?>, String)>{
    'a secret provider': (
      'secret_providers',
      {'provider': 'vault', 'address': 'a', 'token': _held},
      'token',
    ),
    'a Source in a map\'s entry': (
      'operations',
      {
        'sources': {
          'my repo': {'provider': 'forge', 'repo': 'a/b', 'token': _held},
        },
      },
      'sources[my repo].token',
    ),
  };

  final providers = {
    ...reportedProviders,
    'providers': [
      ...reportedProviders['providers']! as List,
      {
        'id': 'forge',
        'name': 'Forge',
        'kinds': ['ai6_source'],
        'hosts': ['station-a'],
        'schema': {
          'type': 'object',
          'properties': {
            'repo': {'type': 'string', 'title': 'Repository'},
            'token': {'type': 'string', 'title': 'Token', 'x-sensitive': true},
          },
        },
      },
    ],
  };

  Object? at(Map<String, Object?> record, String path) {
    Object? value = record;
    for (final step in path.split(RegExp(r'[.\[\]"]+'))) {
      if (step.isEmpty) continue;
      value = (value as Map?)?[step];
    }
    return value;
  }

  for (final MapEntry(key: name, value: (kind, stored, secret))
      in records.entries) {
    group(name, () {
      testWidgets('a held secret stays as it is, is replaced by what is typed, '
          'and goes when it is cleared', (tester) async {
        final roster = await openRecord(
          tester,
          kind,
          stored,
          providers: providers,
        );
        await _save(tester);
        expect(at(roster.records['$kind/k']!, secret), _held);

        final typed = await openRecord(
          tester,
          kind,
          stored,
          providers: providers,
        );
        await _more(tester);
        await typeInto(tester, secret, _typed);
        await _save(tester);
        expect(at(typed.records['$kind/k']!, secret), _typed);

        final cleared = await openRecord(
          tester,
          kind,
          stored,
          providers: providers,
        );
        await _more(tester);
        final clear = find.byKey(Key('form-clear-$secret'));
        await tester.ensureVisible(clear);
        await tester.tap(clear);
        await tester.pumpAndSettle();
        await _save(tester);
        expect(at(cleared.records['$kind/k']!, secret), isNull);
      });

      testWidgets('a typed secret is in no review and no configuration text', (
        tester,
      ) async {
        await openRecord(tester, kind, stored, providers: providers);
        await _more(tester);
        await typeInto(tester, secret, _typed);
        final copied = <String>[];
        tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(
          SystemChannels.platform,
          (call) async {
            if (call.method == 'Clipboard.setData') {
              copied.add(jsonEncode(call.arguments));
            }
            return null;
          },
        );
        addTearDown(
          () => tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(
            SystemChannels.platform,
            null,
          ),
        );
        void unseen(String where) =>
            expect(_screen(tester), isNot(contains(_typed)), reason: where);
        await tester.ensureVisible(find.textContaining('Review changes'));
        await tester.tap(find.textContaining('Review changes'));
        await tester.pumpAndSettle();
        expect(_screen(tester), contains('token'), reason: 'the review');
        unseen('the review');
        // In the review, then in the dialog of its own.
        for (final where in [0, 1]) {
          final open = find.text('As configuration').at(where);
          await tester.ensureVisible(open);
          await tester.tap(open);
          await tester.pumpAndSettle();
          expect(
            _screen(tester),
            contains(RegExp('provider = "(vault|forge)"')),
            reason: 'the rest of the record is there',
          );
          unseen('configuration $where');
          for (final format in RecordTextFormat.values) {
            final choice = find.text(format.label).hitTestable();
            if (choice.evaluate().isEmpty) continue;
            await tester.tap(choice.last);
            await tester.pumpAndSettle();
            unseen('$where as ${format.label}');
          }
          final copy = find.byTooltip('Copy').hitTestable();
          if (copy.evaluate().isNotEmpty) await tester.tap(copy.last);
          await tester.pumpAndSettle();
        }
        expect(copied.join(), isNot(contains(_typed)));
      });
    });
  }

  testWidgets('no secret goes with a change of provider, after a refused save '
      'and a second one either', (tester) async {
    const kind = 'secret_providers';
    final roster = await openRecord(tester, kind, {
      'provider': 'vault',
      'address': 'a',
      'token': _held,
    });
    await typeInto(tester, 'token', _typed);
    roster.refuseNext = true;
    await _save(tester);
    expect(roster.records['$kind/k']!['token'], _held, reason: 'refused');
    await chooseIn(tester, 'provider', 'Other (other)');
    expect(_screen(tester), isNot(contains(_typed)));
    roster.refuseNext = true;
    await _save(tester);
    await _save(tester);
    expect(roster.records['$kind/k'], {'provider': 'other'});
  });

  testWidgets(
    'a placeholder of one provider is not sent as another\'s secret',
    (tester) async {
      const kind = 'secret_providers';
      final roster = await openRecord(tester, kind, {
        'provider': 'vault',
        'token': _held,
      });
      await chooseIn(tester, 'provider', 'Other (other)');
      await typeInto(tester, 'region', 'eu');
      await _save(tester);
      expect(roster.records['$kind/k'], {'provider': 'other', 'region': 'eu'});
    },
  );
}
