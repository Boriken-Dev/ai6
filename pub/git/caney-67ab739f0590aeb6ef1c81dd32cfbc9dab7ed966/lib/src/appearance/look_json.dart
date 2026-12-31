import 'dart:convert';

import 'package:caney_core/caney_core.dart';
import 'package:material_ui/material_ui.dart';

import '../look/look_tokens.dart';
import '../shell/shell_look.dart';
import 'app_look.dart';
import 'look_side.dart';

typedef _Tell = void Function(String path, Object? value);

// The most characters of a look's name and of the line about it: more would push a settings page apart.
const _labelLength = 60, _descriptionLength = 200;

// The keys caney says its own words under; of `look.`, a look read here may give its own.
const _caneys = [
  'appearance.',
  'shell.',
  'signin.',
  'elsewhere.',
  'plot.',
  'look.',
  'language.',
];

/// [AppLook.fromJson].
AppLook lookFromJson(
  Object? json,
  AppLook base, {
  required String? id,
  required bool trustWords,
  required void Function(String path, Object? value)? onUnknown,
}) {
  final decoded = json is String ? jsonDecode(json) : json;
  if (decoded is! Map) {
    throw const FormatException('A look is a JSON object.');
  }
  final from = _Entries(decoded, '', onUnknown);
  final sent = from.take('id', _name);
  final own = id ?? sent ?? base.id;
  final label =
      from.take('label', (value) => _line(value, _labelLength)) ?? base.label;
  final description =
      from.take('description', (value) => _line(value, _descriptionLength)) ??
      base.description;
  final light = from.object('light');
  final lightSide = light == null ? base.light : _side(light, base.light);
  final dark = from.object('dark');
  final darkSide = dark == null ? base.dark : _side(dark, base.dark);
  WordPack? pack(String entry) => trustWords
      ? from.take(entry, WordPack.parse)
      : _words(from, entry, own, description);
  final words = pack('words') ?? pack('text');
  from.tellTheRest();
  return AppLook(
    id: own,
    label: label,
    light: lightSide,
    dark: darkSide,
    description: description,
    words: words ?? base.words,
    refine: base.refine,
    componentThemes: base.componentThemes,
    brandable: base.brandable,
  );
}

/// The pack at [entry] without what words from outside may not say, each told by its path; null where nothing is left.
WordPack? _words(_Entries from, String entry, String id, String? description) {
  final value = from.remove(entry);
  if (value == null) return null;
  Object? sent = value;
  if (sent is String) {
    try {
      sent = jsonDecode(sent);
    } on FormatException {
      // Not a pack, as `parse` then says.
    }
  }
  var leftOut = false;
  if (sent case {'strings': final Map<Object?, Object?> tables}) {
    final strings = <Object?, Object?>{};
    for (final MapEntry(key: language, value: table) in tables.entries) {
      if (table is! Map) continue;
      final kept = <Object?, Object?>{};
      for (final MapEntry(:key, value: text) in table.entries) {
        if (key is! String || text is! String) continue;
        final said = _outside(key, text, id, description);
        if (said == null) {
          leftOut = true;
          from.tell('$entry.strings.$language.$key', text);
        } else {
          kept[key] = said;
        }
      }
      strings[language] = kept;
    }
    sent = {...sent as Map, 'strings': strings};
  }
  final read = WordPack.parse(sent);
  // Each text that was left out has been told already.
  if (read == null && !leftOut) from.tell(entry, value);
  return read;
}

/// [text] as words from outside may say it under [key], or null: they are not to take a button's words away, nor to
/// say in caney's place what is safe, refused or set by an organisation.
String? _outside(String key, String text, String id, String? description) {
  if (text.trim().isEmpty) return null;
  final name = 'look.$id.';
  if (!key.startsWith(name) && _caneys.any(key.startsWith)) return null;
  if (key == '${name}name') return _line(text, _labelLength);
  if (key == description) return _line(text, _descriptionLength);
  return text;
}

final _break = RegExp(r'[\n\r\v\f\u0085\u2028\u2029]');

/// The first line of [value] that has something on it, trimmed and of at most [most] characters, none cut through;
/// null where nothing is left.
String? _line(Object value, int most) {
  if (value is! String) return null;
  final kept = StringBuffer();
  var length = 0;
  for (final character in value.trim().split(_break).first.characters) {
    length += character.runes.length;
    if (length > most) break;
    kept.write(character);
  }
  final line = kept.toString().trim();
  return line.isEmpty ? null : line;
}

