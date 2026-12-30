import 'package:flutter_test/flutter_test.dart';

import 'record_editor_harness.dart';

/// The fault a person has today: a record names a provider that no Station reports at this
/// moment (the Station that has it is stopped, or none has the library). The record is opened,
/// another field is changed and the record is saved: the provider's stored settings are written
/// back as they were, not dropped for being unknown to the form.
void main() {
  // What the Stations report: others, and nothing at all (every Station stopped).
  const answers = <String, Map<String, Object?>>{
    'other providers are reported': reportedProviders,
    'no Station reports': {
      'hosts': <String>[],
      'differs': <String>[],
      'providers': <Object?>[],
    },
  };

  Future<Map<String, dynamic>> saved(
    WidgetTester tester,
    Roster roster,
    String id,
  ) async {
    await tester.tap(find.text('Save'));
    await tester.pumpAndSettle();
    return roster.records[id]!;
  }

  for (final MapEntry(key: reported, value: providers) in answers.entries) {
    group(reported, () {
      testWidgets('an Agent\'s handler settings', (tester) async {
        final roster = await openRecord(tester, 'agents', {
          'handler': 'ghost',
          'handler_settings': {'command': 'ghost-cli', 'quiet': true},
        }, providers: providers);
        await typeInto(tester, 'description', 'changed');
        expect(await saved(tester, roster, 'agents/k'), {
          'handler': 'ghost',
          'description': 'changed',
          'handler_settings': {'command': 'ghost-cli', 'quiet': true},
        });
      });

      testWidgets('a Theater\'s transport settings', (tester) async {
        final roster = await openRecord(tester, 'theaters', {
          'access': {
            'transport': {
              'provider': 'ghost',
              'config': {'port': 2200, 'user': 'u'},
            },
          },
        }, providers: providers);
        await typeInto(tester, 'workdir', '/work');
        expect(await saved(tester, roster, 'theaters/k'), {
          'workdir': '/work',
          'access': {
            'transport': {
              'provider': 'ghost',
              'config': {'port': 2200, 'user': 'u'},
            },
          },
        });
      });

      testWidgets('a secret provider\'s settings, beside its name', (
        tester,
      ) async {
        final roster = await openRecord(tester, 'secret_providers', {
          'provider': 'ghost',
          'endpoint': 'x',
          'token': '<redacted>',
        }, providers: providers);
        expect(await saved(tester, roster, 'secret_providers/k'), {
          'provider': 'ghost',
          'endpoint': 'x',
          'token': '<redacted>',
        });
      });

      testWidgets('the settings of a Pool\'s accounts', (tester) async {
        const accounts = {
          'one': {
            'provider': 'anthropic_accounts',
            'kind': 'anthropic-api-key',
            'settings': {'base_url': 'https://x', 'api_key': '<redacted>'},
          },
          'two': {
            'kind': 'ghost-kind',
            'settings': {'q': 1},
          },
        };
        final roster = await openRecord(tester, 'pools', {
          'handler': 'claude',
          'account': accounts,
        }, providers: providers);
        await typeInto(tester, 'account[two].priority', '3');
        expect(await saved(tester, roster, 'pools/k'), {
          'handler': 'claude',
          'account': {
            ...accounts,
            'two': {...accounts['two']!, 'priority': 3},
          },
        });
      });

      testWidgets('a Source\'s settings, in an entry of an Operation', (
        tester,
      ) async {
        final roster = await openRecord(tester, 'operations', {
          'sources': {
            'ghost': {'foo': 1, 'bar': 'b'},
          },
        }, providers: providers);
        await typeInto(tester, 'description', 'changed');
        expect(await saved(tester, roster, 'operations/k'), {
          'description': 'changed',
          'sources': {
            'ghost': {'foo': 1, 'bar': 'b'},
          },
        });
      });
    });
  }
}
