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
import 'place_fit.dart';
import 'place_system.dart';
import 'place_system_io.dart'
    if (dart.library.js_interop) 'place_system_web.dart'
    as platform;

/// Remembers how large the app's windows were, where they were and whether they were maximised, in [store].
///
/// Give one to `WindowsHost.run` or `WindowsHost.wrap`. The main window made in Dart has a place of its own, and the windows
/// `AppWindows.open` opens have one for each `WindowRequest.kind`. Another window of a kind that is open already opens in the size alone.
///
/// The size asked for stands until a person, or the app, changes the window. A place on a display that is not there now opens on the nearest
/// one, and is kept for when that display is back. Where a system does not tell a window's place (Wayland, macOS, a browser) the rest is kept.
final class WindowPlaces {
  /// [onError] is told of a store that failed; nothing here throws it.
  WindowPlaces(
    LayoutStore store, {
    void Function(Object error, StackTrace stack)? onError,
  }) : _keeper = PlaceKeeper(store, onError: onError);

  final PlaceKeeper _keeper;

  /// Reads what was kept. A `SyncLayoutStore` was read already. With another store, wait for this before the first window is made:
  /// one that opens before it has its own size and place.
  Future<void> load() => _keeper.load();
}

/// The keeper of [places].
PlaceKeeper keeperOf(WindowPlaces places) => places._keeper;

/// A window as its place is kept.
abstract interface class PlacedWindow implements Listenable {
  int get view;
  bool get isGone;

  /// The size of its drawable area.
  Size get size;
  bool get isMaximized;

  /// Runs [work] now, or as a window that started hidden is shown.
  void whenShown(VoidCallback work);
  bool get isMinimized;
  bool get isFullscreen;
  void maximize();
}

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

/// Stands in for the system's windows in caney's own tests.
PlaceSystem? placeSystemForTesting;

