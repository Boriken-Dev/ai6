import 'dart:convert';

import 'package:flutter/foundation.dart';
import 'package:flutter/widgets.dart';

import 'page_address_io.dart'
    if (dart.library.js_interop) 'page_address_web.dart'
    as platform;

/// The route information provider of an app's [Router]: the page's address and history in a browser, as in a page of one view.
///
/// Flutter's engine reads and writes the address only for its implicit view, and a page whose windows are views
/// (`caneyStart`) has none: there this provider keeps the address itself, through the page's `UrlStrategy`
/// (the engine's `urlStrategy`, a hash by default, or the app's `usePathUrlStrategy()`). The first route is the
/// address's, `/` for none; a navigation adds a history entry and a replacement (`neglect`, or the same route) does not;
/// back, forward and an address the person types give the app its route, and nothing is written in answer. The router's
/// `state` is kept in the entry's `history.state` and given back on back, forward and a reload. With a null strategy
/// nothing is read or written. Navigation in a browser window of the app changes the page's address, never the window's.
///
/// Elsewhere (a desktop, a phone, a browser page of one view) it is Flutter's own [PlatformRouteInformationProvider] at
/// the platform's first route, with, in a browser, the `state` the entry holds, so that a reload keeps it. Give it to
/// `MaterialApp.router` or a [RouterConfig], and dispose it with the app.
PlatformRouteInformationProvider pageRouteInformationProvider() {
  _needBinding();
  if (platform.engineKeepsAddress) {
    return PlatformRouteInformationProvider(
      initialRouteInformation: RouteInformation(
        uri: _parse(
          WidgetsBinding.instance.platformDispatcher.defaultRouteName,
        ),
        state: platform.entryState(),
      ),
    );
  }
  return _AddressProvider(platform.pageAddress());
}

/// Says what is missing where Flutter's binding was not started: a release build
/// would end with a null check that names nothing.
void _needBinding() {
  try {
    WidgetsBinding.instance;
  } catch (_) {
    throw StateError(
      'The page\'s address needs Flutter\'s binding: call '
      'WidgetsFlutterBinding.ensureInitialized() before making a ShellRoutes, '
      'a ScreenAddress or a pageRouteInformationProvider().',
    );
  }
}

/// The provider over [address], which a test gives; null keeps the route in memory alone.
@visibleForTesting
PlatformRouteInformationProvider addressRouteInformationProvider(
  PageAddress? address,
) => _AddressProvider(address);

/// The page's address and its history entries, in the router's terms.
abstract interface class PageAddress {
  /// The route the address names, `/` for none.
  String get route;

  /// The `history.state` of the entry shown.
  Object? get state;

  /// How many entries the history holds (`history.length`).
  int get length;

  /// The keys of the Navigation API's entries up to the one shown, which is
  /// last; null where the browser has no Navigation API.
  List<String>? get keys;

  /// Adds an entry for [route] with [state] after the one shown.
  void push(Object? state, String route);

  /// Puts [route] and [state] in the entry shown.
  void replace(Object? state, String route);

  /// Calls [popped] when another entry is shown (back, forward, an address typed); the answer stops it.
  VoidCallback listen(VoidCallback popped);

  /// Goes [steps] entries, back where negative, as the browser's buttons do: [listen]'s callback says when it has. Where
  /// the browser has the Navigation API and [key] is one of [keys]', it goes to that entry, wherever the browser then is.
  void go(int steps, {String? key});
}

/// [PageAddress.go] in the history [information] writes to. Nothing off the web.
void stepHistory(
  PlatformRouteInformationProvider information,
  int steps,
  String? key,
) => information is _AddressProvider
    ? information._address?.go(steps, key: key)
    : platform.stepHistory(steps, key);

/// [PageAddress.keys] of the history [information] writes to; null off the web.
List<String>? historyKeys(PlatformRouteInformationProvider information) =>
    information is _AddressProvider
    ? information._address?.keys
    : platform.historyKeys();

/// The router's state the entry shown holds in the history [information] writes
/// to; null off the web.
Object? historyState(PlatformRouteInformationProvider information) =>
    information is _AddressProvider
    ? _AddressProvider._read(information._address).state
    : platform.entryState();

/// Whether the entry shown holds no `history.state` at all, as one a browser adds
/// for an address typed or a link within the page.
bool historyBare(PlatformRouteInformationProvider information) =>
    information is _AddressProvider
    ? information._address?.state == null
    : platform.entryState() == null;

/// How many entries the history [information] writes to holds; 0 off the web.
int historyLength(PlatformRouteInformationProvider information) =>
    information is _AddressProvider
    ? information._address?.length ?? 0
    : platform.historyLength();

