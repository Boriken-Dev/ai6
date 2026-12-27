/// Telling the person when no window of the app is looked at: [AppNotifier] shows a notice outside the window, [NotifyWhenAway]
/// shows one only while no window is attended (`AppWindows.attended`).
///
/// On the web a notice is the page's own `Notification`, on Windows a toast, on macOS one of the notification centre and on Linux
/// one of the desktop's notification server; a phone answers [NotifyLeave.unavailable].
library;

export 'src/notify/notify.dart';
