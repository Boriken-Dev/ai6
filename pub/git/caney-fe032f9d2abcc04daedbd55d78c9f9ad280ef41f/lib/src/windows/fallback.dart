import 'dart:async';
import 'dart:convert';
import 'dart:math' show Random;
import 'dart:ui' show Size;

import 'package:flutter/foundation.dart' show immutable;

import 'app_windows.dart';

// The fallback for a window that cannot be a view of the running app: a second copy of the app, in a window another engine
// or page owns, told what to show by a WindowLaunch and reached over a WindowLink. A window the browser extension's worker opens
// is one, and so is a browser window when the browser cannot give a view of the running app one.

/// A random name for a [WindowLink], which only the page that opened a window and the window know.
String newWindowLinkId() {
  final random = Random.secure();
  return [
    for (var i = 0; i < 16; i++)
      random.nextInt(256).toRadixString(16).padLeft(2, '0'),
  ].join();
}

/// What a second copy of the app is told when it starts: which link to attach by, what to show and how it is titled.
@immutable
final class WindowLaunch {
  const WindowLaunch({
    required this.link,
    required this.kind,
    required this.title,
    this.session,
    this.args = const {},
  });

  /// The name of the [WindowLink] both ends know.
  final String link;

  /// What the window shows, as [WindowRequest.kind] named it.
  final String kind;

  final String title;

  /// A key the backend that opened the window knows the thing shown by, for one that keeps it.
  final String? session;

  /// The text arguments of [WindowRequest.args].
  final Map<String, String> args;

  /// The parameter of an address that marks it as a second copy's. Its value is [link].
  static const String parameter = 'caney_window';

  /// What marks an encoded launch as this package's.
  static const String marker = 'caney.window';

  /// The launch for [request] over the link named [link].
  factory WindowLaunch.of(
    WindowRequest request,
    String link, {
    String? session,
  }) => WindowLaunch(
    link: link,
    kind: request.kind,
    title: request.title,
    session: session,
    args: request.args,
  );

  /// The query parameters of an address that starts the app as this launch.
  Map<String, String> toQuery() => {
    parameter: link,
    'caney_kind': kind,
    'caney_title': title,
    'caney_session': ?session,
    if (args.isNotEmpty) 'caney_args': jsonEncode(args),
  };

  /// [location] with the launch's parameters added to its own.
  Uri applyTo(Uri location) => location.replace(
    queryParameters: {...location.queryParameters, ...toQuery()},
  );

  /// The launch [uri] holds, or null when it is not a second copy's address.
  static WindowLaunch? fromUri(Uri uri) {
    final query = uri.queryParameters;
    final link = query[parameter];
    if (link == null || link.isEmpty) return null;
    return WindowLaunch(
      link: link,
      kind: query['caney_kind'] ?? '',
      title: query['caney_title'] ?? '',
      session: query['caney_session'],
      args: _arguments(query['caney_args']),
    );
  }

  /// The launch as text, for a backend that hands it over as a string.
  String encode() => jsonEncode({
    'marker': marker,
    'link': link,
    'kind': kind,
    'title': title,
    if (session != null) 'session': session,
    if (args.isNotEmpty) 'args': args,
  });

  /// The launch [text] holds, or null when it is not one.
  static WindowLaunch? decode(String text) {
    try {
      final json = jsonDecode(text);
      if (json is! Map || json['marker'] != marker || json['link'] is! String) {
        return null;
      }
      return WindowLaunch(
        link: json['link'] as String,
        kind: json['kind'] is String ? json['kind'] as String : '',
        title: json['title'] is String ? json['title'] as String : '',
        session: json['session'] is String ? json['session'] as String : null,
        args: _arguments(json['args']),
      );
    } on FormatException {
      return null;
    }
  }

  static Map<String, String> _arguments(Object? raw) {
    Object? value = raw;
    if (raw is String) {
      try {
        value = jsonDecode(raw);
      } on FormatException {
        return const {};
      }
    }
    return {
      if (value is Map)
        for (final MapEntry(:key, :value) in value.entries)
          if (key is String && value is String) key: value,
    };
  }

  @override
  bool operator ==(Object other) =>
      other is WindowLaunch &&
      other.link == link &&
      other.kind == kind &&
      other.title == title &&
      other.session == session &&
      _same(other.args, args);

  @override
  int get hashCode => Object.hash(link, kind, title, session, args.length);

  static bool _same(Map<String, String> a, Map<String, String> b) =>
      a.length == b.length && a.entries.every((e) => b[e.key] == e.value);
}

/// A duplex channel of JSON objects between the page that opened a window and the window, which are the only two that know
/// its name.
abstract interface class WindowLink {
  /// What the other end sent.
  Stream<Map<String, Object?>> get messages;

  /// Sends [message] to the other end.
  void send(Map<String, Object?> message);

  /// Lets go of the channel; the other end is not told.
  Future<void> close();
}

/// A [WindowLink] over a channel that carries text.
abstract class StringWindowLink implements WindowLink {
  final _messages = StreamController<Map<String, Object?>>.broadcast();
  bool _closed = false;

  @override
  Stream<Map<String, Object?>> get messages => _messages.stream;

  /// Puts [text] on the channel.
  void write(String text);

  /// Lets go of the channel itself.
  Future<void> release();

  /// A text that came off the channel; what is not a JSON object is dropped.
  void receive(String? text) {
    if (text == null || _closed) return;
    try {
      final decoded = jsonDecode(text);
      if (decoded is Map<String, Object?>) _messages.add(decoded);
    } on FormatException {
      // Not ours.
    }
  }

  @override
  void send(Map<String, Object?> message) {
    if (!_closed) write(jsonEncode(message));
  }

