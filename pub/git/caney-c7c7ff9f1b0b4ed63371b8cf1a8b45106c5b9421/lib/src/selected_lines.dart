// What a selection copies: a line for each row and a tab between what stands apart in one. Flutter joins the texts it
// selected with nothing between. caney's own areas copy by this, and the Markdown reader inside an app's selection too.
// Parts of a text are set apart here, and a long list is copied whole, the rows that are not built too.
import 'dart:math' as math;

import 'package:flutter/foundation.dart';
import 'package:flutter/rendering.dart';
import 'package:flutter/scheduler.dart';
import 'package:flutter/widgets.dart';

/// The text in [child] is copied in lines, whatever selection is around it, and on lines apart from what is selected
/// before and after it in the same container.
class SelectedLines extends StatefulWidget {
  const SelectedLines({super.key, required this.child});

  final Widget child;

  @override
  State<SelectedLines> createState() => SelectedLinesState();
}

class SelectedLinesState extends State<SelectedLines> {
  late final _delegate = _LinesDelegate(context);

  /// Whether some of the text in the child is selected.
  bool get selected => _delegate.value.status == SelectionStatus.uncollapsed;

  // Keeps the child's state where a selection comes around it.
  final _child = GlobalKey(debugLabel: 'selected lines');

  @override
  void dispose() {
    _delegate.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final child = KeyedSubtree(key: _child, child: widget.child);
    return SelectionContainer.maybeOf(context) == null
        ? child
        : SelectionContainer(delegate: _delegate, child: child);
  }
}

/// A part of a text that is copied apart, with a blank line between it and what is copied before and after it, and
/// its [head] on a line before it where the copy goes beyond the part. It may be in another part.
///
/// For a [SelectableTextArea] and for an app's own selection; with neither around it, it is its [child] alone.
class CopiedBlock extends StatefulWidget {
  const CopiedBlock({super.key, this.head, required this.child}) : at = null;

  /// Message [at] of the [CopiedList] around it, counted from 0 in reading order, whichever way the list is built.
  /// Its head is the list's. Several parts with one [at] are one message.
  const CopiedBlock.at(int this.at, {super.key, required this.child})
    : head = null;

  /// Said before the part's text, as who wrote a message.
  final String? head;

  final int? at;
  final Widget child;

  @override
  State<CopiedBlock> createState() => _CopiedBlockState();
}

class _CopiedBlockState extends State<CopiedBlock> {
  late final _delegate = _BlockDelegate(context, this);
  final _child = GlobalKey(debugLabel: 'copied block');
  _CopiedListState? _list;

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    _list = context.dependOnInheritedWidgetOfExactType<_ListScope>()?.list;
    assert(
      widget.at == null || _list != null,
      'CopiedBlock.at needs a CopiedList around it.',
    );
  }

  _Mark get mark => switch ((_list, widget.at)) {
    (final list?, final at?) => list.mark(at),
    _ => _Mark(this, widget.head),
  };

  @override
  void dispose() {
    _delegate.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final child = KeyedSubtree(key: _child, child: widget.child);
    return SelectionContainer.maybeOf(context) == null
        ? child
        : SelectionContainer(delegate: _delegate, child: child);
  }
}

/// A long list of messages, each a [CopiedBlock.at], that is copied whole though only some of it is built.
///
/// A selection over several messages copies what is chosen of the first and of the last, and [textOf] each one between
/// them; after Select all, [textOf] every message. It goes around the scroll view and below the selection's area.
class CopiedList extends StatefulWidget {
  const CopiedList({
    super.key,
    required this.count,
    required this.textOf,
    this.headOf,
    required this.child,
  });

  /// How many messages there are, built or not.
  final int count;

  /// The words of message [at] as a copy has them, without its head; empty to leave it out.
  final String Function(int at) textOf;

  /// The line before message [at] where more than one is copied, as who wrote it.
  final String? Function(int at)? headOf;

  final Widget child;

  @override
  State<CopiedList> createState() => _CopiedListState();
}

class _CopiedListState extends State<CopiedList> {
  late final _delegate = _ListDelegate(context, this);
  final _child = GlobalKey(debugLabel: 'copied list');
  ValueListenable<SelectableRegionSelectionStatus>? _status;

