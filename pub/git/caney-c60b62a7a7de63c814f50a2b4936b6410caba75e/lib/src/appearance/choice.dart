import 'package:material_ui/material_ui.dart' show ThemeMode, immutable;

/// What the person chose of the look, the mode and the language, each empty where nothing was chosen. What is stored
/// is kept as written, known or not.
@immutable
final class AppearanceChoice {
  const AppearanceChoice({this.look = '', this.mode = '', this.language = ''});

  /// From the three keys of [toMap]; what is missing or not text is empty.
  factory AppearanceChoice.fromMap(Map<String, Object?> map) {
    String read(String key) => switch (map[key]) {
      final String value => value,
      _ => '',
    };
    return AppearanceChoice(
      look: read('look'),
      mode: read('mode'),
      language: read('language'),
    );
  }

  /// A look's id.
  final String look;

  /// `system`, `light` or `dark`; empty is the app's default.
  final String mode;

  /// A language tag, such as `es` or `pt-BR`.
  final String language;

  /// [mode] as Flutter has it: the system's where it is empty or a word this does not know. What an empty or unknown
  /// one shows in an app is `Appearance.mode`.
  ThemeMode get themeMode => switch (mode) {
    'light' => ThemeMode.light,
    'dark' => ThemeMode.dark,
    _ => ThemeMode.system,
  };

  Map<String, String> toMap() => {
    'look': look,
    'mode': mode,
    'language': language,
  };

  AppearanceChoice copyWith({
    String? look,
    ThemeMode? mode,
    String? language,
  }) => AppearanceChoice(
    look: look ?? this.look,
    mode: mode?.name ?? this.mode,
    language: language ?? this.language,
  );

  @override
  bool operator ==(Object other) =>
      other is AppearanceChoice &&
      other.look == look &&
      other.mode == mode &&
      other.language == language;

  @override
  int get hashCode => Object.hash(look, mode, language);

  @override
  String toString() => 'AppearanceChoice($look, $mode, $language)';
}
