import 'package:web/web.dart' as web;

void _reload() => web.window.location.reload();

/// The page the app runs in, which a window of the app is a view of too.
const void Function() browserReload = _reload;
