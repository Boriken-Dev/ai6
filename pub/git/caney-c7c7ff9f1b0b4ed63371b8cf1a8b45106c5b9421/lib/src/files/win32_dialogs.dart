import '../windows/app_end.dart';
import '../windows/app_life.dart';

/// What a dialog is asked for.
sealed class DialogAsk {
  const DialogAsk();
}

/// An open dialog for one file, or several when [multiple], of [extensions] (none: any), opened at [start] when it is there.
final class OpenAsk extends DialogAsk {
  const OpenAsk({
    required this.multiple,
    this.extensions = const [],
    this.start,
  });
  final bool multiple;
  final List<String> extensions;
  final String? start;
}

/// A save dialog suggesting [name], opened at [start] when it is there.
final class SaveAsk extends DialogAsk {
  const SaveAsk(this.name, {this.start});
  final String? name;
  final String? start;
}

/// A dialog that chooses a folder, opened at [start] when it is there.
final class FolderAsk extends DialogAsk {
  const FolderAsk(this.start);
  final String? start;
}

/// How a dialog ended.
sealed class DialogOutcome {
  const DialogOutcome();
}

/// The person chose [paths].
final class DialogChosen extends DialogOutcome {
  const DialogChosen(this.paths);
  final List<String> paths;
}

/// The person closed it, or its window or the app went.
final class DialogCancelled extends DialogOutcome {
  const DialogCancelled();
}

/// No dialog, or no answer from one: [why] says what failed.
final class DialogRefused extends DialogOutcome {
  const DialogRefused(this.why);
  final String why;
}

/// `HRESULT_FROM_WIN32(ERROR_CANCELLED)`: what `Show` answers for a dialog closed with nothing chosen.
const dialogCancelled = 0x800704C7 - 0x100000000;

const fosOverwritePrompt = 0x2;
const fosNoChangeDir = 0x8;
const fosForceFileSystem = 0x40;
const fosAllowMultiSelect = 0x200;
const fosPathMustExist = 0x800;
const fosFileMustExist = 0x1000;
const fosPickFolders = 0x20;

/// One `IFileOpenDialog` or `IFileSaveDialog`, on the thread that made it.
abstract interface class ComDialog {
  void addOptions(int options);

  /// The kinds of file to choose from, each a pattern list (`*.png;*.jpg`), the first one chosen.
  void setFilters(List<String> patterns);
  void setName(String name);

  /// The folder it opens at; one that is not there is let be.
  void setFolder(String path);
  void setDefaultExtension(String extension);

  /// Returns when the dialog is closed: the HRESULT.
  int show(int owner);

  /// The paths chosen, after a [show] that answered 0; null when one could not be had.
  List<String>? results();

  /// Ends a [show] under way as cancelled, with what it has open over itself.
  void close();
  void release();
}

/// What a dialog's thread calls besides.
abstract interface class DialogThreadCalls {
  /// `OleInitialize`: the HRESULT.
  int initialize();
  void uninitialize();

  /// A new dialog, or none and the HRESULT that says why.
  ({ComDialog? dialog, int result}) create({required bool save});

  /// Calls [tick] over and over from this thread's message loop, until the answer is called.
  void Function() every(void Function() tick);
  bool isWindow(int window);

  /// `GetLongPathNameW` of a path written with its `\\?\` mark: the same with no short name in it, null when there is no such file.
  String? longPath(String path);

  /// Whether the app's thread has asked for the dialog to close.
  bool get cancelled;
}

DialogRefused _refused(String call, int result) =>
    DialogRefused('$call: 0x${(result & 0xFFFFFFFF).toRadixString(16)}');

/// Runs one dialog of the window [owner] on this thread, from start to end, and lets go of all it took.
DialogOutcome runDialog(DialogThreadCalls calls, DialogAsk ask, int owner) {
  bool gone() => calls.cancelled || !calls.isWindow(owner);
  DialogOutcome failed(String call, int result) =>
      gone() ? const DialogCancelled() : _refused(call, result);
  // Nothing the system may be long over is begun for a request that is cancelled.
  if (gone()) return const DialogCancelled();
  final initialized = calls.initialize();
  if (initialized < 0) return failed('OleInitialize', initialized);
  try {
    if (gone()) return const DialogCancelled();
    final (:dialog, :result) = calls.create(save: ask is SaveAsk);
    if (dialog == null) return failed('CoCreateInstance', result);
    try {
      return _run(calls, dialog, ask, gone, owner);
    } finally {
      dialog.release();
    }
  } finally {
    calls.uninitialize();
  }
}

