import 'package:flutter_test/flutter_test.dart';
import 'package:guatiao_flutter/guatiao_flutter.dart';
import 'package:outer_office/forms/form_model.dart';
import 'package:outer_office/forms/refusal_words.dart';

/// A refusal is worded from its keyword and limit, for every keyword the record forms use and
/// the rest the library names; one the app does not know keeps the library's sentence.
void main() {
  String words(
    Map<String, Object?> schema,
    String keyword,
    Object? limit, {
    bool own = true,
  }) => refusalWords(
    FieldSchema(schema),
    FormRefusal(
      keyword: keyword,
      limit: limit,
      expected: own ? 'the library says' : null,
      message: 'the library message',
    ),
  );

  group('a number', () {
    const seconds = {
      'type': 'integer',
      'format': 'seconds',
      'minimum': 1,
      'maximum': 100,
    };
    test('both bounds say between, with the unit of the format', () {
      expect(words(seconds, 'minimum', 1), 'Between 1 and 100 seconds.');
      expect(words(seconds, 'maximum', 100), 'Between 1 and 100 seconds.');
    });
    test('one bound says at least or at most', () {
      expect(
        words(
          {'type': 'integer', 'format': 'bytes', 'maximum': 64},
          'maximum',
          64,
        ),
        'At most 64 bytes.',
      );
      expect(
        words({'type': 'integer', 'minimum': 2}, 'minimum', 2),
        'At least 2.',
      );
    });
    test('an entry of a list gets its own bound only', () {
      final list = {
        'type': 'array',
        'items': {'type': 'integer', 'minimum': 1, 'maximum': 9},
      };
      expect(words(list, 'maximum', 9, own: false), 'At most 9.');
    });
    test('the exclusive bounds and the step', () {
      expect(words({'type': 'number'}, 'exclusiveMinimum', 0), 'More than 0.');
      expect(
        words({'type': 'number'}, 'exclusiveMaximum', 5.5),
        'Less than 5.5.',
      );
      expect(
        words({'type': 'integer', 'format': 'seconds'}, 'multipleOf', 5),
        'A multiple of 5 seconds.',
      );
    });
    test('a limit that is a whole number written as a fraction is a whole', () {
      expect(words({'type': 'integer'}, 'minimum', 3.0), 'At least 3.');
    });
  });

  group('text and lists', () {
    test('characters and entries', () {
      expect(
        words({'type': 'string', 'maxLength': 64}, 'maxLength', 64),
        'At most 64 characters.',
      );
      expect(
        words(
          {'type': 'string', 'minLength': 1, 'maxLength': 64},
          'minLength',
          1,
        ),
        'Between 1 and 64 characters.',
      );
      expect(
        words({'type': 'string', 'minLength': 1}, 'minLength', 1),
        'At least 1 character.',
      );
      expect(
        words({'type': 'array', 'minItems': 2}, 'minItems', 2),
        'At least 2 entries.',
      );
      expect(
        words({'type': 'array', 'maxItems': 1}, 'maxItems', 1),
        'At most 1 entry.',
      );
      expect(
        words({'type': 'array'}, 'uniqueItems', true),
        'Each entry once only.',
      );
    });
    test('a pattern is not shown where the field says what it takes', () {
      expect(
        words(
          {'type': 'string', 'description': 'A host name.'},
          'pattern',
          '^[a-z]+\$',
        ),
        'Not in the form described above.',
      );
      expect(
        words({'type': 'string'}, 'pattern', '^[a-z]+\$'),
        'Must match ^[a-z]+\$.',
      );
    });
  });

  group('kinds, choices and members', () {
    test('type', () {
      expect(words({'type': 'integer'}, 'type', 'integer'), 'A whole number.');
      expect(
        words({'type': 'integer', 'format': 'seconds'}, 'type', 'integer'),
        'A whole number of seconds.',
      );
      expect(words({'type': 'number'}, 'type', 'number'), 'A number.');
      expect(words({'type': 'boolean'}, 'type', 'boolean'), 'On or off.');
      expect(
        words({'type': 'string'}, 'type', ['string', 'null']),
        'Text or nothing.',
      );
    });
    test('a choice names the labels a person is shown', () {
      final choice = {
        'type': 'string',
        'enum': ['a', 'b'],
        'x-enum-labels': {'a': 'Alpha'},
      };
      expect(words(choice, 'enum', ['a', 'b']), 'One of: Alpha, b.');
      expect(words(choice, 'const', 'a'), 'Only Alpha.');
      expect(words(choice, 'x-variant-tag', ['x', 'y']), 'One of: x, y.');
    });
    test('a missing member is named by its title', () {
      final group = {
        'type': 'object',
        'properties': {
          'repo': {'type': 'string', 'title': 'Repository'},
          'other': {'type': 'string'},
        },
      };
      expect(
        words(group, 'required', 'repo', own: false),
        'Repository is needed.',
      );
      expect(words(group, 'required', 'other', own: false), 'other is needed.');
    });
    test('the ones with no limit a person could be told', () {
      final any = {'type': 'object'};
      expect(
        words(any, 'additionalProperties', false, own: false),
        'Not a setting this takes.',
      );
      expect(words(any, 'anyOf', null), 'None of the forms this takes.');
      expect(words(any, 'oneOf', null), 'None of the forms this takes.');
      expect(words(any, 'items', null), 'More entries than this takes.');
    });
  });

  group('what the app does not know', () {
    test('an unknown keyword keeps the library sentence', () {
      expect(
        words({'type': 'string'}, 'x-new', 3),
        'Expects the library says.',
      );
      expect(
        words({'type': 'string'}, 'x-new', 3, own: false),
        'the library message.'.replaceAll('.', ''),
      );
    });
    test('no keyword keeps it too', () {
      final field = FieldSchema({'type': 'string'});
      expect(
        refusalWords(field, const FormRefusal(message: 'too deep')),
        'too deep',
      );
    });
    test('a limit of the wrong kind keeps it', () {
      expect(
        words({'type': 'string'}, 'maxLength', 'many'),
        'Expects the library says.',
      );
    });
  });

  group('through the library', () {
    final schema = {
      'type': 'object',
      'properties': {
        'name': {
          'type': 'string',
          'title': 'Name',
          'minLength': 1,
          'maxLength': 8,
        },
        'wait': {
          'type': 'integer',
          'title': 'Wait',
          'format': 'seconds',
          'minimum': 5,
          'maximum': 50,
          'multipleOf': 5,
        },
        'ports': {
          'type': 'array',
          'title': 'Ports',
          'items': {'type': 'integer', 'minimum': 1, 'maximum': 9},
        },
        'pick': {
          'type': 'string',
          'title': 'Pick',
          'enum': ['one', 'two'],
        },
      },
    };
    test('the model words what the library refused', () {
      final model = ooFormModel(schema: schema);
      addTearDown(model.dispose);
      model.setText('name', 'much too long a name');
      expect(model.issues['name'], 'Between 1 and 8 characters.');
      model.setText('wait', '7');
      expect(model.issues['wait'], 'A multiple of 5 seconds.');
    });
  });
}
