import 'reload_page_io.dart'
    if (dart.library.js_interop) 'reload_page_web.dart';

/// Loads the app's page again, at the address it has; null where there is no page. A test puts a stand-in here.
void Function()? pageReload = browserReload;
