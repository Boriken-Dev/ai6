import 'dart:convert';
import 'dart:ffi';

import 'package:flutter/foundation.dart';

import 'keep_awake_system.dart';

/// The calls of a power assertion.
abstract interface class AssertionCalls {
  /// `IOPMAssertionCreateWithName` of `PreventUserIdleDisplaySleep` named [why]; null when refused.
  int? create(String why);

  /// `IOPMAssertionRelease`.
  void release(int assertion);
}

/// One power assertion for each hold, which `pmset -g assertions` shows with its reason.
final class MacAwake implements AwakeSystem {
  MacAwake([AssertionCalls? calls]) : _calls = calls ?? IOKitCalls();

  final AssertionCalls _calls;

  @override
  bool get available => true;

  @override
  AwakeGrip grip(String why, ValueChanged<bool> tell) {
    // `IOPMLib.h`: a name may be no longer than 128 characters.
    final assertion = _calls.create(cutTo(why, 128));
    if (assertion == null) return const NoAwake();
    tell(true);
    return _Assertion(_calls, assertion);
  }
}

final class _Assertion implements AwakeGrip {
  _Assertion(this._calls, this._assertion);

  final AssertionCalls _calls;
  final int _assertion;

  @override
  void release() => _calls.release(_assertion);
}

final _foundation = DynamicLibrary.open(
  '/System/Library/Frameworks/CoreFoundation.framework/CoreFoundation',
);
final _iokit = DynamicLibrary.open(
  '/System/Library/Frameworks/IOKit.framework/IOKit',
);
final _allocate = DynamicLibrary.process()
    .lookupFunction<
      Pointer<Uint8> Function(IntPtr),
      Pointer<Uint8> Function(int)
    >('malloc');
final _free = DynamicLibrary.process()
    .lookupFunction<
      Void Function(Pointer<Uint8>),
      void Function(Pointer<Uint8>)
    >('free');
final _string = _foundation
    .lookupFunction<
      Pointer<Void> Function(
        Pointer<Void>,
        Pointer<Uint8>,
        IntPtr,
        Uint32,
        Uint8,
      ),
      Pointer<Void> Function(Pointer<Void>, Pointer<Uint8>, int, int, int)
    >('CFStringCreateWithBytes');
final _releaseString = _foundation
    .lookupFunction<Void Function(Pointer<Void>), void Function(Pointer<Void>)>(
      'CFRelease',
    );
final _createAssertion = _iokit
    .lookupFunction<
      Int32 Function(Pointer<Void>, Uint32, Pointer<Void>, Pointer<Uint32>),
      int Function(Pointer<Void>, int, Pointer<Void>, Pointer<Uint32>)
    >('IOPMAssertionCreateWithName');
final _releaseAssertion = _iokit
    .lookupFunction<Int32 Function(Uint32), int Function(int)>(
      'IOPMAssertionRelease',
    );

/// The calls of IOKit.
final class IOKitCalls implements AssertionCalls {
  /// A `CFString` of [text], to be let go by `CFRelease`.
  Pointer<Void> _text(String text) {
    final bytes = utf8.encode(text);
    final buffer = _allocate(bytes.length + 1);
    buffer.asTypedList(bytes.length).setAll(0, bytes);
    // kCFStringEncodingUTF8.
    final made = _string(nullptr, buffer, bytes.length, 0x08000100, 0);
    _free(buffer);
    return made;
  }

  @override
  int? create(String why) {
    final type = _text('PreventUserIdleDisplaySleep');
    final name = _text(why);
    final out = _allocate(sizeOf<Uint32>()).cast<Uint32>();
    try {
      if (type == nullptr || name == nullptr) return null;
      // kIOPMAssertionLevelOn, and kIOReturnSuccess.
      return _createAssertion(type, 255, name, out) == 0 ? out.value : null;
    } finally {
      _free(out.cast());
      if (type != nullptr) _releaseString(type);
      if (name != nullptr) _releaseString(name);
    }
  }

  @override
  void release(int assertion) => _releaseAssertion(assertion);
}
