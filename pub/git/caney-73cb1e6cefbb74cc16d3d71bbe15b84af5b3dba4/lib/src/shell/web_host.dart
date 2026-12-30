/// The host a browser goes to for a written one (the URL standard's host parser), or that there is none: never
/// another than it would go to. What it would map, and this does not follow, is refused.
library;

import 'host_forms.dart';
import 'punycode.dart';

/// The longest a part of a name and a whole name can be.
const _label = 63, _name = 253;

/// [host], its percent marks undone, as it is gone to: in ASCII and lower case, a number as its four parts, an
/// address of the sixth version in its short form without brackets. Null where it is no host to open.
String? webHost(String host) {
  if (host.contains(':')) return _six(host);
  // Before any letter is encoded, which takes a time that grows as the square of the length.
  if (host.length > 2 * _name + 2) return null;
  final labels = host.split(_dots);
  final rooted = labels.length > 1 && labels.last.isEmpty;
  final named = rooted ? labels.sublist(0, labels.length - 1) : labels;
  var whole = named.length - 1;
  for (final label in named) {
    final length = label.runes.length;
    if (length > _label) return null;
    whole += length;
  }
  if (whole > _name) return null;

  final ascii = <String>[];
  var encoded = named.length - 1;
  for (final written in named) {
    final label = _ascii(written);
    if (label == null || label.length > _label) return null;
    ascii.add(label);
    encoded += label.length;
  }
  if (encoded > _name) return null;
  if (ascii.isNotEmpty && _number.hasMatch(ascii.last)) return _four(ascii);
  return rooted ? '${ascii.join('.')}.' : ascii.join('.');
}

/// The dots of CJK part a name as a full stop does.
final _dots = RegExp('[.\u3002\uff0e\uff61]');

/// What no host holds in ASCII.
final _forbidden = RegExp(r'[\x00-\x20\x7F#/:<>?@\[\\\]^|%]');

/// A label no name may begin with: a mark that goes over what is before it.
final _leadingMark = RegExp(r'^\p{M}', unicode: true);

/// One label in ASCII, or null.
String? _ascii(String written) {
  if (_forbidden.hasMatch(written)) return null;
  final small = StringBuffer();
  for (final rune in written.runes) {
    final letter = String.fromCharCode(rune);
    small.write(
      rune < 128 || _in(_capitals, rune) ? letter.toLowerCase() : letter,
    );
  }
  final label = small.toString();
  if (label.startsWith('xn--')) {
    final read = unicodeHost(label);
    // One that decodes to nothing, or to what a browser would not have written so.
    return read != label && !read.startsWith('xn--') && _kept(read)
        ? label
        : null;
  }
  if (label.runes.every((rune) => rune < 128)) return label;
  return _kept(label) ? asciiHost(label) : null;
}

/// Whether a browser keeps every letter of [label] as it is.
bool _kept(String label) =>
    !_leadingMark.hasMatch(label) &&
    !_dots.hasMatch(label) &&
    !_forbidden.hasMatch(label) &&
    !label.runes.any(
      (rune) =>
          rune >= 0x41 && rune <= 0x5A ||
          rune >= 128 && (_in(_refused, rune) || _in(_capitals, rune)),
    ) &&
    _composed(label);

/// Whether [label] is as a browser composes it (Unicode's NFC).
bool _composed(String label) {
  int? letter;
  var adjacent = false;
  var last = 0;
  for (final rune in label.runes) {
    final rank = _rank(rune);
    if (rank != 0 && rank < last) return false;
    if (letter != null &&
        (adjacent || last != 0 && last < rank) &&
        _joins(letter, rune)) {
      return false;
    }
    adjacent = rank == 0;
    if (adjacent) letter = rune;
    last = rank;
  }
  return true;
}

