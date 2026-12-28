import 'dart:ffi';

final _kernel32 = DynamicLibrary.open('kernel32.dll');
final _allocate = _kernel32
    .lookupFunction<
      Pointer<Void> Function(Uint32, UintPtr),
      Pointer<Void> Function(int, int)
    >('GlobalAlloc');
final _free = _kernel32
    .lookupFunction<
      Pointer<Void> Function(Pointer<Void>),
      Pointer<Void> Function(Pointer<Void>)
    >('GlobalFree');

/// [use] with that many bytes, all zero, which are gone after it.
T withFixed<T>(int bytes, T Function(Pointer<Void> memory) use) {
  // GPTR: fixed, and zero.
  final memory = _allocate(0x40, bytes);
  if (memory == nullptr) throw StateError('Out of memory.');
  try {
    return use(memory);
  } finally {
    _free(memory);
  }
}

/// [use] with [text] as Windows takes one: UTF-16 with a null at its end.
T withText<T>(String text, T Function(Pointer<Uint16> text) use) =>
    withFixed((text.length + 1) * 2, (memory) {
      memory.cast<Uint16>().asTypedList(text.length).setAll(0, text.codeUnits);
      return use(memory.cast());
    });
