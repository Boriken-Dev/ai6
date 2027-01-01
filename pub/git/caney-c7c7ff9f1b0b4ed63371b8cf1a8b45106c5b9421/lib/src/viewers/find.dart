// What is looked for, what can be searched and a search over rows of text done by pieces.
import 'dart:async';

import 'package:caney_core/search.dart' show foldForSearch;
import 'package:flutter/foundation.dart';

/// The words looked for in a `FindBar`, and how.
@immutable
final class FindQuery {
  const FindQuery(this.text, {this.matchCase = false});

  final String text;

  /// Only what is written the same. Otherwise any case, and without the marks of Latin letters (`foldForSearch`).
  final bool matchCase;

  bool get isEmpty => text.isEmpty;

  /// Where it is in [within], as pairs of code units, `from` to before `to`, left to right and none overlapping.
  Iterable<(int, int)> matches(String within) sync* {
    if (text.isEmpty) return;
    var sought = text;
    var looked = within;
    // For a text whose folded form is not as long as it is: where each unit of the folded one came from.
    List<int>? starts, ends;
    if (!matchCase) {
      sought = foldForSearch(text);
      if (sought.isEmpty) return;
      if (_plain.hasMatch(within)) {
        looked = within.toLowerCase();
      } else {
        final folded = StringBuffer();
        starts = [];
        ends = [];
        var at = 0;
        for (final rune in within.runes) {
          final width = rune > 0xffff ? 2 : 1;
          final shown = _folds[rune] ??= foldForSearch(
            String.fromCharCode(rune),
          );
          for (var i = 0; i < shown.length; i++) {
            starts.add(at);
            ends.add(at + width);
          }
          folded.write(shown);
          at += width;
          // A mark written after its letter is marked with it.
          if (shown.isEmpty && ends.isNotEmpty && ends.last == at - width) {
            for (var i = ends.length - 1; i >= 0; i--) {
              if (ends[i] != at - width) break;
              ends[i] = at;
            }
          }
        }
        looked = folded.toString();
      }
    }
    var from = 0;
    while (true) {
      final found = looked.indexOf(sought, from);
      if (found < 0) return;
      from = found + sought.length;
      yield starts == null ? (found, from) : (starts[found], ends![from - 1]);
    }
  }

  static final _plain = RegExp(r'^[\x00-\x7F]*$');
  static final _folds = <int, String>{};

  @override
  bool operator ==(Object other) =>
      other is FindQuery && other.text == text && other.matchCase == matchCase;

  @override
  int get hashCode => Object.hash(text, matchCase);
}

/// What a `FindBar` searches: it says how many there are, goes to the nth, and marks them.
///
/// caney's viewers are given a [FindController]. An app's own list is a [ListFind], or a class of its own.
abstract class FindSource extends ChangeNotifier {
  bool _disposed = false;

  /// Whether [dispose] was called.
  bool get isDisposed => _disposed;

  /// What is looked for now.
  FindQuery get query;

  /// Looks for [query] and marks what it finds; an empty one takes the marks away.
  void search(FindQuery query);

  /// How many were found so far.
  int get count;

  /// There are more than [count], which stopped at a bound.
  bool get more => false;

  /// Still looking.
  bool get busy => false;

  /// The one that was gone to, from 0; null for none.
  int? get current;

  /// Goes to the match [index], from 0, and marks it apart.
  void show(int index);

  @override
  void dispose() {
    _disposed = true;
    super.dispose();
  }
}

/// A search over [length] rows of [text], by pieces, so that a long list holds no frame.
///
/// [reveal] brings a row into view, with the match that is [current] in it: the `nth` from 0. The row marks its words
/// with `FindMarked(query: find.query, current: find.currentIn(row), reveal: find.shows)`.
class ListFind extends FindSource {
  ListFind({
    required this.length,
    required this.text,
    required this.reveal,
    this.most = 10000,
  }) : assert(most > 0);

  final int Function() length;
  final String Function(int row) text;
  final void Function(int row, int nth) reveal;

  /// The most matches that are counted.
  final int most;

  /// The characters looked in before the next frame has its turn.
  static const _slice = 128 * 1024;

