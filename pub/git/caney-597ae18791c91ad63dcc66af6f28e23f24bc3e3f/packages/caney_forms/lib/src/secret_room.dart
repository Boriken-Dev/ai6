import 'package:caney/secret.dart';
import 'package:caney/shell.dart';
import 'package:material_ui/material_ui.dart';

import 'words.dart';

/// Copies [text] from the secret field at [field] as a secret is copied, and
/// says a refusal: as a notice where there are notices, else under the field.
Future<bool> copyFieldSecret(BuildContext field, String text) async {
  final answer = await copySecret(field, () async => text);
  final copied = answer is SecretCopied;
  if (field.mounted) {
    final said = copied ? null : formWords(field)('form.copyRefused');
    final notices = ShellNotices.maybeOf(field);
    if (notices == null) {
      field.findAncestorStateOfType<_SecretRoomState>()?.say(said);
    } else if (said != null) {
      notices.show(said, kind: NoticeKind.error);
    }
  }
  return copied;
}

/// A field with a secret, with room under it to say that a copy was refused.
class SecretRoom extends StatefulWidget {
  const SecretRoom({super.key, required this.child});

  final Widget child;

  @override
  State<SecretRoom> createState() => _SecretRoomState();
}

class _SecretRoomState extends State<SecretRoom> {
  String? _said;

  void say(String? said) => setState(() => _said = said);

  @override
  Widget build(BuildContext context) => Column(
    mainAxisSize: MainAxisSize.min,
    crossAxisAlignment: CrossAxisAlignment.stretch,
    children: [
      widget.child,
      if (_said case final said?)
        Semantics(
          liveRegion: true,
          child: Text(
            said,
            style: TextStyle(color: Theme.of(context).colorScheme.error),
          ),
        ),
    ],
  );
}
