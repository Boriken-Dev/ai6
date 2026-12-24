/// The shared Flutter app framework of Boriken Dev.
///
/// Windows: [AppWindows.open] opens a window of the app, native on the desktop and a browser window that is another view of
/// the running app on the web. See [WindowsHost].
///
/// Sign-in: [SignInScreen], one screen for every product, over callbacks and data. See `sign_in.dart`.
///
/// The page: [servedBase], where the app is served from. See `web.dart`.
///
/// Look: [LookTokens], the semantic colours and sizes a shell, widgets and an app's theme share. See `look.dart`.
///
/// Shell: [AppSection], [SectionRail], [SplitPane], [ShellLayout], [CommandPalette] and the rest of the pieces a shell is built
/// from. See `shell.dart`.
///
/// Notices: [AppNotifier] tells the person from outside the window, [NotifyWhenAway] only while no window is looked at. See `notify.dart`.
///
/// Files and links: [FileDropArea], [FilePasteArea], [pickFiles], [openLink], [openLinkWhen], [saveFile]. See `window_files.dart`.
library;

export 'look.dart';
export 'notify.dart';
export 'shell.dart';
export 'sign_in.dart';
export 'src/windows/app_windows.dart';
export 'src/windows/page_address.dart' show pageRouteInformationProvider;
export 'src/windows/seam.dart' show WebWindowingOwner;
export 'src/windows/view_backend.dart'
    show
        ViewWindowBackend,
        ViewWindowFactory,
        ViewWindowSpec,
        WindowBlockedException;
export 'src/windows/windows_host.dart';
export 'web.dart';
export 'window_files.dart';
