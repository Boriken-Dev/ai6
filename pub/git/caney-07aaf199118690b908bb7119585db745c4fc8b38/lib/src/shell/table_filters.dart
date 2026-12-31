import 'dart:convert';

import 'item_table.dart' show ItemSort;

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

/// One value offered by a facet, with its count in the current result.
final class TableFacetValue {
  const TableFacetValue(this.id, {String? label, this.count = 0})
    : label = label ?? id,
      assert(count >= 0);

  final String id;
  final String label;
  final int count;
}

/// A named field by which the rows can be narrowed.
final class TableFacet {
  const TableFacet(
    this.id, {
    required this.label,
    this.values = const [],
    this.multiple = false,
  });

  final String id;
  final String label;
  final List<TableFacetValue> values;
  final bool multiple;
}

/// The search and chosen value IDs. An app owns this value and where it lives.
final class TableFilters {
  TableFilters({this.query = '', Map<String, Set<String>> chosen = const {}})
    : chosen = Map.unmodifiable({
        for (final MapEntry(key: id, value: values) in chosen.entries)
          if (values.isNotEmpty) id: Set<String>.unmodifiable(values),
      });

  const TableFilters.empty() : query = '', chosen = const {};

  /// The filters [address] says: `q` is the search, and each of [facets] is a name of its own in the query, once for
  /// each value chosen. None where its query is no text.
  factory TableFilters.fromAddress(
    Uri address, {
    Iterable<String> facets = const [],
  }) {
    final query = _queryOf(address);
    return TableFilters(
      query: query['q']?.last ?? '',
      chosen: {
        for (final id in facets) id: {...?query[id]},
      },
    );
  }

  /// The sort [address] says: `sort=age`, or `sort=-age` for the other way; null where it says none.
  static ItemSort? sortFrom(Uri address) {
    final text = _queryOf(address)['sort']?.last ?? '';
    final column = text.startsWith('-') ? text.substring(1) : text;
    return column.isEmpty ? null : (column: column, ascending: column == text);
  }

  /// [address] saying these filters and [sort]: `q`, `sort` and the names of [facets] are written anew, or left out
  /// where nothing holds. The rest of the address stays, and a choice of no facet in [facets] is not written.
  Uri inAddress(
    Uri address, {
    Iterable<String> facets = const [],
    ItemSort? sort,
  }) {
    assert(
      !facets.contains('q') && !facets.contains('sort'),
      'A facet may not be named q or sort.',
    );
    final own = {'q', 'sort', ...facets};
    final text = query.trim();
    final written = {
      for (final MapEntry(:key, :value) in _queryOf(address).entries)
        if (!own.contains(key)) key: value,
      if (text.isNotEmpty) 'q': [text],
      for (final id in facets)
        if (chosen[id] case final values?) id: values.toList()..sort(),
      if (sort != null)
        'sort': [sort.ascending ? sort.column : '-${sort.column}'],
    };
    if (written.isNotEmpty) return address.replace(queryParameters: written);
    if (!address.hasQuery) return address;
    // `replace` has no way to take a query away.
    return Uri.parse('$address'.replaceFirst(RegExp(r'\?[^#]*'), ''));
  }

  static Map<String, List<String>> _queryOf(Uri address) {
    try {
      return address.queryParametersAll;
    } on ArgumentError {
      return const {};
    } on FormatException {
      return const {};
    }
  }

  final String query;
  final Map<String, Set<String>> chosen;

  int get activeCount => chosen.values.fold(
    query.trim().isEmpty ? 0 : 1,
    (count, values) => count + values.length,
  );

  TableFilters withQuery(String text) =>
      TableFilters(query: text, chosen: chosen);

  TableFilters withValues(String facet, Set<String> values) =>
      TableFilters(query: query, chosen: {...chosen, facet: values});

