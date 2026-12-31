import 'dart:async';
import 'dart:convert';
import 'dart:math' as math;
import 'dart:ui'
    show AppExitResponse, Display, Offset, PlatformDispatcher, Size;

import 'package:flutter/foundation.dart';
import 'package:flutter/widgets.dart'
    show WidgetsBinding, WidgetsBindingObserver;

import '../shell/layout.dart' show LayoutStore, SyncLayoutStore;
import 'app_life.dart';
import 'app_windows.dart';
import 'place_fit.dart';
import 'place_system.dart';
import 'placing.dart';

export 'placing.dart' show placeSystemForTesting;

part 'kept_window.dart';
part 'open_list.dart';

/// Remembers how large the app's windows were, where they were and whether they were maximised, in [store].
///
/// Give one to `WindowsHost.run` or `WindowsHost.wrap`. The main window made in Dart has a place of its own, and the windows
/// `AppWindows.open` opens have one for each `WindowRequest.kind`. Another window of a kind that is open already opens in the size alone.
///
/// With `rememberOpen` it also keeps which windows are open, so that the app can open them again the next time: [lastOpen].
///
/// The size asked for stands until a person, or the app, changes the window. A place on a display that is not there now opens on the nearest
/// one, and is kept for when that display is back. Where a system does not tell a window's place (Wayland, a browser) the rest is kept.
final class WindowPlaces {
  /// [onError] is told of a store that failed; nothing here throws it. With [rememberOpen], the kind, the title, the
  /// `WindowRequest.args`, the size and the place of each open window are written to [store] too: put nothing secret in them.
  /// Without it, what a store holds of open windows is forgotten as it is read.
  WindowPlaces(
    LayoutStore store, {
    bool rememberOpen = false,
    void Function(Object error, StackTrace stack)? onError,
  }) : _keeper = PlaceKeeper(
         store,
         rememberOpen: rememberOpen,
         onError: onError,
       );

  final PlaceKeeper _keeper;

  /// Reads what was kept. A `SyncLayoutStore` was read already. With another store, wait for this before the first window is made:
  /// one that opens before it has its own size and place.
  Future<void> load() => _keeper.load();

  /// Whether the open windows are kept for [lastOpen], as a setting of the person's may say. Turned off, what was kept of
  /// them is forgotten at once, in the store too, and the sizes and places of the kinds stay; turned on, the windows open now
  /// are kept.
  bool get rememberOpen => _keeper._rememberOpen;
  set rememberOpen(bool value) => _keeper._remember(value);

  /// The windows open as the app last ran that have not been opened again, oldest first. One the person or the app closed is
  /// not among them; those that went with the app are, an app's that was killed too. Empty without `rememberOpen`, and until
  /// a store that is not a `SyncLayoutStore` has been read.
  List<LastWindow> get lastOpen => _keeper._offered;

  /// Opens the windows of [lastOpen] in [windows], each as [request] says, at the size and place it was left in, maximised if
  /// it was. A window [request] answers null for is dropped. Returns those that could not be opened, which stay in
  /// [lastOpen]; `windows.lastRefusal` is that of the last one tried, so null where that one opened, whatever was refused
  /// before. In a browser call it from a click, with nothing awaited before it: a browser that lets one window open for a
  /// click gives the others back.
  List<LastWindow> openAgain(
    AppWindows windows,
    WindowRequest? Function(LastWindow window) request,
  ) => _keeper._openAgain(windows, request);

  /// Empties [lastOpen], for an app that offered its windows and was told no.
  void forgetLastOpen() => _keeper._forgetLast();
}

/// The keeper of [places].
PlaceKeeper keeperOf(WindowPlaces places) => places._keeper;

typedef _Kept = ({Size size, Offset? at, bool maximized});

/// The smallest a remembered window opens, and the largest number read from a store.
const _least = Size(160, 100), _most = 1 << 16;

Size _atLeast(Size size) => Size(
  math.max(_least.width, size.width),
  math.max(_least.height, size.height),
);

/// The greatest width and height of the displays, in logical pixels.
@visibleForTesting
Size? largestDisplay([Iterable<Display>? displays]) {
  Size? most;
  for (final display in displays ?? PlatformDispatcher.instance.displays) {
    // On Linux the engine passes on what GDK says, which is logical already.
    final size = !kIsWeb && defaultTargetPlatform == TargetPlatform.linux
        ? display.size
        : display.size / display.devicePixelRatio;
    if (size.isEmpty) continue;
    most = Size(
      math.max(most?.width ?? 0, size.width),
      math.max(most?.height ?? 0, size.height),
    );
  }
  return most;
}