  _Mark mark(int at) => _Mark((this, at), widget.headOf?.call(at), this, at);

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    final status = SelectableRegionSelectionStatusScope.maybeOf(context);
    if (status == _status) return;
    _status?.removeListener(_statusChanged);
    _status = status?..addListener(_statusChanged);
  }

  void _statusChanged() {
    if (_status?.value == SelectableRegionSelectionStatus.changing) {
      _delegate.changing();
    }
  }

  @override
  void dispose() {
    _status?.removeListener(_statusChanged);
    _delegate.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final child = KeyedSubtree(key: _child, child: widget.child);
    return _ListScope(
      list: this,
      child: SelectionContainer.maybeOf(context) == null
          ? child
          : SelectionContainer(delegate: _delegate, child: child),
    );
  }
}

class _ListScope extends InheritedWidget {
  const _ListScope({required this.list, required super.child});

  final _CopiedListState list;

  @override
  bool updateShouldNotify(_ListScope old) => old.list != list;
}

/// A part that a piece of text is in: equal by [id].
@immutable
class _Mark {
  const _Mark(this.id, this.head, [this.list, this.at]);

  final Object id;
  final String? head;

  /// The list whose message [at] this is.
  final Object? list;
  final int? at;

  @override
  bool operator ==(Object other) => other is _Mark && other.id == id;

  @override
  int get hashCode => id.hashCode;
}

class _BlockDelegate extends _LinesDelegate {
  _BlockDelegate(super.at, this.block);

  final _CopiedBlockState block;

  @override
  String get _gap => '\n\n';

  @override
  List<_Mark> get _marks => [block.mark];
}

class _ListDelegate extends _LinesDelegate {
  _ListDelegate(super.at, this.list);

  final _CopiedListState list;

  /// Select all was asked, and the person has changed nothing since.
  bool _all = false, _asked = false;

  @override
  String get _gap => '\n\n';

  @override
  SelectionResult dispatchSelectionEvent(SelectionEvent event) {
    if (event.type == SelectionEventType.selectAll) {
      _all = _asked = true;
    } else if (event.type == SelectionEventType.clear) {
      _all = false;
    }
    return super.dispatchSelectionEvent(event);
  }

  /// The region says the person is changing the selection; it says so once for a Select all too, after it.
  void changing() {
    if (!_asked) _all = false;
    _asked = false;
  }

  @override
  List<_Piece> _filled(List<_Piece> found, List<_Mark> outer) {
    final count = list.widget.count;
    // The pieces of each message, and what is in none, after the message it follows.
    final of = <int, List<_Piece>>{}, after = <int, List<_Piece>>{};
    var last = -1;
    for (final piece in found) {
      int? at;
      for (final mark in piece.marks) {
        if (mark.list == list) at = mark.at;
      }
      if (at != null && at >= 0 && at < count) {
        (of[last = at] ??= []).add(piece);
      } else {
        (after[last] ??= []).add(piece);
      }
    }
    if (!_all && of.isEmpty) return found;
    final from = _all ? 0 : of.keys.reduce(math.min);
    final to = _all ? count - 1 : of.keys.reduce(math.max);
    return [
      ...?after[-1],
      for (var at = from; at <= to; at++) ...[
        if (!_all && (at == from || at == to))
          ...of[at]!
        else
          ..._said(at, outer),
        ...?after[at],
      ],
    ];
  }

  Iterable<_Piece> _said(int at, List<_Mark> outer) sync* {
    final text = list.widget.textOf(at);
    if (text.isEmpty) return;
    yield (
      of: null,
      cell: null,
      box: Rect.zero,
      text: text,
      direction: null,
      marks: [...outer, list.mark(at)],
    );
  }
}

