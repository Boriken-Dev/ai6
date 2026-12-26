/// Whether [rune] is drawn as nothing, or turns the order in which the text around it is read.
bool isUnseen(int rune) => switch (rune) {
  < 0x80 => false,
  < 0xa0 || 0xad || 0x061c || 0x115f || 0x1160 || 0x180e || 0x3164 => true,
  >= 0x200b && <= 0x200f || >= 0x2028 && <= 0x202e => true,
  >= 0x2060 && <= 0x206f || 0xfeff || 0xffa0 => true,
  >= 0xe0000 && <= 0xe0fff => true,
  _ => false,
};

bool _isControl(int rune) => rune < 0x20 || rune == 0x7f;

/// [text] as a title is drawn: one line of at most 200 characters, with nothing in it that is not seen.
String plainLine(String text) => String.fromCharCodes(
  text.runes.where((rune) => !_isControl(rune) && !isUnseen(rune)).take(200),
);

/// [line] with what is not seen in it, or turns the order it is read in, made visible; with [most], that many characters of it.
String shownPlainly(String line, {int? most}) {
  final shown = StringBuffer();
  final runes = line.runes;
  for (final rune in most == null ? runes : runes.take(most)) {
    if (rune < 0x20) {
      shown.writeCharCode(0x2400 + rune);
    } else if (rune == 0x7f) {
      shown.writeCharCode(0x2421);
    } else if (isUnseen(rune)) {
      shown.write('<${rune.toRadixString(16)}>');
    } else {
      shown.writeCharCode(rune);
    }
  }
  if (most != null && runes.length > most) shown.write('…');
  return shown.toString();
}

/// Letters written from the right: Hebrew, Arabic and their neighbours.
final _fromTheRight = RegExp(
  '[\u0590-\u08ff\ufb1d-\ufdff\ufe70-\ufefc]|[\ud802\ud803\ud83a\ud83b][\udc00-\udfff]',
);

/// [line] drawn letter by letter from the left, as the cells of a terminal are: among letters written from the right, `1 / 2` would
/// stand as `2 / 1`.
String inTypedOrder(String line) =>
    line.contains(_fromTheRight) ? '\u202d$line\u202c' : line;

/// A piece of a text: [number] is its line's, null where the line began in a row before; [line] is it in either case.
typedef ShownRow = ({int? number, int line, String text});

/// All of [text], a very long line in several rows, since the whole of one is laid out at once.
List<ShownRow> shownRows(String text, {int most = 2000}) {
  if (text.isEmpty) return const [];
  final lines = text.split(RegExp('\r\n|\r|\n'));
  if (lines.last.isEmpty) lines.removeLast();
  final rows = <ShownRow>[];
  for (final (index, line) in lines.indexed) {
    var from = 0;
    do {
      var to = from + most;
      if (to >= line.length) {
        to = line.length;
      } else if (line.codeUnitAt(to) & 0xfc00 == 0xdc00) {
        to--; // Not between the halves of one character.
      }
      rows.add((
        number: from == 0 ? index + 1 : null,
        line: index + 1,
        text: line.substring(from, to),
      ));
      from = to;
    } while (from < line.length);
  }
  return rows;
}

// The lines of a text as the Enter key ends them.
final _lineEnds = RegExp('\r\n|\n|\u2028|\u2029');
final _sequences = RegExp('\x1b\\[[0-?]*[ -/]*[@-~]');
final _controls = RegExp('[\x00-\x08\x0b\x0c\x0e-\x1f\x7f-\x9f]');

/// [text] as it is pasted, and shown before: `\r` for each line end, no colours, and a blank for any other control character but a tab.
String pasteOf(String text) => text
    .replaceAll(_lineEnds, '\r')
    .replaceAll(_sequences, '')
    .replaceAll(_controls, ' ');

/// Whether [text], which a keyboard typed at once, is to be asked about as a paste is: a line end or another control character among others.
bool comesAsPaste(String text) =>
    text.length > 1 && (text.contains(_lineEnds) || text.contains(_anyControl));
final _anyControl = RegExp('[\x00-\x1f\x7f-\x9f]');