// The longest a file's name can be. The save dialog's box takes 259 characters of typing, so this is the shorter bound.
const _longestName = 255;

// A longer end after a dot is not kept as an extension where a name is cut.
const _longestExtension = 12;

/// [name] as a save dialog may be given it. Windows reads `%NAME%` in its box as a variable and takes no `< > " | ? *`: each of these is
/// made `_`. One longer than a file name can be is cut, in front of an extension of 12 characters at most.
String suggestedName(String name) {
  final clean = name.replaceAll(RegExp('[%<>"|?*]'), '_');
  if (clean.length <= _longestName) return clean;
  final extension = _extensionOf(clean);
  final end = extension != null && extension.length <= _longestExtension
      ? '.$extension'
      : '';
  var keep = _longestName - end.length;
  // Not between the halves of a surrogate pair.
  if (clean.codeUnitAt(keep - 1) & 0xFC00 == 0xD800) keep--;
  // No name ends in a dot or a space, and an extension alone is no name.
  final stem = clean.substring(0, keep).replaceFirst(RegExp(r'[. ]+$'), '');
  return '${stem.isEmpty ? '_' : stem}$end';
}

// The extension of a file name, or null: `.env` and `README` have none, and neither does the end of `Mr. Smith`.
String? _extensionOf(String name) {
  final dot = name.lastIndexOf('.');
  if (dot <= 0) return null;
  final extension = name.substring(dot + 1);
  return RegExp(r'^[^\s;*?]+$').hasMatch(extension) ? extension : null;
}

