import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import 'arrow_keys.dart' show ArrowKeysState;
import 'chord_id.dart';
import 'key_claims.dart';
import 'turning.dart';

bool get _onMac => defaultTargetPlatform == TargetPlatform.macOS;

/// A shortcut with the modifier this platform uses: Command on a Mac, Control elsewhere.
SingleActivator chord(
  LogicalKeyboardKey key, {
  bool shift = false,
  bool alt = false,
}) => SingleActivator(
  key,
  control: !_onMac,
  meta: _onMac,
  shift: shift,
  alt: alt,
);

/// One keyboard shortcut: what it does and its default keys.
///
/// The keys are chord text: modifiers and a key joined by `+` (`Mod+K`, `Ctrl+Shift+P`, `Alt+B`,
/// `Esc`, `J`). `Mod` is Command on a Mac and Control elsewhere. Modifiers are `Ctrl`,
/// `Cmd` (or `Command`, `Meta`, `⌘`), `Shift` (`⇧`), `Alt` (`Option`) and `Mod`. Keys are letters,
/// digits, `,` `.` `/` `` ` `` `=` `-`, and the names `Esc`, `Tab`, `Space`, `Enter`,
/// `Backspace`, `Delete`, `Home`, `End`, `PageUp`, `PageDown`, `Up`, `Down`, `Left`, `Right`
/// and `F1` to `F24`.
///
/// [also] are keys pressed alone that do the same as the chord, any keys, as a television's remote
/// has them. A `Set` of keys cannot be a constant, so a spec with it is none either.
@immutable
class ShortcutSpec {
  /// A shortcut with chord text [keys], with [also], or with both, that an app binds to an action.
  const ShortcutSpec({
    required this.id,
    required this.what,
    this.keys,
    this.also = const {},
    this.repeats = true,
    this.reserved = false,
  }) : shown = null,
       anywhere = false;

  /// A line for the help sheet that is not a binding: [shown] is its keys as text, with `Mod`
  /// standing for Command or Control (`Mod+V in a message`).
  const ShortcutSpec.note({
    required this.id,
    required this.what,
    required String this.shown,
  }) : keys = null,
       also = const {},
       repeats = true,
       reserved = false,
       anywhere = false;

  /// A shortcut that works while the person is in another program too: `AnywhereKeys` (`anywhere_keys.dart`) asks the system for it. It takes the
  /// keys from every program, so give no [keys] and let the person choose them ([ShortcutSettings]), or keys that nobody else uses.
  const ShortcutSpec.anywhere({required this.id, required this.what, this.keys})
    : shown = null,
      also = const {},
      repeats = true,
      reserved = false,
      anywhere = true;

  /// What the app binds the action by.
  final String id;

  /// What it does, in the words the help sheet shows.
  final String what;

  /// The default chord text; null for a note, for one that has [also] alone or nothing, and for one that works in every
  /// program and has none until the person gives it some.
  final String? keys;

  /// Keys pressed with no Control, Shift, Alt or Meta that do the same, whatever the person makes of [keys]. They are not
  /// shown to the person, nor changed by them, and no other shortcut may have one.
  final Set<LogicalKeyboardKey> also;

  /// Whether a held key acts again and again. With false it acts once, and the repeats of a press it took reach nothing,
  /// wherever the focus goes meanwhile.
  final bool repeats;

  /// The text of a note; null for a binding.
  final String? shown;

  /// Whether the shortcut fires although `leaveTo` of [ShortcutTable.bindings] keeps the keys for the
  /// focused widget: a chord the app keeps for itself over a widget that takes every key.
  final bool reserved;

  /// Whether it is to work in every program.
  final bool anywhere;
}

/// The shortcuts of an app as one table: the activators to bind, and the keys to show in help and
/// settings, with the person's own keys over the defaults.
///
/// [overrides] map a shortcut's id to chord text (`palette: Ctrl+Shift+K`), or to [none]. One that is blank
/// is the default; one that is not a chord, names no shortcut, names a note or one the person sees no keys of,
/// or takes a key that is in another's [ShortcutSpec.also] is skipped and listed in [rejected], and the default stays.
///
/// Two shortcuts that claim one key, one of them by its `also`, are an assertion.
class ShortcutTable {
  /// The override of a shortcut that the person took the keys from: it has none, whatever its default is.
  static const none = 'none';

