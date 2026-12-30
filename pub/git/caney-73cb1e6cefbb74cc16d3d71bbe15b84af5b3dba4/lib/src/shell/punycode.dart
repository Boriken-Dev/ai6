/// A host name in the two forms it has: as its letters read, and in ASCII, each label of other letters as `xn--` and its
/// Punycode (RFC 3492).
library;

const _base = 36, _tmin = 1, _tmax = 26, _skew = 38, _damp = 700;
const _bias = 72, _first = 128, _prefix = 'xn--';

/// The dots of CJK part a name as a full stop does.
final _dots = RegExp('[.\u3002\uff0e\uff61]');

/// [host] in ASCII, in lower case. No other mapping is made: what is in other letters is encoded as it is written.
String asciiHost(String host) => [
  for (final label in host.toLowerCase().split(_dots))
    label.runes.every((rune) => rune < _first)
        ? label
        : '$_prefix${_encode(label.runes.toList())}',
].join('.');

/// [host] as it reads: a label that is `xn--` and Punycode, decoded. One that is not stays as it is.
String unicodeHost(String host) => [
  for (final label in host.split('.'))
    // A part of a name is no longer than 63, and one that is would take long to read.
    label.length <= 63 && label.toLowerCase().startsWith(_prefix)
        ? _decode(label.substring(_prefix.length).toLowerCase()) ?? label
        : label,
].join('.');

int _adapt(int delta, int points, {required bool first}) {
  delta = first ? delta ~/ _damp : delta ~/ 2;
  delta += delta ~/ points;
  var k = 0;
  while (delta > ((_base - _tmin) * _tmax) ~/ 2) {
    delta ~/= _base - _tmin;
    k += _base;
  }
  return k + (_base - _tmin + 1) * delta ~/ (delta + _skew);
}

int _threshold(int k, int bias) => k <= bias
    ? _tmin
    : k >= bias + _tmax
    ? _tmax
    : k - bias;

/// 0 to 25 are `a` to `z`, 26 to 35 the figures.
int _letter(int digit) => digit < 26 ? 0x61 + digit : 0x30 + digit - 26;

String _encode(List<int> input) {
  final output = [
    for (final rune in input)
      if (rune < _first) rune,
  ];
  final basic = output.length;
  var done = basic, n = _first, delta = 0, bias = _bias;
  if (basic > 0) output.add(0x2D);
  while (done < input.length) {
    final next = input
        .where((rune) => rune >= n)
        .reduce((a, b) => a < b ? a : b);
    delta += (next - n) * (done + 1);
    n = next;
    for (final rune in input) {
      if (rune < n) delta++;
      if (rune != n) continue;
      var q = delta;
      for (var k = _base; ; k += _base) {
        final t = _threshold(k, bias);
        if (q < t) break;
        output.add(_letter(t + (q - t) % (_base - t)));
        q = (q - t) ~/ (_base - t);
      }
      output.add(_letter(q));
      bias = _adapt(delta, done + 1, first: done == basic);
      delta = 0;
      done++;
    }
    delta++;
    n++;
  }
  return String.fromCharCodes(output);
}

/// Null for what is no Punycode of a text with other letters in it.
String? _decode(String input) {
  final dash = input.lastIndexOf('-');
  final output = <int>[if (dash > 0) ...input.substring(0, dash).codeUnits];
  if (output.any((unit) => unit >= _first)) return null;
  var at = dash > 0 ? dash + 1 : 0;
  if (at >= input.length) return null;
  var n = _first, i = 0, bias = _bias;
  // Past this no code point can come of it, and nothing here overflows a browser's integers.
  const most = 0x7FFFFFF;
  while (at < input.length) {
    final before = i;
    var weight = 1;
    for (var k = _base; ; k += _base) {
      if (at >= input.length) return null;
      final unit = input.codeUnitAt(at++);
      final digit = unit >= 0x61 && unit <= 0x7A
          ? unit - 0x61
          : unit >= 0x30 && unit <= 0x39
          ? unit - 0x30 + 26
          : -1;
      if (digit < 0 || digit > (most - i) ~/ weight) return null;
      i += digit * weight;
      final t = _threshold(k, bias);
      if (digit < t) break;
      if (weight > most ~/ (_base - t)) return null;
      weight *= _base - t;
    }
    final points = output.length + 1;
    bias = _adapt(i - before, points, first: before == 0);
    n += i ~/ points;
    i %= points;
    if (n > 0x10FFFF || n >= 0xD800 && n <= 0xDFFF) return null;
    output.insert(i++, n);
  }
  return String.fromCharCodes(output);
}
