import 'package:coqui_acp_chat_ui/coqui_acp_chat_ui.dart' show ChatTranscript;
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:outer_office/assistant/assistant_controller.dart';
import 'package:outer_office/assistant/assistant_panel.dart';
import 'package:outer_office/assistant/chat_layout.dart';
import 'package:outer_office/assistant/chat_window.dart';
import 'package:outer_office/charges/attach_view.dart';
import 'package:outer_office/charges/attachment.dart';

import 'charges_test.dart' show FakeAttach;
import 'looks.dart';
import 'polish_test.dart' show FakeChannel;

// A chat's window or panel that changes size: the transcript stays at its end for who was
// there, and keeps what is being read for who is further up.

const _wide = Size(900, 900), _narrow = Size(420, 900);

/// A message named `eN`, of one to nine wrapped lines at 900.
String _text(int n) =>
    'e$n: ${List.filled(2 + (n * 7) % 17, 'words that wrap when the window is narrow').join(', ')}';

Map<String, Object?> _entry(int n) => {
  'role': n.isEven ? 'person' : 'moneypenny',
  'text': _text(n),
  'at': 1.0 + n,
};

Future<void> _settle(WidgetTester tester) async {
  for (var i = 0; i < 20; i++) {
    await tester.pump(const Duration(milliseconds: 100));
  }
}

void _view(WidgetTester tester, Size size) {
  tester.view.physicalSize = size;
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.reset);
}

/// Draws [home] over a conversation of 80 messages, with a turn running.
Future<FakeChannel> _open(
  WidgetTester tester,
  Size size,
  Widget Function(AssistantController) home,
) async {
  _view(tester, size);
  final channel = FakeChannel();
  final controller = AssistantController(token: 't', connect: () => channel);
  await tester.pumpWidget(
    MaterialApp(theme: ooTheme(OoSide.officeDark), home: home(controller)),
  );
  channel.answer({
    'type': 'ready',
    'conversation': 'c-1',
    'busy': true,
    'entries': [for (var i = 0; i < 80; i++) _entry(i)],
  });
  await _settle(tester);
  return channel;
}

Widget _panel(AssistantController controller) {
  addTearDown(controller.dispose);
  return Scaffold(body: AssistantPanel(controller: controller));
}

Widget _herWindow(AssistantController controller) {
  final chat = MoneypennyChat(
    controller: controller,
    openWindow: chatWindowOpener(app: (home) => home),
  );
  addTearDown(chat.dispose);
  return ChatWindowView(chat: chat);
}

Finder get _list => find.descendant(
  of: find.byType(ChatTranscript),
  matching: find.byType(ListView),
);

ScrollPosition _position(WidgetTester tester) =>
    tester.widget<ListView>(_list).controller!.position;

void _expectAtEnd(WidgetTester tester, String when) {
  expect(_position(tester).extentAfter, 0, reason: when);
  expect(find.byTooltip('Jump to latest'), findsNothing, reason: when);
}

/// How far below the top of the transcript the message named [name] starts; null where it is
/// not in view.
double? _below(WidgetTester tester, String name) {
  final view = tester.getRect(find.byType(ChatTranscript));
  final found = find.textContaining('$name: ');
  if (found.evaluate().isEmpty) return null;
  final message = tester.getRect(found.first);
  return message.overlaps(view) ? message.top - view.top : null;
}

/// Scrolls [up] from the end, then brings the next of the person's messages to the top of the
/// view, and gives its name.
Future<String> _readFurtherUp(WidgetTester tester, double up) async {
  await tester.drag(_list, Offset(0, up));
  await _settle(tester);
  final view = tester.getRect(find.byType(ChatTranscript));
  // The next one built at or under the top, in view or just below it.
  double? top(String name) {
    final found = find.textContaining('$name: ', skipOffstage: false);
    return found.evaluate().isEmpty
        ? null
        : tester.getTopLeft(found.first).dy - view.top;
  }

  final name = [for (var i = 0; i < 80; i += 2) 'e$i']
      .firstWhere((name) => (top(name) ?? -1) >= 0);
  _position(tester).jumpTo(_position(tester).pixels + top(name)! - 20);
  await _settle(tester);
  expect(_below(tester, name), closeTo(20, 1));
  return name;
}

