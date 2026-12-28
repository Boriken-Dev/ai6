import 'dart:convert';
import 'dart:ffi';

// GTK 3 over dart:ffi for the window of a Flutter view: to the front, away and back.

/// GLib's list.
final class GList extends Struct {
  external Pointer<Void> data;
  external Pointer<GList> next;
  external Pointer<GList> prev;
}

/// The calls, or null where this process has no GTK or no Flutter view.
final class GtkWindows {
  GtkWindows._({
    required this.gMainContextDefault,
    required this.gMainContextIsOwner,
    required this.gListFree,
    required this.gMalloc0,
    required this.gFree,
    required this.gTypeCheckInstanceIsA,
    required this.gtkWindowListToplevels,
    required this.gtkContainerGetType,
    required this.gtkContainerGetChildren,
    required this.gtkWindowPresentWithTime,
    required this.gtkWidgetGetDisplay,
    required this.flViewGetType,
    required this.flViewGetEngine,
    required this.flViewGetId,
    required this.gdkWaylandDisplayGetType,
    required this.gdkWaylandDisplaySetStartupNotificationId,
    required this.gtkWidgetGetWindow,
    required this.gdkX11DisplayGetType,
    required this.gdkX11GetServerTime,
    required this._more,
  });

  final _MainCalls? _more;

  static bool _attempted = false;
  static GtkWindows? _cached;

  final Pointer<Void> Function() gMainContextDefault;
  final int Function(Pointer<Void>) gMainContextIsOwner;
  final void Function(Pointer<GList>) gListFree;
  final Pointer<Void> Function(int) gMalloc0;
  final void Function(Pointer<Void>) gFree;
  final int Function(Pointer<Void>, int) gTypeCheckInstanceIsA;
  final Pointer<GList> Function() gtkWindowListToplevels;
  final int Function() gtkContainerGetType;
  final Pointer<GList> Function(Pointer<Void>) gtkContainerGetChildren;
  final void Function(Pointer<Void>, int) gtkWindowPresentWithTime;
  final Pointer<Void> Function(Pointer<Void>) gtkWidgetGetDisplay;
  final int Function() flViewGetType;
  final Pointer<Void> Function(Pointer<Void>) flViewGetEngine;
  final int Function(Pointer<Void>) flViewGetId;
  final int Function()? gdkWaylandDisplayGetType;
  final void Function(Pointer<Void>, Pointer<Uint8>)?
  gdkWaylandDisplaySetStartupNotificationId;
  final Pointer<Void> Function(Pointer<Void>)? gtkWidgetGetWindow;
  final int Function()? gdkX11DisplayGetType;
  final int Function(Pointer<Void>)? gdkX11GetServerTime;

