// The line of a TableFilterBar, wide or folded as its filters fit, decided as it is laid out so that the first frame is
// right. caney's own: no library exports it.
//
// The pieces of both forms are its children all along, each in one place in the tree, so that a tool keeps its state as
// the form changes. What the form does not show is laid out and no more: not painted, pressed, read out or found.
import 'dart:math' as math;

import 'package:flutter/rendering.dart';
import 'package:flutter/widgets.dart';

/// What a child of a [FilterLine] is.
enum FilterPart {
  /// Wide: the search field and the chips, in the room the end leaves them.
  filters,

  /// How many rows: at the end of a wide line, at the start of a folded one.
  count,

  /// A folded line's own button.
  button,

  /// One of the page's tools, in both.
  tool,

  /// The page's action as each form draws it.
  wideAction,
  foldedAction,

  /// A folded line's search while it is open, and its close button: in the place of the line.
  field,
  close,
}

/// The widths the chips of a [FilterLine] were last laid out at, by their place.
typedef ChipWidths = Map<int, double>;

/// Says its width into [widths] as it is laid out.
class MeasuredChip extends SingleChildRenderObjectWidget {
  const MeasuredChip({
    super.key,
    required this.widths,
    required this.at,
    required super.child,
  });

  final ChipWidths widths;
  final int at;

  @override
  RenderObject createRenderObject(BuildContext context) =>
      _RenderMeasured(widths, at);

  @override
  void updateRenderObject(BuildContext context, RenderObject renderObject) {
    final measured = renderObject as _RenderMeasured;
    if (measured.at == at) return;
    measured
      ..at = at
      ..markNeedsLayout();
  }
}

class _RenderMeasured extends RenderProxyBox {
  _RenderMeasured(this.widths, this.at);

  final ChipWidths widths;
  int at;

  @override
  void performLayout() {
    super.performLayout();
    widths[at] = size.width;
  }
}

/// A [child] of a [FilterLine], and what it is there.
class FilterSlot extends ParentDataWidget<_Place> {
  const FilterSlot(this.part, {super.key, required super.child});

  final FilterPart part;

  @override
  void applyParentData(RenderObject renderObject) {
    final place = renderObject.parentData! as _Place;
    if (place.part == part) return;
    place.part = part;
    renderObject.parent?.markNeedsLayout();
  }

  @override
  Type get debugTypicalAncestorWidgetClass => FilterLine;
}

class FilterLine extends MultiChildRenderObjectWidget {
  const FilterLine({
    super.key,
    required this.folded,
    required this.foldable,
    required this.narrow,
    required this.filterLines,
    required this.searchWidth,
    required this.chips,
    required this.chipWidths,
    required this.countWidth,
    required this.least,
    required this.touch,
    required this.holdsBelow,
    required this.direction,
    required this.built,
    required this.onFold,
    required super.children,
  });

  /// The app's word; null: by [foldable], [narrow] and what fits.
  final bool? folded;

  /// Whether there is anything a folded line has a button for.
  final bool foldable;

  /// The bar is under a phone's width.
  final bool narrow;

  /// How many lines the search and the chips may take in a wide line.
  final int filterLines;

  /// The search field's, 0 where there is none, and how many chips say their width into [chipWidths].
  final double searchWidth;
  final int chips;
  final ChipWidths chipWidths;

  /// The least the count is given room for in a wide line, so that a number that changes turns nothing.
  final double countWidth;

  /// The least height of a folded line.
  final double least;

  /// The height a button takes a finger's press in, which the line's own room around it holds; 0 for a pointer.
  final double touch;

  /// Folded, what holds comes right under the line, and has the bar's room under it.
  final bool holdsBelow;

  final TextDirection direction;

  /// The form the children were built for; [onFold] says after the frame that the layout found the other.
  final bool built;
  final ValueChanged<bool> onFold;

  @override
  MultiChildRenderObjectElement createElement() => _FilterLineElement(this);

