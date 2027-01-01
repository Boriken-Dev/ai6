// One block of the text as widgets.
import 'dart:async';

import 'package:flutter/rendering.dart';
import 'package:flutter/services.dart';
import 'package:markdown/markdown.dart' as md;
import 'package:material_ui/material_ui.dart';

import '../files/calls.dart' show copyText;
import '../selected_lines.dart';
import '../shell/focus_ring.dart';
import '../shell/shell_words.dart';
import 'inline.dart' show drawn;
import 'prepare.dart';
import 'prose.dart';
import 'room.dart';
import 'scope.dart';

/// Past this depth a quote or a list adds no more indentation: a stranger's text nests as deep as the parser reads.
const _deepest = 8;

/// One block of the text itself, or a stretch of a long one.
class MarkdownBlock extends StatelessWidget {
  const MarkdownBlock(this.node, {super.key, required this.path});

  final md.Node node;

  /// Where the block is among all of them, the same as the text grows.
  final String path;

  @override
  Widget build(BuildContext context) {
    final scope = ReaderScope.of(context);
    final sheet = Sheet.of(context, scope.style);
    return SelectedLines(
      child: _Blocks(context, scope, sheet).block(node, sheet.body, path),
    );
  }
}

class _Blocks {
  _Blocks(this.context, this.scope, this.sheet);

  final BuildContext context;
  final ReaderScope scope;
  final Sheet sheet;

  Widget block(
    md.Node node,
    TextStyle style,
    String path, {
    int depth = 0,
    int lists = 0,
  }) {
    // HTML, which is shown as the text it is.
    if (node is! md.Element) {
      return Prose([htmlText(node)], style: style, literal: true);
    }
    final children = node.children ?? const <md.Node>[];
    switch (node.tag) {
      case 'h1' || 'h2' || 'h3' || 'h4' || 'h5' || 'h6':
        final level = node.tag.codeUnitAt(1) - 0x30;
        return Semantics(
          container: true,
          header: true,
          headingLevel: level,
          child: Prose(children, style: sheet.headings[level - 1]),
        );
      case 'p':
        return Prose(children, style: style);
      // HTML that the app's words make links in.
      case 'html':
        return Prose(children, style: style, literal: true);
      // The rows of a table too large to lay out.
      case 'lines':
        return Prose(
          [
            for (final (i, line) in children.indexed) ...[
              if (i > 0) md.Text('\n'),
              ...(line as md.Element).children!,
            ],
          ],
          style: style,
          literal: true,
        );
      case 'pre':
        final code = node.textContent;
        final language = children.firstOrNull;
        final named = language is md.Element
            ? language.attributes['class']?.replaceFirst('language-', '')
            : null;
        final more = node.attributes['data-metadata'];
        return _Code(
          code.endsWith('\n') ? code.substring(0, code.length - 1) : code,
          info: named == null || more == null ? named : '$named $more',
          path: path,
        );
      case 'blockquote':
        Widget inner = column(
          blocks(
            children,
            style.copyWith(color: sheet.look.muted),
            path,
            depth: depth + 1,
            lists: lists,
          ),
          sheet.gap,
        );
        // A stretch that goes on with the one above: the space between them is within the quote.
        if (node.attributes['data-joined'] case final joined?) {
          inner = Padding(
            padding: EdgeInsets.only(
              top: Above.values.byName(joined).space(sheet.gap),
            ),
            child: inner,
          );
        }
        if (depth >= _deepest) return inner;
        return Quoted(
          bar: sheet.look.border,
          least: _least(style),
          child: inner,
        );
      case 'ul' || 'ol':
        return list(node, style, path, depth: depth, lists: lists);
      case 'table':
        return table(node, style, path);
      case 'hr':
        return Divider(height: 1, thickness: 1, color: sheet.look.border);
      case 'section':
        final smaller = style.copyWith(fontSize: (style.fontSize ?? 14) * .9);
        return column([
          if (node.attributes['data-joined'] == null)
            Divider(height: 1, thickness: 1, color: sheet.look.border),
          for (final child in children)
            block(child, smaller, path, depth: depth, lists: lists),
        ], sheet.gap);
      default:
        return Prose([node], style: style);
    }
  }

