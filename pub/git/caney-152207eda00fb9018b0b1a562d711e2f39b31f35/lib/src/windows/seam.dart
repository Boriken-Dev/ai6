// The one file that reaches Flutter's windowing API, which marks every class `@internal` and promises to break in any release: a
// change of the SDK is absorbed here, and `test/window_seam_test.dart` fails when another file imports it.
//
// It holds both ways a window is made: a native one (Flutter's own owner on Windows, Linux and macOS) and a browser one
// ([WebWindowingOwner], which the web file feeds with a [ViewWindowFactory]). It names no browser type and no `dart:io` one.
// ignore_for_file: invalid_use_of_internal_member
import 'dart:async';
import 'dart:ui' show Display, FlutterView;

// The windowing API is not exported; `implementation_imports` is the price of using it before it is stable.
// ignore: implementation_imports
import 'package:flutter/src/foundation/_features.dart' show isWindowingEnabled;
// ignore: implementation_imports
import 'package:flutter/src/widgets/_window.dart';
import 'package:flutter/widgets.dart';

import '../main_view.dart';
import 'app_end.dart';
import 'app_life.dart';
import 'app_windows.dart';
import 'close_guard.dart' show closeGuards;
import 'ending_area.dart';
import 'main_end_io.dart' if (dart.library.js_interop) 'main_end_web.dart';
import 'main_keeper.dart';
import 'main_window.dart';
import 'view_backend.dart';
import 'window_fullscreen.dart';
import 'window_places.dart';

/// Whether this build has Flutter's windowing feature on (`flutter config --enable-windowing`, or `FLUTTER_WINDOWING`).
bool get windowingEnabled => isWindowingEnabled;

/// Closing a window of this engine closes only that window; the main window is not one of them.
final class _Delegate with WindowControllerDelegate {
  _Delegate(this.onClose, this.onGone);

  final void Function() onClose, onGone;

  // A browser has asked already, by the time it says that the window goes.
  @override
  void onWindowCloseRequested(WindowController controller) =>
      controller is _ViewWindowController
      ? onClose()
      : _askThen(controller, controller.rootView.viewId, onClose);

  @override
  void onWindowDestroyed() {
    super.onWindowDestroyed();
    onGone();
  }
}

void _askThen(WindowController controller, int? view, VoidCallback close) {
  unawaited(
    closeGuards.mayClose(view).then((may) {
      if (may && !controller.isDestroyed) close();
    }),
  );
  _wakeGtk();
}

// GTK calls this outside the engine's tasks, and what a future does next runs only after one: a timer makes one, where an app with
// nothing to do would leave its window open.
void _wakeGtk() => Zone.root.createTimer(Duration.zero, () {});

final _delegates = Expando<WindowControllerDelegate>();

/// Tells the window [context] is drawn in what the system does when a person closes it.
@visibleForTesting
void closeAsPerson(BuildContext context) {
  final window = WindowScope.of(context) as WindowController;
  _delegates[window]!.onWindowCloseRequested(window);
}

/// Destroys the window [context] is drawn in with nothing asked, as the engine does with each window that is left as it ends.
@visibleForTesting
void destroyAsEngine(BuildContext context) =>
    (WindowScope.of(context) as WindowController).destroy();

/// The title the system has of the window [context] is drawn in.
@visibleForTesting
String windowTitleOf(BuildContext context) =>
    (WindowScope.of(context) as WindowController).title;

/// Gives the window [context] is drawn in another size, as a person dragging its edge does.
@visibleForTesting
void resizeAsPerson(BuildContext context, Size size) =>
    (WindowScope.of(context) as WindowController).setSize(size);

/// Brings the window [context] is drawn in to the front, where a controller made it. The main window is waited for where it was hidden: it is
/// on the screen then, in front or not.
Future<void>? activateWindowOf(BuildContext context) {
  if (WindowScope.maybeOf(context) case final WindowController window
      when !window.isDestroyed) {
    final main = appLife.main;
    if (main != null &&
        !main.shown.value &&
        window.rootView.viewId == main.view) {
      return main.raise();
    }
    window.activate();
  }
  return null;
}

