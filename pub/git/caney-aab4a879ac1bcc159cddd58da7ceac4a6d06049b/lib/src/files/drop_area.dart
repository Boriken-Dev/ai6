import 'package:flutter/foundation.dart' show listEquals;
import 'package:flutter/rendering.dart' show HitTestResult;
import 'package:flutter/scheduler.dart';
import 'package:flutter/services.dart' show HardwareKeyboard;
import 'package:flutter/widgets.dart';

import 'listen_io.dart' if (dart.library.js_interop) 'listen_web.dart';
import 'window_file.dart';

/// Takes the files dropped on it, in whichever window it is drawn.
///
/// A drop goes to what the person sees: the innermost area on Flutter's hit-test path at the point, so a hidden tab, a place under
/// a dialog and one scrolled out of sight take nothing. Each file goes to one place only. [WindowsHost] answers every drag of files
/// over the app's windows, so a file dropped elsewhere does not open in the browser.
///
/// A browser, Windows, macOS and Linux deliver drops (on a desktop, files that have a path: see `AGENTS.md`).
///
/// On a desktop a folder dropped is given too, as a [WindowFile] with its `path`, a null `size` and bytes that cannot be read:
/// `readAsBytes` throws a `FileSystemException`. `FileSystemEntity.isDirectorySync(file.path!)` tells one.
class FileDropArea extends StatefulWidget {
  const FileDropArea({
    super.key,
    required this.onFiles,
    this.enabled = true,
    this.builder,
    required this.child,
  });

  /// Gets the files dropped; they are read when asked, not before.
  final void Function(List<WindowFile> files) onFiles;

  /// Whether the area takes drops.
  final bool enabled;

  /// Draws [child] knowing whether a drag of files is over the area now.
  final Widget Function(BuildContext context, bool over, Widget child)? builder;

  final Widget child;

  @override
  State<FileDropArea> createState() => _FileDropAreaState();
}

class _FileDropAreaState extends State<FileDropArea> {
  int? _viewId;
  bool _listening = false;
  VoidCallback? _stop;
  bool _over = false;

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    _listen();
  }

  @override
  void didUpdateWidget(FileDropArea oldWidget) {
    super.didUpdateWidget(oldWidget);
    _listen();
  }

  // The window the widget is drawn in is looked up again each time it may have moved: the old document's listener goes.
  void _listen() {
    final view = View.maybeOf(context)?.viewId;
    if (_listening == widget.enabled && (!_listening || view == _viewId)) {
      return;
    }
    _stop?.call();
    _stop = null;
    _listening = widget.enabled;
    _viewId = view;
    // The old document's drag is not this one's; the area is built again after this.
    _over = false;
    if (!widget.enabled) return;
    _stop = listenFileDrops(
      view,
      hit: _hit,
      onFiles: (files) => widget.onFiles(files),
      onOver: _setOver,
    );
  }

  // A window destroyed in the middle of a frame tells the area then: it is built again after the frame.
  void _setOver(bool over) {
    if (!mounted || _over == over) return;
    if (SchedulerBinding.instance.schedulerPhase ==
        SchedulerPhase.persistentCallbacks) {
      SchedulerBinding.instance.addPostFrameCallback((_) => _setOver(over));
      return;
    }
    setState(() => _over = over);
  }

  @override
  void dispose() {
    _stop?.call();
    super.dispose();
  }

  int? _hit(Offset where) {
    final view = _viewId;
    final target = context.findRenderObject();
    if (view == null || target == null || !target.attached) return null;
    final result = HitTestResult();
    WidgetsBinding.instance.hitTestInView(result, where, view);
    final at = result.path.toList().indexWhere(
      (entry) => identical(entry.target, target),
    );
    return at < 0 ? null : at;
  }

  // An empty part of the child would miss the path (a column hits only what it draws), so the area counts wherever it is and lets
  // what is behind it be hit too.
  @override
  Widget build(BuildContext context) => MetaData(
    behavior: HitTestBehavior.translucent,
    child: widget.builder?.call(context, _over, widget.child) ?? widget.child,
  );
}