bool _joins(int first, int second) {
  // Hangul: syllables are made of their letters by their numbers.
  if (first >= 0x1100 && first <= 0x1112) {
    if (second >= 0x1161 && second <= 0x1175) return true;
  }
  if (first >= 0xAC00 && first <= 0xD7A3 && (first - 0xAC00) % 28 == 0) {
    if (second >= 0x11A8 && second <= 0x11C2) return true;
  }
  return _pairs.contains(first * 0x200000 + second);
}

List<int> _numbers(String table) => [
  for (final word in table.split(RegExp('[^0-9A-F]+')))
    if (word.isNotEmpty) int.parse(word, radix: 16),
];

final _refused = _numbers(refusedRanges);
final _capitals = _numbers(capitalRanges);
final _classes = _numbers(classRanges);
final _pairs = () {
  final numbers = _numbers(composedPairs);
  return {
    for (var i = 0; i < numbers.length; i += 2)
      numbers[i] * 0x200000 + numbers[i + 1],
  };
}();

/// The row of [table], rows of [width] that begin with the first and last of a range, that holds [rune], or -1.
int _row(List<int> table, int width, int rune) {
  var from = 0, to = table.length ~/ width - 1;
  while (from <= to) {
    final middle = (from + to) ~/ 2;
    if (rune < table[middle * width]) {
      to = middle - 1;
    } else if (rune > table[middle * width + 1]) {
      from = middle + 1;
    } else {
      return middle;
    }
  }
  return -1;
}

bool _in(List<int> ranges, int rune) => _row(ranges, 2, rune) >= 0;

int _rank(int rune) {
  final row = _row(_classes, 3, rune);
  return row < 0 ? 0 : _classes[row * 3 + 2];
}

/// A last label that makes the whole host a number.
final _number = RegExp(r'^([0-9]+|0x[0-9a-f]*)$');

/// What the last part of a number with one, two, three or four parts is under.
const _rooms = [0x100000000, 0x1000000, 0x10000, 0x100];

/// The four parts of the address [labels] write as a number, or null: figures, `0x` for sixteen, a leading 0 for
/// eight, and the last part for all the parts that are not there.
String? _four(List<String> labels) {
  if (labels.length > 4) return null;
  var address = 0;
  for (var i = 0; i < labels.length; i++) {
    var figures = labels[i];
    var radix = 10;
    if (figures.startsWith('0x')) {
      figures = figures.substring(2);
      radix = 16;
    } else if (figures.length > 1 && figures.startsWith('0')) {
      figures = figures.substring(1);
      radix = 8;
    }
    if (labels[i].isEmpty) return null;
    final value = figures.isEmpty ? 0 : int.tryParse(figures, radix: radix);
    // What int takes besides figures: a sign, a space around.
    if (value == null || !RegExp(r'^[0-9a-f]*$').hasMatch(figures)) return null;
    final last = i == labels.length - 1;
    // Not by a shift: a browser's stops at 32 bits.
    final room = last ? _rooms[i] : 256;
    if (value >= room) return null;
    address += last ? value : value * (1 << 8 * (3 - i));
  }
  return [
    for (var shift = 24; shift >= 0; shift -= 8) address ~/ (1 << shift) % 256,
  ].join('.');
}

/// An address of the sixth version in the one form a browser writes, or null. A zone is none of its.
String? _six(String host) {
  if (host.contains('%')) return null;
  final List<int> bytes;
  try {
    bytes = Uri.parseIPv6Address(host);
  } on FormatException {
    return null;
  }
  final groups = [
    for (var i = 0; i < 16; i += 2) bytes[i] * 256 + bytes[i + 1],
  ];
  // The first longest run of two or more zeros is written `::`.
  var at = -1, run = 1;
  for (var i = 0; i < 8; i++) {
    var end = i;
    while (end < 8 && groups[end] == 0) {
      end++;
    }
    if (end - i > run) {
      at = i;
      run = end - i;
    }
  }
  String written(Iterable<int> part) =>
      part.map((group) => group.toRadixString(16)).join(':');
  return at < 0
      ? written(groups)
      : '${written(groups.take(at))}::${written(groups.skip(at + run))}';
}
