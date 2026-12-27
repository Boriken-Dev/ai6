import 'package:material_ui/material_ui.dart';

/// Marks a terminal, whose keys are the program's: the app takes none of its own from under it.
///
/// It is apart from the terminal itself, which on the web is loaded with the first one opened.
class TerminalKeys extends StatelessWidget {
  const TerminalKeys({required this.child, super.key});

  final Widget child;

  @override
  Widget build(BuildContext context) => child;
}

/// Whether what is under [focused] is a terminal.
bool inTerminal(BuildContext focused) =>
    focused.widget is TerminalKeys ||
    focused.findAncestorWidgetOfExactType<TerminalKeys>() != null;
