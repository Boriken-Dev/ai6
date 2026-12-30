import 'dart:async';

import 'package:material_ui/material_ui.dart';

import '../files/calls.dart'
    show
        NewFileAnswer,
        NewFileCancelled,
        NewFileRefused,
        PickCancelled,
        PickRefused,
        PickedFiles,
        PickedNewFile,
        checkFileName,
        fileDialogOpen,
        pickNewFile,
        pickOneFileAt,
        pickersGivePaths;
import 'dialog.dart';
import 'focus_ring.dart';
import 'shell_words.dart';

/// Asks for the path of a file the app will open, or make where there is none: the person says first whether it is there
/// ([ShellWords.fileThereAsk]), and then gets the dialog of `pickFiles`, for one file, or that of `pickNewFile`. The
/// system's save dialog alone would offer to replace a file that is there.
///
/// Nothing is written. [PickedNewFile] is the answer for either, and the person's word does not say what is at the path:
/// look before reading or writing. [start] is the absolute path of the folder both dialogs open at, [name] the file name
/// suggested for a new one, and [accept] what a file that is there may be, as in `pickFiles`.
///
/// [NewFileRefused] at once, with nothing asked: where `pickersGivePaths` is false, in a window where a call of this has
/// not answered yet, and on Windows in one with a file dialog open. [NewFileCancelled] where the person left the question
/// or the dialog, and where the app went meanwhile. Should what asked go and its window stay, the dialog still comes. It needs a `Navigator` above
/// [context]. Throws an [ArgumentError] when [name] is given and is not a file name alone.
Future<NewFileAnswer> pickExistingOrNewFile(
  BuildContext context, {
  String? name,
  String? start,
  List<String> accept = const [],
}) {
  if (name != null) checkFileName(name);
  final view = context.mounted ? View.maybeOf(context)?.viewId : null;
  if (!pickersGivePaths ||
      view == null ||
      (_asking[view]?.mounted ?? false) ||
      fileDialogOpen(context)) {
    return Future.value(const NewFileRefused());
  }
  final navigator = Navigator.of(context, rootNavigator: true);
  _asking[view] = navigator;
  return _ask(
    context,
    navigator,
    name: name,
    start: start,
    accept: accept,
  ).whenComplete(() {
    if (identical(_asking[view], navigator)) _asking.remove(view);
  });
}

// The windows this is asking in, by their view, until the answer.
final _asking = <int, NavigatorState>{};

Future<NewFileAnswer> _ask(
  BuildContext context,
  NavigatorState navigator, {
  required String? name,
  required String? start,
  required List<String> accept,
}) async {
  final isThere = await _isThere(context);
  if (isThere == null || !navigator.mounted) return const NewFileCancelled();
  final at = context.mounted ? context : navigator.context;
  if (!at.mounted) return const NewFileCancelled();
  if (!isThere) return pickNewFile(at, name: name, start: start);
  return switch (await pickOneFileAt(at, start: start, accept: accept)) {
    PickedFiles(files: [final file, ...]) => switch (file.path) {
      final path? => PickedNewFile(path),
      null => const NewFileRefused(),
    },
    PickedFiles() || PickCancelled() => const NewFileCancelled(),
    PickRefused() => const NewFileRefused(),
  };
}

/// What the person said; null where they left the question, or it went with the app.
Future<bool?> _isThere(BuildContext context) {
  final said = Completer<bool?>();
  void say(bool? isThere) {
    if (!said.isCompleted) said.complete(isThere);
  }

  showShellDialog<bool>(
    context,
    builder: (context) => _Question(gone: () => say(null)),
  ).then(say);
  return said.future;
}

class _Question extends StatefulWidget {
  const _Question({required this.gone});

  // A route that is torn down with its navigator completes nothing.
  final VoidCallback gone;

  @override
  State<_Question> createState() => _QuestionState();
}

class _QuestionState extends State<_Question> {
  @override
  void dispose() {
    widget.gone();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final words = ShellWords.of(context);
    final side = ringSide(
      context,
      themed: Theme.of(context).textButtonTheme.style,
    );
    return ShellDialog(
      title: words.fileThereAsk,
      body: Text(words.fileThereNote),
      actions: [
        TextButton(
          style: ButtonStyle(side: side),
          onPressed: () => Navigator.of(context).pop(),
          child: Text(words.cancel),
        ),
        TextButton(
          style: ButtonStyle(side: side),
          onPressed: () => Navigator.of(context).pop(false),
          child: Text(words.fileThereNo),
        ),
        // The keys are here: a dialog that opens a file never offers to replace one.
        FilledButton(
          autofocus: true,
          style: ButtonStyle(side: ringSide(context, filled: true)),
          onPressed: () => Navigator.of(context).pop(true),
          child: Text(words.fileThereYes),
        ),
      ],
    );
  }
}