  static GtkWindows? load() {
    if (_attempted) return _cached;
    _attempted = true;
    final libs = <DynamicLibrary>[DynamicLibrary.process()];
    for (final name in [
      'libflutter_linux_gtk.so',
      'libgtk-3.so.0',
      'libgdk-3.so.0',
      'libgobject-2.0.so.0',
      'libglib-2.0.so.0',
    ]) {
      try {
        libs.add(DynamicLibrary.open(name));
      } on ArgumentError {
        // Library is not loaded in this host (such as flutter_tester).
      }
    }

    Pointer<Void>? lookup(String symbol) {
      for (final lib in libs) {
        if (lib.providesSymbol(symbol)) return lib.lookup<Void>(symbol);
      }
      return null;
    }

    final gMainContextDefaultSym = lookup('g_main_context_default');
    final gMainContextIsOwnerSym = lookup('g_main_context_is_owner');
    final gListFreeSym = lookup('g_list_free');
    final gMalloc0Sym = lookup('g_malloc0');
    final gFreeSym = lookup('g_free');
    final gTypeCheckSym = lookup('g_type_check_instance_is_a');
    final gtkWindowListToplevelsSym = lookup('gtk_window_list_toplevels');
    final gtkContainerGetTypeSym = lookup('gtk_container_get_type');
    final gtkContainerGetChildrenSym = lookup('gtk_container_get_children');
    final gtkWindowPresentWithTimeSym = lookup('gtk_window_present_with_time');
    final gtkWidgetGetDisplaySym = lookup('gtk_widget_get_display');
    final flViewGetTypeSym = lookup('fl_view_get_type');
    final flViewGetEngineSym = lookup('fl_view_get_engine');
    final flViewGetIdSym = lookup('fl_view_get_id');

    if (gMainContextDefaultSym == null ||
        gMainContextIsOwnerSym == null ||
        gListFreeSym == null ||
        gMalloc0Sym == null ||
        gFreeSym == null ||
        gTypeCheckSym == null ||
        gtkWindowListToplevelsSym == null ||
        gtkContainerGetTypeSym == null ||
        gtkContainerGetChildrenSym == null ||
        gtkWindowPresentWithTimeSym == null ||
        gtkWidgetGetDisplaySym == null ||
        flViewGetTypeSym == null ||
        flViewGetEngineSym == null ||
        flViewGetIdSym == null) {
      return null;
    }

    final waylandTypeSym = lookup('gdk_wayland_display_get_type');
    final waylandStartupSym = lookup(
      'gdk_wayland_display_set_startup_notification_id',
    );
    final getWindowSym = lookup('gtk_widget_get_window');
    final x11TypeSym = lookup('gdk_x11_display_get_type');
    final x11TimeSym = lookup('gdk_x11_get_server_time');

    _cached = GtkWindows._(
      gMainContextDefault: gMainContextDefaultSym
          .cast<NativeFunction<Pointer<Void> Function()>>()
          .asFunction(),
      gMainContextIsOwner: gMainContextIsOwnerSym
          .cast<NativeFunction<Int32 Function(Pointer<Void>)>>()
          .asFunction(),
      gListFree: gListFreeSym
          .cast<NativeFunction<Void Function(Pointer<GList>)>>()
          .asFunction(),
      gMalloc0: gMalloc0Sym
          .cast<NativeFunction<Pointer<Void> Function(Size)>>()
          .asFunction(),
      gFree: gFreeSym
          .cast<NativeFunction<Void Function(Pointer<Void>)>>()
          .asFunction(),
      gTypeCheckInstanceIsA: gTypeCheckSym
          .cast<NativeFunction<Int32 Function(Pointer<Void>, Size)>>()
          .asFunction(),
      gtkWindowListToplevels: gtkWindowListToplevelsSym
          .cast<NativeFunction<Pointer<GList> Function()>>()
          .asFunction(),
      gtkContainerGetType: gtkContainerGetTypeSym
          .cast<NativeFunction<Size Function()>>()
          .asFunction(),
      gtkContainerGetChildren: gtkContainerGetChildrenSym
          .cast<NativeFunction<Pointer<GList> Function(Pointer<Void>)>>()
          .asFunction(),
      gtkWindowPresentWithTime: gtkWindowPresentWithTimeSym
          .cast<NativeFunction<Void Function(Pointer<Void>, Uint32)>>()
          .asFunction(),
      gtkWidgetGetDisplay: gtkWidgetGetDisplaySym
          .cast<NativeFunction<Pointer<Void> Function(Pointer<Void>)>>()
          .asFunction(),
      flViewGetType: flViewGetTypeSym
          .cast<NativeFunction<Size Function()>>()
          .asFunction(),
      flViewGetEngine: flViewGetEngineSym
          .cast<NativeFunction<Pointer<Void> Function(Pointer<Void>)>>()
          .asFunction(),
      flViewGetId: flViewGetIdSym
          .cast<NativeFunction<Int64 Function(Pointer<Void>)>>()
          .asFunction(),
      gdkWaylandDisplayGetType: waylandTypeSym
          ?.cast<NativeFunction<Size Function()>>()
          .asFunction(),
      gdkWaylandDisplaySetStartupNotificationId: waylandStartupSym
          ?.cast<NativeFunction<Void Function(Pointer<Void>, Pointer<Uint8>)>>()
          .asFunction(),
      gtkWidgetGetWindow: getWindowSym
          ?.cast<NativeFunction<Pointer<Void> Function(Pointer<Void>)>>()
          .asFunction(),
      gdkX11DisplayGetType: x11TypeSym
          ?.cast<NativeFunction<Size Function()>>()
          .asFunction(),
      gdkX11GetServerTime: x11TimeSym
          ?.cast<NativeFunction<Uint32 Function(Pointer<Void>)>>()
          .asFunction(),
      more: _MainCalls.find(lookup),
    );
    return _cached;
  }

  /// Whether this thread runs GLib's default main context, GTK's own.
  bool get onMainThread => gMainContextIsOwner(gMainContextDefault()) != 0;

  Pointer<Void>? windowForView(int engine, int viewId) {
    final flViewType = flViewGetType();
    final containerType = gtkContainerGetType();
    final toplevels = gtkWindowListToplevels();
    Pointer<Void>? found;
    try {
      for (var node = toplevels; node != nullptr; node = node.ref.next) {
        final window = node.ref.data;
        if (_containsView(window, flViewType, containerType, engine, viewId)) {
          found = window;
          break;
        }
      }
    } finally {
      gListFree(toplevels);
    }
    return found;
  }