  @override
  RenderObject createRenderObject(BuildContext context) =>
      _RenderFilterLine(this);

  @override
  void updateRenderObject(BuildContext context, RenderObject renderObject) =>
      (renderObject as _RenderFilterLine).line = this;
}

/// So that what is not shown is not found either, as under an `Offstage`.
class _FilterLineElement extends MultiChildRenderObjectElement {
  _FilterLineElement(FilterLine super.widget);

  @override
  void debugVisitOnstageChildren(ElementVisitor visitor) {
    for (final child in children) {
      if ((child.renderObject?.parentData as _Place?)?.shown ?? true) {
        visitor(child);
      }
    }
  }
}

class _Place extends ContainerBoxParentData<RenderBox> {
  FilterPart part = FilterPart.tool;
  bool shown = true;
}

/// Between the filters, the count, the tools and the action of a wide line, and between two of its lines.
const _gap = 12.0, _chipGap = 8.0, _runGap = 4.0, _pad = 4.0;

class _RenderFilterLine extends RenderBox
    with
        ContainerRenderObjectMixin<RenderBox, _Place>,
        RenderBoxContainerDefaultsMixin<RenderBox, _Place> {
  _RenderFilterLine(this._line);

  FilterLine _line;
  set line(FilterLine value) {
    _line = value;
    markNeedsLayout();
  }

  @override
  void setupParentData(RenderBox child) {
    if (child.parentData is! _Place) child.parentData = _Place();
  }

  _Place _of(RenderBox child) => child.parentData! as _Place;

  Iterable<RenderBox> _all(FilterPart part) =>
      getChildrenAsList().where((child) => _of(child).part == part);

  RenderBox? _one(FilterPart part) => _all(part).firstOrNull;

  Iterable<RenderBox> get _shown =>
      getChildrenAsList().where((child) => _of(child).shown);

  /// [child] at its own width, no wider than [most].
  Size _natural(RenderBox child, double most) {
    child.layout(const BoxConstraints(), parentUsesSize: true);
    if (child.size.width > most) {
      child.layout(BoxConstraints(maxWidth: most), parentUsesSize: true);
    }
    return child.size;
  }

  /// [child] is shown with its start [start] from the line's start.
  void _put(RenderBox child, double start, double top) {
    _of(child)
      ..shown = true
      ..offset = Offset(
        _line.direction == TextDirection.ltr
            ? start
            : constraints.maxWidth - start - child.size.width,
        top,
      );
  }

  /// How many lines the search and the chips take in [most].
  int _linesOfFilters(List<double> widths, double most) {
    var lines = 1;
    var used = -_chipGap;
    for (final width in widths) {
      if (width > most) return _line.filterLines + 1;
      used += width + _chipGap;
      if (used > most) {
        lines++;
        used = width;
      }
    }
    return lines;
  }

  /// [groups] one after another on lines of [most], a new one where the next does not fit.
  static List<List<({RenderBox child, double gap})>> _flow(
    List<List<RenderBox>> groups,
    double most,
  ) {
    final lines = <List<({RenderBox child, double gap})>>[[]];
    var used = 0.0;
    for (final group in groups) {
      for (final (index, child) in group.indexed) {
        var gap = lines.last.isEmpty || index > 0 ? 0.0 : _gap;
        if (lines.last.isNotEmpty && used + gap + child.size.width > most) {
          lines.add([]);
          used = 0;
          gap = 0;
        }
        lines.last.add((child: child, gap: gap));
        used += gap + child.size.width;
      }
    }
    return lines..removeWhere((line) => line.isEmpty);
  }

  static double _widthOf(List<({RenderBox child, double gap})> line) =>
      line.fold(0, (sum, each) => sum + each.gap + each.child.size.width);

  @override
  void performLayout() {
    final most = constraints.maxWidth;
    for (final child in getChildrenAsList()) {
      _of(child).shown = false;
    }
    final filters = _one(FilterPart.filters);
    final count = _one(FilterPart.count)!;
    final tools = _all(FilterPart.tool).toList();
    final wideAction = _one(FilterPart.wideAction);
    final close = _one(FilterPart.close);
    final closeWidth = close == null ? 0.0 : _natural(close, most).width;
    // Every child is laid out, shown or not. The chips say their widths as the filters have all the room there is.
    for (final child in getChildrenAsList()) {
      switch (_of(child).part) {
        case FilterPart.filters:
          child.layout(
            BoxConstraints(maxWidth: most, maxHeight: 144),
            parentUsesSize: true,
          );
        case FilterPart.field:
          // No higher than the line, so that no row moves as the search opens.
          child.layout(
            BoxConstraints.tightFor(width: math.max(0, most - closeWidth))
                .copyWith(maxHeight: _line.least),
            parentUsesSize: true,
          );
        case FilterPart.close:
          break;
        default:
          _natural(child, most);
      }
    }
    final countWidth = math.min(
      most,
      math.max(count.size.width, _line.countWidth),
    );

    // The end of a wide line on one line: the count, the tools and the action.
    var end = countWidth;
    final toolsWidth = tools.fold(0.0, (sum, each) => sum + each.size.width);
    if (tools.isNotEmpty) end += _gap + toolsWidth;
    if (wideAction != null) end += _gap + wideAction.size.width;

    final widths = [
      if (_line.searchWidth > 0) _line.searchWidth,
      for (var i = 0; i < _line.chips; i++) _line.chipWidths[i] ?? 0,
    ];
    final left = most - math.min(end, most) - _gap;
    final fits =
        widths.isEmpty || _linesOfFilters(widths, left) <= _line.filterLines;
    final folded = _line.folded ?? (_line.foldable && (_line.narrow || !fits));

    final height = folded
        ? _layoutFolded(most, count, tools)
        : _layoutWide(most, count, tools, filters, widths, end, fits);
    size = constraints.constrain(Size(most, height));
    markNeedsSemanticsUpdate();
    if (folded != _line.built) {
      final onFold = _line.onFold;
      // After the frame: nothing is built again during a layout.
      WidgetsBinding.instance.addPostFrameCallback((_) => onFold(folded));
    }
  }

  double _layoutWide(
    double most,
    RenderBox count,
    List<RenderBox> tools,
    RenderBox? filters,
    List<double> widths,
    double end,
    bool fits,
  ) {
    final action = _one(FilterPart.wideAction);
    final filled =
        filters != null && (widths.isNotEmpty || filters.size.height > 0);
    // Filters that fit leave the end its line; ones that do not have half at least.
    final oneLine = widths.fold(
      -_chipGap,
      (sum, width) => sum + width + _chipGap,
    );
    final room = !filled
        ? most
        : fits
        ? math.min(end, most)
        : math.min(end, math.max(most / 2, most - oneLine - _gap));
    final lines = _flow([
      [count],
      tools,
      [?action],
    ], room);
    final endWidth = lines.fold(
      0.0,
      (wide, line) => math.max(wide, _widthOf(line)),
    );
    final filtersWidth = math.max(0.0, most - endWidth - _gap);
    if (filled) {
      filters.layout(
        BoxConstraints.tightFor(width: filtersWidth).copyWith(maxHeight: 144),
        parentUsesSize: true,
      );
    }
    final blocks = _blocks(lines, 0);
    final total = math.max(
      blocks.total,
      filled ? filters.size.height + 2 * _pad : 0.0,
    );
    if (filled) _put(filters, 0, (total - filters.size.height) / 2);
    var top = (total - blocks.total) / 2 + blocks.above;
    for (final (index, line) in lines.indexed) {
      final high = blocks.heights[index];
      var start = most - _widthOf(line);
      for (final (:child, :gap) in line) {
        _put(child, start + gap, top + (high - child.size.height) / 2);
        start += gap + child.size.width;
      }
      top += high + _runGap;
    }
    return total;
  }

  /// The heights of [lines], the height they take with the room around them, and how much of it is above the first.
  /// A button a finger presses has its room in that around the line.
  ({List<double> heights, double total, double above}) _blocks(
    List<List<({RenderBox child, double gap})>> lines,
    double least,
  ) {
    final heights = <double>[];
    var drawn = 0.0, taken = 0.0;
    for (final line in lines) {
      var own = least, pressed = 0.0;
      for (final (:child, gap: _) in line) {
        final high = child.size.height;
        final button = switch (_of(child).part) {
          FilterPart.tool ||
          FilterPart.button ||
          FilterPart.foldedAction => high <= _line.touch,
          _ => false,
        };
        if (button) {
          pressed = math.max(pressed, _line.touch);
        } else {
          own = math.max(own, high);
        }
      }
      heights.add(math.max(own, pressed));
      drawn += own;
      taken += math.max(own, pressed);
    }
    final gaps = _runGap * math.max(0, lines.length - 1);
    final total = math.max(drawn + gaps + 2 * _pad, taken + gaps);
    return (heights: heights, total: total, above: (total - taken - gaps) / 2);
  }

  double _layoutFolded(double most, RenderBox count, List<RenderBox> tools) {
    final buttons = [
      ..._all(FilterPart.button),
      ...tools,
      ..._all(FilterPart.foldedAction),
    ];
    // The count wraps its words before a button goes to a line of its own.
    final countLeast = math.min(
      most,
      count.getMinIntrinsicWidth(double.infinity),
    );
    final lines = <List<({RenderBox child, double gap})>>[[]];
    var used = countLeast;
    for (final button in buttons) {
      if (used + button.size.width > most && lines.last.isNotEmpty) {
        lines.add([]);
        used = 0;
      }
      lines.last.add((child: button, gap: 0));
      used += button.size.width;
    }
    count.layout(
      BoxConstraints(maxWidth: math.max(0, most - _widthOf(lines.first))),
      parentUsesSize: true,
    );
    final first = [(child: count, gap: 0.0), ...lines.first];
    final all = [first, ...lines.skip(1)];
    var blocks = _blocks(all, _line.least);

    var total = blocks.total - (_line.holdsBelow ? blocks.above : 0);

    final field = _one(FilterPart.field);
    if (field != null) {
      // In the place of the line's first row.
      final close = _one(FilterPart.close);
      final open = blocks.heights.length == 1 ? total : blocks.heights.first;
      _put(field, 0, (open - field.size.height) / 2);
      if (close != null) {
        _put(close, most - close.size.width, (open - close.size.height) / 2);
      }
    } else {
      var top = blocks.above;
      for (final (index, line) in all.indexed) {
        final high = blocks.heights[index];
        var end = most - _widthOf(lines[index]);
        for (final (:child, gap: _) in line) {
          if (child == count) {
            _put(child, 0, top + (high - child.size.height) / 2);
          } else {
            _put(child, end, top + (high - child.size.height) / 2);
            end += child.size.width;
          }
        }
        top += high + _runGap;
      }
    }
    return total;
  }

  @override
  void paint(PaintingContext context, Offset offset) {
    for (final child in _shown) {
      context.paintChild(child, offset + _of(child).offset);
    }
  }

  @override
  bool hitTestChildren(BoxHitTestResult result, {required Offset position}) {
    for (final child in _shown.toList().reversed) {
      final hit = result.addWithPaintOffset(
        offset: _of(child).offset,
        position: position,
        hitTest: (result, at) => child.hitTest(result, position: at),
      );
      if (hit) return true;
    }
    return false;
  }

  @override
  void visitChildrenForSemantics(RenderObjectVisitor visitor) =>
      _shown.forEach(visitor);
}
