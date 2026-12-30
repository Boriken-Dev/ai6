import 'dart:convert';
import 'dart:ffi';
import 'dart:ui' show Display, Rect;

import '../files/macos_plugin.dart' show macWindowOfView;
import 'place_fit.dart';
import 'place_system.dart';

// AppKit through the Objective-C runtime. Rectangles are read through key-value coding (an NSValue), which answers the
// same way on every processor, where a message that returns one does not.

typedef _Id = Pointer<Void>;

final class _NSRect extends Struct {
  @Double()
  external double x;
  @Double()
  external double y;
  @Double()
  external double width;
  @Double()
  external double height;
}

final _process = DynamicLibrary.process();
final _malloc = _process
    .lookupFunction<
      Pointer<Uint8> Function(IntPtr),
      Pointer<Uint8> Function(int)
    >('malloc');
final _free = _process
    .lookupFunction<
      Void Function(Pointer<Uint8>),
      void Function(Pointer<Uint8>)
    >('free');

final _class = _process
    .lookupFunction<_Id Function(Pointer<Uint8>), _Id Function(Pointer<Uint8>)>(
      'objc_getClass',
    );
final _selector = _process
    .lookupFunction<_Id Function(Pointer<Uint8>), _Id Function(Pointer<Uint8>)>(
      'sel_registerName',
    );

// objc_msgSend, once for each shape of message.
final _send = _process
    .lookup<NativeFunction<_Id Function(_Id, _Id)>>('objc_msgSend')
    .asFunction<_Id Function(_Id, _Id)>();
final _sendWith = _process
    .lookup<NativeFunction<_Id Function(_Id, _Id, _Id)>>('objc_msgSend')
    .asFunction<_Id Function(_Id, _Id, _Id)>();
final _sendText = _process
    .lookup<NativeFunction<_Id Function(_Id, _Id, Pointer<Uint8>)>>(
      'objc_msgSend',
    )
    .asFunction<_Id Function(_Id, _Id, Pointer<Uint8>)>();
final _sendAt = _process
    .lookup<NativeFunction<_Id Function(_Id, _Id, IntPtr)>>('objc_msgSend')
    .asFunction<_Id Function(_Id, _Id, int)>();
final _number = _process
    .lookup<NativeFunction<IntPtr Function(_Id, _Id)>>('objc_msgSend')
    .asFunction<int Function(_Id, _Id)>();
final _boolean = _process
    .lookup<NativeFunction<Uint8 Function(_Id, _Id)>>('objc_msgSend')
    .asFunction<int Function(_Id, _Id)>();
final _getValue = _process
    .lookup<NativeFunction<Void Function(_Id, _Id, Pointer<_NSRect>, IntPtr)>>(
      'objc_msgSend',
    )
    .asFunction<void Function(_Id, _Id, Pointer<_NSRect>, int)>();
final _setFrame = _process
    .lookup<NativeFunction<Void Function(_Id, _Id, _NSRect, Uint8)>>(
      'objc_msgSend',
    )
    .asFunction<void Function(_Id, _Id, _NSRect, int)>();

T _withText<T>(String text, T Function(Pointer<Uint8> text) use) {
  final bytes = utf8.encode(text);
  final memory = _malloc(bytes.length + 1)
    ..asTypedList(bytes.length + 1).setAll(0, [...bytes, 0]);
  try {
    return use(memory);
  } finally {
    _free(memory);
  }
}

final _selectors = <String, _Id>{};
_Id _sel(String name) =>
    _selectors[name] ??= _withText(name, (text) => _selector(text));

_Id _classNamed(String name) => _withText(name, (text) => _class(text));

_Id _string(String value) => _withText(
  value,
  (text) =>
      _sendText(_classNamed('NSString'), _sel('stringWithUTF8String:'), text),
);

// The rectangle under [key] of [object], as AppKit has it: the origin at the bottom left of the main screen.
Rect _rectOf(_Id object, String key) {
  final value = _sendWith(object, _sel('valueForKey:'), _string(key));
  final memory = _malloc(sizeOf<_NSRect>()).cast<_NSRect>();
  try {
    _getValue(value, _sel('getValue:size:'), memory, sizeOf<_NSRect>());
    final rect = memory.ref;
    return Rect.fromLTWH(rect.x, rect.y, rect.width, rect.height);
  } finally {
    _free(memory.cast());
  }
}

/// macOS' places, in AppKit's points with the origin turned to the top left of the main screen.
final class MacPlaces implements PlaceSystem {
  /// Whether AppKit may be asked: it is there, and Dart runs on its thread.
  static bool get usable {
    final thread = _classNamed('NSThread');
    return thread != nullptr && _boolean(thread, _sel('isMainThread')) != 0;
  }

  @override
  bool get showsPlain => false;

  _Id? _window(int view) {
    final address = macWindowOfView(view);
    return address == 0 ? null : Pointer.fromAddress(address);
  }

  // The main screen is the first.
  List<_Id> get _screens {
    final screens = _send(_classNamed('NSScreen'), _sel('screens'));
    return [
      for (var i = 0; i < _number(screens, _sel('count')); i++)
        _sendAt(screens, _sel('objectAtIndex:'), i),
    ];
  }

  // Turns a rectangle of AppKit's into one measured down from the top of the main screen, and back.
  Rect _turned(Rect rect, double height) => Rect.fromLTWH(
    rect.left,
    height - rect.top - rect.height,
    rect.width,
    rect.height,
  );

  double? get _mainHeight {
    final screens = _screens;
    return screens.isEmpty ? null : _rectOf(screens.first, 'frame').height;
  }

  @override
  WorkArea? frameOf(int view) {
    final window = _window(view);
    final height = _mainHeight;
    if (window == null || height == null) return null;
    return (area: _turned(_rectOf(window, 'frame'), height), scale: 1);
  }

  @override
  void place(int view, Rect frame) {
    final window = _window(view);
    final height = _mainHeight;
    if (window == null || height == null) return;
    final turned = _turned(frame, height);
    final memory = _malloc(sizeOf<_NSRect>()).cast<_NSRect>();
    try {
      memory.ref
        ..x = turned.left
        ..y = turned.top
        ..width = turned.width
        ..height = turned.height;
      _setFrame(window, _sel('setFrame:display:'), memory.ref, 1);
    } finally {
      _free(memory.cast());
    }
  }

  @override
  List<WorkArea> get areas {
    final height = _mainHeight;
    if (height == null) return const [];
    return [
      for (final screen in _screens)
        (area: _turned(_rectOf(screen, 'visibleFrame'), height), scale: 1.0),
    ];
  }

  // The engine names a display by its NSScreenNumber.
  @override
  WorkArea? areaOf(Display display) {
    final height = _mainHeight;
    if (height == null) return null;
    final key = _string('NSScreenNumber');
    for (final screen in _screens) {
      final description = _send(screen, _sel('deviceDescription'));
      final number = _sendWith(description, _sel('objectForKey:'), key);
      if (_number(number, _sel('unsignedIntegerValue')) == display.id) {
        return (
          area: _turned(_rectOf(screen, 'visibleFrame'), height),
          scale: 1,
        );
      }
    }
    return null;
  }

  @override
  bool isActive(int view) {
    final window = _window(view);
    return window != null && _boolean(window, _sel('isKeyWindow')) != 0;
  }

  @override
  bool shown(int view) {
    final window = _window(view);
    return window != null && _boolean(window, _sel('isVisible')) != 0;
  }
}
