/// One key, with the modifiers held: [key] is its canonical name (`K`, `Enter`, `PageUp`, `F5`, `,`).
///
/// [parse] reads the text a person writes for a shortcut. [toString] writes text that [parse] reads back.
final class Chord {
  const Chord(
    this.key, {
    this.control = false,
    this.meta = false,
    this.shift = false,
    this.alt = false,
  });

  /// Canonical name: a letter `A` to `Z`, a digit, `F1` to `F24`, or `Esc`, `Tab`, `Space`, `Enter`,
  /// `Backspace`, `Delete`, `Home`, `End`, `PageUp`, `PageDown`, `Up`, `Down`, `Left`, `Right`,
  /// `,`, `.`, `/`, `` ` ``, `=`, `-`.
  final String key;

  final bool control;

  /// Command, the key a Mac labels ⌘.
  final bool meta;
  final bool shift;
  final bool alt;

  /// A key pressed with none of [control], [meta], [shift] and [alt].
  bool get alone => !control && !meta && !shift && !alt;

  /// [text] as a chord, or null when it is not one.
  ///
  /// Modifiers and a key, joined by `+`, in any case, with space around `+` ignored. Modifiers are
  /// `Ctrl` (`Control`), `Cmd` (`Command`, `Meta`, `⌘`), `Shift` (`⇧`), `Alt` (`Option`) and `Mod`.
  /// `Mod` is meta when [apple] is set, and control otherwise. The key is a letter, a digit, `F1` to
  /// `F24`, or a name below; these names too: `escape`, `return`, `del`, `arrowup` and the other
  /// arrows, `comma`, `period`, `slash`, `backquote`, `equal`, `minus`.
  static Chord? parse(String text, {required bool apple}) {
    final parts = [
      for (final part in text.split('+'))
        if (part.trim().isNotEmpty) part.trim().toLowerCase(),
    ];
    if (parts.isEmpty) return null;
    var control = false, meta = false, shift = false, alt = false;
    for (final name in parts.take(parts.length - 1)) {
      switch (name) {
        case 'ctrl' || 'control':
          control = true;
        case 'cmd' || 'command' || 'meta' || '⌘':
          meta = true;
        case 'mod':
          if (apple) {
            meta = true;
          } else {
            control = true;
          }
        case 'shift' || '⇧':
          shift = true;
        case 'alt' || 'option':
          alt = true;
        default:
          return null;
      }
    }
    final key = _canonical(parts.last);
    if (key == null) return null;
    return Chord(key, control: control, meta: meta, shift: shift, alt: alt);
  }

  @override
  bool operator ==(Object other) =>
      other is Chord &&
      other.key == key &&
      other.control == control &&
      other.meta == meta &&
      other.shift == shift &&
      other.alt == alt;

  @override
  int get hashCode => Object.hash(key, control, meta, shift, alt);

  /// `Ctrl+Shift+K`, `Cmd+K`, `PageUp`. Modifiers are control, meta, alt, then shift.
  @override
  String toString() => [
    if (control) 'Ctrl',
    if (meta) 'Cmd',
    if (alt) 'Alt',
    if (shift) 'Shift',
    key,
  ].join('+');
}

/// [text] as it is shown: `Mod` written `Ctrl`, or, when [apple] is set, each chord in Apple's
/// symbols and order (`⌃⌥⇧⌘`, then the key: `Ctrl+Mod+I` is `⌃⌘I`). A letter key is upper case.
/// Text that is not a chord is left in place, so a sentence with a chord in it can be passed whole.
String chordLabel(String text, {required bool apple}) => apple
    ? text.replaceAllMapped(_chordIn, (found) {
        final names = {
          for (final name in found[1]!.toLowerCase().split('+')) name.trim(),
        };
        final key = found[2]!;
        return [
          if (names.contains('ctrl') || names.contains('control')) '⌃',
          if (names.contains('alt') || names.contains('option')) '⌥',
          if (names.contains('shift') || names.contains('⇧')) '⇧',
          if (names.any(const {'cmd', 'command', 'meta', 'mod', '⌘'}.contains))
            '⌘',
          key.length == 1 ? key.toUpperCase() : key,
        ].join();
      })
    : text.replaceAllMapped(RegExp(r'\bMod\b'), (_) => 'Ctrl');

final _chordIn = RegExp(
  r'((?:(?:\b(?:ctrl|control|cmd|command|meta|mod|shift|alt|option)|[⌘⇧])\s*\+\s*)+)([^\s+]+)',
  caseSensitive: false,
);

const _names = {
  'esc': 'Esc',
  'escape': 'Esc',
  'tab': 'Tab',
  'space': 'Space',
  'enter': 'Enter',
  'return': 'Enter',
  'backspace': 'Backspace',
  'delete': 'Delete',
  'del': 'Delete',
  'home': 'Home',
  'end': 'End',
  'pageup': 'PageUp',
  'pagedown': 'PageDown',
  'up': 'Up',
  'arrowup': 'Up',
  'down': 'Down',
  'arrowdown': 'Down',
  'left': 'Left',
  'arrowleft': 'Left',
  'right': 'Right',
  'arrowright': 'Right',
  ',': ',',
  'comma': ',',
  '.': '.',
  'period': '.',
  '/': '/',
  'slash': '/',
  '`': '`',
  'backquote': '`',
  '=': '=',
  'equal': '=',
  '-': '-',
  'minus': '-',
};

String? _canonical(String name) {
  if (name.length == 1) {
    final code = name.codeUnitAt(0);
    if (code >= 0x61 && code <= 0x7a) return String.fromCharCode(code - 0x20);
    if (code >= 0x30 && code <= 0x39) return name;
  }
  if (RegExp(r'^f([1-9]|1[0-9]|2[0-4])$').hasMatch(name)) {
    return 'F${name.substring(1)}';
  }
  return _names[name];
}
