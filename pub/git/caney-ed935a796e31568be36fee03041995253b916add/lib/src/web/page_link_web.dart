import 'dart:ui_web' as ui_web;

import 'package:web/web.dart' as web;

/// The whole address at which this app shows [route], for a link or to copy; null off the web and where the app turned addresses off.
Uri? pageLink(String route) {
  final strategy = ui_web.urlStrategy;
  if (strategy == null) return null;
  return Uri.parse(web.document.baseURI)
      .resolve(strategy.prepareExternalUrl(route));
}
