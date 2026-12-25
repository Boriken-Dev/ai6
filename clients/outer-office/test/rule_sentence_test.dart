import 'package:flutter_test/flutter_test.dart';
import 'package:outer_office/settings/settings_status.dart';

/// What a person reads of a rule of the policy: one sentence for every operator the policy has,
/// from `ai6::directorates::m::policies` (`equal`, `within`, `one_of`, `at_least`, `at_most`,
/// `subset_of`, `items_equal`, `required`, `absent`, `arms` and `any`).
String _says(
  String expect, {
  String? value,
  List<String> values = const [],
  String policy = 'default',
  String layer = 'install',
}) => ruleSentence(
  SettingRule(expect: expect, value: value, values: values),
  policy: policy,
  layer: layer,
);

void main() {
  test('equal: the value, in the words the finding opens with', () {
    expect(
      _says('equal', value: 'none'),
      'The policy default expects none. Set in the install layer.',
    );
    expect(
      _says('equal_to', value: 'none'),
      'The policy default expects none. Set in the install layer.',
      reason: 'the spelling the app gives its own findings reads the same',
    );
    expect(
      _says('equal', value: ''),
      'The policy default expects an empty value. Set in the install layer.',
    );
  });

  test('within: both ends, one, or neither', () {
    expect(
      _says('within', value: '1..10'),
      'The policy default expects a value from 1 to 10. '
      'Set in the install layer.',
    );
    expect(
      _says('within', value: '1..'),
      'The policy default expects at least 1. Set in the install layer.',
    );
    expect(
      _says('within', value: '..10'),
      'The policy default expects at most 10. Set in the install layer.',
    );
    expect(
      _says('within', value: '..'),
      'The policy default expects any value. Set in the install layer.',
    );
  });

  test('one_of: a, a or b, a, b or c, and a single value sent as the value', () {
    expect(
      _says('one_of', values: ['a']),
      'The policy default expects one of a. Set in the install layer.',
    );
    expect(
      _says('one_of', values: ['a', 'b']),
      'The policy default expects one of a or b. Set in the install layer.',
    );
    expect(
      _says('one_of', values: ['a', 'b', 'c']),
      'The policy default expects one of a, b or c. Set in the install layer.',
    );
    expect(
      _says('one_of', value: 'propose'),
      'The policy default expects one of propose. Set in the install layer.',
    );
    expect(
      _says('one_of'),
      'The policy default expects no value. Set in the install layer.',
    );
  });

  test('at_least and at_most', () {
    expect(
      _says('at_least', value: '2'),
      'The policy default expects at least 2. Set in the install layer.',
    );
    expect(
      _says('at_most', value: '8'),
      'The policy default expects at most 8. Set in the install layer.',
    );
  });

  test('subset_of: only entries from the list', () {
    expect(
      _says('subset_of', values: ['a', 'b']),
      'The policy default expects only entries from a or b. '
      'Set in the install layer.',
    );
    expect(
      _says('subset_of'),
      'The policy default expects an empty list. Set in the install layer.',
    );
  });

  test('items_equal: exactly these entries', () {
    expect(
      _says('items_equal', values: ['a', 'b']),
      'The policy default expects exactly these entries: a, b. '
      'Set in the install layer.',
    );
    expect(
      _says('items_equal'),
      'The policy default expects an empty list. Set in the install layer.',
    );
  });

  test('required and absent', () {
    expect(
      _says('required'),
      'The policy default expects a value to be set. Set in the install layer.',
    );
    expect(
      _says('absent'),
      'The policy default expects no value to be set. '
      'Set in the install layer.',
    );
  });

  test('arms: the form is one of the arms', () {
    expect(
      _says('arms', values: ['key', 'oauth']),
      'The policy default expects the form to be one of key or oauth. '
      'Set in the install layer.',
    );
    expect(
      _says('arms'),
      'The policy default expects no form. Set in the install layer.',
    );
  });

  test('any: nothing is expected', () {
    expect(
      _says('any'),
      'The policy default accepts any value. Set in the install layer.',
    );
  });

  test('an operator a newer Station has is read as its own words', () {
    expect(
      _says('divisible_by', value: '4'),
      'The policy default expects divisible by 4. Set in the install layer.',
    );
  });

  test('the layer and the policy are named as the Station reports them', () {
    expect(
      _says('equal', value: 'x', layer: 'system', policy: 'lab'),
      'The policy lab expects x. Set in the system layer.',
    );
    expect(
      _says('equal', value: 'x', layer: 'record'),
      'The policy default expects x. Set in the record layer.',
    );
    expect(
      _says('equal', value: 'x', layer: '', policy: ''),
      'The policy expects x.',
    );
  });

  test('none of it is the old sentence', () {
    for (final expect_ in [
      'equal',
      'within',
      'one_of',
      'at_least',
      'at_most',
      'subset_of',
      'items_equal',
      'required',
      'absent',
      'arms',
    ]) {
      final text = _says(expect_, value: '1..2', values: ['a']);
      expect(text, isNot(contains('equal to')), reason: text);
      expect(text, isNot(contains('layer,')), reason: text);
      expect(text, isNot(contains('(')), reason: text);
    }
  });
}
