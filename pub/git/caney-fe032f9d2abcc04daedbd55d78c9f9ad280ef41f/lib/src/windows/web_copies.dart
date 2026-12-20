import 'dart:async';
import 'dart:js_interop';
import 'dart:ui' show Size;

import 'package:web/web.dart' as web;

import 'app_windows.dart';
import 'fallback.dart';

// The fallback: another window is a second copy of the app at an address, which is told what to show by the address's query
// (a WindowLaunch) and reaches the page that opened it over a BroadcastChannel only the two know the name of.

/// A [WindowLink] over a `BroadcastChannel`, which reaches every page of the same origin that opened one of that name: the page
/// that opened a window and the window, which are the only two that know the name.
final class BroadcastWindowLink extends StringWindowLink {
  BroadcastWindowLink(String id)
    : _channel = web.BroadcastChannel('$windowLinkChannelPrefix$id') {
    _channel.onmessage = ((web.MessageEvent event) {
      final data = event.data;
      receive(data.isA<JSString>() ? (data as JSString).toDart : null);
    }).toJS;
  }

  final web.BroadcastChannel _channel;

  @override
  void write(String text) => _channel.postMessage(text.toJS);

  @override
  Future<void> release() async => _channel.close();
}

final class _CopyWindow implements AppWindowHandle {
  _CopyWindow(this.id, this.request, this.link, this.window)
    : _title = request.title,
      _size = request.size {
    // A page that goes away says nothing to a channel, so whether it is still there is asked.
    _poll = Timer.periodic(const Duration(milliseconds: 500), (_) {
      if (window.closed) unawaited(_gone());
    });
    // The page that opened the window going away is not said by a channel either, so the window is told.
    web.window.addEventListener('pagehide', _leaving);
  }

  late final JSFunction _leaving = ((web.Event _) {
    link.send({
      't': 'ended',
      'reason': 'The page that opened this window was closed',
    });
  }).toJS;

  @override
  final String id;

  @override
  final WindowRequest request;

  @override
  final BroadcastWindowLink link;

  final web.Window window;
  final _closed = Completer<void>();
  late final Timer _poll;
  String _title;
  Size _size;

  @override
  WindowPlacement get placement => request.placement == WindowPlacement.tab
      ? WindowPlacement.tab
      : WindowPlacement.window;

  @override
  String get title => _title;

  @override
  Size get size => _closed.isCompleted ? Size.zero : _size;

  @override
  bool get isClosed => _closed.isCompleted;

  @override
  Future<void> get closed => _closed.future;

  // The window is of this page's origin, so its document can be reached; a window that has not loaded yet sets its own on start.
  @override
  void setTitle(String title) {
    _title = title;
    try {
      window.document.title = title;
    } on Object {
      // A window that went, or that no longer is of this origin, keeps the title it has.
    }
  }

  // The browser sizes its own windows: this is the size the window was asked for.
  @override
  void setSize(Size size) => _size = size;

  @override
  void activate() {
    if (!isClosed) window.focus();
  }

  @override
  void close() {
    if (isClosed) return;
    if (!window.closed) window.close();
    unawaited(_gone());
  }

  Future<void> _gone() async {
    if (_closed.isCompleted) return;
    _poll.cancel();
    web.window.removeEventListener('pagehide', _leaving);
    _closed.complete();
    request.onClosed?.call();
    await link.close();
  }
}

/// Windows that are second copies of the app, one browser window each, told what to show by their address and reached over a
/// [BroadcastWindowLink].
final class CopyWindows extends AppWindowList {
  var _next = 0;

  @override
  bool get available =>
      web.window.location.protocol == 'http:' ||
      web.window.location.protocol == 'https:';

  @override
  AppWindowHandle? open(WindowRequest request) {
    if (request.placement == WindowPlacement.inline) {
      return refuse(WindowRefusal.inline);
    }
    final location = request.location;
    if (!available || location == null) {
      return refuse(WindowRefusal.unavailable);
    }
    final id = newWindowLinkId();
    final link = BroadcastWindowLink(id);
    final address = WindowLaunch.of(
      request,
      id,
    ).applyTo(Uri.base.resolveUri(location));
    final features = request.placement == WindowPlacement.tab
        ? ''
        : 'popup=yes,width=${request.size.width.round()},height=${request.size.height.round()}';
    // Called inside the person's click, so that the browser lets it open.
    final window = web.window.open(
      address.toString(),
      'caney-copy-${_next++}',
      features,
    );
    if (window == null || window.closed) {
      unawaited(link.close());
      return refuse(WindowRefusal.blocked);
    }
    return track(_CopyWindow('window-${_next - 1}', request, link, window));
  }
}

/// The launch this page was started with when it is a second copy of an app, from its address; null for the app itself.
WindowLaunch? currentWindowLaunch() => WindowLaunch.fromUri(Uri.base);

/// This page's end of the link to the page that opened it.
WindowLink connectWindowLink(WindowLaunch launch) =>
    BroadcastWindowLink(launch.link);

/// Sets the title the launch names.
void prepareCopyWindow(WindowLaunch launch) =>
    web.document.title = launch.title;

/// Closes this page, which only a window another page opened may do.
void closeCopyWindow() => web.window.close();

/// Whether this page is a second copy whose opener has closed, or was never there.
bool get copyOpenerGone {
  final opener = web.window.opener;
  return opener == null || (opener as web.Window).closed;
}
