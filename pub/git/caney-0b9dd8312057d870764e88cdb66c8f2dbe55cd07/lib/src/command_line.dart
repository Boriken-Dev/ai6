import 'dart:async';

import 'package:material_ui/material_ui.dart';

import '../look.dart';
import '../shell.dart' show ShellWords;
import '../window_files.dart' show copyText;
import 'shell/focus_ring.dart';
import 'text_marks.dart';

/// A command the person is to run somewhere else, whole: it wraps between its words and is never cut, can be selected,
/// and has a button that copies it and says whether it did.
class CommandLine extends StatefulWidget {
  const CommandLine(this.command, {super.key, this.style});

  final String command;

  /// Over the theme's `bodyMedium` in `monospace`: a font of the app's own, for one.
  final TextStyle? style;

  @override
  State<CommandLine> createState() => _CommandLineState();
}

class _CommandLineState extends State<CommandLine> {
  static const _shown = Duration(seconds: 2);

  /// Whether the last press copied; null when there is nothing to say.
  bool? _copied;
  Timer? _over;

  /// Drawn each on its own: in one text a line may end at any hyphen, and half a flag reads as another. Each has the spaces
  /// after it, so that what is selected is the command as it is. One of several lines is in one piece, for its own breaks.
  Iterable<String> get _words => widget.command.contains('\n')
      ? [widget.command]
      : RegExp(' *[^ ]+ *').allMatches(widget.command).map((word) => word[0]!);

  @override
  void didUpdateWidget(CommandLine old) {
    super.didUpdateWidget(old);
    if (old.command != widget.command) {
      _over?.cancel();
      _copied = null;
    }
  }

  @override
  void dispose() {
    _over?.cancel();
    super.dispose();
  }

  Future<void> _copy() async {
    final command = widget.command;
    final copied = await copyText(context, command);
    if (!mounted || command != widget.command) return;
    _over?.cancel();
    setState(() => _copied = copied);
    // A refusal stays: it says what to do instead.
    if (copied) {
      _over = Timer(_shown, () => setState(() => _copied = null));
    }
  }

  @override
  Widget build(BuildContext context) {
    final look = LookTokens.of(context);
    final words = ShellWords.of(context);
    final text = Theme.of(context).textTheme;
    final style = (text.bodyMedium ?? const TextStyle())
        .copyWith(fontFamily: 'monospace', color: look.text)
        .merge(widget.style);
    final done = _copied ?? false;
    final says = done ? words.copied : words.copyCommand;
    return Column(
      mainAxisSize: MainAxisSize.min,
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        DecoratedBox(
          decoration: BoxDecoration(
            color: look.raised,
            borderRadius: BorderRadius.circular(look.controlRadius),
          ),
          child: Row(
            children: [
              Expanded(
                child: FocusRing(
                  radius: BorderRadius.circular(look.controlRadius),
                  child: Padding(
                    padding: const EdgeInsetsDirectional.fromSTEB(12, 8, 0, 8),
                    child: Semantics(
                      label: widget.command,
                      textDirection: TextDirection.ltr,
                      excludeSemantics: true,
                      child: MetaData(
                        metaData: TextMark.area,
                        child: SelectionArea(
                          // A command reads from left to right in every language.
                          child: Wrap(
                            textDirection: TextDirection.ltr,
                            children: [
                              for (final word in _words)
                                Text(
                                  word,
                                  textDirection: TextDirection.ltr,
                                  style: style,
                                ),
                            ],
                          ),
                        ),
                      ),
                    ),
                  ),
                ),
              ),
              Tooltip(
                message: says,
                excludeFromSemantics: true,
                child: IconButton(
                  style: ButtonStyle(
                    side: ringSide(
                      context,
                      themed: Theme.of(context).iconButtonTheme.style,
                    ),
                  ),
                  icon: Semantics(
                    liveRegion: done,
                    child: Icon(
                      done ? Icons.check : Icons.copy,
                      semanticLabel: says,
                      size: 18,
                      color: done ? look.success : null,
                    ),
                  ),
                  onPressed: _copy,
                ),
              ),
            ],
          ),
        ),
        if (_copied == false)
          Padding(
            padding: const EdgeInsets.only(top: 4),
            child: Semantics(
              liveRegion: true,
              child: Text(
                words.copyRefused,
                style: text.bodySmall?.copyWith(color: look.danger),
              ),
            ),
          ),
      ],
    );
  }
}
