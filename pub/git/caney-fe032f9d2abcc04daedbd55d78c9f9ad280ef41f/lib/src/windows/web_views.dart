import 'dart:async';
import 'dart:js_interop';
import 'dart:js_interop_unsafe';

import 'package:flutter/widgets.dart';
import 'package:web/web.dart' as web;

import 'view_backend.dart';

// Browser windows that are views of the running app. The page's engine runs in multi-view mode (tool/web/flutter_bootstrap.js).
// A window is a `window.open` pop-up with a host element in its document and a view added to it, drawn from the same widget tree
// and the same objects as the main view, as a desktop's windows are. The engine reads the opener's `window` and `document` for
// several things a view in another window needs from its own; the [_Shims] below make those answer for the window that has the
// focus. Each names the engine file it covers (public, at
// https://github.com/flutter/flutter/tree/main/engine/src/flutter/lib/web_ui/lib/src/engine/).

/// Whether the bootstrap started the engine in multi-view mode, with no view of its own.
bool get webMultiView {
  final flag = globalContext['caneyMultiView'];
  return flag.isA<JSBoolean>() && (flag as JSBoolean).toDart;
}

/// The engine's handle (`FlutterApp`: `addView`, `removeView`), which the bootstrap keeps once the app has started.
JSObject? get webFlutterApp {
  final app = globalContext['caneyApp'];
  return app.isA<JSObject>() ? app as JSObject : null;
}

/// The id of the view the bootstrap added for the page itself.
int? get webMainViewId {
  final id = globalContext['caneyMainView'];
  return id.isA<JSNumber>() ? (id as JSNumber).toDartInt : null;
}

/// The page's own view, drawn as [child]'s: nothing until the engine has the view the bootstrap adds once it is running.
final class MainView extends StatefulWidget {
  const MainView({required this.child, super.key});

  final Widget child;

  @override
  State<MainView> createState() => _MainViewState();
}

final class _MainViewState extends State<MainView> with WidgetsBindingObserver {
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
  Widget build(BuildContext context) {
    final dispatcher = WidgetsBinding.instance.platformDispatcher;
    final id = webMainViewId;
    final view = id == null
        ? dispatcher.views.firstOrNull
        : dispatcher.view(id: id);
    return view == null
        ? const ViewCollection(views: [])
        : View(view: view, child: widget.child);
  }
}

JSObject get _object => globalContext['Object'] as JSObject;

JSObject _prototype(String name) =>
    (globalContext[name] as JSObject)['prototype'] as JSObject;

void _define(JSObject target, JSAny key, {JSAny? value, JSFunction? get}) {
  final descriptor = JSObject()..['configurable'] = true.toJS;
  if (get != null) descriptor['get'] = get;
  if (value != null) descriptor['value'] = value;
  _object.callMethod('defineProperty'.toJS, target, key, descriptor);
}

/// What the engine takes from the opener's window and document, answered for the window of the app that has the focus.
///
/// The set is the smallest that gave typing, composition, Enter, arrows, shortcuts, Tab, focus switching and frames in a pop-up
/// view in Chrome and Edge at Flutter 3.51.0-1.0.pre-291; the pixel ratio of a pop-up on a screen of another scale is an engine
/// gap no shim reaches (docs/upstream).
final class Shims {
  Shims() {
    _widenTypes();
    _followFocus();
    _followVisibility();
    _paintFromPopups();
  }

  final _popups = <web.Window>[];
  web.Document? _focused;

  Iterable<web.Window> get _live => _popups.where((popup) => !popup.closed);

