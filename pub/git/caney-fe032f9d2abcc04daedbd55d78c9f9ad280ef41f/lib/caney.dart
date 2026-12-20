/// The shared Flutter app framework of Boriken Dev.
///
/// Windows: [AppWindows.open] opens a window of the app, native on the desktop and a browser window that is another view of
/// the running app on the web, with a second copy of the app as the fallback. See [WindowsHost].
///
/// Sign-in: [SignInScreen], one screen for every product, over callbacks and data. See `sign_in.dart`.
library;

export 'sign_in.dart';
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
