part of 'window_places.dart';

// The open list: what a store is told of the windows open, and what is offered of those of the last run.

/// A window that was open as the app last ran: see [WindowPlaces.lastOpen].
final class LastWindow {
  LastWindow._(this.kind, this.title, this.args, this.placement, this._place);

  /// Its `WindowRequest.kind`.
  final String kind;

  /// The title it had last.
  final String title;

  /// Its `WindowRequest.args`.
  final Map<String, String> args;

  /// `window` or `tab`: what had opened. An app that asks for the same again gives this to `WindowRequest.placement`.
  final WindowPlacement placement;

  final _Kept? _place;

  @override
  String toString() => 'LastWindow($kind, ${placement.name})';
}

// Where a window of the open list is; one that is gone is in it no more. An offered one is in [WindowPlaces.lastOpen]; one being
// made was taken from there and has no window yet.
enum _Stand { offered, making, open }

/// One window of the open list, as it is written for the next time.
final class OpenNote {
  OpenNote._(this._keeper);

  OpenNote._offered(this._keeper, LastWindow last) {
    _offer(last);
  }

  final PlaceKeeper _keeper;
  late String kind;
  late Map<String, String> args;
  late bool _tab;
  late String _title;
  _Kept? _place;
  _Stand _stand = _Stand.open;

  // What the app was told of it, until it has its window: what is offered again where it does not get one.
  LastWindow? _last;

  // A close a browser may have made itself as the page goes.
  Timer? _forgetting;

  WindowPlacement get _placement =>
      _tab ? WindowPlacement.tab : WindowPlacement.window;

  // Offered as [last] says, whatever it was.
  void _offer(LastWindow last) {
    kind = last.kind;
    args = last.args;
    _tab = last.placement == WindowPlacement.tab;
    _title = last.title;
    _place = last._place;
    _stand = _Stand.offered;
    _last = last;
  }

  /// Its window goes with its owner: it is offered to whoever has these places next, as it is now. Where the open windows
  /// are not remembered it is just gone.
  void leave() {
    if (!_keeper._rememberOpen) {
      _keeper._list.remove(this);
      return;
    }
    _offer(
      LastWindow._(kind, _title, Map.unmodifiable(args), _placement, _place),
    );
  }

  Map<String, Object?> get _json => {
    'kind': kind,
    'title': _title,
    'args': args,
    if (_tab) 'tab': true,
    if (_place case final place?) ..._placed(place),
  };

  void titled(String title) {
    if (title == _title) return;
    _title = title;
    if (_keeper._rememberOpen) _keeper._writeSoon();
  }

  // Written by whoever looked.
  void _keep(_Kept place) {
    if (place == _place) return;
    _place = place;
    if (_keeper._rememberOpen) _keeper._dirty = true;
  }

  /// The window was closed, by the person or the app: it does not come back. [later] is for where a page that goes may be
  /// what closed it: one that is gone by then has it still.
  void forget({bool later = false}) {
    if (later) {
      _forgetting ??= Timer(placesQuiet, forget);
      return;
    }
    _forgetting?.cancel();
    _forgetting = null;
    if (!_keeper._list.contains(this)) return;
    // One of last time that never had its window is offered still.
    if (_last case final last?) {
      _offer(last);
    } else {
      _keeper._list.remove(this);
    }
    _keeper._listed();
  }
}

// The newest [mostOpen] a store holds, read from its end so that no more are made however many there are.
List<LastWindow> _decodeOpen(Map<Object?, Object?>? json) {
  final open = json?['open'];
  if (open is! List) return const [];
  final newest = <LastWindow>[];
  for (var at = open.length - 1; at >= 0 && newest.length < mostOpen; at--) {
    if (_lastWindow(open[at]) case final window?) newest.add(window);
  }
  return newest.reversed.toList();
}

LastWindow? _lastWindow(Object? json) {
  if (json case {'kind': final String kind}) {
    if (_args(json['args']) case final args?) {
      return LastWindow._(
        kind,
        switch (json['title']) {
          final String title => title,
          _ => '',
        },
        args,
        json['tab'] == true ? WindowPlacement.tab : WindowPlacement.window,
        _place(json),
      );
    }
  }
  return null;
}

// None for no arguments; null for what are none.
Map<String, String>? _args(Object? json) {
  if (json == null) return const {};
  if (json is! Map || json.values.any((it) => it is! String)) return null;
  return Map.unmodifiable(json.cast<String, String>());
}
