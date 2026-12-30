import 'dart:convert';
import 'dart:io';

import 'package:coqui_acp_chat_ui/coqui_acp_chat_ui.dart'
    show ChatTranscript, ChatTranscriptState, MessageBox, VersionedEntry;
import 'package:flutter/gestures.dart' show PointerDeviceKind;
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:outer_office/assistant/assistant_controller.dart';
import 'package:outer_office/assistant/assistant_panel.dart';
import 'package:outer_office/assistant/assistant_view.dart' show ViewLimits;
import 'package:outer_office/assistant/chat_entries.dart';
import 'package:outer_office/assistant/chat_look.dart';
import 'package:outer_office/assistant/chat_parts.dart' show ChatAvatar;
import 'package:outer_office/charges/attach_view.dart';
import 'package:outer_office/charges/attachment.dart';

import 'charges_test.dart' show FakeAttach;
import 'chat_stream_support.dart';
import 'looks.dart';
import 'polish_test.dart' show FakeChannel;

// The chat draws only the entries that changed, so each thing a renderer reads has to reach the
// drawn chat when it changes: an entry's own words and data (its version), and what a renderer
// reads beside the entry (the renderers object). Each test changes one in the controller, or in
// what the panel is given, and looks at what is drawn.

AssistantEntry _said(
  String role,
  String text, [
  double at = 1,
  Map<String, Object?>? data,
]) => AssistantEntry(role: role, text: text, at: at, data: data);

VersionedEntry _v(Object? entry) => entry as VersionedEntry;

Map<String, Object?> _json(
  String role,
  String text,
  double at, [
  Map<String, Object?>? data,
]) => {'role': role, 'text': text, 'at': at, 'data': ?data};

Map<String, Object?> _proposal(String id, {String status = 'pending'}) => {
  'id': id,
  'tool': 'propose_station_settings',
  'summary': 'Set Station worker limits',
  'request': {
    'method': 'PUT',
    'path': '/v1/user/stations/worker/settings',
    'body': {'max_concurrent_missions': 6},
  },
  'needs': {'action': 'station.configure', 'on': 'station:worker'},
  'status': status,
  'result': status == 'done' ? 'AI6 answered 200' : null,
};

/// One theme object for each theme, so that a test that changes what the panel is given does not
/// also give the app another theme.
final _themes = <OoSide, ThemeData>{};

ThemeData _theme(OoSide id) => _themes[id] ??= ooTheme(id);

/// What the panel is given, which a test changes while the chat stays open.
class _Given {
  _Given({this.theme = OoSide.officeDark, this.textWidth, this.onOpen});

  final OoSide theme;
  final double? textWidth;
  final void Function(String link)? onOpen;
}

/// A chat on [entries], with what the panel is given in [given].
Future<(AssistantController, FakeChannel, ValueNotifier<_Given>)> _open(
  WidgetTester tester,
  List<Map<String, Object?>> entries, {
  bool busy = false,
  Size size = const Size(1000, 900),
  Map<String, Object?> ready = const {},
  _Given? given,
}) async {
  tester.view.physicalSize = size;
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.reset);
  final channel = FakeChannel();
  final controller = AssistantController(token: 't', connect: () => channel);
  addTearDown(controller.dispose);
  final props = ValueNotifier(given ?? _Given());
  addTearDown(props.dispose);
  await tester.pumpWidget(
    ValueListenableBuilder(
      valueListenable: props,
      builder: (context, props, _) => MaterialApp(
        theme: _theme(props.theme),
        home: Scaffold(
          body: AssistantPanel(
            controller: controller,
            textWidth: props.textWidth,
            onOpen: props.onOpen,
          ),
        ),
      ),
    ),
  );
  channel.answer({
    'type': 'ready',
    'conversation': 'c-1',
    'busy': busy,
    'entries': entries,
    ...ready,
  });
  await tester.pump();
  await tester.pump(const Duration(milliseconds: 100));
  return (controller, channel, props);
}

/// Frames for a chat that never settles: her working row pulses while she answers.
Future<void> _frames(WidgetTester tester) async {
  for (var i = 0; i < 6; i++) {
    await tester.pump(const Duration(milliseconds: 100));
  }
}

Future<void> _flush(WidgetTester tester) async {
  await tester.pump();
  await tester.pump(const Duration(milliseconds: 100));
}