/// Flutter keeps where on the screen the edges of a selection were, and puts them there again as the content changes,
/// which takes the selection to other words once the text has scrolled or moved. [anchorEdges] puts them where their
/// words are now, and is called before that.
mixin AnchoredEdges on StaticSelectionContainerDelegate {
  // Where each edge was told to be: -1 above this container, 1 below it, 0 in it; null before it was told.
  int? _startSide, _endSide;

  // What each edge in it is in, and where that was in this container, for when it is gone: a paragraph whose words
  // change is made of new selectables.
  Selectable? _startOf, _endOf;
  Offset? _startLocal, _endLocal;

  void anchorEdges() {
    if (!hasSize) return;
    _anchor(_startSide, _startOf, _startLocal, end: false);
    _anchor(_endSide, _endOf, _endLocal, end: true);
  }

  void _anchor(int? side, Selectable? of, Offset? local, {required bool end}) {
    if (side == null) return;
    final Offset? at;
    if (side != 0) {
      // Far off on the same side, so that nothing that grows here reaches it.
      final box = MatrixUtils.transformRect(
        getTransformTo(null),
        Offset.zero & containerSize,
      );
      const far = Offset(1e6, 1e6);
      at = side < 0 ? box.topLeft - far : box.bottomRight + far;
    } else if (selectables.contains(of)) {
      at = _point(of!, end: end);
    } else {
      at = local == null
          ? null
          : MatrixUtils.transformPoint(getTransformTo(null), local);
    }
    if (at == null) return;
    updateLastSelectionEdgeLocation(
      globalSelectionEdgeLocation: at,
      forEnd: end,
    );
  }

  Selectable? _selected(int index) =>
      index < 0 || index >= selectables.length ? null : selectables[index];

  /// The middle of the line an edge of [of]'s selection is on, on the screen.
  Offset? _point(Selectable of, {required bool end}) {
    final point = end
        ? of.value.endSelectionPoint
        : of.value.startSelectionPoint;
    if (point == null) return null;
    final at = MatrixUtils.transformPoint(
      of.getTransformTo(null),
      point.localPosition - Offset(0, point.lineHeight / 2),
    );
    return at.isFinite ? at : null;
  }

  Offset? _here(Offset? global) {
    if (global == null || !hasSize) return null;
    final back = Matrix4.tryInvert(getTransformTo(null));
    return back == null ? null : MatrixUtils.transformPoint(back, global);
  }

  @override
  SelectionResult handleSelectionEdgeUpdate(SelectionEdgeUpdateEvent event) {
    var side = 0;
    if (hasSize) {
      final box = MatrixUtils.transformRect(
        getTransformTo(null),
        Offset.zero & containerSize,
      );
      final y = event.globalPosition.dy;
      side = y < box.top ? -1 : (y > box.bottom ? 1 : 0);
    }
    final result = super.handleSelectionEdgeUpdate(event);
    if (event.type == SelectionEventType.endEdgeUpdate) {
      _endSide = side;
      _endOf = _selected(currentSelectionEndIndex);
      _endLocal = _here(event.globalPosition);
    } else {
      _startSide = side;
      _startOf = _selected(currentSelectionStartIndex);
      _startLocal = _here(event.globalPosition);
    }
    return result;
  }

  // What these select is in the containers it is selected in.
  SelectionResult _within(SelectionResult result) {
    _startSide = _endSide = 0;
    _startOf = _selected(currentSelectionStartIndex);
    _endOf = _selected(currentSelectionEndIndex);
    _startLocal = _startOf == null
        ? null
        : _here(_point(_startOf!, end: false));
    _endLocal = _endOf == null ? null : _here(_point(_endOf!, end: true));
    return result;
  }

  @override
  SelectionResult handleSelectAll(SelectAllSelectionEvent event) =>
      _within(super.handleSelectAll(event));

  @override
  SelectionResult handleSelectWord(SelectWordSelectionEvent event) =>
      _within(super.handleSelectWord(event));

  @override
  SelectionResult handleSelectParagraph(SelectParagraphSelectionEvent event) =>
      _within(super.handleSelectParagraph(event));

  @override
  SelectionResult handleGranularlyExtendSelection(
    GranularlyExtendSelectionEvent event,
  ) => _within(super.handleGranularlyExtendSelection(event));

  @override
  SelectionResult handleDirectionallyExtendSelection(
    DirectionallyExtendSelectionEvent event,
  ) => _within(super.handleDirectionallyExtendSelection(event));

  @override
  SelectionResult handleClearSelection(ClearSelectionEvent event) {
    _startSide = _endSide = null;
    _startOf = _endOf = null;
    return super.handleClearSelection(event);
  }
}

