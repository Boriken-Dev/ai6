import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../../look.dart';
import 'reach.dart';
import 'settings_rows.dart';
import 'shell_words.dart';
import 'shortcuts.dart';
import 'tool_button.dart';

/// The shortcuts of [table], each with its keys, which the person changes by pressing others.
///
/// [onChanged] is given all the person's own keys ([ShortcutTable.overrides]) after a change: the app keeps them, and gives a table
/// made with them. Keys that another shortcut has are refused, and it is said which.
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
    final wanted = keys ?? spec.keys!;
    final other = widget.table.takenBy(wanted, except: spec.id);
    setState(() {
      _problem = other == null
          ? null
          : (
              id: spec.id,
              text: words.shortcutTaken(
                ShortcutTable.shown(wanted),
                other.what,
              ),
            );
    });
    if (other != null) return;
    final overrides = {...widget.table.overrides}..remove(spec.id);
    if (keys != null && !_same(keys, spec.keys!)) overrides[spec.id] = keys;
    widget.onChanged(overrides);
  }

  static bool _same(String a, String b) =>
      ShortcutTable.parse(a)?.debugDescribeKeys() ==
      ShortcutTable.parse(b)?.debugDescribeKeys();

  @override
  Widget build(BuildContext context) {
    final words = ShellWords.of(context);
    final look = LookTokens.of(context);
    return SettingsGroup(
      title: widget.title,
      children: [
        for (final spec in widget.table.specs)
          if (spec.keys case final standard?)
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
                      tooltip: words.shortcutReset(
                        ShortcutTable.shown(standard),
                      ),
                      onPressed: () => _set(spec, null),
                    ),
                  Flexible(
                    child: _Recorder(
                      what: spec.what,
                      keys: widget.table.keys(spec.id)!,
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
                  : null,
            ),
      ],
    );
  }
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
  late final _focus = FocusNode(onKeyEvent: _key);
  bool _waits = false;

  @override
  void dispose() {
    _focus.dispose();
    super.dispose();
  }

  void _wait(bool waits) {
    if (_waits != waits) setState(() => _waits = waits);
  }

  // Every key is taken while it waits, so that none does what it does elsewhere; Tab alone goes on as anywhere.
  KeyEventResult _key(FocusNode _, KeyEvent event) {
    if (!_waits) return KeyEventResult.ignored;
    final chord = ShortcutTable.chordOf(event);
    if (chord == 'Tab' || chord == 'Shift+Tab') return KeyEventResult.ignored;
    if (event is! KeyDownEvent || _modifiers.contains(event.logicalKey)) {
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

  static final _modifiers = {
    LogicalKeyboardKey.controlLeft,
    LogicalKeyboardKey.controlRight,
    LogicalKeyboardKey.metaLeft,
    LogicalKeyboardKey.metaRight,
    LogicalKeyboardKey.altLeft,
    LogicalKeyboardKey.altRight,
    LogicalKeyboardKey.altGraph,
    LogicalKeyboardKey.shiftLeft,
    LogicalKeyboardKey.shiftRight,
    LogicalKeyboardKey.capsLock,
    LogicalKeyboardKey.fn,
  };

  @override
  Widget build(BuildContext context) {
    final words = ShellWords.of(context);
    final look = LookTokens.of(context);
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
                  byArrows(context) && states.contains(WidgetState.focused)
                  ? BorderSide(
                      color: look.accent,
                      width: ShellReach.of(context).ring,
                    )
                  : BorderSide(color: _waits ? look.accent : look.border),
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
