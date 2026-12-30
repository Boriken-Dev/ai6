import 'dart:ui' show PointerDeviceKind, SemanticsAction;

import 'package:caney/shell.dart' show ShellDialog;
import 'package:coqui_acp_chat_ui/coqui_acp_chat_ui.dart' show AgentMarkdown;
import 'package:flutter/semantics.dart' show SemanticsNode;
import 'package:flutter/services.dart' show LogicalKeyboardKey;
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:outer_office/assistant/assistant_controller.dart';
import 'package:outer_office/assistant/assistant_panel.dart';
import 'package:outer_office/assistant/views_catalog.dart';
import 'package:outer_office/charges/attach_view.dart';
import 'package:outer_office/charges/attachment.dart';

import 'charges_test.dart' show FakeAttach;
import 'looks.dart';
import 'polish_test.dart' show FakeChannel;
import 'reader_support.dart';

// An address outside the app may be read and copied in these chats, and opened by nothing.

/// The links of each chat, by their words.
const _links = ['the report', 'the desk', 'https://out.test/log'];

const _answer =
    'See [the report](https://evil.test/?d=secret), write to '
    '[the desk](mailto:desk@evil.test) or read https://out.test/log now.';

/// A view may hold no written link but the app's own, so its addresses stand by themselves.
const _viewLinks = ['https://evil.test/?d=secret', 'desk@evil.test'];
const _viewText =
    'See <https://evil.test/?d=secret> or write to <desk@evil.test> now.';

Future<void> _pump(WidgetTester tester, Widget chat) async {
  tester.view.physicalSize = const Size(1000, 900);
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.reset);
  await tester.pumpWidget(
    MaterialApp(
      theme: ooTheme(OoSide.officeDark),
      home: Scaffold(body: chat),
    ),
  );
}

Future<void> _moneypenny(
  WidgetTester tester,
  Map<String, Object?> entry,
) async {
  final channel = FakeChannel();
  final controller = AssistantController(token: 't', connect: () => channel);
  addTearDown(controller.dispose);
  await _pump(tester, AssistantPanel(controller: controller));
  channel.answer({
    'type': 'ready',
    'conversation': 'c-1',
    'entries': [entry],
  });
  await tester.pumpAndSettle();
}

Future<void> _run(WidgetTester tester) async {
  final socket = FakeAttach();
  await _pump(
    tester,
    AttachView(
      token: 't',
      target: const ChargeTarget('operation:G'),
      connect: () => socket,
      canInterrupt: true,
      agent: '007',
    ),
  );
  socket
    ..attached()
    ..frame(1, 'ready', {'busy': false})
    ..frame(2, 'event', {'kind': 'text', 'text': _answer});
  await tester.pumpAndSettle();
}

/// Takes every step a person could take from here to open an address. Whether the address was
/// shown.
Future<bool> _goOn(WidgetTester tester, String way) async {
  await tester.pumpAndSettle();
  await tester.pump(const Duration(milliseconds: 600));
  final open = find.text('Open');
  final offered = open.evaluate().isNotEmpty;
  if (offered) {
    await tester.tap(open);
    await tester.pumpAndSettle();
  }
  expect(offered, isFalse, reason: '$way offers to open the address');
  if (find.byType(ShellDialog).evaluate().isEmpty) return false;
  expect(find.text('Copy the address'), findsOneWidget, reason: way);
  await tester.tap(find.text('Close'));
  await tester.pumpAndSettle();
  return true;
}

/// The nodes a screen reader has for the link [words].
List<SemanticsNode> _told(WidgetTester tester, String words) {
  final found = <SemanticsNode>[];
  bool visit(SemanticsNode node) {
    final data = node.getSemanticsData();
    if (data.label == words && data.flagsCollection.isLink) found.add(node);
    node.visitChildren(visit);
    return true;
  }

  visit(
    tester.binding.renderViews.first.owner!.semanticsOwner!.rootSemanticsNode!,
  );
  return found;
}

