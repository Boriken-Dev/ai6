// Which lines of a difference are shown, and which runs of unchanged ones are folded.
import 'diff.dart';

/// The line [at] of a difference, or where [hidden] is more than 0 that many unchanged ones from [at], folded.
typedef DiffRow = ({int at, int hidden});

/// The rows of [lines] with [around] unchanged ones left at each side of a change, null for all of them. A run that
/// [opened] names by its first hidden line is not folded.
List<DiffRow> foldDiff(
  List<DiffLine> lines, {
  int? around = 3,
  Set<int> opened = const {},
}) {
  bool changed(int at) =>
      at >= 0 &&
      at < lines.length &&
      (lines[at].kind == DiffKind.added || lines[at].kind == DiffKind.removed);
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
    if (around != null) {
      from = at + (changed(at - 1) ? around : 0);
      to = end - (changed(end) ? around : 0);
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