  /// The blocks among [nodes], the words between them as paragraphs. In a list's item ([item]) words are words; elsewhere
  /// words with no paragraph of their own are HTML.
  List<Widget> blocks(
    List<md.Node> nodes,
    TextStyle style,
    String path, {
    required int depth,
    required int lists,
    bool item = false,
  }) {
    final built = <Widget>[];
    var words = <md.Node>[];
    void flush() {
      if (words.isEmpty) return;
      if (words.any(
        (node) => node is md.Element || node.textContent.trim().isNotEmpty,
      )) {
        built.add(
          !item && words.length == 1 && words.single is! md.Element
              ? block(words.single, style, path)
              : Prose(words, style: style),
        );
      }
      words = [];
    }

    for (final node in nodes) {
      if (node is md.Element && blockTags.contains(node.tag)) {
        flush();
        built.add(
          block(
            node,
            style,
            '$path.${built.length}',
            depth: depth,
            lists: lists,
          ),
        );
      } else {
        words.add(node);
      }
    }
    flush();
    return built;
  }

  static Widget column(List<Widget> children, double gap) => Column(
    mainAxisSize: MainAxisSize.min,
    crossAxisAlignment: CrossAxisAlignment.start,
    children: [
      for (final (i, child) in children.indexed)
        if (i == 0)
          child
        else
          Padding(
            padding: EdgeInsets.only(top: gap),
            child: child,
          ),
    ],
  );

  /// The room words are left at least where a marker or a bar would take it.
  double _least(TextStyle style) =>
      MediaQuery.textScalerOf(context).scale(style.fontSize ?? sheet.size) *
      roomForWords;

  Widget list(
    md.Element node,
    TextStyle style,
    String path, {
    required int depth,
    required int lists,
  }) {
    final items = [
      for (final child in node.children ?? const <md.Node>[])
        if (child is md.Element) child,
    ];
    final ordered = node.tag == 'ol';
    final start = int.tryParse(node.attributes['start'] ?? '') ?? 1;
    // A stretch of a long list carries what is known of the whole of it.
    final loose = switch (node.attributes['data-loose']) {
      null => items.any(isLoose),
      final said => said == '1',
    };
    final digits =
        int.tryParse(node.attributes['data-digits'] ?? '') ??
        '${start + items.length - 1}'.length;
    final size = style.fontSize ?? sheet.size;
    // Wide enough for the longest number, so that the items line up.
    final wide = ordered
        ? MediaQuery.textScalerOf(context).scale(size) * .62 * digits +
              size * .9
        : size * 1.6;
    return Semantics(
      container: true,
      explicitChildNodes: true,
      role: SemanticsRole.list,
      child: column([
        for (final (i, item) in items.indexed)
          _item(
            item,
            style,
            '$path.$i',
            marker: item.attributes['data-continued'] != null
                ? null
                : ordered
                ? '${item.attributes['data-number'] ?? start + i}.'
                : const ['•', '–', '·'][lists.clamp(0, 2)],
            ordered: ordered,
            wide: wide,
            depth: depth,
            lists: lists,
          ),
      ], loose ? sheet.gap : sheet.gap / 4),
    );
  }

  /// An item of a list; with no [marker], one that goes on with the item above.
  Widget _item(
    md.Element item,
    TextStyle style,
    String path, {
    required String? marker,
    required bool ordered,
    required double wide,
    required int depth,
    required int lists,
  }) {
    final children = item.children ?? const <md.Node>[];
    bool? done;
    if (item.attributes['class'] == 'task-list-item') {
      final first = children.firstOrNull;
      final box = first is md.Element && first.tag == 'p'
          ? first.children?.firstOrNull
          : first;
      if (box is md.Element && box.tag == 'input') {
        done = box.attributes['checked'] != null;
      }
    }
    final size = style.fontSize ?? sheet.size;
    return Semantics(
      container: true,
      explicitChildNodes: true,
      role: SemanticsRole.listItem,
      child: Marked(
        wide: wide,
        least: _least(style),
        stacked: depth >= _deepest,
        marker: marker == null
            ? const SizedBox.shrink()
            : SelectionContainer.disabled(
                child: Align(
                  alignment: AlignmentDirectional.topEnd,
                  widthFactor: 1,
                  heightFactor: 1,
                  child: Padding(
                    padding: const EdgeInsetsDirectional.only(end: 6),
                    child: done != null
                        ? Semantics(
                            container: true,
                            checked: done,
                            enabled: false,
                            child: Icon(
                              done
                                  ? Icons.check_box_outlined
                                  : Icons.check_box_outline_blank,
                              size: MediaQuery.textScalerOf(context)
                                  .scale(size * 1.15),
                              color: sheet.look.muted,
                            ),
                          )
                        : ExcludeSemantics(
                            excluding: !ordered,
                            child: Text(marker, style: style),
                          ),
                  ),
                ),
              ),
        content: column(
          blocks(
            children,
            style,
            path,
            depth: depth + 1,
            lists: lists + 1,
            item: true,
          ),
          sheet.gap,
        ),
      ),
    );
  }