/// Takes the files and pictures pasted while the focus is inside it; text is left to the field.
///
/// A paste goes to the innermost area that has the focus, and to none when nobody has. A paste of files alone puts nothing into
/// the field. One with text and files together puts the text in and gives the files only with [alsoWithText].
///
/// A browser delivers pastes through its document; Windows and Linux through Ctrl+V and Shift+Insert and macOS through Cmd+V, heard
/// before the focus tree (so before a field that handles the key itself), whose key goes to the field exactly when the browser's
/// paste would.
///
/// A folder pasted on a desktop is given as a [FileDropArea] gives one: a path, no size, and bytes that cannot be read.
class FilePasteArea extends StatefulWidget {
  const FilePasteArea({
    super.key,
    required this.onFiles,
    this.enabled = true,
    this.alsoWithText = false,
    required this.child,
  });

  /// Gets the files pasted; they are read when asked, not before.
  ///
  /// It runs before the field gets the paste key, in the same turn, when the paste is the field's too. On Linux the clipboard
  /// answers later and the key is held for it, so by then the person may have let the key go: `HardwareKeyboard` does not tell
  /// whether a paste came from a key.
  final void Function(List<WindowFile> files) onFiles;

  /// Whether the area takes pastes.
  final bool enabled;

  /// Whether the files of a paste that also holds text are given (the text goes into the field either way).
  final bool alsoWithText;

  final Widget child;

  @override
  State<FilePasteArea> createState() => _FilePasteAreaState();
}

class _FilePasteAreaState extends State<FilePasteArea> {
  final _node = FocusNode(
    debugLabel: 'FilePasteArea',
    canRequestFocus: false,
    skipTraversal: true,
  );
  int? _viewId;
  bool _listening = false;
  bool _alsoWithText = false;
  VoidCallback? _stop;

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    _listen();
  }

  @override
  void didUpdateWidget(FilePasteArea oldWidget) {
    super.didUpdateWidget(oldWidget);
    _listen();
  }

  void _listen() {
    final view = View.maybeOf(context)?.viewId;
    if (_listening == widget.enabled &&
        _alsoWithText == widget.alsoWithText &&
        (!_listening || view == _viewId)) {
      return;
    }
    _stop?.call();
    _stop = null;
    _listening = widget.enabled;
    _alsoWithText = widget.alsoWithText;
    _viewId = view;
    if (!widget.enabled) return;
    _stop = listenFilePastes(
      view,
      focused: () => _node.hasFocus,
      depth: () => (context as Element).depth,
      alsoWithText: widget.alsoWithText,
      onFiles: (files) => widget.onFiles(files),
      holdKey: _holdKey,
    );
  }

  // The key [event] is held; the answer gives it, late, to what has the focus, if that has it still.
  static VoidCallback _holdKey(KeyEvent event) {
    final node = FocusManager.instance.primaryFocus;
    final held = _modifiers();
    return () {
      final context = node?.context;
      if (node == null ||
          !node.hasPrimaryFocus ||
          context == null ||
          !context.mounted) {
        return;
      }
      // On its way up as the focus tree would send it. A handler asks the keyboard for the modifiers: with them let go it would
      // take the key for the letter alone, so then the field is told to paste.
      if (listEquals(_modifiers(), held)) {
        for (final each in [node, ...node.ancestors]) {
          final result = each.onKeyEvent?.call(each, event);
          if (result != null && result != KeyEventResult.ignored) return;
        }
      }
      Actions.maybeInvoke(
        context,
        const PasteTextIntent(SelectionChangedCause.keyboard),
      );
    };
  }

  static List<bool> _modifiers() {
    final keys = HardwareKeyboard.instance;
    return [
      keys.isControlPressed,
      keys.isShiftPressed,
      keys.isAltPressed,
      keys.isMetaPressed,
    ];
  }

  @override
  void dispose() {
    _stop?.call();
    _node.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => Focus(
    focusNode: _node,
    canRequestFocus: false,
    skipTraversal: true,
    child: widget.child,
  );
}
