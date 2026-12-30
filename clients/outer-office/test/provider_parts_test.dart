import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:outer_office/forms/form_model.dart';
import 'package:outer_office/roster/provider_parts.dart';
import 'package:outer_office/roster/reported_providers.dart';

/// A record that names a secret provider and holds its settings beside the name (`flat`) or under
/// a field of their own.
Map<String, Object?> _record({required bool flat}) => {
  'type': 'object',
  'properties': {
    'provider': {'type': 'string', 'format': 'provider:ai6_secret'},
    'settings': {
      'type': 'object',
      'additionalProperties': {},
      'format': flat ? 'flat-settings-of:provider' : 'settings-of:provider',
    },
  },
};

Map<String, Object?> _provider(String id, String other) => {
  'id': id,
  'kinds': ['ai6_secret'],
  'schema': {
    'type': 'object',
    'properties': {
      other: {'type': 'string'},
      'token': {'type': 'string', 'x-sensitive': true},
    },
  },
};

ProvidersReport _report() => ProvidersReport.fromJson({
  'providers': [
    _provider('vault', 'address'),
    _provider('other', 'region'),
    {
      'id': 'plain',
      'kinds': ['ai6_secret'],
    },
  ],
});

OoFormModel _model(
  Map<String, Object?> stored, {
  required bool flat,
  ProvidersReport? providers,
  bool reported = true,
}) {
  final parts = ProviderParts(
    providers: reported ? (providers ?? _report()) : null,
    stored: stored,
  );
  final model = ooFormModel(
    schema: _record(flat: flat),
    value: stored,
    partFor: parts.partFor,
  );
  addTearDown(model.dispose);
  return model;
}

