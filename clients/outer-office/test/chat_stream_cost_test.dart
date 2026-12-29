import 'package:coqui_acp_chat_ui/coqui_acp_chat_ui.dart'
    show ChatTranscript, ChatTranscriptState;
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:outer_office/assistant/assistant_controller.dart';
import 'package:outer_office/assistant/assistant_panel.dart';
import 'package:outer_office/charges/attach_view.dart';
import 'package:outer_office/charges/attachment.dart';

import 'charges_test.dart' show FakeAttach;
import 'chat_stream_support.dart';
import 'looks.dart';
import 'polish_test.dart' show FakeChannel;

// What a growing answer costs the chat in a long conversation: 500 entries, tool rows, proposals,
// views and cards among them, and one answer that grows by 200 pieces. Each piece is counted for
// the entries the transcript's fold went over, the elements built again and the time, in
// Moneypenny's chat and in the view of an attached Run.

/// A piece of a growing answer goes over the turn it is in and builds the one entry that grew:
/// the other forty-nine turns, the proposals and the views among them, are kept as drawn.
void _wentOverOnlyWhatChanged(Cost cost, {required double rebuiltBelow}) {
  expect(cost.visited, lessThan(20), reason: 'entries the fold went over');
  expect(cost.keptTurns, greaterThan(45), reason: 'turns it kept');
  expect(cost.foldedTurns, lessThan(3), reason: 'turns it folded again');
  expect(cost.of('TranscriptItemView'), lessThan(3), reason: 'items built');
  expect(cost.of('ProposalCard'), 0);
  expect(cost.of('AssistantViewCard'), 0);
  expect(cost.rebuilt, lessThan(rebuiltBelow), reason: 'elements built');
}

void main() {
  testWidgets(
    "Moneypenny's chat: $conversationEntries entries and an answer of $answerPieces pieces",
    (tester) async {
      tester.view.physicalSize = const Size(1000, 900);
      tester.view.devicePixelRatio = 1;
      addTearDown(tester.view.reset);
      final channel = FakeChannel();
      final controller = AssistantController(
        token: 't',
        connect: () => channel,
      );
      addTearDown(controller.dispose);
      await tester.pumpWidget(
        MaterialApp(
          theme: ooTheme(OoSide.officeDark),
          home: Scaffold(body: AssistantPanel(controller: controller)),
        ),
      );
      final all = history(conversationEntries);
      all.removeLast();
      all.add({'role': 'moneypenny', 'text': 'Streaming:', 'at': 9999.0});
      channel.answer({
        'type': 'ready',
        'conversation': 'c-1',
        'busy': true,
        'entries': all,
      });
      await tester.pump();
      await settle(tester);
      final cost = await measure(
        tester,
        'moneypenny',
        piece: (i) => channel.answer({'type': 'append', 'text': ' piece $i'}),
      );
      debugPrint('$cost');
      expect(
        tester
            .state<ChatTranscriptState>(find.byType(ChatTranscript))
            .following,
        isTrue,
      );
      expect(controller.entries.last.text, contains('piece 199'));
      _wentOverOnlyWhatChanged(cost, rebuiltBelow: 200);
      final idle = await measure(
        tester,
        'moneypenny, a notification that changes nothing',
        piece: (i) => channel.answer({'type': 'busy', 'busy': true}),
      );
      debugPrint('$idle');
      expect(
        await builtAround(
          tester,
          piece: (i) => channel.answer({'type': 'busy', 'busy': true}),
        ),
        isEmpty,
        reason: 'built around the transcript when nothing changed',
      );
      expect(
        await builtAround(
          tester,
          piece: (i) => channel.answer({'type': 'append', 'text': ' more $i'}),
        ),
        isEmpty,
        reason: 'built around the transcript by a piece',
      );
      expect(controller.entries.last.text, contains('more 4'));
    },
  );

  testWidgets(
    'an attached Run: $conversationEntries entries and an answer of $answerPieces pieces',
    (tester) async {
      tester.view.physicalSize = const Size(1000, 900);
      tester.view.devicePixelRatio = 1;
      addTearDown(tester.view.reset);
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
              me: const {'ana'},
            ),
          ),
        ),
      );
      socket.attached();
      var seq = 0;
      for (var n = 0; seq < conversationEntries - 10; n++) {
        socket
          ..frame(++seq, 'prompt', {
            'from': n.isEven ? 'ana' : 'bo',
            'text': 'Ask $n',
          })
          ..frame(++seq, 'event', {'kind': 'tool', 'text': 'Reading file $n'})
          ..frame(++seq, 'event', {
            'tools': ['Bash', 'Read'],
          })
          ..frame(++seq, 'event', {
            'kind': 'text',
            'text': 'Answer $n, in **parts**.',
          })
          ..frame(++seq, 'event', {'kind': 'plan', 'text': 'Step $n'})
          ..frame(++seq, 'permission', {
            'request': n,
            'tool': 'Run a command $n',
            'detail': 'git push',
            'options': [
              {'id': 'allow', 'label': 'Allow once'},
              {'id': 'deny', 'label': 'Deny'},
            ],
          })
          ..frame(++seq, 'answered', {
            'request': n,
            'by': 'bo',
            'option': 'deny',
          })
          ..frame(++seq, 'attached', {'person': 'bo'})
          ..frame(++seq, 'event', {'kind': 'notice', 'text': 'Note $n'})
          ..frame(++seq, 'event', {'kind': 'text', 'text': 'Second $n.'});
      }
      socket
        ..frame(++seq, 'prompt', {'from': 'ana', 'text': 'Now'})
        ..frame(++seq, 'turn', {'state': 'begun', 'by': 'ana'})
        ..frame(++seq, 'event', {'kind': 'text', 'text': 'Streaming:'})
        ..frame(++seq, 'ready', {'busy': true});
      await tester.pump();
      await settle(tester);
      final cost = await measure(
        tester,
        'attach',
        piece: (i) =>
            socket.frame(++seq, 'event', {'kind': 'text', 'text': ' piece $i'}),
      );
      debugPrint('$cost');
      expect(
        tester
            .state<ChatTranscriptState>(find.byType(ChatTranscript))
            .following,
        isTrue,
      );
      expect(
        find.textContaining('piece 199', findRichText: true),
        findsWidgets,
      );
      _wentOverOnlyWhatChanged(cost, rebuiltBelow: 260);
      expect(
        await builtAround(
          tester,
          piece: (i) => socket.receive({'type': 'attached', 'client': 'c1'}),
        ),
        contains('Text'),
        reason: 'the phase went back to the replay',
      );
      expect(
        await builtAround(
          tester,
          piece: (i) => socket.receive({'type': 'attached', 'client': 'c1'}),
        ),
        isEmpty,
        reason: 'built around the transcript when nothing changed',
      );
      expect(
        await builtAround(
          tester,
          piece: (i) => socket.frame(++seq, 'event', {
            'kind': 'text',
            'text': ' more $i',
          }),
        ),
        isEmpty,
        reason: 'built around the transcript by a piece',
      );
    },
  );
}
