import 'dart:ffi' show Pointer;
import 'dart:io' show Platform, ProcessSignal;
import 'dart:ui' show PlatformDispatcher;

import 'package:flutter/foundation.dart'
    show debugPrint, kDebugMode, visibleForTesting;

import '../files/win32_files.dart'
    show
        Win32OleCalls,
        WindowEnd,
        isWindowThread,
        onEngineEnd,
        retireRunnerOf,
        topLevelWindowOf;
import '../main_view.dart';
import 'linux_exit.dart';
import 'win32_procedure.dart';

/// Whether an app ends itself here: one of a phone is the system's to end.
bool get appsEnd => Platform.isWindows || Platform.isLinux || Platform.isMacOS;

/// To be called just before Flutter is asked to end the app: on Linux the process then ends by its exit code and by no signal.
void beforeExit() {
  if (Platform.isLinux && !Platform.environment.containsKey('FLUTTER_TEST')) {
    leaveLibrariesUp();
  }
}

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

/// Has every request to close the window of [view], one made in Dart, come to [closing], on Windows, where Flutter's engine keeps some; and,
/// while [heeds] says so, calls [minimized] after each minimise by the person that its messages tell of. The answer stops it; null
/// where nothing is kept.
void Function()? hearCloses(
  int view,
  void Function() closing, {
  bool Function()? heeds,
  void Function()? minimized,
}) {
  final window = Platform.isWindows ? topLevelWindowOf(view) : 0;
  return window == 0
      ? null
      : takeCloses(
          Pointer.fromAddress(window),
          closing,
          heeds: heeds,
          minimized: minimized,
        ).end;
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

/// Windows' engine as [watchEngineEnd] sees it.
abstract interface class EngineEnd {
  /// Whether Dart runs on the thread of the app's windows, which the engine calls on; null with no window to tell by.
  bool? get onWindowThread;

  /// Has [ending] called as the engine ends.
  void listen(void Function() ending);
}

final class _Win32Engine implements EngineEnd {
  const _Win32Engine();

  @override
  bool? get onWindowThread {
    for (final view in PlatformDispatcher.instance.views) {
      final window = topLevelWindowOf(view.viewId);
      if (window != 0) return isWindowThread(window);
    }
    return null;
  }

  @override
  void listen(void Function() ending) => onEngineEnd(ending);
}

EngineEnd? _engineForTesting;
bool _hearsEngine = false, _saidThread = false;

/// Stands in for the engine in caney's own tests, and has it asked anew.
@visibleForTesting
set engineEndForTesting(EngineEnd? engine) {
  _engineForTesting = engine;
  _hearsEngine = false;
}

/// Has [ending] called as Windows' engine ends, whatever ends it and whether or not a window is left: once it has destroyed its windows, and
/// before it shuts Dart down. The first one given stays for the life of the engine.
void watchEngineEnd(void Function() ending) {
  if (_hearsEngine) return;
  var engine = _engineForTesting;
  if (engine == null) {
    // Not in a debug build: nothing takes it back from the engine, and after a hot restart it would call code that is gone.
    if (kDebugMode ||
        !Platform.isWindows ||
        Platform.environment.containsKey('FLUTTER_TEST')) {
      return;
    }
    engine = const _Win32Engine();
  }
  final onWindowThread = engine.onWindowThread;
  // Where Dart has a thread of its own the engine would call it from another, which ends the process.
  if (onWindowThread == false && !_saidThread) {
    _saidThread = true;
    debugPrint(
      'caney: Dart does not run on the window\'s thread; an app is not ended for a file dialog that answers nothing',
    );
  }
  if (onWindowThread != true) return;
  _hearsEngine = true;
  engine.listen(ending);
}
