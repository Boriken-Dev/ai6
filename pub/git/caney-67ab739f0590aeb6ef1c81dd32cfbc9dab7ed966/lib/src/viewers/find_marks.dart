// Marks painted over the text a widget draws, wherever in it the text is.
import 'package:flutter/rendering.dart';
import 'package:material_ui/material_ui.dart';

import '../look/look_tokens.dart';
import 'find.dart';

/// One stretch of a paragraph to mark, in the code units it draws.
typedef TextMarkRange = ({int from, int to, bool current});

/// What to mark in a paragraph that reads [text].
typedef Marking = List<TextMarkRange> Function(String text);

/// Marks where [query] is in the text [child] draws.
///
/// [current] is the one to mark apart, counted from 0 through the text under [child]; it is scrolled into view when
/// [reveal] changes.
class FindMarked extends StatelessWidget {
  const FindMarked({
    super.key,
    required this.query,
    this.current,
    this.reveal,
    required this.child,
  });

  final FindQuery query;
  final int? current;
  final Object? reveal;
  final Widget child;

  @override
  Widget build(BuildContext context) {
    final query = this.query;
    final current = this.current;
    var seen = 0;
    return MarkedText(
      // Called for the paragraphs in their order, from the first at each pass.
      begin: () => seen = 0,
      marking: query.isEmpty
          ? null
          : (text) => [
              for (final (from, to) in query.matches(text))
                (from: from, to: to, current: seen++ == current),
            ],
      reveal: current == null ? null : (reveal ?? current),
      child: child,
    );
  }
}

/// Keeps what [child] draws from being marked: a line's number, a list's marker.
class NotFound extends StatelessWidget {
  const NotFound({super.key, required this.child});

  final Widget child;

  static const _mark = Object();

  @override
  Widget build(BuildContext context) => MetaData(metaData: _mark, child: child);
}

/// Paints [marking]'s stretches over the paragraphs under [child], and [selected] as a selection.
class MarkedText extends StatefulWidget {
  const MarkedText({
    super.key,
    this.begin,
    this.marking,
    this.selected,
    this.reveal,
    required this.child,
  });

  /// Called before [marking] is asked about the first paragraph.
  final VoidCallback? begin;
  final Marking? marking;
  final Marking? selected;

  /// The current stretch is brought into view when this changes to another value that is not null.
  final Object? reveal;
  final Widget child;

  @override
  State<MarkedText> createState() => _MarkedTextState();
}

class _MarkedTextState extends State<MarkedText> {
  final _box = GlobalKey(debugLabel: 'marked text');

  @override
  void initState() {
    super.initState();
    if (widget.reveal != null) _reveal();
  }

  @override
  void didUpdateWidget(MarkedText old) {
    super.didUpdateWidget(old);
    if (widget.reveal != null && widget.reveal != old.reveal) _reveal();
  }

  void _reveal() {
    WidgetsBinding.instance
      ..addPostFrameCallback((_) {
        final box = _box.currentContext?.findRenderObject();
        if (box is! _RenderMarks || !box.attached) return;
        final rect = box.currentRect();
        if (rect != null) {
          box.showOnScreen(rect: rect.inflate(24));
        }
      })
      ..ensureVisualUpdate();
  }

  @override
  Widget build(BuildContext context) {
    final look = LookTokens.of(context);
    // What scrolls inside moves its words without painting this again.
    return NotificationListener<ScrollNotification>(
      onNotification: (_) {
        _box.currentContext?.findRenderObject()?.markNeedsPaint();
        return false;
      },
      child: _Marks(
        key: _box,
        begin: widget.begin,
        marking: widget.marking,
        selected: widget.selected,
        found: look.warning.withValues(alpha: .32),
        current: look.accent.withValues(alpha: .40),
        edge: look.accent,
        chosen: look.accent.withValues(alpha: .30),
        child: widget.child,
      ),
    );
  }
}

