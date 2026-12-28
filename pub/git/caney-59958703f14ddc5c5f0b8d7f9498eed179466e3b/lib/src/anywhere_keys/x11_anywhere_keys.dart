import 'dart:async';
import 'dart:ffi';
import 'dart:isolate';

import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:flutter/widgets.dart' show SingleActivator;

import '../shell/anywhere_key.dart';
import 'anywhere_system.dart';

typedef _Ptr = Pointer<Void>;

// xcb_void_cookie_t and the others, which are the same.
final class _Cookie extends Struct {
  @Uint32()
  external int sequence;
}

// xcb_screen_iterator_t.
final class _Screens extends Struct {
  external Pointer<Uint32> screen;
  @Int32()
  external int left;
  @Int32()
  external int index;
}

// struct pollfd.
final class _Waits extends Struct {
  @Int32()
  external int file;
  @Int16()
  external int wanted;
  @Int16()
  external int came;
}

final class _Xcb {
  _Xcb._(DynamicLibrary xcb, DynamicLibrary process)
    : connect = xcb
          .lookupFunction<
            _Ptr Function(Pointer<Uint8>, Pointer<Int32>),
            _Ptr Function(Pointer<Uint8>, Pointer<Int32>)
          >('xcb_connect'),
      broken = xcb.lookupFunction<Int32 Function(_Ptr), int Function(_Ptr)>(
        'xcb_connection_has_error',
      ),
      disconnect = xcb.lookupFunction<Void Function(_Ptr), void Function(_Ptr)>(
        'xcb_disconnect',
      ),
      file = xcb.lookupFunction<Int32 Function(_Ptr), int Function(_Ptr)>(
        'xcb_get_file_descriptor',
      ),
      setup = xcb
          .lookupFunction<
            Pointer<Uint8> Function(_Ptr),
            Pointer<Uint8> Function(_Ptr)
          >('xcb_get_setup'),
      screens = xcb
          .lookupFunction<
            _Screens Function(Pointer<Uint8>),
            _Screens Function(Pointer<Uint8>)
          >('xcb_setup_roots_iterator'),
      nextScreen = xcb
          .lookupFunction<
            Void Function(Pointer<_Screens>),
            void Function(Pointer<_Screens>)
          >('xcb_screen_next'),
      askKeys = xcb
          .lookupFunction<
            _Cookie Function(_Ptr, Uint8, Uint8),
            _Cookie Function(_Ptr, int, int)
          >('xcb_get_keyboard_mapping'),
      keys = xcb
          .lookupFunction<
            Pointer<Uint8> Function(_Ptr, _Cookie, _Ptr),
            Pointer<Uint8> Function(_Ptr, _Cookie, _Ptr)
          >('xcb_get_keyboard_mapping_reply'),
      askModifiers = xcb
          .lookupFunction<_Cookie Function(_Ptr), _Cookie Function(_Ptr)>(
            'xcb_get_modifier_mapping',
          ),
      modifiers = xcb
          .lookupFunction<
            Pointer<Uint8> Function(_Ptr, _Cookie, _Ptr),
            Pointer<Uint8> Function(_Ptr, _Cookie, _Ptr)
          >('xcb_get_modifier_mapping_reply'),
      grab = xcb
          .lookupFunction<
            _Cookie Function(_Ptr, Uint8, Uint32, Uint16, Uint8, Uint8, Uint8),
            _Cookie Function(_Ptr, int, int, int, int, int, int)
          >('xcb_grab_key_checked'),
      ungrab = xcb
          .lookupFunction<
            _Cookie Function(_Ptr, Uint8, Uint32, Uint16),
            _Cookie Function(_Ptr, int, int, int)
          >('xcb_ungrab_key_checked'),
      failed = xcb
          .lookupFunction<
            _Ptr Function(_Ptr, _Cookie),
            _Ptr Function(_Ptr, _Cookie)
          >('xcb_request_check'),
      ungrabKeyboard = xcb
          .lookupFunction<
            _Cookie Function(_Ptr, Uint32),
            _Cookie Function(_Ptr, int)
          >('xcb_ungrab_keyboard'),
      askDown = xcb
          .lookupFunction<_Cookie Function(_Ptr), _Cookie Function(_Ptr)>(
            'xcb_query_keymap',
          ),
      down = xcb
          .lookupFunction<
            Pointer<Uint8> Function(_Ptr, _Cookie, _Ptr),
            Pointer<Uint8> Function(_Ptr, _Cookie, _Ptr)
          >('xcb_query_keymap_reply'),
      flush = xcb.lookupFunction<Int32 Function(_Ptr), int Function(_Ptr)>(
        'xcb_flush',
      ),
      disconnectAtEnd = NativeFinalizer(xcb.lookup('xcb_disconnect')),
      event = xcb
          .lookupFunction<
            Pointer<Uint8> Function(_Ptr),
            Pointer<Uint8> Function(_Ptr)
          >('xcb_poll_for_event'),
      poll = process
          .lookupFunction<
            Int32 Function(Pointer<_Waits>, UnsignedLong, Int32),
            int Function(Pointer<_Waits>, int, int)
          >('poll'),
      pipe = process
          .lookupFunction<
            Int32 Function(Pointer<Int32>, Int32),
            int Function(Pointer<Int32>, int)
          >('pipe2'),
      close = process.lookupFunction<Int32 Function(Int32), int Function(int)>(
        'close',
      ),
      allocate = process
          .lookupFunction<
            _Ptr Function(UintPtr, UintPtr),
            _Ptr Function(int, int)
          >('calloc'),
      free = process.lookupFunction<Void Function(_Ptr), void Function(_Ptr)>(
        'free',
      );

