import 'package:flutter/widgets.dart';

/// What [ItemBrief.wrong] is, and so its colour: `LookTokens.warning`, `danger`, or `muted` for what a person chose,
/// as something stopped on purpose, which is said and asks for nothing.
enum ItemTone { warning, danger, muted }

/// What a row of an `ItemTable`, or a `BriefCard`, says while it is narrow and folded: its name, what is wrong or
/// wanted, and one line of the rest.
@immutable
final class ItemBrief {
  const ItemBrief({
    required this.name,
    this.nameLines = 1,
    this.sign,
    this.wrong,
    this.tone = ItemTone.warning,
    this.rest = const [],
    this.end,
  }) : assert(nameLines > 0);

  /// A screen reader says it for the card, and for a table's row where that has no `rowName`.
  final String name;

  /// How many lines [name] may take: more than one for rows named by a sentence.
  final int nameLines;

  /// Before the name: an icon or a dot, about 18 logical pixels.
  final Widget? sign;

  /// What is wrong with the row, or what it wants of a person, on two lines at most; null for one that needs nobody.
  final String? wrong;

  /// What [wrong] is.
  final ItemTone tone;

  /// What else there is to say, on one line, the first first; null and blank ones are left out.
  final List<String?> rest;

  /// A word or a time at the end of the name's line.
  final String? end;
}
