import 'package:material_ui/material_ui.dart';

import '../../look.dart';

/// A count on the accent: what waits in a section or a tab.
class CountPill extends StatelessWidget {
  const CountPill(this.count, {super.key});

  final int count;

  static String textOf(int count) => count > 99 ? '99+' : '$count';

  static const style = TextStyle(
    fontSize: 11,
    fontWeight: FontWeight.w600,
    height: 1.2,
  );

  /// The room at each side of the count.
  static const side = 5.0;

  @override
  Widget build(BuildContext context) {
    final tokens = LookTokens.of(context);
    return DecoratedBox(
      decoration: BoxDecoration(
        color: tokens.accent,
        borderRadius: BorderRadius.circular(9),
      ),
      child: Padding(
        padding: const EdgeInsets.symmetric(horizontal: side, vertical: 1),
        child: Text(
          textOf(count),
          maxLines: 1,
          style: style.copyWith(color: tokens.onAccent),
        ),
      ),
    );
  }
}
