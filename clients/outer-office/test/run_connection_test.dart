import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:typed_data';

import 'package:flutter_test/flutter_test.dart';
import 'package:guatiao/wire.dart' as wire;
import 'package:http/http.dart' as http;
import 'package:http/testing.dart';
import 'package:outer_office/main.dart';
import 'package:outer_office/settings/oo_config.dart';
import 'package:outer_office/terminal/run_connection.dart';
import 'package:outer_office/terminal/run_terminal.dart';

void main() {
  test(
    'Run connection replays bytes, renews leases, and sends input',
    () async {
      final frames = await _readProtocolFrames();
      final server = await HttpServer.bind(InternetAddress.loopbackIPv4, 0);
      final socketWaiters = List.generate(5, (_) => Completer<_SocketAttach>());
      final attachRequests = <Map<String, Object?>>[];
      final inputReceived = Completer<Map<String, Object?>>();
      final resizeReceived = Completer<Map<String, Object?>>();

      server.listen((request) async {
        final index = socketWaiters.indexWhere((waiter) => !waiter.isCompleted);
        final socket = await WebSocketTransformer.upgrade(
          request,
          protocolSelector: (protocols) =>
              protocols.contains('ai6.guatiao') ? 'ai6.guatiao' : null,
        );
        final accepted = _SocketAttach(
          path: request.uri.path,
          after: request.uri.queryParameters['after'],
          cookie: request.headers.value(HttpHeaders.cookieHeader),
          origin: request.headers.value('origin'),
          forwardedProto: request.headers.value('x-forwarded-proto'),
          protocol: request.headers.value('sec-websocket-protocol'),
        );
        socketWaiters[index].complete(accepted);

        socket.add(frames['terminal_schema']!);
        socket.add(frames['resize_schema']!);
        if (index == 0) {
          socket.add(frames['lifecycle_schema']!);
          socket.add(frames['lifecycle_value']!);
          socket.add(frames['terminal_value']!);
          await Future<void>.delayed(const Duration(milliseconds: 100));
          await socket.close();
          return;
        }

        if (index == 2) {
          final receiver = wire.Receiver()
            ..accept(frames['terminal_schema']!)
            ..accept(frames['resize_schema']!);
          socket.listen((message) {
            if (message is! List<int>) return;
            final event = receiver.accept(message);
            final value = event.value;
            if (value == null) return;
            try {
              final raw = value.toDart();
              if (raw is! Map) return;
              final frame = Map<String, Object?>.from(raw);
              if (event.channel == 2 && !inputReceived.isCompleted) {
                inputReceived.complete(frame);
              } else if (event.channel == 3 && !resizeReceived.isCompleted) {
                resizeReceived.complete(frame);
              }
              if (inputReceived.isCompleted && resizeReceived.isCompleted) {
                unawaited(socket.close(1008, 'attachment credential expired'));
              }
            } finally {
              value.close();
            }
          }, onDone: receiver.close);
        }
      });

      final origin = Uri.parse('http://127.0.0.1:${server.port}');
      var grantCount = 0;
      final board = MissionBoard(
        apiOrigin: origin,
        pollInterval: null,
        client: MockClient((request) async {
          if (request.url.path == '/v1/user/attach-grants') {
            final body = jsonDecode(request.body) as Map<String, dynamic>;
            attachRequests.add(body.cast<String, Object?>());
            grantCount++;
            return http.Response(
              jsonEncode({'token': 'grant-$grantCount'}),
              201,
            );
          }
          expect(request.url.path, '/v1/attach');
          return http.Response(
            '',
            204,
            headers: {
              'set-cookie':
                  'ai6_attach=ticket-$grantCount; Path=/v1/socket; HttpOnly',
            },
          );
        }),
      );
      board.accessToken = 'user-token';
      const run = RunSummary(
        operationId: 'operation-a',
        missionId: 'mission-17',
        runId: 'provider-run-3',
        state: 'working',
        sequence: 3,
      );
      board.runs = [run];
      final connection = RunConnection(board: board, run: run);
      final output = Completer<List<int>>();
      final outputSubscription = connection.output.listen((bytes) {
        if (!output.isCompleted) output.complete(List<int>.from(bytes));
      });

      addTearDown(() async {
        connection.dispose();
        await outputSubscription.cancel();
        board.dispose();
        await server.close(force: true);
      });

      connection.start();
      final first = await socketWaiters[0].future.timeout(
        const Duration(seconds: 5),
      );
      await _waitUntilConnected(connection);
      expect(first.path, '/v1/socket/provider-run-3');
      expect(first.after, '0');
      expect(first.cookie, 'ai6_attach=ticket-1');
      expect(first.origin, origin.origin);
      expect(first.forwardedProto, 'https');
      expect(first.protocol, 'ai6.guatiao');
      expect(attachRequests.single['mode'], 'read');

      expect(await output.future.timeout(const Duration(seconds: 5)), [
        255,
        0,
        128,
      ]);
      expect(board.runs.single.state, 'working');
      expect(board.runs.single.sequence, 4);
      connection.sendInput([9]);
      connection.sendResize(80, 24);

      final replay = await socketWaiters[1].future.timeout(
        const Duration(seconds: 5),
      );
      await _waitUntilConnected(connection);
      expect(replay.after, '5');
      expect(replay.cookie, 'ai6_attach=ticket-2');
      expect(attachRequests[1]['mode'], 'read');

      await connection.setWriteLease(true);
      final writer = await socketWaiters[2].future.timeout(
        const Duration(seconds: 5),
      );
      await _waitUntilConnected(connection);
      expect(connection.writeLeaseHeld, isTrue);
      expect(writer.after, '5');
      expect(writer.cookie, 'ai6_attach=ticket-3');
      expect(attachRequests[2]['mode'], 'write');

      connection.sendInput([0, 255, 10]);
      connection.sendResize(120, 40);
      final input = await inputReceived.future.timeout(
        const Duration(seconds: 5),
      );
      final resize = await resizeReceived.future.timeout(
        const Duration(seconds: 5),
      );
      expect(input, {
        'run_id': 'provider-run-3',
        'sequence': 1,
        'direction': 'input',
        'bytes': Uint8List.fromList([0, 255, 10]),
      });
      expect(resize, {
        'run_id': 'provider-run-3',
        'sequence': 2,
        'columns': 120,
        'rows': 40,
      });

      final renewed = await socketWaiters[3].future.timeout(
        const Duration(seconds: 5),
      );
      await _waitUntilConnected(connection);
      expect(renewed.after, '5');
      expect(renewed.cookie, 'ai6_attach=ticket-4');
      expect(attachRequests[3]['mode'], 'write');

      await connection.setWriteLease(false);
      final reader = await socketWaiters[4].future.timeout(
        const Duration(seconds: 5),
      );
      await _waitUntilConnected(connection);
      expect(connection.writeLeaseHeld, isFalse);
      expect(reader.after, '5');
      expect(reader.cookie, 'ai6_attach=ticket-5');
      expect(attachRequests[4]['mode'], 'read');
    },
  );

  test('A reconnect replays from what the terminal received, not what the board saw', () async {
    final frames = await _readProtocolFrames();
    final server = await HttpServer.bind(InternetAddress.loopbackIPv4, 0);
    final attaches = List.generate(2, (_) => Completer<String?>());
    server.listen((request) async {
      final index = attaches.indexWhere((attach) => !attach.isCompleted);
      final socket = await WebSocketTransformer.upgrade(
        request,
        protocolSelector: (protocols) =>
            protocols.contains('ai6.guatiao') ? 'ai6.guatiao' : null,
      );
      attaches[index].complete(request.uri.queryParameters['after']);
      socket.add(frames['terminal_schema']!);
      if (index == 0) {
        socket.add(frames['terminal_value']!);
        await Future<void>.delayed(const Duration(milliseconds: 100));
        await socket.close();
      } else {
        // A viewer can subscribe while a restarted gateway is still receiving Station replay.
        socket.add(frames['terminal_value']!);
        socket.add(
          wire.send(2, {
            'run_id': 'provider-run-3',
            'sequence': 6,
            'direction': 'output',
            'bytes': Uint8List.fromList([7]),
          }),
        );
      }
    });
    final board = _board(server);
    const run = RunSummary(
      operationId: 'operation-a',
      missionId: 'mission-17',
      runId: 'provider-run-3',
      state: 'working',
      sequence: 40,
    );
    board.runs = [run];
    final connection = RunConnection(board: board, run: run);
    final shown = <List<int>>[];
    final updated = Completer<void>();
    final subscription = connection.output.listen((bytes) {
      shown.add(bytes);
      if (bytes.length == 1 && bytes.first == 7) updated.complete();
    });
    addTearDown(() async {
      connection.dispose();
      await subscription.cancel();
      board.dispose();
      await server.close(force: true);
    });

    connection.start();
    expect(
      await attaches[0].future.timeout(const Duration(seconds: 60)),
      '0',
      reason:
          'the board has seen 40 events; this terminal has shown none of them',
    );
    expect(
      await attaches[1].future.timeout(const Duration(seconds: 60)),
      '5',
      reason: 'the last frame this terminal received, whatever the board moved on to',
    );
    await updated.future.timeout(const Duration(seconds: 60));
    expect(shown, [
      [255, 0, 128],
      [7],
    ]);
  });

  test('A gap the gateway reports is shown once, where it happened', () async {
    final frames = await _readProtocolFrames();
    final server = await HttpServer.bind(InternetAddress.loopbackIPv4, 0);
    server.listen((request) async {
      final socket = await WebSocketTransformer.upgrade(
        request,
        protocolSelector: (protocols) =>
            protocols.contains('ai6.guatiao') ? 'ai6.guatiao' : null,
      );
      socket.add(frames['gap_schema']!);
      socket.add(frames['gap_value']!);
      socket.add(frames['terminal_schema']!);
      socket.add(frames['terminal_value']!);
      // Again, as a live frame after a position it no longer applies to.
      socket.add(frames['gap_value']!);
    });
    final board = _board(server);
    const run = RunSummary(
      operationId: 'operation-a',
      missionId: 'mission-17',
      runId: 'provider-run-3',
      state: 'working',
      sequence: 0,
    );
    board.runs = [run];
    final connection = RunConnection(board: board, run: run);
    final shown = <List<int>>[];
    final subscription = connection.output.listen(shown.add);
    addTearDown(() async {
      connection.dispose();
      await subscription.cancel();
      board.dispose();
      await server.close(force: true);
    });

    connection.start();
    final deadline = DateTime.now().add(const Duration(seconds: 60));
    while (shown.length < 2 && DateTime.now().isBefore(deadline)) {
      await Future<void>.delayed(const Duration(milliseconds: 10));
    }
    expect(shown, hasLength(2));
    expect(utf8.decode(shown[0]), contains('output is missing here'));
    expect(shown[1], [255, 0, 128]);
    await Future<void>.delayed(const Duration(milliseconds: 200));
    expect(shown, hasLength(2), reason: 'a gap behind the position is no news');
  });
  test('What waits for a terminal that is behind is bounded', () async {
    final frames = await _readProtocolFrames();
    final server = await HttpServer.bind(InternetAddress.loopbackIPv4, 0);
    server.listen((request) async {
      final socket = await WebSocketTransformer.upgrade(
        request,
        protocolSelector: (protocols) =>
            protocols.contains('ai6.guatiao') ? 'ai6.guatiao' : null,
      );
      socket.add(frames['terminal_schema']!);
      for (var sequence = 1; sequence <= 3; sequence++) {
        socket.add(
          wire.send(2, {
            'run_id': 'provider-run-3',
            'sequence': sequence,
            'direction': 'output',
            'bytes': Uint8List.fromList(List.filled(4, sequence)),
          }),
        );
      }
      // After the output, so the board tells when all of it has arrived.
      socket.add(frames['lifecycle_schema']!);
      socket.add(frames['lifecycle_value']!);
    });
    final board = _board(
      server,
      limits: const OoLimits(terminal: TerminalSettings(waitingOutputBytes: 8)),
    );
    const run = RunSummary(
      operationId: 'operation-a',
      missionId: 'mission-17',
      runId: 'provider-run-3',
      state: 'working',
      sequence: 0,
    );
    board.runs = [run];
    final connection = RunConnection(board: board, run: run);
    var holes = 0;
    connection.onGap = () => holes++;
    final shown = <List<int>>[];
    final subscription = connection.output.listen(shown.add)..pause();
    addTearDown(() async {
      connection.dispose();
      await subscription.cancel();
      board.dispose();
      await server.close(force: true);
    });

    connection.start();
    final deadline = DateTime.now().add(const Duration(seconds: 60));
    while (board.runs.single.sequence < 4 &&
        DateTime.now().isBefore(deadline)) {
      await Future<void>.delayed(const Duration(milliseconds: 10));
    }
    expect(board.runs.single.sequence, 4);
    expect(shown, isEmpty);
    expect(connection.waitingBytes, 8);

    subscription.resume();
    await Future<void>.delayed(const Duration(milliseconds: 100));
    expect(holes, 1);
    expect(utf8.decode(shown.first), contains('output is missing here'));
    expect(shown.skip(1), [
      [2, 2, 2, 2],
      [3, 3, 3, 3],
    ]);
  });

  test('Who looks on draws the size the gateway tells', () async {
    final frames = await _readProtocolFrames();
    final server = await HttpServer.bind(InternetAddress.loopbackIPv4, 0);
    Uint8List size(int columns, int rows, {String run = 'provider-run-3'}) =>
        wire.send(3, {
          'run_id': run,
          // No event of the Run.
          'sequence': 0,
          'columns': columns,
          'rows': rows,
        });
    server.listen((request) async {
      final socket = await WebSocketTransformer.upgrade(
        request,
        protocolSelector: (protocols) =>
            protocols.contains('ai6.guatiao') ? 'ai6.guatiao' : null,
      );
      socket.add(frames['resize_schema']!);
      socket.add(size(100, 30));
      socket.add(size(132, 50, run: 'another-run'));
      socket.add(frames['terminal_schema']!);
      socket.add(frames['terminal_value']!);
      // Announced again with each change.
      socket.add(frames['resize_schema']!);
      socket.add(size(80, 24));
    });
    final board = _board(server);
    const run = RunSummary(
      operationId: 'operation-a',
      missionId: 'mission-17',
      runId: 'provider-run-3',
      state: 'working',
      sequence: 0,
    );
    board.runs = [run];
    final connection = RunConnection(board: board, run: run);
    final session = openRunTerminal(connection, scrollback: 100);
    addTearDown(() async {
      connection.dispose();
      session.dispose();
      board.dispose();
      await server.close(force: true);
    });

    Future<void> drawn(({int columns, int rows})? expected) async {
      final deadline = DateTime.now().add(const Duration(seconds: 60));
      while (session.screen.fixedSize != expected &&
          DateTime.now().isBefore(deadline)) {
        await Future<void>.delayed(const Duration(milliseconds: 10));
      }
      expect(session.screen.fixedSize, expected);
    }

    connection.start();
    await drawn((columns: 80, rows: 24));
    expect(connection.programSize, (columns: 80, rows: 24));
    expect(session.screen.takesInput, isFalse);

    await connection.setWriteLease(true);
    await _waitUntilConnected(connection);
    await drawn(null);
    expect(session.screen.takesInput, isTrue);

    await connection.setWriteLease(false);
    await drawn((columns: 80, rows: 24));
  });

  test('A lease is held only by a connection that asked to write', () async {
    final frames = await _readProtocolFrames();
    final server = await HttpServer.bind(InternetAddress.loopbackIPv4, 0);
    server.listen((request) async {
      final socket = await WebSocketTransformer.upgrade(
        request,
        protocolSelector: (protocols) =>
            protocols.contains('ai6.guatiao') ? 'ai6.guatiao' : null,
      );
      socket.add(frames['terminal_schema']!);
    });
    final board = _board(server);
    const run = RunSummary(
      operationId: 'operation-a',
      missionId: 'mission-17',
      runId: 'provider-run-3',
      state: 'working',
      sequence: 0,
    );
    board.runs = [run];
    final connection = RunConnection(board: board, run: run);
    final subscription = connection.output.listen((_) {});
    addTearDown(() async {
      connection.dispose();
      await subscription.cancel();
      board.dispose();
      await server.close(force: true);
    });

    connection.start();
    await _waitUntilConnected(connection);
    final told = <bool>[];
    connection.addListener(() => told.add(connection.writeLeaseHeld));
    final asked = connection.setWriteLease(true);
    expect(told, [
      false,
    ], reason: 'the socket still open is the one that reads');
    await asked;
    await _waitUntilConnected(connection);
    expect(connection.writeLeaseHeld, isTrue);

    told.clear();
    final given = connection.setWriteLease(false);
    expect(told, [false], reason: 'given up at once');
    await given;
  });
}

