part of 'window_places.dart';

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

/// A window whose place is kept until [end].
final class KeptWindow {
  KeptWindow._(
    this._keeper,
    this.kind,
    this._window,
    this._opened,
    this._note, {
    required this._first,
    LastWindow? again,
  }) : _stands = again != null,
       _againMaximized = again?._place?.maximized ?? false;

  final OpenNote? _note;

  final PlaceKeeper _keeper;
  final String? kind;
  final PlacedWindow _window;

  // What was kept as it opened, and whether it was the only one of its kind then.
  final _Kept? _opened;
  final bool _first;

  // What it was put back to, whatever of that the displays there are cannot show: kept for it while nobody changes it.
  Size? _wantedSize;
  Offset? _wantedAt;

  // As it was once open: what nobody changed since stays as it was kept. [_seen]: the corner was read with the window on the screen.
  late final Size _firstSize;
  Offset? _firstCorner;
  Timer? _timer, _maximizing, _showing;
  bool _ended = false;

  // Whether it is still to be maximised as it was kept: one that starts hidden is so only once it is shown.
  bool _owed = false;

  // Whether what its kind keeps stands until the window is changed, as for one opened again or plain in a place asked for; and
  // whether it was opened again as a maximised one.
  bool _stands, _againMaximized;

  // It has been maximised since it opened: plain again, it was made so.
  bool _wasMaximized = false;

  // The app moved it: wherever it is now is where it was put.
  bool _sent = false, _seen = false;

  PlaceSystem? get _system => _keeper._system;

