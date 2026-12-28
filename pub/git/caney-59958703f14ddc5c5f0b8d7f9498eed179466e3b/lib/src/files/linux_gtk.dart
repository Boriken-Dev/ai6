import 'dart:convert';
import 'dart:ffi';

import 'package:flutter/foundation.dart';

import 'linux_files.dart';

// GTK 3 over dart:ffi, as Flutter's Linux windowing reaches it: the symbols are the process's own (the runner links GTK). Signals
// come on GTK's thread; where Flutter runs Dart there (its default on Linux), they reach this isolate's callables at once.
//
// Every signal handler is connected with g_signal_connect_object to one GtkInvisible of this isolate (the anchor), which also
// asks for the clipboard; destroying the anchor disconnects each of them. An isolate that ends (a hot restart) leaves its anchor:
// GTK runs no finalizer of it in time. So the anchor's address is kept in a cell on GDK's default display, which a GLib weak
// pointer clears when the anchor goes, and the next isolate destroys the one it finds there before anything of GTK may call a
// handler of the ended isolate: `WindowsHost` asks for that as the app starts. A view keeps caney's mark, and the next isolate
// takes it again.

final _process = DynamicLibrary.process();

typedef _Ptr = Pointer<Void>;

final class _GList extends Struct {
  external _Ptr data;
  external Pointer<_GList> next;
  external Pointer<_GList> prev;
}

// GdkEventSelection.
final class _SelectionEvent extends Struct {
  @Int32()
  external int type;
  external _Ptr window;
  @Int8()
  external int sendEvent;
  external _Ptr selection;
  external _Ptr target;
  external _Ptr property;
  @Uint32()
  external int time;
  external _Ptr requestor;
}

final class _TargetEntry extends Struct {
  external Pointer<Uint8> target;
  @Uint32()
  external int flags;
  @Uint32()
  external int info;
}

// Whether this process is a Flutter Linux app: FlView's type is there.
final int Function()? _flViewType = () {
  try {
    return _process.lookupFunction<IntPtr Function(), int Function()>(
      'fl_view_get_type',
    );
  } on ArgumentError {
    return null;
  }
}();

final _gMalloc = _process
    .lookupFunction<
      Pointer<Uint8> Function(IntPtr),
      Pointer<Uint8> Function(int)
    >('g_malloc');
final _gFree = _process
    .lookupFunction<Void Function(_Ptr), void Function(_Ptr)>('g_free');
final _mainContextDefault = _process
    .lookupFunction<_Ptr Function(), _Ptr Function()>('g_main_context_default');
final _mainContextIsOwner = _process
    .lookupFunction<Int32 Function(_Ptr), int Function(_Ptr)>(
      'g_main_context_is_owner',
    );
final _listToplevels = _process
    .lookupFunction<Pointer<_GList> Function(), Pointer<_GList> Function()>(
      'gtk_window_list_toplevels',
    );
final _containerChildren = _process
    .lookupFunction<
      Pointer<_GList> Function(_Ptr),
      Pointer<_GList> Function(_Ptr)
    >('gtk_container_get_children');
final _listFree = _process
    .lookupFunction<
      Void Function(Pointer<_GList>),
      void Function(Pointer<_GList>)
    >('g_list_free');
final _isA = _process
    .lookupFunction<Int32 Function(_Ptr, IntPtr), int Function(_Ptr, int)>(
      'g_type_check_instance_is_a',
    );
final _containerType = _process
    .lookupFunction<IntPtr Function(), int Function()>(
      'gtk_container_get_type',
    );
final _viewId = _process
    .lookupFunction<Int64 Function(_Ptr), int Function(_Ptr)>('fl_view_get_id');
final _viewEngine = _process
    .lookupFunction<_Ptr Function(_Ptr), _Ptr Function(_Ptr)>(
      'fl_view_get_engine',
    );
final _destSet = _process
    .lookupFunction<
      Void Function(_Ptr, Int32, Pointer<_TargetEntry>, Int32, Int32),
      void Function(_Ptr, int, Pointer<_TargetEntry>, int, int)
    >('gtk_drag_dest_set');