/// How long a window has been left alone when its place is read and kept.
const placesQuiet = Duration(milliseconds: 500);

/// How many kinds of windows are remembered: the ones used last.
const mostKinds = 64;

/// How many open windows are remembered: the newest.
const mostOpen = 32;

/// Keeps the places; the seam gives it the windows.
final class PlaceKeeper with WidgetsBindingObserver {
  PlaceKeeper(
    this._store, {
    this._rememberOpen = false,
    this.onError,
    PlaceSystem? system,
    this._largest = largestDisplay,
  }) : _given = system {
    final store = _store;
    if (store is! SyncLayoutStore) return;
    try {
      _take(store.readNow());
    } on Object catch (error, stack) {
      onError?.call(error, stack);
    }
  }

  final LayoutStore _store;
  bool _rememberOpen;

  // The text the store gave, or took, last.
  String? _stored;

  // The open windows were forgotten once: none that was read later is offered.
  bool _forgot = false;
  final void Function(Object error, StackTrace stack)? onError;
  final PlaceSystem? _given;
  final Size? Function() _largest;
  late final PlaceSystem? _system = _given ?? placeSystem();

  // By kind, the one used last at the end; null is the main window.
  final _kept = <String?, _Kept>{};

  // The windows whose places are followed now.
  final _open = <KeptWindow>[];

  // The open list, oldest first. Those open are in it whether or not it is kept.
  final _list = <OpenNote>[];

  // Opened while the store was still being read: none of them is one to offer, closed since or not.
  final _early = <(String, Map<String, String>)>[];

  // The one of last time being opened, until whoever makes its window takes it.
  LastWindow? _again;
  Timer? _noting;

  // Whose windows are kept here. [_done]: the last one went, and nothing more is written.
  int _owners = 0;
  bool _read = false, _dirty = false, _watching = false, _done = false;
  Future<void>? _loading, _writing;

  Future<void> load() => _read
      ? Future.value()
      : _loading ??= _load().whenComplete(() => _loading = null);

  Future<void> _load() async {
    try {
      _take(await _store.read());
    } on Object catch (error, stack) {
      onError?.call(error, stack);
    }
  }

  // What was kept while the text was still being read is newer.
  void _take(String? text) {
    _stored = text;
    final json = _object(text);
    final newer = {..._kept};
    _kept
      ..clear()
      ..addAll(_decode(json))
      ..addAll(newer);
    _trim();
    _read = true;
    if (_rememberOpen && !_forgot) {
      _list.insertAll(0, [
        for (final last in _decodeOpen(json)) OpenNote._offered(this, last),
      ]);
      for (final (kind, args) in _early) {
        _offerNoMore(kind, args);
      }
    }
    _early.clear();
    // Not remembered any more: what was is not left in the store. Later, for a store read before the app has started.
    if (!_rememberOpen && json?['open'] != null) scheduleMicrotask(_writeNow);
  }

  /// The windows of one owner are kept here from now.
  void join() {
    _owners++;
    _done = false;
    // What a write before there were windows left is written at the app's end.
    if (_dirty || _writing != null) _watch();
  }

  /// An owner went, and its windows with it. After the last, what is not written is written, once more if that fails, and
  /// nothing after, nor anything over what another has written to the store since.
  void leave() {
    if (--_owners > 0) return;
    // A close a browser may have made itself is not left as open.
    for (final note in [..._list]) {
      if (note._forgetting != null) note.forget();
    }
    if (!_dirty && _writing == null) return _stop();
    _watch();
    unawaited(
      _flush().whenComplete(() {
        if (_owners <= 0) _stop();
      }),
    );
  }

  void _stop() {
    _done = true;
    _dirty = false;
    _noting?.cancel();
    _noting = null;
    _unwatch();
  }

  /// The size a window of [kind] is made in: that of [again], else the one kept, no larger than the largest display.
  Size sizeFor(String? kind, Size asked, {LastWindow? again}) {
    final kept = again?._place?.size ?? _kept[kind]?.size;
    if (kept == null) return asked;
    final most = _largest();
    return _atLeast(
      most == null
          ? kept
          : Size(
              math.min(kept.width, most.width),
              math.min(kept.height, most.height),
            ),
    );
  }

  /// Puts [window], just made in the size of [sizeFor], at [asked] or else where it was, and keeps where it goes, in [note] too.
  KeptWindow add(
    String? kind,
    PlacedWindow window, {
    Spot? asked,
    LastWindow? again,
    OpenNote? note,
  }) {
    _watch();
    final kept = _kept[kind];
    final first = !_open.any((it) => it.kind == kind);
    final added = KeptWindow._(
      this,
      kind,
      window,
      kept,
      note,
      first: first,
      again: again,
    );
    _open.add(added);
    final last = again?._place;
    if (kept != null || asked != null || last != null) {
      added._restore(kept, asked, last);
    }
    added._begin();
    return added;
  }