  /// Null without the library, which GTK brings with it on X11.
  static _Xcb? open() {
    try {
      return _Xcb._(
        DynamicLibrary.open('libxcb.so.1'),
        DynamicLibrary.process(),
      );
    } on ArgumentError {
      return null;
    }
  }

  final _Ptr Function(Pointer<Uint8>, Pointer<Int32>) connect;
  final int Function(_Ptr) broken, file, flush;
  final NativeFinalizer disconnectAtEnd;
  final void Function(_Ptr) disconnect, free;
  final Pointer<Uint8> Function(_Ptr) setup, event;
  final _Screens Function(Pointer<Uint8>) screens;
  final void Function(Pointer<_Screens>) nextScreen;
  final _Cookie Function(_Ptr, int, int) askKeys;
  final _Cookie Function(_Ptr) askModifiers, askDown;
  final _Cookie Function(_Ptr, int) ungrabKeyboard;
  final Pointer<Uint8> Function(_Ptr, _Cookie, _Ptr) keys, modifiers, down;
  final _Cookie Function(_Ptr, int, int, int, int, int, int) grab;
  final _Cookie Function(_Ptr, int, int, int) ungrab;
  final _Ptr Function(_Ptr, _Cookie) failed;
  final int Function(Pointer<_Waits>, int, int) poll;
  final int Function(Pointer<Int32>, int) pipe;
  final int Function(int) close;
  final _Ptr Function(int count, int size) allocate;
}

final _named = {
  LogicalKeyboardKey.space: 0x20,
  LogicalKeyboardKey.enter: 0xFF0D,
  LogicalKeyboardKey.backspace: 0xFF08,
  LogicalKeyboardKey.delete: 0xFFFF,
  LogicalKeyboardKey.home: 0xFF50,
  LogicalKeyboardKey.arrowLeft: 0xFF51,
  LogicalKeyboardKey.arrowUp: 0xFF52,
  LogicalKeyboardKey.arrowRight: 0xFF53,
  LogicalKeyboardKey.arrowDown: 0xFF54,
  LogicalKeyboardKey.pageUp: 0xFF55,
  LogicalKeyboardKey.pageDown: 0xFF56,
  LogicalKeyboardKey.end: 0xFF57,
};

/// The keysym of [key], as X.Org's keysymdef.h has it.
int keysymOf(LogicalKeyboardKey key) {
  if (_named[key] case final named?) return named;
  final label = key.keyLabel;
  // F1 is 0xffbe.
  if (label.length > 1) return 0xFFBD + int.parse(label.substring(1));
  return label.toLowerCase().codeUnitAt(0);
}

/// The code of the key that types [keysym], looked for first where no other key is held; null where none does. [keysyms] has [width] for
/// each code, from [first] on.
int? codeOf(
  int keysym,
  List<int> keysyms, {
  required int width,
  required int first,
}) {
  for (var column = 0; column < width; column++) {
    for (var at = column; at < keysyms.length; at += width) {
      if (keysyms[at] == keysym) return first + at ~/ width;
    }
  }
  return null;
}

const _shiftBit = 1, _lockBit = 2, _controlBit = 4;
const _press = 2, _mappingChanged = 34;

// How long one wait lasts, in milliseconds. A hot restart ends the isolate, which it hears only between two calls; no app of a person's is
// woken for that (-1: until something comes).
const _slice = kDebugMode ? 200 : -1;

// And while a key is held, to see it let go.
const _heldSlice = 20;

