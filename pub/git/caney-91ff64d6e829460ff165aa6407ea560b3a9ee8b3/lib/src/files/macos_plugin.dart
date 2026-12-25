import 'dart:convert';
import 'dart:ffi';

import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';

import 'desktop_hub.dart';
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
final class MacPluginCalls implements MacFilesCalls, Finalizable {
  MacPluginCalls({this.pasteboard});

  /// The pasteboard read by a paste: its name, or null for the general pasteboard.
  final String? pasteboard;

  /// Whether this process is a Flutter macOS app (the engine's export is there), where the plug-in is asked for.
  static bool get inApp => _windowOfView != null;

  Map<String, int>? _table;
  NativeCallable<_DragCallN>? _callable;
  late int Function() _mainThread;
  late int Function(Pointer<Void>, int, int) _attach;
  late void Function(Pointer<Void>, int) _detach;
  late _ReadD _read;
  late int _png;
  Future<bool>? _loading;

  /// Asks the plug-in for its functions; false when the app was built without it.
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

  @override
  MacPasteboardContents read({required bool withText}) {
    final name = pasteboard;
    final nameBytes = name == null ? null : utf8.encode(name);
    final namePointer = nameBytes == null
        ? nullptr
        : (_malloc(nameBytes.length + 1)
            ..asTypedList(nameBytes.length + 1).setAll(0, [...nameBytes, 0]));
    final length = _malloc(8).cast<Int64>();
    try {
      final buffer = _read(namePointer, withText ? 1 : 0, length);
      if (buffer == nullptr) {
        return (
          kind: macPasteNothing,
          hasText: false,
          text: '',
          payload: Uint8List(0),
        );
      }
      try {
        return macContentsOf(buffer.asTypedList(length.value));
      } finally {
        _free(buffer);
      }
    } finally {
      _free(length.cast());
      if (namePointer != nullptr) _free(namePointer);
    }
  }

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