  ShortcutTable(
    Iterable<ShortcutSpec> specs, {
    Map<String, String> overrides = const {},
  }) : specs = List.unmodifiable(specs) {
    final ids = <String>{};
    for (final spec in this.specs) {
      assert(ids.add(spec.id), 'two shortcuts have the id "${spec.id}"');
      final keys = spec.keys;
      if (keys == null) {
        _entries[spec.id] = _Entry(null, _label(spec.shown ?? ''));
        continue;
      }
      final activator = parse(keys);
      assert(
        activator != null,
        'the keys "$keys" of "${spec.id}" are not a chord',
      );
      _entries[spec.id] = _Entry(activator, _label(keys));
    }
    assert(() {
      for (final spec in this.specs) {
        for (final key in spec.also) {
          for (final other in this.specs) {
            final held = _entries[other.id]!.activator;
            if (other.id != spec.id &&
                (other.also.contains(key) ||
                    (held != null &&
                        chordAlone(held) &&
                        held.trigger == key))) {
              throw AssertionError(
                '"${spec.id}" and "${other.id}" both claim the key ${key.keyLabel}',
              );
            }
          }
        }
      }
      return true;
    }());
    final bindable = {
      for (final spec in this.specs)
        if (spec.shown == null && (spec.keys != null || spec.anywhere)) spec.id,
    };
    for (final MapEntry(:key, :value) in overrides.entries) {
      final text = value.trim();
      if (!bindable.contains(key)) {
        _rejected.add(key);
      } else if (text.isNotEmpty) {
        final activator = parse(text);
        if (text == none) {
          _entries[key] = const _Entry(null, '');
          _overrides[key] = none;
        } else if (activator == null || _alsoHolder(activator, key) != null) {
          _rejected.add(key);
        } else {
          _entries[key] = _Entry(activator, _label(text));
          _overrides[key] = text;
        }
      }
    }
  }

  /// Every shortcut, in order.
  final List<ShortcutSpec> specs;

  final _entries = <String, _Entry>{};
  final _rejected = <String>[];
  final _overrides = <String, String>{};

  /// The person's own keys by id, without those that were skipped: what an app keeps.
  Map<String, String> get overrides => Map.unmodifiable(_overrides);

  /// The ids of overrides that were skipped.
  List<String> get rejected => List.unmodifiable(_rejected);

  /// The activator of [id], with the person's keys; null for a note, for one with no keys and for an id that is not here.
  SingleActivator? activator(String id) => _entries[id]?.activator;

  /// The keys of [id] as text to show, a chord in Apple's symbols on a Mac (`⌃⌘I`); empty where it has none, null for an id
  /// that is not here.
  String? keys(String id) => _entries[id]?.label;

  /// Each shortcut's keys and what it does, in order, for a help sheet.
  List<({String keys, String what})> get help => [
    for (final spec in specs)
      if (_entries[spec.id]!.label case final keys when keys.isNotEmpty)
        (keys: keys, what: spec.what),
  ];

  /// The bindings for a `CallbackShortcuts` of the shortcuts that have an action in [actions]
  /// (by id), each by its chord and by the keys of its [ShortcutSpec.also]. Two shortcuts with the same
  /// keys are bound once, to the later one.
  ///
  /// A key with no Control, Command or Alt that types or edits (`J`, `?`, `Enter`, `Tab`, an arrow, a
  /// remote's OK) does not fire while a text field has the focus, so typing and editing are not taken.
  /// Chords, `Esc`, the function keys and keys such as Channel Up or Guide fire there.
  ///
  /// A chord with Control and Alt does not fire for a character typed with AltGr, which Windows
  /// reports as Control and Alt (`@` on a German keyboard).
  ///
  /// [leaveTo] is told the context of the widget that has the focus; when it answers true no
  /// shortcut of the table fires and the key goes on to that widget (a terminal, which takes
  /// `Ctrl+K` for itself), but one marked [ShortcutSpec.reserved].
  Map<ShortcutActivator, VoidCallback> bindings(
    Map<String, VoidCallback> actions, {
    bool Function(BuildContext focused)? leaveTo,
  }) => _callbacks(_pressed(_bound(actions, leaveTo)));

