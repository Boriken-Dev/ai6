// A CSV or TSV file as a FileView shows it: its first row held above the others, one cell at a time current, whose
// whole value stands below.
import 'dart:async';
import 'dart:math' as math;

import 'package:caney_core/text.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../font_changes.dart';
import '../look/look_tokens.dart';
import '../shell/copy.dart';
import '../shell/focus_ring.dart';
import '../shell/reach.dart';
import '../shell/shell_words.dart';
import '../shell/tool_button.dart';
import '../text_marks.dart';
import '../web/browser_menu.dart';
import 'file.dart';
import 'find.dart';
import 'find_marks.dart';
import 'parts.dart';
import 'table_text.dart';
import 'text_view.dart' show viewerCode;

bool isTable(ViewedFile file) =>
    (file.type == 'text/csv' || file.type == 'text/tab-separated-values') &&
    (file.text?.trim().isNotEmpty ?? false);

/// The most code units of a value drawn in its cell, and below the table.
const _inCell = 200, _below = 20000;

/// A value as one line, with what hides in it shown.
String _shown(String value) => showHidden(
  value
      .replaceAll('\r\n', '\n')
      .replaceAll('\n', ' ⏎ ')
      .replaceAll('\t', ' ⇥ '),
);

String _cut(String text, int most) {
  if (text.length <= most) return text;
  final end = text.codeUnitAt(most - 1) & 0xfc00 == 0xd800 ? most - 1 : most;
  return '${text.substring(0, end)}…';
}

/// The table of [file], in the room it is given; [onSource] shows the text instead.
class TableKindView extends StatefulWidget {
  const TableKindView({
    super.key,
    required this.file,
    required this.find,
    required this.tools,
    required this.onSource,
  });

  final ViewedFile file;
  final FindController find;
  final ValueNotifier<List<Widget>> tools;
  final VoidCallback onSource;

  @override
  State<TableKindView> createState() => _TableKindViewState();
}

class _TableKindViewState extends State<TableKindView> with FontChanges {
  final _node = FocusNode(debugLabel: 'table');
  final _vertical = ScrollController();
  final _sideways = ScrollController();
  late ReadTable _table = _read();
  late final _search = ListFind(
    length: () => _table.rows.length,
    text: (row) => _table.rows[row].map(_shown).join('\n'),
    reveal: _reveal,
  );

  /// The current cell, the first row being 0, and which match of it was gone to.
  int? _row, _column;
  var _nth = 0;

  /// The widths of the columns, the numbers' first, and what they were measured with.
  List<double>? _widths;
  TextStyle? _measured;
  @override
  void forgetMeasures() => _widths = null;
  var _charWidth = 8.0, _rowHeight = 24.0;
  late TextStyle _style;

  ReadTable _read() {
    final text = widget.file.text!;
    return readTable(
      text,
      widget.file.type == 'text/tab-separated-values'
          ? '\t'
          : csvSeparator(text),
    );
  }

  int get _columns =>
      _table.rows.fold(0, (most, row) => math.max(most, row.length));