  // A place asked for wins over the one kept, and such a window opens plain; that it was maximised stays kept. A window
  // opened again goes as it was itself, not as the last of its kind.
  void _restore(_Kept? kept, Spot? asked, _Kept? again) {
    _wantedSize = (again ?? kept)?.size;
    if (asked == null) _wantedAt = again?.at ?? (_first ? kept?.at : null);
    final system = _system;
    final view = _window.view;
    final areas = system?.areas ?? const [];
    if (system != null && areas.isNotEmpty) {
      final at = asked?.corner ?? again?.at ?? (_first ? kept?.at : null);
      final size = switch (again ?? kept) {
        null => _window.size,
        final it => _atLeast(it.size),
      };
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
          null => at & size * (asked?.home.scale ?? 1),
        };
        system.place(view, fitFrame(frame, areas));
      } else if (system.frameOf(view) case final now?) {
        final fitted = fitFrame(now.area, areas);
        if (fitted != now.area) system.place(view, fitted);
      }
    }
    if (again?.maximized ?? (_first && (kept?.maximized ?? false))) {
      if (asked != null) {
        _stands = true;
        _againMaximized = false;
      } else {
        _owed = _stands = true;
      }
    }
  }

  void _maximize() {
    // Not to be any more where the app has moved it meanwhile.
    if (_ended || _window.isGone || !_owed) return;
    final system = _system;
    final view = _window.view;
    if (system == null || !system.showsPlain) return _maximizeNow();
    _maximizing = Timer.periodic(const Duration(milliseconds: 16), (timer) {
      final shown = !_window.isGone && system.shown(view);
      // A window whose first frame has not come after 10 seconds stays plain.
      if (!shown && !_window.isGone && timer.tick < 600) return;
      timer.cancel();
      _maximizing = null;
      if (_window.isGone) return;
      // It stays plain, and is written so; its kind keeps what it had.
      if (!shown) {
        _owed = _againMaximized = false;
        _noteNow();
        unawaited(_keeper._write());
        return;
      }
      // Read before it is maximised: the place it goes back to.
      _readShown();
      _maximizeNow();
    });
  }

  // Looked at here: nobody may listen yet, and a person may make it plain before it is quiet.
  void _maximizeNow() {
    _window.maximize();
    if (_window.isGone || !_window.isMaximized) return;
    _owed = false;
    _wasMaximized = true;
  }

  void _begin() {
    // Closed by a frame that placing it drew: nothing is asked of a window that is gone.
    if (_window.isGone) return;
    _firstSize = _window.size;
    final frame = _system?.frameOf(_window.view);
    _firstCorner = frame?.area.topLeft;
    // One not on the screen yet, or with no frame to tell, is read again once it has one: a system may put it elsewhere as it
    // shows it, which is nobody's move. One still to be maximised is read by [_maximize].
    final system = _system;
    if (!_owed &&
        system != null &&
        (frame == null || !system.shown(_window.view))) {
      _window.whenShown(_readOnceShown);
    }
    _noteNow();
    // After what it goes back to is read, since maximising may be done at once; and before it is listened to, so that doing
    // so is nobody's change.
    if (_owed) _window.whenShown(_maximize);
    if (!_window.isGone) _window.addListener(_changed);
  }

  void _readOnceShown() {
    if (_ended) return;
    final system = _system!;
    final view = _window.view;
    // A frame never told before is not read the moment there is one: a window manager may not have placed the window yet.
    var settling = _firstCorner == null ? 16 : 0;
    _showing = Timer.periodic(const Duration(milliseconds: 16), (timer) {
      final read =
          !_window.isGone && system.shown(view) && system.frameOf(view) != null;
      if (read && settling-- > 0) return;
      if (!read && !_window.isGone && timer.tick < 600) return;
      timer.cancel();
      if (!read) return;
      _readShown();
      _noteNow();
      unawaited(_keeper._write());
    });
  }

  void _readShown() {
    if (_seen || _sent) return;
    _seen = true;
    _firstCorner = _system?.frameOf(_window.view)?.area.topLeft ?? _firstCorner;
  }

  // The window as it is, for the next time: where a maximised one goes back to, not where it is.
  void _noteNow() {
    final note = _note;
    if (note == null) return;
    final frame = _system?.frameOf(_window.view);
    final before = note._place;
    if (_window.isMaximized || _owed) {
      note._keep((
        size: before?.size ?? _firstSize,
        at: _onSameDisplay(before?.at ?? _wantedAt ?? _firstCorner, frame),
        maximized: true,
      ));
      return;
    }
    final size = _window.size;
    final corner = frame?.area.topLeft;
    note._keep((
      size: _sameSize(size) ? _wantedSize ?? size : size,
      at: corner == null
          ? before?.at ?? _wantedAt
          : !_sent && corner == _firstCorner
          ? _wantedAt ?? corner
          : corner,
      maximized: false,
    ));
  }

  bool _sameSize(Size size) =>
      (size.width - _firstSize.width).abs() < 1 &&
      (size.height - _firstSize.height).abs() < 1;

  /// The app moved the window itself: kept as a change the window told of is, and it is not to be maximised any more.
  void moved() {
    // The move drew a frame in which the window closed.
    if (_ended) return;
    _sent = true;
    _owed = false;
    _maximizing?.cancel();
    _maximizing = null;
    _changed();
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
    _keepKind();
    _noteNow();
  }

  // What the next window of its kind opens as.
  void _keepKind() {
    final before = _keeper._kept[kind];
    final frame = _system?.frameOf(_window.view);
    final corner = frame?.area.topLeft;
    // One that is told only once the window is shown is the system's own choice.
    _firstCorner ??= corner;
    if (_window.isMaximized) {
      _owed = false;
      _wasMaximized = true;
      // Maximised as it was opened again: nobody changed it.
      if (_againMaximized) return;
      _stands = false;
      _keeper._keep(kind, (
        size: before?.size ?? _firstSize,
        at: _onSameDisplay(before?.at ?? _firstCorner, frame),
        maximized: true,
      ));
      return;
    }
    if (_wasMaximized || _againMaximized && !_owed) {
      _wasMaximized = _againMaximized = _stands = _owed = false;
    }
    final size = _window.size;
    final sameSize = _sameSize(size);
    // No frame is told of a window that is not on the screen, as X11's hidden one: that is no move.
    final samePlace = corner == null || !_sent && corner == _firstCorner;
    if (sameSize && samePlace && (before == null || !_first || _stands)) return;
    _owed = _stands = _againMaximized = false;
    _keeper._keep(kind, (
      size: sameSize ? _opened?.size ?? size : size,
      at: corner == null
          ? before?.at
          : samePlace
          ? _opened?.at ?? corner
          : corner,
      maximized: false,
    ));
  }

  // Where a maximised window goes back to: [at] while it is on the display of that, or still on the one it was brought to
  // because no display there is has [at]; else a corner of the display it is on now.
  Offset? _onSameDisplay(Offset? at, WorkArea? frame) {
    final areas = _system?.areas ?? const [];
    if (frame == null || areas.isEmpty) return at;
    final home = homeOf(frame.area, areas);
    final first = _firstCorner;
    final stayed =
        at == _wantedAt &&
        !_sent &&
        (first == null || home.area.contains(first));
    return at != null && (home.area.contains(at) || stayed)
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
    _showing?.cancel();
    _window.removeListener(_changed);
    _keeper._removed(this);
  }
}