/// A controller's window, for its place to be kept.
final class _Placed implements PlacedWindow {
  _Placed(this._window, [this._main]);

  // Of the main window alone.
  final MainKeeper? _main;

  final WindowController _window;

  @override
  int get view => switch (_window) {
    final _ViewWindowController web => web._backend.viewId,
    _ => _window.rootView.viewId,
  };
  @override
  bool get isGone => _window.isDestroyed;
  @override
  Size get size => _window.contentSize;
  @override
  bool get isMaximized => _window.isMaximized;
  @override
  bool get isMinimized => _window.isMinimized;
  @override
  bool get isFullscreen => _window.isFullscreen;
  @override
  void maximize() => _window.setMaximized(true);
  @override
  void whenShown(VoidCallback work) =>
      _main == null ? work() : _main.whenShown(work);
  @override
  void addListener(VoidCallback listener) => _window.addListener(listener);
  @override
  void removeListener(VoidCallback listener) =>
      _window.removeListener(listener);
}

final class _FlutterWindow implements AppWindowHandle {
  _FlutterWindow({
    required this.id,
    required this.request,
    required this.owner,
    required this.tab,
  }) {
    final delegate = _Delegate(close, _gone);
    // A browser gives a tab the size of its own window.
    final places = tab ? null : owner._places;
    controller = WindowController(
      size: places?.sizeFor(request.kind, request.size) ?? request.size,
      title: request.title,
      delegate: delegate,
    );
    _delegates[controller] = delegate;
    _kept = places?.add(request.kind, _Placed(controller));
    entry = WindowEntry(
      controller: controller,
      builder: (context) =>
          EndingArea(child: Builder(builder: request.builder)),
    );
  }

  @override
  final String id;

  @override
  final WindowRequest request;

  final FlutterWindows owner;
  final bool tab;
  late final WindowController controller;
  late final WindowEntry entry;
  KeptWindow? _kept;
  final _closed = Completer<void>();

  @override
  WindowPlacement get placement =>
      tab ? WindowPlacement.tab : WindowPlacement.window;

  @override
  String get title => _closed.isCompleted || controller.isDestroyed
      ? request.title
      : controller.title;

  @override
  Size get size => _closed.isCompleted || controller.isDestroyed
      ? Size.zero
      : controller.contentSize;

  @override
  bool get isClosed => _closed.isCompleted;

  @override
  Future<void> get closed => _closed.future;

  @override
  void setTitle(String title) {
    if (!_closed.isCompleted && !controller.isDestroyed) {
      controller.setTitle(title);
    }
  }

  @override
  void setSize(Size size) {
    if (!_closed.isCompleted && !controller.isDestroyed) {
      controller.setSize(size);
    }
  }

  @override
  void activate() {
    if (!_closed.isCompleted && !controller.isDestroyed) controller.activate();
  }

  // The registry lets go of a window before its native window is destroyed.
  @override
  void close() {
    if (_closed.isCompleted) return;
    _kept?.end();
    owner._registry.unregister(entry);
    if (!controller.isDestroyed) controller.destroy();
    _gone();
  }

  void _gone() {
    if (_closed.isCompleted) return;
    _kept?.end();
    owner._registry.unregister(entry);
    _closed.complete();
    // The window's widget leaves the tree in the frame this change draws, and only then may the controller go.
    unawaited(
      WidgetsBinding.instance.endOfFrame.then((_) => controller.dispose()),
    );
    owner.untrack(this);
    try {
      request.onClosed?.call();
    } catch (error, stack) {
      FlutterError.reportError(
        FlutterErrorDetails(
          exception: error,
          stack: stack,
          library: 'caney',
          context: ErrorDescription('while running a window\'s onClosed'),
        ),
      );
    }
  }
}

