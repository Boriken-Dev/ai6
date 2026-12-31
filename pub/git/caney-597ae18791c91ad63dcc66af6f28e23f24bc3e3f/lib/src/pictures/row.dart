// Thumbnails of the pictures a person added and has not sent.
import 'dart:math' as math;

import 'package:caney_core/text.dart';
import 'package:flutter/rendering.dart' show OrdinalSortKey;
import 'package:material_ui/material_ui.dart';

import '../../look.dart';
import '../shell/focus_ring.dart';
import '../shell/shell_words.dart';
import '../shell/tool_button.dart';
import 'fit.dart';
import 'large.dart';
import 'limits.dart';
import 'picture.dart';

/// A thumbnail of each of [pictures], wrapping into lines. A press on one shows it large over the page, with zoom and
/// pan; with [onRemove] each has a control at its end corner that asks to take it away. Nothing for no pictures.
class PictureRow extends StatefulWidget {
  const PictureRow({
    super.key,
    required this.pictures,
    this.onRemove,
    this.size = 64,
    this.limits = const PictureLimits(),
  }) : assert(size >= 40);

  /// Each with the name a screen reader says. Keep a picture's list of bytes the same from one build to the next.
  final List<NamedPicture> pictures;

  /// Told the place in [pictures] of the one to take away. Null: they are only shown.
  final ValueChanged<int>? onRemove;

  /// The side of a thumbnail in logical pixels, 40 at least.
  final double size;

  final PictureLimits limits;

  @override
  State<PictureRow> createState() => _PictureRowState();
}

/// A picture's place among others of the same bytes, which may be there twice.
typedef _Id = (int, int);

class _PictureRowState extends State<PictureRow> {
  /// By picture: the thumbnail's and its control's.
  var _nodes = <_Id, (FocusNode, FocusNode)>{};

  /// The place whose control was pressed from the keys, and how many pictures there were then.
  (int, int)? _taken;

  @override
  void dispose() {
    for (final (show, remove) in _nodes.values) {
      show.dispose();
      remove.dispose();
    }
    super.dispose();
  }

  void _remove(int at, FocusNode control) {
    // A pointer leaves the keyboard where it was.
    _taken = control.hasFocus ? (at, widget.pictures.length) : null;
    widget.onRemove!(at);
  }

  /// The nodes of [ids], in their order: those of a picture gone are let go once its widgets are.
  List<(FocusNode, FocusNode)> _nodesOf(List<_Id> ids) {
    final old = _nodes;
    _nodes = {
      for (final id in ids)
        id:
            old.remove(id) ??
            (
              FocusNode(debugLabel: 'picture thumbnail'),
              FocusNode(debugLabel: 'picture remove'),
            ),
    };
    if (old.isNotEmpty) {
      WidgetsBinding.instance.addPostFrameCallback((_) {
        for (final (show, remove) in old.values) {
          show.dispose();
          remove.dispose();
        }
      });
    }
    return [for (final id in ids) _nodes[id]!];
  }

  /// The keyboard goes to the picture that took the removed one's place, or to the last.
  void _follow(List<(FocusNode, FocusNode)> nodes) {
    final taken = _taken;
    if (taken == null || widget.pictures.length >= taken.$2) return;
    _taken = null;
    if (nodes.isEmpty) return;
    final (to, _) = nodes[math.min(taken.$1, nodes.length - 1)];
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted) to.requestFocus();
    });
  }

  @override
  Widget build(BuildContext context) {
    final seen = <int, int>{};
    final ids = [
      for (final picture in widget.pictures)
        (
          identityHashCode(picture.bytes),
          seen.update(
            identityHashCode(picture.bytes),
            (n) => n + 1,
            ifAbsent: () => 0,
          ),
        ),
    ];
    final nodes = _nodesOf(ids);
    _follow(nodes);
    if (nodes.isEmpty) return const SizedBox.shrink();
    return Wrap(
      spacing: 8,
      runSpacing: 8,
      children: [
        for (final (at, picture) in widget.pictures.indexed)
          _Thumbnail(
            key: ValueKey(ids[at]),
            picture: picture,
            size: widget.size,
            limits: widget.limits,
            show: nodes[at].$1,
            remove: nodes[at].$2,
            onRemove: widget.onRemove == null
                ? null
                : () => _remove(at, nodes[at].$2),
          ),
      ],
    );
  }
}

