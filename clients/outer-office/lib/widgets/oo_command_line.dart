import 'package:flutter/services.dart' show Clipboard, ClipboardData;
import 'package:material_ui/material_ui.dart';

import '../shell/oo_notices.dart';
import '../theme/oo_tokens.dart';

/// A whole command a person is to run, as one line that can be selected and copied: monospace on
/// the theme's raised colour, with a button that puts it on the clipboard. It wraps rather than
/// being cut, so a long command stays whole at a narrow width.
class OoCommandLine extends StatelessWidget {
  const OoCommandLine(this.command, {super.key});

  final String command;

  @override
  Widget build(BuildContext context) {
    final tokens = OoTokens.of(context);
    final base = DefaultTextStyle.of(context).style;
    final notices = OoNotice.of(context);
    return DecoratedBox(
      decoration: BoxDecoration(
        color: tokens.raised,
        borderRadius: BorderRadius.circular(6),
      ),
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.center,
        children: [
          Expanded(
            child: Padding(
              padding: const EdgeInsets.fromLTRB(10, 6, 0, 6),
              child: SelectableText(
                command,
                key: const ValueKey('command-line'),
                style: TextStyle(
                  fontFamily: 'monospace',
                  fontSize: (base.fontSize ?? 14) * 0.92,
                  color: tokens.text,
                ),
              ),
            ),
          ),
          IconButton(
            key: const ValueKey('command-line-copy'),
            icon: const Icon(Icons.copy, size: 16),
            tooltip: 'Copy the command',
            onPressed: () async {
              await Clipboard.setData(ClipboardData(text: command));
              notices.show('Copied the command');
            },
          ),
        ],
      ),
    );
  }
}
