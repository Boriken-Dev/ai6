import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:http/testing.dart';
import 'package:outer_office/main.dart';

import 'moneypenny_off_test.dart' show gateway;

/// What one poll of the board costs the app at 2,000 Missions and 2,000 Runs: the time to decode
/// the answers and build the board's maps, with the network taken out (the gateway answers at
/// once). It prints the number; nothing about it is asserted but that the poll read what it reads.
void main() {
  for (final count in [200, 2000]) {
    testWidgets('a poll of the board at $count Missions and Runs', (
      tester,
    ) async {
      final missions = jsonEncode([
        for (var i = 0; i < count; i++)
          {
            'operation_id': 'op-${i % 20}',
            'mission_id': 'mission-$i',
            'history': [
              for (var attempt = 1; attempt <= 3; attempt++)
                {
                  'number': attempt,
                  'run_id': 'run-$i-$attempt',
                  'station': 'station-a',
                  'status': 'ended',
                },
            ],
          },
      ]);
      final runs = jsonEncode([
        for (var i = 0; i < count; i++)
          {
            'operation_id': 'op-${i % 20}',
            'mission_id': 'mission-$i',
            'run_id': 'run-$i-3',
            'state': 'ended',
            'sequence': i,
            'updated_at': 1.0 * i,
          },
      ]);
      final counts = <String, int>{};
      final plain = gateway(counts);
      final board = MissionBoard(
        apiOrigin: Uri.parse('https://oo.example'),
        pollInterval: null,
        client: MockClient((request) async {
          if (request.url.path == '/v1/missions') {
            counts.update(request.url.path, (n) => n + 1, ifAbsent: () => 1);
            return http.Response(
              missions,
              200,
              headers: {'content-type': 'application/json'},
            );
          }
          if (request.url.path == '/v1/board') {
            counts.update(request.url.path, (n) => n + 1, ifAbsent: () => 1);
            return http.Response(
              runs,
              200,
              headers: {'content-type': 'application/json'},
            );
          }
          return request.method == 'POST'
              ? plain.post(request.url, body: request.body)
              : plain.get(request.url);
        }),
      );
      addTearDown(board.dispose);
      await board.login('ana', 'secret');
      await tester.pump();
      counts.clear();
      final watch = Stopwatch()..start();
      for (var i = 0; i < 5; i++) {
        await board.refresh();
      }
      watch.stop();
      // ignore: avoid_print
      print(
        '$count Missions and Runs: ${(watch.elapsedMicroseconds / 5000).toStringAsFixed(1)} '
        'ms a poll, ${counts.values.fold(0, (sum, n) => sum + n) ~/ 5} requests a poll, '
        '${missions.length ~/ 1024} KiB of Missions and ${runs.length ~/ 1024} KiB of Runs '
        'decoded each time',
      );
      expect(board.runs, hasLength(count));
      expect(counts['/v1/missions'], 5);
    });
  }
}
