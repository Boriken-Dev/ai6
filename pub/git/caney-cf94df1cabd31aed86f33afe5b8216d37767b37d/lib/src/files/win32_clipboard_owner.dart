import 'clipboard_types.dart';
import 'win32_formats.dart';

/// The calls made on the clipboard's own thread: Win32's over `dart:ffi`, and stand-ins in tests. Blocks are global memory handles,
/// 0 for none.
abstract interface class ClipboardOwnerCalls {
  /// The number of the registered format [name].
  int named(String name);

  /// `OpenClipboard` for the thread's window, or for no window; false when another program holds it.
  bool open();

  /// `EmptyClipboard`: the clipboard is the thread's window's from here on.
  bool empty();

  /// `SetClipboardData`; the block 0 promises it. The clipboard owns a block it took.
  bool put(int format, int block);

  void close();

  /// A short wait before the clipboard is tried again.
  void wait();

  /// Frees a block the clipboard did not take.
  void free(int block);

  bool available(int format);

  /// The first 32 bits of the open clipboard's [format].
  int? firstWord(int format);

  /// Whether another window than this thread's has changed the clipboard since its number was [sequence].
  bool changedSince(int sequence);

  /// `GetClipboardSequenceNumber`: another one after each change.
  int get sequence;

  /// Whether what is on the clipboard was put there by the thread's own window.
  bool get owns;

  /// Whether what is on the clipboard was put there by this app.
  bool get isOwn;

  /// Whether this app holds the clipboard open.
  bool get openedByApp;
}

/// The formats a kind is pasted as, the best first.
List<int> formatsOf(ClipKind kind, int Function(String name) named) =>
    switch (kind) {
      ClipKind.text => const [13],
      ClipKind.html => [named(htmlFormat)],
      ClipKind.picture => [named(pngFormatName), 17, 8],
      ClipKind.files => const [15],
    };

/// Whether the contents of the clipboard ask to be left alone: a mark is there, or one that says whether they may be kept or sent on
/// says no. [open] and [close] go around reading the latter; a clipboard that does not open then counts as private.
bool privateOnWindows({
  required int Function(String name) named,
  required bool Function(int format) available,
  required int? Function(int format) firstWord,
  required bool Function() open,
  required void Function() close,
}) {
  if (available(named(excludeFromMonitors)) || available(named(viewerIgnore))) {
    return true;
  }
  final asked = [
    named(mayBeInHistory),
    named(mayBeUploaded),
  ].where(available).toList();
  if (asked.isEmpty) return false;
  if (!open()) return true;
  try {
    return asked.any((format) => firstWord(format) == 0);
  } finally {
    close();
  }
}

/// How long the program that pastes may still wait for the app. It asks for one format after another, with its window frozen, so the
/// requests that follow each other at once share one limit.
final class PastePatience {
  PastePatience(this.whole, {Duration Function()? now})
    : _now = now ?? _clock();

  static Duration Function() _clock() {
    final since = Stopwatch()..start();
    return () => since.elapsed;
  }

  /// The most one paste waits.
  final Duration whole;
  final Duration Function() _now;

  Duration _began = Duration.zero;
  Duration? _ended;
  int? _generation;

  // The requests that ended with no answer from the app.
  final _missed = <int>{};

  /// How long a request for contents of the write [generation] may wait: not at all while the app owes the answer to one that waited its
  /// time.
  Duration left(int generation) {
    if (generation != _generation) {
      _generation = generation;
      _missed.clear();
      _ended = null;
    }
    if (_missed.isNotEmpty) return Duration.zero;
    final now = _now(), ended = _ended;
    if (ended == null || now - ended > const Duration(seconds: 1)) _began = now;
    final left = whole - (now - _began);
    return left.isNegative ? Duration.zero : left;
  }

  /// The request [id] is over, [answered] by the app or not.
  void ended(int id, {required bool answered}) {
    _ended = _now();
    if (!answered) _missed.add(id);
  }

