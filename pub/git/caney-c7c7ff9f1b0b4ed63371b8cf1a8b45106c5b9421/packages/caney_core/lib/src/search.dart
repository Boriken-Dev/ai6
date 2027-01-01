/// [text] in lower case and without the marks of its Latin letters, so that "camion" finds "Camión" and "pina" finds
/// "piña". What the searches of caney compare.
String foldForSearch(String text) {
  final folded = StringBuffer();
  for (final rune in text.toLowerCase().runes) {
    // A mark written after its letter.
    if (rune >= 0x300 && rune <= 0x36f) continue;
    folded.writeCharCode(_plain[rune] ?? rune);
  }
  return folded.toString();
}

/// The words of what a person typed: each has to be in a text, in any order, as [foldForSearch] gives both.
final class SearchWords {
  SearchWords(String query) : _text = foldForSearch(query).trim();

  final String _text;
  late final _words = _text.split(RegExp(r'\s+'));

  /// Nothing to look for: every text has it.
  bool get isEmpty => _text.isEmpty;

  bool areIn(String text) {
    if (isEmpty) return true;
    final folded = foldForSearch(text);
    return _words.every(folded.contains);
  }

  /// The [items] that have every word in their [label] or [also], in a list of its own. A label equal to the query
  /// comes first, then labels that begin with it, then the rest, each in the order given.
  List<T> best<T>(
    Iterable<T> items, {
    required String Function(T item) label,
    String Function(T item)? also,
  }) {
    if (isEmpty) return [...items];
    final ranked = [<T>[], <T>[], <T>[]];
    for (final item in items) {
      final name = label(item);
      if (!areIn(also == null ? name : '$name ${also(item)}')) continue;
      final folded = foldForSearch(name);
      final rank = folded == _text
          ? 0
          : folded.startsWith(_text)
          ? 1
          : 2;
      ranked[rank].add(item);
    }
    return [for (final items in ranked) ...items];
  }
}

/// [items] with those of no group first, then each group where its first item comes, the order kept within each.
List<T> inGroups<T>(Iterable<T> items, String? Function(T item) group) {
  final groups = <String?, List<T>>{null: []};
  for (final item in items) {
    groups.putIfAbsent(group(item), () => []).add(item);
  }
  return [for (final items in groups.values) ...items];
}

const _marked = {
  'a': 'àáâãäåāăąǎ',
  'c': 'çćĉċč',
  'd': 'ďđ',
  'e': 'èéêëēĕėęě',
  'g': 'ĝğġģǧ',
  'h': 'ĥħ',
  'i': 'ìíîïĩīĭįıǐ',
  'j': 'ĵ',
  'k': 'ķ',
  'l': 'ĺļľŀł',
  'n': 'ñńņňǹ',
  'o': 'òóôõöøōŏőơǒ',
  'r': 'ŕŗř',
  's': 'śŝşšș',
  't': 'ţťŧț',
  'u': 'ùúûüũūŭůűųưǔ',
  'w': 'ŵẁẃẅ',
  'y': 'ýÿŷỳ',
  'z': 'źżž',
};

final _plain = {
  for (final MapEntry(key: plain, value: marked) in _marked.entries)
    for (final rune in marked.runes) rune: plain.codeUnitAt(0),
};
