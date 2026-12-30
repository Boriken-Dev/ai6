import 'package:flutter_test/flutter_test.dart';
import 'package:outer_office/charges/attach_entries.dart';
import 'package:outer_office/charges/attachment.dart';

Attachment _attachment(List<AttachFrame> frames) {
  final attachment = Attachment(
    token: 't',
    target: const ChargeTarget('m'),
    connect: () => throw StateError('not connected'),
  );
  attachment.frames.addAll(frames);
  return attachment;
}

AttachFrame _frame(int seq, String kind, Map<String, Object?> data) =>
    AttachFrame(seq: seq, at: seq.toDouble(), kind: kind, data: data);

AttachFrame _text(int seq, String text, [String kind = 'text']) =>
    _frame(seq, 'event', {'kind': kind, 'text': text});

void main() {
  test('the pieces of one answer are one entry', () {
    final entries = attachEntries(
      _attachment([
        _frame(1, 'prompt', {'from': 'eve', 'text': 'Hi'}),
        _frame(2, 'turn', {'state': 'begun', 'by': 'eve'}),
        _text(3, 'Hel'),
        _text(4, 'lo, '),
        _text(5, 'there.'),
        _frame(6, 'turn', {'state': 'ended', 'by': 'eve'}),
      ]),
    );
    expect(
      [for (final e in entries) (e.role, e.text)],
      [('person', 'Hi'), ('agent', 'Hello, there.')],
    );
    expect(
      entries[1].at,
      3,
      reason: 'the entry keeps the time its first piece came',
    );
  });

  test('a tool, a turn or another speaker ends the entry', () {
    final entries = attachEntries(
      _attachment([
        _text(1, 'One '),
        _text(2, 'thing.'),
        _frame(3, 'event', {
          'kind': 'tool',
          'tools': ['list_missions'],
        }),
        _text(4, 'Then '),
        _text(5, 'another.'),
        _frame(6, 'turn', {'state': 'ended', 'by': 'eve'}),
        _frame(7, 'turn', {'state': 'begun', 'by': 'eve'}),
        _text(8, 'A new turn.'),
        _text(9, 'A plan', 'plan'),
        _text(10, 'Done', 'completed'),
      ]),
    );
    expect(
      [for (final e in entries) (e.role, e.text)],
      [
        ('agent', 'One thing.'),
        ('tools', 'list_missions'),
        ('agent', 'Then another.'),
        ('agent', 'A new turn.'),
        ('agent', 'A plan'),
        ('notice', 'Done'),
      ],
    );
  });

  test('an answer that the end of the turn repeats is drawn once', () {
    const answer = 'Recovered both:\n\n- `one`\n- `two`';
    List<(String, String)> read(List<AttachFrame> frames) => [
      for (final e in attachEntries(_attachment(frames))) (e.role, e.text),
    ];
    expect(
      read([
        _text(1, 'Let me look.'),
        _frame(2, 'event', {
          'kind': 'tool',
          'tools': ['list_charges'],
        }),
        _text(3, 'Recovered both:\n'),
        _text(4, '\n- `one`\n- `two`'),
        _text(5, '$answer\n', 'completed'),
        _frame(6, 'turn', {'state': 'ended', 'by': 'm'}),
        _frame(7, 'turn', {'state': 'begun', 'by': 'm'}),
        _text(8, answer, 'completed'),
      ]),
      [
        ('agent', 'Let me look.'),
        ('tools', 'list_charges'),
        ('agent', answer),
        ('agent', answer),
      ],
      reason: 'the second turn said nothing else, so its end is its answer',
    );
    expect(
      read([
        _text(1, 'First.'),
        _text(2, 'Second.', 'plan'),
        _text(3, 'First. Second.', 'completed'),
        _text(4, 'Third.'),
        _text(5, 'Something else', 'completed'),
      ]),
      [
        ('agent', 'First.'),
        ('agent', 'Second.'),
        ('agent', 'Third.'),
        ('notice', 'Something else'),
      ],
    );
  });
}