// As the engine goes Dart waits for every isolate, and one that waits for a key would wait for ever: this closes its pipe.
final _closeAtEnd = NativeFinalizer(DynamicLibrary.process().lookup('close'));

typedef _Grab = ({int code, int modifiers});

/// `XGrabKey` over a connection of its own, whose keys go with it. What is held besides is part of a grab, so each is made with and without Caps
/// Lock and Num Lock.
final class X11AnywhereKeys implements AnywhereSystem, Finalizable {
  /// On the display of that name, by default the person's.
  X11AnywhereKeys({this.display});

  final String? display;

  final _xcb = _Xcb.open();
  _Ptr _connection = nullptr;
  int _root = 0;
  AnywhereHost? _host;
  List<AnywhereWish> _wishes = const [];
  final _had = <String, _Grab>{};

  // While the letter of a chord is held: it with fewer of the chord's modifiers.
  final _held = <_Grab>{};
  Future<void>? _ended;

  // The end of a pipe whose closing ends the isolate that hears; -1 without one.
  int _pipe = -1;

  // For each code of a key whether it is one of the app's: that isolate tells of no other.
  Pointer<Uint8> _ours = nullptr;

  /// The isolate that hears.
  @visibleForTesting
  Isolate? hearer;

  // The keyboard as it is now.
  List<int> _keysyms = const [];
  int _width = 1, _first = 0, _altBit = 8, _metaBit = 0x40, _numBit = 0;

  @override
  Future<Map<String, AnywhereKey>> set(
    List<AnywhereWish> wishes,
    AnywhereHost host,
  ) async {
    _host = host;
    _wishes = wishes;
    if (wishes.isEmpty) {
      await stop();
      return const {};
    }
    if (_connection == nullptr && !await _open()) {
      return {
        for (final wish in wishes)
          wish.id: const AnywhereKey(AnywhereKeyState.notHere),
      };
    }
    return _settle();
  }

  Map<String, AnywhereKey> _settle() {
    final wanted = {for (final wish in _wishes) wish.id: _grabOf(wish.keys)};
    for (final MapEntry(key: id, value: grab) in _had.entries.toList()) {
      if (wanted[id] == grab) continue;
      _had.remove(id);
      _letGo(grab);
    }
    final answers = {
      for (final MapEntry(key: id, value: grab) in wanted.entries)
        id: AnywhereKey(
          grab == null
              ? AnywhereKeyState.unusable
              : _had[id] == grab || _take(id, grab)
              ? AnywhereKeyState.on
              : AnywhereKeyState.taken,
        ),
    };
    final codes = {for (final grab in _had.values) grab.code};
    for (var code = 0; code < 256; code++) {
      _ours[code] = codes.contains(code) ? 1 : 0;
    }
    return answers;
  }

  _Grab? _grabOf(SingleActivator keys) {
    final code = codeOf(
      keysymOf(keys.trigger),
      _keysyms,
      width: _width,
      first: _first,
    );
    if (code == null) return null;
    return (
      code: code,
      modifiers:
          (keys.shift ? _shiftBit : 0) |
          (keys.control ? _controlBit : 0) |
          (keys.alt ? _altBit : 0) |
          (keys.meta ? _metaBit : 0),
    );
  }

  Iterable<int> _locks(int modifiers) => {
    modifiers,
    modifiers | _lockBit,
    modifiers | _numBit,
    modifiers | _lockBit | _numBit,
  };

  bool _take(String id, _Grab grab) {
    _ours[grab.code] = 1;
    if (!_grab(grab)) return false;
    _had[id] = grab;
    return true;
  }

  bool _grab(_Grab grab) {
    final xcb = _xcb!;
    // GrabModeAsync, twice: nothing waits for this app.
    final asked = [
      for (final modifiers in _locks(grab.modifiers))
        xcb.grab(_connection, 0, _root, modifiers, grab.code, 1, 1),
    ];
    var had = true;
    for (final cookie in asked) {
      final error = xcb.failed(_connection, cookie);
      if (error == nullptr) continue;
      xcb.free(error);
      had = false;
    }
    // Where another program has one of them, the others are no use.
    if (!had) _letGo(grab);
    return had;
  }

  /// The person may let the modifiers go before the letter, which repeats without them then and would be typed into the program in front: until it
  /// is let go too, it is this app's with any of them.
  void _takeHeld(_Grab grab) {
    final all = grab.modifiers;
    for (var some = (all - 1) & all; ; some = (some - 1) & all) {
      final fewer = (code: grab.code, modifiers: some);
      if (!_had.containsValue(fewer) && _grab(fewer)) _held.add(fewer);
      if (some == 0) return;
    }
  }

