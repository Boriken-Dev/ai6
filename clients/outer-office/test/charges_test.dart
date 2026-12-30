import 'dart:async';
import 'dart:convert';

import 'package:flutter/services.dart' show LogicalKeyboardKey;
import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:http/testing.dart';
import 'package:material_ui/material_ui.dart';
import 'package:outer_office/assistant/chat_layout.dart';
import 'package:outer_office/assistant/chat_region.dart';
import 'package:outer_office/assistant/chat_talk.dart';
import 'package:coqui_acp_chat_ui/coqui_acp_chat_ui.dart'
    show ChatTranscript, Composer, MessageBox, PermissionCard, WorkingRow;
// ignore: deprecated_member_use
import 'package:outer_office/assistant/chat_parts.dart';
import 'package:outer_office/assistant/turns.dart';
import 'package:outer_office/charges/attach_view.dart';
import 'package:outer_office/charges/attachment.dart';
import 'package:outer_office/charges/charges_page.dart';
import 'package:outer_office/charges/charges_model.dart';
import 'package:outer_office/main.dart';
import 'package:outer_office/routes/oo_route.dart';
import 'package:outer_office/settings/oo_config.dart' show ChatSettings;
import 'package:outer_office/shell/mission_detail.dart';
import 'package:outer_office/shell/missions_board.dart';
import 'package:outer_office/shell/oo_shell.dart' show OoPage;

import 'looks.dart';
import 'polish_test.dart' show FakeChannel;
import 'surface_support.dart';

/// A stand-in for the attach socket: what the app sent, and frames the test makes arrive.
class FakeAttach implements AttachChannel {
  final _frames = StreamController<String>();
  final sent = <Map<String, Object?>>[];
  var closed = false;

  @override
  Stream<String> get incoming => _frames.stream;

  @override
  void send(String frame) =>
      sent.add((jsonDecode(frame) as Map).cast<String, Object?>());

  @override
  Future<void> close() async => closed = true;

  void receive(Map<String, Object?> message) =>
      _frames.add(jsonEncode(message));

  /// A frame of the Run's history.
  void frame(
    int seq,
    String kind,
    Map<String, Object?> data, {
    String? client,
  }) => receive({
    'type': 'frame',
    'frame': {'seq': seq, 'at': 1.0, 'kind': kind, 'data': data},
  });

  /// The gateway attaching this socket's person.
  void attached() =>
      receive({'type': 'attached', 'client': 'c1', 'target': 'charge'});

  /// The socket ending without the Run closing.
  Future<void> drop() => _frames.close();

  Iterable<Map<String, Object?>> ofType(String type) =>
      sent.where((message) => message['type'] == type);
}

Map<String, Object?> _charge(
  String scope, {
  bool held = true,
  bool converse = true,
  bool interrupt = false,
  Map<String, Object?>? extra,
}) => {
  'scope': scope,
  'agent': '007',
  'route': {'handler': 'claude', 'model': 'opus', 'routes': 2},
  'configured': true,
  if (held) 'station': 'worker',
  'held': held,
  if (held) 'lease_expires': 4_000_000_000.0,
  'last_wake': 1_000.0,
  'last_turn': 'woke on a timer',
  'turns_last_hour': 3,
  'can_converse': converse,
  'can_interrupt': interrupt,
  ...?extra,
};

MissionBoard _board(
  List<Map<String, Object?>> charges, {
  AttachChannel Function()? attach,
  List<String>? wakes,
  String wakeState = 'requested',
}) {
  final board = MissionBoard(
    apiOrigin: Uri.parse('https://oo.example'),
    pollInterval: null,
    attachChannel: attach,
    assistantChannel: FakeChannel.new,
    client: MockClient((request) async {
      http.Response json(Object body) => http.Response(
        jsonEncode(body),
        200,
        headers: {'content-type': 'application/json'},
      );
      final path = request.url.path;
      if (request.method == 'POST' && path.endsWith('/restart')) {
        wakes?.add(Uri.decodeComponent(path));
        return json({'scope': 'operation:G', 'state': wakeState});
      }
      if (request.method == 'POST' && path.endsWith('/wake')) {
        wakes?.add(Uri.decodeComponent(path));
        return json({'scope': 'operation:G', 'state': wakeState});
      }
      if (path == '/v1/user/charges') return json(charges);
      if (path.startsWith('/v1/user/charges/')) {
        final scope = Uri.decodeComponent(path.substring(17));
        return json({
          ...charges.firstWhere((charge) => charge['scope'] == scope),
          'logbook': [
            {'at': 900.0, 'kind': 'started', 'text': 'Started a Run'},
            {'at': 1000.0, 'kind': 'turn', 'text': 'woke on a timer'},
          ],
        });
      }
      return json(const <Object>[]);
    }),
  );
  board.accessToken = 'user-token';
  board.loading = false;
  addTearDown(board.dispose);
  return board;
}

/// Moneypenny's chat for [board]'s person, which talks to the Runs [board] offers.
MoneypennyChat _chat(MissionBoard board) {
  final chat = moneypennyChatFor(board, const ChatSettings(), remember: false);
  addTearDown(chat.dispose);
  return chat;
}

/// A page with the chat panel beside it (over it on a phone, once it talks to a Run), and
/// the scope a page opens the chat through.
class _Host extends StatefulWidget {
  const _Host({required this.chat, required this.page, this.start});

  final MoneypennyChat chat;
  final OoRoute? start;
  final Widget Function(OoRoute route, ValueChanged<OoRoute> go) page;

  @override
  State<_Host> createState() => _HostState();
}

class _HostState extends State<_Host> {
  late OoRoute route = widget.start ?? OoRoute(OoPage.charges);

