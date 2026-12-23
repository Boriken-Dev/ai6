/// Telling the person when no window of the app is looked at: [AppNotifier] shows a notice outside the window, [NotifyWhenAway]
/// shows one only while no window is attended (`AppWindows.attended`).
///
/// On the web a notice is the page's own `Notification`; every other platform answers [NotifyLeave.unavailable] for now.
library;

export 'src/notify/notify.dart';
