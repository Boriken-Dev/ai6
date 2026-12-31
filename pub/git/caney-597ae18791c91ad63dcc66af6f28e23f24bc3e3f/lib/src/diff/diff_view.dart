// A TextDiff drawn in one column: numbers, signs, changed words, code colours, folded runs, and the way from change to
// change. As a page it scrolls and builds what is in view; inline it is as high as its lines, up to a bound. Where its
// lines can be pressed, one focus node has the keys for all of them.
import 'dart:math' as math;

import 'package:caney_core/diff.dart';
import 'package:caney_core/text.dart';
import 'package:flutter/rendering.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../code/syntax.dart' show CodeKind, CodeSpan;
import '../font_changes.dart';
import '../look/look_tokens.dart';
import '../selected_lines.dart';
import '../shell/focus_ring.dart';
import '../shell/reach.dart';
import '../shell/selectable_text_area.dart';
import '../shell/shell_words.dart';
import '../shell/tool_button.dart';
import '../terminal/terminal_look.dart' show TerminalLook;
import '../text_marks.dart';
import '../viewers/find.dart';
import '../viewers/find_marks.dart';
import 'diff_colors.dart';
import 'diff_press.dart';
import 'diff_rows.dart';

/// A [TextDiff] drawn: line numbers, a `+` or `-` at each changed line, the changed words marked, code in colours where the
/// language is known, unchanged runs folded, and hidden characters shown. Code is read from left to right in every
/// language.
///
/// This one scrolls itself and builds what is in view, so it needs a bounded height; [DiffView.inline] is for a place that
/// scrolls already. Another [diff] object is another difference: it opens at its top, with its runs folded.
///
/// With [onLine] a line of code is a button. The lines are one stop of Tab: Up and Down go from line to line, and Enter,
/// Space or OK press.
class DiffView extends StatefulWidget {
  const DiffView({
    super.key,
    required this.diff,
    this.path,
    this.label,
    this.wrap = true,
    this.contextLines = 3,
    this.style,
    this.onLine,
    this.marks,
    this.find,
  }) : maxHeight = null,
       counts = true,
       assert(contextLines == null || contextLines >= 0);

  /// As high as its lines, for a chat or a card: past [maxHeight] the rest is cut off under a button that doubles the
  /// height at each press.
  const DiffView.inline({
    super.key,
    required this.diff,
    this.path,
    this.label,
    this.wrap = true,
    this.contextLines = 3,
    this.style,
    this.onLine,
    this.marks,
    double this.maxHeight = 400,
    this.counts = true,
  }) : find = null,
       assert(contextLines == null || contextLines >= 0),
       assert(maxHeight > 0);

  final TextDiff diff;

  /// A `FindBar`'s way into the lines of a page: a match in a folded run opens it.
  final FindController? find;

  /// Names the language of the code by its ending, where the diff names no file.
  final String? path;

  /// What a screen reader calls it; `ShellWords.diffLabel` when null.
  final String? label;

  /// Long lines wrap; false, they scroll sideways, with the numbers and signs staying in sight.
  final bool wrap;

  /// The unchanged lines left at each side of a change, the rest folded; null folds nothing.
  final int? contextLines;

  /// Over the monospace style of the code.
  final TextStyle? style;

  /// The height of the lines of [DiffView.inline] before its button is pressed.
  final double? maxHeight;

  /// Whether [DiffView.inline] says above its lines how many were added and removed. False where there is room for few
  /// lines.
  final bool counts;

  /// Told the added, removed or kept line that was pressed; its file is [DiffLine.file]. Null, no line is pressed.
  final void Function(DiffLine line)? onLine;

  /// What a line of code carries of the app's, said as its tooltip says it (`2 comments`); null for nothing. Asked each
  /// time the line is built.
  final String? Function(DiffLine line)? marks;

  @override
  State<DiffView> createState() => _DiffViewState();
}

/// Told by a hit test which row is under a point.
class _RowAt {
  const _RowAt(this.row);

  final int row;
}

class _DiffViewState extends State<DiffView> with FontChanges {
  final _node = FocusNode(debugLabel: 'differences');
  final _vertical = ScrollController();
  final _sideways = ScrollController();
  // Where the list and its last row are, to leave no room under the last one.
  final _list = GlobalKey(debugLabel: 'difference lines');
  final _foot = GlobalKey(debugLabel: 'last line of a difference');

  final _opened = <int>{};
  late List<DiffRow> _rows;
  late List<int> _changes;
  late DiffCode _code;
  late int _digits;

  /// Where lines can be pressed: the one the keys are at, by its place in the diff, and those that are built.
  final _current = ValueNotifier<int?>(null);
  final _built = <int, BuildContext>{};
  final _text = GlobalKey<SelectedLinesState>(debugLabel: 'difference text');

  /// Whether a pointer is down on the lines, and whether it came down with something selected.
  bool _pointing = false, _unselects = false;
  bool _had = false;

  /// The change that was gone to last, and where that left the list; while [_going] it is still on the way there.
  int? _at;
  double? _there;
  bool _going = false;

  /// The folded rows' buttons, by the first line each hides.
  final _folds = <int, FocusNode>{};

  /// The fold the arrows stopped at last, and the way they were going.
  int? _stop;
  bool _stopDown = true;

  /// The row the list is laid out from.
  int _anchor = 0;

  /// Inline: how many times [DiffView.maxHeight] is shown, how many rows begin within that, and whether any is cut off.
  int _times = 1;
  int? _fit;
  bool _cut = false;

  final _words = <int, List<(int, int)>>{};
  DiffColors? _colors;
  ({TextStyle style, TextScaler scaler, double width})? _widest;
  @override
  void forgetMeasures() => _widest = null;

  List<DiffLine> get _lines => widget.diff.lines;

  late final _search = ListFind(
    length: () => _rows.isEmpty ? 0 : _lines.length,
    text: (at) => switch (_lines[at].kind) {
      DiffKind.file || DiffKind.gap => '',
      _ => diffShown(_lines[at].text, _most).shown,
    },
    reveal: _revealMatch,
  );

  @override
  void initState() {
    super.initState();
    _node.addListener(_focusTurned);
    _read();
    _search.addListener(_drawAgain);
    widget.find?.attach(_search);
  }

  void _drawAgain() {
    if (mounted) setState(() {});
  }