  @override
  Widget build(BuildContext context) => RunTalkScope(
    open: widget.chat.showTalk,
    child: ListenableBuilder(
      listenable: widget.chat,
      builder: (context, _) {
        final page = widget.page(route, (next) => setState(() => route = next));
        final phone = MediaQuery.sizeOf(context).width < 800;
        if (phone) {
          return widget.chat.talking == null
              ? page
              : ChatPanel(
                  chat: widget.chat,
                  placement: ChatPlacement.fullScreen,
                );
        }
        return Row(
          children: [
            Expanded(child: page),
            SizedBox(
              width: 420,
              child: ChatPanel(
                chat: widget.chat,
                placement: ChatPlacement.side,
              ),
            ),
          ],
        );
      },
    ),
  );
}

Widget _chargesHost(MissionBoard board, {OoRoute? start}) => _Host(
  chat: _chat(board),
  start: start,
  page: (route, go) => ChargesPage(board: board, route: route, onRoute: go),
);

Future<void> _show(
  WidgetTester tester,
  Widget child, {
  Size size = const Size(1280, 1400),
}) async {
  tester.view.physicalSize = size;
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.reset);
  await tester.pumpWidget(
    MaterialApp(
      theme: ooTheme(OoSide.values.first),
      home: Scaffold(body: child),
    ),
  );
  await tester.pumpAndSettle();
}

/// Opens Operation G's charge on the Live tab and its Run in the chat, on a fake socket.
Future<FakeAttach> _attach(
  WidgetTester tester, {
  bool interrupt = false,
  bool converse = true,
  Size size = const Size(1280, 1400),
  String? person,
}) async {
  final sockets = <FakeAttach>[];
  final board = _board(
    [_charge('operation:G', interrupt: interrupt, converse: converse)],
    attach: () {
      sockets.add(FakeAttach());
      return sockets.last;
    },
  );
  if (person != null) {
    board.userSession = UserSessionSummary(
      personId: person,
      name: person,
      displayName: null,
      groups: const [],
      expiresAt: 0,
      operations: const [],
    );
  }
  await _show(tester, _chargesHost(board), size: size);
  await tester.tap(find.byKey(const ValueKey('charge-operation:G')));
  await tester.pumpAndSettle();
  if (converse) {
    await tester.tap(find.byKey(const ValueKey('charge-open-chat')));
    await _flush(tester);
  }
  return sockets.isEmpty ? FakeAttach() : sockets.last;
}

/// The box of the shared composer.
Finder get _field => find.descendant(
  of: find.byType(Composer),
  matching: find.byType(TextField),
);

Future<void> _say(WidgetTester tester, String words) async {
  await tester.enterText(_field, words);
  await tester.tap(find.byTooltip('Send'));
  await tester.pumpAndSettle();
}