void _startAt(ComDialog dialog, String? start) {
  if (start == null || start.isEmpty) return;
  // The shell reads no forward slash.
  dialog.setFolder(start.replaceAll('/', r'\'));
}

DialogOutcome _run(
  DialogThreadCalls calls,
  ComDialog dialog,
  DialogAsk ask,
  bool Function() gone,
  int owner,
) {
  // Before anything is set too: the folder to start at may be on a share that answers nothing.
  if (gone()) return const DialogCancelled();
  const always = fosForceFileSystem | fosNoChangeDir | fosPathMustExist;
  switch (ask) {
    case SaveAsk(:final name, :final start):
      dialog.addOptions(always | fosOverwritePrompt);
      if (name != null) {
        final suggested = suggestedName(name);
        // The default extension is what the dialog gives a name typed without one.
        if (_extensionOf(suggested) case final extension?) {
          dialog
            ..setFilters(['*.$extension', '*.*'])
            ..setDefaultExtension(extension);
        }
        dialog.setName(suggested);
      }
      _startAt(dialog, start);
    case OpenAsk(:final multiple, :final extensions, :final start):
      dialog.addOptions(
        always | fosFileMustExist | (multiple ? fosAllowMultiSelect : 0),
      );
      if (extensions.isNotEmpty) {
        dialog.setFilters([extensions.map((it) => '*.$it').join(';')]);
      }
      _startAt(dialog, start);
    case FolderAsk(:final start):
      dialog.addOptions(always | fosPickFolders);
      _startAt(dialog, start);
  }
  if (gone()) return const DialogCancelled();
  final stop = calls.every(() {
    if (gone()) dialog.close();
  });
  final int shown;
  try {
    shown = dialog.show(owner);
  } finally {
    stop();
  }
  if (shown == dialogCancelled || (shown < 0 && gone())) {
    return const DialogCancelled();
  }
  if (shown < 0) return _refused('Show', shown);
  final paths = dialog.results();
  return paths == null || paths.isEmpty || paths.contains('')
      ? const DialogRefused('what was chosen has no path')
      : DialogChosen([for (final path in paths) _whole(calls, path)]);
}

// The path the person knows. For one too long for its caller the shell answers short names (`LONGFO~1`), or the `\\?\` mark.
String _whole(DialogThreadCalls calls, String path) {
  var marked = path;
  if (path.startsWith(r'\\') && !path.startsWith(r'\\?\')) {
    marked = '$_longShare${path.substring(2)}';
  } else if (RegExp(r'^[A-Za-z]:\\').hasMatch(path)) {
    marked = '$_long$path';
  }
  if (path.contains('~')) {
    var long = calls.longPath(marked);
    // A file to be saved is not there yet: its folder is.
    if (long == null) {
      final name = marked.lastIndexOf(r'\');
      final folder = calls.longPath(marked.substring(0, name));
      if (folder != null) long = '$folder${marked.substring(name)}';
    }
    marked = long ?? marked;
  }
  if (marked.startsWith(_longShare)) {
    return r'\\' + marked.substring(_longShare.length);
  }
  return RegExp(r'^\\\\\?\\[A-Za-z]:\\').hasMatch(marked)
      ? marked.substring(_long.length)
      : marked;
}

const _long = r'\\?\';
const _longShare = r'\\?\UNC\';

/// A dialog under way on its thread.
abstract interface class RunningDialog {
  Future<DialogOutcome> get outcome;

  /// Asks it to close as cancelled.
  void cancel();

  /// [cancel], and returns only once the dialog is gone from the screen: for a window or an app that is going. False when it was given
  /// up on: it answers nothing, and its thread is still inside the system. One given up on before is only looked at, unless [again]
  /// waits for it as long as the first time.
  bool cancelNow({bool again = false});
}

/// What the app's thread does for its dialogs.
abstract interface class DialogHost {
  /// The top-level window the view [viewId] is drawn in; 0 when it has none.
  int windowOf(int viewId);

  /// Calls [ending] just before [window] is destroyed, until the answer is called.
  void Function() watchEnd(int window, void Function() ending);

  RunningDialog start(DialogAsk ask, int owner);

  /// Ends the process there and then.
  void endProcess();
}

/// The open and save dialogs of the app's windows: one a window at a time. A dialog goes with its window, as the main one is hidden too, and
/// with the app.
final class FileDialogs {
  FileDialogs(this.host);

  final DialogHost host;
  final _open = <int, RunningDialog>{};

  /// Whether the window of the view [viewId] has a dialog open.
  bool isOpen(int? viewId) =>
      viewId != null && _open.containsKey(host.windowOf(viewId));

  /// Shows the dialog [ask] describes over the window of the view [viewId]; the dialog is started before this returns.
  Future<DialogOutcome> show(int? viewId, DialogAsk ask) async {
    if (appLife.isEnding) return const DialogRefused('the app is ending');
    final owner = viewId == null ? 0 : host.windowOf(viewId);
    if (owner == 0) return const DialogRefused('no window asked');
    if (_open.containsKey(owner)) {
      return const DialogRefused('the window has a dialog open');
    }
    // A window that is hidden has no dialog on the screen.
    final main = appLife.main?.view == viewId ? appLife.main : null;
    if (main?.isHidden ?? false) {
      return const DialogRefused('the window is hidden');
    }
    final RunningDialog dialog;
    try {
      dialog = host.start(ask, owner);
    } catch (error) {
      return DialogRefused('$error');
    }
    if (_open.isEmpty) {
      appEnd.add(_closeAll, atOnce: _closeAllNow, onceSure: true);
    }
    _open[owner] = dialog;
    final unwatch = host.watchEnd(owner, dialog.cancelNow);
    final unwatchHide = main?.watchHide(dialog.cancel);
    try {
      return await dialog.outcome;
    } catch (error) {
      return DialogRefused('$error');
    } finally {
      unwatch();
      unwatchHide?.call();
      _open.remove(owner);
      if (_open.isEmpty) appEnd.remove(_closeAll);
    }
  }

  Future<void> _closeAll() async {
    final open = _open.values.toList();
    for (final dialog in open) {
      dialog.cancel();
    }
    // One that fails tells whoever asked for it, and does not call the end off.
    await Future.wait([
      for (final dialog in open)
        dialog.outcome.then<void>((_) {}, onError: (Object _) {}),
    ]);
  }

  // The app is ending, or its main window is going: every dialog goes now.
  void _closeAllNow() {
    for (final dialog in _open.values.toList()) {
      dialog.cancelNow();
    }
    appEnd.lastly(_endIfHeld);
  }

  // The engine does not finish ending while a dialog's thread is inside the system, and nothing takes it out of there: with such a one
  // the process is ended. What is open is looked at as the engine ends, not before: one given up on may only have been slow, and one may
  // have been opened since. The first that stays decides.
  void _endIfHeld() {
    if (_open.values.toList().any((dialog) => !dialog.cancelNow(again: true))) {
      host.endProcess();
    }
  }
}
