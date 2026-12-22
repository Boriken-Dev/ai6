import 'package:web/web.dart' as web;

/// Opens [url] through the window of [document]. `noopener` makes `window.open` answer null even
/// when the tab opened, so a refusal is read from the window's user activation, which a browser
/// requires for a pop-up: true when the click still counts.
bool? openInWindow(Object document, Uri url) {
  // A window's document is of another realm, so a plain cast.
  final window = (document as web.Document).defaultView;
  if (window == null || window.closed) return null;
  final allowed = window.navigator.userActivation.isActive;
  window.open(url.toString(), '_blank', 'noopener');
  return allowed;
}
