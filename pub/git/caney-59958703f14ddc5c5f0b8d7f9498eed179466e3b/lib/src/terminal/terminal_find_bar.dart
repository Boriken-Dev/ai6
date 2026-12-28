import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../../look.dart';
import '../shell/shell_words.dart';
import '../shell/tool_button.dart';
import 'terminal_find.dart';

/// The field of a search in a terminal, over its first lines. Enter goes up, to what is older, and Shift+Enter down.
class TerminalFindBar extends StatefulWidget {
  const TerminalFindBar({super.key, required this.find, required this.onClose});

  final TerminalFind find;
  final VoidCallback onClose;

  @override
  State<TerminalFindBar> createState() => _TerminalFindBarState();
}

class _TerminalFindBarState extends State<TerminalFindBar> {
  late final _text = TextEditingController(text: widget.find.words);
  final _node = FocusNode(debugLabel: 'terminal search');

  @override
  void initState() {
    super.initState();
    widget.find.asked.addListener(_begin);
    // Asked for with a key in the terminal, whose view has the focus until this one is there.
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted) _begin();
    });
  }

  @override
  void dispose() {
    widget.find.asked.removeListener(_begin);
    _text.dispose();
    _node.dispose();
    super.dispose();
  }

  void _begin() {
    _node.requestFocus();
    _text.selection = TextSelection(
      baseOffset: 0,
      extentOffset: _text.text.length,
    );
  }

  void _up() => widget.find.step(up: true);
  void _down() => widget.find.step(up: false);

  @override
  Widget build(BuildContext context) {
    final words = ShellWords.of(context);
    final look = LookTokens.of(context);
    final small = Theme.of(context).textTheme.bodySmall
        ?.copyWith(color: look.text);
    return Semantics(
      container: true,
      explicitChildNodes: true,
      child: Material(
        color: look.raised,
        shape: RoundedRectangleBorder(
          side: BorderSide(color: look.border),
          borderRadius: BorderRadius.circular(look.controlRadius),
        ),
        child: CallbackShortcuts(
          bindings: {
            const SingleActivator(LogicalKeyboardKey.escape): widget.onClose,
            const SingleActivator(LogicalKeyboardKey.enter, shift: true): _down,
            const SingleActivator(LogicalKeyboardKey.arrowUp): _up,
            const SingleActivator(LogicalKeyboardKey.arrowDown): _down,
          },
          child: Padding(
            padding: const EdgeInsetsDirectional.fromSTEB(8, 4, 4, 4),
            child: ListenableBuilder(
              listenable: widget.find,
              builder: (context, _) {
                final find = widget.find;
                final any = find.count > 0;
                return Row(
                  mainAxisSize: MainAxisSize.min,
                  children: [
                    Flexible(
                      child: ConstrainedBox(
                        constraints: const BoxConstraints(maxWidth: 200),
                        child: Semantics(
                          label: words.terminalFind,
                          child: TextField(
                            controller: _text,
                            focusNode: _node,
                            style: small,
                            textInputAction: TextInputAction.search,
                            autocorrect: false,
                            enableSuggestions: false,
                            inputFormatters: [
                              LengthLimitingTextInputFormatter(200),
                            ],
                            decoration: InputDecoration(
                              hintText: words.terminalFind,
                              isDense: true,
                              border: const OutlineInputBorder(),
                              contentPadding: const EdgeInsets.all(8),
                            ),
                            onChanged: find.look,
                            // Without it Enter takes the focus out of the field.
                            onEditingComplete: () {},
                            onSubmitted: (_) => _up(),
                          ),
                        ),
                      ),
                    ),
                    Padding(
                      padding: const EdgeInsets.symmetric(horizontal: 8),
                      child: Semantics(
                        liveRegion: true,
                        child: Text(
                          find.words.isEmpty
                              ? ''
                              : words.terminalMatches(
                                  find.at + 1,
                                  find.count,
                                  more: find.hasMore,
                                ),
                          style: small,
                        ),
                      ),
                    ),
                    ToolButton(
                      icon: Icons.keyboard_arrow_up,
                      tooltip: words.terminalFindOlder,
                      keys: 'Enter',
                      onPressed: any ? _up : null,
                    ),
                    ToolButton(
                      icon: Icons.keyboard_arrow_down,
                      tooltip: words.terminalFindNewer,
                      keys: 'Shift+Enter',
                      onPressed: any ? _down : null,
                    ),
                    ToolButton(
                      icon: Icons.close,
                      tooltip: words.terminalFindClose,
                      keys: 'Esc',
                      onPressed: widget.onClose,
                    ),
                  ],
                );
              },
            ),
          ),
        ),
      ),
    );
  }
}