/// Keeps the places; the seam gives it the windows.
final class PlaceKeeper with WidgetsBindingObserver {
  PlaceKeeper(
    this._store, {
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
  final void Function(Object error, StackTrace stack)? onError;
  final PlaceSystem? _given;
  final Size? Function() _largest;
  late final PlaceSystem? _system =
      _given ?? placeSystemForTesting ?? platform.createPlaceSystem();

  // By kind, the one used last at the end; null is the main window.
  final _kept = <String?, _Kept>{};
  final _open = <KeptWindow>[];
  bool _read = false, _dirty = false, _watching = false;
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
    final newer = {..._kept};
    _kept
      ..clear()
      ..addAll(_decode(text))
      ..addAll(newer);
    _read = true;
  }

  /// The size a window of [kind] is made in: no larger than the largest display.
  Size sizeFor(String? kind, Size asked) {
    final kept = _kept[kind];
    if (kept == null) return asked;
    final most = _largest();
    return _atLeast(
      most == null
          ? kept.size
          : Size(
              math.min(kept.size.width, most.width),
              math.min(kept.size.height, most.height),
            ),
    );
  }

  /// Puts [window], just made in the size of [sizeFor], where it was, and keeps where it goes.
  KeptWindow add(String? kind, PlacedWindow window) {
    if (!_watching) {
      _watching = true;
      WidgetsBinding.instance.addObserver(this);
      appLife.placesKept.add(settle);
    }
    final kept = _kept[kind];
    final first = !_open.any((it) => it.kind == kind);
    final added = KeptWindow._(this, kind, window, kept, first: first);
    _open.add(added);
    if (kept != null) added._restore(kept);
    added._begin();
    return added;
  }

  void _keep(String? kind, _Kept now) {
    if (_kept[kind] == now) return;
    _kept
      ..remove(kind)
      ..[kind] = now;
    final kinds = _kept.keys.nonNulls.toList();
    if (kinds.length > mostKinds) _kept.remove(kinds.first);
    _dirty = true;
  }

  void _removed(KeptWindow window) {
    _open.remove(window);
    // An end of the app that comes before this is written has to wait for it, with no window left as well.
    unawaited(
      _write().whenComplete(() {
        if (_open.isNotEmpty || !_watching) return;
        _watching = false;
        WidgetsBinding.instance.removeObserver(this);
        appLife.placesKept.remove(settle);
      }),
    );
  }

  /// Keeps every window as it is now, and completes when that is written or the store failed.
  Future<void> settle() {
    for (final window in _open) {
      window._look();
    }
    return _write();
  }

  // One write at a time, and the last holds the latest.
  Future<void> _write() =>
      _writing ?? (_dirty ? _writing = _writeAll() : Future.value());

  Future<void> _writeAll() async {
    while (_dirty) {
      // Nothing is written over a text that could not be read.
      await load();
      if (!_read) break;
      _dirty = false;
      try {
        await _store.write(_encode(_kept));
      } on Object catch (error, stack) {
        onError?.call(error, stack);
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

/// A window whose place is kept until [end].
final class KeptWindow {
  KeptWindow._(
    this._keeper,
    this.kind,
    this._window,
    this._opened, {
    required this._first,
  });

  final PlaceKeeper _keeper;
  final String? kind;
  final PlacedWindow _window;

  // What was kept as it opened, and whether it was the only one of its kind then.
  final _Kept? _opened;
  final bool _first;

  // As it was once open: what nobody changed since stays as it was kept.
  late final Size _firstSize;
  Offset? _firstCorner;
  Timer? _timer, _maximizing;
  bool _ended = false;

  // Whether it is still to be maximised as it was kept: one that starts hidden is so only once it is shown.
  bool _owed = false;

  PlaceSystem? get _system => _keeper._system;

  void _restore(_Kept kept) {
    final system = _system;
    final view = _window.view;
    final areas = system?.areas ?? const [];
    if (system != null && areas.isNotEmpty) {
      final at = _first ? kept.at : null;
      final size = _atLeast(kept.size);
      if (at != null) {
        // First to that display, whose scale the window then has.
        if (system.frameOf(view) case final before?) {
          system.place(view, fitFrame(at & before.area.size, areas));
        }
        final there = system.frameOf(view);
        final frame = switch (there) {
          (:final area, :final scale) =>
            at &
                Size(
                  area.width + (size.width - _window.size.width) * scale,
                  area.height + (size.height - _window.size.height) * scale,
                ),
          null => at & size,
        };
        system.place(view, fitFrame(frame, areas));
      } else if (system.frameOf(view) case final now?) {
        final fitted = fitFrame(now.area, areas);
        if (fitted != now.area) system.place(view, fitted);
      }
    }
    if (_first && kept.maximized) {
      _owed = true;
      _window.whenShown(_maximize);
    }
  }

  void _maximize() {
    if (_ended || _window.isGone) return;
    final system = _system;
    final view = _window.view;
    if (system == null || !system.showsPlain) return _window.maximize();
    _maximizing = Timer.periodic(const Duration(milliseconds: 16), (timer) {
      final shown = !_window.isGone && system.shown(view);
      // A window whose first frame has not come after 10 seconds stays plain.
      if (!shown && !_window.isGone && timer.tick < 600) return;
      timer.cancel();
      _maximizing = null;
      if (shown) _window.maximize();
    });
  }

  void _begin() {
    // Closed by a frame that placing it drew: nothing is asked of a window that is gone.
    if (_window.isGone) return;
    _firstSize = _window.size;
    _firstCorner = _system?.frameOf(_window.view)?.area.topLeft;
    _window.addListener(_changed);
  }

  // Read once it is quiet: a window tells of a new size before it says that it is maximised.
  void _changed() {
    _timer?.cancel();
    _timer = Timer(placesQuiet, () {
      _look();
      unawaited(_keeper._write());
    });
  }

  void _look() {
    if (_ended || _maximizing != null) return;
    if (_window.isGone || _window.isMinimized || _window.isFullscreen) return;
    final before = _keeper._kept[kind];
    final frame = _system?.frameOf(_window.view);
    final corner = frame?.area.topLeft;
    // One that is told only once the window is shown is the system's own choice.
    _firstCorner ??= corner;
    if (_window.isMaximized) {
      _owed = false;
      _keeper._keep(kind, (
        size: before?.size ?? _firstSize,
        at: _onSameDisplay(before?.at ?? _firstCorner, frame),
        maximized: true,
      ));
      return;
    }
    final size = _window.size;
    final sameSize =
        (size.width - _firstSize.width).abs() < 1 &&
        (size.height - _firstSize.height).abs() < 1;
    final samePlace = corner == _firstCorner;
    if (sameSize && samePlace && (before == null || !_first || _owed)) return;
    _owed = false;
    _keeper._keep(kind, (
      size: sameSize ? _opened?.size ?? size : size,
      at: samePlace ? _opened?.at ?? corner : corner,
      maximized: false,
    ));
  }

  // Where a maximised window goes back to: [at], or a corner of the display it is on when that is another.
  Offset? _onSameDisplay(Offset? at, WorkArea? frame) {
    final areas = _system?.areas ?? const [];
    if (frame == null || areas.isEmpty) return at;
    final home = homeOf(frame.area, areas);
    return at != null && home.area.contains(at)
        ? at
        : home.area.topLeft + const Offset(48, 48) * home.scale;
  }

  /// The window is about to close: its place is kept as it is now, and not followed further.
  void end() {
    if (_ended) return;
    _look();
    _ended = true;
    _timer?.cancel();
    _maximizing?.cancel();
    _window.removeListener(_changed);
    _keeper._removed(this);
  }
}

Map<String?, _Kept> _decode(String? text) {
  Object? json;
  try {
    json = text == null ? null : jsonDecode(text);
  } on FormatException {
    json = null;
  }
  if (json is! Map) return {};
  final kinds = json['windows'];
  return {
    if (kinds is Map)
      for (final MapEntry(:key, :value) in kinds.entries)
        key as String: ?_place(value),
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

String _encode(Map<String?, _Kept> kept) {
  Map<String, Object?> place(_Kept it) => {
    'size': [it.size.width, it.size.height],
    'at': ?switch (it.at) {
      final at? => [at.dx, at.dy],
      null => null,
    },
    if (it.maximized) 'maximized': true,
  };
  return jsonEncode({
    'main': ?switch (kept[null]) {
      final main? => place(main),
      null => null,
    },
    'windows': {
      for (final MapEntry(:key, :value) in kept.entries) ?key: place(value),
    },
  });
}
