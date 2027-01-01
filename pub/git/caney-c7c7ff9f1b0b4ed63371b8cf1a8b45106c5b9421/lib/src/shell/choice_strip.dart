import 'dart:async';
import 'dart:math' as math;

import 'package:flutter/foundation.dart' show listEquals;
import 'package:flutter/gestures.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../../look.dart';
import 'arrow_scroll.dart';
import 'enters_chosen.dart';
import 'focus_mark.dart';
import 'focus_ring.dart';
import 'reach.dart';
import 'segmented_choice.dart';
import 'shell_look.dart';
import 'shell_words.dart';
import 'tool_button.dart' show compactnessOf;

/// A line of choices that scrolls sideways when it runs out of room: one of them, or with [ChoiceStrip.several]
/// each on or off by itself.
class ChoiceStrip<T> extends StatefulWidget {
  const ChoiceStrip({
    super.key,
    required this.label,
    required this.options,
    required this.selected,
    required this.onChanged,
  }) : chosen = null,
       onChosen = null;

  const ChoiceStrip.several({
    super.key,
    required this.label,
    required this.options,
    required Set<T> this.chosen,
    required ValueChanged<Set<T>>? onChanged,
  }) : onChosen = onChanged,
       selected = null,
       onChanged = null;

  /// What is being chosen, for a screen reader.
  final String label;

  /// The choices in reading order, with distinct values.
  final List<SegmentOption<T>> options;

  /// The choice to mark: the option of this value, null too. No such option marks none.
  final T? selected;

  /// Called for an enabled choice other than [selected]. Null disables the choices.
  final ValueChanged<T>? onChanged;

  /// Those that are on, of a [ChoiceStrip.several]; null where one is chosen.
  final Set<T>? chosen;

  /// What a press on a [ChoiceStrip.several] gives: [chosen] with that one switched.
  final ValueChanged<Set<T>>? onChosen;

  @override
  State<ChoiceStrip<T>> createState() => _ChoiceStripState<T>();
}

class _ChoiceStripState<T> extends State<ChoiceStrip<T>> {
  final _scroll = ScrollController();

  /// What an option shows, by which its button's focus is found, and the box around that button with its ring.
  final _choices = <T, GlobalKey>{}, _boxes = <T, GlobalKey>{};
  final _order = _OneStop();
  bool _arrows = false, _before = false, _after = false;

  @override
  void initState() {
    super.initState();
    _revealSelected();
  }

  @override
  void didUpdateWidget(ChoiceStrip<T> oldWidget) {
    super.didUpdateWidget(oldWidget);
    final values = widget.options.map((option) => option.value).toSet();
    _choices.removeWhere((value, _) => !values.contains(value));
    _boxes.removeWhere((value, _) => !values.contains(value));
    // A switch of one of several brings nothing into view: the line stays under the pointer.
    if (oldWidget.selected != widget.selected ||
        !listEquals(_shown(oldWidget), _shown(widget))) {
      _revealSelected();
    }
  }

  /// What decides where each option lies.
  static List<Object?> _shown<T>(ChoiceStrip<T> strip) => [
    for (final option in strip.options)
      (option.value, option.label, option.icon),
  ];

  @override
  void dispose() {
    _scroll.dispose();
    super.dispose();
  }

