// What a DiffView draws of a TextDiff: which lines are rows of their own, which are folded, and what each line reads as.
import 'package:caney_core/diff.dart';
import 'package:caney_core/text.dart';

import '../code/syntax.dart';

/// The line [at] of a difference, or where [hidden] is more than 0 that many unchanged ones from [at], folded.
typedef DiffRow = ({int at, int hidden});

/// The most code units of a line that are drawn in a page, and inline, where one line must not fill the place.
const diffLongest = 4000, diffLongestInline = 500;

bool _changed(DiffLine line) =>
    line.kind == DiffKind.added || line.kind == DiffKind.removed;

/// Whether nothing differs: every line is one both have.
bool nothingChanged(TextDiff diff) =>
    diff.limit == null &&
    diff.lines.every((line) => line.kind == DiffKind.kept);

/// The rows of [lines] with [context] unchanged ones left at each side of a change, null for all of them. A run that
/// [opened] names by its first hidden line is not folded.
List<DiffRow> diffRows(List<DiffLine> lines, int? context, Set<int> opened) {
  final rows = <DiffRow>[];
  var at = 0;
  while (at < lines.length) {
    if (lines[at].kind != DiffKind.kept) {
      rows.add((at: at++, hidden: 0));
      continue;
    }
    var end = at;
    while (end < lines.length && lines[end].kind == DiffKind.kept) {
      end++;
    }
    var from = end, to = end;
    if (context != null) {
      from = at + (at > 0 && _changed(lines[at - 1]) ? context : 0);
      to = end - (end < lines.length && _changed(lines[end]) ? context : 0);
    }
    // One line is shorter than the words that would stand for it.
    if (to - from < 2 || opened.contains(from)) from = to = end;
    for (var i = at; i < from; i++) {
      rows.add((at: i, hidden: 0));
    }
    if (to > from) rows.add((at: from, hidden: to - from));
    for (var i = to; i < end; i++) {
      rows.add((at: i, hidden: 0));
    }
    at = end;
  }
  return rows;
}

/// Where in [rows] each change begins: a run of removed and added lines.
List<int> diffChangeRows(List<DiffLine> lines, List<DiffRow> rows) => [
  for (var row = 0; row < rows.length; row++)
    if (_changed(lines[rows[row].at]) &&
        (row == 0 || !_changed(lines[rows[row - 1].at])))
      row,
];

/// What of [text] is drawn, what hides in it shown, and how many code units of it are not.
({String shown, int cut}) diffShown(String text, [int most = diffLongest]) {
  var end = text.length;
  if (end > most) {
    end = most;
    // Not between the two halves of a character.
    if (text.codeUnitAt(end - 1) & 0xfc00 == 0xd800) end--;
  }
  return (
    // A carriage return left inside a line would break it.
    shown: showHidden(text.substring(0, end)).replaceAll('\r', '<U+000D>'),
    cut: text.length - end,
  );
}

/// The language of each line and what the lexer carries into it, worked out as far as is asked.
final class DiffCode {
  DiffCode(this.lines, String? path) {
    var language = languageForPath(path);
    for (final line in lines) {
      if (line.kind == DiffKind.file) {
        language =
            languageForPath(line.newName ?? line.oldName) ??
            languageForPath(path);
      }
      _languages.add(language);
    }
  }

  final List<DiffLine> lines;
  final _languages = <CodeLanguage?>[];
  final _states = <int>[];
  var _old = 0, _new = 0;

  /// The colours of [shown], which line [at] is drawn as.
  List<CodeSpan> spans(int at, String shown) {
    final language = _languages[at];
    if (language == null || lines[at].kind == DiffKind.other) return const [];
    while (_states.length <= at) {
      _step(_states.length);
    }
    return lexLine(language, shown, _states[at]).$1;
  }

  // The old text and the new one each carry their own: a string that one opens is not open in the other.
  void _step(int at) {
    final line = lines[at];
    final language = _languages[at];
    int after(int state) => language == null
        ? 0
        : lexLine(language, diffShown(line.text).shown, state).$2;
    switch (line.kind) {
      case DiffKind.file || DiffKind.gap:
        _old = _new = 0;
        _states.add(0);
      case DiffKind.other:
        _states.add(0);
      case DiffKind.removed:
        _states.add(_old);
        _old = after(_old);
      case DiffKind.added:
        _states.add(_new);
        _new = after(_new);
      case DiffKind.kept:
        _states.add(_new);
        final same = _old == _new;
        _new = after(_new);
        _old = same ? _new : after(_old);
    }
  }
}
