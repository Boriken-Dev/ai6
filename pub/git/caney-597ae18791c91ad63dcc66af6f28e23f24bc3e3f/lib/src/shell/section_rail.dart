import 'dart:math' as math;

import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../../look.dart';
import 'count_pill.dart';
import 'focus_ring.dart';
import 'reach.dart';
import 'reveal.dart';
import 'section.dart';
import 'shell_look.dart';
import 'shell_words.dart';
import 'tool_button.dart' show compactnessOf;

/// The rail of sections: an icon for each, alone or with its name under it, or an icon and a label, in groups, with entries that
/// sit at the foot and slots the app fills above and below.
///
/// Arrow keys, Home and End move between entries; Tab stops only on the selected one. The entries
/// are in one scrolling column, built together, between [head] and the foot, which stay in place;
/// the rail needs a bounded height.
class SectionRail extends StatefulWidget {
  const SectionRail({
    super.key,
    required this.sections,
    required this.selected,
    required this.onSelect,
    this.labelled = false,
    this.named = false,
    this.head,
    this.foot,
  });

  /// The key of the entry for the section [id].
  static Key entryKey(String id) => ValueKey('section $id');

  final List<AppSection> sections;

  /// The [AppSection.id] shown.
  final String selected;

  /// The person chose the section with this id.
  final ValueChanged<String> onSelect;

  /// Whether labels sit beside the icons ([ShellLook.railWidth] wide) or the icons stand alone
  /// ([ShellLook.iconRailWidth]).
  final bool labelled;

  /// Whether a rail that is not [labelled] has each section's name under its icon
  /// ([ShellLook.namedRailWidth] wide): for sections a person names, which often share an icon.
  final bool named;

  /// Above the entries, and below them (after the entries at the foot): the app's own, such as
  /// an account or an assistant.
  final Widget? head, foot;

  @override
  State<SectionRail> createState() => _SectionRailState();
}

class _SectionRailState extends State<SectionRail> {
  final _scroll = ScrollController();
  final _nodes = <String, FocusNode>{};

  List<AppSection> get _top => [
    for (final s in widget.sections)
      if (!s.atFoot) s,
  ];
  List<AppSection> get _bottom => [
    for (final s in widget.sections)
      if (s.atFoot) s,
  ];
  List<String> get _order => [
    for (final s in [..._top, ..._bottom]) s.id,
  ];

  @override
  void initState() {
    super.initState();
    _syncNodes();
    _reveal();
  }

  @override
  void didUpdateWidget(SectionRail old) {
    super.didUpdateWidget(old);
    _syncNodes();
    if (old.selected != widget.selected ||
        old.labelled != widget.labelled ||
        old.named != widget.named) {
      _reveal();
    }
  }

  @override
  void dispose() {
    for (final node in _nodes.values) {
      node.dispose();
    }
    _scroll.dispose();
    super.dispose();
  }

  void _syncNodes() {
    final ids = _order.toSet();
    for (final id in _nodes.keys.where((id) => !ids.contains(id)).toList()) {
      _nodes.remove(id)!.dispose();
    }
    for (final id in ids) {
      _nodes.putIfAbsent(id, () => FocusNode(debugLabel: 'section $id'));
    }
    for (final MapEntry(:key, :value) in _nodes.entries) {
      value.skipTraversal = key != widget.selected;
    }
    if (!_nodes.containsKey(widget.selected) && _nodes.isNotEmpty) {
      _nodes[_order.first]!.skipTraversal = false;
    }
  }

  void _reveal() => WidgetsBinding.instance.addPostFrameCallback((_) {
    if (mounted) _show(widget.selected);
  });

  double? _height;

  /// A window turned or made lower may leave the selected entry outside what shows.
  bool _measured(ScrollMetricsNotification told) {
    final height = told.metrics.viewportDimension;
    if (_height != null && height != _height) _reveal();
    _height = height;
    return false;
  }

  /// Brings the entry [id] into view; one at the foot always is.
  void _show(String id) {
    final top = _top;
    final at = top.indexWhere((section) => section.id == id);
    if (at < 0) return;
    revealRow(
      _scroll,
      _nodes[id]?.context,
      first: at == 0,
      last: at == top.length - 1,
    );
  }

  KeyEventResult _key(FocusNode _, KeyEvent event) {
    if (event is KeyUpEvent) return KeyEventResult.ignored;
    final order = _order;
    final at = order.indexWhere((id) => _nodes[id]!.hasPrimaryFocus);
    if (at < 0) return KeyEventResult.ignored;
    final key = event.logicalKey;
    final to = key == LogicalKeyboardKey.arrowDown
        ? math.min(at + 1, order.length - 1)
        : key == LogicalKeyboardKey.arrowUp
        ? math.max(at - 1, 0)
        : key == LogicalKeyboardKey.home
        ? 0
        : key == LogicalKeyboardKey.end
        ? order.length - 1
        : null;
    if (to == null) return KeyEventResult.ignored;
    // Past an end is the rail's foot, or a bar.
    if (to == at && event is KeyDownEvent && byArrows(context)) {
      return KeyEventResult.ignored;
    }
    _nodes[order[to]]!.requestFocus();
    _show(order[to]);
    return KeyEventResult.handled;
  }

