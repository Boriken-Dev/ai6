import 'dart:async';
import 'dart:math' as math;

import 'package:flutter/foundation.dart';
import 'package:xterm2/xterm.dart';

/// What is looked for in a terminal and where it stands.
final class TerminalFind extends ChangeNotifier {
  TerminalFind(this._terminal, this._controller);

  /// How many matches are drawn and gone through: the last, which are the newest.
  static const most = 1000;

  /// Where counting ends. The search gives the oldest first, so it must go past [most] to have the newest.
  static const _all = 100000;

  /// How long after new output the search is done again, or ten times as long as the last one took.
  static const _pause = Duration(milliseconds: 300);

  final Terminal _terminal;
  final TerminalController _controller;

  /// The last line in view, from which a new search goes up; null while the terminal is not drawn.
  int? Function()? lastShownLine;

  /// Brings the cells from [begin] to [end] into view.
  void Function(CellOffset begin, CellOffset end)? onFound;

  /// Told as the field is asked for while it is open already.
  final asked = _Asked();

  bool get isOpen => _open;
  bool _open = false;

  String get words => _words;
  String _words = '';

  /// How many there are, [most] at most, and whether there were more.
  int get count => _controller.searchHighlights.length;
  bool get hasMore => _hasMore;
  bool _hasMore = false;

  /// The one gone to, counted from the oldest; -1 for none.
  int get at => _controller.currentSearchHighlight;

  Timer? _again;
  Duration _took = Duration.zero;

  void open() {
    if (_open) return asked.tell();
    _open = true;
    _terminal.addListener(_printed);
    final selected = _controller.selectionFor(_terminal.buffer);
    if (selected != null) {
      final text = _terminal.buffer.getText(selected, true);
      if (text.isNotEmpty && text.length <= 200 && !text.contains('\n')) {
        _words = text;
      }
    }
    _look(anew: true);
  }

  /// Ends the search. The match gone to stays selected, to be copied or, where it is an address, opened from the menu.
  void close() {
    if (!_open) return;
    _open = false;
    _again?.cancel();
    _again = null;
    _terminal.removeListener(_printed);
    final buffer = _terminal.buffer;
    if (_current?.rangeFor(buffer) case final range?) {
      _controller.setSelection(
        buffer.createAnchorFromOffset(range.begin),
        buffer.createAnchorFromOffset(range.end),
        mode: SelectionMode.line,
      );
    }
    _controller.clearSearchHighlights();
    notifyListeners();
  }

  void look(String words) {
    if (words == _words) return;
    _words = words;
    _look(anew: true);
  }

  /// To the match above the one gone to, or below it; past the last it goes on at the other end.
  void step({required bool up}) {
    if (count == 0) return;
    _controller.setCurrentSearchHighlight((at + (up ? -1 : 1)) % count);
    _show();
    notifyListeners();
  }

  TerminalSearchHighlight? get _current =>
      at < 0 ? null : _controller.searchHighlights[at];

  void _show() {
    if (_current?.rangeFor(_terminal.buffer) case final range?) {
      onFound?.call(range.begin, range.end);
    }
  }

  void _printed() {
    if (_words.isEmpty) return;
    _again ??= Timer(
      Duration(
        microseconds: math.max(
          _pause.inMicroseconds,
          10 * _took.inMicroseconds,
        ),
      ),
      () {
        _again = null;
        _look(anew: false);
      },
    );
  }

  void _look({required bool anew}) {
    final watch = Stopwatch()..start();
    final buffer = _terminal.buffer;
    final before = anew ? null : _current?.rangeFor(buffer)?.begin;
    final found = _words.isEmpty
        ? const <TerminalSearchMatch>[]
        : _terminal.search(_words, maxResults: _all);
    _hasMore = found.length > most;
    final ranges = [
      for (final match in found.skip(math.max(0, found.length - most)))
        match.range,
    ];
    // The same one again, or the lowest of those above it or in view.
    final from =
        before ??
        CellOffset(_terminal.viewWidth, lastShownLine?.call() ?? buffer.height);
    final index = ranges.lastIndexWhere(
      (range) =>
          range.begin.y < from.y ||
          range.begin.y == from.y && range.begin.x <= from.x,
    );
    _controller.setSearchHighlights(
      buffer,
      ranges,
      currentIndex: math.max(0, index),
    );
    _took = watch.elapsed;
    if (anew) _show();
    notifyListeners();
  }

  @override
  void dispose() {
    _again?.cancel();
    if (_open) _terminal.removeListener(_printed);
    asked.dispose();
    super.dispose();
  }
}

final class _Asked extends ChangeNotifier {
  void tell() => notifyListeners();
}