  /// Starts answering for [popup], whose document the engine has not seen yet.
  void attach(web.Window popup) {
    _popups.add(popup);
    _focus(popup.document);
    // Hardware keys: engine/keyboard_binding.dart listens on the opener's window, and a key pressed in the popup is never sent
    // there. The popup's key becomes the opener's, with what the engine reads from it, and what the framework handled comes back.
    for (final type in ['keydown', 'keyup']) {
      popup.addEventListener(
        type,
        ((web.KeyboardEvent event) {
          final copy = web.KeyboardEvent(
            type,
            web.KeyboardEventInit(
              key: event.key,
              code: event.code,
              location: event.location,
              repeat: event.repeat,
              isComposing: event.isComposing,
              ctrlKey: event.ctrlKey,
              shiftKey: event.shiftKey,
              altKey: event.altKey,
              metaKey: event.metaKey,
              keyCode: event.keyCode,
              charCode: event.charCode,
              bubbles: true,
              cancelable: true,
              composed: true,
            ),
          );
          // The engine learns what the framework made of a key after this listener has returned (the answer comes back as a
          // microtask), and only then cancels the copy, so `copy.defaultPrevented` read here is always false. The copy's
          // cancellation is forwarded to the popup's key instead: it is still being dispatched until the microtasks have run, and
          // the browser's default (a paste key's native paste) has not happened yet. A key the framework handled is the
          // framework's alone (an app that reads the clipboard for a paste key inserts the text itself, and the native paste would
          // insert it again); a key it did not handle keeps the browser's own behaviour, so a text field's paste is native.
          final cancel = copy['preventDefault'] as JSFunction;
          copy['preventDefault'] = (() {
            cancel.callAsFunction(copy);
            event.preventDefault();
          }).toJS;
          web.window.dispatchEvent(copy);
          // The framework moves the focus on Tab itself, and the engine does not report that key handled: the browser's own
          // Tab, which would take the focus out of the view, is always refused here.
          if (event.key == 'Tab') event.preventDefault();
        }).toJS,
        true.toJS,
      );
    }
    // The caret and selection: engine/text_editing/text_editing.dart hears `selectionchange` on the opener's document only.
    popup.document.addEventListener(
      'selectionchange',
      ((web.Event _) {
        web.document.dispatchEvent(web.Event('selectionchange'));
      }).toJS,
    );
  }

  void _focus(web.Document document) {
    document.addEventListener(
      'focusin',
      ((web.Event _) {
        _focused = document;
      }).toJS,
      true.toJS,
    );
  }

  // The engine's `isA<DomKeyboardEvent>` and the like (text_editing/text_editing.dart `Enter`, composition_aware_mixin.dart,
  // `EditingState.fromDomElement`) are `instanceof` checks against the opener's constructors, which a popup's events and inputs are
  // not instances of: the constructors accept the popups' too.
  void _widenTypes() {
    final symbol =
        (globalContext['Symbol'] as JSObject)['hasInstance'] as JSAny;
    final ordinary = _prototype('Function').getProperty<JSFunction>(symbol);
    for (final name in [
      'KeyboardEvent',
      'CompositionEvent',
      'InputEvent',
      'PointerEvent',
      'HTMLInputElement',
      'HTMLTextAreaElement',
    ]) {
      final own = globalContext[name] as JSObject;
      bool instanceOf(JSObject constructor, JSAny? value) =>
          (ordinary.callAsFunction(constructor, value) as JSBoolean).toDart;
      _define(
        own,
        symbol,
        value: ((JSAny? value) {
          if (instanceOf(own, value)) return true.toJS;
          for (final popup in _live) {
            final constructor = (popup as JSObject)[name];
            try {
              if (constructor.isA<JSObject>() &&
                  instanceOf(constructor as JSObject, value)) {
                return true.toJS;
              }
            } on Object {
              // A window that went between the check and the call is not one.
            }
          }
          return false.toJS;
        }).toJS,
      );
    }
  }

  // The engine compares the opener's `document.activeElement` with its views' when the framework moves the focus
  // (view_focus_binding.dart, text_editing.dart `handleBlur`): it is the active element of the app window that took the focus last.
  void _followFocus() {
    final own =
        (_object.callMethod(
              'getOwnPropertyDescriptor'.toJS,
              _prototype('Document'),
              'activeElement'.toJS,
            ) as JSObject)['get']
            as JSFunction;
    _focus(web.document);
    _define(
      web.document as JSObject,
      'activeElement'.toJS,
      get: (() {
        final last = _focused;
        if (last != null &&
            last != web.document &&
            !(last.defaultView?.closed ?? true)) {
          return last.activeElement;
        }
        return own.callAsFunction(web.document as JSObject);
      }).toJS,
    );
  }

