import 'dart:math' as math;

import 'package:flutter/gestures.dart' show DragStartBehavior;
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../settings/oo_config.dart' show ChatSettings;
import '../theme/oo_theme.dart';
import 'chat_layout.dart';

/// The width of the strip along each edge that resizes the floating chat.
const double floatingEdge = 6;

/// The floating chat's rectangle after its edges were dragged by [delta], inside [area]: the
/// size stays within the settings' bounds and the window, and the opposite edges stay put.
Rect resizedFloat(
  Rect from,
  Offset delta, {
  required Size area,
  required ChatSettings settings,
  bool left = false,
  bool top = false,
  bool right = false,
  bool bottom = false,
}) {
  double clamp(double value, double low, double high) =>
      value.clamp(low, math.max(low, high)).toDouble();
  final minWidth = math.min(settings.minWidth, area.width);
  final maxWidth = math.min(settings.maxWidth, area.width);
  final minHeight = math.min(settings.minHeight, area.height);
  var l = from.left, t = from.top, r = from.right, b = from.bottom;
  if (left) l = clamp(l + delta.dx, math.max(0, r - maxWidth), r - minWidth);
  if (right) {
    r = clamp(r + delta.dx, l + minWidth, math.min(area.width, l + maxWidth));
  }
  if (top) t = clamp(t + delta.dy, 0, b - minHeight);
  if (bottom) b = clamp(b + delta.dy, t + minHeight, area.height);
  return Rect.fromLTRB(l, t, r, b);
}

ChatFloat _floatOf(Rect rect) => ChatFloat(
  left: rect.left,
  top: rect.top,
  width: rect.width,
  height: rect.height,
);

/// Moneypenny's chat as a panel over the page: moved by its bar, resized by its edges and
/// corners (or with the arrow keys, Shift for the size), docked left or right from the bar.
/// Its place is kept with the person's other settings, and stays inside [area].
class FloatingChat extends StatelessWidget {
  const FloatingChat({
    required this.chat,
    required this.area,
    required this.child,
    super.key,
  });

  final MoneypennyChat chat;

  /// The page's size: the panel never leaves it.
  final Size area;
  final Widget child;

  Rect get _rect => chat.floatPlace.place(area, chat.settings);

  void _move(Offset delta, {bool save = false}) {
    final moved = _rect.shift(delta);
    chat.setFloat(
      _floatOf(
        ChatFloat(
          left: moved.left,
          top: moved.top,
          width: moved.width,
          height: moved.height,
        ).place(area, chat.settings),
      ),
      save: save,
    );
  }

  void _resize(
    Offset delta, {
    bool left = false,
    bool top = false,
    bool right = false,
    bool bottom = false,
    bool save = false,
  }) => chat.setFloat(
    _floatOf(
      resizedFloat(
        _rect,
        delta,
        area: area,
        settings: chat.settings,
        left: left,
        top: top,
        right: right,
        bottom: bottom,
      ),
    ),
    save: save,
  );

  KeyEventResult _key(FocusNode _, KeyEvent event) {
    if (event is! KeyDownEvent && event is! KeyRepeatEvent) {
      return KeyEventResult.ignored;
    }
    final step = chat.settings.widthStep;
    final delta = switch (event.logicalKey) {
      LogicalKeyboardKey.arrowLeft => Offset(-step, 0),
      LogicalKeyboardKey.arrowRight => Offset(step, 0),
      LogicalKeyboardKey.arrowUp => Offset(0, -step),
      LogicalKeyboardKey.arrowDown => Offset(0, step),
      _ => null,
    };
    if (delta == null) return KeyEventResult.ignored;
    if (HardwareKeyboard.instance.isShiftPressed) {
      _resize(delta, right: true, bottom: true, save: true);
    } else {
      _move(delta, save: true);
    }
    return KeyEventResult.handled;
  }

  Widget _edge(
    Rect rect, {
    required Rect strip,
    required MouseCursor cursor,
    bool left = false,
    bool top = false,
    bool right = false,
    bool bottom = false,
  }) => Positioned.fromRect(
    rect: strip.shift(rect.topLeft),
    child: MouseRegion(
      cursor: cursor,
      child: GestureDetector(
        behavior: HitTestBehavior.opaque,
        dragStartBehavior: DragStartBehavior.down,
        onPanUpdate: (details) => _resize(
          details.delta,
          left: left,
          top: top,
          right: right,
          bottom: bottom,
        ),
        onPanEnd: (_) => chat.setFloat(chat.floatPlace),
        child: const SizedBox.expand(),
      ),
    ),
  );

