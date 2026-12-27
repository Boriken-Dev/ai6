import 'dart:async';
import 'dart:js_interop';
import 'dart:js_interop_unsafe';

import 'package:flutter/widgets.dart';
import 'package:web/web.dart' as web;

import '../web/view_document_web.dart';
import 'pointer_lock.dart';
import 'pointer_picture.dart';
import 'system_keys.dart';

// A window of the app is another browser window: each of these is asked of the view's own window, document and element, since a
// browser keeps the keys and the pointer for the document that asked.

/// The system's keys through `navigator.keyboard.lock`, which Chromium has, and only for a document that is full screen.
final class BrowserKeys extends KeyHold {
  BrowserKeys()
    : super(
        _keyboardOf(web.window) == null
            ? SystemKeys.unavailable
            : SystemKeys.needsFullScreen,
      );

  // The one the keys were last asked for: it is listened to until another is, as it may leave full screen after they were let go.
  web.Document? _document;
  bool _asked = false;
  bool _locked = false;
  late final JSFunction _changed = ((web.Event _) => _tell()).toJS;

  static JSObject? _keyboardOf(web.Window window) {
    final keyboard = (window.navigator as JSObject)['keyboard'];
    return keyboard.isA<JSObject>() && (keyboard as JSObject).has('lock')
        ? keyboard
        : null;
  }

  void _tell() {
    final document = _document;
    final full =
        document?.fullscreenElement != null &&
        document?.defaultView?.closed == false;
    value = !full
        ? SystemKeys.needsFullScreen
        : _locked
        ? SystemKeys.held
        : SystemKeys.free;
  }

  @override
  void hold(int viewId) {
    final document = documentOfView(viewId);
    final window = document?.defaultView;
    final keyboard = window == null ? null : _keyboardOf(window);
    if (keyboard == null) return;
    _document?.removeEventListener('fullscreenchange', _changed);
    _document = document;
    _asked = true;
    document!.addEventListener('fullscreenchange', _changed);
    unawaited(_lock(keyboard, document));
  }

  Future<void> _lock(JSObject keyboard, web.Document document) async {
    try {
      await keyboard.callMethod<JSPromise>('lock'.toJS).toDart;
    } on Object {
      return;
    }
    if (!_asked || _document?.strictEquals(document).toDart != true) return;
    _locked = true;
    _tell();
  }

  @override
  void letGo() {
    if (!_asked) return;
    _asked = _locked = false;
    _tell();
    // A window that closed has no `defaultView`, and no keys.
    final window = _document?.defaultView;
    if (window != null) _keyboardOf(window)?.callMethod('unlock'.toJS);
  }
}

web.HTMLElement? _elementOf(int viewId) {
  final host = hostOfView(viewId);
  return (host?.querySelector('flutter-view') ?? host) as web.HTMLElement?;
}

/// The Pointer Lock of the view's element, in its own document. Escape ends it, which is the browser's own.
final class BrowserPointer implements PointerHold {
  web.HTMLElement? _element;
  ValueChanged<bool>? _onLocked;
  ValueChanged<Offset>? _onMotion;
  bool _locked = false;

  late final JSFunction _changed = ((web.Event _) => _tell()).toJS;
  late final JSFunction _refused = ((web.Event _) => _end()).toJS;
  late final JSFunction _moved = ((web.MouseEvent event) {
    final delta = Offset(
      event.movementX.toDouble(),
      event.movementY.toDouble(),
    );
    if (_locked && delta != Offset.zero) _onMotion?.call(delta);
  }).toJS;

  @override
  bool get available =>
      (web.document.documentElement as JSObject?)?.has('requestPointerLock') ??
      false;

  bool _has(web.HTMLElement element) =>
      element.ownerDocument?.pointerLockElement?.strictEquals(element).toDart ??
      false;

  @override
  void lock(
    int viewId,
    Rect area, {
    required ValueChanged<bool> onLocked,
    required ValueChanged<Offset> onMotion,
  }) {
    final element = _elementOf(viewId);
    final document = element?.ownerDocument;
    if (element == null || document == null) return onLocked(false);
    _element = element;
    _onLocked = onLocked;
    _onMotion = onMotion;
    document
      ..addEventListener('pointerlockchange', _changed)
      ..addEventListener('pointerlockerror', _refused)
      ..addEventListener('mousemove', _moved);
    // A promise in some browsers, whose failure the event says too, and nothing in others.
    final asked = (element as JSObject).callMethod<JSAny?>(
      'requestPointerLock'.toJS,
    );
    if (asked.isA<JSPromise>()) {
      unawaited(
        (asked! as JSPromise).toDart.then((_) {}, onError: (Object _) {}),
      );
    }
  }

  void _tell() {
    final element = _element;
    if (element == null) return;
    if (!_has(element)) return _end();
    if (_locked) return;
    _locked = true;
    _onLocked?.call(true);
  }

  void _end() {
    final onLocked = _onLocked;
    _forget();
    onLocked?.call(false);
  }

  void _forget() {
    _element?.ownerDocument
      ?..removeEventListener('pointerlockchange', _changed)
      ..removeEventListener('pointerlockerror', _refused)
      ..removeEventListener('mousemove', _moved);
    _element = null;
    _onLocked = null;
    _onMotion = null;
    _locked = false;
  }

  @override
  void release() {
    final element = _element;
    if (element == null) return;
    final document = element.ownerDocument!;
    final locked = _locked;
    _forget();
    if (locked) return document.exitPointerLock();
    // Asked for and not answered yet: given back as it comes.
    document.addEventListener(
      'pointerlockchange',
      ((web.Event _) {
        if (_element == null && _has(element)) document.exitPointerLock();
      }).toJS,
      web.AddEventListenerOptions(once: true),
    );
  }

  @override
  void pointerEvent() {}
}

/// Pictures as CSS cursors of the view's element.
final class BrowserPictures implements PictureCalls {
  /// The most logical pixels a side has: browsers leave a larger one out and show the arrow.
  static const largest = 128;

  // The style names the picture's own density, so one is made for every screen.
  @override
  double? scaleOf(int viewId) => _elementOf(viewId) == null ? null : 1;

  @override
  Object? make(PointerPicture picture, double scale) {
    final size = picture.size;
    if (size.width > largest || size.height > largest) return null;
    final sets = _imageSets;
    final (width, height, rgba) = picture.at(sets ? picture.scale : 1);
    final canvas = web.document.createElement('canvas') as web.HTMLCanvasElement
      ..width = width
      ..height = height;
    final context = canvas.getContext('2d') as web.CanvasRenderingContext2D?;
    if (context == null) return null;
    final image = context.createImageData(width.toJS, height)
      ..data.toDart.setAll(0, rgba);
    context.putImageData(image, 0, 0);
    final url = 'url("${canvas.toDataURL('image/png')}")';
    final x = (picture.hotSpot.dx / picture.scale).round();
    final y = (picture.hotSpot.dy / picture.scale).round();
    return '${sets ? 'image-set($url ${picture.scale}x)' : url} $x $y, default';
  }

  static final _imageSets = web.CSS.supports(
    'cursor',
    'image-set(url("data:,") 2x) 1 1, default',
  );

  @override
  void show(Object pointer, int viewId) =>
      _elementOf(viewId)?.style.cursor = pointer as String;

  @override
  void free(Object pointer) {}
}
