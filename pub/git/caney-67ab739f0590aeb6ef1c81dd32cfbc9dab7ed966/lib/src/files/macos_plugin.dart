import 'dart:convert';
import 'dart:ffi';

import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';

import 'desktop_hub.dart';
import 'macos_clipboard.dart';
import 'macos_files.dart';

// caney's macOS plug-in (`macos/caney/Sources/caney/CaneyFiles.swift`) gives the addresses of its C functions over the
// `caney/files` channel, so nothing depends on a symbol the linker may strip. Its drop views call this isolate through one
// isolate-local callable on the main thread, where Flutter runs Dart; a NativeFinalizer tells the plug-in to forget it as the
// isolate ends (a hot restart), so no view calls code that is gone.

typedef _DragCallN = Int32 Function(
  Int64,
  Int32,
  Int64,
  Int64,
  Int32,
  Int32,
  Pointer<Uint8>,
  Int64,
);
typedef _StartN = Int64 Function(Pointer<NativeFunction<_DragCallN>>);
typedef _MainThreadN = Int32 Function();
typedef _AttachN = Int32 Function(Pointer<Void>, Int64, Int64);
typedef _DetachN = Void Function(Pointer<Void>, Int64);
typedef _ReadN = Pointer<Uint8> Function(Pointer<Uint8>, Int32, Pointer<Int64>);
typedef _ReadD = Pointer<Uint8> Function(Pointer<Uint8>, int, Pointer<Int64>);
typedef _ClipStateN = Int32 Function(Pointer<Uint8>, Int64, Pointer<Int64>);
typedef _ClipStateD = int Function(Pointer<Uint8>, int, Pointer<Int64>);
typedef _ClipReadN = Pointer<Uint8> Function(
  Pointer<Uint8>,
  Int32,
  Int64,
  Int32,
  Pointer<Int64>,
);
typedef _ClipReadD = Pointer<Uint8> Function(
  Pointer<Uint8>,
  int,
  int,
  int,
  Pointer<Int64>,
);
typedef _ClipWriteN = Int64 Function(
  Pointer<Uint8>,
  Pointer<Uint8>,
  Int64,
  Int32,
);
typedef _ClipWriteD = int Function(Pointer<Uint8>, Pointer<Uint8>, int, int);
typedef _PngN = Pointer<Uint8> Function(Pointer<Uint8>, Int64, Pointer<Int64>);
typedef _PngD = Pointer<Uint8> Function(Pointer<Uint8>, int, Pointer<Int64>);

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

// The engine's own export that Flutter's windowing uses: the NSWindow of a view. Absent in a test host or another embedder.
final Pointer<Void> Function(int engine, int view)? _windowOfView = () {
  try {
    return _process.lookupFunction<
      Pointer<Void> Function(Int64, Int64),
      Pointer<Void> Function(int, int)
    >('InternalFlutter_Window_GetHandle');
  } on ArgumentError {
    return null;
  }
}();

/// The `NSWindow` of the view [viewId], as an address, or 0 (no such view, or not a Flutter macOS app).
int macWindowOfView(int viewId) {
  final engine = PlatformDispatcher.instance.engineId;
  final find = _windowOfView;
  if (engine == null || find == null) return 0;
  return find(engine, viewId).address;
}

/// The drop system that gets the drop views' calls, in this isolate.
MacDropSystem? macDropReceiver;

int _onDrag(
  int key,
  int kind,
  int x,
  int y,
  int allowed,
  int carries,
  Pointer<Uint8> paths,
  int length,
) {
  final system = macDropReceiver;
  if (system == null) return dropEffectNone;
  try {
    return system.call(
      key,
      kind,
      x,
      y,
      allowed,
      carries,
      () => paths == nullptr
          ? const []
          : macPathsOf(Uint8List.fromList(paths.asTypedList(length))),
    );
  } catch (error, stack) {
    FlutterError.reportError(
      FlutterErrorDetails(
        exception: error,
        stack: stack,
        library: 'caney',
        context: ErrorDescription('while answering a drag of files'),
      ),
    );
    return dropEffectNone;
  }
}

