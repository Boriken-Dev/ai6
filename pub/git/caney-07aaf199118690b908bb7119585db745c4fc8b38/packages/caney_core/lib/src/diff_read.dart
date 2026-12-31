// A unified diff read, as git's and `diff -u` write it.
import 'dart:convert';

import 'diff.dart';

final _hunk = RegExp(
  r'^@@ -(\d{1,9})(?:,(\d{1,9}))? \+(\d{1,9})(?:,(\d{1,9}))? @@ ?(.*)$',
);

/// Headers of git's that say nothing a file's line does not.
const _unsaid = [
  'index ',
  'similarity index ',
  'dissimilarity index ',
  'new file mode ',
  'deleted file mode ',
];

/// What git writes before the two names, `a/` and `b/` or what `diff.mnemonicPrefix` has for them: no folders.
const _given = {'a/', 'b/', 'c/', 'i/', 'o/', 'w/', '1/', '2/'};

/// The prefixes of [old] and [now], null where the two do not begin with two different ones of git's.
(String, String)? _prefixesOf(String old, String now) {
  if (old.length < 2 || now.length < 2) return null;
  final a = old.substring(0, 2), b = now.substring(0, 2);
  return a != b && _given.contains(a) && _given.contains(b) ? (a, b) : null;
}

/// The unified diff [text] as lines: a [DiffKind.file] before each file's, a [DiffKind.gap] for what the diff leaves out
/// between two parts, and as [DiffKind.other] every line that is none of the diff's own, so that nothing is lost.
///
/// Past [limits] only the start is read, and [TextDiff.limit] is [DiffLimit.cut]. Reading takes far less than comparing,
/// so its limits are larger; [DiffLimits.work] is not used.
TextDiff readDiff(
  String text, {
  DiffLimits limits = const DiffLimits(chars: 1024 * 1024, lines: 20000),
}) {
  var cut = false;
  if (text.length > limits.chars) {
    cut = true;
    // At a line's end, so that no line is shown that was never written.
    final end = text.lastIndexOf('\n', limits.chars);
    text = end < 0 ? '' : text.substring(0, end + 1);
  }
  final raw = text.split('\n');
  if (raw.last.isEmpty) raw.removeLast();
  if (raw.length > limits.lines) {
    cut = true;
    raw.length = limits.lines;
  }
  final reader = _Reader(raw)..read();
  pairLines(reader.lines);
  return TextDiff(reader.lines, limit: cut ? DiffLimit.cut : null);
}

class _Reader {
  _Reader(this.raw);

  final List<String> raw;
  final lines = <DiffLine>[];

  /// The file whose headers are being read, until its first part: its names, and what is to stand under them.
  bool _file = false, _git = false;
  String? _old, _new;
  (String, String)? _prefix;
  DiffMove? _move;
  final _under = <String>[];

  /// The line of the file the lines read now are under.
  DiffLine? _of;

  bool _inHunk = false;
  int _oldAt = 1, _newAt = 1, _oldLeft = 0, _newLeft = 0;

  /// The first line of each side that no part of this file has had.
  int _oldSeen = 1, _newSeen = 1;