class _Thumbnail extends StatelessWidget {
  const _Thumbnail({
    super.key,
    required this.picture,
    required this.size,
    required this.limits,
    required this.show,
    required this.remove,
    required this.onRemove,
  });

  final NamedPicture picture;
  final double size;
  final PictureLimits limits;
  final FocusNode show, remove;
  final VoidCallback? onRemove;

  @override
  Widget build(BuildContext context) {
    final look = LookTokens.of(context);
    final words = ShellWords.of(context);
    final name = oneLine(picture.name, keepEnd: true);
    final radius = BorderRadius.circular(look.controlRadius);
    final thumbnail = FocusRing(
      radius: radius,
      child: Tooltip(
        message: name,
        excludeFromSemantics: true,
        child: MergeSemantics(
          child: Semantics(
            button: true,
            label: words.pictureShow(name),
            child: ClipRRect(
              borderRadius: radius,
              child: Stack(
                fit: StackFit.expand,
                children: [
                  AppPicture.bytes(
                    picture.bytes,
                    fit: BoxFit.cover,
                    limits: limits,
                    animate: false,
                  ),
                  // Over the picture, so that its press and hover are seen.
                  Material(
                    type: MaterialType.transparency,
                    child: InkWell(
                      focusNode: show,
                      onTap: () => showPictureLarge(context, picture, limits),
                    ),
                  ),
                ],
              ),
            ),
          ),
        ),
      ),
    );
    final onRemove = this.onRemove;
    if (onRemove == null) {
      return SizedBox.square(dimension: size, child: thumbnail);
    }
    // The control's middle is on the picture's corner, outside what is pressed to see it, so that arrows reach both.
    final control = ToolButton.sizeOf(context);
    return SizedBox.square(
      dimension: size + control / 2,
      child: Semantics(
        container: true,
        explicitChildNodes: true,
        child: FocusTraversalGroup(
          policy: OrderedTraversalPolicy(),
          child: Stack(
            children: [
              PositionedDirectional(
                start: 0,
                bottom: 0,
                width: size,
                height: size,
                child: Semantics(
                  sortKey: const OrdinalSortKey(0),
                  child: FocusTraversalOrder(
                    order: const NumericFocusOrder(0),
                    child: thumbnail,
                  ),
                ),
              ),
              PositionedDirectional(
                end: 0,
                top: 0,
                width: control,
                height: control,
                child: Semantics(
                  sortKey: const OrdinalSortKey(1),
                  child: FocusTraversalOrder(
                    order: const NumericFocusOrder(1),
                    child: FocusRing(
                      radius: BorderRadius.circular(control / 2),
                      child: IconButton(
                        focusNode: remove,
                        tooltip: words.pictureRemove(name),
                        onPressed: onRemove,
                        style: ButtonStyle(
                          side: const WidgetStatePropertyAll(BorderSide.none),
                          fixedSize: WidgetStatePropertyAll(
                            Size.square(control),
                          ),
                          minimumSize: WidgetStatePropertyAll(
                            Size.square(control),
                          ),
                          padding: const WidgetStatePropertyAll(
                            EdgeInsets.zero,
                          ),
                          visualDensity: VisualDensity.standard,
                          tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                        ),
                        icon: DecoratedBox(
                          decoration: BoxDecoration(
                            shape: BoxShape.circle,
                            color: look.raised,
                            border: Border.all(color: look.border),
                          ),
                          child: Padding(
                            padding: const EdgeInsets.all(3),
                            child: Icon(
                              Icons.close,
                              size: 14,
                              color: look.text,
                            ),
                          ),
                        ),
                      ),
                    ),
                  ),
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }
}