  @override
  void didUpdateWidget(DiffView old) {
    super.didUpdateWidget(old);
    if (old.find != widget.find) {
      old.find?.detach(_search);
      widget.find?.attach(_search);
    }
    if (!identical(old.diff, widget.diff) ||
        old.path != widget.path ||
        old.contextLines != widget.contextLines) {
      _opened.clear();
      _at = null;
      _there = null;
      _stop = null;
      _current.value = null;
      _anchor = 0;
      _times = 1;
      _fit = null;
      _cut = false;
      // Without telling anybody: this is in the middle of a build, and the new rows are laid out from here.
      for (final controller in [_vertical, _sideways]) {
        if (controller.hasClients) controller.position.correctPixels(0);
      }
      _read();
      // Who is told may not be told in the middle of a build.
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (mounted) _search.changed();
      });
    }
  }

  void _read() {
    _words.clear();
    _widest = null;
    _code = DiffCode(_lines, widget.path);
    var largest = 1;
    for (final line in _lines) {
      largest = math.max(
        largest,
        math.max(line.oldNumber ?? 0, line.newNumber ?? 0),
      );
    }
    _digits = '$largest'.length;
    _fold();
  }

  void _fold() {
    _rows = nothingChanged(widget.diff)
        ? const []
        : diffRows(_lines, widget.contextLines, _opened);
    _changes = diffChangeRows(_lines, _rows);
    _anchor = math.min(_anchor, math.max(0, _rows.length - 1));
  }

  @override
  void dispose() {
    _search.removeListener(_drawAgain);
    widget.find?.detach(_search);
    _search.dispose();
    _node.dispose();
    _current.dispose();
    for (final node in _folds.values) {
      node.dispose();
    }
    _vertical.dispose();
    _sideways.dispose();
    super.dispose();
  }

  void _open(int row) {
    final (:at, :hidden) = _rows[row];
    final held = _folds[at]?.hasFocus ?? false;
    // The focus goes where the button was: to the first of the lines it hid.
    if (held && widget.onLine != null) _current.value = at;
    setState(() {
      _opened.add(at);
      if (row < _anchor) _anchor += hidden - 1;
      _stop = null;
      _fit = null;
      _fold();
    });
    // The button is gone: the lines have the focus it had.
    if (held && (widget.maxHeight == null || widget.onLine != null)) {
      _node.requestFocus();
    }
  }

  // Getting about.

  void _after(VoidCallback then) {
    WidgetsBinding.instance
      ..addPostFrameCallback((_) {
        if (mounted && _vertical.hasClients) then();
      })
      ..ensureVisualUpdate();
  }

  /// Lays the list out from [anchor], [lead] pixels below its top. [toChange] where that is where a change is.
  void _jump(int anchor, double lead, {bool toChange = false}) {
    if (!_vertical.hasClients) return;
    // In range whatever is laid out, so that nothing springs back.
    _vertical.jumpTo(0);
    _stop = null;
    setState(() {
      _anchor = anchor;
      _there = null;
      _going = toChange;
    });
    _after(() {
      final position = _vertical.position;
      _vertical.jumpTo(math.max(position.minScrollExtent, -lead));
      _after(() {
        _atFoot();
        if (!toChange) return;
        _going = false;
        _there = _vertical.offset;
      });
    });
  }

  /// No room is left under the last line while there are lines above to fill it.
  void _atFoot() {
    final last = _foot.currentContext?.findRenderObject();
    final list = _list.currentContext?.findRenderObject();
    if (last is! RenderBox || list is! RenderBox) return;
    final gap =
        list.size.height -
        last.localToGlobal(Offset(0, last.size.height), ancestor: list).dy;
    if (gap < .5) return;
    final position = _vertical.position;
    _vertical.jumpTo(math.max(position.minScrollExtent, position.pixels - gap));
  }

  bool _goTo(int change) {
    if (change < 0 || change >= _changes.length) return false;
    _at = change;
    if (widget.onLine != null) _current.value = _rows[_changes[change]].at;
    // Two lines of what is before it stay in sight.
    _jump(_changes[change], _lineHeight * 2, toChange: true);
    return true;
  }

  /// Whether the list is somewhere else than where the last change gone to left it.
  bool get _moved =>
      !_going &&
      _vertical.hasClients &&
      (_there == null || (_vertical.offset - _there!).abs() > 1);

  /// The row at the top of what is in view.
  int _topRow() {
    final list = _list.currentContext?.findRenderObject();
    if (list is! RenderBox) return 0;
    final x = 1.0 + (_sideways.hasClients ? _sideways.offset : 0);
    for (var y = 1.0; y < list.size.height; y += _lineHeight) {
      final result = BoxHitTestResult();
      list.hitTest(result, position: Offset(x, y));
      for (final entry in result.path) {
        if (entry.target case RenderMetaData(metaData: _RowAt(:final row))) {
          return row;
        }
      }
    }
    return 0;
  }

  bool _next() {
    if (_at case final at? when !_moved) return _goTo(at + 1);
    final top = _topRow();
    var change = _changes.indexWhere((row) => row >= top);
    // Past the one gone to last while that is still at the top.
    if (change >= 0 && change == _at && _changes[change] - top <= 2) change++;
    return _goTo(change);
  }

  bool _previous() {
    if (_at case final at? when !_moved) return _goTo(at - 1);
    final top = _topRow();
    // From the top of an unread difference, round to the last.
    if (_at == null && top == 0) return _goTo(_changes.length - 1);
    return _goTo(_changes.lastIndexWhere((row) => row < top));
  }

  /// The row at the foot of what is in view.
  int _bottomRow() {
    final list = _list.currentContext?.findRenderObject();
    if (list is! RenderBox) return 0;
    final x = 1.0 + (_sideways.hasClients ? _sideways.offset : 0);
    for (var y = list.size.height - 2; y > 0; y -= _lineHeight) {
      final result = BoxHitTestResult();
      list.hitTest(result, position: Offset(x, y));
      for (final entry in result.path) {
        if (entry.target case RenderMetaData(metaData: _RowAt(:final row))) {
          return row;
        }
      }
    }
    return 0;
  }

  /// Brings line [at] into view, out of a folded run where it is in one.
  void _revealMatch(int at, int nth) {
    var row = _rows.indexWhere(
      (row) => row.at <= at && at < row.at + math.max(1, row.hidden),
    );
    if (row < 0) return;
    final folded = _rows[row].hidden > 0;
    if (folded) {
      _open(row);
      row = _rows.indexWhere((row) => row.at == at && row.hidden == 0);
    }
    // The lines' focus goes along, so that closing the bar does not scroll back from the match.
    if (widget.onLine != null && _isCode(_lines[at])) _current.value = at;
    if (widget.maxHeight != null || !_vertical.hasClients) return;
    if (!folded && row > _topRow() && row < _bottomRow()) return;
    _jump(row, _vertical.position.viewportDimension / 3);
  }

  /// The folded rows whose button is wholly in view, from the top.
  List<int> _foldsInView() {
    final list = _list.currentContext?.findRenderObject();
    if (list is! RenderBox) return const [];
    bool seen(FocusNode? node) {
      final context = node?.context;
      if (context == null || !context.mounted) return false;
      final box = context.findRenderObject();
      if (box is! RenderBox || !box.attached) return false;
      final top = box.localToGlobal(Offset.zero, ancestor: list).dy;
      return top >= -.5 && top + box.size.height <= list.size.height + .5;
    }

    return [
      for (var row = 0; row < _rows.length; row++)
        if (_rows[row].hidden > 0 && seen(_folds[_rows[row].at])) row,
    ];
  }

  int? _foldFocused() {
    for (var row = 0; row < _rows.length; row++) {
      if (_rows[row].hidden > 0 &&
          (_folds[_rows[row].at]?.hasPrimaryFocus ?? false)) {
        return row;
      }
    }
    return null;
  }

  /// Up or Down of a remote, at the lines or at the fold [from]: on to the next fold in view, as to a button, else the
  /// lines go by. False where there is neither.
  bool _step(bool down, int? from) {
    final mark = from ?? (_stopDown == down ? _stop : null);
    final seen = _foldsInView().where(
      (row) => mark == null || (down ? row > mark : row < mark),
    );
    _stopDown = down;
    if (seen.isNotEmpty) {
      final next = down ? seen.first : seen.last;
      _folds[_rows[next].at]!.requestFocus();
      _stop = next;
      return true;
    }
    _stop = mark;
    if (!_scroll(_vertical, (down ? 3 : -3) * _lineHeight)) return false;
    if (from != null) _node.requestFocus();
    return true;
  }

  bool _scroll(ScrollController controller, double by) {
    if (!controller.hasClients) return false;
    final position = controller.position;
    final to = (position.pixels + by).clamp(
      position.minScrollExtent,
      position.maxScrollExtent,
    );
    if ((to - position.pixels).abs() < .5) return false;
    controller.jumpTo(to);
    return true;
  }

  // The lines that can be pressed.

  static bool _isCode(DiffLine line) => switch (line.kind) {
    DiffKind.added || DiffKind.removed || DiffKind.kept => true,
    _ => false,
  };

  /// What scrolls the lines up and down: the view's own list, or for [DiffView.inline] what is around it.
  ScrollPosition? get _position => widget.maxHeight != null
      ? Scrollable.maybeOf(context, axis: Axis.vertical)?.position
      : _vertical.hasClients
      ? _vertical.position
      : null;

  /// Where the line or the button built at [of] stands in what is seen of them: null where it is not built.
  ({double top, double height, double view})? _place(BuildContext? of) {
    if (of == null || !of.mounted) return null;
    final box = of.findRenderObject();
    if (box is! RenderBox || !box.attached) return null;
    final seen = widget.maxHeight == null
        ? _list.currentContext?.findRenderObject()
        : Scrollable.maybeOf(
            context,
            axis: Axis.vertical,
          )?.context.findRenderObject();
    if (seen is! RenderBox) {
      return (top: 0, height: box.size.height, view: double.infinity);
    }
    return (
      top: box.localToGlobal(Offset.zero, ancestor: seen).dy,
      height: box.size.height,
      view: seen.size.height,
    );
  }

  static bool _inView(({double top, double height, double view}) at) =>
      at.top < at.view - .5 && at.top + at.height > .5;

  /// The first line wholly in view, or the [last]; else one that is partly in it.
  int? _seen({bool last = false}) {
    final built = _built.keys.toList()..sort();
    // Inline, what is built past the bound is cut off.
    final fit = widget.maxHeight == null ? null : _fit;
    if (fit != null && fit < _rows.length) {
      built.removeWhere((at) => at >= _rows[fit].at);
    }
    int? partly;
    for (final at in last ? built.reversed : built) {
      final place = _place(_built[at]);
      if (place == null || !_inView(place)) continue;
      if (place.top >= -.5 && place.top + place.height <= place.view + .5) {
        return at;
      }
      partly ??= at;
    }
    return partly;
  }

  /// The first line of code of the difference, or the [last], folded ones aside.
  int? _outermost({bool last = false}) {
    for (final row in last ? _rows.reversed : _rows) {
      if (row.hidden == 0 && _isCode(_lines[row.at])) return row.at;
    }
    return null;
  }

  int? get _currentRow {
    final at = _current.value;
    if (at == null) return null;
    final row = _rows.indexWhere((row) => row.hidden == 0 && row.at == at);
    return row < 0 ? null : row;
  }

  /// Scrolls by the least that shows what is built at [of]; of one higher than the view, the end it is come to at.
  void _reveal(BuildContext? of, {bool down = true}) {
    final place = _place(of);
    final position = _position;
    if (place == null || position == null || !place.view.isFinite) return;
    final over = -place.top, under = place.top + place.height - place.view;
    final by = place.height > place.view
        ? (down ? -over : under)
        : over > .5
        ? -over
        : under > .5
        ? under
        : 0.0;
    if (by != 0) _scrollBy(position, by);
  }

  /// [by] pixels down what is read, whichever way [position] counts.
  bool _scrollBy(ScrollPosition position, double by) {
    final to =
        (position.pixels +
                (position.axisDirection == AxisDirection.up ? -by : by))
            .clamp(position.minScrollExtent, position.maxScrollExtent);
    if ((to - position.pixels).abs() < .5) return false;
    position.jumpTo(to);
    return true;
  }

  /// The keys come to the lines: to the one they were at last, else the first in view.
  void _arrive() {
    if (!mounted || !_node.hasPrimaryFocus) return;
    final at = _current.value;
    if (at == null && widget.maxHeight == null) {
      _current.value = _seen();
    } else if (at == null) {
      // A Tab has already scrolled what is around to the end of the whole difference, so it says nothing of what was in
      // view: the first line is come to.
      final first = _current.value = _outermost();
      _reveal(_built[first]);
    } else if (_built[at] case final line?) {
      _reveal(line);
    } else if (_currentRow case final row? when widget.maxHeight == null) {
      _jump(row, _lineHeight * 2);
    }
  }

  void _focusTurned() {
    final has = _node.hasPrimaryFocus;
    final pressing = widget.onLine != null;
    // A remote at a fold does not take the lines around it for something beside it.
    _node.skipTraversal =
        pressing && !has && _node.hasFocus && byArrows(context);
    if (has == _had) return;
    _had = has;
    // A pointer brings the focus to where it is, and nothing is to move under it.
    if (!has || !pressing || _pointing) return;
    WidgetsBinding.instance
      ..addPostFrameCallback((_) => _arrive())
      ..ensureVisualUpdate();
  }

  /// After a scroll by the keys: the line they are at is one that is seen.
  void _keep() {
    final at = _current.value;
    final place = at == null ? null : _place(_built[at]);
    if (place == null || !_inView(place)) _current.value = _seen();
  }

  /// Up or Down where lines can be pressed: on to the next line or fold. [from] is the fold that has the focus. False
  /// where there is nowhere to go that way.
  bool _go(bool down, int? from) {
    var row = from;
    if (row == null) {
      final at = _current.value;
      final place = at == null ? null : _place(_built[at]);
      if (place != null && _inView(place)) {
        row = _currentRow;
        // The rest of a line that is higher than the view, before the next one.
        final rest = down ? place.top + place.height - place.view : -place.top;
        final position = _position;
        if (place.height > place.view && rest > .5 && position != null) {
          final step = math.min(rest, 3 * _lineHeight);
          if (_scrollBy(position, down ? step : -step)) return true;
        }
      }
    }
    // Inline, the rows that are cut off are none to go to.
    final count = widget.maxHeight == null
        ? _rows.length
        : math.min(_fit ?? _rows.length, _rows.length);
    int? next;
    if (row == null) {
      final at = _seen(last: !down);
      final found = at == null
          ? -1
          : _rows.indexWhere((row) => row.hidden == 0 && row.at == at);
      if (found >= 0) next = found;
    } else {
      for (
        var i = row + (down ? 1 : -1);
        i >= 0 && i < count;
        i += down ? 1 : -1
      ) {
        if (_rows[i].hidden > 0 || _isCode(_lines[_rows[i].at])) {
          next = i;
          break;
        }
      }
    }
    if (next == null) {
      // What stands before the first line and after the last is still to be read.
      if (widget.maxHeight != null) return false;
      return _scroll(_vertical, (down ? 3 : -3) * _lineHeight);
    }
    final (:at, :hidden) = _rows[next];
    if (hidden > 0) {
      final node = _folds[at];
      if (node?.context == null) {
        return _scroll(_vertical, (down ? 3 : -3) * _lineHeight);
      }
      node!.requestFocus();
      _reveal(node.context, down: down);
    } else {
      _current.value = at;
      if (!_node.hasPrimaryFocus) _node.requestFocus();
      _reveal(_built[at], down: down);
    }
    return true;
  }

  /// Enter, Space or OK. A line that is not seen is shown, and not pressed.
  void _press() {
    final at = _current.value;
    final place = at == null ? null : _place(_built[at]);
    if (at == null || place == null || !_inView(place)) return _arrive();
    widget.onLine?.call(_lines[at]);
  }

  /// A tap on line [at].
  void _tapped(int at) {
    _current.value = at;
    _node.requestFocus();
    if (_unselects) {
      // This press was to end the selection, and does no more.
      _text.currentContext?.findAncestorStateOfType<SelectableRegionState>()
        ?..clearSelection()
        ..hideToolbar();
      return;
    }
    widget.onLine?.call(_lines[at]);
  }

  /// A screen reader's tap on line [at].
  void _asked(int at) {
    _current.value = at;
    _node.requestFocus();
    widget.onLine?.call(_lines[at]);
  }

  /// [child] with the pointer's part in the focus of the lines.
  Widget _pointed(Widget child) => Listener(
    onPointerDown: (_) {
      _pointing = true;
      if (!_node.hasFocus) _node.requestFocus();
    },
    onPointerUp: (_) => _pointing = false,
    onPointerCancel: (_) => _pointing = false,
    child: MetaData(metaData: TakesKeys(_node.requestFocus), child: child),
  );

  KeyEventResult _key(FocusNode node, KeyEvent event) {
    if (event is KeyUpEvent) return KeyEventResult.ignored;
    final keys = HardwareKeyboard.instance;
    final key = event.logicalKey;
    if (keys.isControlPressed || keys.isMetaPressed || keys.isAltPressed) {
      return KeyEventResult.ignored;
    }
    KeyEventResult did(bool done) =>
        done ? KeyEventResult.handled : KeyEventResult.ignored;
    final shift = keys.isShiftPressed;
    final page = widget.maxHeight == null;
    final pressing = widget.onLine != null;
    if (page &&
        (key == LogicalKeyboardKey.f7 ||
            !shift &&
                (key == LogicalKeyboardKey.keyN ||
                    key == LogicalKeyboardKey.keyP))) {
      if (_changes.isEmpty) return KeyEventResult.ignored;
      (key == LogicalKeyboardKey.keyP || shift) ? _previous() : _next();
      return KeyEventResult.handled;
    }
    if (shift || page && !_vertical.hasClients) return KeyEventResult.ignored;
    final up = key == LogicalKeyboardKey.arrowUp;
    if ((pressing || byArrows(context)) &&
        (up || key == LogicalKeyboardKey.arrowDown)) {
      final fold = node.hasPrimaryFocus ? null : _foldFocused();
      if (node.hasPrimaryFocus || fold != null) {
        return did(pressing ? _go(!up, fold) : _step(!up, fold));
      }
    }
    // The rest is the list's own, and not a button's in it.
    if (!node.hasPrimaryFocus) return KeyEventResult.ignored;
    if (pressing && (isOk(key) || key == LogicalKeyboardKey.space)) {
      // Held down, it presses once.
      if (event is KeyDownEvent) _press();
      return KeyEventResult.handled;
    }
    if (!page) return KeyEventResult.ignored;
    // A remote's OK; a keyboard's Enter only where the arrows are a remote's.
    if (isOk(key) &&
        (byArrows(context) ||
            key == LogicalKeyboardKey.select ||
            key == LogicalKeyboardKey.gameButtonA)) {
      if (_changes.isEmpty) return KeyEventResult.ignored;
      if (!_next()) _goTo(0);
      return KeyEventResult.handled;
    }
    final line = _lineHeight;
    final screen = _vertical.position.viewportDimension * .9;
    bool paged(double by) {
      final done = _scroll(_vertical, by);
      if (done && pressing) _after(_keep);
      return done;
    }

    void end({required bool last}) {
      if (pressing) _current.value = _outermost(last: last);
    }

    switch (key) {
      case LogicalKeyboardKey.arrowUp:
        return did(_scroll(_vertical, -line * 3));
      case LogicalKeyboardKey.arrowDown:
        return did(_scroll(_vertical, line * 3));
      case LogicalKeyboardKey.pageUp:
        return did(paged(-screen));
      case LogicalKeyboardKey.pageDown:
        return did(paged(screen));
      case LogicalKeyboardKey.home:
        end(last: false);
        _jump(0, 0);
      case LogicalKeyboardKey.end:
        end(last: true);
        _jump(_rows.length, _vertical.position.viewportDimension);
      // Where lines wrap, left and right are for what is beside the view.
      case LogicalKeyboardKey.arrowLeft when !widget.wrap:
        return did(_scroll(_sideways, -line * 4));
      case LogicalKeyboardKey.arrowRight when !widget.wrap:
        return did(_scroll(_sideways, line * 4));
      default:
        return KeyEventResult.ignored;
    }
    return KeyEventResult.handled;
  }

  // Drawing.

  late TextStyle _style;
  late TextScaler _scaler;
  late double _charWidth, _lineHeight;

  void _measure(BuildContext context) {
    final look = LookTokens.of(context);
    if (_colors?.look != look) _colors = DiffColors(look);
    final body = Theme.of(context).textTheme.bodyMedium ?? const TextStyle();
    _style = body
        .copyWith(
          fontFamily: 'monospace',
          fontFamilyFallback: TerminalLook.systemFonts,
          fontSize: (body.fontSize ?? 14) * .92,
          height: 1.45,
          letterSpacing: 0,
          color: _colors!.text(look.surface),
        )
        .merge(widget.style);
    _scaler = MediaQuery.textScalerOf(context);
    final one = TextPainter(
      text: TextSpan(text: '0', style: _style),
      textDirection: TextDirection.ltr,
      textScaler: _scaler,
    )..layout();
    _charWidth = one.width;
    _lineHeight = one.height;
    one.dispose();
  }

  int get _most => widget.maxHeight == null ? diffLongest : diffLongestInline;

  double get _numberWidth => _digits * _charWidth + 1;
  double get _gutterWidth => 4 + _numberWidth * 2 + 8 + 6 + _charWidth * 2 + 4;

  /// The width of the longest lines, for those that do not wrap.
  double _codeWidth() {
    if (_widest case final held?
        when held.style == _style && held.scaler == _scaler) {
      return held.width;
    }
    // A character past ASCII may be twice as wide. What is drawn is weighed: a hidden one is eight characters.
    int weight(String shown) {
      var found = 0;
      for (var i = 0; i < shown.length; i++) {
        final unit = shown.codeUnitAt(i);
        found += unit == 9
            ? 4
            : unit < 128
            ? 1
            : 2;
      }
      return found;
    }

    final longest = <(int, String)>[];
    for (final line in _lines) {
      final shown = diffShown(line.text, _most).shown;
      final found = weight(shown);
      if (longest.length < 20) {
        longest.add((found, shown));
        longest.sort((a, b) => a.$1.compareTo(b.$1));
      } else if (found > longest.first.$1) {
        longest[0] = (found, shown);
        longest.sort((a, b) => a.$1.compareTo(b.$1));
      }
    }
    var width = 0.0;
    for (final (_, text) in longest) {
      final painter = TextPainter(
        text: TextSpan(
          children: _spans(text, const [], const [], null),
          style: _style,
        ),
        textDirection: TextDirection.ltr,
        textScaler: _scaler,
      )..layout();
      width = math.max(width, painter.width);
      painter.dispose();
    }
    width += 24;
    _widest = (style: _style, scaler: _scaler, width: width);
    return width;
  }

  /// [shown] in the colours of [code], the parts in [marks] on [mark] and underlined, and each tab four wide while it
  /// stays a tab to copy.
  List<TextSpan> _spans(
    String shown,
    List<CodeSpan> code,
    List<(int, int)> marks,
    Color? mark, [
    Color? ground,
  ]) {
    final colors = _colors!;
    final under = ground ?? colors.look.surface;
    final cuts = <int>{0, shown.length};
    for (final span in code) {
      cuts
        ..add(math.min(span.start, shown.length))
        ..add(math.min(span.end, shown.length));
    }
    for (final (from, to) in marks) {
      cuts
        ..add(from)
        ..add(to);
    }
    for (
      var at = shown.indexOf('\t');
      at >= 0;
      at = shown.indexOf('\t', at + 1)
    ) {
      cuts
        ..add(at)
        ..add(at + 1);
    }
    final ends = cuts.toList()..sort();
    final spans = <TextSpan>[];
    var c = 0, m = 0;
    for (var i = 0; i + 1 < ends.length; i++) {
      final from = ends[i], to = ends[i + 1];
      while (c < code.length && code[c].end <= from) {
        c++;
      }
      while (m < marks.length && marks[m].$2 <= from) {
        m++;
      }
      final kind = c < code.length && code[c].start <= from
          ? code[c].kind
          : CodeKind.plain;
      final marked = m < marks.length && marks[m].$1 <= from;
      var style = colors.code(kind, marked ? mark! : under);
      if (marked) {
        style = style.copyWith(
          backgroundColor: mark,
          decoration: TextDecoration.underline,
          decorationColor: style.color,
        );
      }
      final text = shown.substring(from, to);
      if (text == '\t') style = style.copyWith(letterSpacing: _charWidth * 3);
      spans.add(TextSpan(text: text, style: style));
    }
    return spans;
  }

  /// The changed parts of line [at], which another took the place of or whose place it took.
  List<(int, int)> _changed(int at) {
    final line = _lines[at];
    final other = line.pair;
    if (other == null || line.only == DiffOnly.ending) return const [];
    if (_words[at] case final found?) return found;
    final removed = line.kind == DiffKind.removed ? at : other;
    final added = line.kind == DiffKind.removed ? other : at;
    final parts = changedParts(
      diffShown(_lines[removed].text, _most).shown,
      diffShown(_lines[added].text, _most).shown,
    );
    _words[removed] = parts.before;
    _words[added] = parts.after;
    return _words[at]!;
  }

  List<String> _notes(int at, int cut, ShellWords words) {
    final line = _lines[at];
    String end(DiffEnding ending) => switch (ending) {
      DiffEnding.lf => 'LF',
      DiffEnding.crlf => 'CRLF',
      DiffEnding.none => words.diffNoLineEnd,
    };
    // Said once, at the line that is there now.
    final told = line.kind == DiffKind.added ? line.only : null;
    return [
      if (told == DiffOnly.spaces) words.diffSpaces,
      if (told == DiffOnly.ending)
        words.diffOnlyEnding(end(_lines[line.pair!].ending), end(line.ending))
      else if (line.ending == DiffEnding.none)
        words.diffNoNewline,
      if (cut > 0) words.diffMore(cut),
      if (line.uncounted) words.diffUncounted,
    ];
  }

  Widget _codeText(String shown, List<TextSpan> spans) => Text.rich(
    // An empty line holds a place, so that a selection has something of it to copy.
    TextSpan(
      style: _style,
      children: shown.isEmpty ? const [TextSpan(text: heldLine)] : spans,
    ),
    textDirection: TextDirection.ltr,
    softWrap: widget.wrap,
  );

  /// The numbers and the sign; in the room after the sign, [mark]'s, or with [add] that one can be made.
  Widget _gutter(DiffLine line, Color ground, String? mark, bool add) {
    final colors = _colors!;
    final numbers = _style.copyWith(color: colors.muted(ground));
    Widget number(int? value) => SizedBox(
      width: _numberWidth,
      child: value == null
          ? null
          : Text(
              '$value',
              style: numbers,
              textAlign: TextAlign.right,
              softWrap: false,
            ),
    );
    final sign = switch (line.kind) {
      DiffKind.added => ('+', colors.success(ground)),
      DiffKind.removed => ('-', colors.danger(ground)),
      _ => null,
    };
    Widget gutter = SizedBox(
      width: _gutterWidth,
      child: Padding(
        padding: const EdgeInsets.symmetric(horizontal: 4),
        child: Row(
          crossAxisAlignment: CrossAxisAlignment.start,
          textDirection: TextDirection.ltr,
          children: [
            number(line.oldNumber),
            const SizedBox(width: 8),
            number(line.newNumber),
            const SizedBox(width: 6),
            if (sign case (final glyph, final color))
              Text(
                glyph,
                style: _style.copyWith(
                  color: color,
                  fontWeight: FontWeight.w700,
                ),
              ),
          ],
        ),
      ),
    );
    if (mark != null || add) {
      // The sign has two characters' room and takes one: the other and the margin are free.
      final room = _charWidth + 4;
      gutter = Stack(
        children: [
          gutter,
          Positioned(
            right: 0,
            top: 0,
            width: room,
            height: _lineHeight,
            child: Icon(
              mark != null ? Icons.bookmark : Icons.add_circle_outline,
              size: math.min(room, _lineHeight),
              color: mark != null ? colors.text(ground) : colors.muted(ground),
            ),
          ),
        ],
      );
    }
    if (mark != null) {
      gutter = Tooltip(message: mark, child: gutter);
    }
    return SelectionContainer.disabled(
      child: ColoredBox(color: ground, child: gutter),
    );
  }

  /// A line of the text or of the diff, with what a screen reader hears of it, and where it can be pressed, a button.
  Widget _line(int at, ShellWords words) {
    final line = _lines[at];
    final (:shown, :cut) = diffShown(line.text, _most);
    final notes = _notes(at, cut, words);
    final code = _isCode(line);
    final mark = code ? widget.marks?.call(line) : null;
    final said = shown.isEmpty ? words.diffBlank : shown;
    final label = [
      switch (line.kind) {
        DiffKind.added => words.diffAdded(line.newNumber ?? 0, said),
        DiffKind.removed => words.diffRemoved(line.oldNumber ?? 0, said),
        DiffKind.kept => words.diffKept(line.newNumber ?? 0, said),
        _ => said,
      },
      ...notes,
      ?mark,
    ].join(', ');
    Widget drawn({bool hovered = false, bool add = false}) =>
        _drawn(at, shown, notes, mark, hovered: hovered, add: add);
    if (code && widget.onLine != null) {
      return DiffPressable(
        key: ValueKey(('line', at)),
        at: at,
        built: _built,
        current: _current,
        lines: _node,
        label: label,
        onDown: () => _unselects = _text.currentState?.selected ?? false,
        onTap: () => _tapped(at),
        onRead: () => _asked(at),
        builder: (hovered, ringed) =>
            drawn(hovered: hovered, add: mark == null && (hovered || ringed)),
      );
    }
    return Semantics(
      container: true,
      label: label,
      excludeSemantics: true,
      child: drawn(),
    );
  }

  /// Line [at] as it is seen: [shown] of its text, its [notes] under it, its [mark] in the gutter.
  Widget _drawn(
    int at,
    String shown,
    List<String> notes,
    String? mark, {
    required bool hovered,
    required bool add,
  }) {
    final colors = _colors!;
    final line = _lines[at];
    var (ground, changed) = switch (line.kind) {
      DiffKind.added => (colors.added, colors.addedMark),
      DiffKind.removed => (colors.removed, colors.removedMark),
      _ => (colors.look.surface, null),
    };
    // Every colour over it is chosen for the ground it is on.
    if (hovered) {
      ground = Color.alphaBlend(
        colors.look.text.withValues(alpha: .07),
        ground,
      );
    }
    final spans = line.kind == DiffKind.other
        ? [
            TextSpan(
              text: shown,
              style: TextStyle(color: colors.muted(ground)),
            ),
          ]
        : _spans(
            shown,
            _code.spans(at, shown),
            changed == null ? const [] : _changed(at),
            changed,
            ground,
          );
    final noted = notes.isEmpty
        ? null
        : SelectionContainer.disabled(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                for (final note in notes)
                  Text(
                    note,
                    style: _style.copyWith(
                      color: colors.muted(ground),
                      fontStyle: FontStyle.italic,
                    ),
                  ),
              ],
            ),
          );
    final body = Padding(
      padding: const EdgeInsets.only(left: 4, right: 4),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          if (widget.find == null)
            _codeText(shown, spans)
          else
            FindMarked(
              query: _search.query,
              current: _search.currentIn(at),
              reveal: _search.shows,
              child: _codeText(shown, spans),
            ),
          ?noted,
        ],
      ),
    );
    return Directionality(
      textDirection: TextDirection.ltr,
      child: ColoredBox(
        color: ground,
        child: widget.wrap
            ? Row(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  _gutter(line, ground, mark, add),
                  Expanded(child: body),
                ],
              )
            // The numbers and the sign stay where they are while the code goes by under them.
            : Stack(
                children: [
                  Padding(
                    padding: EdgeInsets.only(left: _gutterWidth),
                    child: body,
                  ),
                  Positioned(
                    left: 0,
                    top: 0,
                    bottom: 0,
                    child: ListenableBuilder(
                      listenable: _sideways,
                      builder: (context, child) => Transform.translate(
                        offset: Offset(
                          _sideways.hasClients ? _sideways.offset : 0,
                          0,
                        ),
                        child: child,
                      ),
                      child: _gutter(line, ground, mark, add),
                    ),
                  ),
                ],
              ),
      ),
    );
  }

  /// A file's name, over its lines.
  Widget _file(DiffLine line, ShellWords words) {
    final colors = _colors!;
    final ground = colors.look.raised;
    String name(String text) =>
        showHidden(text).replaceAll(RegExp(r'[\n\r\t]'), ' ');
    final (old, now) = (line.oldName, line.newName);
    // Two names say that the file moved only where the diff says so.
    final said = old != null && now != null && old != now
        ? switch (line.move) {
            DiffMove.renamed => words.diffRenamed,
            DiffMove.copied => words.diffCopied,
            null => words.diffNames,
          }(name(old), name(now))
        : name(line.text);
    final state = old == null && now != null
        ? words.diffNewFile
        : now == null && old != null
        ? words.diffDeletedFile
        : null;
    return Semantics(
      container: true,
      header: true,
      child: ColoredBox(
        color: ground,
        child: Padding(
          padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 6),
          child: Wrap(
            spacing: 8,
            children: [
              Text(
                said,
                style: _style.copyWith(
                  color: colors.text(ground),
                  fontWeight: FontWeight.w700,
                ),
              ),
              if (state != null)
                Text(
                  state,
                  style: _style.copyWith(color: colors.muted(ground)),
                ),
            ],
          ),
        ),
      ),
    );
  }

  Widget _skipped(DiffLine line, ShellWords words) {
    final colors = _colors!;
    final ground = colors.look.raised;
    final count = line.count ?? 0;
    final said = [
      if (count > 0) words.diffSkipped(count),
      if (line.text.isNotEmpty) diffShown(line.text).shown,
    ].join(' · ');
    return Semantics(
      container: true,
      child: ColoredBox(
        color: ground,
        child: Padding(
          padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 2),
          child: Text(
            said,
            style: _style.copyWith(color: colors.muted(ground)),
          ),
        ),
      ),
    );
  }

  Widget _folded(int row, ShellWords words) {
    final colors = _colors!;
    final ground = colors.look.raised;
    final (:at, :hidden) = _rows[row];
    final radius = BorderRadius.circular(colors.look.controlRadius * .5);
    return SelectionContainer.disabled(
      key: ValueKey(at),
      child: ColoredBox(
        color: ground,
        child: FocusRing(
          radius: radius,
          child: TextButton(
            focusNode: _folds.putIfAbsent(
              at,
              () => FocusNode(debugLabel: 'folded lines'),
            ),
            onPressed: () => _open(row),
            style: TextButton.styleFrom(
              foregroundColor: colors.muted(ground),
              textStyle: _style,
              shape: RoundedRectangleBorder(borderRadius: radius),
              padding: const EdgeInsets.symmetric(horizontal: 8),
              minimumSize: Size(double.infinity, _lineHeight + 8),
              tapTargetSize: MaterialTapTargetSize.shrinkWrap,
              alignment: AlignmentDirectional.centerStart,
            ),
            child: Text(words.diffSame(hidden)),
          ),
        ),
      ),
    );
  }

  Widget _row(int row, ShellWords words) {
    final (:at, :hidden) = _rows[row];
    final line = _lines[at];
    final child = hidden > 0
        ? _folded(row, words)
        : switch (line.kind) {
            DiffKind.file => SelectionContainer.disabled(
              child: _file(line, words),
            ),
            DiffKind.gap => SelectionContainer.disabled(
              child: _skipped(line, words),
            ),
            _ => _line(at, words),
          };
    if (widget.maxHeight != null) return child;
    final marked = MetaData(
      metaData: _RowAt(row),
      behavior: HitTestBehavior.translucent,
      child: child,
    );
    return row == _rows.length - 1
        ? KeyedSubtree(key: _foot, child: marked)
        : marked;
  }

  /// [child] as wide as the longest line, scrolling sideways, where lines do not wrap.
  Widget _wide(Widget child, {bool bounded = true}) {
    if (widget.wrap) return child;
    return LayoutBuilder(
      builder: (context, room) => Scrollbar(
        controller: _sideways,
        notificationPredicate: (note) =>
            note.depth == 0 && note.metrics.axis == Axis.horizontal,
        child: SingleChildScrollView(
          controller: _sideways,
          scrollDirection: Axis.horizontal,
          child: SizedBox(
            width: math.max(room.maxWidth, _gutterWidth + _codeWidth()),
            height: bounded ? room.maxHeight : null,
            child: child,
          ),
        ),
      ),
    );
  }

  Widget _page(BuildContext context, ShellWords words) {
    final list = CustomScrollView(
      key: _list,
      controller: _vertical,
      center: const ValueKey('anchor'),
      slivers: [
        SliverList.builder(
          itemCount: _anchor,
          itemBuilder: (context, i) => _row(_anchor - 1 - i, words),
        ),
        SliverList.builder(
          key: const ValueKey('anchor'),
          itemCount: _rows.length - _anchor,
          itemBuilder: (context, i) => _row(_anchor + i, words),
        ),
      ],
    );
    final quiet = ScrollConfiguration.of(context).copyWith(scrollbars: false);
    return Semantics(
      container: true,
      label: widget.label ?? words.diffLabel,
      explicitChildNodes: true,
      child: ListenableBuilder(
        listenable: Listenable.merge([_node, _current]),
        builder: (context, child) => FocusRing(
          radius: BorderRadius.zero,
          // Where a line has the ring, the lines around it have none.
          shown:
              _node.hasPrimaryFocus &&
              (widget.onLine == null || _current.value == null),
          child: child!,
        ),
        child: Focus(
          focusNode: _node,
          autofocus: byArrows(context),
          onKeyEvent: _key,
          // A screen reader's focus is the line's then.
          includeSemantics: widget.onLine == null,
          child: _pointed(
            SelectedLines(
              key: _text,
              child: Scrollbar(
                controller: _vertical,
                notificationPredicate: (note) =>
                    note.metrics.axis == Axis.vertical,
                child: ScrollConfiguration(behavior: quiet, child: _wide(list)),
              ),
            ),
          ),
        ),
      ),
    );
  }

  /// Told as the lines are laid out, so it takes hold after the frame.
  void _bound(int fit, bool cut) {
    if (fit == _fit && cut == _cut) return;
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (!mounted) return;
      setState(() {
        _fit = fit;
        _cut = cut;
      });
    });
  }

  Widget _inline(BuildContext context, ShellWords words) {
    final height = widget.maxHeight! * _times;
    // No row is lower than a line, so these fill the height and the others need not be built.
    final built = math.min(_rows.length, (height / _lineHeight).ceil() + 1);
    Widget lines = SelectedLines(
      key: _text,
      child: _wide(
        _Bounded(
          height: height,
          onFit: _bound,
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              for (var row = 0; row < built; row++)
                // A button that is cut off is none to go to.
                ExcludeFocus(
                  excluding: _fit != null && row >= _fit!,
                  child: _row(row, words),
                ),
            ],
          ),
        ),
        bounded: false,
      ),
    );
    if (widget.onLine != null) {
      lines = Focus(
        focusNode: _node,
        onKeyEvent: _key,
        includeSemantics: false,
        child: _pointed(lines),
      );
    }
    return Semantics(
      container: true,
      label: widget.label ?? words.diffLabel,
      explicitChildNodes: true,
      child: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          lines,
          if (_cut || built < _rows.length)
            SelectionContainer.disabled(
              child: Align(
                alignment: AlignmentDirectional.centerStart,
                child: TextButton(
                  onPressed: () => setState(() {
                    _times *= 2;
                    _fit = null;
                  }),
                  child: Text(words.diffShowMore),
                ),
              ),
            ),
        ],
      ),
    );
  }

  /// What changed and how much, and in a page the way from change to change.
  Widget _bar(ShellWords words, bool page) {
    final colors = _colors!;
    final style = TextStyle(color: colors.muted(colors.look.surface));
    final (added, removed) = (widget.diff.added, widget.diff.removed);
    final at = _at;
    return SelectionContainer.disabled(
      child: Padding(
        padding: const EdgeInsetsDirectional.only(start: 8, end: 4),
        child: Row(
          children: [
            Expanded(
              child: Wrap(
                spacing: 16,
                children: [
                  Text(
                    '${words.diffAddedCount(added)}, '
                    '${words.diffRemovedCount(removed)}',
                    style: style,
                  ),
                  if (page && _changes.isNotEmpty)
                    Semantics(
                      liveRegion: at != null,
                      child: Text(
                        at == null
                            ? words.diffChanges(_changes.length)
                            : words.diffChange(at + 1, _changes.length),
                        style: style,
                      ),
                    ),
                ],
              ),
            ),
            if (page && _changes.isNotEmpty)
              // Scrolled away from the change gone to, there is a way on again from either end of them.
              ListenableBuilder(
                listenable: _vertical,
                builder: (context, _) {
                  final free = at == null || _moved;
                  return Row(
                    mainAxisSize: MainAxisSize.min,
                    children: [
                      ToolButton(
                        icon: Icons.keyboard_arrow_up,
                        tooltip: words.diffPrevious,
                        onPressed: free || at > 0 ? _previous : null,
                      ),
                      ToolButton(
                        icon: Icons.keyboard_arrow_down,
                        tooltip: words.diffNext,
                        onPressed: free || at < _changes.length - 1
                            ? _next
                            : null,
                      ),
                    ],
                  );
                },
              ),
          ],
        ),
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    _measure(context);
    final words = ShellWords.of(context);
    final colors = _colors!;
    final page = widget.maxHeight == null;
    final message = switch (widget.diff.limit) {
      DiffLimit.tooLarge => words.diffTooLarge,
      DiffLimit.rough => words.diffRough,
      DiffLimit.cut => words.diffCut,
      null => nothingChanged(widget.diff) ? words.diffNone : null,
    };
    return SelectableTextArea(
      child: Material(
        color: colors.look.surface,
        child: Column(
          mainAxisSize: page ? MainAxisSize.max : MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            if (_rows.isNotEmpty && widget.counts) _bar(words, page),
            if (message != null)
              Padding(
                padding: const EdgeInsets.all(8),
                child: Text(
                  message,
                  style: TextStyle(color: colors.muted(colors.look.surface)),
                ),
              ),
            if (_rows.isNotEmpty)
              page
                  ? Expanded(child: _page(context, words))
                  : _inline(context, words),
          ],
        ),
      ),
    );
  }
}

