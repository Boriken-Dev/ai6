import 'dart:convert';

/// What a build is called and the colour it is known by.
final class AppBrand {
  /// A colour is `#RRGGBB` or an integer `0xRRGGBB`. [mark] is what the program draws as the brand's mark: nothing
  /// here reads it. [names] are the application's own `{name}`s in words, such as its command line program's.
  const AppBrand({
    required this.name,
    String? shortName,
    Object? accent,
    Object? accentOnDark,
    this.mark,
    Map<String, String> names = const {},
  }) : _shortName = shortName,
       _accent = accent,
       _accentOnDark = accentOnDark,
       _names = names;

  /// [or] with what the build defines: `BRAND_NAME`, `BRAND_SHORT_NAME`, `BRAND_ACCENT`, `BRAND_ACCENT_ON_DARK` and
  /// `BRAND_NAMES` (a JSON object of texts), given by `--dart-define` or `--dart-define-from-file`. A new name is also
  /// the short one unless that is given, a new accent also the dark one; `BRAND_NAMES` replaces single ones of [names];
  /// a definition that is not of its kind changes nothing, nor does a `brand` or a `short` among the names.
  factory AppBrand.ofBuild({required AppBrand or}) {
    const name = String.fromEnvironment('BRAND_NAME');
    const short = String.fromEnvironment('BRAND_SHORT_NAME');
    const names = String.fromEnvironment('BRAND_NAMES');
    final accent = _hexOrNull(const String.fromEnvironment('BRAND_ACCENT'));
    final dark = _hexOrNull(
      const String.fromEnvironment('BRAND_ACCENT_ON_DARK'),
    );
    return AppBrand(
      name: name.isEmpty ? or.name : name,
      shortName: short.isNotEmpty
          ? short
          : (name.isEmpty ? or._shortName : null),
      accent: accent ?? or._accent,
      accentOnDark: dark ?? (accent == null ? or._accentOnDark : null),
      mark: or.mark,
      names: names.isEmpty ? or._names : {...or._names, ..._texts(names)},
    );
  }

  /// What a person reads for the application.
  final String name;

  final String? _shortName;
  final Object? _accent;
  final Object? _accentOnDark;
  final Map<String, String> _names;

  final Object? mark;

  /// The name where room is short; [name] when none is given.
  String get shortName => _shortName ?? name;

  /// The accent as opaque `0xFFRRGGBB`, or null for none. Throws [ArgumentError] on what is not a colour.
  int? get accent => _colour(_accent);

  /// The accent on a dark ground; [accent] when none is given.
  int? get accentOnDark => _colour(_accentOnDark) ?? accent;

  /// What `{name}` in a text stands for, beside `{brand}` and `{short}`. Throws [ArgumentError] where one of those two
  /// is among them.
  Map<String, String> get names {
    for (final own in const ['brand', 'short']) {
      if (_names.containsKey(own)) {
        throw ArgumentError.value(own, 'names', "is the brand's own");
      }
    }
    return _names;
  }

  static final _hex = RegExp(r'^#[0-9a-fA-F]{6}$');

  static String? _hexOrNull(String value) =>
      _hex.hasMatch(value) ? value : null;

  static Map<String, String> _texts(String json) {
    try {
      return {
        if (jsonDecode(json) case final Map<String, Object?> object)
          for (final MapEntry(:key, :value) in object.entries)
            // The brand's own two would stop the program at its first word.
            if (value is String && key != 'brand' && key != 'short') key: value,
      };
    } on FormatException {
      return const {};
    }
  }

  static int? _colour(Object? value) => switch (value) {
    null => null,
    int() => 0xFF000000 | (value & 0xFFFFFF),
    String() when _hex.hasMatch(value) =>
      0xFF000000 | int.parse(value.substring(1), radix: 16),
    _ => throw ArgumentError.value(value, 'colour', 'not #RRGGBB or 0xRRGGBB'),
  };
}