  /// The app has answered the request [id].
  void answered(int id) => _missed.remove(id);
}

/// What the window that owns the app's contents does with the clipboard.
final class ClipboardOwner {
  ClipboardOwner(
    this.calls, {
    required this.onNews,
    required this.fetch,
    required this.onLost,
  });

  final ClipboardOwnerCalls calls;

  /// Told of each change: null for the app's own.
  final void Function(ClipboardNews? news) onNews;

  /// The block of a format promised in the write [generation], waited for here; 0 when there is none, or it does not come in time.
  final int Function(int generation, int format) fetch;

  /// The contents of the write [generation] are off the clipboard.
  final void Function(int generation) onLost;

  static const _attempts = 10;

  int? _held;
  bool _writing = false;

  /// The clipboard's number while it holds the last write; null when somebody may have changed it before the number was read.
  int? number;

  bool _open() {
    for (var attempt = 0; attempt < _attempts; attempt++) {
      if (attempt > 0) calls.wait();
      if (calls.open()) return true;
    }
    return false;
  }

  /// Puts [formats] on the clipboard in place of what is there; false, with the blocks freed, when it does not open, or somebody has copied
  /// since its number was [since].
  bool write(
    int generation,
    List<(int format, int block)> formats, {
    required int since,
  }) {
    var open = _open();
    // Nobody else changes it while it is open.
    if (open && calls.changedSince(since)) {
      calls.close();
      open = false;
    }
    final left = {
      for (final (format, block) in formats)
        if (block != 0) format: block,
    };
    var any = false, emptied = false;
    if (open) {
      _writing = true;
      if (emptied = calls.empty()) {
        for (final (format, block) in formats) {
          // The answer to a promise is NULL whether it was taken or not.
          if (calls.put(format, block)) {
            left.remove(format);
            any = true;
          }
        }
      }
      calls.close();
      _writing = false;
    }
    left.values.forEach(calls.free);
    if (any) {
      _held = generation;
      final now = calls.sequence;
      number = calls.owns && calls.sequence == now ? now : null;
    } else if (emptied) {
      // What was there is gone all the same.
      final held = _held;
      _held = null;
      if (held != null) onLost(held);
    }
    return any;
  }

  /// Empties the clipboard while it holds the contents of the write [generation]: true once it does not hold them, whoever took them away,
  /// and false when it does not open.
  bool clear(int generation) {
    if (_held != generation) return true;
    if (!_open()) return false;
    // Nobody else changes it while it is open.
    if (_held != generation || !calls.owns) {
      calls.close();
      return true;
    }
    _writing = true;
    final emptied = calls.empty();
    calls.close();
    _writing = false;
    if (!emptied) return false;
    _held = null;
    onLost(generation);
    return true;
  }

  /// `WM_CLIPBOARDUPDATE`.
  void changed() {
    if (calls.isOwn) return onNews(null);
    onNews(
      ClipboardNews(
        kinds: {
          for (final kind in ClipKind.values)
            if (formatsOf(kind, calls.named).any(calls.available)) kind,
        },
        isPrivate: privateOnWindows(
          named: calls.named,
          available: calls.available,
          firstWord: calls.firstWord,
          // Who has just put it there may hold it a moment longer.
          open: _open,
          close: calls.close,
        ),
      ),
    );
  }

  /// `WM_RENDERFORMAT`: another program pastes [format] and waits, with the clipboard open.
  void render(int format) {
    final held = _held;
    // The app's own thread waits in its call, and could not fetch anything.
    if (held == null || calls.openedByApp) return;
    final block = fetch(held, format);
    if (block != 0 && !calls.put(format, block)) calls.free(block);
  }

  /// `WM_DESTROYCLIPBOARD`: somebody empties the clipboard.
  void emptied() {
    final held = _held;
    if (_writing || held == null) return;
    _held = null;
    onLost(held);
  }
}
