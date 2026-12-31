// The text viewer. It builds the rows in view alone, and has a selection of its own, by the places in the text it
// holds: what has scrolled away stays selected, and what is copied is the text itself.
import 'dart:async';
import 'dart:math' as math;

import 'package:caney_core/text.dart';
import 'package:flutter/gestures.dart';
import 'package:flutter/rendering.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../code/colours.dart' show codeStyle;
import '../code/syntax.dart';
import '../font_changes.dart';
import '../look/look_tokens.dart';
import '../shell/copy.dart';
import '../shell/focus_ring.dart';
import '../shell/reach.dart';
import '../shell/shell_words.dart';
import '../shell/tool_button.dart';
import '../terminal/terminal_look.dart' show TerminalLook;
import '../text_marks.dart';
import '../web/browser_menu.dart';
import 'find.dart';
import 'find_marks.dart';
import 'rows.dart';

/// What the bar over a [TextView] asks of it.
class TextViewController extends ChangeNotifier {
  _TextViewState? _view;

  bool get wrap => _wrap;
  var _wrap = true;
  set wrap(bool value) {
    if (value == _wrap) return;
    _wrap = value;
    notifyListeners();
  }

  /// Whether it stays at the end of a text that grows.
  bool get following => _view?._following ?? false;

  bool get hasSelection => _view?._range != null;

  /// Copies what is selected, or all of the text.
  void copy() => _view?._copy(all: true);

  void toEnd() => _view?._toEnd();

  void _changed() => notifyListeners();
}

/// The look of the monospace text of a viewer.
TextStyle viewerCode(BuildContext context) {
  final body = Theme.of(context).textTheme.bodyMedium ?? const TextStyle();
  return body.copyWith(
    fontFamily: 'monospace',
    fontFamilyFallback: TerminalLook.systemFonts,
    fontSize: (body.fontSize ?? 14) * .92,
    height: 1.45,
    letterSpacing: 0,
    color: LookTokens.of(context).text,
  );
}

/// A text, plain or code, with line numbers. It scrolls itself and needs a bounded height.
class TextView extends StatefulWidget {
  const TextView({
    super.key,
    required this.text,
    this.language,
    this.controller,
    this.find,
    this.line,
    this.follow = false,
  });

  final String text;
  final CodeLanguage? language;
  final TextViewController? controller;
  final FindController? find;

  /// A line to open at, from 1: marked and brought to the middle, again when it changes.
  final int? line;

  /// Stays at the end as the text grows, until the person scrolls up.
  final bool follow;

  @override
  State<TextView> createState() => _TextViewState();
}

/// Told by a hit test which row is under a point.
class _RowAt {
  const _RowAt(this.row);

  final int row;
}

/// What a click selects by.
enum _By { character, word, line }

/// How a raw piece is drawn: the text, and where each of its code units is in it, null where the two are the same.
typedef _Shown = ({String text, List<int>? at});

_Shown _shownOf(String raw) {
  final shown = showHidden(raw);
  if (identical(shown, raw) || shown == raw) return (text: raw, at: null);
  final at = List<int>.filled(raw.length + 1, 0);
  var i = 0, j = 0;
  for (final rune in raw.runes) {
    final width = rune > 0xffff ? 2 : 1;
    final here = shown.startsWith(raw.substring(i, i + width), j)
        ? width
        : shown.indexOf('>', j) + 1 - j;
    for (var k = 0; k < width; k++) {
      at[i + k] = j;
    }
    i += width;
    j += here;
  }
  at[raw.length] = j;
  return (text: shown, at: at);
}

extension on _Shown {
  int drawn(int raw) => at == null ? raw : at![raw];

  /// The raw place of [offset] in what is drawn: the nearer end where that is inside a character written out.
  int rawOf(int offset, int length) {
    final map = at;
    if (map == null) return offset.clamp(0, length);
    var low = 0, high = map.length - 1;
    while (low < high) {
      final middle = (low + high + 1) >> 1;
      map[middle] <= offset ? low = middle : high = middle - 1;
    }
    if (low >= length) return length;
    return offset - map[low] > map[low + 1] - offset ? low + 1 : low;
  }
}

