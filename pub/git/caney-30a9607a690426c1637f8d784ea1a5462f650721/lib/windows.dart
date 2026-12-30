/// Caney's windows alone.
///
/// Windows: [AppWindows.open] opens a window of the app, native on the desktop and a browser window that is another view of
/// the running app on the web. See [WindowsHost].
library;

export 'src/shell/file_layout_store_io.dart'
    if (dart.library.js_interop) 'src/shell/file_layout_store_web.dart'
    show fileLayoutStore;
export 'src/shell/layout.dart'
    show LayoutStore, MemoryLayoutStore, SyncLayoutStore;
export 'src/windows/app_windows.dart';
export 'src/windows/close_guard.dart' show CloseGuard;
export 'src/windows/main_window.dart';
export 'src/windows/page_address.dart' show pageRouteInformationProvider;
export 'src/windows/seam.dart' show WebWindowingOwner;
export 'src/windows/view_backend.dart'
    show
        ViewWindowBackend,
        ViewWindowFactory,
        ViewWindowSpec,
        WindowBlockedException;
export 'src/windows/window_fullscreen.dart';
export 'src/windows/window_places.dart' show LastWindow, WindowPlaces;
export 'src/windows/windows_host.dart';
