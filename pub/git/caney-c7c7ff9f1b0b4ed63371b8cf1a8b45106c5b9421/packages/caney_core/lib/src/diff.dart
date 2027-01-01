// The list of lines that two texts compared, or a unified diff read, give.
import 'diff_match.dart';

/// What a line of a difference is. [gap] stands for lines a unified diff leaves out, [file] begins another file's lines, and
/// [other] is a line of a diff that is none of these, as it stands.
enum DiffKind { kept, added, removed, gap, file, other }

/// What ends a line: a line feed, a carriage return and a line feed, or nothing, where it is the last and has no line end.
enum DiffEnding { lf, crlf, none }

/// What alone a removed line and the added one that took its place differ in: what ends them, or their spaces and tabs.
enum DiffOnly { ending, spaces }

/// What git says became of a file that has two names.
enum DiffMove { renamed, copied }

/// What was not done: [tooLarge], nothing was compared; [rough], a part was not compared line by line and is shown all
/// removed and then all added; [cut], a unified diff is longer than what is read, and only its start is here.
enum DiffLimit { tooLarge, rough, cut }

/// How much is compared, so that no text holds a program up. The defaults are what [compareTexts] does within about a
/// frame of a desktop; a program with larger texts raises them and compares off its UI thread.
final class DiffLimits {
  const DiffLimits({
    this.chars = 256 * 1024,
    this.lines = 5000,
    this.work = 200000,
  });

  /// The most code units of a text, of each of the two or of a unified diff.
  final int chars;

  /// The most lines of a text, of each of the two or of a unified diff.
  final int lines;

  /// The most steps of comparing two texts, after which the rest is not compared line by line.
  final int work;
}

/// One line of a difference.
final class DiffLine {
  const DiffLine(
    this.kind,
    this.text, {
    this.oldNumber,
    this.newNumber,
    this.ending = DiffEnding.lf,
    this.only,
    this.pair,
    this.oldName,
    this.newName,
    this.move,
    this.count,
    this.uncounted = false,
    this.file,
  });

  final DiffKind kind;

  /// The line without what ends it. Of a [DiffKind.gap], what the diff says of the part after it, as the function it is in; of
  /// a [DiffKind.file], its name.
  final String text;

  /// Its number in the old and in the new text, from 1; null where it is not in that one.
  final int? oldNumber, newNumber;

  final DiffEnding ending;

  /// Of a removed line and the added one that took its place, where they differ in nothing else.
  final DiffOnly? only;

  /// Of a removed or an added line, where in [TextDiff.lines] the one is that took its place, or whose place it took.
  final int? pair;

  /// Of a [DiffKind.file], its names: the old one null where the file is new, the new one where it was taken away.
  final String? oldName, newName;

  /// Of a [DiffKind.file], whether the diff says that it was renamed or copied from its old name.
  final DiffMove? move;

  /// Of a [DiffKind.gap], how many lines it stands for.
  final int? count;

  /// Of a [DiffKind.other], that the counts of a part's header do not hold this line: the part was read no further.
  final bool uncounted;

  /// The [DiffKind.file] line this one is under; null where the diff names no file above it, and of a file line itself.
  final DiffLine? file;
}

/// The difference between two texts, or what a unified diff says of some.
final class TextDiff {
  const TextDiff(this.lines, {this.limit});

  final List<DiffLine> lines;

  /// What was not done; null where all of it was.
  final DiffLimit? limit;

  /// Whether nothing differs: every line is one both have, and all was compared.
  bool get same =>
      limit == null && lines.every((line) => line.kind == DiffKind.kept);

  int get added => _count(DiffKind.added);
  int get removed => _count(DiffKind.removed);

  int _count(DiffKind kind) {
    var found = 0;
    for (final line in lines) {
      if (line.kind == kind) found++;
    }
    return found;
  }
}

/// A line as it was read: its text and what ended it.
typedef RawLine = (String, DiffEnding);