  /// The row of each match, in order.
  final _found = <int>[];
  FindQuery _query = const FindQuery('');

  /// The first row not yet looked in.
  var _next = 0;
  var _more = false;
  Timer? _timer;
  int? _current;
  var _shows = 0;

  @override
  FindQuery get query => _query;

  @override
  int get count => _found.length;

  @override
  bool get more => _more;

  @override
  bool get busy => _timer != null;

  @override
  int? get current => _current;

  /// Goes up at each [show], so that the same match shown again is brought into view again.
  int get shows => _shows;

  @override
  void search(FindQuery query) {
    if (isDisposed || query == _query) return;
    _query = query;
    _found.clear();
    _next = 0;
    _more = false;
    _current = null;
    _timer?.cancel();
    _timer = null;
    _look();
  }

  /// The rows from [from] on are others than they were: they are looked in again.
  void changed([int from = 0]) {
    if (isDisposed) return;
    while (_found.isNotEmpty && _found.last >= from) {
      _found.removeLast();
    }
    if (from < _next) _next = from;
    _more = false;
    if (_current != null && _current! >= _found.length) _current = null;
    _timer?.cancel();
    _timer = null;
    _look();
  }

  void _look() {
    _timer = null;
    final rows = _query.isEmpty ? 0 : length();
    var left = _slice;
    while (_next < rows && left > 0 && _found.length < most) {
      final row = text(_next);
      left -= row.length + 16;
      for (final _ in _query.matches(row)) {
        if (_found.length >= most) {
          _more = true;
          break;
        }
        _found.add(_next);
      }
      _next++;
    }
    if (_next < rows) {
      if (_found.length >= most) {
        _more = true;
      } else {
        _timer = Timer(Duration.zero, _look);
      }
    }
    notifyListeners();
  }

  /// The first match of [row], or where it would be.
  int _firstOf(int row) {
    var low = 0, high = _found.length;
    while (low < high) {
      final middle = (low + high) >> 1;
      _found[middle] < row ? low = middle + 1 : high = middle;
    }
    return low;
  }

  /// The match gone to where it is in [row], counted from 0 among those of the row; else null.
  int? currentIn(int row) {
    final at = _current;
    if (at == null || _found[at] != row) return null;
    return at - _firstOf(row);
  }

  @override
  void show(int index) {
    if (_found.isEmpty) return;
    final at = _current = index.clamp(0, _found.length - 1);
    _shows++;
    final row = _found[at];
    reveal(row, at - _firstOf(row));
    notifyListeners();
  }

  @override
  void dispose() {
    _timer?.cancel();
    super.dispose();
  }
}

/// What stands between a `FindBar` and the viewer it searches, which may change: what is asked for stays.
class FindController extends FindSource {
  FindSource? _source;
  FindQuery _query = const FindQuery('');

  /// Whether a viewer took it, so that there is something to search.
  bool get attached => _source != null;

  @override
  FindQuery get query => _query;

  @override
  int get count => _source?.count ?? 0;

  @override
  bool get more => _source?.more ?? false;

  @override
  bool get busy => _source?.busy ?? false;

  @override
  int? get current => _source?.current;

  @override
  void search(FindQuery query) {
    if (isDisposed || query == _query) return;
    _query = query;
    _source?.search(query);
    notifyListeners();
  }

  @override
  void show(int index) => _source?.show(index);

  /// Searches [source] from now on. A viewer calls this as it begins, and [detach] as it ends.
  void attach(FindSource source) {
    if (identical(_source, source)) return;
    _drop();
    _source = source..search(_query);
    source.addListener(notifyListeners);
    _later();
  }

  void detach(FindSource source) {
    if (!identical(_source, source)) return;
    _drop();
    _later();
  }

  void _drop() {
    final old = _source;
    if (old == null) return;
    _source = null;
    if (old.isDisposed) return;
    old
      ..removeListener(notifyListeners)
      ..search(const FindQuery(''));
  }

  // A viewer attaches while it is built, when nothing may be told.
  void _later() => scheduleMicrotask(() {
    if (!isDisposed) notifyListeners();
  });

  @override
  void dispose() {
    _drop();
    super.dispose();
  }
}