  /// The [bindings] of [actions], and which of them a key event is ([BoundShortcuts.specOf]).
  ///
  /// A shortcut marked [ShortcutSpec.reserved] fires although [leaveTo] answers true. Keep the result as
  /// long as the bindings live: it remembers what each key held down was.
  BoundShortcuts bind(
    Map<String, VoidCallback> actions, {
    bool Function(BuildContext focused)? leaveTo,
  }) => BoundShortcuts._(_pressed(_bound(actions, leaveTo)));

  List<_Bound<A>> _bound<A>(
    Map<String, A> actions,
    bool Function(BuildContext focused)? leaveTo,
  ) {
    final byKeys = <Object, _Bound<A>>{};
    for (final spec in specs) {
      final action = actions[spec.id];
      if (action == null) continue;
      for (final chord in [
        ?_entries[spec.id]!.activator,
        for (final key in spec.also) SingleActivator(key),
      ]) {
        final typed = _isTyped(chord);
        final kept = spec.reserved ? null : leaveTo;
        byKeys[chordId(chord)] = (
          activator: typed || kept != null || (chord.control && chord.alt)
              ? _Guarded(chord, outsideFields: typed, leaveTo: kept)
              : chord,
          chord: chord,
          action: action,
          spec: spec,
        );
      }
    }
    return [...byKeys.values];
  }

  // A shortcut without repeats spends the key of the press it takes: as its action runs, not as it is asked about.
  // Android's Back acts once a press whatever the spec says, and is spent so that its release is taken too.
  static List<_Bound<VoidCallback>> _pressed(
    List<_Bound<VoidCallback>> bound,
  ) => [
    for (final one in bound)
      one.spec.repeats && !androidBackKey(one.chord.trigger) ? one : _once(one),
  ];

  static _Bound<VoidCallback> _once(_Bound<VoidCallback> bound) {
    final once = _Once(bound.activator);
    return (
      activator: once,
      chord: bound.chord,
      action: () {
        // None where the app calls the action itself.
        if (once.taken case final key?) {
          once.taken = null;
          spendKey(key);
        }
        bound.action();
      },
      spec: bound.spec,
    );
  }

  /// What `Focus.onKeyEvent` takes, for actions that answer whether the key was theirs: with true it is
  /// handled, with false it is [KeyEventResult.ignored] and goes on, as an arrow does to the next control.
  /// A key that no action has is ignored, and so is every key-up.
  ///
  /// The rules of [bindings] hold, `also` and `leaveTo` included. A shortcut without repeats
  /// ([ShortcutSpec.repeats]) does not run its action for a repeat, and where the action answered true
  /// for the press, its repeats reach nothing. The handler may be made anew at each build.
  FocusOnKeyEventCallback handler(
    Map<String, bool Function()> actions, {
    bool Function(BuildContext focused)? leaveTo,
  }) {
    final bound = _bound(actions, leaveTo);
    KeyEventResult handle(FocusNode node, KeyEvent event) {
      if (event is KeyUpEvent) return KeyEventResult.ignored;
      for (final (:activator, chord: _, :action, :spec) in bound) {
        // A repeat that comes here is of a press that was not taken.
        final once = !spec.repeats || androidBackKey(event.logicalKey);
        if (event is KeyRepeatEvent && once) continue;
        if (!activator.accepts(event, HardwareKeyboard.instance)) continue;
        final before = ArrowKeysState.nextFocus();
        // Spent before the action, which may throw.
        if (once) spendKey(event.physicalKey);
        if (action()) {
          noteHandledArrow(node, before, event);
          return KeyEventResult.handled;
        }
        if (once) unspendKey(event.physicalKey);
        break;
      }
      return KeyEventResult.ignored;
    }

    handlerAnswers[handle] = (event) => bound.any(
      (one) => one.activator.accepts(event, HardwareKeyboard.instance),
    );
    return handle;
  }

  /// Chord text, or a line with some in it, as [keys] shows it on this platform: for keys that are
  /// not in a table.
  static String shown(String text) => _label(text);

  // The shortcut, other than [except], that has the chord's key in its `also`.
  ShortcutSpec? _alsoHolder(SingleActivator chord, String? except) {
    if (!chordAlone(chord)) return null;
    for (final spec in specs) {
      if (spec.id != except && spec.also.contains(chord.trigger)) return spec;
    }
    return null;
  }

