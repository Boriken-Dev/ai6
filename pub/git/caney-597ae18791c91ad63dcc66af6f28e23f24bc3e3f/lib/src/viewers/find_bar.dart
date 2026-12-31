import 'dart:async';

import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../look/look_tokens.dart';
import '../shell/shell_words.dart';
import '../shell/tool_button.dart';
import 'find.dart';

/// A field to search what [find] searches: the words, "2 of 7", the one before and the next, match case, and close.
///
/// Enter and F3 go to the next, Shift with either to the one before. Escape closes it and gives the focus back to what
/// had it. As it goes away the marks go too.
class FindBar extends StatefulWidget {
  const FindBar({
    super.key,
    required this.find,
    this.onClose,
    this.focusNode,
    this.autofocus = true,
  });

  final FindSource find;

  /// The app takes the bar away here. Null: there is no close button, and Escape empties the field.
  final VoidCallback? onClose;

  /// Of the field, for an app that sends the person back to it.
  final FocusNode? focusNode;

  /// Whether the field takes the focus as the bar comes.
  final bool autofocus;

  @override
  State<FindBar> createState() => _FindBarState();
}

class _FindBarState extends State<FindBar> {
  late final _text = TextEditingController(text: widget.find.query.text);
  FocusNode? _own;
  FocusNode? _before;
  late var _case = widget.find.query.matchCase;

  FocusNode get _node =>
      widget.focusNode ?? (_own ??= FocusNode(debugLabel: 'find'));

  @override
  void initState() {
    super.initState();
    widget.find.addListener(_told);
    // A search it was given with is at its first match too.
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted) _told();
    });
    if (!widget.autofocus) return;
    _before = FocusManager.instance.primaryFocus;
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (!mounted) return;
      _node.requestFocus();
      _text.selection = TextSelection(
        baseOffset: 0,
        extentOffset: _text.text.length,
      );
    });
  }

  @override
  void didUpdateWidget(FindBar old) {
    super.didUpdateWidget(old);
    if (identical(old.find, widget.find)) return;
    old.find.removeListener(_told);
    widget.find.addListener(_told);
    _search();
  }

  @override
  void dispose() {
    final find = widget.find..removeListener(_told);
    // Nobody may be told while the tree is taken apart.
    scheduleMicrotask(() => find.search(const FindQuery('')));
    _text.dispose();
    _own?.dispose();
    super.dispose();
  }

  /// The first match is gone to as it is found.
  void _told() {
    final find = widget.find;
    if (find.current == null && find.count > 0 && !find.query.isEmpty) {
      find.show(0);
    }
  }

  void _search() {
    widget.find.search(FindQuery(_text.text, matchCase: _case));
    _told();
  }

  void _step(int by) {
    final find = widget.find;
    if (find.count == 0) return;
    final at = find.current;
    find.show(
      at == null ? (by > 0 ? 0 : find.count - 1) : (at + by) % find.count,
    );
  }

  void _close() {
    final close = widget.onClose;
    if (close == null) {
      _text.clear();
      _search();
      return;
    }
    widget.find.search(const FindQuery(''));
    final before = _before;
    if (before != null && before.context != null && before.canRequestFocus) {
      before.requestFocus();
    }
    close();
  }

  @override
  Widget build(BuildContext context) {
    final words = ShellWords.of(context);
    final look = LookTokens.of(context);
    final field = Semantics(
      label: words.findHint,
      child: TextField(
        controller: _text,
        focusNode: _node,
        autocorrect: false,
        enableSuggestions: false,
        textInputAction: TextInputAction.search,
        inputFormatters: [LengthLimitingTextInputFormatter(1000)],
        textAlignVertical: TextAlignVertical.center,
        decoration: InputDecoration(
          hintText: words.findHint,
          isDense: true,
          border: const OutlineInputBorder(),
          contentPadding: const EdgeInsets.all(8),
        ),
        onChanged: (_) => _search(),
        // Without it Enter takes the focus out of the field.
        onEditingComplete: () {},
        onSubmitted: (_) => _step(1),
      ),
    );
    final count = ListenableBuilder(
      listenable: widget.find,
      builder: (context, _) {
        final find = widget.find;
        return Semantics(
          liveRegion: true,
          child: Padding(
            padding: const EdgeInsets.symmetric(horizontal: 8),
            child: Text(
              find.query.isEmpty
                  ? ''
                  : find.count == 0
                  ? (find.busy ? '…' : words.findMatches(0, 0))
                  : words.findMatches(
                      (find.current ?? -1) + 1,
                      find.count,
                      more: find.more || find.busy,
                    ),
              style: TextStyle(color: look.muted),
            ),
          ),
        );
      },
    );
    final buttons = ListenableBuilder(
      listenable: widget.find,
      builder: (context, _) {
        final any = widget.find.count > 0;
        return Row(
          mainAxisSize: MainAxisSize.min,
          children: [
            ToolButton(
              icon: Icons.text_fields,
              tooltip: words.findCase,
              selected: _case,
              onPressed: () {
                setState(() => _case = !_case);
                _search();
              },
            ),
            ToolButton(
              icon: Icons.keyboard_arrow_up,
              tooltip: words.findPrevious,
              keys: 'Shift+Enter',
              onPressed: any ? () => _step(-1) : null,
            ),
            ToolButton(
              icon: Icons.keyboard_arrow_down,
              tooltip: words.findNext,
              keys: 'Enter',
              onPressed: any ? () => _step(1) : null,
            ),
            if (widget.onClose != null)
              ToolButton(
                icon: Icons.close,
                tooltip: words.findClose,
                keys: 'Esc',
                onPressed: _close,
              ),
          ],
        );
      },
    );
    return SelectionContainer.disabled(
      child: Semantics(
        container: true,
        explicitChildNodes: true,
        child: Material(
          color: look.raised,
          child: CallbackShortcuts(
            bindings: {
              const SingleActivator(LogicalKeyboardKey.escape): _close,
              const SingleActivator(
                LogicalKeyboardKey.enter,
                shift: true,
              ): () =>
                  _step(-1),
              const SingleActivator(
                LogicalKeyboardKey.numpadEnter,
                shift: true,
              ): () =>
                  _step(-1),
              const SingleActivator(LogicalKeyboardKey.f3): () => _step(1),
              const SingleActivator(LogicalKeyboardKey.f3, shift: true): () =>
                  _step(-1),
            },
            child: Padding(
              padding: const EdgeInsets.all(4),
              child: LayoutBuilder(
                builder: (context, room) => room.maxWidth < 440
                    ? Column(
                        mainAxisSize: MainAxisSize.min,
                        crossAxisAlignment: CrossAxisAlignment.stretch,
                        children: [
                          field,
                          Row(
                            children: [
                              Expanded(child: count),
                              buttons,
                            ],
                          ),
                        ],
                      )
                    : Row(
                        children: [
                          Expanded(
                            child: Row(
                              children: [
                                Flexible(
                                  child: ConstrainedBox(
                                    constraints: const BoxConstraints(
                                      maxWidth: 320,
                                    ),
                                    child: field,
                                  ),
                                ),
                                count,
                              ],
                            ),
                          ),
                          buttons,
                        ],
                      ),
              ),
            ),
          ),
        ),
      ),
    );
  }
}
