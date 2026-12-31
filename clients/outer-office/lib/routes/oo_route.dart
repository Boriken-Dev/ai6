import 'dart:convert';

import '../settings/oo_settings.g.dart';

import 'package:caney/shell.dart' show TableFilters;
import 'package:flutter/foundation.dart' show immutable, listEquals;

import '../held/held_briefs_page.dart' show isInvisible;
import '../shell/oo_shell.dart' show OoPage;
import '../wire/app_routes.g.dart';

export '../wire/app_routes.g.dart'
    show
        agentHubTabWords,
        boardStates,
        missionHubTabWords,
        operationHubTabWords,
        profileTabWords,
        stationHubTabWords,
        systemSettingsSections;

/// The bounds every route is checked against.
@immutable
class OoRouteLimits {
  const OoRouteLimits({this.textBytes = defaultTextBytes});

  /// The longest `text` filter by default, in bytes.
  static const defaultTextBytes = OoDefaults.routesTextBytes;

  /// The longest `text` filter, in bytes: `ai6.cfg`'s `[oo.routes] text_bytes`.
  final int textBytes;

  /// The limits in force, set once at start from `ai6.cfg`.
  static OoRouteLimits current = const OoRouteLimits();
}

/// The pages that are an entity's hub when their route names it, and the field that names it.
/// On these a change of entity or of `tab` is a new history entry, so Back returns to the
/// entity or tab before.
const hubEntityFields = <OoPage, String>{
  OoPage.stations: 'station_id',
  OoPage.operations: 'operation_id',
  OoPage.agents: 'agent',
  OoPage.profile: 'person_id',
  OoPage.missions: 'mission_id',
};

/// Whether [rune] is a control character (Unicode category Cc), as Rust's `char::is_control`.
bool _isControl(int rune) => rune <= 0x1F || (rune >= 0x7F && rune <= 0x9F);

/// An identifier as AI6 records it: 1 to 256 bytes without control characters.
bool isIdentifier(String text) =>
    text.isNotEmpty &&
    utf8.encode(text).length <= 256 &&
    !text.runes.any(_isControl);

/// A page of Outer Office and its filters: a closed set of pages, each with typed optional
/// fields, and nothing else (no action, dialog, form value, token or outside URL).
///
/// Its JSON form is tagged by `page`; its link form is `app:/<page>?k=v&...`, the query in
/// the page's field order, `state` comma-joined and every value percent-encoded. A web URL
/// carries the link form after the `#`. Universal Exports parses both forms the same way and
/// refuses with the same reasons, both tested on `test/fixtures/assistant_routes.json`, but for
/// a word of a set (a state, a tab, a column to sort by) that the app does not know: the gateway
/// may be newer, so the app keeps it as it came and the page shows what it shows without it.
@immutable
class OoRoute {
  /// [page] without fields.
  const OoRoute(this.page) : _values = const {};

  const OoRoute._(this.page, this._values);

  final OoPage page;

  /// Each field's value in the page's field order: a `String`, or a `List<String>` for a
  /// Missions `state`.
  final Map<String, Object> _values;

  /// The fields that are set, in link order.
  Iterable<String> get keys => _values.keys;

  /// A field's value; `null` when it is absent. A list reads comma-joined.
  String? operator [](String key) => switch (_values[key]) {
    final String text => text,
    final List<String> states => states.join(','),
    _ => null,
  };

  /// The column this route sorts by; `null` when it names none the page has.
  String? get sort {
    final column = this['sort'];
    return routeWords(page, 'sort').contains(column) ? column : null;
  }

  /// The board states this route filters by: a Missions list, a Runs state, or none.
  List<String> get states => switch (_values['state']) {
    final String state => [state],
    final List<String> states => states,
    _ => const [],
  };

  /// The values of the list field [key] (a table's facet), none when it is absent.
  List<String> listOf(String key) => switch (_values[key]) {
    final List<String> values => values,
    final String value => [value],
    _ => const [],
  };

  /// Whether the route sets any field but `tab`.
  bool get filtered =>
      _values.keys.any((key) => key != 'tab' && key != 'section');

