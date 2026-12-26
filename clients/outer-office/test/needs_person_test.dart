import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:outer_office/main.dart';
import 'package:outer_office/shell/attention_summary.dart';
import 'package:outer_office/shell/oo_shell.dart' show OoPage;
import 'package:outer_office/shell/top_bar.dart';

import 'attention_fake.dart';

MissionBoard _board(List<Map<String, Object?>> items) {
  final board = MissionBoard(
    apiOrigin: Uri.parse('https://oo.example'),
    pollInterval: null,
  );
  board.attention = AttentionSummary.fromJson(attentionBody(items: items));
  return board;
}

void main() {
  test('the gateway says which of the two an item or a Run is; a word the '
      'app does not know is read as worth a look', () {
    expect(Attention.named('needs_person'), Attention.needsPerson);
    expect(Attention.named('worth_a_look'), Attention.worthALook);
    expect(Attention.named('a_word_from_later'), Attention.worthALook);
    expect(Attention.named(null), isNull);
    final entry = AttentionEntry.fromJson(
      attentionEntry(
        id: 'x',
        kind: 'report',
        title: 't',
        route: {'page': 'reports'},
        attention: 'something_new',
      ),
    );
    expect(entry.attention, Attention.worthALook);
    final run = RunSummary.fromJson({
      'operation_id': 'G',
      'mission_id': 'm',
      'run_id': 'r',
      'state': 'blocked',
      'reason': 'green-ink',
      'sequence': 1,
      'attention': 'needs_person',
    });
    expect(run.attention, Attention.needsPerson);
    expect(
      RunSummary.fromJson({
        'operation_id': 'G',
        'mission_id': 'm',
        'run_id': 'r',
        'sequence': 1,
      }).attention,
      isNull,
    );
  });

  testWidgets('the bell counts both, says each, and lists what needs a '
      'person first under its own heading', (tester) async {
    final board = _board([
      attentionEntry(
        id: 'report:r1',
        kind: 'report',
        title: 'A report to assess',
        route: {'page': 'reports', 'report_id': 'r1'},
      ),
      attentionEntry(
        id: 'green_ink:G:a',
        kind: 'green_ink',
        title: 'quill waits to push',
        route: {'page': 'green_ink'},
      ),
      attentionEntry(
        id: 'held_brief:G:k',
        kind: 'held_brief',
        title: 'A brief is held',
        route: {'page': 'briefings'},
      ),
    ]);
    addTearDown(board.dispose);
    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: AttentionBell(
            board: board,
            pages: const [OoPage.reports],
            onOpen: (_) {},
          ),
        ),
      ),
    );
    // Today's number: every open item.
    expect(
      find.descendant(of: find.byType(Badge), matching: find.text('3')),
      findsOneWidget,
    );
    expect(
      find.byTooltip('Needs a person: 2, Worth a look: 1'),
      findsOneWidget,
    );
    await tester.tap(find.byType(IconButton));
    await tester.pumpAndSettle();
    final needs = tester.getTopLeft(find.text('NEEDS A PERSON')).dy;
    final look = tester.getTopLeft(find.text('WORTH A LOOK')).dy;
    expect(needs, lessThan(look));
    expect(
      tester.getTopLeft(find.text('quill waits to push')).dy,
      inInclusiveRange(needs, look),
    );
    expect(
      tester.getTopLeft(find.text('A report to assess')).dy,
      greaterThan(look),
    );
  });
}
