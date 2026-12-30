import 'package:flutter_test/flutter_test.dart';
import 'package:outer_office/forms/form_model.dart';
import 'package:outer_office/roster/provider_parts.dart';
import 'package:outer_office/roster/provider_settings.dart';
import 'package:outer_office/roster/reported_providers.dart';
import 'package:outer_office/wire/vocabularies.dart';

/// A pool account as the record form declares it: a provider, a kind and the kind's settings.
Map<String, Object?> _accountSchema() => {
  'type': 'object',
  'properties': {
    'account': {
      'type': 'object',
      'additionalProperties': {
        'type': 'object',
        'properties': {
          'provider': {'type': 'string', 'format': 'provider:account_provider'},
          'kind': {'type': 'string', 'format': 'account-kind:provider'},
          'settings': {
            'type': 'object',
            'title': 'Kind settings',
            'format': 'settings-of:kind',
          },
        },
      },
    },
  },
};

ProvidersReport _report() => ProvidersReport.fromJson({
  'providers': [
    {
      'id': 'anthropic_accounts',
      'name': 'Anthropic accounts',
      'kinds': ['account_provider'],
      'hosts': ['station-a'],
      'account_kinds': [
        {
          'id': 'anthropic-api-key',
          'title': 'Anthropic API key',
          'provides': ['anthropic-api'],
          'settings': {
            'type': 'object',
            'properties': {
              'base_url': {'type': 'string', 'title': 'Address'},
              'api_key': {
                'type': 'string',
                'title': 'Key',
                'x-sensitive': true,
              },
            },
          },
        },
      ],
    },
    {
      'id': 'other_accounts',
      'name': 'Other accounts',
      'kinds': ['account_provider'],
      'hosts': ['station-a'],
      'account_kinds': [
        {
          'id': 'test-gateway',
          'title': 'Gateway',
          'settings': {
            'type': 'object',
            'properties': {
              'region': {'type': 'string'},
            },
          },
        },
      ],
    },
  ],
});

void main() {
  test('the settings of an account kind are a part named by the kind and the account provider', () {
    final parts = ProviderParts(providers: _report());
    FormPart? at(String kind, [String? provider]) {
      FormPart? answered;
      final model = ooFormModel(
        schema: _accountSchema(),
        value: {
          'account': {
            'one': {'kind': kind, 'provider': ?provider},
          },
        },
        partFor: (slot) => slot.path.endsWith('.settings')
            ? answered = parts.partFor(slot)
            : null,
      );
      addTearDown(model.dispose);
      return answered;
    }

    final anthropic = at('anthropic-api-key', 'anthropic_accounts');
    expect(anthropic, isA<FormPartReady>());
    expect(
      (anthropic! as FormPartReady).id,
      'anthropic_accounts/anthropic-api-key',
    );
    expect(
      at('anthropic-api-key', 'other_accounts'),
      isA<FormPartUnknown>(),
      reason: 'another provider does not offer the kind',
    );
    expect(
      at('claude-oauth-token'),
      isA<FormPartUnknown>(),
      reason: 'the harness\'s own kinds take none',
    );
    expect(at(''), isNull, reason: 'no kind chosen');
  });

  test('the report draws a kind\'s own fields, and another kind\'s when the kind changes', () {
    final report = _report();
    final anthropic = report.accountKind('', 'anthropic-api-key')!;
    expect(FieldSchema(anthropic.settings!).memberKeys.toSet(), {
      'base_url',
      'api_key',
    });
    final gateway = report.accountKind(null, 'test-gateway')!;
    expect(FieldSchema(gateway.settings!).memberKeys.toSet(), {'region'});
    // A named provider that does not offer the kind offers none.
    expect(report.accountKind('other_accounts', 'anthropic-api-key'), isNull);
    expect(report.accountKind('anthropic_accounts', 'test-gateway'), isNull);
    expect(report.accountKind(null, 'unknown-kind'), isNull);
  });

  test('a credential is drawn as a reference to a named secret', () {
    final kind = _report().accountKind(null, 'anthropic-api-key')!;
    final (schema, _) = credentialsAsSecrets(kind.settings!, {
      'fields': {
        'api_key': {'widget': 'password'},
        'base_url': {},
      },
    });
    final properties = schema['properties'] as Map;
    final key = properties['api_key'] as Map;
    expect(key['type'], 'object');
    expect(
      (key['properties'] as Map)['secret'],
      containsPair('format', 'record:secrets'),
    );
    expect(properties['base_url'], {'type': 'string', 'title': 'Address'});
  });

  test(
    'the kind choices are the harness\'s own kinds and every reported kind',
    () {
      final choices = accountKindChoices(_report(), 'account-kind:provider')!;
      expect(choices.open, isTrue);
      expect(
        choices.values,
        containsAll([
          ...Vocabularies.bundled.accountKinds.words,
          'anthropic-api-key',
          'test-gateway',
        ]),
      );
      expect(
        accountKindChoices(_report(), 'provider:account_provider'),
        isNull,
      );
      expect(providerChoices(_report(), 'provider:account_provider')!.values, [
        'anthropic_accounts',
        'other_accounts',
      ]);
    },
  );
}
