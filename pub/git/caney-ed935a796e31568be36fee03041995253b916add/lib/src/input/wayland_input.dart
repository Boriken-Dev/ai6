import 'dart:async';
import 'dart:convert';
import 'dart:ffi';
import 'dart:isolate';

import 'package:flutter/widgets.dart';

import 'pointer_lock.dart';
import 'system_keys.dart';
import 'way_out.dart';

// Wayland's own requests for the two, over GDK's connection: GDK 3 has none for the pointer, and does not say whether the
// compositor granted the keys. Three protocols, by the names in [_Protocols].
//
// A compositor goes on giving the keys and the pointer to a program that hangs. So a second isolate (the guard) lets go of them when
// this one has not said for three seconds that it lives. It alone destroys what is held, so nothing is destroyed twice, which would
// end the connection; and nothing is asked for again before it is gone, for the same reason.

typedef _Ptr = Pointer<Void>;

/// What of GDK's Wayland side this needs.
abstract interface class WaylandWindows {
  Pointer<Void> get display;
  Pointer<Void> get seat;

  /// `nullptr` while the seat has no pointer.
  Pointer<Void> get pointer;

  /// Whether the window the view [viewId] is in has the keyboard.
  bool isActive(int viewId);

  /// The surface of the window the view [viewId] is in; `nullptr` when there is none.
  Pointer<Void> surfaceOf(int viewId);
}

// wl_message and wl_interface of wayland-util.h.
final class _Message extends Struct {
  external Pointer<Uint8> name;
  external Pointer<Uint8> signature;
  external Pointer<Pointer<_Interface>> types;
}

final class _Interface extends Struct {
  external Pointer<Uint8> name;
  @Int32()
  external int version;
  @Int32()
  external int requestCount;
  external Pointer<_Message> requests;
  @Int32()
  external int eventCount;
  external Pointer<_Message> events;
}

final _library = DynamicLibrary.open('libwayland-client.so.0');
final _malloc = DynamicLibrary.process()
    .lookupFunction<_Ptr Function(IntPtr), _Ptr Function(int)>('malloc');

// Requests as arrays of wl_argument, a union of eight bytes: these take no variable arguments.
final _marshal = _library
    .lookupFunction<
      Void Function(_Ptr, Uint32, Pointer<Int64>),
      void Function(_Ptr, int, Pointer<Int64>)
    >('wl_proxy_marshal_array');
final _construct = _library
    .lookupFunction<
      _Ptr Function(_Ptr, Uint32, Pointer<Int64>, Pointer<_Interface>, Uint32),
      _Ptr Function(_Ptr, int, Pointer<Int64>, Pointer<_Interface>, int)
    >('wl_proxy_marshal_array_constructor_versioned');
final _destroyProxy = _library
    .lookupFunction<Void Function(_Ptr), void Function(_Ptr)>(
      'wl_proxy_destroy',
    );
final _addListener = _library
    .lookupFunction<
      Int32 Function(_Ptr, Pointer<_Ptr>, _Ptr),
      int Function(_Ptr, Pointer<_Ptr>, _Ptr)
    >('wl_proxy_add_listener');
final _setQueue = _library
    .lookupFunction<Void Function(_Ptr, _Ptr), void Function(_Ptr, _Ptr)>(
      'wl_proxy_set_queue',
    );
final _wrapper = _library
    .lookupFunction<_Ptr Function(_Ptr), _Ptr Function(_Ptr)>(
      'wl_proxy_create_wrapper',
    );
final _destroyWrapper = _library
    .lookupFunction<Void Function(_Ptr), void Function(_Ptr)>(
      'wl_proxy_wrapper_destroy',
    );
final _createQueue = _library
    .lookupFunction<_Ptr Function(_Ptr), _Ptr Function(_Ptr)>(
      'wl_display_create_queue',
    );
final _destroyQueue = _library
    .lookupFunction<Void Function(_Ptr), void Function(_Ptr)>(
      'wl_event_queue_destroy',
    );
final _roundtrip = _library
    .lookupFunction<Int32 Function(_Ptr, _Ptr), int Function(_Ptr, _Ptr)>(
      'wl_display_roundtrip_queue',
    );
final _flush = _library
    .lookupFunction<Int32 Function(_Ptr), int Function(_Ptr)>(
      'wl_display_flush',
    );

