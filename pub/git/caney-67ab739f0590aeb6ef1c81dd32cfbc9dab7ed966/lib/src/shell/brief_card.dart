import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../../look.dart';
import 'brief_head.dart';
import 'focus_mark.dart';
import 'item_brief.dart';
import 'reach.dart';
import 'tool_button.dart';

/// A card of a list of the app's own which, where its room is narrow, says [brief] and unfolds [child] under it, as a
/// brief row of an `ItemTable` does. With room it is [wide], else [child] and [footer] in a card.
class BriefCard extends StatefulWidget implements ShowsFocusMark {
  const BriefCard({
    super.key,
    required this.id,
    required this.brief,
    required this.child,
    this.footer,
    this.onOpen,
    this.wide,
    this.startsOpen = false,
    this.briefBelow = 600,
  });

  /// Its own among the cards of a page: whether it is unfolded is kept by it.
  final String id;

  final ItemBrief brief;

  /// What unfolds.
  final Widget child;

  /// Buttons under [child]; a text button at their start has its words on the line of [child].
  final Widget? footer;

  /// A press of the card; null unfolds it.
  final VoidCallback? onOpen;

  /// The card where there is room.
  final Widget? wide;

  /// Unfolded when first shown, or when this turns true: the one a link asks for.
  final bool startsOpen;

  /// The width of its own room under which it is brief.
  final double briefBelow;

  @override
  State<BriefCard> createState() => _BriefCardState();
}

class _BriefCardState extends State<BriefCard> {
  late final _node = FocusNode(debugLabel: 'BriefCard', onKeyEvent: _key)
    ..addListener(_focusMoved);
  bool _open = false, _focused = false;

  Object get _slot => ('caney.BriefCard', widget.id);

  @override
  void initState() {
    super.initState();
    _restore();
  }

  @override
  void didUpdateWidget(BriefCard old) {
    super.didUpdateWidget(old);
    if (old.id != widget.id || old.startsOpen != widget.startsOpen) _restore();
  }

  @override
  void dispose() {
    _node.dispose();
    super.dispose();
  }

  /// As the page's storage has it, which outlasts this state: a lazy list drops what is scrolled away.
  void _restore() {
    final kept = PageStorage.maybeOf(context)
        ?.readState(context, identifier: _slot);
    final asks = widget.startsOpen;
    _open = kept is ({bool open, bool asked})
        ? kept.open || (asks && !kept.asked)
        : asks;
    _keep();
  }

  void _keep() => PageStorage.maybeOf(context)?.writeState(context, (
    open: _open,
    asked: widget.startsOpen,
  ), identifier: _slot);

  void _unfold() {
    setState(() => _open = !_open);
    _keep();
  }

  void _press() => (widget.onOpen ?? _unfold)();

  void _focusMoved() {
    final focused = _node.hasPrimaryFocus;
    if (focused != _focused && mounted) setState(() => _focused = focused);
  }

  KeyEventResult _key(FocusNode node, KeyEvent event) {
    // The keys of what is inside are its own.
    if (!node.hasPrimaryFocus || event is KeyUpEvent) {
      return KeyEventResult.ignored;
    }
    if (briefKey(context, event.logicalKey) case final to?) {
      if (to == _open) return KeyEventResult.ignored;
      _unfold();
      return KeyEventResult.handled;
    }
    if (isOk(event.logicalKey) ||
        event.logicalKey == LogicalKeyboardKey.space) {
      if (event is KeyDownEvent) _press();
      return KeyEventResult.handled;
    }
    return KeyEventResult.ignored;
  }

  @override
  Widget build(BuildContext context) => LayoutBuilder(
    builder: (context, constraints) => constraints.maxWidth < widget.briefBelow
        ? _brief(context)
        : widget.wide ?? _whole(context),
  );

  Widget _card(BuildContext context, {required Widget child, bool? focused}) {
    final look = LookTokens.of(context);
    final radius = BorderRadius.circular(look.controlRadius);
    return Material(
      color: look.raised,
      borderRadius: radius,
      child: DecoratedBox(
        position: DecorationPosition.foreground,
        decoration: BoxDecoration(
          borderRadius: radius,
          border: focused == true && focusMarked
              ? Border.all(
                  color: look.focus,
                  width: ShellReach.of(context).ring,
                )
              : Border.all(color: look.border),
        ),
        child: child,
      ),
    );
  }

  Widget _whole(BuildContext context) => Padding(
    padding: const EdgeInsets.symmetric(vertical: 4),
    child: _card(
      context,
      child: Padding(
        padding: const EdgeInsets.only(top: 12),
        child: BriefBody(
          padding: const EdgeInsets.all(12),
          content: [widget.child],
          footer: widget.footer,
        ),
      ),
    ),
  );

  Widget _brief(BuildContext context) {
    final padding = briefPaddingOf(context);
    final head = InkWell(
      onTap: () {
        _node.requestFocus();
        focusPressed();
        _press();
      },
      borderRadius: BorderRadius.circular(LookTokens.of(context).controlRadius),
      canRequestFocus: false,
      excludeFromSemantics: true,
      child: BriefHead(
        brief: widget.brief,
        padding: padding,
        minHeight: 44 - 12 * compactnessOf(context),
        open: _open,
        onUnfold: _unfold,
      ),
    );
    return Padding(
      padding: const EdgeInsets.symmetric(vertical: 3),
      child: Semantics(
        container: true,
        explicitChildNodes: true,
        label: widget.brief.name,
        focusable: true,
        focused: _focused,
        onTap: _press,
        child: _card(
          context,
          focused: _focused,
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            mainAxisSize: MainAxisSize.min,
            children: [
              // Around the head alone: the arrows go from it into what unfolded.
              Focus(focusNode: _node, includeSemantics: false, child: head),
              if (_open)
                BriefBody(
                  padding: padding,
                  content: [widget.child],
                  footer: widget.footer,
                ),
            ],
          ),
        ),
      ),
    );
  }
}