void main() {
  test('a charge shows the size of its conversation', () {
    final charge = ChargeSummary.fromJson(
      _charge('operation:G', extra: {'context_tokens': 123456}),
    );
    expect(charge.contextTokens, 123456);
    expect(
      ChargeSummary.fromJson(_charge('operation:L')).contextTokens,
      isNull,
    );
  });

  testWidgets(
    'the list shows each charge: state, Agent, where it runs, last wake',
    (tester) async {
      final board = _board([
        _charge('m', converse: false),
        _charge('operation:G'),
        _charge('station:worker', held: false),
      ]);
      await _show(tester, _chargesHost(board));

      expect(find.text('M'), findsOneWidget);
      expect(find.text('Operation G'), findsOneWidget);
      expect(find.text('Station worker'), findsOneWidget);
      expect(find.text('running'), findsNWidgets(2));
      expect(find.text('stopped'), findsOneWidget);
      expect(
        find.text('007 · claude · opus (+1 more routes)'),
        findsNWidgets(3),
      );
      expect(find.text('Runs on Station worker'), findsNWidgets(2));
      expect(find.text('Not running: no Station holds it'), findsOneWidget);
      expect(find.text('woke on a timer'), findsNWidgets(3));
      expect(find.text('3 turns in the last hour'), findsNWidgets(3));
      // No word of Watch or Session in what a person reads.
      expect(find.textContaining('Watch'), findsNothing);
      expect(find.textContaining('Session'), findsNothing);
    },
  );

  testWidgets('a missing charge shows as a card with Add charge', (
    tester,
  ) async {
    final board = _board([
      _charge('m'),
      {
        'scope': 'station:worker',
        'configured': false,
        'held': false,
        'missing': true,
        'why':
            'There is no `station:worker` record and no `station:*` template.',
        'turns_last_hour': 0,
        'can_converse': false,
        'can_interrupt': false,
      },
    ]);
    await _show(tester, _chargesHost(board));

    expect(
      find.text('No Chief of Station keeps Station worker'),
      findsOneWidget,
    );
    expect(
      find.textContaining('no station:* template', findRichText: true),
      findsOneWidget,
    );
    expect(find.widgetWithText(FilledButton, 'Add charge'), findsOneWidget);
    // The gap is no Run: it has no state chip and no Agent line.
    expect(find.text('stopped'), findsNothing);
    expect(find.text('M'), findsOneWidget);

    // The Station's own Charge tab says the same, not the neutral empty state.
    await _show(tester, ChargeOfScope(board: board, scope: 'station:worker'));
    expect(
      find.text('No Chief of Station keeps Station worker'),
      findsOneWidget,
    );
    expect(find.text('No charge keeps this area.'), findsNothing);
  });

  testWidgets('a template-kept Station says so', (tester) async {
    final board = _board([
      _charge('station:*', held: false),
      _charge(
        'station:worker',
        extra: {'configured': false, 'from_template': true},
      ),
    ]);
    await _show(tester, _chargesHost(board));

    expect(find.text('Every Station without its own'), findsOneWidget);
    expect(
      find.text('Kept by the template for every Station without its own'),
      findsOneWidget,
    );
    expect(find.text('Station worker'), findsOneWidget);
  });

  testWidgets('Run now asks the gateway to wake the charge and says what came '
      'of it, for a person who holds its control', (tester) async {
    final wakes = <String>[];
    final board = _board([
      _charge('operation:G', interrupt: true),
    ], wakes: wakes);
    await _show(tester, _chargesHost(board));
    await tester.tap(find.byKey(const ValueKey('charge-operation:G')));
    await tester.pumpAndSettle();
    expect(find.text('Run now'), findsOneWidget);
    await tester.tap(find.byKey(const ValueKey('charge-run-now')));
    await tester.pumpAndSettle();
    expect(wakes, ['/v1/user/charges/operation:G/wake']);
    expect(find.textContaining('Asked to run now'), findsOneWidget);
  });

  testWidgets('a charge says how many messages wait for its next turn', (
    tester,
  ) async {
    final board = _board([
      _charge('operation:G', extra: {'pending_messages': 2}),
      _charge(
        'operation:H',
        extra: {'pending_messages': 5, 'pending_messages_more': true},
      ),
      _charge('operation:K'),
    ]);
    await _show(tester, _chargesHost(board));
    expect(find.text('2 messages waiting for its next turn'), findsOneWidget);
    expect(find.text('5+ messages waiting for its next turn'), findsOneWidget);
    expect(find.textContaining('messages waiting'), findsNWidgets(2));
  });

  testWidgets('Restart asks the gateway to restart the charge, beside Run now, '
      'only with the control', (tester) async {
    final asked = <String>[];
    final board = _board([
      _charge('operation:G', interrupt: true),
      _charge('operation:H'),
    ], wakes: asked);
    await _show(tester, _chargesHost(board));
    await tester.tap(find.byKey(const ValueKey('charge-operation:G')));
    await tester.pumpAndSettle();
    expect(find.text('Restart'), findsOneWidget);
    await tester.tap(find.byKey(const ValueKey('charge-restart')));
    await tester.pumpAndSettle();
    expect(asked, ['/v1/user/charges/operation:G/restart']);
    expect(find.textContaining('Asked to restart'), findsOneWidget);
    await tester.tap(find.text('Back to Charges'));
    await tester.pumpAndSettle();

    await tester.tap(find.byKey(const ValueKey('charge-operation:H')));
    await tester.pumpAndSettle();
    expect(find.byKey(const ValueKey('charge-restart')), findsNothing);
  });

  testWidgets('Run now reports a turn that is already running', (tester) async {
    final wakes = <String>[];
    final board = _board(
      [_charge('operation:G', interrupt: true)],
      wakes: wakes,
      wakeState: 'running',
    );
    await _show(tester, _chargesHost(board));
    await tester.tap(find.byKey(const ValueKey('charge-operation:G')));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(const ValueKey('charge-run-now')));
    await tester.pumpAndSettle();
    expect(wakes, hasLength(1));
    expect(find.textContaining('already running'), findsOneWidget);
    expect(find.textContaining('Asked to run now'), findsNothing);
  });

  testWidgets('Run now is offered only with the control, and only while a '
      'Station holds the charge', (tester) async {
    final board = _board([
      _charge('operation:G'),
      _charge('station:worker', interrupt: true, held: false),
    ]);
    await _show(tester, _chargesHost(board));
    await tester.tap(find.byKey(const ValueKey('charge-operation:G')));
    await tester.pumpAndSettle();
    expect(find.byKey(const ValueKey('charge-run-now')), findsNothing);
    await tester.tap(find.text('Back to Charges'));
    await tester.pumpAndSettle();

    await tester.tap(find.byKey(const ValueKey('charge-station:worker')));
    await tester.pumpAndSettle();
    final button = tester.widget<OutlinedButton>(
      find.byKey(const ValueKey('charge-run-now')),
    );
    expect(button.onPressed, isNull);
    expect(find.textContaining('nothing can run it'), findsOneWidget);
  });

  for (final (name, size) in const [
    ('desktop', Size(1280, 1400)),
    ('phone', Size(390, 844)),
  ]) {
    testWidgets(
      'at $name width the Run is drawn with the chat\'s widgets, each frame kind',
      (tester) async {
        final socket = await _attach(tester, interrupt: true, size: size);
        expect(socket.sent.single, {
          'type': 'hello',
          'token': 'user-token',
          'charge': 'operation:G',
        });
        expect(find.byType(AttachView), findsOneWidget);
        expect(find.byType(Composer), findsOneWidget);

        socket.attached();
        socket.frame(1, 'prompt', {'from': 'ana', 'text': 'status?'});
        socket.frame(2, 'event', {'kind': 'text', 'text': 'All is **quiet**.'});
        socket.frame(3, 'ready', {'busy': false, 'attached': 1, 'last': 3});
        await _flush(tester);
        // A person's message and the Run's, in the bubbles Moneypenny's chat uses.
        expect(
          find.ancestor(
            of: find.text('status?'),
            matching: find.byType(MessageBox),
          ),
          findsOneWidget,
        );
        expect(find.text('ana'), findsOneWidget);
        expect(find.text('status?'), findsOneWidget);
        expect(
          find.descendant(
            of: find.byType(ChatTranscript),
            matching: find.byType(ChatAvatar),
          ),
          findsOneWidget,
        );
        expect(
          find.ancestor(
            of: find.textContaining('quiet', findRichText: true),
            matching: find.byType(MessageBox),
          ),
          findsOneWidget,
        );
        expect(find.text('007'), findsWidgets);
        expect(
          find.textContaining('quiet', findRichText: true),
          findsOneWidget,
        );
        expect(find.text('Idle'), findsOneWidget);
        expect(find.byType(WorkingRow), findsNothing);

        // A turn: the tools it calls fold into one row, as in the chat.
        socket.frame(4, 'turn', {'state': 'begun', 'by': 'ana'});
        socket.frame(5, 'event', {
          'kind': 'tool',
          'text': 'Run a command',
          'tools': ['shell', 'shell', 'mcp__repo__read_file'],
        });
        socket.frame(6, 'attached', {'person': 'bo'});
        socket.frame(7, 'detached', {'person': 'bo'});
        socket.frame(8, 'interrupted', {'by': 'ana'});
        await _flush(tester);
        expect(find.byType(SourcesChecked), findsOneWidget);
        expect(find.text('Using tools… (3)'), findsOneWidget);
        // The turn is the chat's typing state.
        expect(find.byType(WorkingRow), findsOneWidget);
        expect(find.text('Answering…'), findsOneWidget);
        expect(find.byTooltip('Stop'), findsOneWidget);
        expect(find.byTooltip('Send'), findsNothing);
        expect(find.text('bo attached'), findsOneWidget);
        expect(find.text('bo detached'), findsOneWidget);
        expect(find.text('Interrupted by ana'), findsOneWidget);
        // No attach-only row: a notice is not a frame row.
        expect(find.textContaining('Turn begun'), findsNothing);
        expect(find.textContaining('Replay complete'), findsNothing);

        // A call by its tool's name alone is no source checked.
        socket.frame(9, 'turn', {'state': 'ended'});
        await _flush(tester);
        expect(find.text('Tools used (3)'), findsOneWidget);
        expect(
          find.bySemanticsLabel('Tools used, 3 calls. Expand to list them.'),
          findsOneWidget,
        );
        expect(find.textContaining('Sources checked'), findsNothing);
        expect(find.textContaining('Checking sources'), findsNothing);

        socket.frame(10, 'closed', {'reason': 'the charge was removed'});
        await _flush(tester);
        expect(
          find.text('This Run closed: the charge was removed'),
          findsOneWidget,
        );
        expect(find.text('This Run has closed'), findsOneWidget);
        // Nothing is sent to a Run that has gone.
        await tester.enterText(_field, 'hi');
        expect(
          tester
              .widget<IconButton>(find.byKey(const Key('composer-send')))
              .onPressed,
          isNull,
        );
      },
    );
  }

  testWidgets('a turn that carries a surface draws it beside its words', (
    tester,
  ) async {
    final socket = await _attach(tester);
    socket.attached();
    socket.frame(1, 'event', {
      'kind': 'text',
      'text': 'Here is **the state**.\n${fenced(validSurface())}\nAnd more.',
    });
    socket.frame(2, 'ready', {'busy': false});
    await _flush(tester);
    expect(drawnSurface, findsOneWidget);
    expect(surfaceWords, findsOneWidget);
    expect(
      find.textContaining('the state', findRichText: true),
      findsOneWidget,
    );
    expect(
      find.textContaining('And more.', findRichText: true),
      findsOneWidget,
    );
    expect(surfaceNotice, findsNothing);
  });

  testWidgets('a turn whose surface is not valid shows its words and a '
      'notice', (tester) async {
    final socket = await _attach(tester);
    socket.attached();
    socket.frame(1, 'event', {
      'kind': 'text',
      'text': 'Here is **the state**.\n${fenced(brokenSurface())}',
    });
    socket.frame(2, 'event', {
      'kind': 'tool',
      'text': 'Run',
      'tools': ['x'],
    });
    socket.frame(3, 'event', {
      'kind': 'text',
      'text': 'Then a call.\n${fenced(functionSurface())}',
    });
    socket.frame(4, 'ready', {'busy': false});
    await _flush(tester);
    expect(drawnSurface, findsNothing);
    expect(surfaceNotice, findsNWidgets(2));
    expect(
      find.textContaining('the state', findRichText: true),
      findsOneWidget,
    );
    expect(
      find.textContaining('Then a call.', findRichText: true),
      findsOneWidget,
    );
  });

  testWidgets('a prompt is sent as the person typed it, and is theirs', (
    tester,
  ) async {
    final socket = await _attach(tester);
    socket.attached();
    socket.frame(1, 'ready', {'busy': false});
    await _flush(tester);

    await _say(tester, 'what is G-1 doing?');
    expect(socket.ofType('prompt').single['text'], 'what is G-1 doing?');
    expect(_textOf(tester, _field), '');
    // The Station echoes it back stamped with who sent it: another person's is named.
    socket.frame(2, 'prompt', {'from': 'ana', 'text': 'what is G-1 doing?'});
    await _flush(tester);
    expect(find.text('ana'), findsOneWidget);
    expect(find.text('You'), findsNothing);
  });

  testWidgets("a person's own prompt reads as theirs", (tester) async {
    final socket = await _attach(tester, person: 'bo');
    socket.attached();
    socket.frame(1, 'prompt', {'from': 'bo', 'text': 'my words'});
    socket.frame(2, 'prompt', {'from': 'ana', 'text': 'hers'});
    await _flush(tester);
    expect(find.text('You'), findsOneWidget);
    expect(find.text('ana'), findsOneWidget);
    expect(find.text('bo'), findsNothing);
  });

  testWidgets(
    'a permission is a card to answer, and the first answer wins: the card then says who answered',
    (tester) async {
      final socket = await _attach(tester, size: const Size(390, 844));
      socket.attached();
      socket.frame(1, 'permission', {
        'request': 7,
        'tool': 'Run a command',
        'detail': 'git push',
        'options': [
          {'id': 'allow', 'label': 'Allow once'},
          {'id': 'deny', 'label': 'Deny'},
        ],
      });
      socket.frame(2, 'ready', {'busy': true});
      await _flush(tester);
      expect(find.byType(PermissionCard), findsOneWidget);
      expect(find.text('git push'), findsOneWidget);

      await tester.tap(find.byKey(const ValueKey('permission-primary')));
      await _flush(tester);
      expect(socket.ofType('answer').single, {
        'type': 'answer',
        'request': 7,
        'option': 'allow',
      });

      // Another attached person answered first: theirs counts, and the card is gone with its
      // buttons, in its place who answered and with what.
      socket.frame(3, 'answered', {'request': 7, 'by': 'bo', 'option': 'deny'});
      await _flush(tester);
      expect(find.byType(PermissionCard), findsNothing);
      expect(find.text('Asks permission: Run a command'), findsOneWidget);
      expect(
        find.byKey(const ValueKey('permission-7-answered')),
        findsOneWidget,
      );
      expect(find.text('Answered by bo: deny'), findsOneWidget);
      expect(socket.ofType('answer'), hasLength(1));
    },
  );

  testWidgets('Interrupt shows only to a person who holds the right', (
    tester,
  ) async {
    final without = await _attach(tester);
    without.attached();
    without.frame(1, 'ready', {'busy': true});
    await _flush(tester);
    expect(find.byTooltip('Stop'), findsNothing);
    expect(find.byTooltip('Send'), findsOneWidget);
    await tester.pumpWidget(const SizedBox());

    final withRight = await _attach(tester, interrupt: true);
    withRight.attached();
    withRight.frame(1, 'ready', {'busy': true});
    await _flush(tester);
    await tester.tap(find.byTooltip('Stop'));
    await _flush(tester);
    expect(withRight.ofType('interrupt'), hasLength(1));
  });

  testWidgets('a person without charge.converse is offered no controls', (
    tester,
  ) async {
    final socket = await _attach(tester, converse: false);
    expect(socket.sent, isEmpty, reason: 'nothing is attached to');
    expect(find.byType(AttachView), findsNothing);
    expect(find.byTooltip('Stop'), findsNothing);
    expect(find.byKey(const ValueKey('charge-open-chat')), findsNothing);
    expect(find.textContaining('needs charge.converse'), findsOneWidget);
  });

  testWidgets('a dropped socket offers Reconnect from the last seq', (
    tester,
  ) async {
    final sockets = <FakeAttach>[];
    final board = _board(
      [_charge('operation:G')],
      attach: () {
        sockets.add(FakeAttach());
        return sockets.last;
      },
    );
    await _show(tester, _chargesHost(board));
    await tester.tap(find.byKey(const ValueKey('charge-operation:G')));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(const ValueKey('charge-open-chat')));
    await _flush(tester);
    final first = sockets.single;
    first.attached();
    first.frame(1, 'event', {'kind': 'text', 'text': 'one'});
    first.frame(2, 'event', {'kind': 'text', 'text': 'two'});
    first.frame(3, 'ready', {'busy': false});
    await _flush(tester);

    await first.drop();
    await _flush(tester);
    expect(find.text('Disconnected'), findsOneWidget);
    expect(find.byType(ChatProblemLine), findsOneWidget);
    await tester.tap(find.byKey(const ValueKey('attach-reconnect')));
    await _flush(tester);

    final second = sockets.last;
    expect(sockets, hasLength(2));
    expect(second.sent.single['type'], 'hello');
    expect(second.sent.single['after'], 3);
    // The Run replays from there; what was already shown is not shown twice.
    second.attached();
    second.frame(3, 'ready', {'busy': false});
    second.frame(4, 'event', {'kind': 'text', 'text': 'three'});
    await _flush(tester);
    expect(find.text('onetwo', findRichText: true), findsOneWidget);
    expect(find.text('three', findRichText: true), findsOneWidget);
    expect(find.byKey(const ValueKey('attach-reconnect')), findsNothing);
  });

  testWidgets('a refusal shows the gateway\'s own words and is final', (
    tester,
  ) async {
    final socket = await _attach(tester);
    socket.receive({
      'type': 'error',
      'code': 'forbidden',
      'message': 'You may no longer attach to that Run.',
    });
    await socket.drop();
    await _flush(tester);
    expect(find.text('You may no longer attach to that Run.'), findsOneWidget);
    expect(find.text('Not attached'), findsOneWidget);
    expect(find.byKey(const ValueKey('attach-reconnect')), findsNothing);
  });

  group('a message written while a permission request waits', () {
    const request = {
      'request': 7,
      'tool': 'Run a command',
      'detail': 'git push',
      'options': [
        {'id': 'allow', 'label': 'Allow once'},
        {'id': 'deny', 'label': 'Deny'},
      ],
    };

    Future<FakeAttach> asked(
      WidgetTester tester, {
      bool interrupt = false,
    }) async {
      final socket = await _attach(tester, interrupt: interrupt);
      socket.attached();
      socket.frame(1, 'turn', {'state': 'begun'});
      socket.frame(2, 'permission', request);
      socket.frame(3, 'ready', {'busy': true});
      await _flush(tester);
      return socket;
    }

    Future<void> queue(WidgetTester tester, String words) async {
      await tester.enterText(_field, words);
      await tester.sendKeyEvent(LogicalKeyboardKey.enter);
      await _flush(tester);
    }

    List<Object?> said(FakeAttach socket) => [
      for (final prompt in socket.ofType('prompt')) prompt['text'],
    ];

    testWidgets(
      'waits with the reason, answers nothing, and goes when the turn has ended',
      (tester) async {
        final socket = await asked(tester);
        await queue(tester, 'then run the tests');
        await queue(tester, 'and tell me');

        expect(said(socket), isEmpty);
        expect(socket.ofType('answer'), isEmpty);
        expect(find.byType(PermissionCard), findsOneWidget);
        expect(_textOf(tester, _field), '');
        expect(find.text('then run the tests'), findsOneWidget);
        expect(
          find.text(
            'The Run waits for an answer to its request. What you wrote goes '
            'when its turn has ended.',
          ),
          findsOneWidget,
        );

        await tester.tap(find.byKey(const ValueKey('permission-primary')));
        socket.frame(4, 'answered', {
          'request': 7,
          'by': 'operator',
          'option': 'allow',
        });
        await _flush(tester);
        expect(socket.ofType('answer').single['option'], 'allow');
        expect(said(socket), isEmpty, reason: 'its turn still runs');

        socket.frame(5, 'turn', {'state': 'ended'});
        await _flush(tester);
        expect(said(socket), ['then run the tests']);
        // The next one waits for the turn the first one starts.
        socket.frame(6, 'prompt', {'text': 'then run the tests'});
        await _flush(tester);
        expect(said(socket), hasLength(1));
        socket.frame(7, 'turn', {'state': 'begun'});
        socket.frame(8, 'turn', {'state': 'ended'});
        await _flush(tester);
        expect(said(socket), ['then run the tests', 'and tell me']);
        expect(find.byKey(const ValueKey('waiting-why')), findsNothing);
      },
    );

    testWidgets('can be edited and taken back while it waits', (tester) async {
      final socket = await asked(tester);
      await queue(tester, 'first');
      await queue(tester, 'second');
      await tester.tap(find.byTooltip('Edit queued message').first);
      await _flush(tester);
      await tester.pump(const Duration(seconds: 1));
      await tester.enterText(find.byKey(const Key('queued-text')), 'changed');
      await tester.tap(find.text('Save'));
      await _flush(tester);
      await tester.pump(const Duration(seconds: 1));
      await tester.tap(find.byTooltip('Remove queued message').last);
      await _flush(tester);
      await tester.pump(const Duration(seconds: 1));
      expect(find.text('second'), findsNothing);

      socket.frame(4, 'turn', {'state': 'ended'});
      await _flush(tester);
      expect(said(socket), ['changed']);
    });

    testWidgets('stays after an interrupt until the person sends it', (
      tester,
    ) async {
      final socket = await asked(tester, interrupt: true);
      await queue(tester, 'go on with this');
      await tester.tap(find.byTooltip('Stop'));
      socket.frame(4, 'interrupted', {'by': 'operator'});
      socket.frame(5, 'turn', {'state': 'ended'});
      await _flush(tester);
      expect(said(socket), isEmpty);
      expect(find.textContaining('the turn was interrupted'), findsOneWidget);
      await tester.tap(find.text('Send next'));
      await _flush(tester);
      expect(said(socket), ['go on with this']);
    });

    testWidgets('waits again when the Run refuses it', (tester) async {
      final socket = await asked(tester);
      await queue(tester, 'too much');
      socket.frame(4, 'turn', {'state': 'ended'});
      await _flush(tester);
      expect(said(socket), ['too much']);
      socket.frame(0, 'error', {
        'reason': 'too many prompts wait',
        'refused': 'prompt',
      });
      await _flush(tester);
      expect(find.text('Refused: too many prompts wait'), findsOneWidget);
      expect(find.byTooltip('Edit queued message'), findsOneWidget);
      expect(said(socket), hasLength(1), reason: 'the person sends it again');
    });

    testWidgets('is handed to the Station when the person leaves', (
      tester,
    ) async {
      final socket = await asked(tester);
      await queue(tester, 'for later');
      await tester.pumpWidget(const SizedBox());
      await _flush(tester);
      expect(
        [for (final frame in socket.sent) frame['type']],
        ['hello', 'prompt', 'detach'],
      );
      expect(socket.ofType('answer'), isEmpty);
    });

    testWidgets('to a Mission says that the answer sends it', (tester) async {
      final socket = FakeAttach();
      await _show(
        tester,
        AttachView(
          token: 't',
          target: const MissionTarget('G', 'm1'),
          connect: () => socket,
          canInterrupt: true,
        ),
      );
      socket.attached();
      socket.frame(1, 'permission', request);
      socket.frame(2, 'ready', {'busy': false});
      await _flush(tester);
      await queue(tester, 'use the other branch');
      expect(
        find.text(
          'The Run waits for an answer to its request. What you wrote goes to '
          'it once the request is answered.',
        ),
        findsOneWidget,
      );
      expect(find.textContaining('until you say'), findsNothing);
      expect(find.text('Send next'), findsNothing);
    });

    test('goes to a Mission once the request is answered', () async {
      final socket = FakeAttach();
      final attachment = Attachment(
        token: 't',
        target: const MissionTarget('G', 'm1'),
        connect: () => socket,
      )..connect();
      addTearDown(attachment.dispose);
      socket.attached();
      socket.frame(1, 'permission', request);
      socket.frame(2, 'ready', {'busy': true});
      await pumpEventQueue();
      attachment.prompt('use the other branch');
      expect(said(socket), isEmpty);
      // A Mission's Run says nothing of its turns, so the end of one is not waited for.
      socket.frame(3, 'answered', {'request': 7, 'by': 'bo', 'option': 'deny'});
      await pumpEventQueue();
      expect(said(socket), ['use the other branch']);
    });

    test(
      'is sent again when the connection was lost before it arrived',
      () async {
        final sockets = <FakeAttach>[];
        final attachment = Attachment(
          token: 't',
          target: const ChargeTarget('m'),
          connect: () {
            sockets.add(FakeAttach());
            return sockets.last;
          },
        )..connect();
        addTearDown(attachment.dispose);
        sockets.last.attached();
        sockets.last.frame(1, 'permission', request);
        sockets.last.frame(2, 'ready', {'busy': true});
        await pumpEventQueue();
        attachment.prompt('hello');
        sockets.last.frame(3, 'turn', {'state': 'ended'});
        await pumpEventQueue();
        expect(said(sockets.last), ['hello']);
        await sockets.last.drop();
        await pumpEventQueue();
        expect(attachment.phase, AttachPhase.dropped);

        attachment.reconnect();
        sockets.last.attached();
        sockets.last.frame(4, 'ready', {'busy': false});
        await pumpEventQueue();
        expect(said(sockets.last), ['hello']);
        // Once the Run has shown it, it is not sent again.
        sockets.last.frame(5, 'prompt', {'text': 'hello'});
        await sockets.last.drop();
        await pumpEventQueue();
        attachment.reconnect();
        sockets.last.attached();
        sockets.last.frame(6, 'ready', {'busy': false});
        await pumpEventQueue();
        expect(said(sockets.last), isEmpty);
      },
    );
  });

  testWidgets('a command the Run refused is shown and the attachment stands', (
    tester,
  ) async {
    final socket = await _attach(tester);
    socket.attached();
    socket.frame(1, 'ready', {'busy': false});
    socket.frame(0, 'error', {'reason': 'the prompt is too long'});
    socket.receive({
      'type': 'error',
      'code': 'busy',
      'message': 'Too many requests wait for the Station.',
    });
    await _flush(tester);
    expect(find.text('Refused: the prompt is too long'), findsOneWidget);
    expect(
      find.text('Too many requests wait for the Station.'),
      findsOneWidget,
    );
    expect(find.byType(Composer), findsOneWidget);
  });

  testWidgets('leaving the view detaches', (tester) async {
    final socket = await _attach(tester);
    socket.attached();
    socket.frame(1, 'ready', {'busy': false});
    await _flush(tester);
    await tester.pumpWidget(const SizedBox());
    await _flush(tester);
    expect(socket.ofType('detach'), hasLength(1));
    expect(socket.closed, isTrue);
  });

  testWidgets('the logbook tab reads the charge\'s logbook, newest first', (
    tester,
  ) async {
    final board = _board([_charge('operation:G')]);
    await _show(
      tester,
      _chargesHost(
        board,
        start: OoRoute(OoPage.charges)
            .withField('operation_id', 'G')
            .withField('tab', 'logbook'),
      ),
    );
    expect(find.text('Started a Run'), findsOneWidget);
    expect(find.text('woke on a timer'), findsOneWidget);
    await tester.tap(find.byKey(const ValueKey('charge-tab-decisions')));
    await _flush(tester);
    expect(find.text('woke on a timer'), findsOneWidget);
    expect(find.text('Started a Run'), findsNothing);
  });

  group('a Mission\'s live Run', () {
    Future<List<FakeAttach>> detail(
      WidgetTester tester,
      List<String> actions,
    ) async {
      final sockets = <FakeAttach>[];
      final board = _board(
        const [],
        attach: () {
          sockets.add(FakeAttach());
          return sockets.last;
        },
      );
      board.userSession = UserSessionSummary(
        personId: 'ana',
        name: 'ana',
        displayName: null,
        groups: const [],
        expiresAt: 0,
        operations: [UserOperationAccess(operationId: 'G', actions: actions)],
      );
      await _show(
        tester,
        _Host(
          chat: _chat(board),
          page: (_, _) => MissionDetail(
            board: board,
            route: const OoRoute(OoPage.missions).withField('tab', 'live'),
            mission: const MissionGroup(
              operationId: 'G',
              missionId: 'm1',
              runs: [
                RunSummary(
                  operationId: 'G',
                  missionId: 'm1',
                  runId: 's1',
                  state: 'working',
                  sequence: 1,
                  stationId: 'hq',
                  agent: '009',
                ),
              ],
            ),
            pages: const [OoPage.missions],
            onRoute: (_) {},
            onOpenRun: (_) {},
            onClose: () {},
          ),
        ),
      );
      return sockets;
    }

    testWidgets('is offered under mission.control and opens in the chat', (
      tester,
    ) async {
      final sockets = await detail(tester, ['mission.read', 'mission.control']);
      expect(find.text('Live Run'), findsWidgets);
      expect(sockets, isEmpty, reason: 'nothing attaches until it is opened');
      await tester.tap(find.byKey(const ValueKey('attach-open-chat')));
      await _flush(tester);
      expect(sockets.single.sent.single, {
        'type': 'hello',
        'token': 'user-token',
        'mission': {'operation': 'G', 'mission': 'm1'},
      });
      sockets.single.attached();
      sockets.single.frame(1, 'event', {'kind': 'text', 'text': 'On it.'});
      sockets.single.frame(2, 'ready', {'busy': true});
      await _flush(tester);
      // The Run is talked to in the chat panel, which names the Agent on it.
      expect(
        find.descendant(
          of: find.byType(ChatPanel),
          matching: find.byType(AttachView),
        ),
        findsOneWidget,
      );
      expect(find.text('009'), findsWidgets);
      expect(
        find.descendant(
          of: find.byType(ChatTranscript),
          matching: find.byType(ChatAvatar),
        ),
        findsOneWidget,
      );
      expect(find.byType(MessageBox), findsOneWidget);
      expect(find.byTooltip('Stop'), findsOneWidget);
    });

    testWidgets('is not offered without mission.control', (tester) async {
      final sockets = await detail(tester, ['mission.read']);
      expect(find.text('Live Run'), findsNothing);
      expect(sockets, isEmpty);
    });
  });

  group('the chat\'s "Talking to" picker', () {
    /// A chat for a person who holds `charge.converse` on Operation G's and the Station's
    /// charges, and `mission.control` on Operation G but only `mission.read` on H.
    Future<(MoneypennyChat, List<FakeAttach>)> open(WidgetTester tester) async {
      final sockets = <FakeAttach>[];
      final board = _board(
        [
          _charge('m', converse: false),
          _charge('operation:G'),
          _charge('station:worker', interrupt: true),
        ],
        attach: () {
          sockets.add(FakeAttach());
          return sockets.last;
        },
      );
      board.userSession = const UserSessionSummary(
        personId: 'ana',
        name: 'ana',
        displayName: null,
        groups: [],
        expiresAt: 0,
        operations: [
          UserOperationAccess(
            operationId: 'G',
            actions: ['mission.read', 'mission.control'],
          ),
          UserOperationAccess(operationId: 'H', actions: ['mission.read']),
        ],
      );
      RunSummary run(String operation, String mission, String state) =>
          RunSummary(
            operationId: operation,
            missionId: mission,
            runId: '$mission-run',
            state: state,
            sequence: 1,
            stationId: 'hq',
            agent: '009',
          );
      board.runs = [
        run('G', 'm1', 'working'),
        run('H', 'm2', 'working'),
        run('G', 'm3', 'done'),
      ];
      final chat = _chat(board);
      await _show(
        tester,
        _Host(
          chat: chat,
          page: (_, _) => const Center(child: Text('the page')),
        ),
      );
      return (chat, sockets);
    }

    Future<void> choose(WidgetTester tester, String id) async {
      await tester.tap(find.byKey(const ValueKey('talking-to')));
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(ValueKey('talking-to-$id')));
      await _flush(tester);
    }

    testWidgets('lists only what the person may attach to', (tester) async {
      await open(tester);
      await tester.tap(find.byKey(const ValueKey('talking-to')));
      await tester.pumpAndSettle();
      for (final id in [
        'moneypenny',
        'charge:operation:G',
        'charge:station:worker',
        'mission:G/m1',
      ]) {
        expect(
          find.byKey(ValueKey('talking-to-$id')),
          findsOneWidget,
          reason: id,
        );
      }
      // No charge.converse on M's, no mission.control on H, and a finished Mission has
      // no Run to talk to.
      for (final id in ['charge:m', 'mission:H/m2', 'mission:G/m3']) {
        expect(
          find.byKey(ValueKey('talking-to-$id')),
          findsNothing,
          reason: id,
        );
      }
      expect(find.text('Charges'), findsOneWidget);
      expect(find.text('Mission Runs'), findsOneWidget);
      expect(find.textContaining('Session'), findsNothing);
      expect(find.textContaining('Watch'), findsNothing);
    });

    testWidgets('while the chat talks to a Run, her menu says only where the '
        'panel sits', (tester) async {
      final (chat, _) = await open(tester);
      await choose(tester, 'charge:operation:G');
      expect(chat.talking, isNotNull);
      await tester.tap(find.byTooltip('Moneypenny menu'));
      await tester.pumpAndSettle();
      expect(find.text('Dock on the left'), findsOneWidget);
      expect(find.text('Float over the page'), findsOneWidget);
      for (final hers in ['New conversation', 'Export conversation']) {
        expect(find.text(hers, findRichText: true), findsNothing, reason: hers);
      }
      expect(find.byTooltip('New conversation'), findsNothing);
      expect(find.byType(PopupMenuDivider), findsNothing);
      await tester.sendKeyEvent(LogicalKeyboardKey.escape);
      await tester.pumpAndSettle();
    });

    testWidgets(
      'choosing a charge attaches; Moneypenny detaches and keeps her draft',
      (tester) async {
        final (chat, sockets) = await open(tester);
        chat.message.text = 'half a thought';
        await tester.pumpAndSettle();
        expect(
          sockets,
          isEmpty,
          reason: 'nothing attaches until one is chosen',
        );

        await choose(tester, 'charge:operation:G');
        expect(sockets.single.sent.single, {
          'type': 'hello',
          'token': 'user-token',
          'charge': 'operation:G',
        });
        sockets.single.attached();
        sockets.single.frame(1, 'event', {
          'kind': 'text',
          'text': 'Hello from G.',
        });
        sockets.single.frame(2, 'ready', {'busy': false});
        await _flush(tester);
        expect(find.byType(AttachView), findsOneWidget);
        expect(find.text('Hello from G.', findRichText: true), findsOneWidget);
        // Her conversation is under it, out of view, and her draft is not in the Run's box.
        expect(find.widgetWithText(TextField, 'half a thought'), findsNothing);
        expect(find.byTooltip('New conversation'), findsNothing);

        await choose(tester, 'moneypenny');
        expect(sockets.single.ofType('detach'), hasLength(1));
        expect(sockets.single.closed, isTrue);
        expect(find.byType(AttachView), findsNothing);
        expect(
          find.widgetWithText(TextField, 'half a thought'),
          findsOneWidget,
        );
        expect(chat.message.text, 'half a thought');
        expect(find.byTooltip('New conversation'), findsOneWidget);
      },
    );

    testWidgets(
      "a Mission's live Run is chosen the same way, and a refusal shows in the chat",
      (tester) async {
        final (_, sockets) = await open(tester);
        await choose(tester, 'mission:G/m1');
        expect(sockets.single.sent.single, {
          'type': 'hello',
          'token': 'user-token',
          'mission': {'operation': 'G', 'mission': 'm1'},
        });
        sockets.single.receive({
          'type': 'error',
          'code': 'forbidden',
          'message': 'You may no longer attach to that Run.',
        });
        await sockets.single.drop();
        await _flush(tester);
        expect(
          find.descendant(
            of: find.byType(ChatPanel),
            matching: find.text('You may no longer attach to that Run.'),
          ),
          findsOneWidget,
        );
        expect(find.byType(ChatProblemLine), findsOneWidget);
      },
    );

    testWidgets("the Charges page's Live tab opens the chat on that charge", (
      tester,
    ) async {
      final socket = await _attach(tester);
      expect(socket.sent.single['charge'], 'operation:G');
      expect(
        find.descendant(
          of: find.byKey(const ValueKey('talking-to')),
          matching: find.text('Operation G'),
        ),
        findsOneWidget,
      );
    });
  });

  test('a charge is told as the gateway lists it', () {
    final charge = ChargeSummary.fromJson(
      _charge('operation:G', interrupt: true),
    );
    expect(charge.title, 'Operation G');
    expect(charge.operationId, 'G');
    expect(charge.state, 'running');
    expect(chargeRouteFields('station:worker'), {'station_id': 'worker'});
    expect(chargeRouteFields('m'), {'charge': 'm'});
  });
}

String _textOf(WidgetTester tester, Finder field) =>
    tester.widget<TextField>(field).controller!.text;

/// Lets what the fake socket sent arrive and the page settle: a Run taking a turn shows
/// a progress bar that never stops, so `pumpAndSettle` would not return.
Future<void> _flush(WidgetTester tester) async {
  await tester.pump();
  await tester.pump(const Duration(milliseconds: 400));
}
