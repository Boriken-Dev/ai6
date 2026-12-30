import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../../look.dart';
import 'anywhere_key.dart';
import 'chord_id.dart';
import 'focus_mark.dart';
import 'key_claims.dart';
import 'reach.dart';
import 'settings_rows.dart';
import 'shell_words.dart';
import 'shortcuts.dart';
import 'tool_button.dart';

/// The shortcuts of [table], each with its keys, which the person changes by pressing others.
///
/// [onChanged] is given all the person's own keys ([ShortcutTable.overrides]) after a change: the app keeps them, and gives a table
/// made with them. Keys that another shortcut has are refused, and it is said which. A shortcut's [ShortcutSpec.also] is not shown and not
/// changed here, and one with that alone is not listed. One that is to work in every program has a button that
/// takes its keys away, so that other programs have them again, and under it stands what the system says of it.
class ShortcutSettings extends StatefulWidget {
  const ShortcutSettings({
    super.key,
    this.title,
    required this.table,
    required this.onChanged,
  });

  /// Over the rows.
  final String? title;

  final ShortcutTable table;
  final ValueChanged<Map<String, String>> onChanged;

  @override
  State<ShortcutSettings> createState() => _ShortcutSettingsState();
}

class _ShortcutSettingsState extends State<ShortcutSettings> {
  ({String id, String text})? _problem;

  void _set(ShortcutSpec spec, String? keys) {
    final words = ShellWords.of(context);
    final wanted = keys ?? spec.keys;
    final other = wanted == null
        ? null
        : widget.table.takenBy(wanted, except: spec.id);
    setState(() {
      if (other == null) {
        _problem = null;
        return;
      }
      final shown = ShortcutTable.shown(wanted!);
      // A key of the other's `also` cannot be had by changing that one.
      final chord = ShortcutTable.parse(wanted)!;
      final kept = chordAlone(chord) && other.also.contains(chord.trigger);
      _problem = (
        id: spec.id,
        text: kept
            ? words.shortcutKept(shown, other.what)
            : words.shortcutTaken(shown, other.what),
      );
    });
    if (other != null) return;
    final overrides = {...widget.table.overrides}..remove(spec.id);
    final standard = spec.keys;
    if (keys != null && (standard == null || !_same(keys, standard))) {
      overrides[spec.id] = keys;
    }
    widget.onChanged(overrides);
  }

  static bool _same(String a, String b) => _chord(a) == _chord(b);

  static Object? _chord(String keys) => switch (ShortcutTable.parse(keys)) {
    final activator? => chordId(activator),
    null => null,
  };

  @override
  Widget build(BuildContext context) {
    final words = ShellWords.of(context);
    final look = LookTokens.of(context);
    return ValueListenableBuilder(
      valueListenable: anywhereStates,
      builder: (context, states, _) => SettingsGroup(
        title: widget.title,
        children: [
          for (final spec in widget.table.specs)
            // One with `also` alone, or with nothing, has no keys that are the person's.
            if (spec.shown == null && (spec.keys != null || spec.anywhere))
              SettingsRow(
                key: ValueKey(spec.id),
                title: spec.what,
                controlSaysTitle: true,
                control: Row(
                  mainAxisSize: MainAxisSize.min,
                  children: [
                    if (widget.table.overrides.containsKey(spec.id))
                      ToolButton(
                        icon: Icons.restart_alt,
                        tooltip: words.shortcutReset(switch (spec.keys) {
                          null => words.shortcutNone,
                          final standard => ShortcutTable.shown(standard),
                        }),
                        onPressed: () => _set(spec, null),
                      ),
                    // One without standard keys has none again by the button before.
                    if (spec.anywhere &&
                        spec.keys != null &&
                        widget.table.activator(spec.id) != null)
                      ToolButton(
                        icon: Icons.backspace_outlined,
                        tooltip: words.shortcutTakeAway(
                          widget.table.keys(spec.id)!,
                        ),
                        onPressed: () => _set(spec, ShortcutTable.none),
                      ),
                    Flexible(
                      child: _Recorder(
                        what: spec.what,
                        keys: switch (widget.table.keys(spec.id)!) {
                          '' => words.shortcutNone,
                          final keys => keys,
                        },
                        onRecorded: (keys) => _set(spec, keys),
                        onUnusable: () => setState(
                          () => _problem = (
                            id: spec.id,
                            text: words.shortcutUnusable,
                          ),
                        ),
                      ),
                    ),
                  ],
                ),
                below: _problem?.id == spec.id
                    ? Semantics(
                        liveRegion: true,
                        child: Text(
                          _problem!.text,
                          style: TextStyle(color: look.danger),
                        ),
                      )
                    : spec.anywhere
                    ? _says(words, look, states[spec.id])
                    : null,
              ),
        ],
      ),
    );
  }
}