  @override
  void initState() {
    super.initState();
    widget.find.attach(_search);
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted) _offer();
    });
  }

  @override
  void didUpdateWidget(TableKindView old) {
    super.didUpdateWidget(old);
    if (old.file.text != widget.file.text) {
      _table = _read();
      _widths = null;
      if ((_row ?? 0) >= _table.rows.length) _row = _column = null;
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (mounted) _search.changed();
      });
    }
  }

  @override
  void dispose() {
    widget.find.detach(_search);
    _search.dispose();
    _node.dispose();
    _vertical.dispose();
    _sideways.dispose();
    super.dispose();
  }

  void _offer() {
    widget.tools.value = [
      Builder(
        builder: (context) => ToolButton(
          icon: Icons.copy,
          tooltip: ShellWords.of(context).viewCopyAll,
          onPressed: () => unawaited(copyAndSay(context, widget.file.text!)),
        ),
      ),
    ];
  }

  void _measure(BuildContext context) {
    final style = viewerCode(context);
    final scaler = MediaQuery.textScalerOf(context);
    final one = TextPainter(
      text: TextSpan(text: '0', style: style),
      textDirection: TextDirection.ltr,
      textScaler: scaler,
    )..layout();
    if (style != _measured || one.width != _charWidth) _widths = null;
    _style = _measured = style;
    _charWidth = one.width;
    _rowHeight = one.height + 10;
    one.dispose();
  }

  List<double> _measureColumns() {
    final columns = _columns;
    final longest = List.filled(columns, 3);
    for (final row in _table.rows.take(500)) {
      for (var c = 0; c < row.length; c++) {
        var width = 0;
        for (final rune in _cut(_shown(row[c]), 40).runes) {
          // A character past ASCII may be twice as wide.
          width += rune < 128 ? 1 : 2;
        }
        longest[c] = math.max(longest[c], math.min(width, 40));
      }
    }
    return [
      '${_table.rows.length}'.length * _charWidth + 17,
      for (final length in longest) length * _charWidth + 17,
    ];
  }

  double _left(int column) {
    var left = 0.0;
    for (var i = 0; i <= column; i++) {
      left += _widths![i];
    }
    return left;
  }

  /// Scrolls the least that brings the cell at [row] and [column] wholly into view.
  void _see(int row, int column) {
    void along(ScrollController controller, double from, double size) {
      if (!controller.hasClients) return;
      final position = controller.position;
      var to = position.pixels;
      if (from + size > to + position.viewportDimension) {
        to = from + size - position.viewportDimension;
      }
      if (from < to) to = from;
      controller.jumpTo(to.clamp(0, position.maxScrollExtent).toDouble());
    }

    if (row > 0) along(_vertical, (row - 1) * _rowHeight, _rowHeight);
    if (_widths != null) {
      along(_sideways, _left(column), _widths![column + 1]);
    }
  }

  void _select(int row, int column) {
    setState(() {
      _row = row;
      _column = column;
      _nth = -1;
    });
    _see(row, column);
  }

  void _reveal(int row, int nth) {
    var left = nth;
    final cells = _table.rows[row];
    for (var column = 0; column < cells.length; column++) {
      final found = _search.query.matches(_shown(cells[column])).length;
      if (left < found) {
        setState(() {
          _row = row;
          _column = column;
          _nth = left;
        });
        _see(row, column);
        return;
      }
      left -= found;
    }
  }

  String? get _value {
    final row = _row, column = _column;
    if (row == null || column == null) return null;
    final cells = _table.rows[row];
    return column < cells.length ? cells[column] : '';
  }

  bool _copy() {
    final value = _value;
    if (value == null) return false;
    unawaited(copyAndSay(context, value));
    return true;
  }

  List<ShellMenuItem> _menu() => [
    ShellMenuItem(
      label: ShellWords.of(context).viewCopyValue,
      icon: Icons.copy,
      onPressed: _value == null ? null : _copy,
    ),
  ];

  KeyEventResult _key(FocusNode node, KeyEvent event, MenuAtState menu) {
    if (event is KeyUpEvent || _table.rows.isEmpty) {
      return KeyEventResult.ignored;
    }
    final keys = HardwareKeyboard.instance;
    final key = event.logicalKey;
    final command = keys.isControlPressed || keys.isMetaPressed;
    if (command &&
        (key == LogicalKeyboardKey.keyC || key == LogicalKeyboardKey.insert)) {
      return _copy() ? KeyEventResult.handled : KeyEventResult.ignored;
    }
    if (asksForMenu(event)) {
      menu.openUnder(_menu);
      return KeyEventResult.handled;
    }
    if (keys.isAltPressed || !node.hasPrimaryFocus) {
      return KeyEventResult.ignored;
    }
    final last = _table.rows.length - 1;
    final row = _row, column = _column;
    final page = _vertical.hasClients
        ? math.max(
            1,
            (_vertical.position.viewportDimension / _rowHeight).floor() - 1,
          )
        : 10;
    final rtl = Directionality.of(context) == TextDirection.rtl;
    final wanted = switch (key) {
      LogicalKeyboardKey.arrowUp => (-1, 0),
      LogicalKeyboardKey.arrowDown => (1, 0),
      LogicalKeyboardKey.arrowLeft => (0, rtl ? 1 : -1),
      LogicalKeyboardKey.arrowRight => (0, rtl ? -1 : 1),
      LogicalKeyboardKey.pageUp => (-page, 0),
      LogicalKeyboardKey.pageDown => (page, 0),
      LogicalKeyboardKey.home => command ? (-last, 0) : (0, -_columns),
      LogicalKeyboardKey.end => command ? (last, 0) : (0, _columns),
      _ => null,
    };
    if (wanted == null) return KeyEventResult.ignored;
    if (row == null || column == null) {
      _select(math.min(1, last), 0);
      return KeyEventResult.handled;
    }
    final to = (
      (row + wanted.$1).clamp(0, last),
      (column + wanted.$2).clamp(0, _columns - 1),
    );
    // At an edge the arrow goes on to what is beside the table.
    if (to == (row, column)) return KeyEventResult.ignored;
    _select(to.$1, to.$2);
    return KeyEventResult.handled;
  }

  Widget _cell(BuildContext context, MenuAtState menu, int row, int column) {
    final look = LookTokens.of(context);
    final cells = _table.rows[row];
    final value = column < cells.length ? cells[column] : '';
    final shown = _cut(_shown(value), _inCell);
    final head = column < _table.rows.first.length
        ? _cut(_shown(_table.rows.first[column]), 80)
        : '';
    final current = row == _row && column == _column;
    Widget text = Text(
      shown,
      maxLines: 1,
      softWrap: false,
      overflow: TextOverflow.ellipsis,
      style: row == 0 ? _style.copyWith(fontWeight: FontWeight.w700) : _style,
    );
    if (!_search.query.isEmpty) {
      text = FindMarked(
        query: _search.query,
        current: current && _search.current != null && _nth >= 0 ? _nth : null,
        reveal: _search.shows,
        child: text,
      );
    }
    void select() {
      _node.requestFocus();
      _select(row, column);
    }

    return SizedBox(
      width: _widths![column + 1],
      child: Semantics(
        container: true,
        header: row == 0,
        selected: current,
        label: row == 0 || head.isEmpty ? shown : '$head: $shown',
        excludeSemantics: true,
        onTap: select,
        child: GestureDetector(
          behavior: HitTestBehavior.opaque,
          onTap: select,
          onSecondaryTapUp: (at) {
            select();
            menu.openAt(_menu, at.globalPosition);
          },
          onLongPressStart: (at) {
            select();
            menu.openAt(_menu, at.globalPosition);
          },
          child: DecoratedBox(
            decoration: BoxDecoration(
              color: current ? look.accent.withValues(alpha: .16) : null,
              border: BorderDirectional(
                end: BorderSide(color: look.border),
                bottom: BorderSide(color: look.border),
              ),
            ),
            child: Padding(
              padding: const EdgeInsets.symmetric(horizontal: 8),
              child: Align(
                alignment: AlignmentDirectional.centerStart,
                child: text,
              ),
            ),
          ),
        ),
      ),
    );
  }

  Widget _line(BuildContext context, MenuAtState menu, int row) {
    final look = LookTokens.of(context);
    return SizedBox(
      height: _rowHeight,
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          SizedBox(
            width: _widths![0],
            child: DecoratedBox(
              decoration: BoxDecoration(
                border: BorderDirectional(
                  end: BorderSide(color: look.border),
                  bottom: BorderSide(color: look.border),
                ),
              ),
              child: ExcludeSemantics(
                child: Padding(
                  padding: const EdgeInsets.symmetric(horizontal: 8),
                  child: Align(
                    alignment: AlignmentDirectional.centerEnd,
                    child: Text(
                      row == 0 ? '' : '$row',
                      softWrap: false,
                      style: _style.copyWith(color: look.muted),
                    ),
                  ),
                ),
              ),
            ),
          ),
          for (var column = 0; column < _widths!.length - 1; column++)
            _cell(context, menu, row, column),
        ],
      ),
    );
  }

  /// The current cell's value, whole.
  Widget _whole(BuildContext context) {
    final look = LookTokens.of(context);
    final words = ShellWords.of(context);
    final column = _column!;
    final head = column < _table.rows.first.length
        ? _cut(_shown(_table.rows.first[column]), 80)
        : '';
    final value = _cut(showHidden(_value!), _below);
    return ColoredBox(
      color: look.raised,
      child: ConstrainedBox(
        constraints: const BoxConstraints(maxHeight: 96),
        child: Row(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Expanded(
              child: SingleChildScrollView(
                padding: const EdgeInsets.symmetric(
                  horizontal: 12,
                  vertical: 6,
                ),
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    if (head.isNotEmpty && _row! > 0)
                      Text(
                        head,
                        style: TextStyle(color: look.muted, fontSize: 12),
                      ),
                    FindMarked(
                      query: _search.query,
                      current: _nth >= 0 ? _nth : null,
                      reveal: _search.shows,
                      child: Text(value, style: _style),
                    ),
                  ],
                ),
              ),
            ),
            ToolButton(
              icon: Icons.copy,
              tooltip: words.viewCopyValue,
              onPressed: _copy,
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
    final widths = _widths ??= _measureColumns();
    final total = widths.fold(0.0, (sum, width) => sum + width);
    final quiet = ScrollConfiguration.of(context).copyWith(scrollbars: false);
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        if (_table.cutRows)
          CutNote(
            what: words.viewRowsCut(_table.rows.length - 1),
            onSource: widget.onSource,
          ),
        if (_table.cutColumns)
          CutNote(
            what: words.viewColumnsCut(mostTableColumns),
            onSource: widget.onSource,
          ),
        Expanded(
          child: NoBrowserMenu(
            child: NotSelectable(
              child: MenuAt(
                builder: (context, menu, _) => ListenableBuilder(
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
                    child: ListenableBuilder(
                      listenable: _search,
                      builder: (context, _) => Scrollbar(
                        controller: _vertical,
                        notificationPredicate: (note) =>
                            note.metrics.axis == Axis.vertical,
                        child: ScrollConfiguration(
                          behavior: quiet,
                          child: LayoutBuilder(
                            builder: (context, room) => Scrollbar(
                              controller: _sideways,
                              notificationPredicate: (note) =>
                                  note.depth == 0 &&
                                  note.metrics.axis == Axis.horizontal,
                              child: SingleChildScrollView(
                                controller: _sideways,
                                scrollDirection: Axis.horizontal,
                                child: SizedBox(
                                  width: math.max(total, room.maxWidth),
                                  height: room.maxHeight,
                                  child: Column(
                                    crossAxisAlignment:
                                        CrossAxisAlignment.start,
                                    children: [
                                      _line(context, menu, 0),
                                      Expanded(
                                        child: ListView.builder(
                                          controller: _vertical,
                                          itemExtent: _rowHeight,
                                          itemCount: _table.rows.length - 1,
                                          itemBuilder: (context, i) =>
                                              _line(context, menu, i + 1),
                                        ),
                                      ),
                                    ],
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
          ),
        ),
        if (_value != null) _whole(context),
      ],
    );
  }
}
