import 'dart:convert';

import 'package:coqui_acp_chat_ui/coqui_acp_chat_ui.dart' show Composer;
import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:http/testing.dart';
import 'package:material_ui/material_ui.dart';
import 'package:outer_office/assistant/chat_frame.dart';
import 'package:outer_office/assistant/chat_layout.dart';
import 'package:outer_office/assistant/chat_people.dart';
import 'package:outer_office/assistant/chat_region.dart';
import 'package:outer_office/charges/attach_view.dart';
import 'package:outer_office/main.dart';
import 'package:outer_office/settings/oo_config.dart' show ChatSettings;

import 'charges_test.dart' show FakeAttach;
import 'chat_settings_fixture.dart';
import 'looks.dart';
import 'polish_test.dart' show FakeChannel;

/// A gateway with charges, each person's kept conversation with one, and what was sent.
class _Gateway {
  List<Map<String, Object?>> charges = [];
  List<Map<String, Object?>> board = [];
  Map<String, Object?> Function(int? before) page = (_) => {
    'frames': <Object>[],
  };
  Map<String, Object?>? blocked;
  int refuse = 0;
  final sent = <String>[];
  final sockets = <FakeAttach>[];

  late final client = MockClient((request) async {
    http.Response json(Object? body, [int status = 200]) => http.Response(
      jsonEncode(body),
      status,
      headers: {'content-type': 'application/json'},
    );
    final path = request.url.path;
    if (path == '/v1/user/charges') return json(charges);
    if (path.endsWith('/messages')) {
      if (refuse != 0) return json({'error': 'Nothing can hold it.'}, refuse);
      sent.add((jsonDecode(request.body) as Map)['text'] as String);
      return json({
        'scope': 'operation:G',
        'state': 'requested',
        'control': 'k${sent.length}',
        'blocked': ?blocked,
      });
    }
    if (path.endsWith('/conversation')) {
      final before = request.url.queryParameters['before'];
      return json({
        'scope': 'operation:G',
        ...page(before == null ? null : int.parse(before)),
        'waiting': [
          if (before == null)
            for (final (index, text) in sent.indexed)
              {'id': 'k${index + 1}', 'at': 5000.0 + index, 'text': text},
        ],
        'blocked': ?blocked,
      });
    }
    return json(const <Object>[]);
  });
}

Map<String, Object?> _charge(
  String scope, {
  bool converse = true,
  Map<String, Object?> more = const {},
}) => {
  'scope': scope,
  'agent': '007',
  'configured': true,
  'station': 'worker',
  'held': true,
  'last_wake': 1000.0,
  'turns_last_hour': 0,
  'can_converse': converse,
  'can_interrupt': false,
  ...more,
};

List<Map<String, Object?>> _turn(int seq, double at, String ask, String say) =>
    [
      {
        'seq': seq,
        'at': at,
        'kind': 'prompt',
        'data': {'from': 'ana', 'text': ask},
      },
      {
        'seq': seq,
        'at': at,
        'kind': 'turn',
        'data': {'state': 'begun', 'by': 'ana'},
      },
      {
        'seq': seq + 1,
        'at': at + 1,
        'kind': 'event',
        'data': {'kind': 'text', 'text': say},
      },
      {
        'seq': seq + 2,
        'at': at + 1,
        'kind': 'turn',
        'data': {'state': 'ended', 'by': 'ana'},
      },
    ];

/// The start page with the top bar's button, and the chat over it on a phone, beside it else.
Future<(MoneypennyChat, MissionBoard)> _open(
  WidgetTester tester,
  _Gateway gateway, {
  Size size = const Size(1280, 800),
  ChatSettingsFixture? settings,
}) async {
  tester.view.physicalSize = size;
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.reset);
  final board = MissionBoard(
    apiOrigin: Uri.parse('https://oo.example'),
    pollInterval: null,
    attachChannel: () => (gateway.sockets..add(FakeAttach())).last,
    assistantChannel: FakeChannel.new,
    client: gateway.client,
    chatPreferences: settings?.preferences,
  );
  addTearDown(board.dispose);
  board
    ..accessToken = 'user-token'
    ..loading = false
    ..userSession = const UserSessionSummary(
      personId: 'ana',
      name: 'ana',
      displayName: null,
      groups: [],
      expiresAt: 0,
      operations: [],
    );
  final chat = moneypennyChatFor(board, const ChatSettings());
  addTearDown(chat.dispose);
  await chat.restore('ana', narrow: size.width < 600);
  await tester.pumpWidget(
    MaterialApp(
      theme: ooTheme(OoSide.officeDark),
      home: Scaffold(
        appBar: AppBar(actions: [MoneypennyButton(chat: chat)]),
        body: ListenableBuilder(
          listenable: chat,
          builder: (context, _) {
            final placement = chatPlacement(chat.layout, size.width);
            const page = Center(child: Text('the start page'));
            if (placement == ChatPlacement.hidden) return page;
            // As the frame draws its panel: the bar the app gives it, and the chat.
            final shown = chatShellPanel(
              chat,
              pageLabel: 'the start page',
              windowWidth: size.width,
            );
            final panel = Column(
              children: [
                shown.header!(context, const SizedBox.square(dimension: 40)),
                Expanded(
                  child: ChatPanel(
                    chat: chat,
                    placement: placement,
                    framed: true,
                  ),
                ),
              ],
            );
            if (placement == ChatPlacement.fullScreen) return panel;
            return Row(
              children: [
                const Expanded(child: page),
                SizedBox(width: 400, child: panel),
              ],
            );
          },
        ),
      ),
    ),
  );
  await tester.pumpAndSettle();
  return (chat, board);
}