final _destUnset = _process
    .lookupFunction<Void Function(_Ptr), void Function(_Ptr)>(
      'gtk_drag_dest_unset',
    );
final _destTargetList = _process
    .lookupFunction<_Ptr Function(_Ptr), _Ptr Function(_Ptr)>(
      'gtk_drag_dest_get_target_list',
    );
final _connectObject = _process
    .lookupFunction<
      UnsignedLong Function(_Ptr, Pointer<Uint8>, _Ptr, _Ptr, Int32),
      int Function(_Ptr, Pointer<Uint8>, _Ptr, _Ptr, int)
    >('g_signal_connect_object');
final _disconnect = _process
    .lookupFunction<
      Void Function(_Ptr, UnsignedLong),
      void Function(_Ptr, int)
    >('g_signal_handler_disconnect');
final _setData = _process
    .lookupFunction<
      Void Function(_Ptr, Pointer<Uint8>, _Ptr),
      void Function(_Ptr, Pointer<Uint8>, _Ptr)
    >('g_object_set_data');
final _getData = _process
    .lookupFunction<
      _Ptr Function(_Ptr, Pointer<Uint8>),
      _Ptr Function(_Ptr, Pointer<Uint8>)
    >('g_object_get_data');
final _contextTargets = _process
    .lookupFunction<
      Pointer<_GList> Function(_Ptr),
      Pointer<_GList> Function(_Ptr)
    >('gdk_drag_context_list_targets');
final _contextActions = _process
    .lookupFunction<Int32 Function(_Ptr), int Function(_Ptr)>(
      'gdk_drag_context_get_actions',
    );
final _atomName = _process
    .lookupFunction<
      Pointer<Uint8> Function(_Ptr),
      Pointer<Uint8> Function(_Ptr)
    >('gdk_atom_name');
final _atomIntern = _process
    .lookupFunction<
      _Ptr Function(Pointer<Uint8>, Int32),
      _Ptr Function(Pointer<Uint8>, int)
    >('gdk_atom_intern');
final _dragStatus = _process
    .lookupFunction<
      Void Function(_Ptr, Int32, Uint32),
      void Function(_Ptr, int, int)
    >('gdk_drag_status');
final _dragGetData = _process
    .lookupFunction<
      Void Function(_Ptr, _Ptr, _Ptr, Uint32),
      void Function(_Ptr, _Ptr, _Ptr, int)
    >('gtk_drag_get_data');
final _dragFinish = _process
    .lookupFunction<
      Void Function(_Ptr, Int32, Int32, Uint32),
      void Function(_Ptr, int, int, int)
    >('gtk_drag_finish');
final _selectionData = _process
    .lookupFunction<
      Pointer<Uint8> Function(_Ptr, Pointer<Int32>),
      Pointer<Uint8> Function(_Ptr, Pointer<Int32>)
    >('gtk_selection_data_get_data_with_length');
final _selectionTargets = _process
    .lookupFunction<
      Int32 Function(_Ptr, Pointer<Pointer<_Ptr>>, Pointer<Int32>),
      int Function(_Ptr, Pointer<Pointer<_Ptr>>, Pointer<Int32>)
    >('gtk_selection_data_get_targets');
final _invisibleNew = _process.lookupFunction<_Ptr Function(), _Ptr Function()>(
  'gtk_invisible_new',
);
final _widgetRealize = _process
    .lookupFunction<Void Function(_Ptr), void Function(_Ptr)>(
      'gtk_widget_realize',
    );
final _widgetDestroy = _process
    .lookupFunction<Void Function(_Ptr), void Function(_Ptr)>(
      'gtk_widget_destroy',
    );
final _displayDefault = _process
    .lookupFunction<_Ptr Function(), _Ptr Function()>(
      'gdk_display_get_default',
    );
final _addWeakPointer = _process
    .lookupFunction<
      Void Function(_Ptr, Pointer<_Ptr>),
      void Function(_Ptr, Pointer<_Ptr>)
    >('g_object_add_weak_pointer');
final _clipboardGet = _process
    .lookupFunction<_Ptr Function(_Ptr), _Ptr Function(_Ptr)>(
      'gtk_clipboard_get',
    );