  bool _containsView(
    Pointer<Void> widget,
    int flViewType,
    int containerType,
    int engine,
    int viewId,
  ) {
    if (widget == nullptr) return false;
    if (gTypeCheckInstanceIsA(widget, flViewType) != 0) {
      return flViewGetEngine(widget).address == engine &&
          flViewGetId(widget) == viewId;
    }
    if (gTypeCheckInstanceIsA(widget, containerType) == 0) return false;
    final children = gtkContainerGetChildren(widget);
    try {
      for (var node = children; node != nullptr; node = node.ref.next) {
        if (_containsView(
          node.ref.data,
          flViewType,
          containerType,
          engine,
          viewId,
        )) {
          return true;
        }
      }
    } finally {
      gListFree(children);
    }
    return false;
  }

  /// The time to present [window] with: the X server's own now, since a person has just clicked (a window manager keeps a window
  /// presented with no time behind the one in use), and 0, GDK's current time, elsewhere.
  int presentTime(Pointer<Void> window) {
    final serverTime = gdkX11GetServerTime;
    final surface = _x11Surface(window);
    return serverTime == null || surface == null ? 0 : serverTime(surface);
  }

  // The GDK window of [window] where it is one of X11.
  Pointer<Void>? _x11Surface(Pointer<Void> window) {
    final getWindow = gtkWidgetGetWindow;
    final getX11Type = gdkX11DisplayGetType;
    if (getWindow == null || getX11Type == null) return null;
    final display = gtkWidgetGetDisplay(window);
    if (display == nullptr ||
        gTypeCheckInstanceIsA(display, getX11Type()) == 0) {
      return null;
    }
    final surface = getWindow(window);
    return surface == nullptr ? null : surface;
  }

  /// Whether the window manager of X11 has [window] as iconified, by its `WM_STATE` (ICCCM 4.1.3.1); false where it says
  /// no such thing, and off X11.
  bool isIconic(Pointer<Void> window) {
    final surface = _x11Surface(window);
    if (surface == null) return false;
    final calls = _more!;
    final name = gMalloc0(9).cast<Uint8>()
      ..asTypedList(8).setAll(0, 'WM_STATE'.codeUnits);
    // The type that came, its format, its length and the data, 8 bytes apart.
    final out = gMalloc0(32).cast<Uint8>();
    final data = (out + 24).cast<Pointer<Long>>();
    try {
      final atom = calls.atom(name, 0);
      final found = calls.property(
        surface,
        atom,
        atom,
        0,
        8,
        0,
        out.cast(),
        (out + 8).cast(),
        (out + 16).cast(),
        data,
      );
      if (found == 0 || data.value == nullptr) return false;
      // IconicState.
      final iconic = data.value.value == 3;
      gFree(data.value.cast());
      return iconic;
    } finally {
      gFree(name.cast());
      gFree(out.cast());
    }
  }

  void setStartupNotificationId(Pointer<Void> window, String token) {
    final getWaylandType = gdkWaylandDisplayGetType;
    final setId = gdkWaylandDisplaySetStartupNotificationId;
    if (getWaylandType == null || setId == null) return;
    final display = gtkWidgetGetDisplay(window);
    if (display == nullptr) return;
    if (gTypeCheckInstanceIsA(display, getWaylandType()) == 0) return;
    final bytes = utf8.encode(token);
    final buffer = gMalloc0(bytes.length + 1).cast<Uint8>();
    try {
      buffer.asTypedList(bytes.length + 1)
        ..setAll(0, bytes)
        ..[bytes.length] = 0;
      setId(display, buffer);
    } finally {
      gFree(buffer.cast());
    }
  }

  void presentWithTime(Pointer<Void> window, int timestamp) =>
      gtkWindowPresentWithTime(window, timestamp);

  /// Whether the main window can be hidden and held back here: the symbols are GTK's own, and an app has them.
  bool get canHide => _more != null;

  bool isActive(Pointer<Void> window) => _more!.isActive(window) != 0;

  bool isVisible(Pointer<Void> window) => _more!.isVisible(window) != 0;

  void iconify(Pointer<Void> window) => _more!.iconify(window);

  void deiconify(Pointer<Void> window) => _more!.deiconify(window);

  void show(Pointer<Void> window) => _more!.show(window);

  /// Takes [window] off the screen; its corner, which a window manager of X11 would choose anew, is the answer (`0, 0` on Wayland).
  (int, int) hide(Pointer<Void> window) {
    final calls = _more!;
    final corner = gMalloc0(8).cast<Int32>();
    try {
      calls
        ..corner(window, corner, corner + 1)
        ..hide(window);
      return (corner[0], corner[1]);
    } finally {
      gFree(corner.cast());
    }
  }

  void move(Pointer<Void> window, (int, int) corner) =>
      _more!.move(window, corner.$1, corner.$2);

