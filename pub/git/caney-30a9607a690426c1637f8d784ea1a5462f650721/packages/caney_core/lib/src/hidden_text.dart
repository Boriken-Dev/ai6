import 'hidden_ranges.dart';

/// [text] with every character that hides shown as `<U+XXXX>`, so that what a person reads is what the text holds: what draws
/// nothing, what turns the order of a text and what acts on a screen. Tabs and line ends stay.
///
/// Left as it is, where it belongs: a selector that chooses how an emoji, an ideograph or a Mongolian letter is drawn, the
/// joiners of emoji and of the words of scripts that join, and the tags of a flag. Text of a right-to-left script is ordinary
/// text. A character with more than [marks] combining marks has the rest shown, so that a line cannot be stacked out of its
/// row. Half of a surrogate pair is shown, since no text can be drawn with one. With [spellTags] a run of tag characters is
/// the ASCII it spells, `<tags: ...>`.
///
/// Throws [ArgumentError] for a negative [marks].
String showHidden(String text, {int marks = 5, bool spellTags = false}) {
  RangeError.checkNotNegative(marks, 'marks');
  if (_plain.hasMatch(text)) return text;
  final runes = text.runes.toList();
  final shown = _judge(runes, marks);
  final out = StringBuffer();
  for (var at = 0; at < runes.length; at++) {
    final rune = runes[at];
    if (!shown[at]) {
      out.writeCharCode(rune);
    } else if (spellTags && _isTag(rune)) {
      out.write('<tags: ');
      for (; at < runes.length && shown[at] && _isTag(runes[at]); at++) {
        final code = runes[at] - 0xE0000;
        out.writeCharCode(code >= 0x20 && code <= 0x7E ? code : 0x3F);
      }
      out.write('>');
      at--;
    } else {
      out.write('<U+${rune.toRadixString(16).toUpperCase().padLeft(4, '0')}>');
    }
  }
  return out.toString();
}

/// [text], which somebody else may have written, as one line that cannot pass for more: for a name, a title or a notice.
///
/// What [showHidden] would show is left out, but a control or a line or paragraph separator is a space; runs of spaces and
/// line ends are one space and the ends are trimmed. What is left is judged again until it holds nothing that would be
/// shown. A text of more than [most] code points is cut there, with `…`; with [keepEnd] the start is what goes, for an
/// address or a path, whose end says what it is. Only the first (or last) 4 × [most] code points are looked at. Text that
/// is all hidden is empty.
///
/// Throws [ArgumentError] where [most] is under 1.
String oneLine(
  String text, {
  int most = 160,
  bool keepEnd = false,
  int marks = 5,
}) {
  if (most < 1) throw ArgumentError.value(most, 'most', 'must be 1 or more');
  RangeError.checkNotNegative(marks, 'marks');
  // What is looked at stays small whatever was written.
  final limit = most * 4;
  var runes = keepEnd
      ? text.runes.toList()
      : text.runes.take(limit + 1).toList();
  final long = runes.length > limit;
  if (long) {
    runes = keepEnd
        ? runes.sublist(runes.length - limit)
        : runes.sublist(0, limit);
  }
  var line = _settled(runes, marks);
  if (line.length <= most && !long) return String.fromCharCodes(line);
  if (line.length > most) {
    line = keepEnd ? line.sublist(line.length - most) : line.sublist(0, most);
  }
  // A joiner or a flag may have been cut in two, and a mark parted from its letter.
  final cut = String.fromCharCodes(_settled(line, marks, headless: keepEnd));
  return keepEnd ? '…$cut' : '$cut…';
}

/// [runes] made a line until that changes nothing: what is left out makes new neighbours. With [headless] it starts
/// with no space and no combining mark, which would sit on what is written before it.
List<int> _settled(List<int> runes, int marks, {bool headless = false}) {
  while (true) {
    var line = _line(runes, marks);
    if (headless) {
      final start = line.indexWhere(
        (rune) => rune != 0x20 && !_combining.has(rune),
      );
      line = start < 0 ? const [] : line.sublist(start);
    }
    var same = line.length == runes.length;
    for (var at = 0; same && at < line.length; at++) {
      same = line[at] == runes[at];
    }
    if (same) return line;
    runes = line;
  }
}

// Nothing here is in the list or a mark.
final _plain = RegExp(r'^[\t\n\x20-\x7E]*$');

List<int> _line(List<int> runes, int marks) {
  final shown = _judge(runes, marks);
  final line = <int>[];
  var space = false;
  for (var at = 0; at < runes.length; at++) {
    final rune = runes[at];
    if (_isSpace(rune) || (shown[at] && _isControl(rune))) {
      space = line.isNotEmpty;
    } else if (!shown[at]) {
      if (space) line.add(0x20);
      space = false;
      line.add(rune);
    }
  }
  return line;
}