final _wordChar = RegExp(r'[\p{L}\p{N}\p{M}_]', unicode: true);
final _letter = RegExp(r'\p{L}', unicode: true);
final _rightToLeft = RegExp(
  r'[\p{Script=Arabic}\p{Script=Hebrew}\p{Script=Syriac}\p{Script=Thaana}\p{Script=Nko}\p{Script=Adlam}]',
  unicode: true,
);

class _TextViewState extends State<TextView> with FontChanges {
  final _node = FocusNode(debugLabel: 'text view');
  final _vertical = ScrollController();
  final _sideways = ScrollController();
  final _list = GlobalKey(debugLabel: 'text lines');
  final _foot = GlobalKey(debugLabel: 'last line of a text');
  final _center = GlobalKey(debugLabel: 'text anchor');

  TextViewController? _own;
  TextViewController get _controller =>
      widget.controller ?? (_own ??= TextViewController());

  late TextRows _rows = TextRows(widget.text);
  late final _search = ListFind(
    length: () => _rows.lines,
    text: (line) => _rows.line(line),
    reveal: _reveal,
  );

  /// The row the list is laid out from, and whether that place is the foot of the view.
  var _anchor = 0;
  var _bottom = false;
  var _following = false;

  /// A scroll that is this widget's own, not the person's.
  var _moving = false;

  /// The line opened at, and where the match gone to begins.
  int? _marked;
  int? _current;

  /// The selection, from where it began to where it is, in the text.
  int? _from, _to;

  /// What the click that began it took.
  var _by = _By.character;
  (int, int)? _origin;
  var _dragging = false;
  Offset _pointer = Offset.zero;
  Timer? _edge;
  Duration? _clicked;
  Offset _clickedAt = Offset.zero;
  var _clicks = 0;

  /// What the lexer carries into each row it was asked about.
  final _states = <int, LexState>{};

  late TextStyle _style;
  late TextScaler _scaler;
  var _charWidth = 8.0, _lineHeight = 20.0;
  ({String text, TextStyle style, TextScaler scaler, double width})? _widest;
  @override
  void forgetMeasures() => _widest = null;

  (int, int)? get _range {
    final from = _from, to = _to;
    if (from == null || to == null || from == to) return null;
    return (math.min(from, to), math.max(from, to));
  }

  @override
  void initState() {
    super.initState();
    _controller
      .._view = this
      ..addListener(_drawAgain);
    _search.addListener(_drawAgain);
    _vertical.addListener(_scrolled);
    widget.find?.attach(_search);
    _following = widget.follow && widget.line == null;
    if (widget.line != null) _open(widget.line);
  }

  @override
  void didUpdateWidget(TextView old) {
    super.didUpdateWidget(old);
    if (old.controller != widget.controller) {
      (old.controller ?? _own)?.removeListener(_drawAgain);
      _controller
        .._view = this
        ..addListener(_drawAgain);
    }
    if (old.find != widget.find) {
      old.find?.detach(_search);
      widget.find?.attach(_search);
    }
    if (old.text != widget.text) _take(widget.text);
    if (old.language != widget.language) _states.clear();
    if (old.follow != widget.follow) _following = widget.follow;
    if (old.line != widget.line) _open(widget.line);
  }

  void _take(String text) {
    int changed;
    if (_rows.text.isNotEmpty && text.startsWith(_rows.text)) {
      changed = _rows.append(text);
      final row = _rows.rowOf(changed);
      _states.removeWhere((at, _) => at > row);
    } else {
      changed = 0;
      _rows = TextRows(text);
      _states.clear();
      _from = _to = _current = _marked = null;
      _anchor = math.min(_anchor, _rows.length - 1);
    }
    // Who is told may not be told in the middle of a build.
    _after(() => _search.changed(changed), scrolls: false);
  }