  /// Keeps what Flutter does at the first frame of the view in [window], which is to show the window, from being done; or lets it again.
  void holdFirstFrame(Pointer<Void> window, int viewId, {required bool hold}) {
    final view = _viewIn(window, viewId);
    if (view == null) return;
    final calls = _more!;
    final name = gMalloc0(12).cast<Uint8>()
      ..asTypedList(11).setAll(0, 'first-frame'.codeUnits);
    try {
      final signal = calls.signal(name, flViewGetType());
      // G_SIGNAL_MATCH_ID.
      (hold ? calls.block : calls.unblock)(
        view,
        1,
        signal,
        0,
        nullptr,
        nullptr,
        nullptr,
      );
    } finally {
      gFree(name.cast());
    }
  }

  Pointer<Void>? _viewIn(Pointer<Void> widget, int viewId) {
    if (gTypeCheckInstanceIsA(widget, flViewGetType()) != 0) {
      return flViewGetId(widget) == viewId ? widget : null;
    }
    if (gTypeCheckInstanceIsA(widget, gtkContainerGetType()) == 0) return null;
    final children = gtkContainerGetChildren(widget);
    try {
      for (var node = children; node != nullptr; node = node.ref.next) {
        final found = _viewIn(node.ref.data, viewId);
        if (found != null) return found;
      }
    } finally {
      gListFree(children);
    }
    return null;
  }
}

typedef _PropertyN = Int32 Function(
  Pointer<Void>,
  Pointer<Void>,
  Pointer<Void>,
  UnsignedLong,
  UnsignedLong,
  Int32,
  Pointer<Pointer<Void>>,
  Pointer<Int32>,
  Pointer<Int32>,
  Pointer<Pointer<Long>>,
);
typedef _PropertyD = int Function(
  Pointer<Void>,
  Pointer<Void>,
  Pointer<Void>,
  int,
  int,
  int,
  Pointer<Pointer<Void>>,
  Pointer<Int32>,
  Pointer<Int32>,
  Pointer<Pointer<Long>>,
);
typedef _OnWindow = void Function(Pointer<Void>);
typedef _MatchN = Uint32 Function(
  Pointer<Void>,
  Int32,
  Uint32,
  Uint32,
  Pointer<Void>,
  Pointer<Void>,
  Pointer<Void>,
);
typedef _MatchD = int Function(
  Pointer<Void>,
  int,
  int,
  int,
  Pointer<Void>,
  Pointer<Void>,
  Pointer<Void>,
);

final class _MainCalls {
  _MainCalls._(Pointer<Void> Function(String symbol) at)
    : hide = _onWindow(at('gtk_widget_hide')),
      show = _onWindow(at('gtk_widget_show')),
      iconify = _onWindow(at('gtk_window_iconify')),
      deiconify = _onWindow(at('gtk_window_deiconify')),
      isActive = _asks(at('gtk_window_is_active')),
      isVisible = _asks(at('gtk_widget_get_visible')),
      corner = at('gtk_window_get_position')
          .cast<
            NativeFunction<
              Void Function(Pointer<Void>, Pointer<Int32>, Pointer<Int32>)
            >
          >()
          .asFunction(),
      move = at('gtk_window_move')
          .cast<NativeFunction<Void Function(Pointer<Void>, Int32, Int32)>>()
          .asFunction(),
      signal = at('g_signal_lookup')
          .cast<NativeFunction<Uint32 Function(Pointer<Uint8>, Size)>>()
          .asFunction(),
      block = at('g_signal_handlers_block_matched')
          .cast<NativeFunction<_MatchN>>()
          .asFunction(),
      unblock = at('g_signal_handlers_unblock_matched')
          .cast<NativeFunction<_MatchN>>()
          .asFunction(),
      atom = at('gdk_atom_intern')
          .cast<NativeFunction<Pointer<Void> Function(Pointer<Uint8>, Int32)>>()
          .asFunction(),
      property = at('gdk_property_get')
          .cast<NativeFunction<_PropertyN>>()
          .asFunction();

  static _MainCalls? find(Pointer<Void>? Function(String symbol) lookup) {
    try {
      return _MainCalls._((symbol) => lookup(symbol)!);
    } on TypeError {
      return null;
    }
  }

  static _OnWindow _onWindow(Pointer<Void> symbol) =>
      symbol.cast<NativeFunction<Void Function(Pointer<Void>)>>().asFunction();

  static int Function(Pointer<Void>) _asks(Pointer<Void> symbol) =>
      symbol.cast<NativeFunction<Int32 Function(Pointer<Void>)>>().asFunction();

  final _OnWindow hide, show, iconify, deiconify;
  final int Function(Pointer<Void>) isActive, isVisible;
  final void Function(Pointer<Void>, Pointer<Int32>, Pointer<Int32>) corner;
  final void Function(Pointer<Void>, int, int) move;
  final int Function(Pointer<Uint8>, int) signal;
  final _MatchD block, unblock;
  final Pointer<Void> Function(Pointer<Uint8>, int) atom;
  final _PropertyD property;
}
