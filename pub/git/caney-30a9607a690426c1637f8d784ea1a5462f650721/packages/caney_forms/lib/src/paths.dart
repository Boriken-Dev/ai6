import 'package:caney/shell.dart';
import 'package:caney/window_files.dart';
import 'package:flutter/services.dart';
import 'package:guatiao_flutter/guatiao_flutter.dart';
import 'package:material_ui/material_ui.dart';

import 'words.dart';

/// Whether a path of [schema] is typed on one line, with nothing to pick from.
bool _oneLine(FieldSchema schema) =>
    schema.isText && schema.choices == null && schema.suggestions == null;

/// Whether a field drawn as [widget] with [schema] is a one-line path: for
/// what has no [FormFieldSlot] to ask.
bool takesPath(String? widget, FieldSchema schema) =>
    const {'file', 'new_file', 'folder'}.contains(widget) && _oneLine(schema);

/// Whether [path] is [owner] or lies in it.
bool isUnder(String path, String owner) =>
    path == owner ||
    owner.isNotEmpty &&
        (path.startsWith('$owner.') || path.startsWith('$owner['));

/// A one-line path field, which the form may add to.
bool isPathField(FormFieldSlot slot, ChoicesFor? choicesFor) =>
    slot.pathKind != null &&
    _oneLine(slot.schema) &&
    choicesFor?.call(slot) == null;

/// The name a save dialog can suggest for [path], or null.
String? fileName(String? path) {
  final name = path?.split(RegExp(r'[/\\]')).last;
  if (name == null || name == '.' || name == '..') return null;
  return name.isEmpty || name.contains(RegExp(r'[:\u0000-\u001f]'))
      ? null
      : name;
}

String _inFolder(String folder, String name) {
  final separator = folder.contains(r'\') && !folder.contains('/') ? r'\' : '/';
  return folder.endsWith(separator) ? '$folder$name' : '$folder$separator$name';
}

class PathPickers {
  const PathPickers({
    required this.folders,
    required this.local,
    required this.refused,
  });

  final List<String> folders;
  final bool local;
  final ValueChanged<String> refused;

  /// The system's choosers name a path the app may keep.
  bool get system => local && pickersGivePaths;

  /// Whether there is any way but typing to fill a field of [kind], with
  /// [proposal] the path the app proposes for it.
  bool offers(PathKind? kind, String? proposal) =>
      system ||
      proposal != null ||
      (kind == PathKind.folder && folders.isNotEmpty);

  /// The system's chooser for a field, or the app's [folders] for a folder.
  Future<String?> pick(
    BuildContext context,
    String path,
    PathKind kind, {
    String? name,
  }) async {
    if (kind == PathKind.folder && folders.isNotEmpty) {
      return _listed(context, folders);
    }
    try {
      switch (kind) {
        case PathKind.file:
          switch (await pickFiles(context, multiple: false)) {
            case PickedFiles(files: [final file, ...]) when file.path != null:
              return file.path;
            case PickCancelled():
              return null;
            case PickRefused() || PickedFiles():
              break;
          }
        case PathKind.newFile:
          switch (await pickExistingOrNewFile(context, name: name)) {
            case PickedNewFile(:final path):
              return path;
            case NewFileCancelled():
              return null;
            case NewFileRefused():
              break;
          }
        case PathKind.folder:
          switch (await pickFolder(context)) {
            case PickedFolder(:final path):
              return path;
            case FolderCancelled():
              return null;
            case FolderRefused():
              break;
          }
      }
    } on PlatformException {
      // A native picker can be absent even on a system that supports one.
    } on MissingPluginException {
      // The runner may have no file picker plugin registered.
    } on UnimplementedError {
      // A plugin may implement only some of the chooser methods.
    }
    if (context.mounted) refused(path);
    return null;
  }

  /// Whether the form's own button for a field of [kind] has the person choose
  /// one of [folders], rather than putting [proposal] there.
  bool asks(PathKind? kind, String? proposal) =>
      folders.isNotEmpty &&
      (kind == PathKind.folder ||
          kind == PathKind.newFile && fileName(proposal) != null);

  /// What the form's own button does where no system chooser gives a path: a
  /// folder of the app's [folders], for a new file with [proposal]'s name in
  /// it, else the proposal itself.
  Future<String?> offered(
    BuildContext context,
    PathKind? kind,
    String? proposal,
  ) async {
    if (!asks(kind, proposal)) return proposal;
    if (kind == PathKind.folder) {
      return _listed(context, {?proposal, ...folders}.toList());
    }
    final folder = folders.length == 1
        ? folders.single
        : await _listed(context, folders);
    return folder == null ? null : _inFolder(folder, fileName(proposal)!);
  }

  Future<String?> _listed(BuildContext context, List<String> paths) {
    final words = formWords(context);
    return showShellDialog<String>(
      context,
      selectableText: false,
      builder: (context) => ShellDialog(
        title: words('form.chooseFolder'),
        body: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            for (final path in paths)
              TextButton(
                onPressed: () => Navigator.of(context).pop(path),
                child: Text(path),
              ),
          ],
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.of(context).pop(),
            child: Text(words('form.close')),
          ),
        ],
      ),
    );
  }
}

/// A path field's control as drawn. It is in [shown] while there, and calls
/// [look] as it appears and as the focus goes from it.
class PathField extends StatefulWidget {
  const PathField({
    super.key,
    required this.slot,
    required this.shown,
    required this.look,
    required this.child,
  });

  final FormFieldSlot slot;
  final Set<PathFieldState> shown;
  final VoidCallback look;
  final Widget child;

  @override
  State<PathField> createState() => PathFieldState();
}

class PathFieldState extends State<PathField> {
  final node = FocusNode(canRequestFocus: false, skipTraversal: true);

  @override
  void initState() {
    super.initState();
    widget.shown.add(this);
    widget.look();
  }

  @override
  void dispose() {
    widget.shown.remove(this);
    node.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => Focus(
    focusNode: node,
    includeSemantics: false,
    onFocusChange: (has) {
      if (!has) widget.look();
    },
    child: widget.child,
  );
}
