import 'dart:async';

import 'package:material_ui/material_ui.dart';

import 'dialog.dart';
import 'shell_words.dart';
import 'tool_button.dart';

/// A small "i" beside the name of a page or a card, which opens the sentence that explains it.
class HintButton extends StatelessWidget {
  const HintButton({super.key, required this.about, required this.text});

  /// The name it stands beside: the button is "About" it, and so is what opens.
  final String about;

  /// The explanation.
  final String text;

  @override
  Widget build(BuildContext context) => ToolButton(
    icon: Icons.info_outline,
    tooltip: ShellWords.of(context).hintAbout(about),
    onPressed: () => unawaited(
      showShellDialog<void>(
        context,
        builder: (context) => ShellDialog(
          title: about,
          body: Text(text),
          actions: [
            TextButton(
              onPressed: () => Navigator.of(context).pop(),
              child: Text(ShellWords.of(context).closeDialog),
            ),
          ],
        ),
      ),
    ),
  );
}
