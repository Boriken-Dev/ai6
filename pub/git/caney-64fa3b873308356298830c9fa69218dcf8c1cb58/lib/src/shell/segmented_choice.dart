import 'dart:math' as math;

import 'package:material_ui/material_ui.dart';

import '../../look.dart';
import 'enters_chosen.dart';
import 'focus_mark.dart';
import 'focus_ring.dart';
import 'menu_back.dart';
import 'shell_look.dart';
import 'tool_button.dart' show compactnessOf;

/// One of the choices of a [SegmentedChoice].
class SegmentOption<T> {
  const SegmentOption({
    required this.value,
    required this.label,
    this.icon,
    this.tooltip,
    this.enabled = true,
  });

  final T value;
  final String label;
  final IconData? icon;

  /// More than the label says, or why it is not [enabled].
  final String? tooltip;
  final bool enabled;
}

/// One choice out of a few that all stay in view, and a button with a menu of the same where they do
/// not fit beside each other.
///
/// The room is the width its parent allows. It has no intrinsic size, as a `LayoutBuilder` has none:
/// inside an `IntrinsicWidth` give it a width.
class SegmentedChoice<T> extends StatelessWidget {
  const SegmentedChoice({
    super.key,
    required this.label,
    required this.options,
    required this.selected,
    required this.onChanged,
    this.compact = false,
  });

  /// What is being chosen, for a screen reader ("Show", "Format").
  final String label;
  final List<SegmentOption<T>> options;

  /// The value chosen; one that no option has leaves all of them not chosen.
  final T? selected;

  /// Told a value other than [selected]; null turns the whole choice off.
  final ValueChanged<T>? onChanged;

  /// Lower, for a row of tools; a finger wants the other.
  final bool compact;

  static const double _padding = 12, _icon = 18, _gap = 8;

  void _choose(T value) {
    if (value != selected) onChanged?.call(value);
  }

  TextStyle _style(BuildContext context, {required bool chosen}) =>
      (Theme.of(context).textTheme.labelLarge ?? const TextStyle()).copyWith(
        fontWeight: chosen ? FontWeight.w700 : FontWeight.w400,
      );

  /// The width all the segments need: each is as wide as the widest, whichever is the bold one.
  double _needed(BuildContext context) {
    final scaler = MediaQuery.textScalerOf(context);
    var widest = 48.0;
    for (final option in options) {
      final text = TextPainter(
        text: TextSpan(
          text: option.label,
          style: DefaultTextStyle.of(context).style
              .merge(_style(context, chosen: true)),
        ),
        textDirection: Directionality.of(context),
        textScaler: scaler,
        maxLines: 1,
      )..layout();
      widest = math.max(
        widest,
        text.width.ceilToDouble() +
            2 * _padding +
            (option.icon == null ? 0 : _icon + _gap),
      );
      text.dispose();
    }
    return widest * options.length + 2;
  }

  @override
  Widget build(BuildContext context) =>
      SelectionContainer.disabled(child: _built(context));

  Widget _built(BuildContext context) => LayoutBuilder(
    builder: (context, box) => Semantics(
      container: true,
      explicitChildNodes: true,
      label: label,
      child: _needed(context) <= box.maxWidth
          ? _segments(context)
          : _menu(context),
    ),
  );

  /// Each step takes 4 of a button's height of 40: a compact one is 28 high for a pointer and 32 for a finger.
  VisualDensity? _density(BuildContext context) => compact
      ? VisualDensity(horizontal: -2, vertical: -2 - compactnessOf(context))
      : null;

  // Black or white, whichever reads on a focus colour of the look's own: they are even at a luminance of 0.179.
  static Color _onFocus(LookTokens look) => look.focus == look.accent
      ? look.onAccent
      : look.focus.computeLuminance() > 0.179
      ? const Color(0xFF000000)
      : const Color(0xFFFFFFFF);