/// Whether [text] has more lines than [most], told without taking it apart.
bool hasMoreLines(String text, int most) {
  var found = 0;
  for (var at = 0; at < text.length; at++) {
    if (text.codeUnitAt(at) == 0x0a && ++found > most) return true;
  }
  return false;
}

List<RawLine> _split(String text) {
  final lines = <RawLine>[];
  var from = 0;
  while (from < text.length) {
    final end = text.indexOf('\n', from);
    if (end < 0) {
      lines.add((text.substring(from), DiffEnding.none));
      break;
    }
    final crlf = end > from && text.codeUnitAt(end - 1) == 0x0d;
    lines.add((
      text.substring(from, crlf ? end - 1 : end),
      crlf ? DiffEnding.crlf : DiffEnding.lf,
    ));
    from = end + 1;
  }
  return lines;
}

/// The lines of [before] and [after] compared: the removed ones of a change and then the added ones.
///
/// Where neither text ends with a line end, both last lines are compared as if they ended as the rest of their own text
/// does. Past [limits] the result says so in [TextDiff.limit], but two that are the same are no difference at any size.
TextDiff compareTexts(
  String before,
  String after, {
  DiffLimits limits = const DiffLimits(),
}) {
  bool tooLarge(String text) =>
      text.length > limits.chars || hasMoreLines(text, limits.lines);
  if (tooLarge(before) || tooLarge(after)) {
    return TextDiff(
      const [],
      limit: before == after ? null : DiffLimit.tooLarge,
    );
  }
  final old = _split(before), now = _split(after);
  if (old.isNotEmpty &&
      now.isNotEmpty &&
      old.last.$2 == DiffEnding.none &&
      now.last.$2 == DiffEnding.none) {
    DiffEnding? rest(List<RawLine> lines) =>
        lines.length > 1 ? lines[lines.length - 2].$2 : null;
    // A text of one line says nothing of its endings, and takes the other's.
    final a = rest(old), b = rest(now);
    old.last = (old.last.$1, a ?? b ?? DiffEnding.lf);
    now.last = (now.last.$1, b ?? a ?? DiffEnding.lf);
  }
  final numbers = <RawLine, int>{};
  List<int> numbered(List<RawLine> lines) => [
    for (final line in lines) numbers[line] ??= numbers.length,
  ];
  final a = numbered(old), b = numbered(now);
  final changedA = List.filled(a.length, false);
  final changedB = List.filled(b.length, false);
  final rough = markChanges(a, b, changedA, changedB, work: limits.work);
  final lines = <DiffLine>[];
  var i = 0, j = 0;
  while (i < old.length || j < now.length) {
    if (i < old.length && changedA[i] || j >= now.length) {
      final (text, ending) = old[i];
      lines.add(
        DiffLine(DiffKind.removed, text, oldNumber: ++i, ending: ending),
      );
    } else if (i >= old.length || changedB[j]) {
      final (text, ending) = now[j];
      lines.add(DiffLine(DiffKind.added, text, newNumber: ++j, ending: ending));
    } else {
      final (text, ending) = now[j];
      lines.add(
        DiffLine(
          DiffKind.kept,
          text,
          oldNumber: ++i,
          newNumber: ++j,
          ending: ending,
        ),
      );
    }
  }
  pairLines(lines);
  return TextDiff(lines, limit: rough ? DiffLimit.rough : null);
}

/// [text] without its spaces and tabs. A regular expression takes ten times as long, over every changed line.
String _bare(String text) {
  bool space(int unit) => unit == 0x20 || unit >= 0x09 && unit <= 0x0d;
  final units = text.codeUnits;
  if (!units.any(space)) return text;
  return String.fromCharCodes([
    for (final unit in units)
      if (!space(unit)) unit,
  ]);
}

/// Says of each removed line of a change which added one took its place, and where the two differ in little.
void pairLines(List<DiffLine> lines) {
  var at = 0;
  while (at < lines.length) {
    final removed = <int>[], added = <int>[];
    while (at < lines.length && lines[at].kind == DiffKind.removed) {
      removed.add(at++);
    }
    while (at < lines.length && lines[at].kind == DiffKind.added) {
      added.add(at++);
    }
    if (removed.isEmpty && added.isEmpty) {
      at++;
    } else if (removed.isNotEmpty && added.isNotEmpty) {
      _pair(lines, removed, added);
    }
  }
}

