import 'package:caney/windows.dart' show pageRouteInformationProvider;
import 'package:flutter/widgets.dart';

/// Makes the router's route information provider: caney's, which keeps the page's address and
/// history where the app's windows are views, and is Flutter's own elsewhere. A test sets another.
PlatformRouteInformationProvider Function() makeRouteProvider =
    pageRouteInformationProvider;