/// What the system says of a shortcut that is to work in every program, where that is worth a line.
Widget? _says(ShellWords words, LookTokens look, AnywhereKey? key) {
  final text = key == null ? null : words.shortcutAnywhere(key);
  if (key == null || text == null) return null;
  final fine = switch (key.state) {
    AnywhereKeyState.on || AnywhereKeyState.waiting => true,
    _ => false,
  };
  return Semantics(
    liveRegion: true,
    child: Text(text, style: TextStyle(color: fine ? look.muted : look.danger)),
  );
}

/// The keys of one shortcut: a press waits for others. Escape, and leaving it, changes nothing.
class _Recorder extends StatefulWidget {
  const _Recorder({
    required this.what,
    required this.keys,
    required this.onRecorded,
    required this.onUnusable,
  });

  final String what, keys;
  final ValueChanged<String> onRecorded;
  final VoidCallback onUnusable;

  @override
  State<_Recorder> createState() => _RecorderState();
}

class _RecorderState extends State<_Recorder> {
  final _focus = FocusNode();
  bool _waits = false;

  void _pressedAnywhere(String keys) {
    if (!_waits) return;
    _wait(false);
    widget.onRecorded(keys);
  }

  @override
  void dispose() {
    _hear(false);
    _focus.dispose();
    super.dispose();
  }

  void _hear(bool waits) {
    if (waits) {
      anywhereRecorder = _pressedAnywhere;
    } else if (anywhereRecorder == _pressedAnywhere) {
      anywhereRecorder = null;
    }
  }

  void _wait(bool waits) {
    if (_waits == waits) return;
    _hear(waits);
    setState(() => _waits = waits);
  }

  // Every key is taken while it waits, so that none does what it does elsewhere; Tab alone goes on as anywhere.
  KeyEventResult _key(FocusNode _, KeyEvent event) {
    if (!_waits) return KeyEventResult.ignored;
    // Android's Back ends the wait, as Escape does. All of it is taken, or the system would leave the page too.
    if (event is KeyDownEvent && androidBackKey(event.logicalKey)) {
      _wait(false);
      spendKey(event.physicalKey);
      return KeyEventResult.handled;
    }
    final chord = ShortcutTable.chordOf(event);
    if (chord == 'Tab' || chord == 'Shift+Tab') return KeyEventResult.ignored;
    if (event is! KeyDownEvent || modifierKeys.contains(event.logicalKey)) {
      return KeyEventResult.handled;
    }
    _wait(false);
    if (chord == null) {
      widget.onUnusable();
    } else if (chord != 'Esc') {
      widget.onRecorded(chord);
    }
    return KeyEventResult.handled;
  }

  @override
  Widget build(BuildContext context) {
    final words = ShellWords.of(context);
    final look = LookTokens.of(context);
    // Keys of its own only while it waits: at rest it is a button, which a remote's first key only marks.
    _focus.onKeyEvent = _waits ? _key : null;
    return OutlinedButton(
      focusNode: _focus,
      onFocusChange: (focused) {
        if (!focused) _wait(false);
      },
      onPressed: () {
        _focus.requestFocus();
        _wait(!_waits);
      },
      style:
          OutlinedButton.styleFrom(
            foregroundColor: look.text,
            // As high as the button beside it, so that no row is higher than another.
            minimumSize: Size(0, ToolButton.sizeOf(context)),
            visualDensity: VisualDensity.standard,
            padding: const EdgeInsets.symmetric(horizontal: 12),
            tapTargetSize: MaterialTapTargetSize.shrinkWrap,
            shape: RoundedRectangleBorder(
              borderRadius: BorderRadius.circular(look.controlRadius),
            ),
          ).copyWith(
            side: WidgetStateProperty.resolveWith(
              (states) =>
                  focusSide(states, look.focus, ShellReach.of(context).ring) ??
                  BorderSide(color: _waits ? look.accent : look.border),
            ),
          ),
      child: Semantics(
        liveRegion: _waits,
        label: _waits
            ? words.shortcutPress
            : words.shortcutChange(widget.what, widget.keys),
        excludeSemantics: true,
        child: Text(
          _waits ? words.shortcutPress : widget.keys,
          overflow: TextOverflow.ellipsis,
        ),
      ),
    );
  }
}