  /// Parses the JSON form; a [FormatException] gives the reason it is not a route.
  factory OoRoute.fromJson(Object? json) {
    const notARoute = 'a route is an object naming its page';
    if (json is! Map) throw const FormatException(notARoute);
    final name = json['page'];
    if (name is! String) throw const FormatException(notARoute);
    final page = _named(name);
    final keys = [
      for (final key in json.keys)
        if (key != 'page') key is String ? key : '$key',
    ]..sort();
    final values = <(String, Object)>[];
    for (final key in keys) {
      final field = _field(page, key);
      final value = json[key];
      if (field.kind == RouteKind.states || field.kind == RouteKind.list) {
        if (value is! List || value.any((item) => item is! String)) {
          throw FormatException(
            field.kind == RouteKind.states
                ? 'state is a list of board states'
                : '${field.name} is a list of identifiers',
          );
        }
        values.add((field.name, List<String>.of(value.cast<String>())));
      } else if (value is String) {
        values.add((field.name, value));
      } else {
        throw FormatException('${field.name} is a string');
      }
    }
    return _checked(page, values);
  }

  /// Parses the link form, `app:/<page>?k=v&...`; fields may come in any order.
  factory OoRoute.parseUri(String uri) {
    if (!uri.startsWith('app:/')) {
      throw const FormatException('a route link starts with app:/');
    }
    final rest = uri.substring('app:/'.length);
    final at = rest.indexOf('?');
    final page = _named(at < 0 ? rest : rest.substring(0, at));
    final values = <(String, Object)>[];
    if (at >= 0) {
      for (final pair in rest.substring(at + 1).split('&')) {
        final equals = pair.indexOf('=');
        if (equals <= 0) {
          throw const FormatException('a query parameter is key=value');
        }
        final field = _field(page, pair.substring(0, equals));
        final value = pair.substring(equals + 1);
        values.add((
          field.name,
          field.kind == RouteKind.states || field.kind == RouteKind.list
              ? [
                  for (final state in value.split(','))
                    _decode(field.name, state),
                ]
              : _decode(field.name, value),
        ));
      }
    }
    return _checked(page, values);
  }

  /// Parses a web location, the part of the URL after `#`, as [TableFilters] writes a list's
  /// address: `q` is the search, a list field is named once for each value (or comma-joined)
  /// and `sort=-updated` sorts the other way. The bare `/` is Overview.
  factory OoRoute.fromLocation(Uri location) {
    final address = location.toString();
    if (address.isEmpty || address == '/') {
      return const OoRoute(OoPage.overview);
    }
    if (!location.path.startsWith('/')) {
      throw const FormatException('a web location starts with /');
    }
    final page = _named(location.path.substring(1));
    final keys = <String>[];
    final pairs = <String>[];
    for (final pair
        in location.hasQuery ? location.query.split('&') : const []) {
      final equals = pair.indexOf('=');
      if (equals <= 0) {
        throw const FormatException('a query parameter is key=value');
      }
      final key = pair.substring(0, equals);
      // A link written before the address said these as `q` and `sort`.
      if (key == 'text' || key == 'order') continue;
      final field = _field(page, key == 'q' ? 'text' : key);
      final many =
          field.kind == RouteKind.states || field.kind == RouteKind.list;
      if (!many && keys.contains(key)) {
        throw FormatException('$key appears twice');
      }
      for (final value in [
        if (many)
          ...pair.substring(equals + 1).split(',')
        else
          pair.substring(equals + 1),
      ]) {
        try {
          Uri.decodeQueryComponent(value);
        } on Object {
          throw FormatException('$key is not percent-encoded UTF-8');
        }
        pairs.add('$key=$value');
      }
      keys.add(key);
    }
    final query = location.replace(query: pairs.join('&'));
    final facets = {...keys}..removeAll(const ['q', 'sort']);
    final filters = TableFilters.fromAddress(query, facets: facets);
    final sort = TableFilters.sortFrom(query);
    return _checked(page, [
      if (keys.contains('q')) ('text', filters.query),
      for (final key in facets)
        (
          key,
          switch (_field(page, key).kind) {
            RouteKind.states || RouteKind.list => filters.chosen[key]!.toList(),
            _ => filters.chosen[key]!.single,
          },
        ),
      if (sort != null) ...[
        ('sort', sort.column),
        if (_fields(page).any((field) => field.name == 'order'))
          ('order', sort.ascending ? 'asc' : 'desc'),
      ],
    ]);
  }

  /// The JSON form.
  Map<String, Object> toJson() => {
    'page': page.id,
    for (final MapEntry(:key, :value) in _values.entries)
      key: value is List<String> ? List<String>.of(value) : value,
  };

