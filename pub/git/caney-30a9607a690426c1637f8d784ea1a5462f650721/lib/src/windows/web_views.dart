import 'dart:async';
import 'dart:js_interop';
import 'dart:js_interop_unsafe';

import 'package:flutter/widgets.dart';
import 'package:web/web.dart' as web;

import '../files/listen_web.dart' show guardDocument;
import 'attention_web.dart';
import 'close_guard.dart' show closeGuards;
import 'place_fit.dart';
import 'popup_names.dart';
import 'view_backend.dart';

// Browser windows that are views of the running app. The page's engine runs in multi-view mode (tool/web/caney_bootstrap.js).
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

/// Why the bootstrap started no views (`engine`, `frame`, `app`), or `views` when it did; null when it left nothing.
String? get webViewsReason {
  final reason = globalContext['caneyViewsReason'];
  return reason.isA<JSString>() ? (reason as JSString).toDart : null;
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

void _define(
  JSObject target,
  JSAny key, {
  JSAny? value,
  JSFunction? get,
  JSFunction? set,
}) {
  final descriptor = JSObject()..['configurable'] = true.toJS;
  if (get != null) descriptor['get'] = get;
  if (set != null) descriptor['set'] = set;
  if (value != null) descriptor['value'] = value;
  _object.callMethod('defineProperty'.toJS, target, key, descriptor);
}

/// Whether the page left the shim [name] out: `window.caneyShimsOff` is an array naming `all`, or one of `types`, `focus`,
/// `visibility`, `frames`, `keys`, `selection`, `clipboard`, `lifecycle` and `ratio`. For finding which shims a browser needs.
bool shimOff(String name) {
  final off = globalContext['caneyShimsOff'];
  if (!off.isA<JSArray>()) return false;
  return (off as JSArray<JSAny?>).toDart.any((each) {
    final value = each.isA<JSString>() ? (each as JSString).toDart : null;
    return value == 'all' || value == name;
  });
}

/// What the engine takes from the opener's window and document, answered for the window of the app that has the focus.
///
/// The set is the smallest that gave typing, composition, Enter, arrows, shortcuts, Tab, clipboard, focus switching and frames in a
/// pop-up view in Chrome, Edge and Firefox at Flutter 3.51.0-1.0.pre-291. The pixel ratio is [WindowRatio]'s.
final class Shims {
  /// Knows from here on of each frame asked for: one that waits as the first window opens may never come from a page that the window
  /// hides, as a tab does.
  Shims() {
    if (!shimOff('frames')) _paintFromPopups();
  }

  bool _answering = false;

  /// Takes over what the engine asks of the page. Called before the first window opens, and a page that opens none keeps its own.
  void begin() {
    if (_answering) return;
    _answering = true;
    if (!shimOff('types')) _widenTypes();
    if (!shimOff('focus')) _followFocus();
    if (!shimOff('visibility')) _followVisibility();
    if (!shimOff('clipboard')) _clipboardFromPopups();
    if (!shimOff('lifecycle')) _followAppFocus();
  }

  final _popups = <web.Window>[];
  web.Document? _focused;

  Iterable<web.Window> get _live => _popups.where((popup) => !popup.closed);

  /// How many windows are answered for.
  @visibleForTesting
  int get attached => _popups.length;

  /// Stops answering for [popup], which has gone: nothing of it is kept.
  void detach(web.Window popup) {
    final at = _popups.indexWhere((each) => sameObject(each, popup));
    if (at < 0) return;
    _popups.removeAt(at);
    // The document of a window that went may not be there to compare: the focus is then nobody's, as it is after a close.
    final document = _focused;
    if (document == null) return;
    try {
      if (sameObject(document, popup.document)) _focused = null;
    } on Object {
      _focused = null;
    }
  }

  /// Starts answering for [popup], whose document the engine has not seen yet.
  void attach(web.Window popup) {
    _popups.add(popup);
    if (!shimOff('focus')) _focus(popup.document);
    // Hardware keys: engine/keyboard_binding.dart listens on the opener's window, and a key pressed in the popup is never sent
    // there. The popup's key becomes the opener's, with what the engine reads from it, and what the framework handled comes back.
    for (final type
        in shimOff('keys') ? const <String>[] : ['keydown', 'keyup']) {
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
          // And its way ends there, as in the page: a text field would hear a handled Enter as its own too.
          final stop = copy['stopPropagation'] as JSFunction;
          copy['stopPropagation'] = (() {
            stop.callAsFunction(copy);
            event.stopPropagation();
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
    if (shimOff('selection')) return;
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

  // The engine takes the app's lifecycle from the opener window's `focus` and `blur` alone (platform_dispatcher/
  // app_lifecycle_state.dart), and the framework's FocusManager puts the primary focus away while the app is not `resumed` and
  // gives it back only when nothing else asked for it. The opener's `blur` as a window takes the keyboard would take it from that
  // window's field, and the opener's `focus` as the person came back through it would not return it. The app has the focus while
  // any of its windows has: the opener's own events are held back, and the engine hears a `focus` or `blur` once the whole has changed.
  void _followAppFocus() {
    for (final type in ['focus', 'blur']) {
      web.window.addEventListener(
        type,
        ((web.Event event) {
          // The events of elements pass here in the capture phase; the ones this shim makes are not the browser's.
          if (event.isTrusted && sameObject(event.target, web.window)) {
            event.stopImmediatePropagation();
          }
        }).toJS,
        true.toJS,
      );
    }
    pageAttention.addListener(() {
      web.window.dispatchEvent(
        web.Event(pageAttention.value ? 'focus' : 'blur'),
      );
    });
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
            !sameObject(last, web.document) &&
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

  bool _isActivated(web.Window popup) {
    final activation = (popup.navigator as JSObject)['userActivation'];
    if (!activation.isA<JSObject>()) return false;
    final active = (activation as JSObject)['isActive'];
    return active.isA<JSBoolean>() && (active as JSBoolean).toDart;
  }

  /// The pop-up whose document has a transient user activation: the focused one if active, otherwise any live pop-up with one.
  web.Window? get _activated {
    final focused = _focused?.defaultView;
    if (focused != null &&
        !sameObject(focused, web.window) &&
        !focused.closed &&
        _isActivated(focused)) {
      return focused;
    }
    return _live.where(_isActivated).firstOrNull;
  }

  // The engine reads and writes the clipboard through the opener's `navigator.clipboard` (clipboard.dart). A browser that wants a
  // transient user activation in the calling document (Firefox) refuses the call, since the key or click was in a pop-up: a refused
  // call is made again from the pop-up that has the activation. A call that is not refused is left as it was.
  void _clipboardFromPopups() {
    final clipboard = (web.window.navigator as JSObject)['clipboard'];
    if (!clipboard.isA<JSObject>()) return;
    final own = clipboard as JSObject;
    final promise = globalContext['Promise'] as JSObject;
    for (final name in ['readText', 'writeText']) {
      final call = own[name];
      if (!call.isA<JSFunction>()) continue;
      own[name] = (([JSAny? text]) {
        final first =
            (text == null
                    ? (call as JSFunction).callAsFunction(own)
                    : (call as JSFunction).callAsFunction(own, text))
                as JSObject;
        return first.callMethod<JSAny?>(
          'then'.toJS,
          ((JSAny? value) => value).toJS,
          ((JSAny? error) {
            final refused =
                error.isA<JSObject>() &&
                (error as JSObject)['name'].dartify() == 'NotAllowedError';
            final popup = refused ? _activated : null;
            final other = popup == null
                ? null
                : (popup.navigator as JSObject)['clipboard'];
            if (!other.isA<JSObject>()) {
              return promise.callMethod<JSAny?>('reject'.toJS, error);
            }
            return text == null
                ? (other as JSObject).callMethod<JSAny?>(name.toJS)
                : (other as JSObject).callMethod<JSAny?>(name.toJS, text);
          }).toJS,
        );
      }).toJS;
    }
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

/// Whether [a] and [b] are the same JavaScript object (`===`), which is what two windows or documents being one means. Dart's `==`
/// on two interop values is this under dart2js; under dart2wasm it goes through the wrapper, so the question is asked of JavaScript.
bool sameObject(JSAny? a, JSAny? b) => a.strictEquals(b).toDart;

/// A `MediaQueryList` for `(resolution: <n>dppx)`, answered for the window in use. It keeps its listeners itself (to count them and to
/// say a change when its own `matches` flips) and leaves dispatching to a native `EventTarget`, so an event has its `target`.
final class _ResolutionQuery {
  _ResolutionQuery(this._ratio, this._value, this.media)
    : target = web.EventTarget() as JSObject {
    _define(target, 'matches'.toJS, get: (() => matches.toJS).toJS);
    _define(target, 'media'.toJS, value: media.toJS);
    _define(
      target,
      'onchange'.toJS,
      get: (() => _onchange).toJS,
      set: ((JSAny? handler) {
        _onchange = handler.isA<JSFunction>() ? handler as JSFunction : null;
        if (_onchange == null) {
          _remove(_trampoline, false);
        } else {
          _add(_trampoline, false, false);
        }
      }).toJS,
    );
    target['addEventListener'] =
        ((JSAny? type, JSAny? listener, [JSAny? options]) {
          if (type.isA<JSString>() &&
              (type as JSString).toDart == 'change' &&
              listener != null) {
            final (capture, once) = _flags(options);
            _add(listener, capture, once);
          } else {
            _nativeAdd.callAsFunction(target, type, listener, options);
          }
        }).toJS;
    target['removeEventListener'] =
        ((JSAny? type, JSAny? listener, [JSAny? options]) {
          if (type.isA<JSString>() &&
              (type as JSString).toDart == 'change' &&
              listener != null) {
            _remove(listener, _flags(options).$1);
          } else {
            _nativeRemove.callAsFunction(target, type, listener, options);
          }
        }).toJS;
    target['addListener'] = ((JSAny? listener) {
      if (listener != null) _add(listener, false, false);
    }).toJS;
    target['removeListener'] = ((JSAny? listener) {
      if (listener != null) _remove(listener, false);
    }).toJS;
    _last = matches;
  }

  static final JSFunction _nativeAdd =
      _prototype('EventTarget')['addEventListener'] as JSFunction;
  static final JSFunction _nativeRemove =
      _prototype('EventTarget')['removeEventListener'] as JSFunction;

  final WindowRatio _ratio;
  final double _value;
  final String media;
  final JSObject target;
  final _listeners = <(JSAny, bool, bool)>[];
  JSFunction? _onchange;
  bool _last = false;

  late final JSFunction _trampoline = ((JSAny? event) {
    _onchange?.callAsFunction(target, event);
  }).toJS;

  bool get matches => (_value - _ratio.ratio).abs() < 1e-6;

  static (bool, bool) _flags(JSAny? options) {
    if (options.isA<JSBoolean>()) return ((options as JSBoolean).toDart, false);
    if (!options.isA<JSObject>()) return (false, false);
    bool flag(String name) {
      final value = (options as JSObject)[name];
      return value.isA<JSBoolean>() && (value as JSBoolean).toDart;
    }

    return (flag('capture'), flag('once'));
  }

  int _find(JSAny listener, bool capture) => _listeners.indexWhere(
    (each) => sameObject(each.$1, listener) && each.$2 == capture,
  );

  void _add(JSAny listener, bool capture, bool once) {
    if (_find(listener, capture) >= 0) return;
    // Nobody was told of a change while it had no listener, so what is said next is a change from now.
    if (_listeners.isEmpty) _last = matches;
    _listeners.add((listener, capture, once));
    _nativeAdd.callAsFunction(
      target,
      'change'.toJS,
      listener,
      (JSObject()
        ..['capture'] = capture.toJS
        ..['once'] = once.toJS),
    );
    _ratio._hold(this);
  }

  void _remove(JSAny listener, bool capture) {
    final at = _find(listener, capture);
    if (at < 0) return;
    _listeners.removeAt(at);
    _nativeRemove.callAsFunction(target, 'change'.toJS, listener, capture.toJS);
    if (_listeners.isEmpty) _ratio._release(this);
  }

  /// Says `change` if [matches] is not what it was last said to be.
  void announce() {
    final now = matches;
    if (now == _last) return;
    _last = now;
    // A `once` listener is not held once it is called: it is let go before the event, so a handler that asks again is held anew.
    _listeners.removeWhere((each) => each.$3);
    final event = web.MediaQueryListEvent(
      'change',
      web.MediaQueryListEventInit(matches: now, media: media),
    );
    (target as web.EventTarget).dispatchEvent(event);
    if (_listeners.isEmpty) _ratio._release(this);
  }
}

/// The device pixel ratio the engine draws every view at: that of the window the person last used.
///
/// The engine keeps one ratio for the page (`EngineFlutterDisplay.devicePixelRatio`, engine/display.dart), read from the opener's
/// `window.devicePixelRatio`, and hears it change through `matchMedia('(resolution: <n>dppx)')` on the opener
/// (view_embedder/display_dpr_stream.dart). A view cannot have its own, so this answers both for the window used last: the opener
/// or a pop-up, each at its own screen's ratio, followed while it is open (moved to another screen, zoomed). A window not in use
/// is drawn at the ratio of the one that is: blurry where its screen is denser, sharp but costlier where it is not.
final class WindowRatio {
  WindowRatio._(this._realRatio, this._realMatchMedia);

  static WindowRatio? _page;

  /// The page's, once installed.
  static WindowRatio? get page => _page;

  /// How many `(resolution: <n>dppx)` queries are being held to be told of a change.
  int get queriesHeld => _held.length;

  /// Starts answering for the page; null where the browser's `devicePixelRatio` is not an accessor that can be replaced. Before the
  /// engine's first view is added, so that its subscription to a change is the one made here.
  static WindowRatio? install() {
    if (_page != null) return _page;
    if (shimOff('ratio')) return null;
    final window = web.window as JSObject;
    final descriptor = _object.callMethod<JSAny?>(
      'getOwnPropertyDescriptor'.toJS,
      window,
      'devicePixelRatio'.toJS,
    );
    final getter = descriptor.isA<JSObject>()
        ? (descriptor as JSObject)['get']
        : null;
    final matchMedia = window['matchMedia'];
    if (!getter.isA<JSFunction>() || !matchMedia.isA<JSFunction>()) return null;
    return _page = WindowRatio._(getter as JSFunction, matchMedia as JSFunction)
      .._start();
  }

  final JSFunction _realRatio;
  final JSFunction _realMatchMedia;
  final _popups = <web.Window>[];
  // The `(resolution: <n>dppx)` queries that have a listener: a query is held from its first listener to its last, so the engine's,
  // which listens once and asks again, is let go on each change and a query nobody listens to is never held.
  final _held = <_ResolutionQuery>{};
  web.Window _inUse = web.window;
  double _announced = 1;
  Timer? _poll;

  static final _resolution = RegExp(r'^\(resolution: ?([0-9.]+)dppx\)$');

  void _hold(_ResolutionQuery query) => _held.add(query);

  void _release(_ResolutionQuery query) => _held.remove(query);

  bool _opener(web.Window window) => sameObject(window, web.window);

  double _of(web.Window window) {
    final value = _opener(window)
        ? (_realRatio.callAsFunction(
            window as JSObject,
          ) as JSNumber).toDartDouble
        : window.devicePixelRatio;
    return value == 0 ? 1 : value;
  }

  web.Window get _current =>
      !_opener(_inUse) && _inUse.closed ? web.window : _inUse;

  /// The window in use: the opener, or the pop-up last used.
  web.Window get inUse => _current;

  /// The ratio of the window in use.
  double get ratio => _of(_current);

  void _start() {
    _announced = ratio;
    _define(
      web.window as JSObject,
      'devicePixelRatio'.toJS,
      get: (() => ratio.toJS).toJS,
    );
    (web.window as JSObject)['matchMedia'] = ((JSString query) {
      final match = _resolution.firstMatch(query.toDart);
      if (match == null) {
        return _realMatchMedia.callAsFunction(web.window as JSObject, query);
      }
      return _ResolutionQuery(
        this,
        double.parse(match.group(1)!),
        query.toDart,
      ).target;
    }).toJS;
    _track(web.window);
    _watch(web.window);
  }

  /// Follows [popup]: it is in use from the moment it opens.
  void attach(web.Window popup) {
    _popups.add(popup);
    _track(popup);
    _watch(popup);
    popup.addEventListener('pagehide', ((web.Event _) => detach(popup)).toJS);
    // A browser says a screen change through the media query, but not every change (an emulated scale does not): the ratio in use
    // is also read now and then while a pop-up is open.
    _poll ??= Timer.periodic(
      const Duration(milliseconds: 250),
      (_) => _announce(),
    );
    _use(popup);
  }

  /// Lets go of [popup], which is gone or going: the opener is in use again unless another window was used since.
  void detach(web.Window popup) {
    final at = _popups.indexWhere((each) => sameObject(each, popup));
    if (at < 0) return;
    _popups.removeAt(at);
    if (sameObject(_inUse, popup)) _inUse = web.window;
    if (_popups.isEmpty) {
      _poll?.cancel();
      _poll = null;
    }
    _announce();
  }

  void _use(web.Window window) {
    if (sameObject(_inUse, window)) return;
    _inUse = window;
    _announce();
  }

  // The window is in use from its first focus or pointer press, whichever the browser reports.
  void _track(web.Window window) {
    final use = ((web.Event _) => _use(window)).toJS;
    // Capturing: the opener's own `focus` is held back from the listeners after this one (`Shims._followAppFocus`).
    window.addEventListener('focus', use, true.toJS);
    window.addEventListener('pointerdown', use, true.toJS);
    window.document.addEventListener('focusin', use, true.toJS);
  }

  // A window's own ratio changes when it moves to a screen of another scale or is zoomed: the browser says so through the media
  // query of the ratio it has now, once, so the query is made again each time.
  void _watch(web.Window window) {
    final query = '(resolution: ${_of(window)}dppx)';
    final list = _opener(window)
        ? _realMatchMedia.callAsFunction(window as JSObject, query.toJS)
        : window.matchMedia(query);
    (list as web.EventTarget).addEventListener(
      'change',
      ((web.Event _) {
        if (!_opener(window) && window.closed) return;
        _watch(window);
        _announce();
      }).toJS,
      web.AddEventListenerOptions(once: true),
    );
  }

  /// Tells the engine's subscribers when the ratio it would read is not the one it was last told.
  void _announce() {
    final now = ratio;
    if (now == _announced) return;
    _announced = now;
    for (final query in [..._held]) {
      query.announce();
    }
  }
}

final class _BrowserWindow implements ViewWindowBackend {
  _BrowserWindow({
    required this.owner,
    required this.popup,
    required this.viewId,
    required this.spec,
    required this.unguard,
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

  /// Lets go of the answer to a drag of files over the window's document.
  final VoidCallback unguard;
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

  // A tab is where the browser's window is.
  @override
  bool setPlace(Offset at) {
    if (_gone || spec.tab) return false;
    final whole = Size(
      popup.outerWidth.toDouble(),
      popup.outerHeight.toDouble(),
    );
    final frame = _inReach(popup.screen, at, whole);
    popup.moveTo(frame.left.round(), frame.top.round());
    if (frame.size != whole) {
      popup.resizeTo(frame.width.round(), frame.height.round());
    }
    return true;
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
    unguard();
    closeGuards.release(viewId);
    if (closePopup && !popup.closed) popup.close();
    owner._release(this);
  }
}

/// Where a window of [size] goes for [at], measured in the available part of [screen]: within a person's reach, as on a desktop. The
/// browser may still put it elsewhere.
Rect _inReach(web.Screen screen, Offset at, Size size) {
  // `availLeft` and `availTop` are not of every browser's types.
  double of(String name) {
    final value = (screen as JSObject)[name];
    return value.isA<JSNumber>() ? (value as JSNumber).toDartDouble : 0;
  }

  final area = Rect.fromLTWH(
    of('availLeft'),
    of('availTop'),
    screen.availWidth.toDouble(),
    screen.availHeight.toDouble(),
  );
  return fitFrame((area.topLeft + at) & size, [(area: area, scale: 1)]);
}

/// One for the page, whatever number of factories it makes.
final _names = PopupNames();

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
  final _shims = Shims();
  final _ratio = WindowRatio.install();
  @override
  ViewWindowBackend? open(ViewWindowSpec spec) {
    final app = webFlutterApp;
    if (app == null) return null;
    // Called inside the person's click, so that the browser lets it open: nothing is awaited before it.
    var features = spec.tab
        ? ''
        : 'popup=yes,width=${spec.size.width.round()},height=${spec.size.height.round()}';
    if (spec.at case final at? when !spec.tab) {
      final screen = (_ratio?.inUse ?? web.window).screen;
      final frame = _inReach(screen, at, spec.size);
      features =
          '$features,left=${frame.left.round()},top=${frame.top.round()}';
    }
    final shims = _shims..begin();
    final popup = web.window.open('', _names.next(), features);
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
    // From the moment the window is there, a file dragged over it is answered, whether or not an area is drawn in it.
    final unguard = guardDocument(document);
    pageAttention.attach(popup);
    shims.attach(popup);
    _ratio?.attach(popup);
    final viewId = (app.callMethod(
      'addView'.toJS,
      JSObject()..['hostElement'] = host,
    ) as JSNumber).toDartInt;
    final window = _BrowserWindow(
      owner: this,
      popup: popup,
      viewId: viewId,
      spec: spec,
      unguard: unguard,
    );
    _open.add(window);
    return window;
  }

  // The window's widget leaves the tree in the frame its removal draws, and only then does the engine lose the view.
  void _release(_BrowserWindow window) {
    if (!_open.remove(window)) return;
    _ratio?.detach(window.popup);
    _shims.detach(window.popup);
    unawaited(
      WidgetsBinding.instance.endOfFrame.then(
        (_) => webFlutterApp?.callMethod('removeView'.toJS, window.viewId.toJS),
      ),
    );
  }
}