void _pair(List<DiffLine> lines, List<int> removed, List<int> added) {
  // Lines that are the same but for their spaces and their ends go together, in order.
  final byWords = <String, List<int>>{};
  String words(int line) => _bare(lines[line].text);
  for (var i = added.length - 1; i >= 0; i--) {
    (byWords[words(added[i])] ??= []).add(i);
  }
  final alike = <(int, int)>[];
  var next = 0;
  for (var i = 0; i < removed.length; i++) {
    final found = byWords[words(removed[i])];
    if (found == null) continue;
    while (found.isNotEmpty && found.last < next) {
      found.removeLast();
    }
    if (found.isEmpty) continue;
    final j = found.removeLast();
    alike.add((i, j));
    next = j + 1;
  }
  void join(int i, int j, DiffOnly? only) {
    DiffLine paired(DiffLine line, int other) => DiffLine(
      line.kind,
      line.text,
      oldNumber: line.oldNumber,
      newNumber: line.newNumber,
      ending: line.ending,
      only: only,
      pair: other,
      file: line.file,
    );
    final a = removed[i], b = added[j];
    lines[a] = paired(lines[a], b);
    lines[b] = paired(lines[b], a);
  }

  // Between two that are alike, the others go together first with first.
  var i = 0, j = 0;
  for (final (a, b) in [...alike, (removed.length, added.length)]) {
    while (i < a && j < b) {
      join(i++, j++, null);
    }
    if (a < removed.length) {
      final one = lines[removed[a]], two = lines[added[b]];
      join(
        a,
        b,
        one.text == two.text
            ? DiffOnly.ending
            : one.ending == two.ending
            ? DiffOnly.spaces
            : null,
      );
    }
    i = a + 1;
    j = b + 1;
  }
}

/// The longest line whose words are compared.
const _longest = 2000;
final _word = RegExp(r'[\p{L}\p{M}\p{N}_]+|\s+|.', unicode: true);

/// What of [before] is not in [after] and the other way round, word by word, as the start and the end of each part in code
/// units.
///
/// Both are empty where there is nothing to tell apart: a line longer than 2,000, or two with so little in common that all
/// of each would be marked.
({List<(int, int)> before, List<(int, int)> after}) changedParts(
  String before,
  String after,
) {
  const nothing = (before: <(int, int)>[], after: <(int, int)>[]);
  if (before.length > _longest || after.length > _longest) return nothing;
  List<String> words(String line) => [
    for (final found in _word.allMatches(line)) found[0]!,
  ];
  final a = words(before), b = words(after);
  final numbers = <String, int>{};
  List<int> numbered(List<String> words) => [
    for (final word in words) numbers[word] ??= numbers.length,
  ];
  final changedA = List.filled(a.length, false);
  final changedB = List.filled(b.length, false);
  if (markChanges(numbered(a), numbered(b), changedA, changedB, work: 200000)) {
    return nothing;
  }
  var common = 0, all = 0;
  for (var i = 0; i < a.length; i++) {
    if (a[i].trim().isEmpty) continue;
    all += a[i].length;
    if (!changedA[i]) common += a[i].length;
  }
  var other = 0;
  for (final word in b) {
    if (word.trim().isNotEmpty) other += word.length;
  }
  if (common * 10 < (all > other ? all : other) * 3) return nothing;
  List<(int, int)> parts(List<String> words, List<bool> changed) {
    final found = <(int, int)>[];
    var from = 0;
    for (var i = 0; i < words.length; i++) {
      final to = from + words[i].length;
      if (changed[i]) {
        if (found.isNotEmpty && found.last.$2 == from) {
          found.last = (found.last.$1, to);
        } else {
          found.add((from, to));
        }
      }
      from = to;
    }
    return found;
  }

  return (before: parts(a, changedA), after: parts(b, changedB));
}
