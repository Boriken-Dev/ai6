import 'package:material_ui/material_ui.dart';

import 'address_bar_none.dart'
    if (dart.library.js_interop) 'address_bar_web.dart'
    as platform;

/// The browser's address and its history, as routes (`/missions?state=failed`).
abstract interface class AddressBar {
  /// The page's own; null off the web, and where the engine keeps the address itself.
  /// A test sets another.
  static AddressBar? Function() ofPage = platform.addressBar;

  /// The route the address names now, `/` for none.
  String get route;

  /// Shows [route]: a new history entry, or in place of the current one with [replace].
  void write(String route, {required bool replace});

  /// Calls [changed] when the person goes back or forward or types another address; the answer
  /// stops it.
  VoidCallback listen(VoidCallback changed);
}

/// Keeps the app's route and [bar] the same.
///
/// Flutter's engine writes and reads the address only for a page of one view, and says nothing
/// where the app's windows are views (`WindowsHost.run`), so there the app does it.
class AddressBarProvider extends PlatformRouteInformationProvider {
  AddressBarProvider(this.bar)
    : super(
        initialRouteInformation: RouteInformation(uri: Uri.parse(bar.route)),
      ) {
    _stop = bar.listen(() {
      _written = bar.route;
      didPushRouteInformation(RouteInformation(uri: Uri.parse(_written)));
    });
  }

  final AddressBar bar;
  late final VoidCallback _stop;
  late String _written = bar.route;

  @override
  void routerReportsNewRouteInformation(
    RouteInformation routeInformation, {
    RouteInformationReportingType type = RouteInformationReportingType.none,
  }) {
    super.routerReportsNewRouteInformation(routeInformation, type: type);
    final route = routeInformation.uri.toString();
    final replace = switch (type) {
      RouteInformationReportingType.neglect => true,
      RouteInformationReportingType.navigate => false,
      RouteInformationReportingType.none => route == _written,
    };
    if (replace && route == _written) return;
    _written = route;
    bar.write(route, replace: replace);
  }

  @override
  void dispose() {
    _stop();
    super.dispose();
  }
}