/// Windows of this engine over Flutter's multi-window API: each is a [WindowController] drawn from a [WindowRegistry], so what a
/// window shows is built in this isolate from the objects the main window holds, with no copy and no connection of its own.
///
/// On the desktop the controllers are native windows. On the web, once [installWebWindowingOwner] ran, they are browser windows
/// holding a view of the running app.
final class FlutterWindows extends AppWindowList {
  /// Windows drawn beside the app by [host], which the stock runner's one view needs.
  FlutterWindows([WindowPlaces? places])
    : _registry = WindowRegistry(),
      _places = places == null ? null : keeperOf(places),
      _main = null,
      _ownsViews = true;

  /// Windows registered in [registry], which a [WindowManager] above them draws.
  FlutterWindows._managed(this._registry, this._places, this._main)
    : _ownsViews = false;

  final MainKeeper? _main;

  @override
  MainWindowHandle? get main => _main?.isGone ?? true ? null : _main;

  final WindowRegistry _registry;
  final PlaceKeeper? _places;
  final bool _ownsViews;
  var _next = 0;

  @override
  bool get available => isWindowingEnabled;

  @override
  AppWindowHandle? open(WindowRequest request) {
    if (request.placement == WindowPlacement.inline) {
      return refuse(WindowRefusal.inline);
    }
    if (!available) return refuse(WindowRefusal.unavailable);
    final owner = WidgetsBinding.instance.windowingOwner;
    final web = owner is WebWindowingOwner ? owner : null;
    web?.openAsTab = request.placement == WindowPlacement.tab;
    final _FlutterWindow window;
    try {
      window = _FlutterWindow(
        id: 'window-${_next++}',
        request: request,
        owner: this,
        tab: web?.openAsTab ?? false,
      );
    } on WindowBlockedException {
      return refuse(WindowRefusal.blocked);
    } on UnsupportedError {
      return refuse(WindowRefusal.unavailable);
    } finally {
      web?.openAsTab = false;
    }
    _registry.register(window.entry);
    return track(window);
  }

  /// The place the windows are drawn: beside the app, in the same view tree, so that they see what is above it.
  @override
  Widget host(Widget app) => _ownsViews
      ? ViewAnchor(
          view: _Views(registry: _registry),
          child: app,
        )
      : app;
}

/// The window of a `QuickWindow`: Flutter's own, in none of the app's lists.
final class QuickView {
  QuickView._(this._registry, this._controller, this._entry, this._onChanged);

  final WindowRegistry _registry;
  final WindowController _controller;
  final WindowEntry _entry;
  final VoidCallback _onChanged;
  late final void Function()? _unhearCloses;
  bool _gone = false;

  late final int view = _controller.rootView.viewId;

  bool get isGone => _gone;

  /// Whether it has the keyboard.
  bool get isActive => !_controller.isDestroyed && _controller.isActivated;

  /// Flutter's own way to the front: `QuickShow` does it otherwise on a system.
  void activate() {
    if (!_controller.isDestroyed) _controller.activate();
  }

  /// Gives it this size and no other.
  void resize(Size size) {
    if (_controller.isDestroyed) return;
    _controller
      ..setConstraints(BoxConstraints.tight(size))
      ..setSize(size);
  }

  void dispose() {
    if (_gone) return;
    _gone = true;
    _unhearCloses?.call();
    _controller.removeListener(_onChanged);
    _registry.unregister(_entry);
    if (!_controller.isDestroyed) _controller.destroy();
    // As with every window: its widget has to leave the tree first.
    unawaited(
      WidgetsBinding.instance.endOfFrame.then((_) => _controller.dispose()),
    );
  }
}