  Widget table(md.Element node, TextStyle style, String path) {
    final rows = tableRows(node);
    final columns = rows.fold(
      0,
      (most, row) => row.$2.length > most ? row.$2.length : most,
    );
    if (columns == 0) return const SizedBox.shrink();
    Widget cell(md.Element? cell, bool head) {
      final Widget words = Padding(
        padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 4),
        child: cell == null
            ? const SizedBox.shrink()
            // Long words in a cell wrap, so that a column is not wider than a screen.
            : ConstrainedBox(
                constraints: const BoxConstraints(maxWidth: 360),
                child: Prose(
                  cell.children ?? const [],
                  style: head
                      ? style.copyWith(fontWeight: FontWeight.w600)
                      : style,
                  align: switch (cell.attributes['align']) {
                    'left' => TextAlign.left,
                    'center' => TextAlign.center,
                    'right' => TextAlign.right,
                    _ => null,
                  },
                ),
              ),
      );
      return head
          ? Semantics(
              container: true,
              role: SemanticsRole.columnHeader,
              child: words,
            )
          : words;
    }

    return _Sideways(
      key: PageStorageKey<(Object, String)>((scope.place, path)),
      radius: BorderRadius.zero,
      child: Table(
        defaultColumnWidth: const IntrinsicColumnWidth(),
        border: TableBorder.all(color: sheet.look.border),
        children: [
          for (final (head, cells) in rows)
            TableRow(
              decoration: head ? BoxDecoration(color: sheet.look.raised) : null,
              children: [
                for (var i = 0; i < columns; i++)
                  cell(cells.elementAtOrNull(i), head),
              ],
            ),
        ],
      ),
    );
  }
}

/// A code block: its text exactly, coloured where the app colours it, scrolled sideways, with a button that copies it.
class _Code extends StatelessWidget {
  const _Code(this.code, {required this.info, required this.path});

  final String code;
  final String? info;
  final String path;

  @override
  Widget build(BuildContext context) {
    final scope = ReaderScope.of(context),
        sheet = Sheet.of(context, scope.style);
    final shown = drawn(code, hidden: scope.showHidden);
    final coloured = scope.code?.call(context, shown, info, sheet.code);
    final radius = BorderRadius.circular(sheet.look.controlRadius);
    final Widget text = _Sideways(
      key: PageStorageKey<(Object, String)>((scope.place, path)),
      radius: radius,
      child: Padding(
        padding: const EdgeInsets.all(12),
        child: Builder(
          builder: (context) {
            final registrar = SelectionContainer.maybeOf(context);
            final Widget words = RichText(
              textDirection: TextDirection.ltr,
              textScaler: MediaQuery.textScalerOf(context),
              softWrap: false,
              selectionRegistrar: registrar,
              selectionColor:
                  DefaultSelectionStyle.of(context).selectionColor ??
                  sheet.look.accent.withValues(alpha: .35),
              text: TextSpan(
                style: sheet.code,
                children: [coloured ?? TextSpan(text: shown)],
              ),
            );
            return registrar == null
                ? words
                : MouseRegion(cursor: SystemMouseCursors.text, child: words);
          },
        ),
      ),
    );
    return _FillWidth(
      child: DecoratedBox(
        decoration: BoxDecoration(
          color: sheet.look.surface,
          border: Border.all(color: sheet.look.border),
          borderRadius: radius,
        ),
        child: scope.copyCode
            ? Stack(
                children: [
                  // The button has a column of its own: it covers no code.
                  Padding(
                    padding: const EdgeInsetsDirectional.only(end: 40),
                    child: Directionality(
                      textDirection: TextDirection.ltr,
                      child: text,
                    ),
                  ),
                  PositionedDirectional(top: 2, end: 2, child: _Copy(shown)),
                ],
              )
            : Directionality(textDirection: TextDirection.ltr, child: text),
      ),
    );
  }
}

/// Copies [text], and says for a moment that it did.
class _Copy extends StatefulWidget {
  const _Copy(this.text);

  final String text;

  @override
  State<_Copy> createState() => _CopyState();
}

class _CopyState extends State<_Copy> {
  /// Whether the last copy took, null before one.
  bool? _copied;
  Timer? _back;

  @override
  void dispose() {
    _back?.cancel();
    super.dispose();
  }

