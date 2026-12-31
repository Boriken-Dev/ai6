// What the kinds of a FileView share: a view that the keys scroll, and what is said where a bound was reached.
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../look/look_tokens.dart';
import '../shell/empty_state.dart';
import '../shell/focus_ring.dart';
import '../shell/reach.dart';
import '../shell/shell_words.dart';

/// Scrolls [controller] by the arrows, Page Up, Page Down, Home and End while it has the focus.
class ScrollKeys extends StatefulWidget {
  const ScrollKeys({
    super.key,
    required this.controller,
    this.toStart,
    this.toEnd,
    required this.child,
  });

  final ScrollController controller;

  /// What Home and End do, where the ends of the scroll are not those of what is shown.
  final VoidCallback? toStart, toEnd;
  final Widget child;

  @override
  State<ScrollKeys> createState() => _ScrollKeysState();
}

class _ScrollKeysState extends State<ScrollKeys> {
  final _node = FocusNode(debugLabel: 'scrolled by keys');

  @override
  void dispose() {
    _node.dispose();
    super.dispose();
  }

  KeyEventResult _key(FocusNode node, KeyEvent event) {
    if (event is KeyUpEvent ||
        !node.hasPrimaryFocus ||
        !widget.controller.hasClients) {
      return KeyEventResult.ignored;
    }
    final position = widget.controller.position;
    final page = position.viewportDimension;
    final key = event.logicalKey;
    final by = switch (key) {
      LogicalKeyboardKey.arrowUp => -page / 4,
      LogicalKeyboardKey.arrowDown => page / 4,
      LogicalKeyboardKey.pageUp => -page * .9,
      LogicalKeyboardKey.pageDown => page * .9,
      _ => null,
    };
    if (by == null) {
      if (key == LogicalKeyboardKey.home) {
        widget.toStart != null
            ? widget.toStart!()
            : widget.controller.jumpTo(position.minScrollExtent);
      } else if (key == LogicalKeyboardKey.end) {
        widget.toEnd != null
            ? widget.toEnd!()
            : widget.controller.jumpTo(position.maxScrollExtent);
      } else {
        return KeyEventResult.ignored;
      }
      return KeyEventResult.handled;
    }
    final to = (position.pixels + by).clamp(
      position.minScrollExtent,
      position.maxScrollExtent,
    );
    // At an end the arrow goes on to what is beside the view.
    if ((to - position.pixels).abs() < .5) return KeyEventResult.ignored;
    widget.controller.jumpTo(to);
    return KeyEventResult.handled;
  }

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: _node,
    builder: (context, child) => FocusRing(
      radius: BorderRadius.zero,
      shown: _node.hasPrimaryFocus && byArrows(context),
      child: child!,
    ),
    child: Focus(
      focusNode: _node,
      autofocus: byArrows(context),
      onKeyEvent: _key,
      child: widget.child,
    ),
  );
}

/// Why a file is not shown as [format], with the way to its source.
class NotShown extends StatelessWidget {
  const NotShown({super.key, required this.why, required this.onSource});

  final String why;
  final VoidCallback onSource;

  @override
  Widget build(BuildContext context) => EmptyState(
    icon: Icons.article_outlined,
    title: why,
    actions: [
      FilledButton(
        onPressed: onSource,
        child: Text(ShellWords.of(context).viewShowSource),
      ),
    ],
  );
}

/// A line above a view that says a bound was reached, with the way to the source.
class CutNote extends StatelessWidget {
  const CutNote({super.key, required this.what, required this.onSource});

  final String what;
  final VoidCallback onSource;

  @override
  Widget build(BuildContext context) {
    final look = LookTokens.of(context);
    return SelectionContainer.disabled(
      child: ColoredBox(
        color: look.raised,
        child: Padding(
          padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 4),
          child: Wrap(
            spacing: 12,
            crossAxisAlignment: WrapCrossAlignment.center,
            children: [
              Semantics(
                liveRegion: true,
                child: Text(what, style: TextStyle(color: look.muted)),
              ),
              TextButton(
                onPressed: onSource,
                child: Text(ShellWords.of(context).viewShowSource),
              ),
            ],
          ),
        ),
      ),
    );
  }
}