  /// The shortcut that has the keys of the chord text [keys], as its chord or in its [ShortcutSpec.also], other than
  /// [except]; null when they are free.
  ShortcutSpec? takenBy(String keys, {String? except}) {
    final wanted = parse(keys);
    if (wanted == null) return null;
    if (_alsoHolder(wanted, except) case final holder?) return holder;
    for (final spec in specs) {
      final held = _entries[spec.id]!.activator;
      if (spec.id != except &&
          held != null &&
          chordId(held) == chordId(wanted)) {
        return spec;
      }
    }
    return null;
  }

  /// The chord text of [event]'s key with the modifiers held now, or null when a chord cannot say it: a modifier alone, or a key
  /// that has no name in chord text (see [ShortcutSpec]).
  static String? chordOf(KeyEvent event) {
    final key = _nameOf(event.logicalKey);
    if (key == null) return null;
    final held = HardwareKeyboard.instance;
    return [
      if (held.isControlPressed) 'Ctrl',
      if (held.isMetaPressed) 'Cmd',
      if (held.isAltPressed) 'Alt',
      if (held.isShiftPressed) 'Shift',
      key,
    ].join('+');
  }

  /// [text] as an activator, or null when it is not chord text (see [ShortcutSpec]).
  static SingleActivator? parse(String text) {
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
          if (_onMac) {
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
    final key = _keyNamed(parts.last);
    if (key == null) return null;
    return SingleActivator(
      key,
      control: control,
      meta: meta,
      shift: shift,
      alt: alt,
    );
  }
}

typedef _Bound<A> = ({
  ShortcutActivator activator,
  SingleActivator chord,
  A action,
  ShortcutSpec spec,
});

/// A table's shortcuts bound to actions ([ShortcutTable.bind]): the [bindings] for a
/// `CallbackShortcuts`, and [specOf], which a widget that takes every key asks in its key handler.
final class BoundShortcuts {
  BoundShortcuts._(this._bound)
    : bindings = Map.unmodifiable(_callbacks(_bound));

  final List<_Bound<VoidCallback>> _bound;

  /// The activators and actions, for a `CallbackShortcuts` above the widgets.
  final Map<ShortcutActivator, VoidCallback> bindings;

  final _held = <PhysicalKeyboardKey, ShortcutSpec?>{};

  /// The shortcut [event] belongs to, or null when the key is the focused widget's. With one, answer
  /// [KeyEventResult.ignored] and do not run it: [bindings] above the widget does, and it would run twice.
  ///
  /// The answer is given at the key-down by the rules of [bindings] (AltGr, a typed key in a text
  /// field, `leaveTo`, [ShortcutSpec.reserved], the person's keys), kept by the physical key, and
  /// given again for its repeats and its key-up, whatever the modifiers did since. The repeats of a
  /// shortcut without repeats reach no widget, so none is asked about. Each key-down is
  /// judged anew, so a key let go in another window leaves nothing behind. A key-up whose key-down
  /// was not asked about is null.
  ShortcutSpec? specOf(KeyEvent event) {
    final key = event.physicalKey;
    return switch (event) {
      KeyUpEvent() => _held.remove(key),
      KeyRepeatEvent() when _held.containsKey(key) => _held[key],
      _ => _held[key] = _match(event),
    };
  }

  ShortcutSpec? _match(KeyEvent event) {
    for (final (:activator, chord: _, action: _, :spec) in _bound) {
      final triggers = activator.triggers;
      if (triggers != null && !triggers.contains(event.logicalKey)) continue;
      if (activator.accepts(event, HardwareKeyboard.instance)) return spec;
    }
    return null;
  }
}

Map<ShortcutActivator, VoidCallback> _callbacks(
  List<_Bound<VoidCallback>> bound,
) => {
  for (final (:activator, chord: _, :action, spec: _) in bound)
    activator: action,
};

class _Entry {
  const _Entry(this.activator, this.label);