class _LinesDelegate extends StaticSelectionContainerDelegate
    with AnchoredEdges {
  _LinesDelegate(this.at);

  /// Above all that is registered here, and below the container this one is registered with.
  final BuildContext at;

  /// The children not yet put in their place among the others, each with whether it comes after all of them once
  /// that is known.
  final Map<Selectable, bool?> _added = Map.identity();

  /// The others, in order.
  List<Selectable> _placed = const [];

  /// What stands between this one's text and what is beside it.
  String get _gap => '\n';

  /// The parts all of this one's text is in, by itself.
  List<_Mark> get _marks => const [];

  /// [found], the pieces below this one, as they are copied. [outer]: the parts around it.
  List<_Piece> _filled(List<_Piece> found, List<_Mark> outer) => found;

  // A container is made known to the one around it a level at a time, and every third level waits for a frame that
  // Flutter does not ask for: on a page that stands still nothing could be selected.
  @override
  void add(Selectable selectable) {
    _added[selectable] = null;
    super.add(selectable);
    SchedulerBinding.instance.ensureVisualUpdate();
  }

  @override
  void remove(Selectable selectable) {
    _added.remove(selectable);
    super.remove(selectable);
  }

  // What is selected stays selected when a definition that arrives late reads a paragraph again.
  @override
  void didChangeSelectables() {
    anchorEdges();
    // The class this extends leaves out of the selection a new child that is put right before the selection's last one.
    final edges = [currentSelectionStartIndex, currentSelectionEndIndex]
      ..sort();
    for (
      var at = edges.first + 1;
      _added.isNotEmpty && edges.first >= 0 && at < edges.last;
      at++
    ) {
      if (_added.containsKey(selectables[at])) {
        ensureChildUpdated(selectables[at]);
      }
    }
    _added.clear();
    _placed = selectables;
    super.didChangeSelectables();
    SchedulerBinding.instance.ensureVisualUpdate();
  }

  // A new child is compared with each of the others, which finds where both are on the screen every time, and a long
  // part has many. One that comes after the last comes after them all.
  @override
  Comparator<Selectable> get compareOrder {
    final order = super.compareOrder;
    return (a, b) {
      if (_placed.isEmpty || !_added.containsKey(b) || _added.containsKey(a)) {
        return order(a, b);
      }
      return (_added[b] ??= order(_placed.last, b) < 0) ? -1 : order(a, b);
    };
  }

  @override
  SelectedContent? getSelectedContent() {
    var before = '', after = '', beyond = false;
    // A container around this one that does not gather in lines joins with nothing: the line ends are written where
    // the selection goes on there. Found in the tree: the registrar a row of a lazy list is given only passes on to it.
    if (at.findAncestorWidgetOfExactType<SelectionContainer>()?.delegate
        case final MultiSelectableSelectionContainerDelegate outer
        when outer is! _LinesDelegate) {
      final index = outer.selectables.indexWhere(
        (each) => _linesOf(each) == this,
      );
      final start = outer.currentSelectionStartIndex;
      final end = outer.currentSelectionEndIndex;
      if (index >= 0 && start >= 0 && end >= 0) {
        if (math.max(start, end) > index) {
          after = _gap;
          beyond = true;
        }
        if (math.min(start, end) < index) {
          // One of these before this one has written its own.
          final last = index == 0
              ? null
              : _linesOf(outer.selectables[index - 1]);
          before = _gap.substring(
            math.min(last?._gap.length ?? 0, _gap.length),
          );
          beyond = true;
        }
      }
    }
    final text = selectedLines(this, at, beyond: beyond);
    if (text.isEmpty) return null;
    return SelectedContent(plainText: '$before$text$after');
  }

  static _LinesDelegate? _linesOf(Selectable selectable) =>
      switch (selectable) {
        State(widget: SelectionContainer(delegate: final _LinesDelegate it)) =>
          it,
        _ => null,
      };
}

/// Alone in a paragraph, what holds an empty line's place in a selection, and is not copied.
const heldLine = '\u200B';

/// What is selected in [delegate], whose containers and paragraphs are below [at], in lines. [unseen]: a container that
/// is left out. [beyond]: more is copied than [delegate] holds, so a part that is all of it says its head.
String selectedLines(
  MultiSelectableSelectionContainerDelegate delegate,
  BuildContext at, {
  bool Function(Selectable container)? unseen,
  bool beyond = false,
}) {
  final root = at.findRenderObject();
  if (root == null) return '';
  final own = delegate is _LinesDelegate ? delegate : null;
  final marks = own?._marks ?? const <_Mark>[];
  final pieces = <_Piece>[];
  _gather(delegate, at, root, unseen, own == null ? null : root, marks, pieces);
  return _inLines(own?._filled(pieces, marks) ?? pieces, beyond: beyond);
}