class _Marks extends SingleChildRenderObjectWidget {
  const _Marks({
    super.key,
    required this.begin,
    required this.marking,
    required this.selected,
    required this.found,
    required this.current,
    required this.edge,
    required this.chosen,
    required super.child,
  });

  final VoidCallback? begin;
  final Marking? marking, selected;
  final Color found, current, edge, chosen;

  @override
  _RenderMarks createRenderObject(BuildContext context) =>
      _RenderMarks()..take(this);

  @override
  void updateRenderObject(BuildContext context, _RenderMarks renderObject) =>
      renderObject.take(this);
}

class _RenderMarks extends RenderProxyBox {
  late _Marks _marks;

  void take(_Marks marks) {
    _marks = marks;
    markNeedsPaint();
  }

  /// The paragraphs that are drawn under this, in order.
  List<RenderParagraph> _paragraphs() {
    final found = <RenderParagraph>[];
    void visit(RenderObject node) {
      if (node is RenderMetaData && node.metaData == NotFound._mark) return;
      // Another of these marks its own.
      if (node is _RenderMarks) return;
      if (node is RenderParagraph) found.add(node);
      node.visitChildren((child) {
        if (node.paintsChild(child)) visit(child);
      });
    }

    final child = this.child;
    if (child != null) visit(child);
    return found;
  }

  /// [rect] of [paragraph] where it shows in this, or null where it is cut away.
  Rect? _placed(RenderParagraph paragraph, Rect rect) {
    var shown = rect;
    RenderObject node = paragraph;
    while (node != this) {
      final parent = node.parent!;
      final transform = Matrix4.identity();
      parent.applyPaintTransform(node, transform);
      shown = MatrixUtils.transformRect(transform, shown);
      final clip = parent.describeApproximatePaintClip(node);
      if (clip != null) {
        shown = shown.intersect(clip);
        if (shown.width <= 0 || shown.height <= 0) return null;
      }
      node = parent;
    }
    return shown;
  }

  static String _text(RenderParagraph paragraph) =>
      paragraph.text.toPlainText(includeSemanticsLabels: false);

  /// Where the current stretch is, cut away or not.
  Rect? currentRect() {
    final marking = _marks.marking;
    if (marking == null) return null;
    _marks.begin?.call();
    for (final paragraph in _paragraphs()) {
      for (final range in marking(_text(paragraph))) {
        if (!range.current) continue;
        final boxes = paragraph.getBoxesForSelection(
          TextSelection(baseOffset: range.from, extentOffset: range.to),
        );
        if (boxes.isEmpty) return null;
        return MatrixUtils.transformRect(
          paragraph.getTransformTo(this),
          boxes.first.toRect(),
        );
      }
    }
    return null;
  }

  @override
  void paint(PaintingContext context, Offset offset) {
    super.paint(context, offset);
    final marking = _marks.marking;
    final selected = _marks.selected;
    if (marking == null && selected == null) return;
    _marks.begin?.call();
    final canvas = context.canvas;
    for (final paragraph in _paragraphs()) {
      final text = _text(paragraph);
      void draw(TextMarkRange range, Color color, {bool edged = false}) {
        for (final box in paragraph.getBoxesForSelection(
          TextSelection(baseOffset: range.from, extentOffset: range.to),
        )) {
          final rect = _placed(paragraph, box.toRect());
          if (rect == null) continue;
          canvas.drawRect(rect.shift(offset), Paint()..color = color);
          if (edged) {
            canvas.drawRect(
              rect.shift(offset).deflate(.75),
              Paint()
                ..color = _marks.edge
                ..style = PaintingStyle.stroke
                ..strokeWidth = 1.5,
            );
          }
        }
      }

      for (final range in selected?.call(text) ?? const <TextMarkRange>[]) {
        draw(range, _marks.chosen);
      }
      for (final range in marking?.call(text) ?? const <TextMarkRange>[]) {
        draw(
          range,
          range.current ? _marks.current : _marks.found,
          edged: range.current,
        );
      }
    }
  }
}