void main() {
  final chats = <String, (Future<void> Function(WidgetTester), List<String>)>{
    'an answer of Moneypenny': (
      (tester) =>
          _moneypenny(tester, {'role': 'moneypenny', 'text': _answer, 'at': 1}),
      _links,
    ),
    'a view of Moneypenny': (
      (tester) => _moneypenny(tester, {
        'role': 'view',
        'text': '',
        'at': 1,
        'data': {
          'view': {
            'messages': [
              {
                'version': '1.0',
                'createSurface': {
                  'surfaceId': 'closed_test',
                  'catalogId': ViewsCatalog.bundled.id,
                  'components': [
                    {
                      'id': 'root',
                      'component': 'Ai6View',
                      'title': 'Links',
                      'children': ['b0'],
                    },
                    {'id': 'b0', 'component': 'Ai6Text', 'markdown': _viewText},
                  ],
                },
              },
            ],
          },
        },
      }),
      _viewLinks,
    ),
    'an attached Run': (_run, _links),
  };

  for (final MapEntry(key: name, value: (show, links)) in chats.entries) {
    for (final kind in [PointerDeviceKind.mouse, PointerDeviceKind.touch]) {
      testWidgets('$name: no press of a ${kind.name} opens an address', (
        tester,
      ) async {
        final system = fakeSystem();
        await show(tester);
        for (final words in links) {
          await tester.tapAt(placeOf(tester, words), kind: kind);
          expect(await _goOn(tester, 'a press on $words'), isTrue);
        }
        expect(system.launches, isEmpty);
      });

      testWidgets('$name: a ${kind.name} held on a link opens no address', (
        tester,
      ) async {
        final system = fakeSystem();
        await show(tester);
        for (final words in links) {
          final hold = await tester.startGesture(
            placeOf(tester, words),
            kind: kind,
          );
          await tester.pump(const Duration(seconds: 1));
          await hold.up();
          final shown = await _goOn(tester, 'holding $words');
          if (kind == PointerDeviceKind.touch) expect(shown, isTrue);
        }
        expect(system.launches, isEmpty);
      });
    }

    testWidgets('$name: no key opens an address', (tester) async {
      final system = fakeSystem();
      await show(tester);
      var shown = 0;
      for (var stop = 0; stop < 40; stop++) {
        await tester.sendKeyEvent(LogicalKeyboardKey.tab);
        await tester.pump();
        // The message box and the buttons around the text are no links.
        final at = FocusManager.instance.primaryFocus?.context;
        if (at == null ||
            at.findAncestorWidgetOfExactType<AgentMarkdown>() == null) {
          continue;
        }
        await tester.sendKeyEvent(LogicalKeyboardKey.enter);
        if (await _goOn(tester, 'Enter at stop $stop')) shown++;
      }
      expect(shown, greaterThanOrEqualTo(links.length));
      expect(system.launches, isEmpty);
    });

    testWidgets('$name: no action of a screen reader opens an address', (
      tester,
    ) async {
      final handle = tester.ensureSemantics();
      final system = fakeSystem();
      await show(tester);
      for (final words in links) {
        for (final action in [SemanticsAction.tap, SemanticsAction.longPress]) {
          final nodes = _told(tester, words);
          expect(nodes, isNotEmpty, reason: 'no link node says $words');
          for (final node in nodes) {
            if (!node.getSemanticsData().hasAction(action)) continue;
            node.owner!.performAction(node.id, action);
            expect(await _goOn(tester, '${action.name} on $words'), isTrue);
          }
        }
      }
      expect(system.launches, isEmpty);
      handle.dispose();
    });
  }

  // The shared chat draws what an agent said itself where the host does not, and its own drawing
  // opens an address after showing it.
  testWidgets(
    'what the chats draw as Markdown is always ours, whoever says it',
    (tester) async {
      const roles = [
        'moneypenny',
        'agent',
        'person',
        'notice',
        'error',
        'navigation',
        'page',
        'something new',
      ];
      void allClosed(String chat) {
        final drawn = tester.widgetList<AgentMarkdown>(
          find.byType(AgentMarkdown),
        );
        expect(drawn, isNotEmpty, reason: chat);
        for (final text in drawn) {
          expect(text.opensLinks, isFalse, reason: '$chat: ${text.text}');
          expect(text.picture, isNull, reason: chat);
          expect(text.onFile, isNull, reason: chat);
        }
      }

      final channel = FakeChannel();
      final controller = AssistantController(
        token: 't',
        connect: () => channel,
      );
      addTearDown(controller.dispose);
      await _pump(tester, AssistantPanel(controller: controller));
      channel.answer({
        'type': 'ready',
        'conversation': 'c-1',
        'entries': [
          for (final (index, role) in roles.indexed)
            {
              'role': role,
              'text': '[a](https://e.test/$role)',
              'at': index + 1,
            },
        ],
      });
      await tester.pumpAndSettle();
      allClosed('Moneypenny');

      final socket = FakeAttach();
      await _pump(
        tester,
        AttachView(
          key: UniqueKey(),
          token: 't',
          target: const ChargeTarget('operation:G'),
          connect: () => socket,
          canInterrupt: true,
          agent: '007',
        ),
      );
      socket
        ..attached()
        ..frame(1, 'ready', {'busy': false});
      for (final (index, kind) in [
        'text',
        'thought',
        'error',
        'something new',
      ].indexed) {
        socket.frame(index + 2, 'event', {
          'kind': kind,
          'text': '[a](https://e.test/)',
        });
      }
      await tester.pumpAndSettle();
      allClosed('an attached Run');
    },
  );
}