/// The selected pieces of [delegate], which stands at [at], in the order it holds them: the order they are copied in.
void _gather(
  MultiSelectableSelectionContainerDelegate delegate,
  BuildContext at,
  RenderObject root,
  bool Function(Selectable container)? unseen,
  RenderObject? own,
  List<_Mark> marks,
  List<_Piece> into,
) {
  final within = at.findRenderObject()!;
  Map<Matrix4, Element>? paragraphs;
  for (final each in delegate.selectables) {
    if (each
        case State(
          widget: SelectionContainer(
            delegate: final MultiSelectableSelectionContainerDelegate inner,
          ),
          :final context,
        )
        when inner is _LinesDelegate) {
      if (unseen?.call(each) ?? false) continue;
      final within = [...marks, ...inner._marks];
      final below = <_Piece>[];
      _gather(
        inner,
        context,
        root,
        unseen,
        context.findRenderObject(),
        within,
        below,
      );
      into.addAll(inner._filled(below, within));
      continue;
    }
    final text = each.getSelectedContent()?.plainText ?? '';
    if (text.isEmpty) continue;
    if (each case State(
      widget: SelectionContainer(
        delegate: final MultiSelectableSelectionContainerDelegate inner,
      ),
      :final context,
    )) {
      if (unseen?.call(each) ?? false) continue;
      // One that says other words than what is in it has, as an app's own may, is taken at its word.
      if (_joined(inner) == text) {
        _gather(inner, context, root, unseen, own, marks, into);
        continue;
      }
    }
    final found = each is RenderObject
        ? null
        : (paragraphs ??= _paragraphsOf(delegate, at, within))[each
              .getTransformTo(within)];
    final of = switch (each) {
      final RenderObject it => it,
      _ => found?.findRenderObject() ?? within,
    };
    if (hiddenFrom(of, root) || found != null && !Visibility.of(found)) {
      continue;
    }
    into.add((
      of: of,
      cell: own == null ? null : _cellOf(of, own),
      box: of is RenderParagraph
          ? of.paintBounds
          : MatrixUtils.transformRect(
              each.getTransformTo(of),
              each.boundingBoxes.reduce((a, b) => a.expandToInclude(b)),
            ),
      text: text == heldLine ? '' : text,
      direction: (found ?? at)
          .getInheritedWidgetOfExactType<Directionality>()
          ?.textDirection,
      marks: marks,
    ));
  }
}

String _joined(MultiSelectableSelectionContainerDelegate of) => of.selectables
    .map((each) => each.getSelectedContent()?.plainText ?? '')
    .join();

/// The `RichText`s that registered with [by], which says nowhere where its pieces are: found under [at] by where they
/// stand in [within].
Map<Matrix4, Element> _paragraphsOf(
  SelectionRegistrar by,
  BuildContext at,
  RenderObject within,
) {
  final found = <Matrix4, Element>{};
  void visit(Element element) {
    if (element case RenderObjectElement(renderObject: final RenderParagraph it)
        when identical(it.registrar, by)) {
      found.putIfAbsent(it.getTransformTo(within), () => element);
    }
    element.visitChildren(visit);
  }

  // Not `visitChildElements`: Flutter's menu on Android asks for the selected text while it is built.
  (at as Element).visitChildren(visit);
  return found;
}

/// Whether [object], below [root], is not painted or belongs to what is not shown: offstage, of no opacity, a page
/// under another, a child of a stack that shows one, a menu out in the overlay.
bool hiddenFrom(RenderObject object, RenderObject root) {
  for (var node = object; node != root;) {
    final parent = node.parent;
    if (parent == null) return true;
    // A row of a list that is out of sight is still a row of it.
    if (parent is! RenderSliverMultiBoxAdaptor && !parent.paintsChild(node)) {
      return true;
    }
    // A stack that shows one, and the overlay that holds the pages, say so to a screen reader alone. A plain
    // stack shows all it has, and is not asked: it may have thousands.
    if (node.parentData is StackParentData &&
        (parent is! RenderStack || parent is RenderIndexedStack)) {
      var shown = false;
      parent.visitChildrenForSemantics(
        (child) => shown = shown || child == node,
      );
      if (!shown) return true;
    }
    node = parent;
  }
  return false;
}

/// Where a piece of the reader's own is in a table.
typedef _Cell = ({RenderTable table, int column});

/// The cell of a table below [root] that [object] is in.
_Cell? _cellOf(RenderObject object, RenderObject root) {
  for (var node = object; node != root;) {
    final parent = node.parent;
    if (parent == null) return null;
    if (parent is RenderTable && node.parentData is TableCellParentData) {
      return (
        table: parent,
        column: (node.parentData! as TableCellParentData).x!,
      );
    }
    node = parent;
  }
  return null;
}

