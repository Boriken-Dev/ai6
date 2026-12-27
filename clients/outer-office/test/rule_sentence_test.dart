import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:outer_office/settings/settings_status.dart';

/// The sentences a person reads of a rule of the policy, one line for every operator the policy
/// has: the file `ai6-diptel` words its own lines against, so the app, `ai6 config check` and the
/// logs say the same.
void main() {
  final lines = File('../../crates/ai6-diptel/tests/vectors/rule_sentences.txt')
      .readAsLinesSync()
      .where((line) => line.isNotEmpty && !line.startsWith('#'))
      .toList();

  test('the file has every operator of the policy', () {
    expect(lines.map((line) => line.split('|').first).toSet(), {
      'equal', 'within', 'one_of', 'at_least', 'at_most', 'subset_of', //
      'items_equal', 'required', 'absent', 'arms', 'any', //
      'divisible_by', 'prime',
    });
  });

  for (final line in lines) {
    final [expect_, value, values, rank, policy, layer, sentence] = line.split(
      '|',
    );
    test('$expect_ $value$values $rank ($policy, $layer)', () {
      expect(
        ruleSentence(
          SettingRule(
            expect: expect_,
            value: value.isEmpty ? null : value,
            values: values.isEmpty ? const [] : values.split(','),
            rank: rank.isEmpty ? null : rank,
          ),
          policy: policy,
          layer: layer,
        ),
        sentence,
      );
    });
  }

  test('a rule read from an answer keeps which way its values rank', () {
    final finding = SettingFinding.fromJson(const {
      'policy': 'default',
      'layer': 'install',
      'section': 'station',
      'key': 'peers.invitation_ttl',
      'value': 'TimeLimit(172800s)',
      'rule': {'expect': 'at_least', 'value': '24h', 'rank': 'descending'},
    });
    expect(
      finding.sentence,
      'The policy default expects at most 24h. Set in the install layer.',
    );
  });

  test('a finding shows the value as written, not its type', () {
    const answer = {'value': 'bool(true)', 'written': 'true'};
    expect(SettingFinding.fromJson(answer).shown, 'true');
    // A Station that sends no `written` is shown as it spoke.
    expect(
      SettingFinding.fromJson(const {'value': 'bool(true)'}).shown,
      'bool(true)',
    );
  });
}