void main() {
  group('an entry made again at each build', () {
    final entries = [
      _said('person', 'Question'),
      _said('tools', 'a', 2, {
        'source': 'a',
        'ok': true,
        'scope': {'operation_id': 'G'},
      }),
      _said('moneypenny', 'Answer', 3),
      _said('proposal', 'Set limits', 4, _proposal('p1')),
    ];

    test('is the same entry when nothing it draws changed', () {
      final first = ooChatEntries(entries, busy: false);
      final again = ooChatEntries([...entries], busy: false);
      expect(first.length, again.length);
      for (var i = 0; i < first.length; i++) {
        final a = first[i] as VersionedEntry;
        final b = again[i] as VersionedEntry;
        expect(identical(a, b), isFalse, reason: 'made again');
        expect(b.key, a.key, reason: 'entry $i');
        expect(b.version, a.version, reason: 'entry $i');
      }
    });

    test('is the same entry when its data is equal and another object', () {
      final copy = [
        for (final e in entries)
          AssistantEntry(
            role: e.role,
            text: e.text,
            at: e.at,
            data: e.data == null
                ? null
                : {for (final f in e.data!.entries) f.key: f.value},
          ),
      ];
      final first = ooChatEntries(entries, busy: false);
      final again = ooChatEntries(copy, busy: false);
      for (var i = 0; i < first.length; i++) {
        expect(
          (again[i] as VersionedEntry).version,
          (first[i] as VersionedEntry).version,
          reason: 'entry $i',
        );
      }
    });

    test('is another version for each thing the renderers read of it', () {
      final proposal = entries.last;
      final changes = <String, AssistantEntry>{
        'its text': _said('proposal', 'Set other', 4, proposal.data),
        'its time': _said('proposal', 'Set limits', 5, proposal.data),
        'its role': _said('notice', 'Set limits', 4, proposal.data),
        'a proposal decided': proposal.withData(
          _proposal('p1', status: 'done'),
        ),
        'a proposal withdrawn': proposal.withData(
          _proposal('p1', status: 'cancelled'),
        ),
        'a field deep in its data': proposal.withData({
          ...proposal.data!,
          'request': {
            ...(proposal.data!['request'] as Map).cast<String, Object?>(),
            'body': {'max_concurrent_missions': 7},
          },
        }),
      };
      final before = _v(
        ooChatEntries(entries, busy: false).whereType<OoEntry>().last,
      );
      for (final MapEntry(key: what, value: changed) in changes.entries) {
        final after = _v(
          ooChatEntries([
            ...entries.sublist(0, 3),
            changed,
          ], busy: false).whereType<OoEntry>().last,
        );
        expect(after.version, isNot(before.version), reason: what);
        if (what != 'its role') {
          expect(after.key, before.key, reason: '$what keeps its key');
        }
      }
    });

    test(
      'keeps an entry with an ID under its key when others come before it',
      () {
        final before = _v(
          ooChatEntries(entries, busy: false).whereType<OoEntry>().last,
        );
        final after = _v(
          ooChatEntries([
            _said('person', 'Earlier', 0),
            ...entries,
          ], busy: false).whereType<OoEntry>().last,
        );
        expect(before.key, ('proposal', 'p1'));
        expect(after.key, before.key);
      },
    );

    test('the row of sources: a read that arrives, the turn ending and its '
        'time are told apart as they should be', () {
      final read = _said('tools', 'b', 2.5, {
        'source': 'b',
        'ok': false,
        'scope': <String, Object?>{},
        'reason': 'no',
      });
      VersionedEntry sources(List<AssistantEntry> list, {bool busy = false}) =>
          ooChatEntries(list, busy: busy).whereType<OoSources>().single;
      final one = sources(entries.sublist(0, 3), busy: true);
      final two = sources([
        ...entries.sublist(0, 2),
        read,
        entries[2],
      ], busy: true);
      expect(two.key, one.key);
      expect(two.version, isNot(one.version), reason: 'a read arrived');
      expect(
        sources(entries.sublist(0, 3)).version,
        isNot(one.version),
        reason: 'the turn is over',
      );
      expect(
        sources([
          for (final e in entries.sublist(0, 3))
            AssistantEntry(role: e.role, text: e.text, at: e.at, data: e.data),
          _said('moneypenny', 'later', 9),
        ], busy: true).version,
        one.version,
        reason: 'the conversation going on does not change a row',
      );
    });

    test('a note of earlier entries is the same note while its count is', () {
      final first = _v(ooChatEntries(entries, busy: false, earlier: 7).first);
      final again = _v(
        ooChatEntries([...entries], busy: false, earlier: 7).first,
      );
      final more = _v(ooChatEntries(entries, busy: false, earlier: 8).first);
      expect(again.key, first.key);
      expect(again.version, first.version);
      expect(more.version, isNot(first.version));
    });

    test('a plain OoEntry with no key says it has no version', () {
      expect(OoEntry(entries.first).key, isNull);
      expect(OoEntry(entries.first).version, isNull);
    });
  });

  group("Moneypenny's chat follows the controller", () {
    testWidgets('a proposal decided, expired, held or refused is drawn as it '
        'now stands', (tester) async {
      final (_, channel, _) = await _open(tester, [
        _json('person', 'Do it', 1),
        _json('proposal', 'Set limits', 2, _proposal('p1')),
        _json('moneypenny', 'Waiting.', 3),
      ]);
      expect(find.text('Waiting for you'), findsOneWidget);
      for (final (status, word) in const [
        ('done', 'Applied'),
        ('failed', 'Refused'),
        ('held', 'Held, nothing was applied'),
        ('expired', 'Expired, nothing changed'),
        ('cancelled', 'Cancelled'),
      ]) {
        channel.answer({
          'type': 'proposal',
          'proposal': _proposal('p1', status: status),
        });
        await _flush(tester);
        expect(find.text(word), findsOneWidget, reason: status);
        expect(find.text('Waiting for you'), findsNothing, reason: status);
      }
    });

    testWidgets('a proposal decided while an answer streams after it', (
      tester,
    ) async {
      final (_, channel, _) = await _open(tester, [
        _json('person', 'Do it', 1),
        _json('proposal', 'Set limits', 2, _proposal('p1')),
        _json('moneypenny', 'Waiting', 3),
      ], busy: true);
      channel
        ..answer({'type': 'append', 'text': ' still'})
        ..answer({
          'type': 'proposal',
          'proposal': _proposal('p1', status: 'done'),
        })
        ..answer({'type': 'append', 'text': ' going'});
      await _flush(tester);
      expect(find.text('Applied'), findsOneWidget);
      expect(
        find.text('Waiting still going', findRichText: true),
        findsOneWidget,
      );
    });

    testWidgets('a request for permission answered is drawn as answered', (
      tester,
    ) async {
      Map<String, Object?> ask(String status) => {
        'id': 'ask-1',
        'title': 'Run the tests',
        'kind': 'execute',
        'input': 'cargo test',
        'status': status,
        'allow_label': 'Allow once',
        'refuse_label': 'Refuse',
      };
      final (_, channel, _) = await _open(tester, [
        _json('person', 'Test it', 1),
        _json('permission', 'Run the tests', 2, ask('pending')),
      ]);
      expect(find.text('Allow once'), findsOneWidget);
      channel.answer({'type': 'permission', 'permission': ask('allowed')});
      await _flush(tester);
      expect(find.text('Allow once'), findsNothing);
      expect(find.text('Allowed'), findsOneWidget);
    });

    testWidgets('the row of sources counts a read that arrives and stops '
        'saying it is checking when the answer ends', (tester) async {
      Map<String, Object?> read(String source) => {
        'source': source,
        'ok': true,
        'scope': <String, Object?>{},
      };
      final (_, channel, _) = await _open(tester, [
        _json('person', 'What changed?', 1),
        _json('tools', 'stations', 2, read('stations')),
      ], busy: true);
      expect(find.text('Checking sources… (1)'), findsOneWidget);
      channel.answer({
        'type': 'entry',
        'entry': _json('tools', 'briefs', 3, read('briefs')),
      });
      await _flush(tester);
      expect(find.text('Checking sources… (2)'), findsOneWidget);
      channel
        ..answer({'type': 'entry', 'entry': _json('moneypenny', 'Nothing.', 4)})
        ..answer({'type': 'busy', 'busy': false});
      await _flush(tester);
      expect(find.text('Sources checked (2)'), findsOneWidget);
      expect(find.textContaining('Checking sources'), findsNothing);
    });

    testWidgets('a proposal says which agent it came from when the controller '
        'says the conversation runs on the person\'s own', (tester) async {
      final (controller, channel, _) = await _open(tester, [
        _json('person', 'Do it', 1),
        _json('proposal', 'Set limits', 2, _proposal('p1')),
      ]);
      expect(find.byKey(const ValueKey('proposal-origin')), findsNothing);
      // Nothing of any entry changes, and the controller says something else.
      controller.runner = const AssistantRunner.ownAgent('link-1');
      channel.answer({'type': 'busy', 'busy': false});
      await _flush(tester);
      expect(find.byKey(const ValueKey('proposal-origin')), findsOneWidget);
      controller.runner = const AssistantRunner.pool();
      channel.answer({'type': 'busy', 'busy': false});
      await _flush(tester);
      expect(find.byKey(const ValueKey('proposal-origin')), findsNothing);
    });

    testWidgets('a view is held to the bounds the controller holds', (
      tester,
    ) async {
      final table = jsonDecode(
        File('test/fixtures/assistant_views.json').readAsStringSync(),
      )['valid']['table'];
      final (controller, channel, _) = await _open(tester, [
        _json('person', 'Show me', 1),
        _json('view', '', 2, {'id': 'v1', 'view': table}),
      ]);
      expect(find.text('View refused'), findsNothing);
      controller.viewLimits = const ViewLimits(rows: 1);
      channel.answer({'type': 'busy', 'busy': false});
      await _flush(tester);
      expect(find.text('View refused'), findsOneWidget);
      controller.viewLimits = const ViewLimits();
      channel.answer({'type': 'busy', 'busy': false});
      await _flush(tester);
      expect(find.text('View refused'), findsNothing);
    });

    testWidgets('an app page a card points to opens only once the panel is '
        'given what opens it', (tester) async {
      final opened = <String>[];
      final (_, _, props) = await _open(tester, [
        _json('person', 'Show me', 1),
        _json('navigation', 'Look here', 2, {
          'id': 'nav-1',
          'route': {'page': 'audit', 'operation_id': 'G'},
          'label': 'Look here',
        }),
      ]);
      expect(find.text('Open'), findsNothing);
      props.value = _Given(onOpen: opened.add);
      await _flush(tester);
      expect(find.text('Open'), findsOneWidget);
      await tester.tap(find.text('Open'));
      expect(opened, hasLength(1));
      final other = <String>[];
      props.value = _Given(onOpen: other.add);
      await _flush(tester);
      await tester.tap(find.text('Open'));
      expect(opened, hasLength(1), reason: 'the old one is not called');
      expect(other, hasLength(1));
    });

    testWidgets('the theme chosen while the chat is open draws every entry in '
        'its own colours', (tester) async {
      final (_, channel, props) = await _open(tester, [
        _json('person', 'Hello', 1),
        _json('moneypenny', 'Hi there.', 2),
        _json('proposal', 'Set limits', 3, _proposal('p1')),
      ], busy: true);
      Color answerColour() => tester
          .widget<MessageBox>(
            find
                .ancestor(
                  of: find.text('Hi there.', findRichText: true),
                  matching: find.byType(MessageBox),
                )
                .first,
          )
          .color;
      const first = OoSide.officeDark;
      final second = OoSide.values.firstWhere(
        (id) => id.tokens.raised != first.tokens.raised,
      );
      expect(answerColour(), first.tokens.raised);
      props.value = _Given(theme: second);
      await _frames(tester);
      expect(answerColour(), second.tokens.raised);
      channel.answer({'type': 'append', 'text': 'x'});
      await _flush(tester);
      expect(answerColour(), second.tokens.raised);
      props.value = _Given(theme: first);
      await _frames(tester);
      expect(answerColour(), first.tokens.raised);
    });

    testWidgets('the width the panel is given moves what was drawn', (
      tester,
    ) async {
      // Long enough to fill either width: a short answer is only as wide as its words.
      final answer = List.filled(40, 'word').join(' ');
      final (_, _, props) = await _open(
        tester,
        [_json('person', 'Hello', 1), _json('moneypenny', answer, 2)],
        size: const Size(1400, 900),
        given: _Given(textWidth: 400),
      );
      double width() => tester
          .getSize(
            find
                .ancestor(
                  of: find.text(answer, findRichText: true),
                  matching: find.byType(MessageBox),
                )
                .first,
          )
          .width;
      expect(width(), lessThanOrEqualTo(400));
      props.value = _Given(textWidth: 700);
      await _flush(tester);
      expect(width(), greaterThan(400));
      expect(width(), lessThanOrEqualTo(700));
    });

    testWidgets('older entries that were not sent are told, and the count '
        'follows', (tester) async {
      final (_, channel, _) = await _open(
        tester,
        [_json('person', 'Hello', 1)],
        ready: {'earlier': 40},
      );
      expect(find.text('40 earlier entries are not shown.'), findsOneWidget);
      channel.answer({
        'type': 'ready',
        'conversation': 'c-1',
        'busy': false,
        'entries': [_json('person', 'Hello', 1)],
        'earlier': 41,
      });
      await _flush(tester);
      expect(find.text('41 earlier entries are not shown.'), findsOneWidget);
      expect(find.text('40 earlier entries are not shown.'), findsNothing);
    });

    testWidgets('a character that draws as nothing is shown, in an entry that '
        'was kept as well as in one that grew', (tester) async {
      final (_, channel, _) = await _open(tester, [
        _json('person', 'a​b', 1),
        _json('moneypenny', 'c​d', 2),
      ], busy: true);
      expect(find.text('a<U+200B>b'), findsOneWidget);
      channel.answer({'type': 'append', 'text': ' e​f'});
      await _flush(tester);
      expect(find.text('a<U+200B>b'), findsOneWidget);
    });

    testWidgets('on a phone, a long conversation and an answer that grows go '
        'over only what changed', (tester) async {
      final all = history(120)..removeLast();
      all.add(_json('moneypenny', 'Streaming:', 9999));
      final (_, channel, _) = await _open(
        tester,
        all,
        busy: true,
        size: const Size(390, 844),
      );
      await settle(tester);
      final fold = tester
          .state<ChatTranscriptState>(find.byType(ChatTranscript))
          .fold;
      final visited = fold.visited;
      for (var i = 0; i < 5; i++) {
        channel.answer({'type': 'append', 'text': ' piece $i'});
        await tester.pump();
      }
      expect((fold.visited - visited) / 5, lessThan(15));
      expect(
        find.textContaining('piece 4', findRichText: true),
        findsOneWidget,
      );
    });

    testWidgets('a selection of an earlier message survives an answer that '
        'grows, and Select all and Ctrl+C copy what has streamed', (
      tester,
    ) async {
      String? copied;
      tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(
        SystemChannels.platform,
        (call) async {
          if (call.method == 'Clipboard.setData') {
            copied = (call.arguments as Map)['text'] as String;
          }
          return null;
        },
      );
      addTearDown(
        () => tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(
          SystemChannels.platform,
          null,
        ),
      );
      final (_, channel, _) = await _open(tester, [
        _json('person', 'first question', 1),
        _json('moneypenny', 'the first answer', 2),
        _json('person', 'second question', 3),
        _json('moneypenny', 'growing', 4),
      ], busy: true);
      final start =
          tester.getTopLeft(find.text('first question')) + const Offset(1, 5);
      final end =
          tester.getBottomRight(
            find.text('the first answer', findRichText: true),
          ) -
          const Offset(1, 5);
      final gesture = await tester.startGesture(
        start,
        kind: PointerDeviceKind.mouse,
      );
      await tester.pump();
      await gesture.moveTo(end);
      await tester.pump();
      await gesture.up();
      await tester.pump();
      for (var i = 0; i < 3; i++) {
        channel.answer({'type': 'append', 'text': ' more$i'});
        await tester.pump();
      }
      Future<void> copy() async {
        await tester.sendKeyDownEvent(LogicalKeyboardKey.controlLeft);
        await tester.sendKeyEvent(LogicalKeyboardKey.keyC);
        await tester.sendKeyUpEvent(LogicalKeyboardKey.controlLeft);
        await tester.pump();
      }

      await copy();
      expect(copied, contains('first question'));
      expect(copied, contains('the first answer'));
      expect(copied, isNot(contains('second question')));

      await tester.sendKeyDownEvent(LogicalKeyboardKey.controlLeft);
      await tester.sendKeyEvent(LogicalKeyboardKey.keyA);
      await tester.sendKeyUpEvent(LogicalKeyboardKey.controlLeft);
      await tester.pump();
      await copy();
      expect(copied, contains('growing more0 more1 more2'));
      expect(copied, contains('first question'));
    });
  });

  group("an attached Run's view follows the Run", () {
    Future<FakeAttach> attach(
      WidgetTester tester, {
      String? agent = '007',
      ValueNotifier<String?>? name,
    }) async {
      tester.view.physicalSize = const Size(1000, 900);
      tester.view.devicePixelRatio = 1;
      addTearDown(tester.view.reset);
      final socket = FakeAttach();
      await tester.pumpWidget(
        MaterialApp(
          theme: ooTheme(OoSide.officeDark),
          home: Scaffold(
            body: ValueListenableBuilder(
              valueListenable: name ?? ValueNotifier<String?>(agent),
              builder: (context, agent, _) => AttachView(
                token: 't',
                target: const ChargeTarget('operation:G'),
                connect: () => socket,
                canInterrupt: true,
                agent: agent,
                me: const {'ana'},
              ),
            ),
          ),
        ),
      );
      socket.attached();
      return socket;
    }

    testWidgets('a request is a card while the Run can be answered and words '
        'once it cannot', (tester) async {
      final socket = await attach(tester);
      socket
        ..frame(1, 'prompt', {'from': 'ana', 'text': 'go'})
        ..frame(2, 'permission', {
          'request': 7,
          'tool': 'Run a command',
          'detail': 'git push',
          'options': [
            {'id': 'allow', 'label': 'Allow once'},
            {'id': 'deny', 'label': 'Deny'},
          ],
        })
        ..frame(3, 'ready', {'busy': true});
      await _flush(tester);
      expect(find.byKey(const ValueKey('permission-primary')), findsOneWidget);
      // The Run closes: no entry of the request changed, and the card has no buttons now.
      socket.frame(4, 'closed', {'reason': 'done'});
      await _flush(tester);
      expect(find.byKey(const ValueKey('permission-primary')), findsNothing);
      expect(find.text('Asks permission: Run a command'), findsOneWidget);
    });

    testWidgets('a request answered by another person is words with who '
        'answered, while the answer streams on', (tester) async {
      final socket = await attach(tester);
      socket
        ..frame(1, 'permission', {
          'request': 7,
          'tool': 'Run a command',
          'detail': 'git push',
          'options': [
            {'id': 'allow', 'label': 'Allow once'},
          ],
        })
        ..frame(2, 'ready', {'busy': true})
        ..frame(3, 'event', {'kind': 'text', 'text': 'Running'});
      await _flush(tester);
      expect(find.byKey(const ValueKey('permission-primary')), findsOneWidget);
      socket
        ..frame(4, 'answered', {'request': 7, 'by': 'bo', 'option': 'allow'})
        ..frame(5, 'event', {'kind': 'text', 'text': 'After'})
        ..frame(6, 'event', {'kind': 'text', 'text': ' that'});
      await _flush(tester);
      expect(find.byKey(const ValueKey('permission-primary')), findsNothing);
      expect(find.text('Answered by bo: allow'), findsOneWidget);
      expect(find.text('After that', findRichText: true), findsOneWidget);
    });

    testWidgets('the Agent named by the view labels the messages it draws', (
      tester,
    ) async {
      final name = ValueNotifier<String?>('007');
      addTearDown(name.dispose);
      final socket = await attach(tester, name: name);
      socket
        ..frame(1, 'event', {'kind': 'text', 'text': 'Hello'})
        ..frame(2, 'ready', {'busy': false});
      await _flush(tester);
      expect(tester.widget<ChatAvatar>(find.byType(ChatAvatar)).label, '007');
      name.value = '008';
      await _flush(tester);
      expect(tester.widget<ChatAvatar>(find.byType(ChatAvatar)).label, '008');
    });

    testWidgets('pieces of one answer are one message that grows, and a '
        'person\'s own prompts read as theirs', (tester) async {
      final socket = await attach(tester);
      socket
        ..frame(1, 'prompt', {'from': 'ana', 'text': 'go'})
        ..frame(2, 'event', {'kind': 'text', 'text': 'One'});
      await _flush(tester);
      var seq = 2;
      for (final piece in [' two', ' three', ' four']) {
        socket.frame(++seq, 'event', {'kind': 'text', 'text': piece});
        await _flush(tester);
      }
      expect(
        find.text('One two three four', findRichText: true),
        findsOneWidget,
      );
      expect(find.text('You'), findsOneWidget);
    });
  });

  test('the look of a theme is one object for the same width and centring', () {
    final tokens = OoSide.officeDark.tokens;
    expect(identical(ooChatLook(tokens), ooChatLook(tokens)), isTrue);
    expect(
      identical(ooChatLook(tokens, width: 500), ooChatLook(tokens, width: 500)),
      isTrue,
    );
    expect(
      identical(ooChatLook(tokens, width: 500), ooChatLook(tokens, width: 600)),
      isFalse,
    );
    expect(
      identical(ooChatLook(tokens), ooChatLook(tokens, centred: true)),
      isFalse,
    );
    final other = OoSide.values
        .firstWhere((id) => id.tokens.raised != tokens.raised)
        .tokens;
    expect(identical(ooChatLook(tokens), ooChatLook(other)), isFalse);
  });
}
