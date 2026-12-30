import 'package:flutter/widgets.dart';

/// Every word the plots show or say to a screen reader, in English.
///
/// An app replaces them by extending the class and overriding what it translates or rewords, and putting the result in a
/// [PlotWordsScope] above the plots. Values and places in them are what the app's own `format` gave.
class PlotWords {
  const PlotWords();

  /// The words in scope at [context], else the English ones.
  static PlotWords of(BuildContext context) =>
      context.dependOnInheritedWidgetOfExactType<PlotWordsScope>()?.words ??
      const PlotWords();

  /// The readout of a grid's cell.
  String cell(String row, String column, String value) =>
      '$row, $column: $value';

  /// The readout of a series at one place of its axis.
  String point(String at, String value) => '$at: $value';

  /// A range of the axis, and the least and the greatest of the points drawn at one place.
  String between(String from, String to) => '$from to $to';

  /// The value of a cell or a point that is missing.
  String get missing => 'no value';

  /// How a grid is used, said after its label.
  String get gridHint =>
      'Arrow keys move by a cell, plus and minus zoom, zero shows all';

  /// What a screen reader on a phone offers on a grid's cell.
  String get nextColumn => 'Next column';
  String get previousColumn => 'Previous column';
  String get nextRow => 'Next row';
  String get previousRow => 'Previous row';

  /// The place on a series that is read out, or the one the app keeps.
  String get position => 'Position';

  /// The handles of a range.
  String get rangeStart => 'Start';
  String get rangeEnd => 'End';

  /// How the position and the handles are used, said after their name.
  String get seriesHint =>
      'Arrow keys move it, plus and minus zoom, zero shows all';

  /// What a screen reader is told of bars with no value among them.
  String get barsNone => 'no values';

  /// The sentence about a bar plot: how many values it has, and the least and the greatest with their places.
  String barsSummary(int count, String least, String greatest) => count == 1
      ? '1 value, $greatest'
      : '$count values, least $least, greatest $greatest';

  /// Added to that sentence where some are missing.
  String barsMissing(int count) => '$count missing';

  /// One series' value in the readout of several.
  String barsSeries(String name, String value) => '$name $value';

  /// The whole of a stack.
  String barsTotal(String value) => 'total $value';

  /// How the position on a bar plot is used, said after its name.
  String get barsHint => 'Arrow keys go from bar to bar';
}

/// Puts [words] in scope for the plots below it.
class PlotWordsScope extends InheritedTheme {
  const PlotWordsScope({super.key, required this.words, required super.child});

  final PlotWords words;

  // An InheritedTheme, so that a panel out in a window has them too.
  @override
  Widget wrap(BuildContext context, Widget child) =>
      PlotWordsScope(words: words, child: child);

  @override
  bool updateShouldNotify(PlotWordsScope old) => old.words != words;
}
