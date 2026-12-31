import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import 'edges.dart' show fieldOf;
import 'shell_words.dart';
import 'tool_button.dart';

/// A field to search a list or a page with: a magnifier, the text, and a button that clears it once there is some.
///
/// Escape clears it first; with nothing in it the key goes on, to close a dialog or leave a page. With a word being
/// composed the first Escape only ends the composing. By arrows alone it is a
/// field as any other below a `ShellReachScope`.
class SearchField extends StatefulWidget {
  const SearchField({
    super.key,
    this.controller,
    this.focusNode,
    this.onChanged,
    this.onSubmitted,
    this.hint,
    this.border,
    this.autofocus = false,
    this.enabled = true,
  });

  /// The app's own, to read or set the text; else the field keeps one.
  final TextEditingController? controller;

  final FocusNode? focusNode;

  /// Told of each change the person makes, a clearing too.
  final ValueChanged<String>? onChanged;

  final ValueChanged<String>? onSubmitted;

  /// What it says while it is empty, and what a screen reader calls it: [ShellWords.search] when null.
  final String? hint;

  /// The theme's own when null.
  final InputBorder? border;

  final bool autofocus;
  final bool enabled;

  @override
  State<SearchField> createState() => _SearchFieldState();
}

class _SearchFieldState extends State<SearchField> {
  TextEditingController? _own;
  FocusNode? _ownNode;

  /// An Escape that cleared is down still: its repeats and its release are nobody else's.
  bool _cleared = false;

  TextEditingController get _text =>
      widget.controller ?? (_own ??= TextEditingController());

  FocusNode get _node => widget.focusNode ?? (_ownNode ??= FocusNode());

  @override
  void dispose() {
    _own?.dispose();
    _ownNode?.dispose();
    super.dispose();
  }

  void _clear() {
    _text.clear();
    widget.onChanged?.call('');
    _node.requestFocus();
  }

  KeyEventResult _key(FocusNode _, KeyEvent event) {
    if (event.logicalKey != LogicalKeyboardKey.escape) {
      return KeyEventResult.ignored;
    }
    if (event is! KeyDownEvent) {
      final ours = _cleared;
      if (event is KeyUpEvent) _cleared = false;
      return ours ? KeyEventResult.handled : KeyEventResult.ignored;
    }
    final keys = HardwareKeyboard.instance;
    final value = _text.value;
    // An open menu of the field closes first.
    _cleared =
        value.text.isNotEmpty &&
        !(fieldOf(
              FocusManager.instance.primaryFocus,
              // ignore: invalid_use_of_visible_for_testing_member
            )?.selectionOverlay?.toolbarIsVisible ??
            false) &&
        !keys.isShiftPressed &&
        !keys.isControlPressed &&
        !keys.isAltPressed &&
        !keys.isMetaPressed;
    if (!_cleared) return KeyEventResult.ignored;
    if (value.composing.isValid && !value.composing.isCollapsed) {
      // The first ends the word being composed: passed on, it would close what the field is in, its text still there.
      _text.value = value.copyWith(composing: TextRange.empty);
    } else {
      _clear();
    }
    return KeyEventResult.handled;
  }

  @override
  Widget build(BuildContext context) {
    final words = ShellWords.of(context);
    return Focus(
      canRequestFocus: false,
      skipTraversal: true,
      includeSemantics: false,
      onKeyEvent: _key,
      child: ValueListenableBuilder(
        valueListenable: _text,
        builder: (context, value, _) => Semantics(
          // With text in it the hint is gone, and with it the field's name for a screen reader.
          label: value.text.isEmpty ? null : widget.hint ?? words.search,
          child: TextField(
            controller: _text,
            focusNode: _node,
            autofocus: widget.autofocus,
            enabled: widget.enabled,
            onChanged: widget.onChanged,
            onSubmitted: widget.onSubmitted,
            textInputAction: TextInputAction.search,
            // Beside an icon taller than its line, a field with a line under it sets its text at the top.
            textAlignVertical: TextAlignVertical.center,
            decoration: InputDecoration(
              isDense: true,
              border: widget.border,
              hintText: widget.hint ?? words.search,
              prefixIcon: Icon(
                Icons.search,
                size: ToolButton.iconSizeOf(context),
              ),
              suffixIcon: value.text.isEmpty || !widget.enabled
                  ? null
                  : ToolButton(
                      icon: Icons.close,
                      tooltip: words.clearSearch,
                      onPressed: _clear,
                    ),
            ),
          ),
        ),
      ),
    );
  }
}