  void _watch() {
    if (_watching) return;
    _watching = true;
    WidgetsBinding.instance.addObserver(this);
    appLife.placesKept.add(settle);
  }

  void _unwatch() {
    if (!_watching) return;
    _watching = false;
    WidgetsBinding.instance.removeObserver(this);
    appLife.placesKept.remove(settle);
  }

  // The app's end has nothing to wait for here: no window to look at, and nothing that waits to be written.
  void _rest() {
    if (_open.isEmpty && !_dirty && _writing == null) _unwatch();
  }

  /// The window that [_openAgain] is opening, for the one who makes it; once.
  LastWindow? takeAgain() {
    final again = _again;
    _again = null;
    return again;
  }

  /// Keeps that a window of [request] is open, until [OpenNote.forget]. [again] is the one of last time it opens again.
  OpenNote note(
    WindowRequest request,
    String title, {
    required bool tab,
    LastWindow? again,
  }) {
    if (again == null) {
      if (!_read) _early.add((request.kind, {...request.args}));
      _offerNoMore(request.kind, request.args);
    }
    var note = again == null ? null : _noteOf(again);
    if (note == null) _list.add(note = OpenNote._(this));
    note
      ..kind = request.kind
      ..args = {...request.args}
      .._tab = tab
      .._title = title
      .._place = again?._place
      .._stand = _Stand.open;
    _listed();
    return note;
  }

  List<LastWindow> get _offered => List.unmodifiable([
    for (final note in _list)
      if (note._stand == _Stand.offered) note._last!,
  ]);

  OpenNote? _noteOf(LastWindow last) {
    for (final note in _list) {
      if (identical(note._last, last)) return note;
    }
    return null;
  }

  // One the app has opened itself is not one to open again.
  void _offerNoMore(String kind, Map<String, String> args) {
    final found = _list.indexWhere(
      (it) =>
          it._stand == _Stand.offered &&
          it.kind == kind &&
          mapEquals(it.args, args),
    );
    if (found >= 0) _list.removeAt(found);
  }

  List<LastWindow> _openAgain(
    AppWindows windows,
    WindowRequest? Function(LastWindow window) request,
  ) {
    final refused = <LastWindow>[];
    bool offered(LastWindow it) => _noteOf(it)?._stand == _Stand.offered;
    for (final last in _offered) {
      if (!offered(last)) continue;
      final asked = request(last);
      // [request] may have opened it itself, or asked for them all again.
      if (!offered(last)) continue;
      if (asked == null) {
        opened(last);
        continue;
      }
      // Taken before it is made: a frame drawn as it is may ask again.
      _noteOf(last)!._stand = _Stand.making;
      _again = last;
      AppWindowHandle? window;
      var untaken = false;
      try {
        window = windows.open(asked);
      } finally {
        // Still here: who opened it knows nothing of the windows of last time.
        untaken = identical(_again, last);
        _again = null;
        if (window == null) giveBack(last);
      }
      if (window == null) {
        refused.add(last);
      } else if (untaken) {
        opened(last);
      }
    }
    return refused;
  }

  /// [last] has its window, or is to have none: it is not offered again.
  void opened(LastWindow last) {
    final note = _noteOf(last);
    if (note == null) return;
    _list.remove(note);
    // One with its window is now the newest of those open.
    if (note._stand == _Stand.open) _list.add(note.._last = null);
    _listed();
  }

  /// The window of [last] could not be made: it is offered still.
  void giveBack(LastWindow last) => _noteOf(last)?._offer(last);

  void _forgetLast() {
    if (!_list.any((it) => it._last != null)) return;
    _dropLast();
    _writeNow();
  }

  // None of last time is offered, or being opened again, from now.
  void _dropLast() {
    _list.removeWhere((it) => it._stand != _Stand.open);
    for (final note in _list) {
      note._last = null;
    }
  }

  void _remember(bool value) {
    if (value == _rememberOpen) return;
    _rememberOpen = value;
    if (!value) {
      _forgot = true;
      _dropLast();
    }
    _writeNow();
  }

  // The open list changed: the store hears of it where the list is kept.
  void _listed() {
    if (_rememberOpen) _writeNow();
  }

  void _writeNow() {
    _dirty = true;
    if (_owners > 0) _watch();
    unawaited(_write().whenComplete(_rest));
  }