/// Which of [runes] are shown as their code points.
List<bool> _judge(List<int> runes, int marks) {
  final flags = _flags(runes);
  final shown = List<bool>.filled(runes.length, false);
  var run = 0;
  for (var at = 0; at < runes.length; at++) {
    final rune = runes[at];
    // Half a pair: `runes` gives it as itself.
    if (rune >= 0xD800 && rune <= 0xDFFF) {
      shown[at] = true;
      run = 0;
    } else if (_hidden.has(rune)) {
      if (flags.contains(at) || _belongs(runes, at)) continue;
      shown[at] = true;
      run = 0;
    } else if (_stacked.has(rune)) {
      shown[at] = ++run > marks;
    } else {
      run = 0;
    }
  }
  return shown;
}

const _keycap = 0x20E3;

/// Whether the character of the list at [at] is where it does its work.
bool _belongs(List<int> runes, int at) {
  final rune = runes[at];
  final before = at > 0 ? runes[at - 1] : -1;
  final after = at + 1 < runes.length ? runes[at + 1] : -1;
  if (rune == 0x0D) return after == 0x0A;
  if (rune >= 0xFE00 && rune <= 0xFE0F) {
    if (before == 0x23 || before == 0x2A || before >= 0x30 && before <= 0x39) {
      return rune == 0xFE0F && after == _keycap;
    }
    return rune >= 0xFE0E && _pictographic.has(before) ||
        rune <= 0xFE02 && _ideograph.has(before);
  }
  if (rune >= 0xE0100 && rune <= 0xE01EF) return _ideograph.has(before);
  if (rune >= 0x180B && rune <= 0x180D || rune == 0x180F) {
    return _mongolian.has(before);
  }
  if (rune == 0x200C || rune == 0x200D) {
    if (_virama.has(before)) return true;
    if (_joining.has(before) && _joining.has(after)) return true;
    if (rune == 0x200C) {
      // Before a letter, not a mark, of a script that joins.
      return _beforeNonJoiner.has(before) &&
          _joining.has(after) &&
          !_combining.has(after);
    }
    // The first form of heh by itself: the Hijri calendar after a year.
    if (before == 0x0647) return true;
    if (!_pictographic.has(after)) return false;
    if (_pictographic.has(before)) return true;
    final toned = before >= 0x1F3FB && before <= 0x1F3FF || before == 0xFE0F;
    return toned && at > 1 && _pictographic.has(runes[at - 2]);
  }
  return false;
}

/// The places of the tags of each well formed flag: the black flag, the code of a part of a country, and the end.
Set<int> _flags(List<int> runes) {
  final places = <int>{};
  bool letter(int rune) => rune >= 0xE0061 && rune <= 0xE007A;
  bool digit(int rune) => rune >= 0xE0030 && rune <= 0xE0039;
  for (var at = 0; at < runes.length; at++) {
    if (runes[at] != 0x1F3F4) continue;
    var end = at + 1;
    while (end < runes.length && (letter(runes[end]) || digit(runes[end]))) {
      end++;
    }
    final length = end - at - 1;
    if (length >= 3 &&
        length <= 5 &&
        letter(runes[at + 1]) &&
        letter(runes[at + 2]) &&
        end < runes.length &&
        runes[end] == 0xE007F) {
      for (var place = at + 1; place <= end; place++) {
        places.add(place);
      }
    }
  }
  return places;
}

bool _isTag(int rune) => rune >= 0xE0000 && rune <= 0xE007F;

bool _isControl(int rune) =>
    rune < 0x20 ||
    rune >= 0x7F && rune <= 0x9F ||
    rune == 0x2028 ||
    rune == 0x2029;

/// White_Space.
bool _isSpace(int rune) =>
    rune >= 0x09 && rune <= 0x0D ||
    rune == 0x20 ||
    rune == 0x85 ||
    rune == 0xA0 ||
    rune == 0x1680 ||
    rune >= 0x2000 && rune <= 0x200A ||
    rune == 0x2028 ||
    rune == 0x2029 ||
    rune == 0x202F ||
    rune == 0x205F ||
    rune == 0x3000;

final _hidden = _Ranges(hiddenRanges);
final _pictographic = _Ranges(pictographicRanges);
final _joining = _Ranges(joiningRanges);
final _ideograph = _Ranges(ideographRanges);
final _mongolian = _Ranges(mongolianRanges);
final _combining = _Ranges(markRanges);
final _stacked = _Ranges(stackedRanges);
final _virama = _Ranges(viramaRanges);
final _beforeNonJoiner = _Ranges(beforeNonJoinerRanges);

/// Ranges of code points as a generated text has them, `first-last` in hex and in order.
final class _Ranges {
  _Ranges(this._text);

  final String _text;

  late final List<int> _ends = [
    for (final end in _text.split(RegExp('[- ]')))
      if (end.isNotEmpty) int.parse(end, radix: 16),
  ];

  bool has(int rune) {
    var low = 0, high = _ends.length ~/ 2;
    while (low < high) {
      final middle = (low + high) >> 1;
      if (rune < _ends[middle * 2]) {
        high = middle;
      } else if (rune > _ends[middle * 2 + 1]) {
        low = middle + 1;
      } else {
        return true;
      }
    }
    return false;
  }
}
