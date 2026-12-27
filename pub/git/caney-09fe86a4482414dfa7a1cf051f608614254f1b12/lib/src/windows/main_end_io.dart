import 'dart:ffi' show Pointer;
import 'dart:io' show Platform, ProcessSignal;
import 'dart:ui' show PlatformDispatcher;

import '../files/win32_files.dart'
    show Win32OleCalls, WindowEnd, retireRunnerOf, topLevelWindowOf;
import '../main_view.dart';
import 'win32_procedure.dart';

/// Whether an app ends itself here: one of a phone is the system's to end.
bool get appsEnd => Platform.isWindows || Platform.isLinux || Platform.isMacOS;

/// Calls [ending] as the person signs out or the computer goes off, as far as the system says so and may be heard: by a message to the window
/// of [view] on Windows, by SIGTERM on Linux. macOS asks the app to end, as for Cmd+Q. The answer stops it.
void Function()? watchSessionEnd(int view, void Function() ending) {
  if (Platform.isLinux) {
    return ProcessSignal.sigterm.watch().listen((_) => ending()).cancel;
  }
  final window = Platform.isWindows ? topLevelWindowOf(view) : 0;
  if (window == 0) return null;
  return ProcedureBefore(Pointer.fromAddress(window), (message, wParam, _) {
    if (message == _wmEndSession && wParam != 0) ending();
    return null;
  }).end;
}

const _wmEndSession = 0x16;

/// Has every request to close the window of [view], one made in Dart, come to [closing], on Windows, where Flutter's engine keeps some. The answer
/// stops it; null where nothing is kept.
void Function()? hearCloses(int view, void Function() closing) {
  final window = Platform.isWindows ? topLevelWindowOf(view) : 0;
  return window == 0
      ? null
      : takeCloses(Pointer.fromAddress(window), closing).end;
}

WindowEnd? _end;
void Function()? _ending;

/// Lets an app on Windows' stock runner end by a call: `exitApplication`, or the closing of a main window made in Dart. The runner takes the
/// engine's view down then while its own window is still there, and goes on handing that window's messages to the view: the first one that
/// came (`WM_PARENTNOTIFY`, `WM_ERASEBKGND`) reached a view that was gone, and the process died of it with 0xC000041D, before the other
/// windows had closed. False where there is no such view.
bool guardMainEnd() {
  if (_end != null) return true;
  final id = PlatformDispatcher.instance.implicitView?.viewId;
  if (!Platform.isWindows || id == null) return false;
  final window = topLevelWindowOf(id);
  if (window == 0) return false;
  final view = Win32OleCalls().viewWindow(window);
  _end = WindowEnd(view, () {
    mainIsGoing = true;
    retireRunnerOf(view);
    _ending?.call();
  });
  return true;
}

/// Calls [ending] just before the view of a stock runner is destroyed, however the app ends but for `exit()`: on Windows the closing of the
/// runner's window ends it unasked while another window of it is open. The answer stops it; null where there is no such view, or the app is
/// told of its end otherwise.
void Function()? watchMainEnd(void Function() ending) {
  if (!guardMainEnd()) return null;
  _ending = ending;
  return () => _ending = null;
}
