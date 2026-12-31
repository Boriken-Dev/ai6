import '../assistant/assistant_controller.dart';
import 'attachment.dart';

/// Whether [frame] only says where a person's message is: written into the running turn, or
/// read by it. Its text is the message.
bool marksMessage(AttachFrame frame) =>
    frame.kind == 'event' &&
    const {'message.waiting', 'message.read'}.contains(frame.text('kind'));

/// What the attachment's frames are as the chat reads them, oldest first:
///
/// - a `prompt` is a `person` entry, its `from` in the data (`mine` for the reader's own);
/// - an `event` that names tools is a `tools` entry, so a turn's calls fold into one row;
///   its words are an `agent` entry, or a `notice` when the event only reports an outcome;
///   `text` events that follow one another with no other frame between are one `agent` entry,
///   and a `completed` event, which carries the turn's answer again, draws nothing where the
///   turn's own `agent` entries say it already, and is the answer where they say nothing;
/// - a `permission` is a `permission` entry that carries its answer once one came;
/// - `attached`, `detached`, `interrupted` and `closed` are `notice` entries and `error` an
///   `error` one.
///
/// `turn`, `answered` and `ready` draw nothing of their own: the turn shows as the chat's
/// typing state, and an answer shows in its request's card.
///
/// [frames] draws others than the attachment's own. A conversation with a [charge] says in plain
/// words what a Run's view says of the Run: a wake of the Station's is one line and not the JSON it
/// is told, and the reader's own coming and going is left out. [notes] says where a prompt of the
/// reader's is while a turn runs. The events that only say that draw nothing.
List<AssistantEntry> attachEntries(
  Attachment attachment, {
  Set<String> me = const {},
  Iterable<AttachFrame>? frames,
  bool charge = false,
  Map<AttachFrame, String> notes = const {},
}) {
  final entries = <AssistantEntry>[];
  // The pieces of each answer that came in several, by the entry's place, joined once at the end
  // rather than copied again at every piece.
  final pieces = <int, StringBuffer>{};
  // The agent's entries of the turn so far, and for each turn's end its place and those entries.
  var said = <int>[];
  final ends = <(int, List<int>)>[];
  // Whether the frame before this one was a `text` event.
  var lastText = false;
  for (final frame in frames ?? attachment.frames) {
    // Before anything else: one may come between the pieces of an answer.
    if (marksMessage(frame)) continue;
    final continuing = lastText;
    lastText = false;
    AssistantEntry entry(
      String role,
      String text, [
      Map<String, Object?>? data,
    ]) => AssistantEntry(role: role, text: text, at: frame.at, data: data);
    switch (frame.kind) {
      case 'prompt':
        said = [];
        final from = frame.text('from');
        if (charge && from == 'station') {
          entries.add(entry('notice', 'It looked at its work by itself'));
          break;
        }
        entries.add(
          entry('person', frame.text('text'), {
            'from': from,
            'mine': me.contains(from),
            'note': ?notes[frame],
          }),
        );
      case 'turn':
        if (frame.text('state') == 'begun') said = [];
      case 'event':
        final text = frame.text('text');
        final tools = [
          for (final tool in frame.data['tools'] as List<Object?>? ?? const [])
            '$tool',
        ];
        final kind = frame.text('kind');
        if (tools.isNotEmpty) {
          entries.add(entry('tools', tools.join(', ')));
        } else if (kind == 'tool') {
          if (text.isNotEmpty) entries.add(entry('tools', text));
        } else if (text.isNotEmpty) {
          final words = kind == 'text' || kind == 'plan' || kind.isEmpty;
          if (kind == 'text') {
            // A harness may send one answer in pieces, one `text` event each; with no other
            // frame between them they are one entry, as in Moneypenny's chat.
            if (continuing &&
                entries.isNotEmpty &&
                entries.last.role == 'agent') {
              (pieces[entries.length - 1] ??= StringBuffer(
                entries.last.text,
              )).write(text);
            } else {
              said.add(entries.length);
              entries.add(entry('agent', text));
            }
            lastText = true;
          } else if (kind == 'completed') {
            ends.add((entries.length, said));
            entries.add(entry(said.isEmpty ? 'agent' : 'notice', text));
            said = [];
          } else {
            if (words) said.add(entries.length);
            entries.add(entry(words ? 'agent' : 'notice', text));
          }
        }
      case 'permission':
        final request = frame.text('request');
        final answer = attachment.answers[request];
        entries.add(
          entry('permission', frame.text('tool'), {
            'request': request,
            'detail': frame.text('detail'),
            'options': Attachment.optionsOf(frame),
            if (answer != null)
              'answered':
                  'Answered by ${answer.text('by')}: ${answer.text('option')}',
          }),
        );
      case 'attached':
        final who = frame.text('person');
        if (charge && me.contains(who)) break;
        entries.add(entry('notice', '$who ${charge ? 'joined' : 'attached'}'));
      case 'detached':
        final who = frame.text('person');
        if (charge && me.contains(who)) break;
        entries.add(entry('notice', '$who ${charge ? 'left' : 'detached'}'));
      case 'interrupted':
        entries.add(entry('notice', 'Interrupted by ${frame.text('by')}'));
      case 'closed':
        final reason = frame.text('reason');
        entries.add(
          entry(
            'notice',
            '${charge ? 'It stopped' : 'This Run closed'}'
                '${reason.isEmpty ? '' : ': $reason'}',
          ),
        );
      case 'error':
        entries.add(entry('error', 'Refused: ${frame.text('reason')}'));
    }
  }
  for (final MapEntry(key: at, value: text) in pieces.entries) {
    final first = entries[at];
    entries[at] = AssistantEntry(
      role: 'agent',
      text: '$text',
      at: first.at,
      data: first.data,
    );
  }
  // From the last, so that the places before it stay.
  for (final (at, own) in ends.reversed) {
    final text = _letters(entries[at].text);
    if (own.isNotEmpty &&
        (_letters(entries[own.last].text) == text ||
            own
                .map((place) => _letters(entries[place].text))
                .join()
                .endsWith(text))) {
      entries.removeAt(at);
    }
  }
  return entries;
}

/// [text] without its white space, which differs between an answer's pieces and its repetition.
String _letters(String text) => text.replaceAll(RegExp(r'\s+'), '');