/// The message read is still what the view starts with.
void _expectRead(WidgetTester tester, String name, String when) {
  expect(_below(tester, name), isNotNull, reason: '$name, $when');
  expect(_below(tester, name), inInclusiveRange(-40, 120), reason: when);
}

void main() {
  for (final (where, home) in [
    ('the panel', _panel),
    ('her window', _herWindow),
  ]) {
    for (final (name, from, to) in const [
      ('narrower', _wide, _narrow),
      ('wider', _narrow, _wide),
      ('smaller', Size(1200, 900), Size(420, 600)),
      ('larger', Size(420, 600), Size(1200, 900)),
    ]) {
      testWidgets('$where made $name stays at the end', (tester) async {
        await _open(tester, from, home);
        _expectAtEnd(tester, 'as it opens');
        tester.view.physicalSize = to;
        await _settle(tester);
        _expectAtEnd(tester, 'after the change of size');
      });
    }

    for (final (name, from, to) in const [
      ('narrower', _wide, _narrow),
      ('wider', _narrow, _wide),
    ]) {
      for (final up in const [2500.0, 6000.0]) {
        testWidgets('read ${up.round()} further up, $where made $name keeps '
            'what is read in view', (tester) async {
          final channel = await _open(tester, from, home);
          final read = await _readFurtherUp(tester, up);
          tester.view.physicalSize = to;
          await _settle(tester);
          _expectRead(tester, read, 'after the change of size');
          expect(find.byTooltip('Jump to latest'), findsOneWidget);
          channel.answer({'type': 'entry', 'entry': _entry(81)});
          await _settle(tester);
          _expectRead(tester, read, 'after words came');
        });
      }
    }
  }

  testWidgets('a window narrowed step by step while words come stays at the '
      'end', (tester) async {
    final channel = await _open(tester, _wide, _panel);
    for (var i = 1; i <= 30; i++) {
      tester.view.physicalSize = Size(900 - i * 16, 900);
      channel.answer({'type': 'entry', 'entry': _entry(80 + i)});
      await tester.pump(const Duration(milliseconds: 16));
    }
    await _settle(tester);
    _expectAtEnd(tester, 'after the last step');
    expect(_below(tester, 'e110'), isNotNull);
  });

  testWidgets('read further up, a window narrowed step by step while words '
      'come keeps what is read in view', (tester) async {
    final channel = await _open(tester, _wide, _panel);
    final read = await _readFurtherUp(tester, 2500);
    for (var i = 1; i <= 30; i++) {
      tester.view.physicalSize = Size(900 - i * 16, 900);
      channel.answer({'type': 'entry', 'entry': _entry(80 + i)});
      await tester.pump(const Duration(milliseconds: 16));
    }
    await _settle(tester);
    _expectRead(tester, read, 'after the last step');
  });

  testWidgets('an attached Run made narrower stays at the end, and keeps what '
      'is read further up', (tester) async {
    _view(tester, _wide);
    final socket = FakeAttach();
    await tester.pumpWidget(
      MaterialApp(
        theme: ooTheme(OoSide.officeDark),
        home: Scaffold(
          body: AttachView(
            token: 't',
            target: const ChargeTarget('operation:G'),
            connect: () => socket,
            canInterrupt: true,
            agent: '007',
          ),
        ),
      ),
    );
    socket.attached();
    for (var i = 0; i < 80; i++) {
      socket.frame(i + 1, 'prompt', {'from': 'bo', 'text': _text(i)});
    }
    await _settle(tester);
    _expectAtEnd(tester, 'as it opens');
    tester.view.physicalSize = _narrow;
    await _settle(tester);
    _expectAtEnd(tester, 'narrower');

    tester.view.physicalSize = _wide;
    await _settle(tester);
    final read = await _readFurtherUp(tester, 2500);
    tester.view.physicalSize = _narrow;
    await _settle(tester);
    _expectRead(tester, read, 'narrower');
  });
}