/// [historyLength] once what [information] was told is written: Flutter's
/// engine takes what it is told one at a time, after the call.
Future<int> writtenHistoryLength(
  PlatformRouteInformationProvider information,
) => information is _AddressProvider
    ? SynchronousFuture(historyLength(information))
    : platform.writtenHistoryLength();

/// [route] as a URI; `/` for an address that is none (`//x:y`), which a person may type or a page link to.
Uri _parse(String route) => Uri.tryParse(route) ?? Uri(path: '/');

/// The key of the router's state, as JSON text, in an entry's `history.state`.
const _stateKey = 'caneyRouteState';

final class _AddressProvider extends PlatformRouteInformationProvider {
  _AddressProvider(this._address)
    : super(initialRouteInformation: _read(_address)) {
    _inPage = super.value;
    _value = _inPage;
    _stop = _address?.listen(_popped);
  }

  final PageAddress? _address;
  VoidCallback? _stop;
  late RouteInformation _value;

  /// What the entry shown holds.
  late RouteInformation _inPage;

  static RouteInformation _read(PageAddress? address) {
    if (address == null) return RouteInformation(uri: Uri.parse('/'));
    final held = address.state;
    final text = held is Map ? held[_stateKey] : null;
    Object? state;
    if (text is String) {
      try {
        state = jsonDecode(text);
      } on FormatException {
        state = null;
      }
    }
    return RouteInformation(uri: _parse(address.route), state: state);
  }

  @override
  RouteInformation get value => _value;

  void _popped() {
    _value = _inPage = _read(_address);
    notifyListeners();
  }

  @override
  Future<bool> didPushRouteInformation(RouteInformation routeInformation) {
    _value = _inPage = routeInformation;
    notifyListeners();
    return SynchronousFuture(true);
  }

  @override
  void routerReportsNewRouteInformation(
    RouteInformation routeInformation, {
    RouteInformationReportingType type = RouteInformationReportingType.none,
  }) {
    final same = _sameRoute(_inPage.uri, routeInformation.uri);
    final replace = switch (type) {
      RouteInformationReportingType.neglect => true,
      RouteInformationReportingType.navigate => false,
      RouteInformationReportingType.none => same,
    };
    final stateText = jsonEncode(routeInformation.state);
    final unchanged =
        same &&
        routeInformation.uri.toString() == _inPage.uri.toString() &&
        stateText == jsonEncode(_inPage.state);
    _value = _inPage = routeInformation;
    final address = _address;
    if (address == null || (replace && unchanged)) return;
    final route = _path(routeInformation.uri);
    if (replace) {
      address.replace(_merged(address.state, routeInformation.state), route);
    } else {
      address.push(_merged(null, routeInformation.state), route);
    }
  }

  /// [held] (another script's `history.state`) with the router's [state] in it; a held value that is not an object is left as
  /// it is.
  static Object? _merged(Object? held, Object? state) {
    if (held != null && held is! Map) return held;
    final merged = <String, Object?>{
      if (held is Map)
        for (final entry in held.entries)
          if (entry.key != _stateKey) '${entry.key}': entry.value,
      if (state != null) _stateKey: jsonEncode(state),
    };
    return merged.isEmpty ? null : merged;
  }

  /// [uri] without its scheme and authority, its encoding kept as the router gave it, as the engine writes it.
  static String _path(Uri uri) =>
      '${uri.path.isEmpty ? '/' : uri.path}'
      '${uri.hasQuery ? '?${uri.query}' : ''}'
      '${uri.hasFragment ? '#${uri.fragment}' : ''}';

  /// Whether [a] and [b] are one route as Flutter's provider tells it: the path, the fragment and the query in any order.
  static bool _sameRoute(Uri a, Uri b) {
    if (a.path != b.path || a.fragment != b.fragment) return false;
    final Map<String, List<String>> left, right;
    try {
      left = a.queryParametersAll;
      right = b.queryParametersAll;
    } on FormatException {
      // A query that is not UTF-8 (`?q=%E9`) has no parameters: it is the same when it is the same text.
      return a.query == b.query;
    }
    if (left.length != right.length) return false;
    for (final entry in left.entries) {
      final other = right[entry.key];
      if (other == null || other.length != entry.value.length) return false;
      final counts = <String, int>{};
      for (final each in entry.value) {
        counts[each] = (counts[each] ?? 0) + 1;
      }
      for (final each in other) {
        final count = counts[each];
        if (count == null || count == 0) return false;
        counts[each] = count - 1;
      }
    }
    return true;
  }

  @override
  void dispose() {
    _stop?.call();
    _stop = null;
    super.dispose();
  }
}