// Kept for the process's life, as the generated code of a C program keeps its own.
Pointer<Uint8> _text(String text) {
  final bytes = utf8.encode(text);
  final memory = _malloc(bytes.length + 1).cast<Uint8>();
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

typedef _Call = (
  String name,
  String signature,
  List<Pointer<_Interface>> types,
);

Pointer<_Interface> _known(String name) =>
    _library.lookup<_Interface>('${name}_interface');

Pointer<_Interface> _interface(
  String name,
  List<_Call> requests, [
  List<_Call> events = const [],
]) {
  Pointer<_Message> messages(List<_Call> calls) {
    if (calls.isEmpty) return nullptr;
    final memory = _malloc(sizeOf<_Message>() * calls.length).cast<_Message>();
    for (final (at, (name, signature, types)) in calls.indexed) {
      final list = _malloc(8 * (types.length + 1)).cast<Pointer<_Interface>>();
      for (final (at, type) in types.indexed) {
        list[at] = type;
      }
      memory[at]
        ..name = _text(name)
        ..signature = _text(signature)
        ..types = list;
    }
    return memory;
  }

  final made = _malloc(sizeOf<_Interface>()).cast<_Interface>();
  made.ref
    ..name = _text(name)
    ..version = 1
    ..requestCount = requests.length
    ..requests = messages(requests)
    ..eventCount = events.length
    ..events = messages(events);
  return made;
}

const _none = <Pointer<_Interface>>[];

abstract final class _Protocols {
  static const keys = 'zwp_keyboard_shortcuts_inhibit_manager_v1';
  static const lock = 'zwp_pointer_constraints_v1';
  static const motion = 'zwp_relative_pointer_manager_v1';

  static final inhibitor = _interface(
    'zwp_keyboard_shortcuts_inhibitor_v1',
    [('destroy', '', _none)],
    [('active', '', _none), ('inactive', '', _none)],
  );
  static final lockedPointer = _interface(
    'zwp_locked_pointer_v1',
    [
      ('destroy', '', _none),
      ('set_cursor_position_hint', 'ff', [nullptr, nullptr]),
      ('set_region', '?o', [_known('wl_region')]),
    ],
    [('locked', '', _none), ('unlocked', '', _none)],
  );
  static final relativePointer = _interface(
    'zwp_relative_pointer_v1',
    [('destroy', '', _none)],
    [('relative_motion', 'uuffff', List.filled(6, nullptr))],
  );
  static final managers = {
    keys: _interface(keys, [
      ('destroy', '', _none),
      (
        'inhibit_shortcuts',
        'noo',
        [inhibitor, _known('wl_surface'), _known('wl_seat')],
      ),
    ]),
    // Its third request, to confine the pointer, is not used here and so not described.
    lock: _interface(lock, [
      ('destroy', '', _none),
      (
        'lock_pointer',
        'noo?ou',
        [
          lockedPointer,
          _known('wl_surface'),
          _known('wl_pointer'),
          _known('wl_region'),
          nullptr,
        ],
      ),
    ]),
    motion: _interface(motion, [
      ('destroy', '', _none),
      ('get_relative_pointer', 'no', [relativePointer, _known('wl_pointer')]),
    ]),
  };
}

final _arguments = _malloc(8 * 8).cast<Int64>();

_Ptr _make(
  _Ptr from,
  int request,
  Pointer<_Interface> of,
  List<int> arguments, {
  int version = 1,
}) {
  _arguments.asTypedList(arguments.length).setAll(0, arguments);
  return _construct(from, request, _arguments, of, version);
}

typedef _GlobalN = Void Function(_Ptr, _Ptr, Uint32, Pointer<Uint8>, Uint32);
typedef _GoneN = Void Function(_Ptr, _Ptr, Uint32);
typedef _TellN = Void Function(_Ptr, _Ptr);
typedef _MotionN = Void Function(
  _Ptr,
  _Ptr,
  Uint32,
  Uint32,
  Int32,
  Int32,
  Int32,
  Int32,
);

Pointer<_Ptr> _listener(List<Pointer<Void>> calls) {
  final memory = _malloc(8 * calls.length).cast<_Ptr>();
  for (final (at, call) in calls.indexed) {
    memory[at] = call;
  }
  return memory;
}

/// The compositor's side of the keys and the pointer.
final class WaylandInput implements Finalizable {
  WaylandInput(this.windows) {
    _bind();
    _Held.releaseEarlier(windows.display);
  }

  final WaylandWindows windows;
  final _managers = <String, _Ptr>{};
  late final _held = _Held(windows.display);
  final _tells = <int, void Function(bool)>{};
  void Function(Offset)? _onMotion;

  bool get hasKeys => _managers.containsKey(_Protocols.keys);
  bool get hasPointer =>
      _managers.containsKey(_Protocols.lock) &&
      _managers.containsKey(_Protocols.motion);

  // Asks the compositor what it has, on a queue of its own so that nothing of GDK's is called meanwhile, and waits for the answer.
  void _bind() {
    final display = windows.display;
    final queue = _createQueue(display);
    final wrapper = _wrapper(display);
    _setQueue(wrapper, queue);
    final registry = _make(wrapper, 1, _known('wl_registry'), [0]);
    _destroyWrapper(wrapper);
    final global = NativeCallable<_GlobalN>.isolateLocal((
      _Ptr _,
      _Ptr registry,
      int name,
      Pointer<Uint8> interface,
      int version,
    ) {
      final manager = _Protocols.managers[_string(interface)];
      if (manager == null) return;
      final bound = _make(registry, 0, manager, [
        name,
        manager.ref.name.address,
        1,
        0,
      ]);
      // What it makes tells its events on GDK's queue.
      _setQueue(bound, nullptr);
      _managers[_string(interface)] = bound;
    });
    final gone = NativeCallable<_GoneN>.isolateLocal(
      (_Ptr _, _Ptr registry, int name) {},
    );
    _addListener(
      registry,
      _listener([global.nativeFunction.cast(), gone.nativeFunction.cast()]),
      nullptr,
    );
    _roundtrip(display, queue);
    _destroyProxy(registry);
    _destroyQueue(queue);
    global.close();
    gone.close();
  }

  static final _relativeAtEnd = NativeFinalizer(
    _library.lookup<NativeFinalizerFunction>('wl_proxy_destroy'),
  );

  late final _yes = NativeCallable<_TellN>.isolateLocal(
    (_Ptr _, _Ptr proxy) => _tells[proxy.address]?.call(true),
  );
  late final _no = NativeCallable<_TellN>.isolateLocal(
    (_Ptr _, _Ptr proxy) => _tells[proxy.address]?.call(false),
  );
  late final _moved = NativeCallable<_MotionN>.isolateLocal((
    _Ptr _,
    _Ptr proxy,
    int high,
    int low,
    int x,
    int y,
    int rawX,
    int rawY,
  ) {
    // Fixed point with eight bits of fraction.
    if (x == 0 && y == 0) return;
    _onMotion?.call(Offset(x / 256, y / 256));
  });
  late final _yesOrNo = _listener([
    _yes.nativeFunction.cast(),
    _no.nativeFunction.cast(),
  ]);
  late final _motions = _listener([_moved.nativeFunction.cast()]);

  /// Asks for the keys of the window of [viewId]; [onHeld] is told what the compositor says. Null without a window.
  Future<WaylandHold?> holdKeys(
    int viewId,
    bool Function() still,
    void Function(bool held) onHeld,
  ) async {
    await _held.ready;
    final surface = windows.surfaceOf(viewId);
    if (!still() || surface == nullptr) return null;
    final proxy = _make(_managers[_Protocols.keys]!, 1, _Protocols.inhibitor, [
      0,
      surface.address,
      windows.seat.address,
    ]);
    return _hold([proxy], onHeld);
  }

  /// Asks for the pointer over the window of [viewId]; [onHeld] is told what the compositor says. Null without a window or a pointer.
  Future<WaylandHold?> holdPointer(
    int viewId,
    bool Function() still,
    void Function(bool held) onHeld,
    void Function(Offset) onMotion,
  ) async {
    await _held.ready;
    final surface = windows.surfaceOf(viewId);
    final pointer = windows.pointer;
    if (!still() || surface == nullptr || pointer == nullptr) return null;
    final locked = _make(
      _managers[_Protocols.lock]!,
      1,
      _Protocols.lockedPointer,
      [
        0,
        surface.address,
        pointer.address,
        0,
        1, // oneshot: once the compositor ends it, it is over.
      ],
    );
    final relative = _make(
      _managers[_Protocols.motion]!,
      1,
      _Protocols.relativePointer,
      [0, pointer.address],
    );
    _onMotion = onMotion;
    _addListener(relative, _motions, nullptr);
    // Motion comes all the time: none may reach this isolate's code once it has ended (a hot restart).
    _relativeAtEnd.attach(this, relative, detach: this);
    return _hold([locked, relative], onHeld);
  }

  WaylandHold _hold(List<_Ptr> proxies, void Function(bool) onHeld) {
    final first = proxies.first;
    _tells[first.address] = onHeld;
    _addListener(first, _yesOrNo, nullptr);
    final hold = WaylandHold._(this, [
      for (final each in proxies) each.address,
    ]);
    _held.add(hold._proxies);
    _flush(windows.display);
    return hold;
  }
}

/// The keys or the pointer while asked for.
final class WaylandHold {
  WaylandHold._(this._input, this._proxies);

  final WaylandInput _input;
  final List<int> _proxies;

  void release() {
    if (_input._tells.remove(_proxies.first) == null) return;
    if (_proxies.length > 1) {
      _input._onMotion = null;
      WaylandInput._relativeAtEnd.detach(_input);
    }
    _input._held.remove(_proxies);
  }
}

/// What is held now, and the guard that lets go of it.
final class _Held {
  _Held(this._display);

  final _Ptr _display;
  final _cells = _cellsOf(make: true)!;
  final _proxies = <int>{};
  final _going = <int, Completer<void>>{};
  late final Future<SendPort> _guard = _start();
  Timer? _beat;

  // The process's memory both isolates see, and the isolate after a hot restart: how often this one said it lives, then the first
  // proxies of what is held. Kept on GDK's display.
  static const _slots = 2;
  static Pointer<Int64>? _cellsOf({required bool make}) {
    final process = DynamicLibrary.process();
    final display = process.lookupFunction<_Ptr Function(), _Ptr Function()>(
      'gdk_display_get_default',
    )();
    final key = _text('caney-held');
    final cells = process
        .lookupFunction<
          _Ptr Function(_Ptr, Pointer<Uint8>),
          _Ptr Function(_Ptr, Pointer<Uint8>)
        >('g_object_get_data')(display, key)
        .cast<Int64>();
    if (cells != nullptr) return cells;
    if (!make) return null;
    final made = _malloc(8 * (_slots + 1)).cast<Int64>();
    made.asTypedList(_slots + 1).fillRange(0, _slots + 1, 0);
    process.lookupFunction<
      Void Function(_Ptr, Pointer<Uint8>, _Ptr),
      void Function(_Ptr, Pointer<Uint8>, _Ptr)
    >('g_object_set_data')(display, key, made.cast());
    return made;
  }

  /// Lets go of what an isolate before a hot restart held: its guard ended with it.
  static void releaseEarlier(_Ptr display) {
    final cells = _cellsOf(make: false);
    if (cells == null) return;
    for (var slot = 1; slot <= _slots; slot++) {
      if (cells[slot] == 0) continue;
      _destroy(_Ptr.fromAddress(cells[slot]));
      cells[slot] = 0;
    }
    _flush(display);
  }

  /// The guard is there and nothing is being let go of.
  Future<void> get ready async {
    await _guard;
    while (_going.isNotEmpty) {
      await _going.values.first.future;
    }
  }

  void add(List<int> proxies) {
    _proxies.addAll(proxies);
    for (var slot = 1; slot <= _slots; slot++) {
      if (_cells[slot] != 0) continue;
      _cells[slot] = proxies.first;
      break;
    }
    _beat ??= Timer.periodic(
      const Duration(milliseconds: 500),
      (_) => _cells.value++,
    );
    _send(proxies);
  }

  void remove(List<int> proxies) {
    _proxies.removeAll(proxies);
    for (var slot = 1; slot <= _slots; slot++) {
      if (_cells[slot] == proxies.first) _cells[slot] = 0;
    }
    if (_proxies.isEmpty) {
      _beat?.cancel();
      _beat = null;
    }
    for (final proxy in proxies) {
      _going[proxy] = Completer();
    }
    _send([for (final proxy in proxies) -proxy]);
  }

  void _send(List<int> proxies) {
    unawaited(_guard.then((guard) => guard.send(proxies)));
  }

  Future<SendPort> _start() async {
    final port = ReceivePort();
    final guard = Completer<SendPort>();
    port.listen((message) {
      switch (message) {
        case final SendPort its:
          guard.complete(its);
        case final int proxy:
          _going.remove(proxy)?.complete();
        case null:
          // The guard let go of everything while this isolate was not there.
          WayOut.take();
      }
    });
    await Isolate.spawn(_watch, (
      port.sendPort,
      _cells.address,
      _display.address,
    ), debugName: 'caney input guard');
    return guard.future;
  }
}

void _destroy(_Ptr proxy) {
  _marshal(proxy, 0, _arguments);
  _destroyProxy(proxy);
}

// The guard: lets go of what it is told to, and of everything when the app's isolate has been still for three seconds.
void _watch((SendPort, int, int) start) {
  final (app, cells, display) = start;
  final lives = Pointer<Int64>.fromAddress(cells);
  final held = <int>{};
  final gone = <int>{};
  Timer? timer;

  void destroy(int proxy) {
    _destroy(_Ptr.fromAddress(proxy));
    _flush(_Ptr.fromAddress(display));
  }

  void watch() {
    var last = -1;
    var still = 0;
    timer = Timer.periodic(const Duration(seconds: 1), (_) {
      final now = lives.value;
      still = now == last ? still + 1 : 0;
      last = now;
      if (still < 3) return;
      still = 0;
      held.forEach(destroy);
      gone.addAll(held);
      held.clear();
      app.send(null);
      timer?.cancel();
      timer = null;
    });
  }

  final port = ReceivePort()
    ..listen((message) {
      for (final proxy in message as List<int>) {
        if (proxy > 0) {
          held.add(proxy);
          continue;
        }
        if (held.remove(-proxy)) destroy(-proxy);
        gone.remove(-proxy);
        app.send(-proxy);
      }
      if (held.isEmpty) {
        timer?.cancel();
        timer = null;
      } else if (timer == null) {
        watch();
      }
    });
  app.send(port.sendPort);
}

/// The system's keys on Wayland.
///
/// The Linux engine tells the lifecycle of each window as the app's, so it may say `inactive` with a window of the app in use: the
/// window itself is asked, a few times a second while the keys are asked for. The compositor gives them to the window in use alone.
final class WaylandKeys extends KeyHold {
  WaylandKeys(this._input) : super(SystemKeys.free);

  final WaylandInput _input;
  int _asked = 0;
  bool _given = false;
  Timer? _watch;
  WaylandHold? _hold;

  @override
  bool get lifecycleTells => false;

  @override
  void hold(int viewId) {
    _watch = Timer.periodic(
      const Duration(milliseconds: 250),
      (_) => _tell(viewId),
    );
    unawaited(_ask(viewId, ++_asked));
  }

  void _tell(int viewId) => value = _given && _input.windows.isActive(viewId)
      ? SystemKeys.held
      : SystemKeys.free;

  Future<void> _ask(int viewId, int asked) async {
    _hold = await _input.holdKeys(viewId, () => asked == _asked, (held) {
      if (asked != _asked) return;
      _given = held;
      _tell(viewId);
    });
  }

  @override
  void letGo() {
    _asked++;
    _watch?.cancel();
    _given = false;
    _hold?.release();
    _hold = null;
    value = SystemKeys.free;
  }
}

/// The pointer's lock on Wayland.
final class WaylandPointer implements PointerHold {
  WaylandPointer(this._input);

  final WaylandInput _input;
  int _asked = 0;
  WaylandHold? _hold;

  @override
  bool get available => true;

  @override
  void lock(
    int viewId,
    Rect area, {
    required ValueChanged<bool> onLocked,
    required ValueChanged<Offset> onMotion,
  }) => unawaited(_ask(viewId, ++_asked, onLocked, onMotion));

  Future<void> _ask(
    int viewId,
    int asked,
    ValueChanged<bool> onLocked,
    ValueChanged<Offset> onMotion,
  ) async {
    final hold = await _input.holdPointer(viewId, () => asked == _asked, (
      held,
    ) {
      if (asked != _asked) return;
      if (!held) release();
      onLocked(held);
    }, onMotion);
    if (hold != null) {
      _hold = hold;
    } else if (asked == _asked) {
      onLocked(false);
    }
  }

  @override
  void release() {
    _asked++;
    _hold?.release();
    _hold = null;
  }

  @override
  void pointerEvent() {}
}