  Widget _segments(BuildContext context) {
    final look = ShellLook.of(context);
    final has = options.any((each) => each.value == selected);
    // One option takes no ring of its own from Flutter: the one with the focus is filled.
    bool focused(Set<WidgetState> states) =>
        focusMarked && states.contains(WidgetState.focused);
    final segments = SegmentedButton<T>(
      showSelectedIcon: false,
      emptySelectionAllowed: !has,
      style: ButtonStyle(
        visualDensity: _density(context),
        tapTargetSize: compact ? MaterialTapTargetSize.shrinkWrap : null,
        padding: const WidgetStatePropertyAll(
          EdgeInsets.symmetric(horizontal: _padding),
        ),
        iconSize: const WidgetStatePropertyAll(_icon),
        // One outline, also around an option that is off.
        side: WidgetStatePropertyAll(
          BorderSide(
            color: onChanged == null
                ? LookTokens.of(context).border
                : Theme.of(context).colorScheme.outline,
          ),
        ),
        textStyle: WidgetStateProperty.resolveWith(
          (states) =>
              _style(context, chosen: states.contains(WidgetState.selected)),
        ),
        backgroundColor: WidgetStateProperty.resolveWith(
          (states) => focused(states)
              ? LookTokens.of(context).focus
              : states.contains(WidgetState.selected)
              ? look.selected
              : null,
        ),
        foregroundColor: WidgetStateProperty.resolveWith(
          (states) => focused(states)
              ? _onFocus(LookTokens.of(context))
              : states.contains(WidgetState.selected) &&
                    !states.contains(WidgetState.disabled)
              ? look.onSelected
              : null,
        ),
        // Null: the theme's own.
        iconColor: WidgetStateProperty.resolveWith(
          (states) => focused(states) ? _onFocus(LookTokens.of(context)) : null,
        ),
      ),
      segments: [
        for (final each in options)
          _Segment(
            value: each.value,
            label: _SaysFocus(
              child: Chosen(
                each.value == selected,
                child: Text(each.label, maxLines: 1, softWrap: false),
              ),
            ),
            icon: each.icon == null ? null : Icon(each.icon),
            tooltip: each.tooltip,
            enabled: each.enabled,
          ),
      ],
      selected: {if (has) selected as T},
      onSelectionChanged: onChanged == null
          ? null
          : (chosen) {
              if (chosen.isNotEmpty) _choose(chosen.first);
            },
    );
    return EntersChosen(child: segments);
  }

  Widget _menu(BuildContext context) {
    final chosen = options.where((each) => each.value == selected).firstOrNull;
    return BackMenuAnchor(
      menuChildren: [
        for (final each in options)
          _tipped(
            each.tooltip,
            RadioMenuButton<T>(
              style: ButtonStyle(side: ringSide(context)),
              value: each.value,
              groupValue: selected,
              onChanged: onChanged == null || !each.enabled
                  ? null
                  : (_) => _choose(each.value),
              child: Text(each.label),
            ),
          ),
      ],
      builder: (context, menu, _) => OutlinedButton(
        style:
            OutlinedButton.styleFrom(
              visualDensity: _density(context),
              tapTargetSize: compact ? MaterialTapTargetSize.shrinkWrap : null,
              padding: const EdgeInsets.symmetric(horizontal: _padding),
              textStyle: _style(context, chosen: true),
              foregroundColor: LookTokens.of(context).text,
            ).copyWith(
              side: ringSide(
                context,
                themed: Theme.of(context).outlinedButtonTheme.style,
              ),
            ),
        onPressed: onChanged == null
            ? null
            : () => menu.isOpen ? menu.close() : menu.open(),
        child: Row(
          mainAxisSize: MainAxisSize.min,
          children: [
            Flexible(
              child: Text(
                chosen?.label ?? label,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
              ),
            ),
            const Icon(Icons.arrow_drop_down, size: _icon),
          ],
        ),
      ),
    );
  }

  static Widget _tipped(String? tip, Widget child) =>
      tip == null ? child : Tooltip(message: tip, child: child);
}

/// Equal by its value: `SegmentedButton` keeps a segment's states by its object, and so a build keeps them, the focus
/// among them.
class _Segment<T> extends ButtonSegment<T> {
  const _Segment({
    required super.value,
    super.label,
    super.icon,
    super.tooltip,
    super.enabled,
  });

  @override
  bool operator ==(Object other) =>
      other is _Segment<T> && other.value == value;

  @override
  int get hashCode => value.hashCode;
}

/// Tells the states of the segment around it whether that has the focus: they do not learn it by themselves where a
/// build gave them to another segment, as one that changes the options' places does. It finds them by how
/// `SegmentedButton` builds a segment, which a newer Flutter may change: `test/shell/focus_mark_test.dart`,
/// "when its options change places", fails then.
class _SaysFocus extends StatelessWidget {
  const _SaysFocus({required this.child});

  final Widget child;

  @override
  Widget build(BuildContext context) {
    final node = Focus.of(context);
    final states = context
        .findAncestorWidgetOfExactType<TextButton>()
        ?.statesController;
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (context.mounted) {
        states?.update(WidgetState.focused, node.hasPrimaryFocus);
      }
    });
    return child;
  }
}