  bool get _popupShown =>
      _live.any((popup) => popup.document.visibilityState == 'visible');

  late final JSFunction _realState =
      (_object.callMethod(
            'getOwnPropertyDescriptor'.toJS,
            _prototype('Document'),
            'visibilityState'.toJS,
          ) as JSObject)['get']
          as JSFunction;

  String get _openerState =>
      (_realState.callAsFunction(web.document as JSObject) as JSString).toDart;

  // The engine's lifecycle goes `hidden` on the opener's `visibilitychange` (platform_dispatcher/app_lifecycle_state.dart) and the
  // framework then stops producing frames: while a window of the app is shown, the opener reads visible.
  void _followVisibility() {
    _define(
      web.document as JSObject,
      'visibilityState'.toJS,
      get: (() => (_popupShown ? 'visible' : _openerState).toJS).toJS,
    );
    _define(
      web.document as JSObject,
      'hidden'.toJS,
      get: (() => (_popupShown ? false : _openerState == 'hidden').toJS).toJS,
    );
  }

  // Frames come from the opener's `requestAnimationFrame` (frame_service.dart), which a hidden opener stops running, and the frame
  // asked for before it hid stays pending with no other asked for: both are asked of a shown popup too; the first to run wins.
  void _paintFromPopups() {
    final window = web.window as JSObject;
    final own = window['requestAnimationFrame'] as JSFunction;
    final pending = <JSFunction>{};
    web.Window? shown() => _live
        .where((popup) => popup.document.visibilityState == 'visible')
        .firstOrNull;
    window['requestAnimationFrame'] = ((JSFunction callback) {
      var done = false;
      late final JSFunction run;
      run = ((JSAny? _) {
        if (done) return;
        done = true;
        pending.remove(run);
        callback.callAsFunction(null, web.window.performance.now().toJS);
      }).toJS;
      pending.add(run);
      final popup = shown();
      if (popup != null && _openerState == 'hidden') {
        popup.requestAnimationFrame(run);
      }
      return own.callAsFunction(window, run);
    }).toJS;
    web.document.addEventListener(
      'visibilitychange',
      ((web.Event _) {
        final popup = shown();
        if (popup != null && _openerState == 'hidden') {
          for (final run in pending.toList()) {
            popup.requestAnimationFrame(run);
          }
        }
      }).toJS,
    );
  }
}

final class _BrowserWindow implements ViewWindowBackend {
  _BrowserWindow({
    required this.owner,
    required this.popup,
    required this.viewId,
    required this.spec,
  }) {
    // A window the person closes says `pagehide` and nothing else reaches the page; the poll catches a window that went without it.
    popup.addEventListener('pagehide', ((web.Event _) => _requestClose()).toJS);
    popup.addEventListener('resize', ((web.Event _) => spec.onChanged()).toJS);
    popup.addEventListener('focus', ((web.Event _) => _focus(true)).toJS);
    popup.addEventListener('blur', ((web.Event _) => _focus(false)).toJS);
    _poll = Timer.periodic(const Duration(milliseconds: 500), (_) {
      if (popup.closed) _requestClose();
    });
  }

  final BrowserViewWindows owner;
  final web.Window popup;
  final ViewWindowSpec spec;
  @override
  final int viewId;
  late final Timer _poll;
  bool _gone = false;
  bool _active = false;

  void _focus(bool value) {
    if (_active == value) return;
    _active = value;
    spec.onChanged();
  }

  // The page left or the window closed: the owner asks its delegate, which closes the window and so reaches [close].
  void _requestClose() {
    if (_gone) return;
    spec.onCloseRequested();
  }

  @override
  Size get contentSize => _gone
      ? Size.zero
      : Size(popup.innerWidth.toDouble(), popup.innerHeight.toDouble());

  @override
  bool get isActivated => !_gone && _active;