/// A selected piece: [box] of [of] is where it stands, and [marks] are the parts it is in, the outermost first. With no
/// [of] it is text an app gave for what is not looked at, lines and all.
typedef _Piece = ({
  RenderObject? of,
  _Cell? cell,
  Rect box,
  String text,
  TextDirection? direction,
  List<_Mark> marks,
});

/// [pieces] with a break between lines, a blank line between parts, and a tab between what stands apart on one line,
/// each line read in the direction of its text.
String _inLines(List<_Piece> pieces, {required bool beyond}) {
  final lines = <List<_Piece>>[];
  for (final piece in pieces) {
    var line = lines.lastOrNull;
    if (line != null &&
        (piece.of == null ||
            line.last.of == null ||
            !listEquals(line.last.marks, piece.marks))) {
      line = null;
    }
    if (line != null &&
        line.last.of == piece.of &&
        piece.of is RenderParagraph) {
      // One paragraph, split where something stands in it.
      line.last = (
        of: piece.of,
        cell: piece.cell,
        box: piece.box,
        text: line.last.text + piece.text,
        direction: piece.direction,
        marks: piece.marks,
      );
    } else if (line != null && _gapOf(line.last, piece) != null) {
      line.add(piece);
    } else {
      lines.add([piece]);
    }
  }
  if (lines.isEmpty) return '';
  // A part that every line is in is all that is copied, and says no head.
  final everywhere = lines.first.first.marks.toSet();
  for (final line in lines) {
    everywhere.removeWhere((mark) => !line.first.marks.contains(mark));
  }
  final text = StringBuffer();
  var before = const <_Mark>[];
  for (final (i, line) in lines.indexed) {
    final marks = line.first.marks;
    if (i > 0) text.write(listEquals(before, marks) ? '\n' : '\n\n');
    for (final mark in marks) {
      if (mark.head case final head?
          when !before.contains(mark) &&
              (beyond || !everywhere.contains(mark))) {
        text.writeln(head);
      }
    }
    text.write(
      line.first.of == null
          ? line.first.text
          : _written(line, first: i == 0, last: i == lines.length - 1),
    );
    before = marks;
  }
  return text.toString();
}

/// The words of one [line]. A table's row has a tab for each column, those of its empty cells too, but none before the
/// [first] line's words or after the [last] one's, where the selection may have begun or ended.
String _written(List<_Piece> line, {required bool first, required bool last}) {
  final read = line.first.direction == TextDirection.rtl
      ? line.reversed.toList()
      : line;
  final text = StringBuffer();
  if (read.first.cell case final cell? when !first) {
    text.write('\t' * cell.column);
  }
  text.write(read.first.text);
  for (var i = 1; i < read.length; i++) {
    final before = read[i - 1], next = read[i];
    final gap = switch ((before.cell, next.cell)) {
      (final a?, final b?) when a.table == b.table && a.column != b.column =>
        '\t' * (b.column - a.column).abs(),
      _ => _gapOf(before, next)!,
    };
    final spaced = before.text.endsWith(' ') || before.text.endsWith('\n');
    text
      ..write(gap == ' ' && spaced ? '' : gap)
      ..write(next.text);
  }
  if (read.last.cell case final cell? when !last) {
    text.write('\t' * (cell.table.columns - 1 - cell.column));
  }
  return text.toString();
}

/// What stands between [a] and [b] on one line, or null where they are on two.
String? _gapOf(_Piece a, _Piece b) {
  final above = <RenderObject>{};
  for (RenderObject? up = a.of; up != null; up = up.parent) {
    above.add(up);
  }
  var common = b.of!;
  while (!above.contains(common)) {
    common = common.parent!;
  }
  Rect place(_Piece piece) =>
      MatrixUtils.transformRect(piece.of!.getTransformTo(common), piece.box);
  final first = place(a), second = place(b);
  // A row of a list that is out of sight stands nowhere, and is a line of its own.
  if (!first.isFinite || !second.isFinite) return null;
  final shared =
      (first.bottom < second.bottom ? first.bottom : second.bottom) -
      (first.top > second.top ? first.top : second.top);
  final lower = first.height < second.height ? first.height : second.height;
  if (shared <= lower / 2) return null;
  // A widget that stands among the words of a paragraph is one of them.
  if (common is RenderParagraph && (common == a.of || common == b.of)) {
    return '';
  }
  final apart = first.left < second.left
      ? second.left - first.right
      : first.left - second.right;
  return apart >= 8 ? '\t' : ' ';
}
