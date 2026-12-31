import 'dart:ffi';
import 'dart:ui' show PlatformDispatcher;

import 'gtk_windows.dart';
import 'main_show.dart';

/// GTK's window of the view. Wayland has no window that is minimised and says so, and sway none at all.
final class LinuxMainShow implements MainShow {
  final GtkWindows? _gtk = GtkWindows.load();

  // Where an X11 window was as it was hidden.
  (int, int)? _corner;
  bool _held = false;

  // GTK may be called on the thread of its main loop alone, and a runner can keep Dart on another.
  void _on(int view, void Function(GtkWindows gtk, Pointer<Void> window) use) {
    final gtk = _gtk;
    final engine = PlatformDispatcher.instance.engineId;
    if (gtk == null || engine == null || !gtk.canHide || !gtk.onMainThread) {
      return;
    }
    final window = gtk.windowForView(engine, view);
    if (window != null) use(gtk, window);
  }

  @override
  void holdBack(int view) => _on(view, (gtk, window) {
    gtk.holdFirstFrame(window, view, hold: true);
    _held = true;
  });

  void _release(GtkWindows gtk, Pointer<Void> window, int view) {
    if (_held) gtk.holdFirstFrame(window, view, hold: false);
    _held = false;
  }

  @override
  void show(int view, {required bool minimized}) => _on(view, (gtk, window) {
    if (minimized) {
      // Its first frame, still to come, would present it.
      if (!_held && !gtk.isVisible(window)) holdBack(view);
      gtk
        ..iconify(window)
        ..show(window);
      return;
    }
    _release(gtk, window, view);
    _present(gtk, window);
  });

  @override
  bool minimize(int view) {
    var unseen = false;
    _on(view, (gtk, window) => unseen = !gtk.isVisible(window));
    if (unseen) show(view, minimized: true);
    return unseen;
  }

  void _present(GtkWindows gtk, Pointer<Void> window) {
    // One that was hidden while minimised would come back minimised.
    if (!gtk.isVisible(window)) gtk.deiconify(window);
    if (_corner case final corner?) {
      _corner = null;
      if (corner != (0, 0)) gtk.move(window, corner);
    }
    gtk.presentWithTime(window, gtk.presentTime(window));
  }

  @override
  void hide(int view) {
    var there = true;
    _on(view, (gtk, window) {
      there = gtk.isVisible(window);
      if (there) _corner = gtk.hide(window);
    });
    // One that is not on the screen yet comes there with its first frame.
    if (!there && !_held) holdBack(view);
  }

  @override
  Future<bool> raise(int view, String? token) async {
    bool Function()? active;
    // One that was never drawn is on the screen only after its first frame.
    final first = _held;
    _on(view, (gtk, window) {
      _release(gtk, window, view);
      if (token != null && token.isNotEmpty) {
        gtk.setStartupNotificationId(window, token);
      }
      _present(gtk, window);
      active = () => gtk.isActive(window);
    });
    return active != null &&
        await soon(active!, most: Duration(milliseconds: first ? 1500 : 500));
  }

  @override
  void listen(void Function() wanted) {}

  // GTK says that a window of X11 is minimised also where a window manager only puts it behind another, as i3 does in its
  // tabs: the window's own `WM_STATE` tells the two apart. Wayland never says that a window is minimised.
  @override
  bool isMinimizedByPerson(int view) {
    var iconic = false;
    _on(view, (gtk, window) => iconic = gtk.isIconic(window));
    return iconic;
  }

  @override
  bool get unminimizesToHide => false;

  @override
  void dispose() {}
}
