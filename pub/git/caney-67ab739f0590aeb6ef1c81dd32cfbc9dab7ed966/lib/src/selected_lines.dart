// What a selection copies: a line for each row and a tab between what stands apart in one. Flutter joins the texts it
// selected with nothing between. caney's own areas copy by this, and the Markdown reader inside an app's selection too.
import 'dart:math' as math;

import 'package:flutter/rendering.dart';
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

class _LinesDelegate extends StaticSelectionContainerDelegate {
  _LinesDelegate(this.at);

  /// Above all that is registered here, and below the container this one is registered with.
  final BuildContext at;

  final Set<Selectable> _added = Set.identity();

  @override
  void add(Selectable selectable) {
    _added.add(selectable);
    super.add(selectable);
  }

  @override
  void remove(Selectable selectable) {
    _added.remove(selectable);
    super.remove(selectable);
  }

  // What is selected stays selected when a definition that arrives late reads a paragraph again.
  @override
  void didChangeSelectables() {
    // The class this extends leaves out of the selection a new child that is put right before the selection's last one.
    final edges = [currentSelectionStartIndex, currentSelectionEndIndex]
      ..sort();
    for (
      var at = edges.first + 1;
      _added.isNotEmpty && edges.first >= 0 && at < edges.last;
      at++
    ) {
      if (_added.contains(selectables[at])) ensureChildUpdated(selectables[at]);
    }
    _added.clear();
    super.didChangeSelectables();
  }

  @override
  SelectedContent? getSelectedContent() {
    final text = selectedLines(this, at);
    if (text.isEmpty) return null;
    var before = '', after = '';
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
        if (math.max(start, end) > index) after = '\n';
        // Lines before this one have written their own.
        if (math.min(start, end) < index &&
            (index == 0 || _linesOf(outer.selectables[index - 1]) == null)) {
          before = '\n';
        }
      }
    }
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
/// is left out.
String selectedLines(
  MultiSelectableSelectionContainerDelegate delegate,
  BuildContext at, {
  bool Function(Selectable container)? unseen,
}) {
  final root = at.findRenderObject();
  if (root == null) return '';
  final pieces = <_Piece>[];
  _gather(
    delegate,
    at,
    root,
    unseen,
    delegate is _LinesDelegate ? root : null,
    pieces,
  );
  return _inLines(pieces);
}

/// The selected pieces of [delegate], which stands at [at], in the order it holds them: the order they are copied in.
void _gather(
  MultiSelectableSelectionContainerDelegate delegate,
  BuildContext at,
  RenderObject root,
  bool Function(Selectable container)? unseen,
  RenderObject? own,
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
      _gather(inner, context, root, unseen, context.findRenderObject(), into);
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
        _gather(inner, context, root, unseen, own, into);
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

/// A selected piece: [box] of [of] is where it stands.
typedef _Piece = ({
  RenderObject of,
  _Cell? cell,
  Rect box,
  String text,
  TextDirection? direction,
});

/// [pieces] with a break between lines and a tab between what stands apart on one, each line read in the direction of
/// its text.
String _inLines(List<_Piece> pieces) {
  final lines = <List<_Piece>>[];
  for (final piece in pieces) {
    final line = lines.lastOrNull;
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
      );
    } else if (line != null && _gap(line.last, piece) != null) {
      line.add(piece);
    } else {
      lines.add([piece]);
    }
  }
  return [
    for (final (i, line) in lines.indexed)
      _written(line, first: i == 0, last: i == lines.length - 1),
  ].join('\n');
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
      _ => _gap(before, next)!,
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
String? _gap(_Piece a, _Piece b) {
  final above = <RenderObject>{};
  for (RenderObject? up = a.of; up != null; up = up.parent) {
    above.add(up);
  }
  var common = b.of;
  while (!above.contains(common)) {
    common = common.parent!;
  }
  Rect place(_Piece piece) =>
      MatrixUtils.transformRect(piece.of.getTransformTo(common), piece.box);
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