final _selectionConvert = _process
    .lookupFunction<
      Int32 Function(_Ptr, _Ptr, _Ptr, Uint32),
      int Function(_Ptr, _Ptr, _Ptr, int)
    >('gtk_selection_convert');

final _setWithOwner = _process
    .lookupFunction<
      Int32 Function(_Ptr, Pointer<_TargetEntry>, Uint32, _Ptr, _Ptr, _Ptr),
      int Function(_Ptr, Pointer<_TargetEntry>, int, _Ptr, _Ptr, _Ptr)
    >('gtk_clipboard_set_with_owner');
final _selectionSet = _process
    .lookupFunction<
      Void Function(_Ptr, _Ptr, Int32, Pointer<Uint8>, Int32),
      void Function(_Ptr, _Ptr, int, Pointer<Uint8>, int)
    >('gtk_selection_data_set');
final _selectionTarget = _process
    .lookupFunction<_Ptr Function(_Ptr), _Ptr Function(_Ptr)>(
      'gtk_selection_data_get_target',
    );
final _selectionOwner = _process
    .lookupFunction<_Ptr Function(_Ptr), _Ptr Function(_Ptr)>(
      'gdk_selection_owner_get',
    );
final _windowWidget = _process
    .lookupFunction<
      Void Function(_Ptr, Pointer<_Ptr>),
      void Function(_Ptr, Pointer<_Ptr>)
    >('gdk_window_get_user_data');
final _windowIsActive = _process
    .lookupFunction<Int32 Function(_Ptr), int Function(_Ptr)>(
      'gtk_window_is_active',
    );
final _windowOf = _process
    .lookupFunction<_Ptr Function(_Ptr), _Ptr Function(_Ptr)>(
      'gtk_widget_get_window',
    );
final _windowState = _process
    .lookupFunction<Int32 Function(_Ptr), int Function(_Ptr)>(
      'gdk_window_get_state',
    );
final _eventCopy = _process
    .lookupFunction<
      Pointer<_SelectionEvent> Function(Pointer<_SelectionEvent>),
      Pointer<_SelectionEvent> Function(Pointer<_SelectionEvent>)
    >('gdk_event_copy');
final _eventFree = _process
    .lookupFunction<
      Void Function(Pointer<_SelectionEvent>),
      void Function(Pointer<_SelectionEvent>)
    >('gdk_event_free');
final _widgetEvent = _process
    .lookupFunction<
      Int32 Function(_Ptr, Pointer<_SelectionEvent>),
      int Function(_Ptr, Pointer<_SelectionEvent>)
    >('gtk_widget_event');
final _sendNotify = _process
    .lookupFunction<
      Void Function(_Ptr, _Ptr, _Ptr, _Ptr, _Ptr, Uint32),
      void Function(_Ptr, _Ptr, _Ptr, _Ptr, _Ptr, int)
    >('gdk_selection_send_notify_for_display');

/// Whether GDK draws on Wayland, not on X11.
final bool _onWayland = () {
  try {
    return _isA(
          _displayDefault(),
          _process.lookupFunction<IntPtr Function(), int Function()>(
            'gdk_wayland_display_get_type',
          )(),
        ) !=
        0;
  } on ArgumentError {
    return false;
  }
}();

/// A string of g_malloc's memory, which the caller frees.
Pointer<Uint8> _cString(String text) {
  final bytes = utf8.encode(text);
  final memory = _gMalloc(bytes.length + 1);
  memory.asTypedList(bytes.length + 1)
    ..setAll(0, bytes)
    ..[bytes.length] = 0;
  return memory;
}

String _string(Pointer<Uint8> text) {
  var length = 0;
  while (text[length] != 0) {
    length++;
  }
  return utf8.decode(text.asTypedList(length), allowMalformed: true);
}

R _withString<R>(String text, R Function(Pointer<Uint8> pointer) use) {
  final pointer = _cString(text);
  try {
    return use(pointer);
  } finally {
    _gFree(pointer.cast());
  }
}

_Ptr _atom(String name) =>
    _withString(name, (pointer) => _atomIntern(pointer, 0));