void main() {
  test(
    'a provider of Guácara is offered where one of AI6 is, once and by its ID',
    () {
      final report = ProvidersReport.fromJson({
        'providers': [
          _provider('vault', 'address'),
          {
            'id': 'bitwarden',
            'kinds': ['guacara_secrets'],
          },
          {
            'id': 'both',
            'kinds': ['ai6_secret', 'guacara_secrets'],
          },
          {
            'id': 'site',
            'kinds': ['ai6_source'],
          },
        ],
      });
      List<String> ids(String kind) => [
        for (final provider in report.serving(kind)) provider.id,
      ];
      expect(ids('ai6_secret'), ['bitwarden', 'both', 'vault']);
      // It is no provider of any other kind.
      expect(ids('ai6_source'), ['site']);
      expect(report.find('ai6_secret', 'bitwarden')?.id, 'bitwarden');
      expect(report.find('ai6_secret', 'site'), isNull);
    },
  );

  for (final flat in [true, false]) {
    final where = flat ? 'beside its name' : 'under its own field';
    Map<String, Object?> stored(String provider, Map<String, Object?> own) =>
        flat
        ? {'provider': provider, ...own}
        : {'provider': provider, 'settings': own};

    group('settings $where', () {
      test('no provider chosen has no part, and a provider chosen has one', () {
        final model = _model({}, flat: flat);
        expect(model.value(), isEmpty);
        model.setValue('provider', 'vault');
        model.setText(flat ? 'address' : 'settings.address', 'a');
        expect(model.value(), stored('vault', {'address': 'a'}));
      });

      test('one chosen that no host reports is kept as stored, and said', () {
        final record = stored('ghost', {'q': 1, 'token': 'kept'});
        final model = _model(record, flat: flat);
        expect(model.value(), record);
        expect(model.check(placeholder: OoFormModel.redacted), isEmpty);
        model.setValue('provider', 'vault');
        expect(model.value(), {'provider': 'vault'}, reason: 'not vault\'s');
        model.setValue('provider', 'ghost');
        expect(model.value(), record, reason: 'what is stored is the ghost\'s');
      });

      test('one chosen that takes no settings is kept as stored', () {
        final record = stored('plain', {'a': 1});
        expect(_model(record, flat: flat).value(), record);
      });

      test('one chosen while the hosts are still asked is Pending: the stored '
          'settings stay, and the form is not saved over what nobody saw', () {
        final record = stored('vault', {'address': 'a', 'token': 'kept'});
        final model = _model(record, flat: flat, reported: false);
        expect(model.value(), record);
        final problems = model.check(placeholder: OoFormModel.redacted);
        expect(problems.values, contains(model.words.partPending));
      });

      test('what a secret provider holds back is held: shown as set, written '
          'back as it came, and cleared on a person\'s say', () {
        final record = stored('vault', {
          'address': 'a',
          'token': OoFormModel.redacted,
        });
        final model = _model(record, flat: flat);
        final token = flat ? 'token' : 'settings.token';
        expect(model.holds(token), isTrue);
        expect(model.value(), record);
        model.clearSecret(token);
        expect(model.value(), stored('vault', {'address': 'a'}));
        model.setText(token, 'new');
        expect(
          model.value(),
          stored('vault', {'address': 'a', 'token': 'new'}),
        );
      });

      test('a held value is held for the provider it is stored with, and no '
          'other', () {
        final record = stored('vault', {
          'address': 'a',
          'token': OoFormModel.redacted,
        });
        final model = _model(record, flat: flat);
        model.setValue('provider', 'other');
        expect(model.value(), {'provider': 'other'});
        expect(
          model.holds(flat ? 'token' : 'settings.token'),
          isFalse,
          reason: 'other has no such value stored',
        );
        model.setValue('provider', 'vault');
        expect(model.value(), record, reason: 'back to what is stored');
      });
    });
  }

  group('held paths', () {
    FormPartReady? answer(
      Map<String, Object?> stored,
      Map<String, Object?> shown, {
      required bool flat,
    }) {
      FormPartReady? last; // The first answer: a part takes its held paths when it first is ready.
      final parts = ProviderParts(providers: _report(), stored: stored);
      final model = ooFormModel(
        schema: _record(flat: flat),
        value: shown,
        partFor: (slot) {
          final part = parts.partFor(slot);
          if (part is FormPartReady) last ??= part;
          return part;
        },
      );
      addTearDown(model.dispose);
      return last;
    }

    for (final flat in [true, false]) {
      Map<String, Object?> record(String provider) => flat
          ? {'provider': provider, 'token': OoFormModel.redacted}
          : {
              'provider': provider,
              'settings': {'token': OoFormModel.redacted},
            };

      test(
        'are named for the provider the record is stored with (flat: $flat)',
        () {
          expect(answer(record('vault'), record('vault'), flat: flat)!.held, [
            'token',
          ]);
        },
      );

      test(
        'are named for no other provider, whatever the form holds (flat: $flat)',
        () {
          // The form holds a value under the name `token` for `other`; the record stores none.
          expect(
            answer(record('vault'), record('other'), flat: flat)!.held,
            isEmpty,
          );
        },
      );

      test(
        'write the placeholder asked for and no other word (flat: $flat)',
        () {
          final model = _model(record('vault'), flat: flat);
          final written = model.value(placeholder: '[kept]');
          expect(
            written,
            flat
                ? {'provider': 'vault', 'token': '[kept]'}
                : {
                    'provider': 'vault',
                    'settings': {'token': '[kept]'},
                  },
          );
          expect(jsonEncode(written), isNot(contains(OoFormModel.redacted)));
        },
      );
    }
  });

  test('every answer for a flat field says it stands beside', () {
    for (final reported in [true, false]) {
      for (final provider in ['vault', 'ghost', 'plain']) {
        final answers = <FormPart>[];
        final parts = ProviderParts(providers: reported ? _report() : null);
        final model = ooFormModel(
          schema: _record(flat: true),
          value: {'provider': provider},
          partFor: (slot) {
            final answer = parts.partFor(slot);
            if (answer != null) answers.add(answer);
            return answer;
          },
        );
        addTearDown(model.dispose);
        expect(answers, isNotEmpty);
        expect(
          answers.every((answer) => answer.beside),
          isTrue,
          reason: '$provider, reported: $reported',
        );
      }
    }
  });

  test('a setting the record\'s own form declares is not the provider\'s', () {
    final report = ProvidersReport.fromJson({
      'providers': [
        {
          'id': 'clash',
          'kinds': ['ai6_secret'],
          'schema': {
            'type': 'object',
            'properties': {
              'provider': {'type': 'string'},
              'root': {'type': 'string'},
            },
          },
        },
      ],
    });
    final model = _model(
      {'provider': 'clash', 'root': 'r'},
      flat: true,
      providers: report,
    );
    expect(model.value(), {'provider': 'clash', 'root': 'r'});
  });
}
