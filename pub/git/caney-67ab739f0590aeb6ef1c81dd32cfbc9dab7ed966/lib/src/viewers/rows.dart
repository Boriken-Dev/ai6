// A text as the rows it is drawn in: a line each, and a long line in pieces.

/// Rows over [text], by the places in it, so that what is selected or found is the text itself.
///
/// A line ends at a line feed, with the carriage return before it; a text that ends with one has no empty line after.
final class TextRows {
  TextRows(this._text, {this.most = 2000}) : assert(most > 1) {
    _read(0);
  }

  /// The most code units of one piece.
  final int most;

  String _text;
  String get text => _text;

  final _lineStarts = <int>[];
  final _lineEnds = <int>[];
  final _starts = <int>[];
  final _lines = <int>[];

  int get lines => _lineStarts.length;
  int get length => _starts.length;

  int lineStart(int line) => _lineStarts[line];
  int lineEnd(int line) => _lineEnds[line];
  String line(int line) => _text.substring(_lineStarts[line], _lineEnds[line]);

  /// The line row [row] is a piece of.
  int lineOf(int row) => _lines[row];
  bool first(int row) => row == 0 || _lines[row - 1] != _lines[row];
  bool last(int row) => row == length - 1 || _lines[row + 1] != _lines[row];
  int start(int row) => _starts[row];
  int end(int row) => last(row) ? _lineEnds[_lines[row]] : _starts[row + 1];
  String piece(int row) => _text.substring(start(row), end(row));

  /// The row of the place [offset]; of a line's end for a place in its line ending.
  int rowAt(int offset) => _at(_starts, offset);

  /// The first row of [line].
  int rowOf(int line) => _at(_lines, line - 1) + (line == 0 ? 0 : 1);

  /// The last place of [sorted] that is not past [value].
  static int _at(List<int> sorted, int value) {
    var low = 0, high = sorted.length;
    while (low < high) {
      final middle = (low + high) >> 1;
      sorted[middle] <= value ? low = middle + 1 : high = middle;
    }
    return low == 0 ? 0 : low - 1;
  }

  /// Takes [longer], which begins with [text], and answers the first line that is another than it was.
  int append(String longer) {
    assert(longer.startsWith(_text));
    final again = lines - 1;
    final from = _lineStarts[again];
    final row = rowOf(again);
    _lineStarts.length = again;
    _lineEnds.length = again;
    _starts.length = row;
    _lines.length = row;
    _text = longer;
    _read(from);
    return again;
  }

  void _read(int from) {
    final text = _text;
    var at = from;
    do {
      var feed = text.indexOf('\n', at);
      if (feed < 0) feed = text.length;
      final end = feed > at && text.codeUnitAt(feed - 1) == 0x0d
          ? feed - 1
          : feed;
      final line = _lineStarts.length;
      _lineStarts.add(at);
      _lineEnds.add(end);
      var piece = at;
      while (true) {
        _starts.add(piece);
        _lines.add(line);
        if (end - piece <= most) break;
        piece = _cut(piece);
      }
      at = feed + 1;
    } while (at < text.length);
  }

  /// Where the piece that begins at [from] ends: after a space near its end where there is one, and never within a
  /// character.
  int _cut(int from) {
    var cut = from + most;
    for (var at = cut - 1; at > cut - most ~/ 8 && at > from; at--) {
      if (_text.codeUnitAt(at) == 0x20) return at + 1;
    }
    if (_text.codeUnitAt(cut) & 0xfc00 == 0xdc00) cut--;
    return cut;
  }
}