/// [child], a column of rows, no higher than [height], the rest cut off. [onFit] is told how many rows begin within
/// that, and whether any part is cut. Unlike a viewport it can be asked how large it would be, as a dialog asks.
class _Bounded extends SingleChildRenderObjectWidget {
  const _Bounded({
    required this.height,
    required this.onFit,
    required super.child,
  });

  final double height;
  final void Function(int rows, bool cut) onFit;

  @override
  _RenderBounded createRenderObject(BuildContext context) =>
      _RenderBounded(height, onFit);

  @override
  void updateRenderObject(BuildContext context, _RenderBounded renderObject) {
    renderObject
      ..height = height
      ..onFit = onFit;
  }
}

class _RenderBounded extends RenderProxyBox {
  _RenderBounded(this._height, this.onFit);

  double _height;
  void Function(int rows, bool cut) onFit;
  bool _cut = false;

  set height(double value) {
    if (value == _height) return;
    _height = value;
    markNeedsLayout();
  }

  Size _bounded(BoxConstraints constraints, Size child) =>
      constraints.constrain(Size(child.width, math.min(child.height, _height)));

  BoxConstraints _open(BoxConstraints constraints) =>
      constraints.copyWith(minHeight: 0, maxHeight: double.infinity);

  @override
  double computeMinIntrinsicHeight(double width) =>
      math.min(super.computeMinIntrinsicHeight(width), _height);

  @override
  double computeMaxIntrinsicHeight(double width) =>
      math.min(super.computeMaxIntrinsicHeight(width), _height);

  @override
  Size computeDryLayout(BoxConstraints constraints) =>
      _bounded(constraints, child!.getDryLayout(_open(constraints)));

  @override
  void performLayout() {
    final column = child! as RenderFlex;
    column.layout(_open(constraints), parentUsesSize: true);
    size = _bounded(constraints, column.size);
    _cut = column.size.height > size.height + .5;
    var rows = 0;
    for (
      var row = column.firstChild;
      row != null &&
          (row.parentData! as FlexParentData).offset.dy < size.height;
      row = column.childAfter(row)
    ) {
      rows++;
    }
    onFit(rows, _cut);
  }

  @override
  void paint(PaintingContext context, Offset offset) {
    if (!_cut) {
      layer = null;
      super.paint(context, offset);
      return;
    }
    layer = context.pushClipRect(
      needsCompositing,
      offset,
      Offset.zero & size,
      super.paint,
      oldLayer: layer as ClipRectLayer?,
    );
  }

  @override
  Rect? describeApproximatePaintClip(RenderObject child) =>
      _cut ? Offset.zero & size : null;
}