String _nameOf(_Ptr atom) {
  final name = _atomName(atom);
  if (name == nullptr) return '';
  try {
    return _string(name);
  } finally {
    _gFree(name.cast());
  }
}

Uint8List? _bytesOf(_Ptr selection) {
  final length = _gMalloc(4).cast<Int32>();
  try {
    final data = _selectionData(selection, length);
    if (length.value < 0 || data == nullptr) return null;
    return Uint8List.fromList(data.asTypedList(length.value));
  } finally {
    _gFree(length.cast());
  }
}

// The mark caney puts on a view it made a drag destination, which outlives an isolate.
const _mark = 'caney-drop-destination';
// GTK 3's own key for a widget's drag destination, set by gtk_drag_dest_set whatever the target list.
const _gtkDestination = 'gtk-drag-dest';

typedef _MotionN = Int32 Function(_Ptr, _Ptr, Int32, Int32, Uint32, _Ptr);
typedef _LeaveN = Void Function(_Ptr, _Ptr, Uint32, _Ptr);
typedef _ReceivedN = Void Function(
  _Ptr,
  _Ptr,
  Int32,
  Int32,
  _Ptr,
  Uint32,
  Uint32,
  _Ptr,
);
typedef _DestroyN = Void Function(_Ptr, _Ptr);
typedef _SelectionN = Void Function(_Ptr, _Ptr, Uint32, _Ptr);
typedef _OwnerChangeN = Void Function(_Ptr, _Ptr, _Ptr);
typedef _AskedN = Int32 Function(_Ptr, Pointer<_SelectionEvent>, _Ptr);
typedef _GetN = Void Function(_Ptr, _Ptr, Uint32, _Ptr);
typedef _ClearN = Void Function(_Ptr, _Ptr);

typedef _Request = ({String target, void Function(_Ptr? selection) answer});

const _anchorKey = 'caney-anchor';

// The process's cell that holds the anchor of the isolate that made it last, on GDK's default display; null when there is no
// display, or none yet and [make] is false.
Pointer<_Ptr>? _anchorCell({required bool make}) {
  final display = _displayDefault();
  if (display == nullptr) return null;
  return _withString(_anchorKey, (key) {
    final cell = _getData(display, key).cast<_Ptr>();
    if (cell != nullptr || !make) return cell == nullptr ? null : cell;
    // Never freed: it outlives every isolate of the process.
    final made = _gMalloc(sizeOf<_Ptr>()).cast<_Ptr>()..value = nullptr;
    _setData(display, key, made.cast());
    return made;
  });
}

/// The address of the `FlView` of the view [viewId]; 0 when there is none.
int gtkViewOf(int viewId) {
  final engine = PlatformDispatcher.instance.engineId;
  final typeOfView = _flViewType;
  if (engine == null || typeOfView == null) return 0;
  final viewType = typeOfView();
  final containerType = _containerType();
  int search(_Ptr widget) {
    if (_isA(widget, viewType) != 0) {
      return _viewId(widget) == viewId && _viewEngine(widget).address == engine
          ? widget.address
          : 0;
    }
    if (_isA(widget, containerType) == 0) return 0;
    final children = _containerChildren(widget);
    try {
      for (var item = children; item != nullptr; item = item.ref.next) {
        final found = search(item.ref.data);
        if (found != 0) return found;
      }
      return 0;
    } finally {
      _listFree(children);
    }
  }

  final windows = _listToplevels();
  try {
    for (var item = windows; item != nullptr; item = item.ref.next) {
      final found = search(item.ref.data);
      if (found != 0) return found;
    }
    return 0;
  } finally {
    _listFree(windows);
  }
}

/// GTK's calls over `dart:ffi`, in this isolate.
final class LinuxGtkCalls implements LinuxGtk, LinuxSelection {
  LinuxGtkCalls() : _anchor = _invisibleNew() {
    releaseEarlier();
    _own = _anchor.address;
    final cell = _anchorCell(make: true);
    if (cell != null) {
      cell.value = _anchor;
      _addWeakPointer(_anchor, cell);
    }
    _widgetRealize(_anchor);
    _connect(
      _anchor,
      'selection-received',
      _selectionReceived.nativeFunction.cast(),
    );
  }

