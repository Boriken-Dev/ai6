import 'package:material_ui/material_ui.dart';

import '../../look.dart';
import 'dialog.dart';
import 'focus_ring.dart';
import 'held_back.dart';
import 'shell_words.dart';

/// Asks before something is taken away, and answers true only where the person pressed [action].
///
/// [title] asks it, [body] or [content] says what goes and what stays. [action] is what the removing button does
/// (`Delete the run`), in the colour of danger. The other, [keep] or [ShellWords.keepIt], has the keys, so Enter and OK
/// keep; so do Escape, Back and a press beside the dialog. The removing button is a [HeldBack]: it takes no press
/// in the dialog's first half second. It needs a `Navigator` above [context].
Future<bool> confirmRemoval(
  BuildContext context, {
  required String title,
  required String action,
  String? body,
  Widget? content,
  String? keep,
}) => _confirm(
  context,
  title: title,
  action: action,
  body: body,
  content: content,
  other: (words) => keep ?? words.keepIt,
  removes: true,
);

/// [confirmRemoval] for a step that takes nothing away, as signing out: [action] is not in the colour of danger, and
/// the other button, which has the keys, is [cancel] or [ShellWords.cancel].
Future<bool> confirmAction(
  BuildContext context, {
  required String title,
  required String action,
  String? body,
  Widget? content,
  String? cancel,
}) => _confirm(
  context,
  title: title,
  action: action,
  body: body,
  content: content,
  other: (words) => cancel ?? words.cancel,
  removes: false,
);

Future<bool> _confirm(
  BuildContext context, {
  required String title,
  required String action,
  required String? body,
  required Widget? content,
  required String Function(ShellWords words) other,
  required bool removes,
}) async {
  final done = await showShellDialog<bool>(
    context,
    builder: (context) {
      final look = LookTokens.of(context);
      final ring = ringSide(context, filled: true);
      return ShellDialog(
        title: title,
        body: content ?? (body == null ? const SizedBox.shrink() : Text(body)),
        actions: [
          TextButton(
            autofocus: true,
            style: ButtonStyle(
              side: ringSide(
                context,
                themed: Theme.of(context).textButtonTheme.style,
              ),
            ),
            onPressed: () => Navigator.of(context).pop(false),
            child: Text(other(ShellWords.of(context))),
          ),
          HeldBack(
            child: FilledButton(
              style: removes
                  ? FilledButton.styleFrom(
                      backgroundColor: look.danger,
                      foregroundColor: look.bg,
                    ).copyWith(side: ring)
                  : ButtonStyle(side: ring),
              onPressed: () => Navigator.of(context).pop(true),
              child: Text(action),
            ),
          ),
        ],
      );
    },
  );
  return done ?? false;
}
