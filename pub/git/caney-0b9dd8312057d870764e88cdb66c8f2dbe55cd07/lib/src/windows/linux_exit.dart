import 'dart:ffi';

typedef _OnExit = Int Function(
  Pointer<NativeFunction<Void Function(Int, Pointer<Void>)>>,
  Pointer<Void>,
);

/// Has the process end as C's `exit` begins, before it takes the libraries down: Flutter's engine is still drawing then, and a process that
/// loses the graphics library under it ends by a signal. What comes before `exit` is as ever: the runner's `main` returns, GTK hands
/// over what was copied, and the exit code stays.
void leaveLibrariesUp() {
  final c = DynamicLibrary.process();
  if (!c.providesSymbol('on_exit')) return;
  // glibc calls it with the exit code first, and the one registered last before all others.
  c.lookupFunction<
    _OnExit,
    int Function(
      Pointer<NativeFunction<Void Function(Int, Pointer<Void>)>>,
      Pointer<Void>,
    )
  >('on_exit')(c.lookup('_exit'), nullptr);
  // `_exit` writes out nothing that waits in C's own streams, so the standard output keeps nothing from here on (_IONBF is 2), as the
  // standard error does not. Not `fflush(NULL)` or `fcloseall`: they wait for a thread that reads the standard input.
  c.lookupFunction<
    Int Function(Pointer<Void>, Pointer<Void>, Int, Size),
    int Function(Pointer<Void>, Pointer<Void>, int, int)
  >('setvbuf')(c.lookup<Pointer<Void>>('stdout').value, nullptr, 2, 0);
}