/// The plug-in's calls over `dart:ffi`.
final class MacPluginCalls
    implements MacFilesCalls, MacClipboardCalls, Finalizable {
  MacPluginCalls({this.pasteboard = 'general'}) {
    if (pasteboard.isEmpty) throw ArgumentError.value(pasteboard, 'pasteboard');
  }

  /// The pasteboard read and written: `general` for the session's, else its own name. The plug-in takes no name for no pasteboard.
  final String pasteboard;

  /// Whether this process is a Flutter macOS app (the engine's export is there), where the plug-in is asked for.
  static bool get inApp => _windowOfView != null;

  Map<String, int>? _table;
  NativeCallable<_DragCallN>? _callable;
  late int Function() _mainThread;
  late int Function(Pointer<Void>, int, int) _attach;
  late void Function(Pointer<Void>, int) _detach;
  late _ReadD _read;
  late int _png;
  late _ClipStateD _clipState;
  late _ClipReadD _clipRead;
  late _ClipWriteD _clipWrite;
  Future<bool>? _loading;

  @override
  Future<bool> load() => _loading ??= _load();

  Future<bool> _load() async {
    final Map<Object?, Object?>? answer;
    try {
      answer = await const MethodChannel('caney/files')
          .invokeMethod<Map<Object?, Object?>>('functions');
    } on Object {
      debugPrint(
        'caney: files are not dropped or pasted: this app was built without caney\'s macOS plug-in.',
      );
      return false;
    }
    if (answer == null) return false;
    final table = {
      for (final MapEntry(:key, :value) in answer.entries)
        key! as String: value! as int,
    };
    _mainThread = Pointer<NativeFunction<_MainThreadN>>.fromAddress(
      table['mainThread']!,
    ).asFunction();
    _attach = Pointer<NativeFunction<_AttachN>>.fromAddress(table['attach']!)
        .asFunction();
    _detach = Pointer<NativeFunction<_DetachN>>.fromAddress(table['detach']!)
        .asFunction();
    _read = Pointer<NativeFunction<_ReadN>>.fromAddress(table['read']!)
        .asFunction();
    _png = table['png']!;
    _clipState = Pointer<NativeFunction<_ClipStateN>>.fromAddress(
      table['clipState']!,
    ).asFunction();
    _clipRead = Pointer<NativeFunction<_ClipReadN>>.fromAddress(
      table['clipRead']!,
    ).asFunction();
    _clipWrite = Pointer<NativeFunction<_ClipWriteN>>.fromAddress(
      table['clipWrite']!,
    ).asFunction();
    if (_mainThread() != 0) {
      final callable = NativeCallable<_DragCallN>.isolateLocal(
        _onDrag,
        exceptionalReturn: dropEffectNone,
      );
      _callable = callable;
      final token =
          Pointer<NativeFunction<_StartN>>.fromAddress(table['start']!)
              .asFunction<int Function(Pointer<NativeFunction<_DragCallN>>)>()(
            callable.nativeFunction,
          );
      // The token stops this isolate's call alone, should the finalizer run after the next isolate's start.
      NativeFinalizer(
        Pointer<NativeFinalizerFunction>.fromAddress(table['stop']!),
      ).attach(this, Pointer.fromAddress(token));
    }
    _table = table;
    return true;
  }

  @override
  bool get ready => _table != null;

  @override
  bool get onMainThread => _callable != null;

  @override
  int windowOf(int viewId) => macWindowOfView(viewId);

  @override
  int attach(int window, int viewId, int key) =>
      _attach(Pointer.fromAddress(window), viewId, key);

  @override
  void detach(int window, int viewId) =>
      _detach(Pointer.fromAddress(window), viewId);

  // Calls [call] with the pasteboard's name and a place for a number.
  T _named<T>(T Function(Pointer<Uint8> name, Pointer<Int64> number) call) {
    final bytes = utf8.encode(pasteboard);
    final name = _malloc(bytes.length + 1)
      ..asTypedList(bytes.length + 1).setAll(0, [...bytes, 0]);
    final number = _malloc(8).cast<Int64>();
    try {
      return call(name, number);
    } finally {
      _free(number.cast());
      _free(name);
    }
  }

  static Uint8List? _taken(Pointer<Uint8> buffer, Pointer<Int64> length) {
    if (buffer == nullptr) return null;
    final bytes = Uint8List.fromList(buffer.asTypedList(length.value));
    _free(buffer);
    return bytes;
  }

  @override
  MacPasteboardContents read({required bool withText}) => switch (_named(
    (name, length) => _taken(_read(name, withText ? 1 : 0, length), length),
  )) {
    final bytes? => macContentsOf(bytes),
    null => (
      kind: macPasteNothing,
      hasText: false,
      text: '',
      payload: Uint8List(0),
    ),
  };

  @override
  ({int count, int? kinds}) state(int last) => _named((name, count) {
    final kinds = _clipState(name, last, count);
    return (count: count.value, kinds: kinds < 0 ? null : kinds);
  });

  @override
  Uint8List? readParts({
    required int kinds,
    required int maxBytes,
    required bool alsoPrivate,
  }) => _named(
    (name, length) => _taken(
      _clipRead(name, kinds, maxBytes, alsoPrivate ? 1 : 0, length),
      length,
    ),
  );

  @override
  int writeParts(Uint8List parts, {required bool isPrivate}) =>
      _named((name, _) {
        final bytes = _malloc(parts.isEmpty ? 1 : parts.length)
          ..asTypedList(parts.length).setAll(0, parts);
        try {
          return _clipWrite(name, bytes, parts.length, isPrivate ? 1 : 0);
        } finally {
          _free(bytes);
        }
      });

  @override
  Uint8List? Function(Uint8List tiff) get pngOfTiff {
    final address = _png;
    return (tiff) => _pngOf(address, tiff);
  }
}

Uint8List? _pngOf(int address, Uint8List tiff) {
  final convert = Pointer<NativeFunction<_PngN>>.fromAddress(address)
      .asFunction<_PngD>();
  final input = _malloc(tiff.isEmpty ? 1 : tiff.length)
    ..asTypedList(tiff.length).setAll(0, tiff);
  final length = _malloc(8).cast<Int64>();
  try {
    final png = convert(input, tiff.length, length);
    if (png == nullptr) return null;
    final bytes = Uint8List.fromList(png.asTypedList(length.value));
    _free(png);
    return bytes;
  } finally {
    _free(input);
    _free(length.cast());
  }
}

/// What the plug-in's `read` wrote: the kind, whether there is text, the text's length (4 bytes, little-endian), the text in
/// UTF-8, then the payload.
MacPasteboardContents macContentsOf(Uint8List bytes) {
  final data = ByteData.sublistView(bytes);
  final textLength = data.getUint32(2, Endian.little);
  return (
    kind: bytes[0],
    hasText: bytes[1] != 0,
    text: utf8.decode(Uint8List.sublistView(bytes, 6, 6 + textLength)),
    payload: Uint8List.fromList(Uint8List.sublistView(bytes, 6 + textLength)),
  );
}