  /// Whether this process is a Flutter Linux app, whose GTK the drops and pastes use.
  static bool get inApp => _flViewType != null;

  /// Destroys the anchor an earlier isolate of this process left (a hot restart), with every handler of its; nothing when
  /// there is none. Call it on GTK's thread.
  static void releaseEarlier() {
    if (!inApp || _mainContextIsOwner(_mainContextDefault()) == 0) return;
    final cell = _anchorCell(make: false);
    if (cell == null) return;
    final earlier = cell.value;
    // The weak pointer clears the cell as the anchor is disposed.
    if (earlier != nullptr && earlier.address != _own) {
      _widgetDestroy(earlier);
    }
  }

  // This isolate's anchor, which no call of its own destroys.
  static int? _own;

  final _Ptr _anchor;
  final _views = <int, ({LinuxDragEvents events, List<int> handlers})>{};
  final _requests = <_Request>[];
  _Ptr? _clipboardAtom;
  late final _Ptr _uriListAtom = _atom('text/uri-list');

  late final _motion = NativeCallable<_MotionN>.isolateLocal(
    _onMotion,
    exceptionalReturn: 0,
  );
  late final _drop = NativeCallable<_MotionN>.isolateLocal(
    _onDrop,
    exceptionalReturn: 0,
  );
  late final _leave = NativeCallable<_LeaveN>.isolateLocal(_onLeave);
  late final _received = NativeCallable<_ReceivedN>.isolateLocal(_onReceived);
  late final _destroy = NativeCallable<_DestroyN>.isolateLocal(_onDestroy);
  late final _selectionReceived = NativeCallable<_SelectionN>.isolateLocal(
    _onSelection,
  );
  late final _ownerChange = NativeCallable<_OwnerChangeN>.isolateLocal(
    _onOwnerChange,
  );
  final _clipboardChanged = <void Function()>[];

  late final _askedFor = NativeCallable<_AskedN>.isolateLocal(
    _onAskedFor,
    exceptionalReturn: 0,
  );
  late final _get = NativeCallable<_GetN>.isolateLocal(_onGet);
  late final _clear = NativeCallable<_ClearN>.isolateLocal((_Ptr _, _Ptr _) {
    final owner = _owner;
    _owner = null;
    owner?.lost();
  });
  LinuxOwner? _owner;
  final _heldEvents = <int, _Ptr>{};
  bool _asking = false;

  int _connect(_Ptr instance, String signal, _Ptr handler) => _withString(
    signal,
    (name) => _connectObject(instance, name, handler, _anchor, 0),
  );

  @override
  bool get onMainThread => _mainContextIsOwner(_mainContextDefault()) != 0;

  @override
  int viewOf(int viewId) => gtkViewOf(viewId);

  @override
  int listen(int view, LinuxDragEvents events) {
    final widget = _Ptr.fromAddress(view);
    final ours = _withString(_mark, (key) => _getData(widget, key)) != nullptr;
    final another =
        _destTargetList(widget) != nullptr ||
        _withString(_gtkDestination, (key) => _getData(widget, key)) != nullptr;
    if (another && !ours) return linuxTaken;
    final entry = _gMalloc(sizeOf<_TargetEntry>()).cast<_TargetEntry>();
    final target = _cString('text/uri-list');
    try {
      entry.ref
        ..target = target
        ..flags = 0
        ..info = 0;
      // No defaults: every motion and drop comes here, and the answer is caney's own.
      _destSet(widget, 0, entry, 1, gdkActionCopy);
    } finally {
      _gFree(target.cast());
      _gFree(entry.cast());
    }
    _withString(_mark, (key) => _setData(widget, key, _Ptr.fromAddress(1)));
    _views[view] = (
      events: events,
      handlers: [
        _connect(widget, 'drag-motion', _motion.nativeFunction.cast()),
        _connect(widget, 'drag-leave', _leave.nativeFunction.cast()),
        _connect(widget, 'drag-drop', _drop.nativeFunction.cast()),
        _connect(widget, 'drag-data-received', _received.nativeFunction.cast()),
        _connect(widget, 'destroy', _destroy.nativeFunction.cast()),
      ],
    );
    return linuxListening;
  }