  @override
  bool get isFullscreen => !_gone && popup.document.fullscreenElement != null;

  @override
  void setTitle(String title) {
    if (!_gone) popup.document.title = title;
  }

  // The window's chrome is the browser's: the size asked for is the drawable area, which the window has less of.
  @override
  void setSize(Size size) {
    if (_gone) return;
    popup.resizeTo(
      size.width.round() + popup.outerWidth - popup.innerWidth,
      size.height.round() + popup.outerHeight - popup.innerHeight,
    );
  }

  @override
  void activate() {
    if (!_gone) popup.focus();
  }

  @override
  void setFullscreen(bool fullscreen) {
    if (_gone) return;
    if (fullscreen) {
      unawaited(
        popup.document.documentElement?.requestFullscreen().toDart.catchError(
              (Object _) => null,
            ) ??
            Future<void>.value(),
      );
    } else if (popup.document.fullscreenElement != null) {
      unawaited(
        popup.document.exitFullscreen().toDart.catchError((Object _) => null),
      );
    }
  }

  @override
  void close() => release(closePopup: true);

  /// Lets go of the window: its poll, the browser window and, once the widget has left the tree, its view.
  void release({required bool closePopup}) {
    if (_gone) return;
    _gone = true;
    _poll.cancel();
    if (closePopup && !popup.closed) popup.close();
    owner._release(this);
  }
}

/// Opens browser windows that hold a view of the running app: the factory a [WebWindowingOwner] opens its windows with.
final class BrowserViewWindows implements ViewWindowFactory {
  /// Windows over the page's engine, whose `FlutterApp` handle (`addView`, `removeView`) the bootstrap keeps once the app's `main`
  /// has returned: it is read when a window opens.
  BrowserViewWindows() {
    // The popups' views die with this page's isolate, so the windows go with the page.
    web.window.addEventListener(
      'pagehide',
      ((web.Event _) {
        for (final window in [..._open]) {
          window.release(closePopup: true);
          window.spec.onClosed();
        }
      }).toJS,
    );
  }

  /// The factory for the page's own engine; null when the page did not start in multi-view mode.
  static BrowserViewWindows? ofPage() =>
      webMultiView ? BrowserViewWindows() : null;

  final _open = <_BrowserWindow>[];
  late final _shims = Shims();
  var _next = 0;

  @override
  ViewWindowBackend? open(ViewWindowSpec spec) {
    final app = webFlutterApp;
    if (app == null) return null;
    // Called inside the person's click, so that the browser lets it open: nothing is awaited before it.
    final features = spec.tab
        ? ''
        : 'popup=yes,width=${spec.size.width.round()},height=${spec.size.height.round()}';
    final popup = web.window.open('', 'caney-window-${_next++}', features);
    // A blocker may hand back a window it has already closed.
    if (popup == null || popup.closed) return null;
    final document = popup.document;
    document.title = spec.title;
    // The styles are set as CSSOM, which a page's content security policy leaves alone.
    (document.documentElement! as web.HTMLElement).style.cssText =
        'height:100%;margin:0';
    final body = document.body!;
    body.style.cssText = 'height:100%;margin:0;overflow:hidden';
    final host = document.createElement('div') as web.HTMLElement;
    host.style.cssText = 'position:absolute;inset:0';
    body.append(host);
    _shims.attach(popup);
    final viewId = (app.callMethod(
      'addView'.toJS,
      JSObject()..['hostElement'] = host,
    ) as JSNumber).toDartInt;
    final window = _BrowserWindow(
      owner: this,
      popup: popup,
      viewId: viewId,
      spec: spec,
    );
    _open.add(window);
    return window;
  }

  // The window's widget leaves the tree in the frame its removal draws, and only then does the engine lose the view.
  void _release(_BrowserWindow window) {
    if (!_open.remove(window)) return;
    unawaited(
      WidgetsBinding.instance.endOfFrame.then(
        (_) => webFlutterApp?.callMethod('removeView'.toJS, window.viewId.toJS),
      ),
    );
  }
}
