import 'dart:async';

import 'package:material_ui/material_ui.dart';

import '../theme/oo_tokens.dart';
import 'oo_copy.dart';

/// A whole command a person is to run, as one line that can be selected and copied: monospace on
/// the theme's raised colour, with a button that puts it on the clipboard. It wraps rather than
/// being cut, so a long command stays whole at a narrow width, and it wraps between its words: a
/// flag is never torn after its `--`, and what a person selects is the command as it is written.
class OoCommandLine extends StatefulWidget {
  const OoCommandLine(this.command, {super.key});

  final String command;

  @override
  State<OoCommandLine> createState() => _OoCommandLineState();
}

class _OoCommandLineState extends State<OoCommandLine> {
  final _copy = OoCopyTarget();

  @override
  void dispose() {
    _copy.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final command = widget.command;
    final tokens = OoTokens.of(context);
    final base = DefaultTextStyle.of(context).style;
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
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  OoShownValue(
                    text: command,
                    target: _copy,
                    style: TextStyle(
                      fontFamily: 'monospace',
                      fontSize: (base.fontSize ?? 14) * 0.92,
                      color: tokens.text,
                    ),
                    normal: SelectionArea(
                      key: const ValueKey('command-line'),
                      child: Wrap(
                        children: [
                          // Each word keeps the spaces after it, so the selection holds the
                          // spaces too.
                          for (final word in _words(command))
                            Text(
                              word,
                              softWrap: false,
                              style: TextStyle(
                                fontFamily: 'monospace',
                                fontSize: (base.fontSize ?? 14) * 0.92,
                                color: tokens.text,
                              ),
                            ),
                        ],
                      ),
                    ),
                  ),
                  OoNotCopied(target: _copy),
                ],
              ),
            ),
          ),
          IconButton(
            key: const ValueKey('command-line-copy'),
            icon: const Icon(Icons.copy, size: 16),
            tooltip: 'Copy the command',
            onPressed: () => unawaited(
              copyToClipboard(
                context,
                command,
                done: 'Copied the command',
                what: 'the command',
                target: _copy,
              ),
            ),
          ),
        ],
      ),
    );
  }
}

/// `command` in the pieces a line may break between: a word with the spaces after it, and
/// spaces at its start.
List<String> _words(String command) => [
  for (final match in RegExp(r'\s*\S+\s*|\s+').allMatches(command))
    match.group(0)!,
];