  @override
  void stop(int view) {
    final held = _views.remove(view);
    if (held == null) return;
    final widget = _Ptr.fromAddress(view);
    for (final handler in held.handlers) {
      _disconnect(widget, handler);
    }
    _destUnset(widget);
    _withString(_mark, (key) => _setData(widget, key, nullptr));
  }

  int _onMotion(_Ptr widget, _Ptr context, int x, int y, int time, _Ptr _) {
    final events = _views[widget.address]?.events;
    if (events == null) return 0;
    events.motion(context.address, x, y, time);
    return 1;
  }

  int _onDrop(_Ptr widget, _Ptr context, int x, int y, int time, _Ptr _) {
    final events = _views[widget.address]?.events;
    if (events == null) return 0;
    events.drop(context.address, x, y, time);
    return 1;
  }

  void _onLeave(_Ptr widget, _Ptr context, int time, _Ptr _) =>
      _views[widget.address]?.events.leave(context.address, time);

  void _onReceived(
    _Ptr widget,
    _Ptr context,
    int x,
    int y,
    _Ptr selection,
    int info,
    int time,
    _Ptr _,
  ) => _views[widget.address]?.events.received(
    context.address,
    _bytesOf(selection),
    time,
  );

  void _onDestroy(_Ptr widget, _Ptr _) =>
      _views.remove(widget.address)?.events.destroyed();

  @override
  List<String> targets(int context) {
    final names = <String>[];
    for (
      var item = _contextTargets(_Ptr.fromAddress(context));
      item != nullptr;
      item = item.ref.next
    ) {
      names.add(_nameOf(item.ref.data));
    }
    return names;
  }

  @override
  int actions(int context) => _contextActions(_Ptr.fromAddress(context));

  @override
  void askDragData(int view, int context, int time) => _dragGetData(
    _Ptr.fromAddress(view),
    _Ptr.fromAddress(context),
    _uriListAtom,
    time,
  );

  @override
  void status(int context, int action, int time) =>
      _dragStatus(_Ptr.fromAddress(context), action, time);

  @override
  void finish(int context, bool success, int time) =>
      _dragFinish(_Ptr.fromAddress(context), success ? 1 : 0, 0, time);

  _Ptr get _clipboardSelection => _clipboardAtom ??= _atom('CLIPBOARD');

  @override
  void watchClipboard(void Function() changed) {
    _clipboardChanged.add(changed);
    if (_clipboardChanged.length > 1) return;
    _connect(
      _clipboardGet(_clipboardSelection),
      'owner-change',
      _ownerChange.nativeFunction.cast(),
    );
  }

  void _onOwnerChange(_Ptr clipboard, _Ptr event, _Ptr _) =>
      _clipboardChanged.toList().forEach((changed) => changed());

  @override
  bool get ownsClipboard => _ownerWidget != nullptr;

  // The widget of this process that has the clipboard, or null. On X11 GDK may know another program's window too, which has no widget.
  _Ptr get _ownerWidget {
    final window = _selectionOwner(_clipboardSelection);
    if (window == nullptr) return nullptr;
    final widget = _gMalloc(sizeOf<_Ptr>()).cast<_Ptr>()..value = nullptr;
    _windowWidget(window, widget);
    final found = widget.value;
    _gFree(widget.cast());
    return found;
  }

  @override
  bool get tellsWithKeyboard => _onWayland;

  @override
  bool get mayUseClipboard =>
      !_onWayland || _anyToplevel((it) => _windowIsActive(it) != 0);

  // GTK gives the windows one event at a time, the loss of the keyboard before its arrival, and other work of the app runs in between. What
  // the compositor says of a window is there as soon as it is read.
  @override
  bool get keyboardComes => _anyToplevel((it) {
    const focused = 1 << 7;
    final window = _windowOf(it);
    return window != nullptr && _windowState(window) & focused != 0;
  });

  static bool _anyToplevel(bool Function(_Ptr window) test) {
    final windows = _listToplevels();
    try {
      for (var item = windows; item != nullptr; item = item.ref.next) {
        if (test(item.ref.data)) return true;
      }
      return false;
    } finally {
      _listFree(windows);
    }
  }

