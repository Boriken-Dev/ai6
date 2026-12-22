import 'package:caney/windows.dart';
import 'package:material_ui/material_ui.dart';

import '../shell/app_window.dart';
import 'chat_layout.dart';
import 'chat_region.dart';

/// The title of Moneypenny's own window.
const chatWindowTitle = 'Moneypenny | Outer Office';

/// What the window kind is called to caney.
const chatWindowKind = 'chat';

/// Why her window is not a window: the browser blocked it, which the person can undo.
const chatWindowBlockedMessage =
    'Your browser blocked Moneypenny\'s window, so she floats in the page. Allow pop-ups for '
    'this page and pop her out again.';

/// Why her window cannot open here, which nothing the person does changes, in plain words.
String chatWindowUnavailable(WebWindowFallback? why) {
  const tail = 'so Moneypenny floats in the page.';
  return switch (why) {
    WebWindowFallback.engine =>
      'This browser cannot open another window of the app, $tail',
    WebWindowFallback.frame =>
      'This page is shown inside another page, which cannot open windows of the app, $tail',
    WebWindowFallback.app => 'This page keeps the app in one window, $tail',
    WebWindowFallback.start || WebWindowFallback.windowing =>
      'This build of the app cannot open its own windows, $tail',
    null => 'This app cannot open another window here, $tail',
  };
}

/// Opens Moneypenny's own window through the [AppWindows] above the context: a native window on
/// the desktop, a browser window that is another view of the running app on the web. The window
/// draws [ChatWindowView] for the same [MoneypennyChat], the one conversation and draft the page
/// has, inside [app], the app's themed `MaterialApp`, so a menu or dialog opened there belongs to
/// that window. Where no window can open it throws [ChatWindowRefused].
ChatWindowOpener chatWindowOpener({
  required Widget Function(Widget home) app,
}) => (context, chat, onClosed) {
  final windows = AppWindows.maybeOf(context);
  final handle = windows?.open(
    WindowRequest(
      kind: chatWindowKind,
      title: chatWindowTitle,
      size: Size(chat.settings.windowWidth, chat.settings.windowHeight),
      builder: (_) => app(ChatWindowView(chat: chat)),
      onClosed: onClosed,
    ),
  );
  if (handle == null) {
    throw switch (windows?.lastRefusal) {
      WindowRefusal.blocked => const ChatWindowRefused(
        chatWindowBlockedMessage,
      ),
      _ => ChatWindowRefused(
        chatWindowUnavailable(windows?.webFallback),
        once: true,
      ),
    };
  }
  return _ChatWindow(handle);
};

class _ChatWindow implements AppWindow {
  _ChatWindow(this._handle);

  final AppWindowHandle _handle;

  @override
  void close() => _handle.close();

  @override
  void activate() => _handle.activate();
}

/// The content of her own window: the chat with Bring back and Hide. Her shortcuts work
/// here too: the main window's [ChatShell] reads every key the app receives.
class ChatWindowView extends StatelessWidget {
  const ChatWindowView({required this.chat, super.key});

  final MoneypennyChat chat;

  @override
  Widget build(BuildContext context) => Scaffold(
    body: SafeArea(
      child: ChatPanel(
        chat: chat,
        placement: ChatPlacement.away,
        inWindow: true,
      ),
    ),
  );
}