  @override
  void dispose() {
    // Detaching empties the search, which tells its listeners: this one can no longer be told.
    _search.removeListener(_drawAgain);
    widget.find?.detach(_search);
    _edge?.cancel();
    (widget.controller ?? _own)?.removeListener(_drawAgain);
    if (_controller._view == this) _controller._view = null;
    _own?.dispose();
    _search.dispose();
    _node.dispose();
    _vertical.dispose();
    _sideways.dispose();
    super.dispose();
  }

  void _drawAgain() {
    if (mounted) setState(() {});
  }

  void _after(VoidCallback then, {bool scrolls = true}) {
    WidgetsBinding.instance
      ..addPostFrameCallback((_) {
        if (mounted && (!scrolls || _vertical.hasClients)) then();
      })
      ..ensureVisualUpdate();
  }

  // Getting about.

  double get _height => _vertical.position.viewportDimension;

  void _jumpTo(double pixels) {
    _moving = true;
    _vertical.jumpTo(pixels);
    _moving = false;
  }

  /// Lays the list out from [row], `lead` of the view's height below its top.
  void _jump(int row, double Function(double height) lead) {
    setState(() {
      _anchor = row;
      _bottom = false;
    });
    if (_vertical.hasClients) _vertical.position.correctPixels(0);
    _after(() {
      final position = _vertical.position;
      _jumpTo(math.max(position.minScrollExtent, -lead(_height)));
      _after(_atFoot);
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
    _jumpTo(math.max(position.minScrollExtent, position.pixels - gap));
  }

  void _open(int? line) {
    if (line == null) {
      _marked = null;
      return;
    }
    final at = _marked = (line - 1).clamp(0, _rows.lines - 1);
    _following = false;
    final row = _rows.rowOf(at);
    _anchor = row;
    _jump(row, (height) => math.max(0, (height - _lineHeight) / 2));
  }

  void _toEnd() {
    if (!_vertical.hasClients) return;
    if (widget.follow) {
      setState(() => _following = true);
      _controller._changed();
    } else {
      _jump(_rows.length - 1, (height) => height - _lineHeight);
    }
  }

  void _scrolled() {
    if (_moving || !widget.follow || !_vertical.hasClients) return;
    final position = _vertical.position;
    final atEnd = position.pixels >= position.maxScrollExtent - 2;
    if (atEnd == _following) return;
    setState(() => _following = atEnd);
    _controller._changed();
  }

  /// The first and the last row in view.
  (int, int)? _inView() {
    final list = _list.currentContext?.findRenderObject();
    if (list is! RenderBox) return null;
    final top = _rowAt(list, const Offset(1, 1));
    final bottom = _rowAt(list, Offset(1, list.size.height - 2));
    if (top == null) return null;
    return (top.$1, bottom?.$1 ?? _rows.length - 1);
  }

  void _reveal(int line, int nth) {
    final match = _search.query.matches(_rows.line(line)).elementAtOrNull(nth);
    if (match == null) return;
    final at = _current = _rows.lineStart(line) + match.$1;
    final row = _rows.rowAt(at);
    if (_following) _following = false;
    final seen = _inView();
    if (seen == null || row <= seen.$1 || row >= seen.$2) {
      _jump(row, (height) => height / 3);
    }
  }

  // The selection.

  (int, RenderBox)? _rowAt(RenderBox list, Offset local) {
    final result = BoxHitTestResult();
    list.hitTest(
      result,
      position: local + Offset(_sideways.hasClients ? _sideways.offset : 0, 0),
    );
    for (final entry in result.path) {
      if (entry.target case final RenderMetaData data
          when data.metaData is _RowAt) {
        return ((data.metaData as _RowAt).row, data);
      }
    }
    return null;
  }

  static RenderParagraph? _paragraphIn(RenderObject node) {
    if (node is RenderParagraph) return node;
    RenderParagraph? found;
    node.visitChildren((child) {
      // The number is no text of the file.
      if (child is RenderMetaData && child.metaData is! _RowAt) {
        final data = child.metaData;
        if (data != null && data is! TextMark) return;
      }
      found ??= _paragraphIn(child);
    });
    return found;
  }

  /// The place in the text under [global].
  int? _offsetAt(Offset global) {
    final list = _list.currentContext?.findRenderObject();
    if (list is! RenderBox || !list.attached) return null;
    var local = list.globalToLocal(global);
    final above = local.dy < 0, below = local.dy >= list.size.height;
    local = Offset(
      local.dx.clamp(1, math.max(1, list.size.width - 1)),
      local.dy.clamp(1, math.max(1, list.size.height - 2)),
    );
    final found = _rowAt(list, local);
    // Past the last line of a short text.
    if (found == null) {
      return local.dy > list.size.height / 3 ? _rows.text.length : 0;
    }
    final (row, box) = found;
    final paragraph = _paragraphIn(box);
    if (paragraph == null) return _rows.start(row);
    var point = paragraph.globalToLocal(global);
    if (above) point = Offset(point.dx, 0);
    if (below) point = Offset(point.dx, paragraph.size.height);
    final piece = _rows.piece(row);
    final offset = paragraph.getPositionForOffset(point).offset;
    return _rows.start(row) + _shownOf(piece).rawOf(offset, piece.length);
  }

  /// The word or the line that holds [at].
  (int, int) _unit(int at, _By by) {
    if (by == _By.character) return (at, at);
    final line = _rows.lineOf(_rows.rowAt(at));
    final start = _rows.lineStart(line), end = _rows.lineEnd(line);
    if (by == _By.line) {
      return (start, line + 1 < _rows.lines ? _rows.lineStart(line + 1) : end);
    }
    final text = _rows.text;
    bool word(int i) => _wordChar.hasMatch(text[i]);
    var from = math.min(at, end), to = from;
    if (from == end && from > start) from = to = from - 1;
    if (from >= end) return (at, at);
    if (!word(from)) return (from, from + 1);
    while (from > start && word(from - 1)) {
      from--;
    }
    while (to < end && word(to)) {
      to++;
    }
    return (from, to);
  }

  void _select(int? from, int? to) {
    if (from == _from && to == _to) return;
    final had = _range != null;
    setState(() {
      _from = from;
      _to = to;
    });
    if (had != (_range != null)) _controller._changed();
  }

  void _extend(int at) {
    final origin = _origin;
    if (origin == null) return _select(_from ?? at, at);
    final unit = _unit(at, _by);
    unit.$1 < origin.$1
        ? _select(origin.$2, unit.$1)
        : _select(origin.$1, unit.$2);
  }

  void _down(PointerDownEvent event) {
    if (event.kind != PointerDeviceKind.mouse ||
        event.buttons != kPrimaryMouseButton) {
      return;
    }
    _node.requestFocus();
    final at = _offsetAt(event.position);
    if (at == null) return;
    final again =
        _clicked != null &&
        event.timeStamp - _clicked! < kDoubleTapTimeout &&
        (event.position - _clickedAt).distance < kDoubleTapSlop;
    _clicks = again ? _clicks % 3 + 1 : 1;
    _clicked = event.timeStamp;
    _clickedAt = event.position;
    _dragging = true;
    _pointer = event.position;
    _by = _By.values[_clicks - 1];
    if (HardwareKeyboard.instance.isShiftPressed && _from != null) {
      _origin = null;
      return _select(_from, at);
    }
    final unit = _unit(at, _by);
    _origin = unit;
    _select(unit.$1, unit.$2);
  }

  void _move(PointerMoveEvent event) {
    if (!_dragging) return;
    _pointer = event.position;
    final at = _offsetAt(_pointer);
    if (at != null) _extend(at);
    final list = _list.currentContext?.findRenderObject();
    if (list is! RenderBox) return;
    final y = list.globalToLocal(_pointer).dy;
    if (y >= 0 && y <= list.size.height) {
      _edge?.cancel();
      _edge = null;
      return;
    }
    _edge ??= Timer.periodic(const Duration(milliseconds: 40), (_) {
      if (!mounted || !_vertical.hasClients) return;
      final y = list.globalToLocal(_pointer).dy;
      final over = y < 0 ? y : y - list.size.height;
      _scroll(_vertical, over.clamp(-4 * _lineHeight, 4 * _lineHeight));
      _after(() {
        final at = _offsetAt(_pointer);
        if (at != null && _dragging) _extend(at);
      });
    });
  }

  void _up(PointerEvent _) {
    _dragging = false;
    _edge?.cancel();
    _edge = null;
  }

  void _held(Offset global) {
    _node.requestFocus();
    final at = _offsetAt(global);
    if (at == null) return;
    _by = _By.word;
    final unit = _unit(at, _by);
    _origin = unit;
    _select(unit.$1, unit.$2);
    Feedback.forLongPress(context);
  }

  void _selectAll() {
    _origin = null;
    _select(0, _rows.text.length);
  }

  bool _copy({bool all = false}) {
    final range = _range;
    if (range == null && !all) return false;
    final text = range == null
        ? _rows.text
        : _rows.text.substring(range.$1, range.$2);
    unawaited(copyAndSay(context, text));
    return true;
  }

  // Keys.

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

  KeyEventResult _key(FocusNode node, KeyEvent event, MenuAtState menu) {
    if (event is KeyUpEvent) return KeyEventResult.ignored;
    final keys = HardwareKeyboard.instance;
    final key = event.logicalKey;
    KeyEventResult did(bool done) =>
        done ? KeyEventResult.handled : KeyEventResult.ignored;
    if (asksForMenu(event)) {
      menu.openUnder(_menu);
      return KeyEventResult.handled;
    }
    if (keys.isAltPressed) return KeyEventResult.ignored;
    final command = keys.isControlPressed || keys.isMetaPressed;
    if (command) {
      if (key == LogicalKeyboardKey.keyC || key == LogicalKeyboardKey.insert) {
        return did(_copy());
      }
      if (key == LogicalKeyboardKey.keyA) {
        _selectAll();
        return KeyEventResult.handled;
      }
    }
    if (key == LogicalKeyboardKey.escape && _range != null) {
      _select(null, null);
      return KeyEventResult.handled;
    }
    if (!node.hasPrimaryFocus || !_vertical.hasClients) {
      return KeyEventResult.ignored;
    }
    final page = _height * .9;
    switch (key) {
      case LogicalKeyboardKey.arrowUp:
        return did(_scroll(_vertical, -_lineHeight * 3));
      case LogicalKeyboardKey.arrowDown:
        return did(_scroll(_vertical, _lineHeight * 3));
      case LogicalKeyboardKey.pageUp:
        return did(_scroll(_vertical, -page));
      case LogicalKeyboardKey.pageDown:
        return did(_scroll(_vertical, page));
      case LogicalKeyboardKey.home:
        _following = false;
        _jump(0, (_) => 0);
      case LogicalKeyboardKey.end:
        if (widget.follow) {
          _toEnd();
        } else {
          _jump(_rows.length - 1, (height) => height - _lineHeight);
        }
      case LogicalKeyboardKey.arrowLeft when !_controller.wrap:
        return did(_scroll(_sideways, -_charWidth * 8));
      case LogicalKeyboardKey.arrowRight when !_controller.wrap:
        return did(_scroll(_sideways, _charWidth * 8));
      default:
        return KeyEventResult.ignored;
    }
    return KeyEventResult.handled;
  }

  List<ShellMenuItem> _menu() {
    final words = ShellWords.of(context);
    return [
      ShellMenuItem(
        label: words.copy,
        icon: Icons.copy,
        onPressed: _range == null ? null : () => _copy(),
      ),
      ShellMenuItem(label: words.viewSelectAll, onPressed: _selectAll),
    ];
  }

  // Drawing.

  void _measure(BuildContext context) {
    _style = viewerCode(context);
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

  double get _gutter => '${_rows.lines}'.length * _charWidth + 20;

  /// The width of the longest rows, for lines that do not wrap.
  double _codeWidth() {
    if (_widest case final held?
        when identical(held.text, _rows.text) &&
            held.style == _style &&
            held.scaler == _scaler) {
      return held.width;
    }
    // A character past ASCII may be twice as wide.
    int weight(int row) {
      var found = 0;
      for (var i = _rows.start(row); i < _rows.end(row); i++) {
        final unit = _rows.text.codeUnitAt(i);
        found += unit == 9
            ? 4
            : unit < 128
            ? 1
            : 2;
      }
      return found;
    }

    final longest = <(int, int)>[];
    for (var row = 0; row < _rows.length; row++) {
      final found = weight(row);
      if (longest.length < 10) {
        longest
          ..add((found, row))
          ..sort((a, b) => a.$1.compareTo(b.$1));
      } else if (found > longest.first.$1) {
        longest[0] = (found, row);
        longest.sort((a, b) => a.$1.compareTo(b.$1));
      }
    }
    var width = 0.0;
    for (final (_, row) in longest) {
      final shown = _shownOf(_rows.piece(row)).text;
      final painter = TextPainter(
        text: TextSpan(
          children: _spans('$shown ', const [], LookTokens.of(context)),
          style: _style,
        ),
        textDirection: TextDirection.ltr,
        textScaler: _scaler,
      )..layout();
      width = math.max(width, painter.width);
      painter.dispose();
    }
    width += 16;
    _widest = (text: _rows.text, style: _style, scaler: _scaler, width: width);
    return width;
  }

  LexState _stateAt(int row) {
    final language = widget.language!;
    final known = _states[row];
    if (known != null) return known;
    // Far from what is known, the lexer begins a little above what is asked, and not at the top.
    var from = row;
    while (from > 0 && row - from < 300 && !_states.containsKey(from)) {
      from--;
    }
    var state = _states[from] ?? 0;
    for (var at = from; at < row; at++) {
      _states[at] = state;
      state = lexLine(language, _rows.piece(at), state).$2;
    }
    return _states[row] = state;
  }

  /// [shown] in the colours of [code], each tab four wide while it stays a tab.
  List<TextSpan> _spans(String shown, List<CodeSpan> code, LookTokens look) {
    final cuts = <int>{0, shown.length};
    for (final span in code) {
      cuts
        ..add(span.start)
        ..add(span.end);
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
    var c = 0;
    for (var i = 0; i + 1 < ends.length; i++) {
      final from = ends[i], to = ends[i + 1];
      while (c < code.length && code[c].end <= from) {
        c++;
      }
      var style = c < code.length && code[c].start <= from
          ? codeStyle(code[c].kind, look)
          : null;
      final text = shown.substring(from, to);
      if (text == '\t') {
        style = (style ?? const TextStyle()).copyWith(
          letterSpacing: _charWidth * 3,
        );
      }
      spans.add(TextSpan(text: text, style: style));
    }
    return spans;
  }

  Widget _row(BuildContext context, int row) {
    final look = LookTokens.of(context);
    final words = ShellWords.of(context);
    final line = _rows.lineOf(row);
    final first = _rows.first(row), last = _rows.last(row);
    final start = _rows.start(row), end = _rows.end(row);
    final raw = _rows.piece(row);
    final shown = _shownOf(raw);
    var code = const <CodeSpan>[];
    if (widget.language case final language?) {
      code = [
        for (final span in lexLine(language, raw, _stateAt(row)).$1)
          CodeSpan(shown.drawn(span.start), shown.drawn(span.end), span.kind),
      ];
    }
    // A space after a line's last piece is what a selection has of its line ending.
    final text = last ? '${shown.text} ' : shown.text;

    final query = _search.query;
    Marking? marking;
    if (!query.isEmpty) {
      // A match may begin in the piece before or end in the next.
      final reach = query.text.length * 2;
      final low = math.max(_rows.lineStart(line), start - reach);
      final high = math.min(_rows.lineEnd(line), end + reach);
      final around = _rows.text.substring(low, high);
      final found = <TextMarkRange>[
        for (final (a, b) in query.matches(around))
          if (low + b > start && low + a < end)
            (
              from: shown.drawn(math.max(low + a, start) - start),
              to: shown.drawn(math.min(low + b, end) - start),
              current: low + a == _current && _search.current != null,
            ),
      ];
      if (found.isNotEmpty) marking = (_) => found;
    }
    Marking? selected;
    if (_range case (final from, final to)
        when to > start && from <= end && (from < end || last)) {
      final a = shown.drawn(math.max(from, start) - start);
      var b = shown.drawn(math.min(to, end) - start);
      if (last && to > end) b += 1;
      if (b > a) selected = (_) => [(from: a, to: b, current: false)];
    }

    var direction = TextDirection.ltr;
    if (widget.language == null) {
      final letter = _letter.firstMatch(raw)?[0];
      if (letter != null && _rightToLeft.hasMatch(letter)) {
        direction = TextDirection.rtl;
      }
    }
    final wrap = _controller.wrap;
    final holds =
        _current != null &&
        _search.current != null &&
        _current! >= start &&
        (_current! < end || last && _current == end);
    final content = MarkedText(
      marking: marking,
      selected: selected,
      reveal: holds ? _search.shows : null,
      child: Padding(
        padding: const EdgeInsets.only(right: 8),
        child: Text.rich(
          TextSpan(style: _style, children: _spans(text, code, look)),
          textDirection: direction,
          textAlign: TextAlign.start,
          softWrap: wrap,
        ),
      ),
    );
    final number = NotFound(
      child: SizedBox(
        width: _gutter,
        child: Padding(
          padding: const EdgeInsets.only(left: 4, right: 8),
          child: Text(
            first ? '${line + 1}' : '',
            textAlign: TextAlign.right,
            softWrap: false,
            style: _style.copyWith(color: look.muted),
          ),
        ),
      ),
    );
    final ground = _marked == line
        ? Color.alphaBlend(look.accent.withValues(alpha: .16), look.surface)
        : look.surface;
    Widget result = wrap
        ? Row(
            textDirection: TextDirection.ltr,
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              number,
              Expanded(child: content),
            ],
          )
        // The number stays where it is while the line goes by under it.
        : Stack(
            textDirection: TextDirection.ltr,
            children: [
              Padding(
                padding: EdgeInsets.only(left: _gutter),
                child: Align(alignment: Alignment.topLeft, child: content),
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
                  child: ColoredBox(color: ground, child: number),
                ),
              ),
            ],
          );
    result = Semantics(
      container: true,
      selected: _marked == line ? true : null,
      label: words.viewLine(line + 1, shown.text),
      excludeSemantics: true,
      child: ColoredBox(color: ground, child: result),
    );
    result = MetaData(
      metaData: _RowAt(row),
      behavior: HitTestBehavior.translucent,
      child: result,
    );
    return row == _rows.length - 1
        ? KeyedSubtree(key: _foot, child: result)
        : result;
  }

  Widget _lines(BuildContext context, double height) {
    // While it follows, the list is laid out up from its foot, so that what is added needs no scroll.
    if (_following && _rows.length * _lineHeight > height) {
      if (!_bottom || _anchor != _rows.length) {
        _bottom = true;
        _anchor = _rows.length;
        if (_vertical.hasClients) _vertical.position.correctPixels(0);
      }
    } else if (_following) {
      // A short text whose lines wrap may still be higher than the view.
      _after(() {
        final position = _vertical.position;
        if (_following && position.maxScrollExtent > position.pixels) {
          _jumpTo(position.maxScrollExtent);
        }
      });
    }
    _anchor = _anchor.clamp(0, _rows.length);
    return CustomScrollView(
      key: _list,
      controller: _vertical,
      center: _center,
      anchor: _bottom ? 1 : 0,
      slivers: [
        SliverList.builder(
          itemCount: _anchor,
          itemBuilder: (context, i) => _row(context, _anchor - 1 - i),
        ),
        SliverList.builder(
          key: _center,
          itemCount: _rows.length - _anchor,
          itemBuilder: (context, i) => _row(context, _anchor + i),
        ),
      ],
    );
  }

  /// [child] as wide as the longest line, scrolling sideways, where lines do not wrap.
  Widget _wide(Widget child) {
    if (_controller.wrap) return child;
    return LayoutBuilder(
      builder: (context, room) => Scrollbar(
        controller: _sideways,
        notificationPredicate: (note) =>
            note.depth == 0 && note.metrics.axis == Axis.horizontal,
        child: SingleChildScrollView(
          controller: _sideways,
          scrollDirection: Axis.horizontal,
          child: SizedBox(
            width: math.max(room.maxWidth, _gutter + _codeWidth()),
            height: room.maxHeight,
            child: child,
          ),
        ),
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    _measure(context);
    final words = ShellWords.of(context);
    final look = LookTokens.of(context);
    if (widget.text.isEmpty) {
      return Center(
        child: Text(words.viewEmpty, style: TextStyle(color: look.muted)),
      );
    }
    final quiet = ScrollConfiguration.of(context).copyWith(scrollbars: false);
    return NoBrowserMenu(
      child: MenuAt(
        builder: (context, menu, _) => Semantics(
          container: true,
          label: words.viewText,
          explicitChildNodes: true,
          child: ListenableBuilder(
            listenable: _node,
            builder: (context, child) => FocusRing(
              radius: BorderRadius.zero,
              shown: _node.hasPrimaryFocus && byArrows(context),
              child: child!,
            ),
            child: Focus(
              focusNode: _node,
              autofocus: byArrows(context),
              onKeyEvent: (node, event) => _key(node, event, menu),
              child: GestureDetector(
                behavior: HitTestBehavior.translucent,
                excludeFromSemantics: true,
                onSecondaryTapUp: (at) => menu.openAt(_menu, at.globalPosition),
                child: GestureDetector(
                  behavior: HitTestBehavior.translucent,
                  excludeFromSemantics: true,
                  supportedDevices: const {
                    PointerDeviceKind.touch,
                    PointerDeviceKind.stylus,
                  },
                  onTap: () {
                    _node.requestFocus();
                    _select(null, null);
                  },
                  onLongPressStart: (at) => _held(at.globalPosition),
                  onLongPressMoveUpdate: (at) {
                    final place = _offsetAt(at.globalPosition);
                    if (place != null) _extend(place);
                  },
                  child: NotSelectable(
                    child: Scrollbar(
                      controller: _vertical,
                      notificationPredicate: (note) =>
                          note.metrics.axis == Axis.vertical,
                      child: Listener(
                        onPointerDown: _down,
                        onPointerMove: _move,
                        onPointerUp: _up,
                        onPointerCancel: _up,
                        child: MouseRegion(
                          cursor: SystemMouseCursors.text,
                          child: ScrollConfiguration(
                            behavior: quiet,
                            child: LayoutBuilder(
                              builder: (context, room) =>
                                  _wide(_lines(context, room.maxHeight)),
                            ),
                          ),
                        ),
                      ),
                    ),
                  ),
                ),
              ),
            ),
          ),
        ),
      ),
    );
  }
}