  Widget _entry(AppSection section) => _Entry(
    section: section,
    selected: section.id == widget.selected,
    labelled: widget.labelled,
    named: widget.named,
    node: _nodes[section.id]!,
    onTap: () => widget.onSelect(section.id),
  );

  List<Widget> _topEntries(BuildContext context) {
    final tokens = LookTokens.of(context);
    final out = <Widget>[];
    SectionGroup? previous;
    for (final (index, section) in _top.indexed) {
      final group = section.group;
      if (group != null && group != previous) {
        out.add(
          widget.labelled
              ? _Heading(group.label)
              : Semantics(
                  container: true,
                  label: group.label,
                  // Nothing is above the first to be divided from.
                  child: out.isEmpty
                      ? const SizedBox(height: 4)
                      : Padding(
                          padding: const EdgeInsets.symmetric(
                            vertical: 6,
                            horizontal: 4,
                          ),
                          child: Divider(height: 1, color: tokens.border),
                        ),
                ),
        );
      } else if (group == null && previous != null && index > 0) {
        out.add(
          widget.labelled
              ? const SizedBox(height: 8)
              : Padding(
                  padding: const EdgeInsets.symmetric(
                    vertical: 6,
                    horizontal: 4,
                  ),
                  child: Divider(height: 1, color: tokens.border),
                ),
        );
      }
      previous = group;
      out.add(_entry(section));
    }
    return out;
  }

  @override
  Widget build(BuildContext context) =>
      SelectionContainer.disabled(child: _built(context));

  Widget _built(BuildContext context) {
    final look = ShellLook.of(context);
    final words = ShellWords.of(context);
    final padding = look.railPadding.resolve(Directionality.of(context));
    return Material(
      color: look.rail,
      child: SizedBox(
        width: widget.labelled
            ? look.railWidth
            : widget.named
            ? look.namedRailWidth *
                  math.max(1, MediaQuery.textScalerOf(context).scale(11) / 11)
            : look.iconRailWidth,
        child: Semantics(
          container: true,
          label: words.sections,
          child: Focus(
            canRequestFocus: false,
            skipTraversal: true,
            onKeyEvent: _key,
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                ?widget.head,
                Expanded(
                  child: NotificationListener<ScrollMetricsNotification>(
                    onNotification: _measured,
                    child: SingleChildScrollView(
                      controller: _scroll,
                      primary: false,
                      padding: padding,
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.stretch,
                        children: _topEntries(context),
                      ),
                    ),
                  ),
                ),
                for (final section in _bottom)
                  Padding(
                    padding: padding.copyWith(top: 0, bottom: 0),
                    child: _entry(section),
                  ),
                ?widget.foot,
              ],
            ),
          ),
        ),
      ),
    );
  }
}

/// A group's quiet heading in the labelled rail.
class _Heading extends StatelessWidget {
  const _Heading(this.text);

  final String text;

  @override
  Widget build(BuildContext context) => Padding(
    padding: const EdgeInsetsDirectional.fromSTEB(12, 14, 8, 6),
    child: Semantics(
      header: true,
      label: text,
      excludeSemantics: true,
      child: Text(
        text.toUpperCase(),
        maxLines: 1,
        overflow: TextOverflow.ellipsis,
        style: Theme.of(context).textTheme.labelSmall
            ?.copyWith(color: LookTokens.of(context).muted, letterSpacing: 1.1),
      ),
    ),
  );
}

final _noBadge = ValueNotifier<int>(0);

class _Entry extends StatelessWidget {
  const _Entry({
    required this.section,
    required this.selected,
    required this.labelled,
    required this.named,
    required this.node,
    required this.onTap,
  });

