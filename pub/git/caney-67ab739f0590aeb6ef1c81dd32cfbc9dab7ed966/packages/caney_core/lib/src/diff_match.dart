// Which entries of two lists are the same, in order: Myers' algorithm in linear space, bounded by the steps it may take.
import 'dart:typed_data';

/// Marks in [changedA] and [changedB] what has no partner on the other side. [a] and [b] hold a number for each entry, equal
/// for equal entries. After [work] steps what is left is all marked; true where that happened.
bool markChanges(
  List<int> a,
  List<int> b,
  List<bool> changedA,
  List<bool> changedB, {
  required int work,
}) {
  // An entry that is on one side alone is changed whatever else is: taking it out first makes very different texts quick.
  final inA = a.toSet(), inB = b.toSet();
  final atA = <int>[], atB = <int>[];
  for (var i = 0; i < a.length; i++) {
    inB.contains(a[i]) ? atA.add(i) : changedA[i] = true;
  }
  for (var i = 0; i < b.length; i++) {
    inA.contains(b[i]) ? atB.add(i) : changedB[i] = true;
  }
  final match = _Match(
    Int32List.fromList([for (final i in atA) a[i]]),
    Int32List.fromList([for (final i in atB) b[i]]),
    work,
  );
  match.run(0, atA.length, 0, atB.length);
  for (var i = 0; i < atA.length; i++) {
    if (match.changedA[i] != 0) changedA[atA[i]] = true;
  }
  for (var i = 0; i < atB.length; i++) {
    if (match.changedB[i] != 0) changedB[atB[i]] = true;
  }
  _slide(a, changedA, changedB);
  _slide(b, changedB, changedA);
  return match.rough;
}

/// Moves each block of changes as far down as it goes without changing what is kept, so that an added function is told from
/// the line after it, as git does. A block that can stand opposite a change of the [other] side stays there, so that what
/// took a line's place is beside it.
void _slide(List<int> entries, List<bool> changed, List<bool> other) {
  // Where the other side has changes, told by how many kept entries are before them.
  final opposite = <int>{};
  var before = 0;
  for (final gone in other) {
    gone ? opposite.add(before) : before++;
  }
  var at = 0, kept = 0;
  while (at < entries.length) {
    if (!changed[at]) {
      at++;
      kept++;
      continue;
    }
    var start = at, end = at;
    void reach() {
      while (end < entries.length && changed[end]) {
        end++;
      }
    }

    void up() {
      changed[--start] = true;
      changed[--end] = false;
      kept--;
      while (start > 0 && changed[start - 1]) {
        start--;
      }
    }

    reach();
    var size = 0;
    var aligned = false;
    // Again for as long as it grows by meeting another block.
    while (size != end - start) {
      size = end - start;
      while (start > 0 && entries[start - 1] == entries[end - 1]) {
        up();
      }
      aligned = opposite.contains(kept);
      while (end < entries.length && entries[start] == entries[end]) {
        changed[start++] = false;
        changed[end++] = true;
        kept++;
        reach();
        aligned = aligned || opposite.contains(kept);
      }
    }
    while (aligned && !opposite.contains(kept)) {
      up();
    }
    at = end;
  }
}

class _Match {
  _Match(this.a, this.b, this.work)
    : changedA = Uint8List(a.length),
      changedB = Uint8List(b.length),
      _forward = Int32List(a.length + b.length + 4),
      _backward = Int32List(a.length + b.length + 4);

  final Int32List a, b;
  final Uint8List changedA, changedB;
  final Int32List _forward, _backward;
  int work;
  bool rough = false;

  void run(int aFrom, int aTo, int bFrom, int bTo) {
    while (aFrom < aTo && bFrom < bTo && a[aFrom] == b[bFrom]) {
      aFrom++;
      bFrom++;
    }
    while (aFrom < aTo && bFrom < bTo && a[aTo - 1] == b[bTo - 1]) {
      aTo--;
      bTo--;
    }
    final middle = aFrom < aTo && bFrom < bTo
        ? _middle(aFrom, aTo, bFrom, bTo)
        : null;
    if (middle == null) {
      changedA.fillRange(aFrom, aTo, 1);
      changedB.fillRange(bFrom, bTo, 1);
      return;
    }
    final (x, y, u, v) = middle;
    run(aFrom, aFrom + x, bFrom, bFrom + y);
    run(aFrom + u, aTo, bFrom + v, bTo);
  }

  /// The run of equal entries in the middle of a shortest way from one side to the other, as where it begins and ends; null
  /// where the work is used up.
  (int, int, int, int)? _middle(int aFrom, int aTo, int bFrom, int bTo) {
    final n = aTo - aFrom, m = bTo - bFrom;
    final delta = n - m, odd = delta.isOdd;
    final most = (n + m + 1) ~/ 2;
    final centre = most + 1;
    // The furthest each way has come on the diagonal k, as how far into [a]; -1 where no way inside the two lists is on it.
    (int, int) furthest(Int32List reached, int d, int k, bool back) {
      var x = d == 0 ? 0 : -1;
      // Down: one entry of [b] more.
      if (k < d) {
        final down = reached[centre + k + 1];
        if (down >= 0 && down - k <= m) x = down;
      }
      // Right: one entry of [a] more.
      if (k > -d) {
        final left = reached[centre + k - 1];
        if (left >= 0 && left < n && left + 1 > x) x = left + 1;
      }
      work--;
      if (x < 0) {
        reached[centre + k] = -1;
        return (-1, -1);
      }
      final from = x;
      var y = x - k;
      while (x < n &&
          y < m &&
          (back
              ? a[aTo - 1 - x] == b[bTo - 1 - y]
              : a[aFrom + x] == b[bFrom + y])) {
        x++;
        y++;
      }
      reached[centre + k] = x;
      work -= x - from;
      return (from, x);
    }

    for (var d = 0; d <= most; d++) {
      if (work < 0) break;
      for (var k = -d; k <= d; k += 2) {
        final (from, x) = furthest(_forward, d, k, false);
        final other = delta - k;
        if (odd &&
            x >= 0 &&
            other >= -(d - 1) &&
            other <= d - 1 &&
            _backward[centre + other] >= 0 &&
            x + _backward[centre + other] >= n) {
          return (from, from - k, x, x - k);
        }
      }
      for (var k = -d; k <= d; k += 2) {
        final (from, x) = furthest(_backward, d, k, true);
        final other = delta - k;
        if (!odd &&
            x >= 0 &&
            other >= -d &&
            other <= d &&
            _forward[centre + other] >= 0 &&
            x + _forward[centre + other] >= n) {
          return (n - x, m - x + k, n - from, m - from + k);
        }
      }
    }
    rough = true;
    return null;
  }
}