/// Makes the window of a quick window beside those of [windows]; null where the app has no windows of its own.
QuickView? quickViewIn(
  AppWindows windows, {
  required String title,
  required Size size,
  required WidgetBuilder builder,
  required VoidCallback onChanged,
  required VoidCallback onCloseRequested,
  required VoidCallback onGone,
}) {
  if (windows is! FlutterWindows ||
      !windows.available ||
      WidgetsBinding.instance.windowingOwner is WebWindowingOwner) {
    return null;
  }
  QuickView? quick;
  final WindowController controller;
  final delegate = _QuickDelegate(onCloseRequested, () {
    quick?.dispose();
    onGone();
  });
  try {
    controller = WindowController(size: size, title: title, delegate: delegate);
  } on UnsupportedError {
    return null;
  }
  _delegates[controller] = delegate;
  final entry = WindowEntry(
    controller: controller,
    builder: (context) => EndingArea(child: Builder(builder: builder)),
  );
  quick = QuickView._(windows._registry, controller, entry, onChanged)
    .._unhearCloses = hearCloses(controller.rootView.viewId, onCloseRequested);
  controller.addListener(onChanged);
  windows._registry.register(entry);
  return quick;
}

final class _QuickDelegate with WindowControllerDelegate {
  _QuickDelegate(this.onClose, this.onGone);

  final VoidCallback onClose, onGone;

  @override
  void onWindowCloseRequested(WindowController controller) => onClose();

  @override
  void onWindowDestroyed() {
    super.onWindowDestroyed();
    onGone();
  }
}

/// The views of the registered windows, as the engine's own views of them are found: a view a browser window made is the
/// engine's a moment after `addView`, and known to the framework by its metrics.
final class _Views extends StatefulWidget {
  const _Views({required this.registry});

  final WindowRegistry registry;

  @override
  State<_Views> createState() => _ViewsState();
}

final class _ViewsState extends State<_Views> with WidgetsBindingObserver {
  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);
  }

  @override
  void dispose() {
    WidgetsBinding.instance.removeObserver(this);
    super.dispose();
  }

  @override
  void didChangeMetrics() => setState(() {});

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: widget.registry,
    builder: (context, _) => ViewCollection(
      views: [
        for (final entry in widget.registry.windows)
          if (_ready(entry.controller))
            Window(
              key: ObjectKey(entry),
              controller: entry.controller,
              child: entry.builder(context),
            ),
      ],
    ),
  );
}

bool _ready(BaseWindowController controller) =>
    controller is! _ViewWindowController || controller.viewReady;

/// The root of an app whose main window is made by Dart, as Flutter's [WindowManager] does, with the app's windows drawn beside
/// it by the same manager. [builder] draws the main window's content and gets the app's [AppWindows].
///
/// Closing the main window runs [onMainClosed], by default exits the app.
Widget managedWindowsRoot({
  required Size size,
  required String title,
  required Widget Function(BuildContext context, AppWindows windows) builder,
  VoidCallback? onMainClosed,
  WindowPlaces? places,
  bool startShown = true,
  MainClosing closing = MainClosing.quits,
  bool minimizeHides = false,
  Future<void> Function()? lastWork,
}) => _ManagedRoot(
  lastWork: lastWork,
  size: size,
  title: title,
  startShown: startShown,
  closing: closing,
  minimizeHides: minimizeHides,
  builder: builder,
  onMainClosed: onMainClosed,
  places: places == null ? null : keeperOf(places),
);

final class _ManagedRoot extends StatefulWidget {
  const _ManagedRoot({
    required this.size,
    required this.title,
    required this.builder,
    required this.onMainClosed,
    required this.places,
    required this.startShown,
    required this.closing,
    required this.minimizeHides,
    required this.lastWork,
  });

  final Future<void> Function()? lastWork;
  final bool startShown, minimizeHides;

  /// The first values of what the keeper keeps.
  final MainClosing closing;
  final Size size;
  final String title;
  final Widget Function(BuildContext context, AppWindows windows) builder;
  final VoidCallback? onMainClosed;
  final PlaceKeeper? places;

  @override
  State<_ManagedRoot> createState() => _ManagedRootState();
}

final class _MainDelegate with WindowControllerDelegate {
  _MainDelegate(this.onClosed, this.settle, this.hide, this.gone);

