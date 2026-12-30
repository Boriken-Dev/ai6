import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:outer_office/charges/charges_model.dart';

void main() {
  String clock(double seconds) => 'T${seconds.round()}';

  test('a wake that waits names the first reason the gateway typed', () {
    final charge = ChargeSummary.fromJson({
      'scope': 'operation:G',
      'held': true,
      'turns_last_hour': 30,
      'can_converse': true,
      'can_interrupt': true,
      'wakes': [
        {
          'id': 'w1',
          'by': 'ana',
          'at': 1.0,
          'stage': 'waiting',
          'blocked': {
            'reason': 'turns_used',
            'used': 30,
            'limit': 30,
            'next_at': 5000.0,
          },
        },
        {
          'id': 'w2',
          'by': 'ana',
          'at': 1.0,
          'stage': 'waiting',
          'blocked': {'reason': 'lease_lapsed', 'station': 'worker'},
        },
        {
          'id': 'w3',
          'by': 'ana',
          'at': 1.0,
          'stage': 'waiting',
          'blocked': {
            'reason': 'agent_cannot_start',
            'agent': '007',
            'why': 'no key',
          },
        },
        {
          'id': 'w4',
          'by': 'ana',
          'at': 1.0,
          'stage': 'waiting',
          'blocked': {'reason': 'no_station'},
        },
      ],
    });
    expect(charge.wakes.map((w) => w.blocked!.words(clock)), [
      'the hour\'s turns are used (30 of 30); the next may start at T5000',
      'the lease of Station worker has lapsed',
      'its Agent 007 cannot start: no key',
      'no Station holds the charge',
    ]);
  });

  test('a reason is said in the words ai6ctl says it in', () {
    final said = jsonDecode(
      File('../../crates/ai6/tests/fixtures/wake_blocked.json')
          .readAsStringSync(),
    ) as List<dynamic>;
    expect(said, isNotEmpty);
    for (final one in said.cast<Map<String, dynamic>>()) {
      expect(
        WakeBlocked.fromJson(one['wire'] as Map<String, dynamic>)
            .words((seconds) => '${seconds.round()} (Unix seconds)'),
        one['words'],
      );
    }
  });

  test('a wake a Station took names the turn it started', () {
    final charge = ChargeSummary.fromJson({
      'scope': 'operation:G',
      'held': true,
      'turns_last_hour': 1,
      'can_converse': true,
      'can_interrupt': true,
      'wakes': [
        {
          'id': 'w1',
          'by': 'ana',
          'at': 1.0,
          'stage': 'started',
          'taken_by': 'worker',
          'turn_at': 2000.0,
          'run': 'run-7',
        },
      ],
    });
    final wake = charge.wakes.single;
    expect(wake.started, isTrue);
    expect((wake.turnAt, wake.takenBy, wake.run), (2000.0, 'worker', 'run-7'));
    expect(wake.blocked, isNull);
  });
}
