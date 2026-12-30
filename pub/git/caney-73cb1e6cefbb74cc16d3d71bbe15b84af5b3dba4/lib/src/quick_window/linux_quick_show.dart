import 'dart:ffi' hide Size;
import 'dart:ui' show Offset, PlatformDispatcher, Size;

import '../windows/gtk_windows.dart';
import '../windows/main_show.dart' show soon;
import '../windows/seam.dart' show QuickView;
import '../windows/x11_places.dart';
import 'quick_show.dart';

typedef _Ptr = Pointer<Void>;

final _process = DynamicLibrary.process();
void Function(_Ptr, int) _set(String symbol) => _process
    .lookupFunction<Void Function(_Ptr, Int32), void Function(_Ptr, int)>(
      symbol,
    );
_Ptr Function(_Ptr) _of(String symbol) =>
    _process.lookupFunction<_Ptr Function(_Ptr), _Ptr Function(_Ptr)>(symbol);
final _setDecorated = _set('gtk_window_set_decorated');
final _setAbove = _set('gtk_window_set_keep_above');
final _skipTaskbar = _set('gtk_window_set_skip_taskbar_hint');
final _skipPager = _set('gtk_window_set_skip_pager_hint');
final _setKind = _set('gtk_window_set_type_hint');
final _display = _process.lookupFunction<_Ptr Function(), _Ptr Function()>(
  'gdk_display_get_default',
);
final _seat = _of('gdk_display_get_default_seat');
final _pointer = _of('gdk_seat_get_pointer');
final _position = _process
    .lookupFunction<
      Void Function(_Ptr, _Ptr, Pointer<Int32>, Pointer<Int32>),
      void Function(_Ptr, _Ptr, Pointer<Int32>, Pointer<Int32>)
    >('gdk_device_get_position');

/// GTK's window of the view. On X11 it is over the others and where it is put; Wayland lets no program choose either.
final class LinuxQuickShow implements QuickShow {
  final GtkWindows? _gtk = GtkWindows.load();
  final _places = X11Places();
  bool _held = false;

  @override
  bool get hiddenCounts => false;

  @override
  bool get locked => false;

  // GTK may be called on the thread of its main loop alone, and a runner can keep Dart on another.
  void _on(QuickView view, void Function(GtkWindows gtk, _Ptr window) use) {
    final gtk = _gtk;
    final engine = PlatformDispatcher.instance.engineId;
    if (gtk == null || engine == null || !gtk.canHide || !gtk.onMainThread) {
      return;
    }
    final window = gtk.windowForView(engine, view.view);
    if (window != null) use(gtk, window);
  }

  @override
  void prepare(QuickView view) => _on(view, (gtk, window) {
    gtk.holdFirstFrame(window, view.view, hold: true);
    _held = true;
    _setDecorated(window, 0);
    _setAbove(window, 1);
    _skipTaskbar(window, 1);
    _skipPager(window, 1);
    // GDK_WINDOW_TYPE_HINT_UTILITY.
    _setKind(window, 5);
  });

  @override
  Future<bool> open(QuickView view, Size size, String? token) async {
    bool Function()? active;
    final first = _held;
    _on(view, (gtk, window) {
      if (_held) gtk.holdFirstFrame(window, view.view, hold: false);
      _held = false;
      // One that no person can resize, which small desktops let float.
      view.resize(size);
      if (onX11) {
        _places.place(view.view, quickFrame(_at(gtk), size, _places.areas));
      }
      if (token != null && token.isNotEmpty) {
        gtk.setStartupNotificationId(window, token);
      }
      gtk.presentWithTime(window, gtk.presentTime(window));
      active = () => gtk.isActive(window);
    });
    return active != null &&
        await soon(active!, most: Duration(milliseconds: first ? 1500 : 500));
  }

  Offset _at(GtkWindows gtk) {
    final numbers = gtk.gMalloc0(8).cast<Int32>();
    try {
      _position(_pointer(_seat(_display())), nullptr, numbers, numbers + 1);
      return Offset(numbers[0].toDouble(), numbers[1].toDouble());
    } finally {
      gtk.gFree(numbers.cast());
    }
  }

  @override
  void resize(QuickView view, Size size) {
    view.resize(size);
    if (!onX11) return;
    final frame = _places.frameOf(view.view);
    if (frame == null) return;
    _places.place(
      view.view,
      quickFrame(frame.area.center, size, _places.areas),
    );
  }

  @override
  Future<void> close(QuickView view, {required bool giveBack}) async =>
      _on(view, (gtk, window) => gtk.hide(window));
}
