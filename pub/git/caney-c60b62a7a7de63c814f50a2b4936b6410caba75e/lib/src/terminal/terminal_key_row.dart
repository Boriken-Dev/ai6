import 'dart:async';

import 'package:material_ui/material_ui.dart';
import 'package:xterm2/xterm.dart' show TerminalKey;

import '../../look.dart';
import '../shell/shell_words.dart';
import 'held_keys.dart';

/// The keys an on-screen keyboard lacks, under the terminal. None takes the focus, which would put that keyboard away.
class TerminalKeyRow extends StatelessWidget {
  const TerminalKeyRow({
    super.key,
    required this.held,
    required this.onKey,
    required this.onPaste,
  });

  final HeldKeys held;
  final ValueChanged<TerminalKey> onKey;
  final VoidCallback onPaste;

  @override
  Widget build(BuildContext context) {
    final words = ShellWords.of(context);
    final look = LookTokens.of(context);
    _Key key(TerminalKey key, {String? text, IconData? icon, String? label}) =>
        _Key(
          text: text,
          icon: icon,
          label: label,
          repeats: icon != null,
          onPressed: () => onKey(key),
        );
    return Material(
      color: look.surface,
      shape: Border(top: BorderSide(color: look.border)),
      child: ListenableBuilder(
        listenable: held,
        // Left to right in every language: the arrows stand where they point.
        builder: (context, _) => Directionality(
          textDirection: TextDirection.ltr,
          child: SingleChildScrollView(
            scrollDirection: Axis.horizontal,
            child: Row(
              children: [
                key(TerminalKey.escape, text: 'Esc'),
                key(TerminalKey.tab, text: 'Tab'),
                _Key(text: 'Ctrl', hold: held.ctrl, onPressed: held.pressCtrl),
                _Key(text: 'Alt', hold: held.alt, onPressed: held.pressAlt),
                key(
                  TerminalKey.arrowLeft,
                  icon: Icons.arrow_back,
                  label: words.terminalArrow(AxisDirection.left),
                ),
                key(
                  TerminalKey.arrowUp,
                  icon: Icons.arrow_upward,
                  label: words.terminalArrow(AxisDirection.up),
                ),
                key(
                  TerminalKey.arrowDown,
                  icon: Icons.arrow_downward,
                  label: words.terminalArrow(AxisDirection.down),
                ),
                key(
                  TerminalKey.arrowRight,
                  icon: Icons.arrow_forward,
                  label: words.terminalArrow(AxisDirection.right),
                ),
                _Key(
                  icon: Icons.paste,
                  label: words.terminalPaste,
                  onPressed: onPaste,
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }
}

class _Key extends StatefulWidget {
  const _Key({
    this.text,
    this.icon,
    this.label,
    this.hold,
    this.repeats = false,
    required this.onPressed,
  });

  final String? text;
  final IconData? icon;
  final String? label;

  /// Null for a key that is not held.
  final Hold? hold;

  /// Whether it goes on while a finger stays on it.
  final bool repeats;
  final VoidCallback onPressed;

  @override
  State<_Key> createState() => _KeyState();
}

class _KeyState extends State<_Key> {
  Timer? _again;

  void _stop([Object? _]) {
    _again?.cancel();
    _again = null;
  }

  @override
  void dispose() {
    _stop();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final look = LookTokens.of(context);
    final on = widget.hold != null && widget.hold != Hold.off;
    final colour = on ? look.onAccent : look.text;
    return Semantics(
      button: true,
      toggled: widget.hold == null ? null : on,
      label: widget.label ?? widget.text,
      onTap: widget.onPressed,
      excludeSemantics: true,
      child: GestureDetector(
        onLongPressStart: widget.repeats
            ? (_) => _again = Timer.periodic(
                const Duration(milliseconds: 60),
                (_) => widget.onPressed(),
              )
            : null,
        onLongPressEnd: widget.repeats ? _stop : null,
        onLongPressCancel: widget.repeats ? _stop : null,
        child: InkWell(
          canRequestFocus: false,
          onTap: widget.onPressed,
          child: Ink(
            color: on ? look.accent : null,
            child: ConstrainedBox(
              constraints: const BoxConstraints(minWidth: 48, minHeight: 48),
              child: Center(
                child: widget.icon != null
                    ? Icon(widget.icon, size: 20, color: colour)
                    : Text(
                        widget.text!,
                        style: TextStyle(
                          color: colour,
                          // Told from the one that ends with the next key by more than its colour.
                          decoration: widget.hold == Hold.kept
                              ? TextDecoration.underline
                              : null,
                          decorationColor: colour,
                        ),
                      ),
              ),
            ),
          ),
        ),
      ),
    );
  }
}
