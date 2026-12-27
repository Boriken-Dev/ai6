import 'dart:math' as math;

import 'package:material_ui/material_ui.dart';

import '../../look.dart';
import 'menu_back.dart';
import 'reach.dart';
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
  Widget build(BuildContext context) => LayoutBuilder(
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

  Widget _segments(BuildContext context) {
    final look = ShellLook.of(context);
    final has = options.any((each) => each.value == selected);
    // One option takes no ring of its own from Flutter: from across a room it is filled.
    final far = byArrows(context);
    bool focused(Set<WidgetState> states) =>
        far && states.contains(WidgetState.focused);
    return SegmentedButton<T>(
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
              ? LookTokens.of(context).accent
              : states.contains(WidgetState.selected)
              ? look.selected
              : null,
        ),
        foregroundColor: WidgetStateProperty.resolveWith(
          (states) => focused(states)
              ? LookTokens.of(context).onAccent
              : states.contains(WidgetState.selected) &&
                    !states.contains(WidgetState.disabled)
              ? look.onSelected
              : null,
        ),
      ),
      segments: [
        for (final each in options)
          ButtonSegment(
            value: each.value,
            label: Text(each.label, maxLines: 1, softWrap: false),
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
  }

  Widget _menu(BuildContext context) {
    final chosen = options.where((each) => each.value == selected).firstOrNull;
    return BackMenuAnchor(
      menuChildren: [
        for (final each in options)
          _tipped(
            each.tooltip,
            RadioMenuButton<T>(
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
        style: OutlinedButton.styleFrom(
          visualDensity: _density(context),
          tapTargetSize: compact ? MaterialTapTargetSize.shrinkWrap : null,
          padding: const EdgeInsets.symmetric(horizontal: _padding),
          textStyle: _style(context, chosen: true),
          foregroundColor: LookTokens.of(context).text,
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