MissionBoard _board(HttpServer server, {OoLimits limits = const OoLimits()}) {
  final board = MissionBoard(
    limits: limits,
    apiOrigin: Uri.parse('http://127.0.0.1:${server.port}'),
    pollInterval: null,
    client: MockClient((request) async {
      if (request.url.path == '/v1/user/attach-grants') {
        return http.Response(jsonEncode({'token': 'grant'}), 201);
      }
      return http.Response(
        '',
        204,
        headers: {'set-cookie': 'ai6_attach=ticket; Path=/v1/socket; HttpOnly'},
      );
    }),
  );
  board.accessToken = 'user-token';
  return board;
}

Future<void> _waitUntilConnected(RunConnection connection) async {
  if (connection.isConnected) return;
  final connected = Completer<void>();
  void listen() {
    if (connection.isConnected && !connected.isCompleted) connected.complete();
  }

  connection.addListener(listen);
  try {
    listen();
    await connected.future.timeout(const Duration(seconds: 5));
  } finally {
    connection.removeListener(listen);
  }
}

Future<Map<String, Uint8List>> _readProtocolFrames() async {
  final file = File('../../crates/ai6-diptel/tests/vectors/frames.txt');
  final result = <String, Uint8List>{};
  for (final line in await file.readAsLines()) {
    final separator = line.indexOf('=');
    if (separator < 0) continue;
    final name = line.substring(0, separator);
    final hex = line.substring(separator + 1);
    result[name] = Uint8List.fromList([
      for (var i = 0; i < hex.length; i += 2)
        int.parse(hex.substring(i, i + 2), radix: 16),
    ]);
  }
  return result;
}

class _SocketAttach {
  const _SocketAttach({
    required this.path,
    required this.after,
    required this.cookie,
    required this.origin,
    required this.forwardedProto,
    required this.protocol,
  });

  final String path;
  final String? after;
  final String? cookie;
  final String? origin;
  final String? forwardedProto;
  final String? protocol;
}