  /// A JSON string suitable for one value in a URI's query parameters.
  String encode() => jsonEncode({
    'query': query,
    'chosen': {
      for (final id in chosen.keys.toList()..sort())
        id: chosen[id]!.toList()..sort(),
    },
  });

  static TableFilters? tryParse(String text) {
    try {
      final decoded = jsonDecode(text);
      if (decoded is! Map<String, dynamic> ||
          decoded['query'] is! String ||
          decoded['chosen'] is! Map<String, dynamic>) {
        return null;
      }
      final chosen = <String, Set<String>>{};
      for (final MapEntry(:key, :value)
          in (decoded['chosen'] as Map<String, dynamic>).entries) {
        if (value is! List || value.any((item) => item is! String)) return null;
        chosen[key] = value.cast<String>().toSet();
      }
      return TableFilters(query: decoded['query'] as String, chosen: chosen);
    } on FormatException {
      return null;
    }
  }

  /// Finds the rows and counts each value with its own facet's choice left out. A row matches where its text has every
  /// word of [query], both as [foldForSearch] gives them.
  TableFilterResult<T> apply<T>(
    Iterable<T> rows, {
    String Function(T row)? searchText,
    List<TableFacet> facets = const [],
    Iterable<String> Function(T row, String facet)? valuesOf,
  }) {
    final words = foldForSearch(query).trim().split(RegExp(r'\s+'));
    final search = words.first.isNotEmpty;
    final counts = {
      for (final facet in facets)
        facet.id: {for (final value in facet.values) value.id: 0},
    };
    assert(counts.length == facets.length, 'Facet IDs must be unique.');
    final shown = <T>[];
    var total = 0;
    for (final row in rows) {
      total++;
      final matchesText =
          !search ||
          (searchText != null &&
              words.every(foldForSearch(searchText(row)).contains));
      final values = {
        for (final id in counts.keys)
          id: valuesOf?.call(row, id).toSet() ?? <String>{},
      };
      final missed = [
        for (final MapEntry(key: id, value: picks) in chosen.entries)
          if (values[id]?.any(picks.contains) != true) id,
      ];
      if (matchesText && missed.isEmpty) shown.add(row);
      for (final MapEntry(key: id, value: counted) in counts.entries) {
        final count =
            matchesText &&
            (missed.isEmpty || (missed.length == 1 && missed.single == id));
        for (final value in values[id]!) {
          counted[value] = (counted[value] ?? 0) + (count ? 1 : 0);
        }
      }
    }
    return TableFilterResult._(
      List.unmodifiable(shown),
      total,
      List.unmodifiable([
        for (final facet in facets)
          TableFacet(
            facet.id,
            label: facet.label,
            multiple: facet.multiple,
            values: _counted(facet, counts[facet.id]!),
          ),
      ]),
    );
  }

  static List<TableFacetValue> _counted(
    TableFacet facet,
    Map<String, int> counts,
  ) {
    final labels = {for (final value in facet.values) value.id: value.label};
    return List.unmodifiable([
      for (final MapEntry(key: id, value: count) in counts.entries)
        TableFacetValue(id, label: labels[id], count: count),
    ]);
  }

  @override
  bool operator ==(Object other) =>
      identical(this, other) ||
      other is TableFilters &&
          query == other.query &&
          chosen.length == other.chosen.length &&
          chosen.entries.every((entry) {
            final values = other.chosen[entry.key];
            return values != null &&
                entry.value.length == values.length &&
                values.containsAll(entry.value);
          });

  @override
  int get hashCode => Object.hash(
    query,
    Object.hashAllUnordered([
      for (final MapEntry(key: id, value: values) in chosen.entries)
        Object.hash(id, Object.hashAllUnordered(values)),
    ]),
  );
}

/// What [TableFilters.apply] finds: the rows that match, how many there were, and the facets with their counts.
final class TableFilterResult<T> {
  const TableFilterResult._(this.rows, this.total, this.facets);

  final List<T> rows;
  final int total;
  final List<TableFacet> facets;
}