  @override
  Widget build(BuildContext context) {
    final rect = _rect;
    final tokens = OoTokens.of(context);
    const e = floatingEdge;
    final w = rect.width, h = rect.height;
    return Stack(
      children: [
        Positioned.fromRect(
          key: const ValueKey('chat-floating'),
          rect: rect,
          child: Material(
            elevation: 12,
            color: tokens.surface,
            shape: RoundedRectangleBorder(
              side: BorderSide(color: tokens.border),
              borderRadius: BorderRadius.circular(8),
            ),
            clipBehavior: Clip.antiAlias,
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                _MoveBar(
                  chat: chat,
                  onMove: (delta) => _move(delta),
                  onMoved: () => chat.setFloat(chat.floatPlace),
                  onKey: _key,
                ),
                Expanded(child: child),
              ],
            ),
          ),
        ),
        // Edges and corners, over the panel's own rim.
        _edge(
          rect,
          strip: Rect.fromLTWH(0, e, e, h - 2 * e),
          cursor: SystemMouseCursors.resizeLeftRight,
          left: true,
        ),
        _edge(
          rect,
          strip: Rect.fromLTWH(w - e, e, e, h - 2 * e),
          cursor: SystemMouseCursors.resizeLeftRight,
          right: true,
        ),
        _edge(
          rect,
          strip: Rect.fromLTWH(e, 0, w - 2 * e, e),
          cursor: SystemMouseCursors.resizeUpDown,
          top: true,
        ),
        _edge(
          rect,
          strip: Rect.fromLTWH(e, h - e, w - 2 * e, e),
          cursor: SystemMouseCursors.resizeUpDown,
          bottom: true,
        ),
        _edge(
          rect,
          strip: Rect.fromLTWH(0, 0, e * 2, e * 2),
          cursor: SystemMouseCursors.resizeUpLeftDownRight,
          left: true,
          top: true,
        ),
        _edge(
          rect,
          strip: Rect.fromLTWH(w - e * 2, 0, e * 2, e * 2),
          cursor: SystemMouseCursors.resizeUpRightDownLeft,
          right: true,
          top: true,
        ),
        _edge(
          rect,
          strip: Rect.fromLTWH(0, h - e * 2, e * 2, e * 2),
          cursor: SystemMouseCursors.resizeUpRightDownLeft,
          left: true,
          bottom: true,
        ),
        _edge(
          rect,
          strip: Rect.fromLTWH(w - e * 2, h - e * 2, e * 2, e * 2),
          cursor: SystemMouseCursors.resizeUpLeftDownRight,
          right: true,
          bottom: true,
        ),
      ],
    );
  }
}

/// The floating chat's bar: dragged to move it, with the buttons that dock it.
class _MoveBar extends StatelessWidget {
  const _MoveBar({
    required this.chat,
    required this.onMove,
    required this.onMoved,
    required this.onKey,
  });

  final MoneypennyChat chat;
  final void Function(Offset delta) onMove;
  final VoidCallback onMoved;
  final KeyEventResult Function(FocusNode, KeyEvent) onKey;

  @override
  Widget build(BuildContext context) {
    final tokens = OoTokens.of(context);
    IconButton button(String tooltip, IconData icon, VoidCallback onPressed) =>
        IconButton(
          tooltip: tooltip,
          visualDensity: VisualDensity.compact,
          iconSize: 18,
          onPressed: onPressed,
          icon: Icon(icon),
        );
    return Material(
      color: tokens.raised,
      child: Row(
        children: [
          Expanded(
            child: Semantics(
              label: 'Move Moneypenny',
              hint: 'Arrow keys move it, Shift with them resizes it',
              child: Focus(
                onKeyEvent: onKey,
                child: MouseRegion(
                  cursor: SystemMouseCursors.move,
                  child: GestureDetector(
                    behavior: HitTestBehavior.opaque,
                    dragStartBehavior: DragStartBehavior.down,
                    onPanUpdate: (details) => onMove(details.delta),
                    onPanEnd: (_) => onMoved(),
                    child: const SizedBox(
                      height: 32,
                      child: Center(child: Icon(Icons.drag_handle, size: 18)),
                    ),
                  ),
                ),
              ),
            ),
          ),
          button(
            'Dock on the left',
            Icons.align_horizontal_left,
            () => chat.dock(to: ChatSide.left),
          ),
          button(
            'Dock on the right',
            Icons.align_horizontal_right,
            () => chat.dock(to: ChatSide.right),
          ),
        ],
      ),
    );
  }
}