  Future<void> _copy() async {
    final copied = await copyText(context, widget.text);
    if (!mounted) return;
    setState(() => _copied = copied);
    _back?.cancel();
    _back = Timer(const Duration(seconds: 2), () {
      if (mounted) setState(() => _copied = null);
    });
  }

  @override
  Widget build(BuildContext context) {
    final words = ShellWords.of(context);
    final look = Sheet.of(context, null).look;
    return SelectionContainer.disabled(
      child: FocusRing(
        radius: BorderRadius.circular(look.controlRadius),
        child: IconButton(
          tooltip: switch (_copied) {
            true => words.copied,
            false => words.copyRefused,
            null => words.markdownCopyCode,
          },
          iconSize: 18,
          visualDensity: VisualDensity.compact,
          color: look.muted,
          icon: Icon(switch (_copied) {
            true => Icons.check,
            false => Icons.error_outline,
            null => Icons.copy,
          }),
          onPressed: () => unawaited(_copy()),
        ),
      ),
    );
  }
}

/// A block wider than its place, scrolled sideways. While it is wider it is a focus stop, and left and right scroll it.
class _Sideways extends StatefulWidget {
  const _Sideways({super.key, required this.radius, required this.child});

  final BorderRadius radius;
  final Widget child;

  @override
  State<_Sideways> createState() => _SidewaysState();
}

class _SidewaysState extends State<_Sideways> {
  final _controller = ScrollController();
  final _node = FocusNode(debugLabel: 'markdown sideways');
  bool _wider = false, _focused = false;

  // Keeps the view, where it is scrolled to and what is in it, where its bar comes around it or goes.
  final _view = GlobalKey(debugLabel: 'markdown sideways view');

  @override
  void dispose() {
    _controller.dispose();
    _node.dispose();
    super.dispose();
  }

  bool _measured(ScrollMetricsNotification told) {
    final wider = told.metrics.maxScrollExtent > 0;
    if (wider != _wider && told.depth == 0) {
      // Told while the frame is laid out.
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (mounted) setState(() => _wider = wider);
      });
    }
    return false;
  }

  KeyEventResult _key(FocusNode node, KeyEvent event) {
    final way = switch (event.logicalKey) {
      LogicalKeyboardKey.arrowLeft => -1,
      LogicalKeyboardKey.arrowRight => 1,
      _ => 0,
    };
    if (way == 0 || event is KeyUpEvent || !node.hasPrimaryFocus) {
      return KeyEventResult.ignored;
    }
    final position = _controller.position;
    // The view runs the way of the direction around it.
    final onward = position.axisDirection == AxisDirection.right ? way : -way;
    final to = (position.pixels + onward * position.viewportDimension / 3)
        .clamp(position.minScrollExtent, position.maxScrollExtent);
    if (to == position.pixels) return KeyEventResult.ignored;
    position.jumpTo(to);
    return KeyEventResult.handled;
  }

  @override
  Widget build(BuildContext context) {
    final Widget view = SingleChildScrollView(
      key: _view,
      controller: _controller,
      scrollDirection: Axis.horizontal,
      child: widget.child,
    );
    return FocusRing(
      radius: widget.radius,
      shown: _focused,
      child: Focus(
        focusNode: _node,
        canRequestFocus: _wider,
        skipTraversal: !_wider,
        onKeyEvent: _key,
        onFocusChange: (_) {
          if (mounted) setState(() => _focused = _node.hasPrimaryFocus);
        },
        child: NotificationListener<ScrollMetricsNotification>(
          onNotification: _measured,
          // A bar makes two layers, which every frame pays for: there is one only where there is something to scroll.
          child: _wider
              ? Scrollbar(controller: _controller, child: view)
              : view,
        ),
      ),
    );
  }
}

/// As wide as there is room for, where the room has a width.
class _FillWidth extends SingleChildRenderObjectWidget {
  const _FillWidth({required super.child});

  @override
  RenderObject createRenderObject(BuildContext context) => _RenderFillWidth();
}

class _RenderFillWidth extends RenderProxyBox {
  @override
  void performLayout() {
    final within = constraints.hasBoundedWidth
        ? constraints.tighten(width: constraints.maxWidth)
        : constraints;
    child!.layout(within, parentUsesSize: true);
    size = child!.size;
  }

  @override
  Size computeDryLayout(BoxConstraints constraints) => child!.getDryLayout(
    constraints.hasBoundedWidth
        ? constraints.tighten(width: constraints.maxWidth)
        : constraints,
  );
}