  final SingleActivator? activator;
  final String label;
}

String _label(String text) => _onMac
    ? _apple(text)
    : text.replaceAllMapped(RegExp(r'\bMod\b'), (_) => 'Ctrl');

final _chordIn = RegExp(
  r'((?:(?:\b(?:ctrl|control|cmd|command|meta|mod|shift|alt|option)|[⌘⇧])\s*\+\s*)+)([^\s+]+)',
  caseSensitive: false,
);

/// [text] with each chord in it as Apple writes one: the modifiers' symbols in their order, then the
/// key (`Ctrl+Mod+I` is `⌃⌘I`).
String _apple(String text) => text.replaceAllMapped(_chordIn, (found) {
  final names = {
    for (final name in found[1]!.toLowerCase().split('+')) name.trim(),
  };
  final key = found[2]!;
  return [
    if (names.contains('ctrl') || names.contains('control')) '⌃',
    if (names.contains('alt') || names.contains('option')) '⌥',
    if (names.contains('shift') || names.contains('⇧')) '⇧',
    if (names.any(const {'cmd', 'command', 'meta', 'mod', '⌘'}.contains)) '⌘',
    key.length == 1 ? key.toUpperCase() : key,
  ].join();
});

/// Whether a text field uses the key itself: with no Control, Command or Alt, one that types, edits, moves the
/// caret or speaks to an input method. Escape, the function keys, and a remote's Channel Up or Guide do not.
bool _isTyped(SingleActivator a) =>
    !a.control &&
    !a.meta &&
    !a.alt &&
    // A key that types a character is named by it.
    (a.trigger.keyLabel.runes.length == 1 || _editing.contains(a.trigger));

final _editing = <LogicalKeyboardKey>{
  LogicalKeyboardKey.tab,
  LogicalKeyboardKey.enter,
  LogicalKeyboardKey.backspace,
  LogicalKeyboardKey.delete,
  LogicalKeyboardKey.insert,
  LogicalKeyboardKey.home,
  LogicalKeyboardKey.end,
  LogicalKeyboardKey.pageUp,
  LogicalKeyboardKey.pageDown,
  LogicalKeyboardKey.arrowUp,
  LogicalKeyboardKey.arrowDown,
  LogicalKeyboardKey.arrowLeft,
  LogicalKeyboardKey.arrowRight,
  // A remote's OK and a pad's A begin to type in a field.
  LogicalKeyboardKey.select,
  LogicalKeyboardKey.gameButtonA,
  LogicalKeyboardKey.contextMenu,
  LogicalKeyboardKey.copy,
  LogicalKeyboardKey.cut,
  LogicalKeyboardKey.paste,
  LogicalKeyboardKey.undo,
  LogicalKeyboardKey.redo,
  LogicalKeyboardKey.clear,
  // They type a character, and are named by their place.
  LogicalKeyboardKey.intlBackslash,
  LogicalKeyboardKey.intlRo,
  LogicalKeyboardKey.intlYen,
  LogicalKeyboardKey.numpad0,
  LogicalKeyboardKey.numpad1,
  LogicalKeyboardKey.numpad2,
  LogicalKeyboardKey.numpad3,
  LogicalKeyboardKey.numpad4,
  LogicalKeyboardKey.numpad5,
  LogicalKeyboardKey.numpad6,
  LogicalKeyboardKey.numpad7,
  LogicalKeyboardKey.numpad8,
  LogicalKeyboardKey.numpad9,
  LogicalKeyboardKey.numpadAdd,
  LogicalKeyboardKey.numpadSubtract,
  LogicalKeyboardKey.numpadMultiply,
  LogicalKeyboardKey.numpadDivide,
  LogicalKeyboardKey.numpadDecimal,
  LogicalKeyboardKey.numpadComma,
  LogicalKeyboardKey.numpadEqual,
  LogicalKeyboardKey.numpadEnter,
  LogicalKeyboardKey.numpadParenLeft,
  LogicalKeyboardKey.numpadParenRight,
  // An input method's own.
  LogicalKeyboardKey.process,
  LogicalKeyboardKey.compose,
  LogicalKeyboardKey.convert,
  LogicalKeyboardKey.nonConvert,
  LogicalKeyboardKey.accept,
  LogicalKeyboardKey.modeChange,
  LogicalKeyboardKey.finalMode,
  LogicalKeyboardKey.codeInput,
  LogicalKeyboardKey.allCandidates,
  LogicalKeyboardKey.singleCandidate,
  LogicalKeyboardKey.nextCandidate,
  LogicalKeyboardKey.previousCandidate,
  LogicalKeyboardKey.groupFirst,
  LogicalKeyboardKey.groupLast,
  LogicalKeyboardKey.groupNext,
  LogicalKeyboardKey.groupPrevious,
  LogicalKeyboardKey.alphanumeric,
  LogicalKeyboardKey.kanaMode,
  LogicalKeyboardKey.kanjiMode,
  LogicalKeyboardKey.hiragana,
  LogicalKeyboardKey.katakana,
  LogicalKeyboardKey.hiraganaKatakana,
  LogicalKeyboardKey.romaji,
  LogicalKeyboardKey.hankaku,
  LogicalKeyboardKey.zenkaku,
  LogicalKeyboardKey.zenkakuHankaku,
  LogicalKeyboardKey.eisu,
  LogicalKeyboardKey.hangulMode,
  LogicalKeyboardKey.hanjaMode,
  LogicalKeyboardKey.junjaMode,
  LogicalKeyboardKey.lang1,
  LogicalKeyboardKey.lang2,
  LogicalKeyboardKey.lang3,
  LogicalKeyboardKey.lang4,
  LogicalKeyboardKey.lang5,
};

bool _isField(BuildContext context) =>
    context.widget is EditableText ||
    context.findAncestorWidgetOfExactType<EditableText>() != null;

/// Whether [event] types a character of its own through AltGr, the right Alt with a Control.
bool _typesWithAltGr(KeyEvent event, HardwareKeyboard state) {
  final character = event.character;
  return !_onMac &&
      state.isControlPressed &&
      state.physicalKeysPressed.contains(PhysicalKeyboardKey.altRight) &&
      character != null &&
      character.isNotEmpty &&
      character.codeUnitAt(0) >= 0x20 &&
      character.toLowerCase() != event.logicalKey.keyLabel.toLowerCase();
}

/// The activator of a shortcut without repeats: it takes no repeat.
final class _Once implements ShortcutActivator {
  _Once(this.inner);

