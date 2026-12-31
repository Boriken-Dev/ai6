// The frame's bar on a phone: the first sections and More, which opens the rest in a sheet. Private to
// the package.
import 'dart:math' as math;

import 'package:flutter/foundation.dart';
import 'package:material_ui/material_ui.dart';

import '../../look.dart';
import 'focus_ring.dart';
import 'frame_drawer.dart';
import 'section.dart';
import 'section_rail.dart';
import 'shell_look.dart';
import 'shell_words.dart';

/// The sections of [sections] in the phone bar and those under More, with at most [count] in the bar
/// before More. More holding one section would take the room of that section, so one more fits when
/// there is no [extra] (a rail head or foot) for More to hold.
({List<AppSection> bar, List<AppSection> rest}) phoneBarSplit(
  List<AppSection> sections,
  int count, {
  required bool extra,
}) {
  final order = [
    for (final s in sections)
      if (!s.atFoot) s,
    for (final s in sections)
      if (s.atFoot) s,
  ];
  if (order.length <= count + (extra ? 0 : 1)) return (bar: order, rest: []);
  return (bar: order.take(count).toList(), rest: order.skip(count).toList());
}

/// Shows [rest] in a sheet, as a labelled rail with [head] and [foot]; choosing one closes it. [carry] puts what
/// `ShellFrame.of` finds around it.
void showMoreSheet(
  BuildContext context, {
  required List<AppSection> rest,
  required String? selected,
  required ValueChanged<String> onSelect,
  required Widget Function(Widget child) carry,
  Widget? head,
  Widget? foot,
}) {
  showModalBottomSheet<void>(
    context: context,
    showDragHandle: true,
    backgroundColor: ShellLook.of(context).rail,
    builder: (sheet) => carry(
      LayoutBuilder(
        builder: (sheet, box) => withRailWidth(
          sheet,
          box.maxWidth,
          SectionRail(
            sections: rest,
            selected: selected ?? '',
            labelled: true,
            head: head,
            foot: foot,
            onSelect: (id) {
              Navigator.of(sheet).pop();
              onSelect(id);
            },
          ),
        ),
      ),
    ),
  );
}

/// The phone's bar: [sections] and, when [onMore] is given, More.
class PhoneBar extends StatelessWidget {
  const PhoneBar({
    super.key,
    required this.sections,
    required this.selected,
    required this.onSelect,
    required this.moreSelected,
    this.moreBadges = const [],
    required this.onMore,
  });

  final List<AppSection> sections;
  final String? selected;
  final ValueChanged<String> onSelect;

  /// Whether More stands for the section shown: it is not in the bar.
  final bool moreSelected;

  /// The counts of the sections under More, which has their sum: a section hidden there still says that
  /// something waits.
  final List<ValueListenable<int>> moreBadges;
  final VoidCallback? onMore;

  @override
  Widget build(BuildContext context) {
    final look = ShellLook.of(context);
    final tokens = LookTokens.of(context);
    final words = ShellWords.of(context);
    return Material(
      color: look.bar,
      child: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Divider(height: 1, color: tokens.border),
          Row(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              for (final each in sections)
                Expanded(
                  child: _PhoneEntry(
                    label: each.label,
                    icon: each.symbol ?? Icon(each.icon),
                    badges: [?each.badge],
                    selected: each.id == selected,
                    onTap: () => onSelect(each.id),
                  ),
                ),
              if (onMore case final more?)
                Expanded(
                  child: _PhoneEntry(
                    label: words.more,
                    icon: const Icon(Icons.more_horiz),
                    badges: moreBadges,
                    selected: moreSelected,
                    onTap: more,
                  ),
                ),
            ],
          ),
        ],
      ),
    );
  }
}

class _PhoneEntry extends StatelessWidget {
  const _PhoneEntry({
    required this.label,
    required this.icon,
    required this.badges,
    required this.selected,
    required this.onTap,
  });

  final String label;
  final Widget icon;

  /// The entry's count is the sum of these.
  final List<ValueListenable<int>> badges;
  final bool selected;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final look = ShellLook.of(context);
    final tokens = LookTokens.of(context);
    final words = ShellWords.of(context);
    final color = selected ? look.onSelected : tokens.muted;
    final radius = BorderRadius.circular(tokens.controlRadius);
    return ListenableBuilder(
      listenable: Listenable.merge(badges),
      builder: (context, _) {
        final count = badges.fold(
          0,
          (sum, each) => sum + math.max(0, each.value),
        );
        return Semantics(
          container: true,
          button: true,
          selected: selected,
          label: count > 0 ? '$label, ${words.badge(count)}' : label,
          onTap: onTap,
          child: FocusRing(
            radius: radius,
            child: InkWell(
              borderRadius: radius,
              onTap: onTap,
              // The node above says the tap and the words; the ink's focus joins that node.
              excludeFromSemantics: true,
              child: ExcludeSemantics(
                child: ConstrainedBox(
                  constraints: const BoxConstraints(minHeight: 64),
                  child: Padding(
                    padding: const EdgeInsets.symmetric(
                      vertical: 8,
                      horizontal: 2,
                    ),
                    child: Column(
                      mainAxisSize: MainAxisSize.min,
                      children: [
                        Stack(
                          clipBehavior: Clip.none,
                          children: [
                            DecoratedBox(
                              decoration: BoxDecoration(
                                color: selected
                                    ? look.selected
                                    : Colors.transparent,
                                borderRadius: BorderRadius.circular(16),
                              ),
                              child: Padding(
                                padding: const EdgeInsets.symmetric(
                                  horizontal: 16,
                                  vertical: 4,
                                ),
                                child: IconTheme.merge(
                                  data: IconThemeData(color: color, size: 22),
                                  child: icon,
                                ),
                              ),
                            ),
                            if (count > 0)
                              PositionedDirectional(
                                top: -2,
                                end: 6,
                                child: _Badge(count: count),
                              ),
                          ],
                        ),
                        const SizedBox(height: 4),
                        Text(
                          label,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          textAlign: TextAlign.center,
                          style: Theme.of(context).textTheme.labelMedium
                              ?.copyWith(
                                color: color,
                                fontWeight: selected ? FontWeight.w600 : null,
                              ),
                        ),
                      ],
                    ),
                  ),
                ),
              ),
            ),
          ),
        );
      },
    );
  }
}

class _Badge extends StatelessWidget {
  const _Badge({required this.count});

  final int count;

  @override
  Widget build(BuildContext context) {
    final tokens = LookTokens.of(context);
    return DecoratedBox(
      decoration: BoxDecoration(
        color: tokens.accent,
        borderRadius: BorderRadius.circular(9),
      ),
      child: Padding(
        padding: const EdgeInsets.symmetric(horizontal: 5, vertical: 1),
        child: Text(
          count > 99 ? '99+' : '$count',
          maxLines: 1,
          style: TextStyle(
            color: tokens.onAccent,
            fontSize: 11,
            fontWeight: FontWeight.w600,
            height: 1.2,
          ),
        ),
      ),
    );
  }
}