  final VoidCallback? onClosed;
  final VoidCallback gone;

  /// Keeps where the windows are, before the app may end.
  final Future<void> Function() settle;

  /// Hides the window where closing does that, and says whether it did: nothing is asked, since nothing ends.
  final bool Function() hide;

  // The app goes with its main window, unless it said otherwise, and every other window with the app.
  @override
  void onWindowCloseRequested(WindowController controller) {
    if (!appLife.isEnding && hide()) return;
    if (onClosed == null || appLife.isEnding) {
      unawaited(appLife.quit());
      _wakeGtk();
      return;
    }
    _askThen(controller, controller.rootView.viewId, () async {
      mainIsGoing = true;
      await settle();
      if (!controller.isDestroyed) controller.destroy();
    });
  }

  @override
  void onWindowDestroyed() {
    super.onWindowDestroyed();
    mainIsGoing = true;
    gone();
    if (onClosed != null) {
      onClosed!();
    } else {
      // Where nobody closed it, the engine is ending and takes it down: `exitApplication` asks nothing before that.
      appEnd.settleAtOnce();
      unawaited(appLife.exit());
    }
  }
}

final class _ManagedRootState extends State<_ManagedRoot> {
  late final WindowController _main;
  late final MainKeeper _keeper;
  late final KeptWindow? _kept;

  Future<void> _settle() async {
    _kept?.end();
    await widget.places?.settle().timeout(
      const Duration(seconds: 2),
      onTimeout: () {},
    );
  }

  @override
  void initState() {
    super.initState();
    final delegate = _MainDelegate(
      widget.onMainClosed,
      _settle,
      () => _keeper.hideForClosing(),
      () => _keeper.gone(),
    );
    _main = WindowController(
      size: widget.places?.sizeFor(null, widget.size) ?? widget.size,
      title: widget.title,
      delegate: delegate,
    );
    _delegates[_main] = delegate;
    dartMainView = _mainView = _main.rootView.viewId;
    mainIsGoing = false;
    _keeper = MainKeeper(
      view: _mainView!,
      isMinimized: () => !_main.isDestroyed && _main.isMinimized,
      minimizeWindow: () {
        if (!_main.isDestroyed) _main.setMinimized(true);
      },
      title: widget.title,
      titleWindow: (title) {
        if (!_main.isDestroyed) _main.setTitle(title);
      },
      startShown: widget.startShown,
      closing: widget.closing,
      minimizeHides: widget.minimizeHides,
      closes: widget.onMainClosed != null,
    );
    _main.addListener(_keeper.changed);
    _kept = widget.places?.add(null, _Placed(_main, _keeper));
    _unhearCloses = hearCloses(
      _mainView!,
      () => delegate.onWindowCloseRequested(_main),
      heeds: () => _keeper.minimizeHides,
      minimized: _keeper.minimizedByPerson,
    );
    appLife.hearSystem();
    _describeEnd();
    // Asked while there is a window to tell the thread by: an app that lives on may have none as work is added.
    watchEngineEnd(appEnd.engineEnds);
  }

  int? _mainView;
  void Function()? _unwatchEnd, _unhearCloses;

  void _describeEnd() {
    appLife.lastWork = widget.lastWork;
    // The system's own end of an app that has no last work is let be.
    if (widget.lastWork != null) {
      _unwatchEnd ??= watchSessionEnd(_mainView!, appLife.sessionEnds);
    }
  }

  @override
  void didUpdateWidget(_ManagedRoot oldWidget) {
    super.didUpdateWidget(oldWidget);
    _describeEnd();
  }

  @override
  void dispose() {
    _unwatchEnd?.call();
    _unhearCloses?.call();
    appLife.forget();
    if (dartMainView == _mainView) dartMainView = null;
    _kept?.end();
    _main.removeListener(_keeper.changed);
    _keeper.dispose();
    _main.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => WindowManager(
    initialWindows: [
      WindowEntry(
        controller: _main,
        builder: (context) => _ManagedScope(
          builder: widget.builder,
          places: widget.places,
          keeper: _keeper,
        ),
      ),
    ],
  );
}

final class _ManagedScope extends StatefulWidget {
  const _ManagedScope({
    required this.builder,
    required this.places,
    required this.keeper,
  });