Future<void> _flush(WidgetTester tester) async {
  await tester.pump();
  await tester.pump(const Duration(milliseconds: 50));
}

Future<void> _tap(WidgetTester tester, String key) async {
  await tester.tap(find.byKey(ValueKey(key)));
  await _flush(tester);
}

/// Opens the list from the top bar, and Operation G's chat from it.
Future<void> _toCharge(WidgetTester tester) async {
  await tester.tap(find.byType(MoneypennyButton));
  await tester.pumpAndSettle();
  await _tap(tester, 'talk-charge:operation:G');
}

Future<void> _write(WidgetTester tester, String words) async {
  await tester.enterText(
    find.descendant(
      of: find.byType(AttachView),
      matching: find.byType(TextField),
    ),
    words,
  );
  await tester.pump();
  await tester.tap(
    find.descendant(
      of: find.byType(AttachView),
      matching: find.byKey(const Key('composer-send')),
    ),
  );
  await _flush(tester);
}

void _refuse(FakeAttach socket, String code, String message) =>
    socket.receive({'type': 'error', 'code': code, 'message': message});

Map<String, Object?> _last(double at, String text) => {
  'last_message': {'at': at, 'text': text},
};

void main() {
  for (final (name, size) in const [
    ('desktop', Size(1280, 800)),
    ('phone', Size(360, 740)),
  ]) {
    testWidgets('$name: from the start page a charge is two taps away, and a '
        'message goes into its Run', (tester) async {
      final gateway = _Gateway()
        ..charges = [
          _charge('station:worker', converse: false),
          _charge('operation:G', more: _last(900, 'G-1 is **done**.')),
          _charge('operation:H', more: {'running': true}),
          _charge('m', more: {'missing': true}),
        ];
      final (chat, _) = await _open(tester, gateway, size: size);
      expect(find.byType(ChatPeople), findsNothing);

      await tester.tap(find.byType(MoneypennyButton));
      await tester.pumpAndSettle();
      expect(tester.takeException(), isNull);
      double top(String key) => tester.getTopLeft(find.byKey(ValueKey(key))).dy;
      expect(top('talk-moneypenny'), lessThan(top('talk-charge:operation:G')));
      expect(
        top('talk-charge:operation:H'),
        lessThan(top('talk-charge:station:worker')),
      );
      expect(find.text('Ready'), findsOneWidget);
      expect(find.text('Working now'), findsOneWidget);
      expect(find.text('G-1 is done.'), findsOneWidget);
      expect(
        find.text('You can see this charge, but not talk to it'),
        findsOneWidget,
      );
      expect(find.byKey(const ValueKey('talk-charge:m')), findsNothing);
      // One they may not talk to is no way in.
      await _tap(tester, 'talk-charge:station:worker');
      expect(chat.talking, isNull);

      await _tap(tester, 'talk-charge:operation:G');
      final socket = gateway.sockets.single
        ..attached()
        ..frame(1, 'ready', {'busy': false});
      await _flush(tester);
      // One row over the messages: who it is, what it does now, and the way to the others.
      final head = tester.getRect(find.byKey(const ValueKey('chats')));
      expect(head.height, 48);
      expect(tester.getTopLeft(find.byType(AttachView)).dy, head.bottom);
      expect(
        find.descendant(
          of: find.byKey(const ValueKey('chats')),
          matching: find.byTooltip('Ready'),
        ),
        findsOneWidget,
      );
      expect(find.text('Moneypenny'), findsNothing);
      expect(
        find.text('Ask what it is doing, or tell it what you need.'),
        findsOneWidget,
      );
      final composer = tester.widget<Composer>(
        find.descendant(
          of: find.byType(AttachView),
          matching: find.byType(Composer),
        ),
      );
      expect(composer.focusNode!.hasFocus, isTrue, reason: 'ready to write');
      expect(composer.hint, 'Message Operation G');
      await _write(tester, 'how is G-1?');
      expect(socket.ofType('prompt').single['text'], 'how is G-1?');
      expect(gateway.sent, isEmpty);
      // It is there at once, before the Run shows it.
      expect(find.text('Sending…'), findsOneWidget);
      socket.frame(2, 'prompt', {'from': 'ana', 'text': 'how is G-1?'});
      await _flush(tester);
      expect(find.text('Sending…'), findsNothing);
      expect(find.text('how is G-1?'), findsOneWidget);
      expect(tester.takeException(), isNull);
    });

    testWidgets('$name: with no Run a message is kept, and the chat says why '
        'and when it goes', (tester) async {
      final gateway = _Gateway()
        ..charges = [_charge('operation:G')]
        ..blocked = {'reason': 'no_station'};
      await _open(tester, gateway, size: size);
      await _toCharge(tester);
      _refuse(gateway.sockets.last, 'no_run', 'No Station runs that Run now.');
      await _flush(tester);
      expect(find.byTooltip('Away'), findsOneWidget);
      expect(find.text('No Station runs that Run now.'), findsNothing);
      expect(
        find.textContaining('No Run may start now: no Station holds'),
        findsOneWidget,
      );
      await _write(tester, 'look at G-1');
      expect(gateway.sent, ['look at G-1']);
      expect(find.text('look at G-1'), findsOneWidget);
      expect(find.text('Kept: it goes with the next Run'), findsOneWidget);
      expect(tester.takeException(), isNull);

      // The Station comes back: the view attaches by itself, and the Run shows it once.
      gateway.blocked = null;
      await tester.pump(const Duration(seconds: 1));
      await _flush(tester);
      expect(gateway.sockets, hasLength(2));
      gateway.sent.clear();
      gateway.sockets.last
        ..attached()
        ..receive({
          'type': 'frame',
          'frame': {
            'seq': 9,
            'at': 5001.0,
            'kind': 'prompt',
            'data': {'from': 'ana', 'text': 'look at G-1'},
          },
        })
        ..frame(10, 'ready', {'busy': false});
      await _flush(tester);
      expect(find.text('look at G-1'), findsOneWidget);
      expect(find.byTooltip('Ready'), findsOneWidget);
      expect(find.byKey(const ValueKey('away-why')), findsNothing);
    });
  }

  testWidgets('where a Run may start, the chat says the message starts it', (
    tester,
  ) async {
    final gateway = _Gateway()..charges = [_charge('operation:G')];
    await _open(tester, gateway);
    await _toCharge(tester);
    _refuse(gateway.sockets.last, 'station_away', 'Station away.');
    await _flush(tester);
    expect(
      find.text('It has no Run now. Your message starts one.'),
      findsOneWidget,
    );
  });

  testWidgets('a message nothing took is said to be unsent and is in the box '
      'again', (tester) async {
    final gateway = _Gateway()
      ..charges = [_charge('operation:G')]
      ..refuse = 409;
    await _open(tester, gateway);
    await _toCharge(tester);
    _refuse(gateway.sockets.last, 'no_run', 'None.');
    await _flush(tester);
    await _write(tester, 'keep my words');
    expect(find.text('Not sent: Nothing can hold it.'), findsOneWidget);
    expect(find.widgetWithText(TextField, 'keep my words'), findsOneWidget);
  });

  testWidgets('a message the connection lost is in the box again, and one the '
      'gateway kept is not', (tester) async {
    final gateway = _Gateway()..charges = [_charge('operation:G')];
    await _open(tester, gateway);
    await _toCharge(tester);
    gateway.sockets.last
      ..attached()
      ..frame(1, 'ready', {'busy': false});
    await _flush(tester);
    for (final kept in [true, false]) {
      await _write(tester, 'did it go?');
      if (kept) gateway.sent.add('did it go?');
      await gateway.sockets.last.drop();
      await _flush(tester);
      await tester.pump(const Duration(seconds: 1));
      gateway.sockets.last
        ..attached()
        ..frame(kept ? 2 : 3, 'ready', {'busy': false});
      await _flush(tester);
      await _flush(tester);
      expect(
        find.widgetWithText(TextField, 'did it go?'),
        kept ? findsNothing : findsOneWidget,
      );
      gateway.sent.clear();
    }
    expect(find.text('Not sent: the connection was lost.'), findsOneWidget);
  });

  testWidgets('what was said before is there with no Run, a page at a time, '
      'and is not drawn twice once one is live', (tester) async {
    final gateway = _Gateway()
      ..charges = [_charge('operation:G')]
      ..page = (before) => before == null
          ? {
              'frames': [
                ..._turn(7, 200, 'the second', 'answer two'),
                ..._turn(10, 300, 'the third', 'answer three'),
              ],
              'before': 7,
            }
          : {'frames': _turn(1, 100, 'the first', 'answer one')};
    await _open(tester, gateway);
    await _toCharge(tester);
    _refuse(gateway.sockets.last, 'no_run', 'None.');
    await _flush(tester);
    expect(find.text('the second'), findsOneWidget);
    expect(find.text('the first'), findsNothing);
    await _tap(tester, 'earlier-messages');
    expect(find.text('the first'), findsOneWidget);
    expect(find.byKey(const ValueKey('earlier-messages')), findsNothing);

    // The Run's own history begins with the third turn.
    await tester.pump(const Duration(seconds: 1));
    final socket = gateway.sockets.last..attached();
    for (final (index, frame) in _turn(
      0,
      300.4,
      'the third',
      'answer three',
    ).indexed) {
      socket.receive({
        'type': 'frame',
        'frame': {...frame, 'seq': 50 + index},
      });
    }
    socket.frame(60, 'ready', {'busy': false});
    await _flush(tester);
    expect(find.text('the third'), findsOneWidget);
    expect(find.text('the second'), findsOneWidget);
    expect(find.text('the first'), findsOneWidget);
  });

  testWidgets('a message sent while it works is shown as next until its turn', (
    tester,
  ) async {
    final gateway = _Gateway()..charges = [_charge('operation:G')];
    await _open(tester, gateway);
    await _toCharge(tester);
    final socket = gateway.sockets.last
      ..attached()
      ..frame(1, 'prompt', {'from': 'station', 'text': '{"events":[]}'})
      ..frame(2, 'turn', {'state': 'begun', 'by': 'station'})
      ..frame(3, 'ready', {'busy': true});
    await _flush(tester);
    expect(find.textContaining('events'), findsNothing);
    expect(find.text('It looked at its work by itself'), findsOneWidget);
    await _write(tester, 'and G-2?');
    expect(socket.ofType('prompt').single['text'], 'and G-2?');
    socket.frame(4, 'prompt', {'from': 'ana', 'text': 'and G-2?'});
    await _flush(tester);
    expect(find.text('Next, after this turn'), findsOneWidget);
    socket
      ..frame(5, 'turn', {'state': 'ended', 'by': 'station'})
      ..frame(6, 'turn', {'state': 'begun', 'by': 'ana'});
    await _flush(tester);
    expect(find.text('Next, after this turn'), findsNothing);
    expect(find.text('and G-2?'), findsOneWidget);
  });

  testWidgets('a message its turn takes is waiting, then read, once', (
    tester,
  ) async {
    final gateway = _Gateway()..charges = [_charge('operation:G')];
    await _open(tester, gateway);
    await _toCharge(tester);
    final socket = gateway.sockets.last
      ..attached()
      ..frame(1, 'turn', {'state': 'begun', 'by': 'station'})
      ..frame(2, 'ready', {'busy': true});
    await _flush(tester);
    await _write(tester, 'and G-2?');
    socket
      ..frame(3, 'prompt', {'from': 'ana', 'text': 'and G-2?'})
      ..frame(4, 'event', {'kind': 'message.waiting', 'text': 'and G-2?'});
    await _flush(tester);
    expect(find.text('Waiting for this step to end'), findsOneWidget);
    expect(find.text('and G-2?'), findsOneWidget);
    socket.frame(5, 'event', {'kind': 'message.read', 'text': 'and G-2?'});
    await _flush(tester);
    expect(find.text('Waiting for this step to end'), findsNothing);
    expect(find.text('Read'), findsOneWidget);
    expect(find.text('and G-2?'), findsOneWidget);
    socket.frame(6, 'turn', {'state': 'ended', 'by': 'station'});
    await _flush(tester);
    expect(find.text('Read'), findsOneWidget);
    expect(find.text('Next, after this turn'), findsNothing);
    expect(find.text('and G-2?'), findsOneWidget);
  });

  testWidgets('a question of the charge is answered in the chat', (
    tester,
  ) async {
    final gateway = _Gateway()..charges = [_charge('operation:G')];
    await _open(tester, gateway, size: const Size(360, 740));
    await _toCharge(tester);
    final socket = gateway.sockets.last
      ..attached()
      ..frame(1, 'permission', {
        'request': 3,
        'tool': 'Run a command',
        'detail': 'git push',
        'options': [
          {'id': 'allow', 'label': 'Allow once'},
          {'id': 'refuse', 'label': 'Refuse'},
        ],
      })
      ..frame(2, 'ready', {'busy': true});
    await _flush(tester);
    await tester.tap(find.byKey(const ValueKey('permission-primary')));
    await _flush(tester);
    expect(socket.ofType('answer').single['option'], 'allow');
  });

  testWidgets('a Mission the charge started comes back as one line that opens '
      'it', (tester) async {
    final gateway = _Gateway()..charges = [_charge('operation:G')];
    final (chat, board) = await _open(tester, gateway);
    final opened = <String>[];
    chat.onLink = opened.add;
    MissionBriefSummary brief(String id, String agent) => MissionBriefSummary(
      operationId: 'G',
      missionId: id,
      prompt: 'p',
      agentId: '009',
      roleId: null,
      handlerProvider: 'claude',
      terminalProvider: 'pipe',
      workingDirectory: '/w',
      model: null,
      effort: null,
      environmentKeys: const [],
      origin: BriefOrigin(
        origin: 'proposal',
        receivedBy: 'hq',
        principal: agent,
      ),
    );
    RunSummary run(String id, String state) => RunSummary(
      operationId: 'G',
      missionId: id,
      runId: '$id-run',
      state: state,
      sequence: 1,
      updatedAt: 400,
      stationId: 'hq',
      agent: '009',
    );
    board
      ..missionBriefs = [brief('m1', '007'), brief('m2', '006')]
      ..runs = [run('m1', 'working'), run('m2', 'done')];
    await _toCharge(tester);
    expect(find.textContaining('ended:'), findsNothing);
    board
      ..runs = [run('m1', 'done'), run('m2', 'done')]
      ..notifyListeners();
    await _flush(tester);
    await tester.tap(find.text('Mission m1 ended: done'));
    expect(find.textContaining('Mission m2'), findsNothing);
    expect(opened.single, contains('mission_id=m1'));
  });

  testWidgets('what a charge said is unread until its chat is opened, on every '
      'device', (tester) async {
    final settings = ChatSettingsFixture();
    final gateway = _Gateway()
      ..charges = [_charge('operation:G', more: _last(900, 'done'))];
    final (chat, _) = await _open(tester, gateway, settings: settings);
    await chat.readPeople();
    await _flush(tester);
    expect(chat.news, isTrue);
    await tester.tap(find.byType(MoneypennyButton));
    await tester.pumpAndSettle();
    expect(find.byKey(const ValueKey('unread')), findsOneWidget);
    await _tap(tester, 'talk-charge:operation:G');
    await _tap(tester, 'chats');
    await tester.pumpAndSettle();
    expect(find.byKey(const ValueKey('unread')), findsNothing);
    expect(await settings.preferences.readMarks('ana'), {
      'charge:operation:G': 900.0,
    });
    // It says more: unread again.
    gateway.charges = [_charge('operation:G', more: _last(950, 'more'))];
    await chat.readPeople();
    await _flush(tester);
    expect(find.byKey(const ValueKey('unread')), findsOneWidget);
  });

  testWidgets('her draft and conversation are as they were after a charge, and '
      'the button opens the chat last had', (tester) async {
    final gateway = _Gateway()..charges = [_charge('operation:G')];
    final (chat, _) = await _open(tester, gateway);
    chat.message.text = 'half a thought';
    await _toCharge(tester);
    expect(find.widgetWithText(TextField, 'half a thought'), findsNothing);
    gateway.sockets.last.attached();
    await _flush(tester);
    await _tap(tester, 'chats');
    expect(gateway.sockets.last.ofType('detach'), hasLength(1));
    await _tap(tester, 'talk-moneypenny');
    expect(find.byType(AttachView), findsNothing);
    expect(find.widgetWithText(TextField, 'half a thought'), findsOneWidget);
    chat.collapse();
    await _flush(tester);
    await tester.tap(find.byType(MoneypennyButton));
    await _flush(tester);
    expect(find.byType(ChatPeople), findsNothing);
  });

  testWidgets('a person with nobody else to talk to gets her at once', (
    tester,
  ) async {
    await _open(tester, _Gateway());
    await tester.tap(find.byType(MoneypennyButton));
    await tester.pumpAndSettle();
    expect(find.byType(ChatPeople), findsNothing);
    expect(find.byKey(const ValueKey('chats')), findsNothing);
    expect(find.text('Ask Moneypenny…'), findsOneWidget);
  });
}
