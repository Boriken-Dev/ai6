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
/// Waits of any length, past a browser's 24.8 days: [ClockTimer] by the time of day, [LongTimer] by elapsed time. See
/// `timers.dart`.
///
/// Ages, spans, sizes and counts in words, and texts that count on: [AgeText], [ElapsedText], [CountingText]. See
/// `measures.dart`.
///
/// Appearance: [AppLook], a look in a light side and a dark one, [AppBrand] and [AppWords]. See `appearance.dart`.
///
/// Shell: [AppSection], [SectionRail], [SplitPane], [ShellLayout], [CommandPalette] and the rest of the pieces a shell is built
/// from. See `shell.dart`.
///
/// Keys that work in every program: [AnywhereKeys]. See `anywhere_keys.dart`.
///
/// Notices: [AppNotifier] tells the person from outside the window, [NotifyWhenAway] only while no window is looked at. See `notify.dart`.
///
/// Input: [SystemKeysArea], [PointerPictureArea] and [PointerLockArea] give a view of another computer the system's keys, a pointer of
/// its own and the pointer's motion. See `input.dart`.
///
/// Whether the person is there: [personHere] says how long nobody touched the computer and tells of a lock and a sleep, [WhenAway] calls the
/// app as the person has left. See `person_here.dart`.
///
/// An icon in the tray: [AppTray], for an app that lives on with no window. See `tray.dart`.
///
/// One running app: [OneApp] says whether this start is the first, and hands a second one over to it. See `one_app.dart`.
///
/// A small window over the others for a moment: [QuickWindow]. See `quick_window.dart`.
///
/// The app started as the person signs in: [LoginStart]. See `login_start.dart`.
///
/// Playback: [PictureHost] and [PictureSurface] show a player's picture in whichever window. See `playback.dart`.
///
/// Pictures: [AppPicture] decodes pictures safely and no larger than drawn. See `pictures.dart`.
///
/// Plots: [IntensityGrid], a grid of cells drawn through a colour ramp, and [SeriesPlot], a line, an area or a band, with a range to brush.
/// See `plots.dart`.
///
/// A link between two instances: [InstanceLink] links two running instances of the app over a [LinkChannel]. See
/// `instance_link.dart`.
///
/// Links: [AppLink] opens here, in a new tab or in a window. See `links.dart`.
///
/// Licences: [addLicenses] puts those of an app's native parts on Flutter's licence page. See `licenses.dart`.
///
/// A QR code: [QrPicture]. See `qr.dart`.
///
/// A secret: [SecretText] shows and copies it, [copySecret] copies it for a while. See `secret.dart`.
///
/// Somebody else's text: [showHidden] shows what hides in it, [oneLine] makes a name of it. See `text.dart`.
///
/// Files and links: [FileDropArea], [FilePasteArea], [pickFiles], [pickFolder], [openLink], [openLinkWhen], [saveFile]. See `window_files.dart`.
library;

export 'anywhere_keys.dart';
export 'appearance.dart';
export 'command_line.dart';
export 'input.dart';
export 'instance_link.dart';
export 'licenses.dart';
export 'links.dart';
export 'login_start.dart';
export 'look.dart';
export 'measures.dart';
export 'notify.dart';
export 'one_app.dart';
export 'person_here.dart';
export 'pictures.dart';
export 'playback.dart';
export 'plots.dart';
export 'qr.dart';
export 'quick_window.dart';
export 'secret.dart';
export 'shell.dart';
export 'sign_in.dart';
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
export 'text.dart';
export 'timers.dart';
export 'tray.dart';
export 'web.dart';
export 'window_files.dart';