  final MainKeeper keeper;
  final PlaceKeeper? places;
  final Widget Function(BuildContext context, AppWindows windows) builder;

  @override
  State<_ManagedScope> createState() => _ManagedScopeState();
}

final class _ManagedScopeState extends State<_ManagedScope> {
  FlutterWindows? _windows;

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    if (_windows != null) return;
    _windows = FlutterWindows._managed(
      WindowRegistry.of(context),
      widget.places,
      widget.keeper,
    )..addListener(_count);
    widget.keeper.shown.addListener(_count);
    _count();
  }

  void _count() => appLife.unseen.value =
      !widget.keeper.shown.value && _windows!.windows.isEmpty;

  @override
  void dispose() {
    widget.keeper.shown.removeListener(_count);
    _windows
      ?..removeListener(_count)
      ..dispose();
    appLife.unseen.value = false;
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final windows = _windows!;
    return AppWindowsScope(
      windows: windows,
      child: EndingArea(
        child: Builder(builder: (context) => widget.builder(context, windows)),
      ),
    );
  }
}

final _fullscreens = Expando<_NativeFullscreen>();

/// The full screen of the native window [context] is drawn in, one object for each window, or null when no controller made that
/// window.
WindowFullscreen? nativeFullscreenOf(BuildContext context) =>
    switch (WindowScope.maybeOf(context)) {
      final WindowController window =>
        _fullscreens[window] ??= _NativeFullscreen(window),
      _ => null,
    };

final class _NativeFullscreen extends ChangeNotifier
    implements WindowFullscreen {
  _NativeFullscreen(this._window);

  final WindowController _window;
  bool _told = false;

  @override
  bool get value => !_window.isDestroyed && _window.isFullscreen;

  @override
  void request(bool on, {Display? display}) {
    if (_window.isDestroyed) return;
    _window.setFullscreen(on, display: display);
    _tell();
  }

  // On Windows the controller tells of the new size while the window still says its old state, and says nothing after: so the
  // state is read again once the call that made the change is over.
  void _changed() {
    _tell();
    WidgetsBinding.instance
      ..addPostFrameCallback((_) => _tell())
      ..ensureVisualUpdate();
  }

  void _tell() {
    if (!hasListeners || value == _told) return;
    _told = value;
    notifyListeners();
  }

  @override
  void addListener(VoidCallback listener) {
    if (!hasListeners) {
      _told = value;
      _window.addListener(_changed);
    }
    super.addListener(listener);
  }

  @override
  void removeListener(VoidCallback listener) {
    super.removeListener(listener);
    if (!hasListeners) _window.removeListener(_changed);
  }
}

/// Installs a [WebWindowingOwner] over [factory] as the binding's [WindowingOwner], where the default is none; one already
/// installed stays.
void installWebWindowingOwner(ViewWindowFactory factory) {
  final binding = WidgetsBinding.instance;
  if (binding.windowingOwner is! WebWindowingOwner) {
    binding.windowingOwner = WebWindowingOwner(factory);
  }
}

/// The windowing owner of a browser: [WindowController] opens a browser window with a view of the running app in it.
///
/// Flutter has none for the web (`_window_web.dart` returns null), and the binding's setter is public for an owner like this.
/// Only regular windows exist here; a dialog, popup or tooltip is drawn inside a view.
final class WebWindowingOwner extends WindowingOwner {
  WebWindowingOwner(this.factory);

  /// Opens the browser windows.
  final ViewWindowFactory factory;

  /// Whether the next [createWindowController] opens a browser tab. [WindowController] has no place for it, so
  /// [FlutterWindows.open] sets it around the call.
  bool openAsTab = false;