  /// The link form, its query in the page's field order.
  String toUri() {
    final query = [
      for (final MapEntry(:key, :value) in _values.entries)
        '$key=${value is List<String> ? value.map(_encode).join(',') : _encode(value as String)}',
    ].join('&');
    return query.isEmpty ? 'app:/${page.id}' : 'app:/${page.id}?$query';
  }

  /// The web location, in [TableFilters]' form of a list's address; [toUri] is the gateway's.
  String get location {
    final plain = [
      for (final key in keys)
        if (key != 'text' && key != 'sort' && key != 'order') key,
    ];
    final order = this['order'];
    // Missions are newest first unless told otherwise, so only there does an order alone
    // name a column.
    final missions = page == OoPage.missions;
    final column =
        this['sort'] ?? (missions && order != null ? 'updated' : null);
    final ascending = order == null
        ? !(missions && column == 'updated')
        : order == 'asc';
    return TableFilters(
          query: this['text'] ?? '',
          chosen: {for (final key in plain) key: listOf(key).toSet()},
        )
        .inAddress(
          Uri(path: '/${page.id}'),
          facets: plain,
          sort: column == null ? null : (column: column, ascending: ascending),
        )
        .toString();
  }

  /// The web address of this route in the app the gateway at [origin] serves: `<origin>/#<route>`.
  Uri addressAt(Uri origin) => Uri.parse('${origin.origin}/#$location');

  /// This route with [key] set to [value], a `String` or, for a Missions `state`, a
  /// `List<String>`; `null` or an empty list removes it. Throws a [FormatException] when the
  /// result is not a route.
  OoRoute withField(String key, Object? value) {
    final values = [
      for (final MapEntry(:key, :value) in _values.entries) (key, value),
    ]..removeWhere((entry) => entry.$1 == key);
    if (value != null && !(value is List && value.isEmpty)) {
      _field(page, key);
      values.add((key, value is List ? List<String>.of(value.cast()) : value));
    }
    return _checked(page, values);
  }

  /// This route without [key], and without what needs it (`mission_id` needs
  /// `operation_id`, `theater_id` needs `station_id`).
  OoRoute without(String key) {
    final values = {..._values}..remove(key);
    if (key == 'operation_id' && page == OoPage.missions) {
      values
        ..remove('mission_id')
        ..remove('subtree');
    }
    if (key == 'station_id' && page == OoPage.stations) {
      values.remove('theater_id');
    }
    return OoRoute._(page, values);
  }

  /// This route without its filters, keeping its tab or section.
  OoRoute get cleared => OoRoute._(page, {
    for (final key in ['tab', 'section'])
      if (_values[key] case final Object value) key: value,
  });

  @override
  bool operator ==(Object other) =>
      other is OoRoute &&
      other.page == page &&
      other._values.length == _values.length &&
      _values.entries.every((entry) {
        final theirs = other._values[entry.key];
        final ours = entry.value;
        return ours is List<String> && theirs is List<String>
            ? listEquals(ours, theirs)
            : ours == theirs;
      });

  @override
  int get hashCode => Object.hash(
    page,
    Object.hashAll([
      for (final MapEntry(:key, :value) in _values.entries) ...[
        key,
        if (value is List<String>) Object.hashAll(value) else value,
      ],
    ]),
  );

  @override
  String toString() => toUri();
}

/// The words [page]'s field [key] takes, in their order; empty when it is not one of a set.
List<String> routeWords(OoPage page, String key) => [
  for (final field in _fields(page))
    if (field.name == key) ...field.words,
];

/// Each page's fields, in link order: the gateway's own table.
List<RouteField> _fields(OoPage page) => routeTable[page.id]!;

OoPage _named(String name) {
  for (final page in OoPage.values) {
    if (page.id == name) return page;
  }
  throw FormatException('unknown page $name');
}

RouteField _field(OoPage page, String key) {
  for (final field in _fields(page)) {
    if (field.name == key) return field;
  }
  throw FormatException('${page.id} has no $key');
}

