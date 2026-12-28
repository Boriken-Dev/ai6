import 'package:flutter/foundation.dart';
import 'package:material_ui/material_ui.dart';

import '../../windows.dart' show pageRouteInformationProvider;

/// Where the person is, as an address: `/tasks/2` is the section `tasks` with the item `2` open.
///
/// In a browser it is the page's address, with back and forward; elsewhere it is kept in memory. Give [config] to
/// `MaterialApp.router`, and [section] and [go] to a `ShellFrame`'s `section` and `onSection`.
class ShellRoutes extends RouterDelegate<Uri>
    with ChangeNotifier, PopNavigatorRouterDelegateMixin<Uri> {
  ShellRoutes({
    required this.home,
    PlatformRouteInformationProvider? information,
  }) : _information = information ?? pageRouteInformationProvider();

  /// Draws the app at every address, under a navigator that its dialogs and menus open in.
  final WidgetBuilder home;

  final PlatformRouteInformationProvider _information;

  late final config = RouterConfig<Uri>(
    routeInformationProvider: _information,
    routeInformationParser: const _Parser(),
    routerDelegate: this,
    backButtonDispatcher: RootBackButtonDispatcher(),
  );

  Uri _at = Uri(path: '/');

  /// The first and the second part of the address; null for none, and for one a person typed that is no text.
  String? get section => _part(0);
  String? get item => _part(1);

  String? _part(int index) {
    try {
      final part = _at.pathSegments.elementAtOrNull(index);
      return part == '' ? null : part;
    } on FormatException {
      return null;
    }
  }

  /// Shows [section], with [item] open in it. In a browser it is an entry in the page's history.
  void go(String section, [String? item]) {
    _at = Uri(pathSegments: ['', section, ?item]);
    notifyListeners();
  }

  @override
  final navigatorKey = GlobalKey<NavigatorState>();

  @override
  Uri get currentConfiguration => _at;

  @override
  Future<void> setNewRoutePath(Uri configuration) {
    _at = configuration;
    notifyListeners();
    return SynchronousFuture(null);
  }

  @override
  Widget build(BuildContext context) => Navigator(
    key: navigatorKey,
    pages: [MaterialPage<void>(child: Builder(builder: home))],
    onDidRemovePage: (_) {},
  );

  @override
  void dispose() {
    _information.dispose();
    super.dispose();
  }
}

final class _Parser extends RouteInformationParser<Uri> {
  const _Parser();

  @override
  Future<Uri> parseRouteInformation(RouteInformation routeInformation) =>
      SynchronousFuture(routeInformation.uri);

  @override
  RouteInformation restoreRouteInformation(Uri configuration) =>
      RouteInformation(uri: configuration);
}