  @override
  WindowController createWindowController({
    required WindowControllerDelegate delegate,
    Size? size,
    BoxConstraints? constraints,
    required bool resizable,
    String? title,
  }) => _ViewWindowController(
    factory: factory,
    delegate: delegate,
    size: size ?? const Size(800, 600),
    title: title ?? '',
    tab: openAsTab,
  );

  // A dialog, popup, tooltip or satellite window is drawn inside a view in a browser. Their signatures name a positioner type
  // that Flutter does not export, so they are refused here without being spelled out.
  @override
  dynamic noSuchMethod(Invocation invocation) =>
      throw UnsupportedError(_onlyRegular);

  static const _onlyRegular =
      'A browser opens regular windows only: dialogs, popups and tooltips are drawn inside a view.';
}

final class _ViewWindowController extends WindowController {
  _ViewWindowController({
    required ViewWindowFactory factory,
    required WindowControllerDelegate delegate,
    required Size size,
    required String title,
    required bool tab,
  }) : _callbacks = delegate,
       _title = title,
       super.empty() {
    final backend = factory.open(
      ViewWindowSpec(
        size: size,
        title: title,
        tab: tab,
        onCloseRequested: _closeRequested,
        onClosed: _closedByPage,
        onChanged: _changed,
      ),
    );
    if (backend == null) throw const WindowBlockedException();
    _backend = backend;
  }

  final WindowControllerDelegate _callbacks;
  late final ViewWindowBackend _backend;
  String _title;
  bool _destroyed = false;
  bool _disposed = false;

  /// Whether the engine knows the view the window added yet.
  bool get viewReady =>
      !_destroyed &&
      WidgetsBinding.instance.platformDispatcher.view(id: _backend.viewId) !=
          null;

  @override
  FlutterView get rootView {
    final view = WidgetsBinding.instance.platformDispatcher.view(
      id: _backend.viewId,
    );
    if (view == null) {
      throw StateError(
        'The browser window\'s view ${_backend.viewId} is not known to the engine (yet)',
      );
    }
    return view;
  }

  @override
  Size get contentSize => _destroyed ? Size.zero : _backend.contentSize;

  @override
  bool get isDestroyed => _destroyed;

  @override
  String get title => _title;

  @override
  bool get isActivated => !_destroyed && _backend.isActivated;

  // A browser window cannot be maximised or minimised by a page.
  @override
  bool get isMaximized => false;

  @override
  bool get isMinimized => false;

  @override
  bool get isFullscreen => !_destroyed && _backend.isFullscreen;

  @override
  void setSize(Size size) {
    if (!_destroyed) _backend.setSize(size);
  }

  // The browser decides what size a window may be.
  @override
  void setConstraints(BoxConstraints constraints) {}

  @override
  void setTitle(String title) {
    _title = title;
    if (_destroyed) return;
    _backend.setTitle(title);
    _changed();
  }

  @override
  void activate() {
    if (!_destroyed) _backend.activate();
  }

  @override
  void setMaximized(bool maximized) {}

  @override
  void setMinimized(bool minimized) {}

  @override
  void setFullscreen(bool fullscreen, {Display? display}) {
    if (!_destroyed) _backend.setFullscreen(fullscreen);
  }

  @override
  void destroy() {
    if (_destroyed) return;
    _destroyed = true;
    _backend.close();
    _changed();
    _callbacks.onWindowDestroyed();
  }

  // The person closed the window, or the page left it: the delegate says what happens, as it does for a native window.
  void _closeRequested() {
    if (!_destroyed) _callbacks.onWindowCloseRequested(this);
  }

  // The window is gone and its view with it, such as when the opener closed.
  void _closedByPage() {
    if (_destroyed) return;
    _destroyed = true;
    _changed();
    _callbacks.onWindowDestroyed();
  }

  void _changed() {
    if (!_disposed) notifyListeners();
  }

  @override
  void dispose() {
    _disposed = true;
    super.dispose();
  }
}