  void read() {
    for (var at = 0; at < raw.length; at++) {
      var line = raw[at];
      final crlf = line.endsWith('\r');
      if (crlf) line = line.substring(0, line.length - 1);
      if (line.startsWith(r'\') && _noLineEnd()) continue;
      if (_inHunk && _body(at, line, crlf)) continue;
      _inHunk = false;
      at = _header(at, line);
    }
    _flush();
  }

  bool _noLineEnd() {
    if (lines.isEmpty) return false;
    final last = lines.last;
    if (last.kind != DiffKind.kept &&
        last.kind != DiffKind.added &&
        last.kind != DiffKind.removed) {
      return false;
    }
    lines.last = DiffLine(
      last.kind,
      last.text,
      oldNumber: last.oldNumber,
      newNumber: last.newNumber,
      ending: DiffEnding.none,
      file: last.file,
    );
    return true;
  }

  /// Whether the line at [at] is the name before and the name after of another file.
  bool _namesAt(int at) =>
      raw[at].startsWith('--- ') &&
      at + 1 < raw.length &&
      raw[at + 1].startsWith('+++ ');

  /// Takes [line] for one of the part's, by the counts of its header alone, whatever it looks like. False where it is
  /// none of the part's.
  bool _body(int at, String line, bool crlf) {
    final first = line.isEmpty ? ' ' : line[0];
    if (first != ' ' && first != '+' && first != '-') return false;
    if (first != '+' && _oldLeft <= 0 || first != '-' && _newLeft <= 0) {
      // After a part comes a blank, the next file's names or the end of a patch sent by mail.
      final spent = _oldLeft <= 0 && _newLeft <= 0;
      if (line.isEmpty || spent && (line.trimRight() == '--' || _namesAt(at))) {
        return false;
      }
      lines.add(DiffLine(DiffKind.other, line, uncounted: true, file: _of));
      _inHunk = false;
      return true;
    }
    final text = line.isEmpty ? '' : line.substring(1);
    final ending = crlf ? DiffEnding.crlf : DiffEnding.lf;
    switch (first) {
      case '+':
        _newLeft--;
        lines.add(
          DiffLine(
            DiffKind.added,
            text,
            newNumber: _newAt++,
            ending: ending,
            file: _of,
          ),
        );
      case '-':
        _oldLeft--;
        lines.add(
          DiffLine(
            DiffKind.removed,
            text,
            oldNumber: _oldAt++,
            ending: ending,
            file: _of,
          ),
        );
      default:
        _oldLeft--;
        _newLeft--;
        lines.add(
          DiffLine(
            DiffKind.kept,
            text,
            oldNumber: _oldAt++,
            newNumber: _newAt++,
            ending: ending,
            file: _of,
          ),
        );
    }
    return true;
  }

  /// Reads a line outside a part, and gives the last line it took.
  int _header(int at, String line) {
    if (line.startsWith('diff --git ')) {
      _begin();
      _git = true;
      final names = line.substring(11);
      // Names with spaces in them part in the middle where the two are the same, and else where the second one's `b/`
      // begins.
      final middle = names.length ~/ 2;
      var half = names.startsWith('"')
          ? names.indexOf('" ') + 1
          : names.length.isOdd &&
                middle > 2 &&
                names[middle] == ' ' &&
                names.substring(2, middle) == names.substring(middle + 3)
          ? middle
          : names.lastIndexOf(' b/');
      if (half <= 0) half = names.indexOf(' ');
      if (half > 0) {
        _old = _name(names.substring(0, half));
        _new = _name(names.substring(half + 1));
        _prefix = _prefixesOf(_old!, _new!);
      }
    } else if (_namesAt(at)) {
      // Without a `diff --git` each pair of names is a file of its own.
      if (!_file) _begin();
      _old = _name(line.substring(4));
      final after = raw[at + 1];
      _new = _name(
        after.substring(4, after.endsWith('\r') ? after.length - 1 : null),
      );
      return at + 1;
    } else if (_hunk.firstMatch(line) case final found?) {
      _part(found);
    } else if (_file && _unsaid.any(line.startsWith)) {
      // Nothing to show.
    } else if (_file && line.startsWith('rename from ')) {
      _old = '${_prefix?.$1 ?? ''}${_name(line.substring(12))}';
      _move = DiffMove.renamed;
    } else if (_file && line.startsWith('rename to ')) {
      _new = '${_prefix?.$2 ?? ''}${_name(line.substring(10))}';
      _move = DiffMove.renamed;
    } else if (_file && line.startsWith('copy from ')) {
      _old = '${_prefix?.$1 ?? ''}${_name(line.substring(10))}';
      _move = DiffMove.copied;
    } else if (_file && line.startsWith('copy to ')) {
      _new = '${_prefix?.$2 ?? ''}${_name(line.substring(8))}';
      _move = DiffMove.copied;
    } else if (_file && line == 'GIT binary patch') {
      _under.add(line);
      // What follows is the file's bytes as letters, up to the next file.
      while (at + 1 < raw.length && !raw[at + 1].startsWith('diff ')) {
        at++;
      }
    } else {
      if (_file) {
        _under.add(line);
      } else {
        lines.add(DiffLine(DiffKind.other, line, file: _of));
      }
      return at;
    }
    if (_file && line.startsWith('new file mode ')) _old = null;
    if (_file && line.startsWith('deleted file mode ')) _new = null;
    return at;
  }

  void _begin() {
    _flush();
    _file = true;
    _git = false;
    _old = _new = null;
    _prefix = null;
    _move = null;
    _oldSeen = _newSeen = 1;
  }

  /// Puts the file whose headers were read into the lines.
  void _flush() {
    if (!_file) return;
    _file = false;
    var old = _old == '/dev/null' ? null : _old;
    var now = _new == '/dev/null' ? null : _new;
    var prefix = _prefix;
    if (!_git && old != null && now != null) {
      prefix = _prefixesOf(old, now);
      // With no line of git's a name may well begin with a folder of one letter.
      if (prefix != ('a/', 'b/') &&
          prefix != null &&
          old.substring(2) != now.substring(2)) {
        prefix = null;
      }
    }
    if (prefix case (final a, final b)) {
      if (old != null && old.startsWith(a)) old = old.substring(2);
      if (now != null && now.startsWith(b)) now = now.substring(2);
    }
    final file = DiffLine(
      DiffKind.file,
      now ?? old ?? '',
      oldName: old,
      newName: now,
      move: _move,
    );
    lines.add(file);
    _of = file;
    for (final line in _under) {
      lines.add(DiffLine(DiffKind.other, line, file: file));
    }
    _under.clear();
  }

  void _part(RegExpMatch found) {
    _flush();
    int number(int group, int or) => int.tryParse(found[group] ?? '') ?? or;
    _oldLeft = number(2, 1);
    _newLeft = number(4, 1);
    // A part that has nothing of a side stands after the line it names.
    _oldAt = number(1, 1) + (_oldLeft == 0 ? 1 : 0);
    _newAt = number(3, 1) + (_newLeft == 0 ? 1 : 0);
    final skipped = _oldAt - _oldSeen > _newAt - _newSeen
        ? _oldAt - _oldSeen
        : _newAt - _newSeen;
    final heading = found[5]!;
    if (skipped > 0 || heading.isNotEmpty) {
      lines.add(
        DiffLine(
          DiffKind.gap,
          heading,
          count: skipped > 0 ? skipped : 0,
          file: _of,
        ),
      );
    }
    _oldSeen = _oldAt + _oldLeft;
    _newSeen = _newAt + _newLeft;
    _inHunk = true;
  }
}

/// A name as a header writes it: without the time `diff -u` puts after a tab, and out of the quotes git puts around one with
/// bytes that are not plain.
String _name(String written) {
  final tab = written.indexOf('\t');
  var name = tab < 0 ? written : written.substring(0, tab);
  if (name.length < 2 || !name.startsWith('"') || !name.endsWith('"')) {
    return name;
  }
  name = name.substring(1, name.length - 1);
  const plain = {'t': 9, 'n': 10, 'r': 13, '"': 34, r'\': 92};
  final bytes = <int>[];
  for (var at = 0; at < name.length; at++) {
    if (name[at] != r'\' || at + 1 >= name.length) {
      final code = name.codeUnitAt(at);
      final two = code >= 0xd800 && code < 0xdc00 && at + 1 < name.length;
      bytes.addAll(utf8.encode(name.substring(at, at + (two ? 2 : 1))));
      if (two) at++;
      continue;
    }
    final next = name[at + 1];
    final octal = at + 4 <= name.length
        ? int.tryParse(name.substring(at + 1, at + 4), radix: 8)
        : null;
    if (octal != null && octal >= 0 && octal < 256) {
      bytes.add(octal);
      at += 3;
    } else if (plain[next] case final byte?) {
      bytes.add(byte);
      at++;
    } else {
      bytes.add(92);
    }
  }
  return utf8.decode(bytes, allowMalformed: true);
}