  final ShortcutActivator inner;

  /// The key of the press last accepted, which its action spends: being asked takes nothing.
  PhysicalKeyboardKey? taken;

  @override
  Iterable<LogicalKeyboardKey>? get triggers => inner.triggers;

  @override
  bool accepts(KeyEvent event, HardwareKeyboard state) {
    if (event is KeyRepeatEvent || !inner.accepts(event, state)) return false;
    taken = event.physicalKey;
    return true;
  }

  @override
  String debugDescribeKeys() => inner.debugDescribeKeys();
}

/// An activator that does not accept a key event while a text field has the focus
/// ([outsideFields]) or while [leaveTo] says the focused widget keeps its keys.
final class _Guarded implements ShortcutActivator {
  const _Guarded(this.inner, {required this.outsideFields, this.leaveTo});

  final SingleActivator inner;
  final bool outsideFields;
  final bool Function(BuildContext focused)? leaveTo;

  @override
  Iterable<LogicalKeyboardKey>? get triggers => inner.triggers;

  @override
  bool accepts(KeyEvent event, HardwareKeyboard state) {
    if (!inner.accepts(event, state)) return false;
    if (_typesWithAltGr(event, state)) return false;
    final focused = FocusManager.instance.primaryFocus?.context;
    if (focused == null) return true;
    if (outsideFields && _isField(focused)) return false;
    return !(leaveTo?.call(focused) ?? false);
  }

  @override
  String debugDescribeKeys() => inner.debugDescribeKeys();

  @override
  bool operator ==(Object other) =>
      other is _Guarded &&
      other.inner == inner &&
      other.outsideFields == outsideFields &&
      other.leaveTo == leaveTo;