  void _letHeldGo() {
    for (final grab in _held) {
      // One the app asked for meanwhile stays.
      if (!_had.containsValue(grab)) _letGo(grab);
    }
    _held.clear();
  }

  void _letGo(_Grab grab) {
    final xcb = _xcb!;
    for (final modifiers in _locks(grab.modifiers)) {
      final error = xcb.failed(
        _connection,
        xcb.ungrab(_connection, grab.code, _root, modifiers),
      );
      if (error != nullptr) xcb.free(error);
    }
  }

  Future<bool> _open() async {
    final xcb = _xcb;
    if (xcb == null) return false;
    final name = display;
    final memory = xcb.allocate(1, 4 + (name?.length ?? 0) + 1);
    final text = Pointer<Uint8>.fromAddress(memory.address + 4);
    if (name != null) {
      text.asTypedList(name.length).setAll(0, name.codeUnits);
    }
    final screen = memory.cast<Int32>();
    final connection = xcb.connect(name == null ? nullptr : text, screen);
    final number = screen.value;
    xcb.free(memory);
    if (xcb.broken(connection) != 0) {
      xcb.disconnect(connection);
      return false;
    }
    final ends = xcb.allocate(2, 4).cast<Int32>();
    // O_CLOEXEC: a program started by the app would keep it open.
    final piped = xcb.pipe(ends, 0x80000) == 0;
    final hearing = ends[0], pipe = ends[1];
    xcb.free(ends.cast());
    if (!piped) {
      xcb.disconnect(connection);
      return false;
    }
    _connection = connection;
    _pipe = pipe;
    _closeAtEnd.attach(this, Pointer.fromAddress(pipe), detach: this);
    final ours = _ours = xcb.allocate(256, 1).cast();
    final setup = xcb.setup(connection);
    final each = xcb.allocate(1, sizeOf<_Screens>()).cast<_Screens>();
    each.ref = xcb.screens(setup);
    for (var at = 0; at < number && each.ref.left > 1; at++) {
      xcb.nextScreen(each);
    }
    // The first field of xcb_screen_t.
    _root = each.ref.screen.value;
    xcb.free(each.cast());
    _readKeyboard();

    final answers = ReceivePort('caney keys');
    final ended = Completer<void>();
    // [mine]: whether the connection is still this isolate's to close.
    void over({required bool mine}) {
      if (ended.isCompleted) return;
      answers.close();
      hearer = null;
      _connection = nullptr;
      if (mine) xcb.disconnect(connection);
      _closePipe();
      xcb.close(hearing);
      _ours = nullptr;
      xcb.free(ours.cast());
      _had.clear();
      _held.clear();
      ended.complete();
      for (final wish in _wishes) {
        _host?.changed(wish.id, const AnywhereKey(AnywhereKeyState.notHere));
      }
    }

    answers.listen((message) {
      switch (message) {
        case (final int code, final int state):
          _pressed(code, state);
        case #up:
          if (_connection != nullptr) _letHeldGo();
        case #keyboard:
          _keyboardChanged();
        // The server is gone, and every key with it.
        case #broken:
          over(mine: true);
        // The isolate ended, and the connection with it.
        case null:
          over(mine: false);
      }
    });
    _ended = ended.future;
    try {
      hearer = await Isolate.spawn(
        _listen,
        (
          answers: answers.sendPort,
          connection: connection.address,
          pipe: hearing,
          ours: ours.address,
        ),
        onExit: answers.sendPort,
        debugName: 'caney keys',
      );
    } on Object {
      over(mine: true);
      return false;
    }
    return _connection != nullptr;
  }

  void _closePipe() {
    if (_pipe < 0) return;
    _closeAtEnd.detach(this);
    _xcb!.close(_pipe);
    _pipe = -1;
  }