  // A title may change many times a second.
  void _writeSoon() {
    _dirty = true;
    if (_owners > 0) _watch();
    _noting ??= Timer(placesQuiet, () {
      _noting = null;
      unawaited(_write().whenComplete(_rest));
    });
  }

  void _keep(String? kind, _Kept now) {
    if (_kept[kind] == now) return;
    _kept
      ..remove(kind)
      ..[kind] = now;
    _trim();
    _dirty = true;
  }

  // The kinds used last are those kept.
  void _trim() {
    final kinds = _kept.keys.nonNulls.toList();
    for (var at = 0; at < kinds.length - mostKinds; at++) {
      _kept.remove(kinds[at]);
    }
  }

  void _removed(KeptWindow window) {
    _open.remove(window);
    // An end of the app that comes before this is written has to wait for it, with no window left as well.
    unawaited(_write().whenComplete(_rest));
  }

  /// Keeps every window as it is now, and completes when that is written or the store failed.
  Future<void> settle() async {
    // An owner that went is waited for once: a write that never ends holds up no later end.
    if (_owners <= 0) _unwatch();
    for (final window in _open) {
      window._look();
    }
    await _flush();
  }

  // A write that was under way and failed is tried once more: nothing may come after.
  Future<void> _flush() async {
    await _write();
    if (_dirty && _read) await _write();
  }

  // One write at a time, and the last holds the latest, whatever waited to be written.
  Future<void> _write() {
    _noting?.cancel();
    _noting = null;
    return _writing ??
        (_dirty && !_done ? _writing = _writeAll() : Future.value());
  }

  Future<void> _writeAll() async {
    while (_dirty) {
      // Nothing is written over a text that could not be read.
      await load();
      if (!_read || _done) break;
      try {
        // With no owner left another may have the store by now, and what it wrote is not written over.
        if (_owners <= 0 && await _store.read() != _stored) break;
        _dirty = false;
        final text = _encode(_kept, [
          if (_rememberOpen)
            for (final note in _list) note._json,
        ]);
        await _store.write(text);
        _stored = text;
      } on Object catch (error, stack) {
        // Not written: the next change, or the app's end, tries again.
        _dirty = true;
        onError?.call(error, stack);
        break;
      }
    }
    _writing = null;
  }

  // The app is told to end (Cmd+Q, the last window of a runner's): its windows go with it and say nothing.
  @override
  Future<AppExitResponse> didRequestAppExit() async {
    if (!appLife.isOwnRound) {
      await settle().timeout(const Duration(seconds: 2), onTimeout: () {});
    }
    return AppExitResponse.exit;
  }
}

// What a store holds, where it is an object.
Map<Object?, Object?>? _object(String? text) {
  try {
    final json = text == null ? null : jsonDecode(text);
    return json is Map ? json : null;
  } on FormatException {
    return null;
  }
}

// The last [mostKinds] a store holds, read from its end so that no more are made however many there are.
Map<String?, _Kept> _decode(Map<Object?, Object?>? json) {
  if (json == null) return {};
  final kinds = json['windows'];
  final newest = <MapEntry<String, _Kept>>[];
  if (kinds is Map) {
    for (final key in kinds.keys.toList().reversed) {
      if (newest.length == mostKinds) break;
      if (_place(kinds[key]) case final place?) {
        newest.add(MapEntry(key as String, place));
      }
    }
  }
  return {
    for (final it in newest.reversed) it.key: it.value,
    null: ?_place(json['main']),
  };
}

_Kept? _place(Object? json) {
  Offset? pair(Object? of) => switch (of) {
    [final num x, final num y] when x.abs() <= _most && y.abs() <= _most =>
      Offset(x.toDouble(), y.toDouble()),
    _ => null,
  };
  if (json is! Map) return null;
  final size = pair(json['size']);
  return size == null || size.dx <= 0 || size.dy <= 0
      ? null
      : (
          size: Size(size.dx, size.dy),
          at: pair(json['at']),
          maximized: json['maximized'] == true,
        );
}

Map<String, Object?> _placed(_Kept it) => {
  'size': [it.size.width, it.size.height],
  'at': ?switch (it.at) {
    final at? => [at.dx, at.dy],
    null => null,
  },
  if (it.maximized) 'maximized': true,
};

String _encode(Map<String?, _Kept> kept, List<Map<String, Object?>> open) =>
    jsonEncode({
      'main': ?switch (kept[null]) {
        final main? => _placed(main),
        null => null,
      },
      'windows': {
        for (final MapEntry(:key, :value) in kept.entries) ?key: _placed(value),
      },
      if (open.isNotEmpty)
        'open': open.sublist(math.max(0, open.length - mostOpen)),
    });