/// One side, read in the order `toJson` writes it.
LookSide _side(_Entries from, LookSide base) {
  final colors = from.object('colors');
  // A colour text is drawn in or on is solid: `checkLook` measures it as if it were.
  Color? solid(String name) => colors?.take(name, _solid);
  Color? any(String name) => colors?.take(name, _colour);
  var tokens = base.tokens.copyWith(
    bg: solid('bg'),
    surface: solid('surface'),
    raised: solid('raised'),
    border: any('border'),
    text: solid('text'),
    muted: solid('muted'),
    accent: solid('accent'),
    onAccent: solid('onAccent'),
    success: solid('success'),
    warning: solid('warning'),
    danger: solid('danger'),
  );
  final focus = solid('focus');
  // `toJson` writes the accent where a side has no focus colour of its own: read back as one, it would be one.
  tokens = focus == tokens.accent
      ? followingAccent(tokens)
      : tokens.copyWith(focus: focus);
  tokens = tokens.copyWith(
    scrim: any('scrim'),
    onScrim: solid('onScrim'),
    plate: any('plate'),
  );
  colors?.tellTheRest();

  final shell = from.object('shell');
  final rail = shell?.take('rail', _solid);
  final bar = shell?.take('bar', _solid);
  final selected = shell?.take('selected', _colour);
  final onSelected = shell?.take('onSelected', _solid);
  final selectedIcon = shell?.take('selectedIcon', _solid);
  shell?.tellTheRest();

  final sizes = from.object('sizes');
  double? size(String name, double least, double most) => sizes?.take(
    name,
    (value) => value is num && !value.isNaN
        ? value.toDouble().clamp(least, most)
        : null,
  );
  tokens = tokens.copyWith(
    radius: size('radius', 0, 64),
    controlRadius: size('controlRadius', 0, 64),
    gap: size('gap', 0, 64),
    padding: size('padding', 0, 64),
  );
  // No narrower than what is in them can be pressed, nor so wide that no page is left.
  final iconRailWidth = size('iconRailWidth', 40, 160);
  final namedRailWidth = size('namedRailWidth', 56, 240);
  final railWidth = size('railWidth', 120, 480);
  final barHeight = size('barHeight', 32, 128);
  final rowHeight = size('rowHeight', 24, 96);
  final rowGap = size('rowGap', 0, 32);
  final toolIconSize = size('toolIconSize', 12, 32);
  sizes?.tellTheRest();
  final density = from.take('density', _density);
  if (density != null) tokens = withDensity(tokens, density.$1);
  final strict = from.take('strict', (value) => value is bool ? value : null);
  from.tellTheRest();

  final given = <Object?>[
    rail,
    bar,
    selected,
    onSelected,
    selectedIcon,
    iconRailWidth,
    namedRailWidth,
    railWidth,
    barHeight,
    rowHeight,
    rowGap,
    toolIconSize,
  ].any((value) => value != null);
  // What the base draws in colours of its own does not go with others.
  final coloured = [
    ...?colors?.taken,
    ...?shell?.taken,
  ].any((value) => value is Color);
  var ground = base.shell;
  if (coloured && ground != null) ground = _plain(ground);
  // A shell the base derives from its colours is derived from these, where nothing of it is given.
  if (given) {
    ground = (ground ?? ShellLook.fromLook(tokens)).copyWith(
      rail: rail,
      bar: bar,
      selected: selected,
      onSelected: onSelected,
      selectedIcon: selectedIcon,
      iconRailWidth: iconRailWidth,
      namedRailWidth: namedRailWidth,
      railWidth: railWidth,
      barHeight: barHeight,
      rowHeight: rowHeight,
      rowGap: rowGap,
      toolIconSize: toolIconSize,
    );
  }
  return base.copyWith(tokens: tokens, shell: ground, strict: strict);
}

/// [shell] without the decoration and the text styles of its own: `copyWith` cannot take them away.
ShellLook _plain(ShellLook shell) => ShellLook(
  rail: shell.rail,
  bar: shell.bar,
  selected: shell.selected,
  onSelected: shell.onSelected,
  selectedIcon: shell.selectedIcon,
  iconRailWidth: shell.iconRailWidth,
  namedRailWidth: shell.namedRailWidth,
  railWidth: shell.railWidth,
  barHeight: shell.barHeight,
  railPadding: shell.railPadding,
  rowHeight: shell.rowHeight,
  rowGap: shell.rowGap,
  toolIconSize: shell.toolIconSize,
  briefPadding: shell.briefPadding,
);

/// The entries of one object, taken by name; what is left is what was not known.
class _Entries {
  _Entries(Map<Object?, Object?> object, this._path, this._tell)
    : _left = {
        for (final MapEntry(:key, :value) in object.entries) '$key': value,
      };

  final Map<String, Object?> _left;
  final String _path;
  final _Tell? _tell;

  /// What was made of the entries taken.
  final taken = <Object>[];

  /// What [read] makes of the entry [name]; null where there is none, or one it makes nothing of, which is told.
  T? take<T>(String name, T? Function(Object value) read) {
    final value = remove(name);
    if (value == null) return null;
    final made = read(value);
    if (made == null) {
      tell(name, value);
    } else {
      taken.add(made);
    }
    return made;
  }

  /// The entry [name] as it is, no longer among what is left.
  Object? remove(String name) => _left.remove(name);

  void tell(String name, Object? value) => _tell?.call('$_path$name', value);

  _Entries? object(String name) => take(
    name,
    (value) => value is Map ? _Entries(value, '$_path$name.', _tell) : null,
  );

  /// Tells what was not taken, once.
  void tellTheRest() {
    for (final MapEntry(:key, :value) in _left.entries) {
      _tell?.call('$_path$key', value);
    }
    _left.clear();
  }
}

String? _name(Object value) =>
    value is String && value.isNotEmpty ? value : null;

/// The density of `{"horizontal", "vertical"}` or, for `adaptive`, none: in a record, as none is a value here.
(VisualDensity?,)? _density(Object value) {
  if (value == 'adaptive') return (null,);
  if (value case {'horizontal': final num across, 'vertical': final num down}
      when value.length == 2 && !across.isNaN && !down.isNaN) {
    double held(num of) => of.toDouble().clamp(
      VisualDensity.minimumDensity,
      VisualDensity.maximumDensity,
    );
    return (VisualDensity(horizontal: held(across), vertical: held(down)),);
  }
  return null;
}

final _hex = RegExp(r'^#(?:[0-9a-fA-F]{6}|[0-9a-fA-F]{8})$');

/// `#RRGGBB` or `#AARRGGBB`.
Color? _colour(Object value) {
  if (value is! String || !_hex.hasMatch(value)) return null;
  final digits = value.substring(1);
  return Color(int.parse(digits.length == 6 ? 'ff$digits' : digits, radix: 16));
}

Color? _solid(Object value) {
  final colour = _colour(value);
  return colour == null || colour.a < 1 ? null : colour;
}