  // The contents belong to the anchor: as an isolate goes and the next one destroys the anchor, GTK empties the clipboard and calls
  // nothing of the isolate that is gone.
  @override
  bool own(List<String> targets, LinuxOwner owner) {
    final entries = _gMalloc(sizeOf<_TargetEntry>() * targets.length)
        .cast<_TargetEntry>();
    final names = [for (final target in targets) _cString(target)];
    for (final (at, name) in names.indexed) {
      entries[at]
        ..target = name
        ..flags = 0
        ..info = at;
    }
    final before = _owner;
    final bool taken;
    try {
      taken =
          _setWithOwner(
            _clipboardGet(_clipboardSelection),
            entries,
            targets.length,
            _get.nativeFunction.cast(),
            _clear.nativeFunction.cast(),
            _anchor,
          ) !=
          0;
    } finally {
      for (final name in names) {
        _gFree(name.cast());
      }
      _gFree(entries.cast());
    }
    if (!taken) return false;
    // GTK does not call the clear function where the same object owned what was there.
    before?.lost();
    _owner = owner;
    _holdRequests();
    return true;
  }

  // GTK's own widget answers for the clipboard; this handler runs before its.
  void _holdRequests() {
    if (_asking) return;
    final widget = _ownerWidget;
    if (widget == nullptr) return;
    _asking = true;
    _connect(
      widget,
      'selection-request-event',
      _askedFor.nativeFunction.cast(),
    );
  }

  int _onAskedFor(_Ptr widget, Pointer<_SelectionEvent> event, _Ptr _) {
    final owner = _owner;
    if (owner == null || event.ref.selection != _clipboardSelection) return 0;
    final copy = _eventCopy(event);
    if (!owner.holds(_nameOf(event.ref.target), copy.address)) {
      _eventFree(copy);
      return 0;
    }
    _heldEvents[copy.address] = widget;
    return 1;
  }

  @override
  void resume(int request) {
    final widget = _heldEvents.remove(request);
    if (widget == null) return;
    final event = Pointer<_SelectionEvent>.fromAddress(request);
    _widgetEvent(widget, event);
    _eventFree(event);
  }

  // GDK's Wayland side forgot the request with the contents, and would take an answer for that of another request.
  @override
  void forget(int request) {
    if (_heldEvents.remove(request) == null) return;
    final event = Pointer<_SelectionEvent>.fromAddress(request);
    if (!_onWayland) {
      _sendNotify(
        _displayDefault(),
        event.ref.requestor,
        event.ref.selection,
        event.ref.target,
        nullptr,
        event.ref.time,
      );
    }
    _eventFree(event);
  }

  void _onGet(_Ptr clipboard, _Ptr selection, int info, _Ptr _) {
    final target = _selectionTarget(selection);
    final data = _owner?.dataOf(_nameOf(target));
    if (data == null) return;
    final memory = _gMalloc(data.isEmpty ? 1 : data.length)
      ..asTypedList(data.length).setAll(0, data);
    _selectionSet(selection, target, 8, memory, data.length);
    _gFree(memory.cast());
  }

  @override
  void readClipboardTargets(void Function(List<String>? targets) answer) =>
      _ask('TARGETS', (selection) {
        if (selection == null) return answer(null);
        final atoms = _gMalloc(sizeOf<Pointer<_Ptr>>()).cast<Pointer<_Ptr>>();
        final count = _gMalloc(4).cast<Int32>();
        try {
          if (_selectionTargets(selection, atoms, count) == 0) {
            return answer(null);
          }
          final names = [
            for (var at = 0; at < count.value; at++) _nameOf(atoms.value[at]),
          ];
          _gFree(atoms.value.cast());
          answer(names);
        } finally {
          _gFree(atoms.cast());
          _gFree(count.cast());
        }
      });

  @override
  void readClipboard(String target, void Function(Uint8List? data) answer) =>
      _ask(
        target,
        (selection) => answer(selection == null ? null : _bytesOf(selection)),
      );