  void _revealSelected() {
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (!mounted) return;
      final chosen = widget.chosen;
      _show(
        chosen == null
            ? widget.selected
            : widget.options
                  .where((option) => chosen.contains(option.value))
                  .firstOrNull
                  ?.value,
      );
    });
  }

  /// Brings the option of [value] into the line, with room for its ring.
  void _show(T? value) {
    final box = _boxes[value]?.currentContext?.findRenderObject();
    if (box == null || !_scroll.hasClients) return;
    for (final policy in const [
      ScrollPositionAlignmentPolicy.keepVisibleAtEnd,
      ScrollPositionAlignmentPolicy.keepVisibleAtStart,
    ]) {
      unawaited(_scroll.position.ensureVisible(box, alignmentPolicy: policy));
    }
  }

  void _measure(ScrollMetrics metrics, double width) {
    final arrows =
        metrics.viewportDimension + metrics.maxScrollExtent > width + .5;
    final before = metrics.extentBefore > .5, after = metrics.extentAfter > .5;
    if (arrows == _arrows && before == _before && after == _after) return;
    if (arrows && !_arrows) _revealSelected();
    setState(() {
      _arrows = arrows;
      _before = before;
      _after = after;
    });
  }

  void _step(bool forward) {
    final at = _scroll.position;
    final delta = at.viewportDimension * (forward ? .8 : -.8);
    final to = (at.pixels + delta).clamp(
      at.minScrollExtent,
      at.maxScrollExtent,
    );
    if (MediaQuery.maybeDisableAnimationsOf(context) ?? false) {
      at.jumpTo(to);
    } else {
      unawaited(
        at.animateTo(
          to,
          duration: const Duration(milliseconds: 160),
          curve: Curves.easeOut,
        ),
      );
    }
  }

  void _wheel(PointerSignalEvent event) {
    if (event is! PointerScrollEvent ||
        event.kind != PointerDeviceKind.mouse ||
        event.scrollDelta.dx != 0 ||
        !_scroll.hasClients) {
      return;
    }
    final at = _scroll.position, dy = event.scrollDelta.dy;
    if (dy > 0 ? at.extentAfter <= 0 : at.extentBefore <= 0) return;
    GestureBinding.instance.pointerSignalResolver.register(
      event,
      (_) => at.pointerScroll(dy),
    );
  }

  KeyEventResult _move(int from, KeyEvent event) {
    final key = event.logicalKey;
    if (event is KeyUpEvent) return KeyEventResult.ignored;
    final isEnd = key == LogicalKeyboardKey.end;
    final isHome = key == LogicalKeyboardKey.home;
    if (!isHome &&
        !isEnd &&
        key != LogicalKeyboardKey.arrowLeft &&
        key != LogicalKeyboardKey.arrowRight) {
      return KeyEventResult.ignored;
    }
    final keys = HardwareKeyboard.instance;
    if (keys.isShiftPressed ||
        keys.isControlPressed ||
        keys.isAltPressed ||
        keys.isMetaPressed) {
      return KeyEventResult.ignored;
    }
    final int start, step;
    if (isHome) {
      start = 0;
      step = 1;
    } else if (isEnd) {
      start = widget.options.length - 1;
      step = -1;
    } else {
      final rtl = Directionality.of(context) == TextDirection.rtl;
      step = (key == LogicalKeyboardKey.arrowRight) != rtl ? 1 : -1;
      start = from + step;
    }
    for (var i = start; i >= 0 && i < widget.options.length; i += step) {
      final at = _choices[widget.options[i].value]?.currentContext;
      final focus = at == null
          ? null
          : Focus.maybeOf(at, createDependency: false);
      if (focus == null || !focus.canRequestFocus || focus.skipTraversal) {
        continue;
      }
      if (i == from) return KeyEventResult.handled;
      focus.requestFocus();
      reveal(focus);
      return KeyEventResult.handled;
    }
    return KeyEventResult.ignored;
  }

  /// 48 high for a finger and a remote, else as a `SegmentedChoice`.
  bool _large(BuildContext context) =>
      byArrows(context) || compactnessOf(context) < .5;

  Widget _arrow(
    BuildContext context, {
    required bool forward,
    required double width,
  }) {
    final rtl = Directionality.of(context) == TextDirection.rtl;
    final words = ShellWords.of(context);
    final look = LookTokens.of(context);
    return SizedBox(
      key: ValueKey(forward),
      width: width,
      child: ExcludeFocusTraversal(
        child: IconButton(
          tooltip: forward ? words.choiceScrollForward : words.choiceScrollBack,
          style: IconButton.styleFrom(
            foregroundColor: look.text,
            padding: EdgeInsets.zero,
            minimumSize: Size(0, _large(context) ? 48 : 40),
            visualDensity: _large(context) ? VisualDensity.standard : null,
          ),
          onPressed: (forward ? _after : _before) ? () => _step(forward) : null,
          icon: Icon(forward != rtl ? Icons.chevron_right : Icons.chevron_left),
        ),
      ),
    );
  }

  /// What a press on [value] does, or null where it cannot be pressed.
  VoidCallback? _press(T value) {
    final set = widget.chosen;
    if (set != null) {
      final change = widget.onChosen;
      if (change == null) return null;
      return () => change(
        set.contains(value) ? ({...set}..remove(value)) : {...set, value},
      );
    }
    final change = widget.onChanged;
    if (change == null) return null;
    return () {
      if (value != widget.selected) change(value);
    };
  }

  Widget _option(BuildContext context, int index) {
    final option = widget.options[index];
    final several = widget.chosen;
    final chosen =
        several?.contains(option.value) ?? option.value == widget.selected;
    final look = LookTokens.of(context), shell = ShellLook.of(context);
    final ring = ShellReach.of(context).ring, large = _large(context);
    final apart = ringSide(context, filled: true);
    final node = Semantics(
      selected: several == null ? chosen : null,
      inMutuallyExclusiveGroup: several == null ? true : null,
      toggled: several == null ? null : chosen,
      value: ShellWords.of(context)
          .choicePosition(index + 1, widget.options.length),
      child: TextButton(
        style:
            TextButton.styleFrom(
              foregroundColor: chosen ? shell.onSelected : look.text,
              // As a `SegmentedChoice`: only the chosen one is filled, so that its wash is told apart.
              backgroundColor: chosen ? shell.selected : Colors.transparent,
              disabledForegroundColor: look.text.withValues(alpha: .38),
              disabledBackgroundColor: chosen
                  ? shell.selected
                  : Colors.transparent,
              minimumSize: Size(48, large ? 48 : 40),
              visualDensity: large ? VisualDensity.standard : null,
              shape: RoundedRectangleBorder(
                borderRadius: BorderRadius.circular(look.controlRadius),
              ),
            ).copyWith(
              side: WidgetStateProperty.resolveWith(
                (states) =>
                    (chosen
                        ? apart.resolve(states)
                        : focusSide(states, look.focus, ring)) ??
                    BorderSide(color: look.border),
              ),
            ),
        onPressed: option.enabled ? _press(option.value) : null,
        child: Chosen(
          chosen,
          child: Row(
            key: _choices.putIfAbsent(option.value, GlobalKey.new),
            mainAxisSize: MainAxisSize.min,
            children: [
              if (option.icon case final icon?) ...[
                Icon(icon, size: 18),
                const SizedBox(width: 8),
              ],
              Text(option.label, maxLines: 1, softWrap: false),
            ],
          ),
        ),
      ),
    );
    return Focus(
      key: ValueKey(option.value),
      canRequestFocus: false,
      skipTraversal: true,
      includeSemantics: false,
      onFocusChange: (has) {
        if (has) _show(option.value);
      },
      onKeyEvent: (_, event) => _move(index, event),
      child: Padding(
        key: _boxes.putIfAbsent(option.value, GlobalKey.new),
        // A ring that stands apart is as far out as twice its width; each has the room, so that nothing moves.
        padding: EdgeInsets.all(2 * ring),
        child: MergeSemantics(
          child: option.tooltip == null
              ? node
              : Tooltip(message: option.tooltip!, child: node),
        ),
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    assert(
      widget.options.map((option) => option.value).toSet().length ==
          widget.options.length,
      'ChoiceStrip options must have distinct values',
    );
    return SelectionContainer.disabled(
      child: Semantics(
        label: widget.label,
        container: true,
        explicitChildNodes: true,
        child: LayoutBuilder(
          builder: (context, bounds) {
            final width = bounds.maxWidth;
            final edge = math.min(48.0, width / 4);
            final gap = math.max(0.0, 8 - 4 * ShellReach.of(context).ring);
            final line = NotificationListener<ScrollMetricsNotification>(
              onNotification: (notice) {
                if (notice.depth == 0) _measure(notice.metrics, width);
                return false;
              },
              child: NotificationListener<ScrollNotification>(
                onNotification: (notice) {
                  if (notice.depth == 0) _measure(notice.metrics, width);
                  return false;
                },
                child: Listener(
                  onPointerSignal: _wheel,
                  child: ScrollConfiguration(
                    behavior: ScrollConfiguration.of(context).copyWith(
                      scrollbars: false,
                      dragDevices: {
                        ...ScrollConfiguration.of(context).dragDevices,
                        PointerDeviceKind.mouse,
                      },
                    ),
                    child: SingleChildScrollView(
                      controller: _scroll,
                      scrollDirection: Axis.horizontal,
                      child: EntersChosen(
                        child: Row(
                          mainAxisSize: MainAxisSize.min,
                          spacing: gap,
                          children: [
                            for (var i = 0; i < widget.options.length; i++)
                              _option(context, i),
                          ],
                        ),
                      ),
                    ),
                  ),
                ),
              ),
            );
            return Row(
              mainAxisSize: MainAxisSize.min,
              children: [
                // A screen reader reaches every option without them.
                if (_arrows)
                  ExcludeSemantics(
                    child: _arrow(context, forward: false, width: edge),
                  ),
                Flexible(
                  key: const ValueKey('choices'),
                  flex: width.isFinite ? 1 : 0,
                  child: FocusTraversalGroup(policy: _order, child: line),
                ),
                if (_arrows)
                  ExcludeSemantics(
                    child: _arrow(context, forward: true, width: edge),
                  ),
              ],
            );
          },
        ),
      ),
    );
  }
}

/// One stop for Tab in a line of choices: the one with the focus, else the chosen one, else the first. Arrows do not
/// ask the order of Tab.
class _OneStop extends ReadingOrderTraversalPolicy {
  @override
  Iterable<FocusNode> sortDescendants(
    Iterable<FocusNode> descendants,
    FocusNode currentNode,
  ) {
    if (descendants.contains(currentNode)) return [currentNode];
    final sorted = super.sortDescendants(descendants, currentNode);
    final chosen = sorted.where(isChosenControl).firstOrNull;
    return [?chosen ?? sorted.firstOrNull];
  }
}
