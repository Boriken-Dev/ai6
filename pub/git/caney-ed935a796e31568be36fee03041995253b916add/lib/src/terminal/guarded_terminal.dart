import 'package:flutter/foundation.dart';
import 'package:xterm2/xterm.dart';

import 'bounded_terminal.dart';
import 'held_keys.dart';
import 'plain_text.dart';

/// The terminal of a view: its size, the keys of a phone's row, and text that comes from a keyboard at once.
class GuardedTerminal extends BoundedTerminal {
  GuardedTerminal({
    required super.maxLines,
    required this.windowsHost,
    required this.onViewSize,
    required super.onCopy,
    required this.onLines,
  }) : super(platform: _platform);

  /// Whether a Windows console draws the lines, which pads them with blanks where others wrap.
  bool windowsHost;

  /// The Ctrl and Alt of the phone's row, which go with the next key.
  final held = HeldKeys();

  /// The size the view has room for; false when another size holds.
  final bool Function(int columns, int rows) onViewSize;

  /// Text an on-screen keyboard typed at once that is asked about as a paste is.
  final void Function(String text) onLines;

  @override
  bool get windowsPtyMode => windowsHost;

  @override
  void resize(
    int newWidth,
    int newHeight, [
    int? pixelWidth,
    int? pixelHeight,
  ]) {
    if (pixelWidth == null || pixelHeight == null) return;
    if (!onViewSize(newWidth, newHeight)) return;
    super.resize(newWidth, newHeight, pixelWidth, pixelHeight);
  }

  @override
  bool keyInput(
    TerminalKey key, {
    bool shift = false,
    bool alt = false,
    bool ctrl = false,
    bool superKey = false,
    bool capsLock = false,
    bool numLock = false,
    TerminalKeyEventType type = TerminalKeyEventType.press,
    String? text,
  }) {
    final holds = held.any && type != TerminalKeyEventType.release;
    final typed = super.keyInput(
      key,
      shift: shift,
      alt: alt || holds && held.alt != Hold.off,
      ctrl: ctrl || holds && held.ctrl != Hold.off,
      superKey: superKey,
      capsLock: capsLock,
      numLock: numLock,
      type: type,
      text: holds ? null : text,
    );
    if (typed && holds) held.used();
    return typed;
  }

  /// A letter of an on-screen keyboard that is no key of xterm2's comes here, and a word it has completed.
  @override
  void textInput(String text) {
    // The Enter key of some keyboards.
    if (text == '\n' || text == '\r\n') text = '\r';
    if (comesAsPaste(text)) return onLines(text);
    if (!held.any) return super.textInput(text);
    final (ctrl, alt) = (held.ctrl != Hold.off, held.alt != Hold.off);
    held.used();
    if (text.runes.length != 1) return super.textInput(text);
    if (ctrl && charInput(text.toLowerCase().runes.first, ctrl: true)) return;
    super.textInput(alt ? '\x1b$text' : text);
  }
}

TerminalTargetPlatform get _platform => switch (defaultTargetPlatform) {
  TargetPlatform.android => TerminalTargetPlatform.android,
  TargetPlatform.iOS => TerminalTargetPlatform.ios,
  TargetPlatform.fuchsia => TerminalTargetPlatform.fuchsia,
  TargetPlatform.linux => TerminalTargetPlatform.linux,
  TargetPlatform.macOS => TerminalTargetPlatform.macos,
  TargetPlatform.windows => TerminalTargetPlatform.windows,
};
