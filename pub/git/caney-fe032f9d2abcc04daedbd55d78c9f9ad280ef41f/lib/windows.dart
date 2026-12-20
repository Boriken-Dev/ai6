/// Caney's windows alone.
///
/// Windows: [AppWindows.open] opens a window of the app, native on the desktop and a browser window that is another view of
/// the running app on the web, with a second copy of the app as the fallback. See [WindowsHost].
library;

export 'src/windows/app_windows.dart';
export 'src/windows/fallback.dart';
export 'src/windows/seam.dart' show WebWindowingOwner;
export 'src/windows/view_backend.dart'
    show
        ViewWindowBackend,
        ViewWindowFactory,
        ViewWindowSpec,
        WindowBlockedException;
export 'src/windows/windows_host.dart';