  final AppSection section;
  final bool selected, labelled, named;
  final FocusNode node;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final look = ShellLook.of(context);
    final tokens = LookTokens.of(context);
    final words = ShellWords.of(context);
    final color = selected ? look.onSelected : tokens.muted;
    final least = look.rowHeight ?? 44 - 9 * compactnessOf(context);
    final decoration = selected ? look.selectedDecoration : null;
    final radius =
        _radiusOf(decoration)?.resolve(Directionality.of(context)) ??
        BorderRadius.circular(tokens.controlRadius + 2);
    return ValueListenableBuilder<int>(
      valueListenable: section.badge ?? _noBadge,
      builder: (context, count, _) {
        final icon = IconTheme.merge(
          data: IconThemeData(
            color: selected ? look.selectedIcon ?? color : color,
            size: labelled ? 20 : 22,
          ),
          child: section.symbol ?? Icon(section.icon),
        );
        final pill = count > 0 ? CountPill(count) : null;
        // A count enlarged with the text would hide the icon under it.
        final letter = CountPill.style.fontSize!;
        final grown = pill == null
            ? 0.0
            : math.max(
                0.0,
                (MediaQuery.textScalerOf(context).scale(letter) - letter) *
                    CountPill.style.height!,
              );
        final Widget content = labelled
            ? ConstrainedBox(
                constraints: BoxConstraints(minHeight: least),
                child: Padding(
                  padding: const EdgeInsets.symmetric(
                    horizontal: 12,
                    vertical: 6,
                  ),
                  child: Row(
                    children: [
                      icon,
                      const SizedBox(width: 12),
                      Expanded(
                        child: Text(
                          section.label,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: Theme.of(context).textTheme.labelLarge
                              ?.copyWith(
                                color: color,
                                fontWeight: selected ? FontWeight.w600 : null,
                              ),
                        ),
                      ),
                      if (pill != null) ...[const SizedBox(width: 8), pill],
                    ],
                  ),
                ),
              )
            : named
            ? _Named(
                icon: icon,
                pill: pill,
                label: section.label,
                // Its whole name is said by the tooltip a section has, or else by one of its own.
                tip: section.tooltip == null,
                minHeight: least,
                style: Theme.of(context).textTheme.labelSmall?.copyWith(
                  color: color,
                  fontWeight: selected ? FontWeight.w600 : null,
                ),
              )
            : SizedBox(
                height: least + grown,
                child: Stack(
                  alignment: Alignment.center,
                  children: [
                    Padding(
                      padding: EdgeInsets.only(top: grown),
                      child: icon,
                    ),
                    if (pill != null)
                      PositionedDirectional(
                        top: 3 - 2 * compactnessOf(context),
                        end: 3,
                        child: pill,
                      ),
                  ],
                ),
              );
        Widget entry = DecoratedBox(
          decoration: decoration ?? const BoxDecoration(),
          child: Material(
            color: selected && decoration == null
                ? look.selected
                : Colors.transparent,
            borderRadius: radius,
            clipBehavior: Clip.antiAlias,
            child: InkWell(
              key: SectionRail.entryKey(section.id),
              focusNode: node,
              borderRadius: radius,
              onTap: onTap,
              // The entry's node below says the tap and the words; the ink's focus joins that node.
              excludeFromSemantics: true,
              child: ExcludeSemantics(child: content),
            ),
          ),
        );
        entry = FocusRing(radius: radius, child: entry);
        final tip =
            section.tooltip ?? (labelled || named ? null : section.label);
        if (tip != null) {
          entry = Tooltip(
            message: tip,
            excludeFromSemantics: true,
            child: entry,
          );
        }
        return Padding(
          padding: EdgeInsets.symmetric(vertical: look.rowGap / 2),
          child: Semantics(
            container: true,
            button: true,
            selected: selected,
            label: count > 0
                ? '${section.label}, ${words.badge(count)}'
                : section.label,
            onTap: onTap,
            child: entry,
          ),
        );
      },
    );
  }
}

/// An entry of the narrow rail with its name under its icon, on two lines at most; a longer one is told
/// whole by a tooltip, on hover and on a held press.
class _Named extends StatelessWidget {
  const _Named({
    required this.icon,
    required this.pill,
    required this.label,
    required this.tip,
    required this.minHeight,
    required this.style,
  });

  final Widget icon;
  final Widget? pill;
  final String label;
  final bool tip;
  final double minHeight;
  final TextStyle? style;

  @override
  Widget build(BuildContext context) => LayoutBuilder(
    builder: (context, box) {
      final style = DefaultTextStyle.of(context).style.merge(this.style);
      final painter = TextPainter(
        text: TextSpan(text: label, style: style),
        textDirection: Directionality.of(context),
        textScaler: MediaQuery.textScalerOf(context),
        maxLines: 2,
      )..layout(maxWidth: math.max(0, box.maxWidth - 8));
      final cut = painter.didExceedMaxLines;
      painter.dispose();
      final content = ConstrainedBox(
        constraints: BoxConstraints(minHeight: minHeight),
        child: Padding(
          padding: const EdgeInsets.symmetric(horizontal: 4, vertical: 6),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            mainAxisAlignment: MainAxisAlignment.center,
            children: [
              Stack(
                clipBehavior: Clip.none,
                children: [
                  Padding(
                    padding: const EdgeInsets.symmetric(horizontal: 14),
                    child: icon,
                  ),
                  if (pill case final pill?)
                    // From the icon's end outward, so that a longer count or larger text leaves the icon seen.
                    PositionedDirectional(top: -4, start: 28, child: pill),
                ],
              ),
              const SizedBox(height: 4),
              Text(
                label,
                maxLines: 2,
                overflow: TextOverflow.ellipsis,
                textAlign: TextAlign.center,
                style: style,
              ),
            ],
          ),
        ),
      );
      return cut && tip ? Tooltip(message: label, child: content) : content;
    },
  );
}

/// The corners [decoration] draws, which the ink and the focus ring follow.
BorderRadiusGeometry? _radiusOf(Decoration? decoration) => switch (decoration) {
  BoxDecoration(:final borderRadius) => borderRadius,
  ShapeDecoration(shape: RoundedRectangleBorder(:final borderRadius)) =>
    borderRadius,
  _ => null,
};