  void _readKeyboard() {
    final xcb = _xcb!;
    final setup = xcb.setup(_connection);
    // min_keycode and max_keycode of xcb_setup_t.
    _first = setup[34];
    final count = setup[35] - _first + 1;
    final keys = xcb.keys(
      _connection,
      xcb.askKeys(_connection, _first, count),
      nullptr,
    );
    final modifiers = xcb.modifiers(
      _connection,
      xcb.askModifiers(_connection),
      nullptr,
    );
    if (keys != nullptr) {
      // Each reply is a head of 32 bytes, whose second byte is how many there are for each, and the values.
      _width = keys[1] == 0 ? 1 : keys[1];
      _keysyms = List.of(
        Pointer<Uint32>.fromAddress(keys.address + 32)
            .asTypedList(count * keys[1]),
      );
      xcb.free(keys.cast());
    }
    if (modifiers != nullptr) {
      final width = modifiers[1];
      int bitOf(List<int> keysyms, int otherwise) {
        // From Mod1 on; Shift, Lock and Control are where they are.
        for (var bit = 3; bit < 8; bit++) {
          for (var at = 0; at < width; at++) {
            final from = (modifiers[32 + bit * width + at] - _first) * _width;
            if (from < 0 || from + _width > _keysyms.length) continue;
            if (_keysyms.getRange(from, from + _width).any(keysyms.contains)) {
              return 1 << bit;
            }
          }
        }
        return otherwise;
      }

      // Alt, Super and Num Lock, left and right.
      _altBit = bitOf(const [0xFFE9, 0xFFEA], 8);
      _metaBit = bitOf(const [0xFFEB, 0xFFEC], 0x40);
      _numBit = bitOf(const [0xFF7F], 0);
      xcb.free(modifiers.cast());
    }
  }

  // Another layout may have them on other keys.
  void _keyboardChanged() {
    if (_connection == nullptr) return;
    _letHeldGo();
    _had.values.toList().forEach(_letGo);
    _had.clear();
    _readKeyboard();
    _settle().forEach((id, key) => _host?.changed(id, key));
  }

  void _pressed(int code, int state) {
    if (_connection == nullptr) return;
    _letHeldGo();
    final held = state & (_shiftBit | _controlBit | _altBit | _metaBit);
    for (final MapEntry(key: id, value: grab) in _had.entries) {
      if (grab.code == code && grab.modifiers == held) {
        _takeHeld(grab);
        return _host?.pressed(id);
      }
    }
  }

  @override
  Future<void> stop() async {
    _wishes = const [];
    // The other isolate closes it now.
    _connection = nullptr;
    _closePipe();
    await _ended;
    _ended = null;
  }
}

final class _Life implements Finalizable {}

/// Hears the connection until the pipe is closed, or the connection is. Its requests for keys are made by the app's own isolate, which xcb
/// allows.
void _listen(({SendPort answers, int connection, int pipe, int ours}) given) {
  final (:answers, connection: address, :pipe, ours: codes) = given;
  final xcb = _Xcb.open()!;
  final connection = _Ptr.fromAddress(address);
  final ours = Pointer<Uint8>.fromAddress(codes);
  // The server gives the keys back as the connection closes, also where a hot restart ends this isolate and the app's.
  final life = _Life();
  xcb.disconnectAtEnd.attach(life, connection, detach: life);
  final waits = xcb.allocate(2, sizeOf<_Waits>()).cast<_Waits>();
  // POLLIN; the other end's closing is told unasked.
  waits[0]
    ..file = xcb.file(connection)
    ..wanted = 1;
  waits[1].file = pipe;

  bool isDown(int code) {
    final reply = xcb.down(connection, xcb.askDown(connection), nullptr);
    if (reply == nullptr) return false;
    // A bit for each code, after a head of 8 bytes.
    final down = reply[8 + code ~/ 8] & 1 << code % 8 != 0;
    xcb.free(reply.cast());
    return down;
  }

  int? held;
  while (xcb.broken(connection) == 0 && waits[1].came == 0) {
    // Asked before the events are read, which may come with the answer.
    final before = held;
    final isUp = before != null && !isDown(before);
    for (
      var event = xcb.event(connection);
      event != nullptr;
      event = xcb.event(connection)
    ) {
      final kind = event[0] & 0x7F, code = event[1];
      final state = Pointer<Uint16>.fromAddress(event.address + 28).value;
      xcb.free(event.cast());
      if (kind == _mappingChanged) answers.send(#keyboard);
      if (kind != _press) continue;
      // The press gave this app the whole keyboard until the key is let go: what else is typed meanwhile is the program's in front.
      xcb
        ..ungrabKeyboard(connection, 0)
        ..flush(connection);
      if (ours[code] == 0) continue;
      // A key that is held is told as pressed again and again.
      if (code != held) answers.send((code, state));
      held = code;
    }
    if (isUp && held == before) {
      held = null;
      answers.send(#up);
    }
    xcb.poll(waits, 2, held == null ? _slice : _heldSlice);
  }
  xcb.disconnectAtEnd.detach(life);
  if (waits[1].came == 0) {
    // The app's isolate may be asking for keys over it now.
    answers.send(#broken);
  } else {
    xcb.disconnect(connection);
  }
  xcb.free(waits.cast());
}