  @override
  int get hashCode => Object.hash(_Guarded, inner, outsideFields, leaveTo);
}

const _letters = [
  LogicalKeyboardKey.keyA,
  LogicalKeyboardKey.keyB,
  LogicalKeyboardKey.keyC,
  LogicalKeyboardKey.keyD,
  LogicalKeyboardKey.keyE,
  LogicalKeyboardKey.keyF,
  LogicalKeyboardKey.keyG,
  LogicalKeyboardKey.keyH,
  LogicalKeyboardKey.keyI,
  LogicalKeyboardKey.keyJ,
  LogicalKeyboardKey.keyK,
  LogicalKeyboardKey.keyL,
  LogicalKeyboardKey.keyM,
  LogicalKeyboardKey.keyN,
  LogicalKeyboardKey.keyO,
  LogicalKeyboardKey.keyP,
  LogicalKeyboardKey.keyQ,
  LogicalKeyboardKey.keyR,
  LogicalKeyboardKey.keyS,
  LogicalKeyboardKey.keyT,
  LogicalKeyboardKey.keyU,
  LogicalKeyboardKey.keyV,
  LogicalKeyboardKey.keyW,
  LogicalKeyboardKey.keyX,
  LogicalKeyboardKey.keyY,
  LogicalKeyboardKey.keyZ,
];

const _digits = [
  LogicalKeyboardKey.digit0,
  LogicalKeyboardKey.digit1,
  LogicalKeyboardKey.digit2,
  LogicalKeyboardKey.digit3,
  LogicalKeyboardKey.digit4,
  LogicalKeyboardKey.digit5,
  LogicalKeyboardKey.digit6,
  LogicalKeyboardKey.digit7,
  LogicalKeyboardKey.digit8,
  LogicalKeyboardKey.digit9,
];

const _functions = [
  LogicalKeyboardKey.f1,
  LogicalKeyboardKey.f2,
  LogicalKeyboardKey.f3,
  LogicalKeyboardKey.f4,
  LogicalKeyboardKey.f5,
  LogicalKeyboardKey.f6,
  LogicalKeyboardKey.f7,
  LogicalKeyboardKey.f8,
  LogicalKeyboardKey.f9,
  LogicalKeyboardKey.f10,
  LogicalKeyboardKey.f11,
  LogicalKeyboardKey.f12,
  LogicalKeyboardKey.f13,
  LogicalKeyboardKey.f14,
  LogicalKeyboardKey.f15,
  LogicalKeyboardKey.f16,
  LogicalKeyboardKey.f17,
  LogicalKeyboardKey.f18,
  LogicalKeyboardKey.f19,
  LogicalKeyboardKey.f20,
  LogicalKeyboardKey.f21,
  LogicalKeyboardKey.f22,
  LogicalKeyboardKey.f23,
  LogicalKeyboardKey.f24,
];

const _names = [
  'Esc', 'Tab', 'Space', 'Enter', 'Backspace', 'Delete', 'Home', 'End', //
  'PageUp', 'PageDown', 'Up', 'Down', 'Left', 'Right', //
  ',', '.', '/', '`', '=', '-',
];

String? _nameOf(LogicalKeyboardKey key) {
  final letter = _letters.indexOf(key);
  if (letter >= 0) return String.fromCharCode(0x41 + letter);
  final digit = _digits.indexOf(key);
  if (digit >= 0) return '$digit';
  final function = _functions.indexOf(key);
  if (function >= 0) return 'F${function + 1}';
  for (final name in _names) {
    if (_keyNamed(name.toLowerCase()) == key) return name;
  }
  return null;
}

LogicalKeyboardKey? _keyNamed(String name) {
  if (name.length == 1) {
    final code = name.codeUnitAt(0);
    if (code >= 0x61 && code <= 0x7a) return _letters[code - 0x61];
    if (code >= 0x30 && code <= 0x39) return _digits[code - 0x30];
  }
  if (RegExp(r'^f([1-9]|1[0-9]|2[0-4])$').hasMatch(name)) {
    return _functions[int.parse(name.substring(1)) - 1];
  }
  return switch (name) {
    'esc' || 'escape' => LogicalKeyboardKey.escape,
    'tab' => LogicalKeyboardKey.tab,
    'space' => LogicalKeyboardKey.space,
    'enter' || 'return' => LogicalKeyboardKey.enter,
    'backspace' => LogicalKeyboardKey.backspace,
    'delete' || 'del' => LogicalKeyboardKey.delete,
    'home' => LogicalKeyboardKey.home,
    'end' => LogicalKeyboardKey.end,
    'pageup' => LogicalKeyboardKey.pageUp,
    'pagedown' => LogicalKeyboardKey.pageDown,
    'up' || 'arrowup' => LogicalKeyboardKey.arrowUp,
    'down' || 'arrowdown' => LogicalKeyboardKey.arrowDown,
    'left' || 'arrowleft' => LogicalKeyboardKey.arrowLeft,
    'right' || 'arrowright' => LogicalKeyboardKey.arrowRight,
    ',' || 'comma' => LogicalKeyboardKey.comma,
    '.' || 'period' => LogicalKeyboardKey.period,
    '/' || 'slash' => LogicalKeyboardKey.slash,
    '`' || 'backquote' => LogicalKeyboardKey.backquote,
    '=' || 'equal' => LogicalKeyboardKey.equal,
    '-' || 'minus' => LogicalKeyboardKey.minus,
    _ => null,
  };
}