/// Checks each field against its kind and the page's rules, and puts them in field order.
OoRoute _checked(OoPage page, List<(String, Object)> values) {
  for (var index = 0; index < values.length; index++) {
    final name = values[index].$1;
    if (values.take(index).any((earlier) => earlier.$1 == name)) {
      throw FormatException('$name appears twice');
    }
  }
  final order = [for (final field in _fields(page)) field.name];
  values.sort((a, b) => order.indexOf(a.$1).compareTo(order.indexOf(b.$1)));
  for (final (name, value) in values) {
    final field = _field(page, name);
    switch ((field.kind, value)) {
      case (RouteKind.identifier, final String text):
        if (!isIdentifier(text)) {
          throw FormatException('$name is not an identifier');
        }
      case (RouteKind.text, final String text):
        if (text.isEmpty ||
            utf8.encode(text).length > OoRouteLimits.current.textBytes ||
            text.runes.any((rune) => _isControl(rune) || isInvisible(rune))) {
          throw FormatException(
            'text is 1 to ${OoRouteLimits.current.textBytes} bytes without control or '
            'invisible characters',
          );
        }
      case (RouteKind.oneOf, final String text):
        // A field of one word is a switch, and has no other setting to be newer than the app.
        if (!field.words.contains(text) &&
            (field.words.length == 1 || !isIdentifier(text))) {
          throw FormatException('$name is one of ${field.words.join(', ')}');
        }
      case (RouteKind.states, final List<String> states):
        for (final state in states) {
          if (!isIdentifier(state)) {
            throw FormatException('$state is not a board state');
          }
        }
        if (states.isEmpty || states.toSet().length != states.length) {
          throw FormatException(
            'state lists 1 to ${boardStates.length} distinct board states',
          );
        }
      case (RouteKind.states, _):
        throw const FormatException('state is a list of board states');
      case (RouteKind.list, final List<String> items):
        for (final item in items) {
          if (!isIdentifier(item)) {
            throw FormatException(
              '$name has an item that is not an identifier',
            );
          }
        }
        if (items.isEmpty || items.toSet().length != items.length) {
          throw FormatException('$name lists distinct identifiers');
        }
      case (RouteKind.list, _):
        throw FormatException('$name is a list of identifiers');
      case (_, _):
        throw FormatException('$name is a string');
    }
  }
  bool has(String key) => values.any((entry) => entry.$1 == key);
  if (page == OoPage.missions && has('mission_id') && !has('operation_id')) {
    throw const FormatException('mission_id needs operation_id');
  }
  if (page == OoPage.missions && has('subtree') && !has('operation_id')) {
    throw const FormatException('subtree needs operation_id');
  }
  if (page == OoPage.stations && has('theater_id') && !has('station_id')) {
    throw const FormatException('theater_id needs station_id');
  }
  if (page == OoPage.roster && has('station_id') && !has('kind')) {
    throw const FormatException('station_id needs kind');
  }
  if (page == OoPage.audit && has('operation_id') && has('station_id')) {
    throw const FormatException(
      'audit takes operation_id or station_id, not both',
    );
  }
  if (page == OoPage.access &&
      has('operation_id') &&
      values.any((entry) => entry.$1 == 'tab' && entry.$2 == 'accounts')) {
    throw const FormatException(
      "accounts is not a tab of an Operation's access",
    );
  }
  return OoRoute._(page, {for (final (name, value) in values) name: value});
}

/// Percent-encodes every byte but the unreserved characters of RFC 3986, section 2.3.
String _encode(String text) {
  final encoded = StringBuffer();
  for (final byte in utf8.encode(text)) {
    final unreserved =
        (byte >= 0x30 && byte <= 0x39) ||
        (byte >= 0x41 && byte <= 0x5A) ||
        (byte >= 0x61 && byte <= 0x7A) ||
        byte == 0x2D ||
        byte == 0x2E ||
        byte == 0x5F ||
        byte == 0x7E;
    if (unreserved) {
      encoded.writeCharCode(byte);
    } else {
      encoded.write('%${byte.toRadixString(16).toUpperCase().padLeft(2, '0')}');
    }
  }
  return encoded.toString();
}

/// Decodes `%XX` sequences; everything else is taken as written. `+` is not a space.
String _decode(String name, String text) {
  final refused = FormatException('$name is not percent-encoded UTF-8');
  final bytes = utf8.encode(text);
  final decoded = <int>[];
  for (var at = 0; at < bytes.length;) {
    if (bytes[at] == 0x25) {
      if (at + 3 > bytes.length) throw refused;
      final hex = String.fromCharCodes(bytes.sublist(at + 1, at + 3));
      if (!RegExp(r'^[0-9A-Fa-f]{2}$').hasMatch(hex)) throw refused;
      decoded.add(int.parse(hex, radix: 16));
      at += 3;
    } else {
      decoded.add(bytes[at]);
      at += 1;
    }
  }
  try {
    return utf8.decode(decoded);
  } on FormatException {
    throw refused;
  }
}