  // GTK takes one conversion of a selection at a time for a widget: the requests wait their turn.
  void _ask(String target, void Function(_Ptr? selection) answer) {
    _requests.add((target: target, answer: answer));
    if (_requests.length == 1) _convertNext();
  }

  void _convertNext() {
    while (_requests.isNotEmpty) {
      final request = _requests.first;
      if (_selectionConvert(
            _anchor,
            _clipboardSelection,
            _atom(request.target),
            0,
          ) !=
          0) {
        return;
      }
      _requests.removeAt(0);
      request.answer(null);
    }
  }

  void _onSelection(_Ptr widget, _Ptr selection, int time, _Ptr _) {
    if (_requests.isEmpty) return;
    final request = _requests.removeAt(0);
    try {
      request.answer(selection);
    } finally {
      _convertNext();
    }
  }

  @override
  Uint8List? Function(Uint8List picture) get pngOf => linuxPngOf;
}

/// The PNG of a picture GDK's pixbuf loaders read, or null. GdkPixbuf may run on any thread.
Uint8List? linuxPngOf(Uint8List picture) {
  final loaderNew = _process.lookupFunction<_Ptr Function(), _Ptr Function()>(
    'gdk_pixbuf_loader_new',
  );
  final write = _process
      .lookupFunction<
        Int32 Function(_Ptr, Pointer<Uint8>, Size, Pointer<_Ptr>),
        int Function(_Ptr, Pointer<Uint8>, int, Pointer<_Ptr>)
      >('gdk_pixbuf_loader_write');
  final close = _process
      .lookupFunction<
        Int32 Function(_Ptr, Pointer<_Ptr>),
        int Function(_Ptr, Pointer<_Ptr>)
      >('gdk_pixbuf_loader_close');
  final pixbufOf = _process
      .lookupFunction<_Ptr Function(_Ptr), _Ptr Function(_Ptr)>(
        'gdk_pixbuf_loader_get_pixbuf',
      );
  final save = _process
      .lookupFunction<
        Int32 Function(
          _Ptr,
          Pointer<Pointer<Uint8>>,
          Pointer<Size>,
          Pointer<Uint8>,
          _Ptr,
          _Ptr,
          Pointer<_Ptr>,
        ),
        int Function(
          _Ptr,
          Pointer<Pointer<Uint8>>,
          Pointer<Size>,
          Pointer<Uint8>,
          _Ptr,
          _Ptr,
          Pointer<_Ptr>,
        )
      >('gdk_pixbuf_save_to_bufferv');
  final unref = _process
      .lookupFunction<Void Function(_Ptr), void Function(_Ptr)>(
        'g_object_unref',
      );
  final errorFree = _process
      .lookupFunction<Void Function(_Ptr), void Function(_Ptr)>('g_error_free');

  final error = _gMalloc(sizeOf<_Ptr>()).cast<_Ptr>()..value = nullptr;
  final input = _gMalloc(picture.isEmpty ? 1 : picture.length)
    ..asTypedList(picture.length).setAll(0, picture);
  final buffer = _gMalloc(sizeOf<Pointer<Uint8>>()).cast<Pointer<Uint8>>()
    ..value = nullptr;
  final size = _gMalloc(sizeOf<Size>()).cast<Size>();
  final png = _cString('png');
  final loader = loaderNew();
  try {
    final wrote = write(loader, input, picture.length, error) != 0;
    final closed = close(loader, wrote ? error : nullptr) != 0;
    final pixbuf = pixbufOf(loader);
    if (!wrote || !closed || pixbuf == nullptr) return null;
    if (save(pixbuf, buffer, size, png, nullptr, nullptr, error) == 0) {
      return null;
    }
    return Uint8List.fromList(buffer.value.asTypedList(size.value));
  } finally {
    if (error.value != nullptr) errorFree(error.value);
    if (buffer.value != nullptr) _gFree(buffer.value.cast());
    unref(loader);
    for (final memory in [
      error.cast<Void>(),
      input.cast<Void>(),
      buffer.cast<Void>(),
      size.cast<Void>(),
      png.cast<Void>(),
    ]) {
      _gFree(memory);
    }
  }
}
