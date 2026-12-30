import 'package:caney/windows.dart';
import 'package:material_ui/material_ui.dart';

import '../shell/app_window.dart';
import 'chat_layout.dart';
import 'chat_region.dart';

/// The title of Moneypenny's own window.
const chatWindowTitle = 'Moneypenny | Outer Office';

/// What the window kind is called to caney.
const chatWindowKind = 'chat';

/// Why a page cannot open her window, which nothing the person does changes, in plain words:
/// what caney's "A window cannot be opened here." does not say. A browser that blocked the
/// window is said in caney's words alone.
String chatWindowUnavailable(WebWindowFallback why) => switch (why) {
  WebWindowFallback.engine =>
    'This browser cannot open another window of the app.',
  WebWindowFallback.frame => 'This page is shown inside another page, which cannot open windows of the app.',
  WebWindowFallback.app => 'This page keeps the app in one window.',
  WebWindowFallback.start || WebWindowFallback.windowing =>
    'This build of the app cannot open its own windows.',
};

/// Opens Moneypenny's own window through the [AppWindows] above the context: a native window on
/// the desktop, a browser window that is another view of the running app on the web. The window
/// draws [ChatWindowView] for the same [MoneypennyChat], the one conversation and draft the page
/// has, inside [app], the app's themed `MaterialApp`, so a menu or dialog opened there belongs to
/// that window. Where no window can open it throws [ChatWindowRefused].
ChatWindowOpener chatWindowOpener({
  required Widget Function(Widget home) app,
}) => (context, chat, onClosed) {
  final windows = AppWindows.maybeOf(context);
  // Windows draws a frame while it makes a window, and that frame asks for hers again: the one
  // being made is listed already.
  final making = windows?.windows
      .where(
        (window) => switch (window.request) {
          _ChatRequest(chat: final shown) =>
            identical(shown, chat) && !window.isClosed,
          _ => false,
        },
      )
      .firstOrNull;
  final handle =
      making ??
      windows?.open(
        _ChatRequest(
          chat: chat,
          size: Size(chat.settings.windowWidth, chat.settings.windowHeight),
          builder: (_) => app(ChatWindowView(chat: chat)),
          onClosed: onClosed,
        ),
      );
  if (handle == null) {
    final why = windows?.lastRefusal;
    throw ChatWindowRefused(
      why,
      detail: switch (windows?.webFallback) {
        final reason? when why != WindowRefusal.blocked =>
          chatWindowUnavailable(reason),
        _ => null,
      },
    );
  }
  return _ChatWindow(handle);
};

/// The request of [chat]'s own window.
class _ChatRequest extends WindowRequest {
  const _ChatRequest({
    required this.chat,
    required super.size,
    required super.builder,
    super.onClosed,
  }) : super(kind: chatWindowKind, title: chatWindowTitle);

  final MoneypennyChat chat;
}

class _ChatWindow implements AppWindow {
  _ChatWindow(this._handle);

  final AppWindowHandle _handle;

  @override
  bool get isClosed => _handle.isClosed;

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