  @override
  Future<void> close() async {
    if (_closed) return;
    _closed = true;
    await release();
    await _messages.close();
  }
}

/// Two [WindowLink]s joined in memory, for tests and for windows of one process.
final class MemoryWindowLink implements WindowLink {
  MemoryWindowLink._();

  /// Both ends of one channel.
  static (MemoryWindowLink, MemoryWindowLink) pair() {
    final a = MemoryWindowLink._();
    final b = MemoryWindowLink._();
    a._other = b;
    b._other = a;
    return (a, b);
  }

  late final MemoryWindowLink _other;
  final _messages = StreamController<Map<String, Object?>>.broadcast();
  bool _closed = false;

  @override
  Stream<Map<String, Object?>> get messages => _messages.stream;

  @override
  void send(Map<String, Object?> message) {
    if (_closed || _other._closed) return;
    // The text is what a real channel carries: both ends get their own copy.
    final copy = jsonDecode(jsonEncode(message)) as Map<String, Object?>;
    scheduleMicrotask(() {
      if (!_other._closed) _other._messages.add(copy);
    });
  }

  @override
  Future<void> close() async {
    if (_closed) return;
    _closed = true;
    await _messages.close();
  }
}

/// What the browser extension's worker, or another host that owns windows, does for a second copy of the app: it opens a window
/// at the app's own page and tells when it has gone.
abstract interface class WindowBackend {
  /// Who this page is to the backend; only the page named `panel` opens windows.
  String get client;

  /// Opens a window for [launch], [size] big, and returns its id.
  Future<int> open(WindowLaunch launch, Size size);

  /// Brings the window of the link [link] to the front.
  Future<void> focus(String link);

  /// Closes the window of the link [link].
  Future<void> close(String link);

  /// The id of each window as it goes.
  Stream<int> get closed;
}

/// A window of a [WindowBackend]; [opened] completes when the backend has made it.
final class BackendWindow implements AppWindowHandle {
  BackendWindow._(
    this.request,
    this.id,
    this._link,
    this._backend,
    this._launch,
    Size size,
  ) : _size = size,
      _title = request.title;

  @override
  final String id;

  @override
  final WindowRequest request;

  final WindowLink _link;
  final WindowBackend _backend;
  final WindowLaunch _launch;
  final _closed = Completer<void>();
  final _opened = Completer<void>();
  StreamSubscription<int>? _listen;
  int? _windowId;
  String _title;
  Size _size;

  /// Completes when the backend opened the window, and with an error when it did not.
  Future<void> get opened => _opened.future;

  /// The backend's id of the window, once [opened].
  int? get windowId => _windowId;

  @override
  WindowPlacement get placement => WindowPlacement.window;

  @override
  String get title => _title;

  @override
  Size get size => _closed.isCompleted ? Size.zero : _size;

  @override
  bool get isClosed => _closed.isCompleted;

  @override
  Future<void> get closed => _closed.future;

  @override
  WindowLink get link => _link;

  // The window is the backend's own: its title and size are what it gave.
  @override
  void setTitle(String title) => _title = title;

  @override
  void setSize(Size size) => _size = size;

  @override
  void activate() {
    if (!isClosed) {
      unawaited(_backend.focus(_launch.link).catchError((Object _) {}));
    }
  }

  @override
  void close() => unawaited(_close());

  bool _closing = false;

  Future<void> _close() async {
    if (isClosed || _closing) return;
    _closing = true;
    try {
      await _backend.close(_launch.link);
    } on Object {
      // A window already gone has nothing to close.
    }
    await _gone();
  }

  Future<void> _gone() async {
    if (_closed.isCompleted) return;
    unawaited(_listen?.cancel());
    _closed.complete();
    if (!_opened.isCompleted) _opened.complete();
    request.onClosed?.call();
    await _link.close();
  }
}

/// Windows of a [WindowBackend], each a second copy of the app that shows what it is sent over a [WindowLink].
final class BackendWindows extends AppWindowList {
  BackendWindows(
    this.backend, {
    required this.linkFor,
    String Function()? newLinkId,
  }) : _newLinkId = newLinkId ?? newWindowLinkId;

  final WindowBackend backend;

  /// This end of the channel named by a link id.
  final WindowLink Function(String id) linkFor;
  final String Function() _newLinkId;
  var _next = 0;

  @override
  bool get available => backend.client == 'panel';

  /// The window is made by the backend after this returns: wait for [BackendWindow.opened] to know it did.
  @override
  BackendWindow? open(WindowRequest request) {
    if (request.placement == WindowPlacement.inline) {
      return refuse(WindowRefusal.inline);
    }
    if (!available) return refuse(WindowRefusal.unavailable);
    final id = _newLinkId();
    final launch = WindowLaunch.of(request, id);
    final window = BackendWindow._(
      request,
      'window-${_next++}',
      linkFor(id),
      backend,
      launch,
      request.size,
    );
    window._listen = backend.closed
        .where((each) => each == window._windowId)
        .listen((_) => unawaited(window._gone()));
    unawaited(_start(window, launch, request.size));
    return track(window);
  }

  Future<void> _start(
    BackendWindow window,
    WindowLaunch launch,
    Size size,
  ) async {
    try {
      window._windowId = await backend.open(launch, size);
      if (!window._opened.isCompleted) window._opened.complete();
    } on Object catch (error, stack) {
      if (!window._opened.isCompleted) {
        window._opened.completeError(
          StateError('The window did not open: $error'),
          stack,
        );
      }
      await window._gone();
    }
  }
}

/// The prefix of the name of the channel a window's [WindowLink] uses where a channel has a name: no other page of the origin
/// opens one of that name by chance.
const String windowLinkChannelPrefix = 'caney.window/';
