import 'dart:async';
import 'dart:js_interop';
import 'dart:js_interop_unsafe';

import 'package:flutter/foundation.dart';
import 'package:flutter/rendering.dart' show PlatformViewHitTestBehavior;
import 'package:flutter/widgets.dart';
import 'package:web/web.dart' as web;

import '../web/view_document_web.dart' show hostOfView;
import 'now_playing_web.dart' show pictureCrossed, pictureGone;
import 'picture.dart';
import 'stage.dart';

/// The browser's stage of [element], a `web.HTMLMediaElement` of the page's document.
ElementStage? platformElementStage(Object element, PictureResume? resume) =>
    WebElementStage(element as web.HTMLMediaElement, resume);

bool _same(JSAny? a, JSAny? b) => a.strictEquals(b).toDart;

/// Whether this browser loads a media element again when another document adopts it: null until [_probe] has answered.
///
/// The test is the cheapest honest one found: a silent WAV of 64 samples, made in memory, is loaded into an `<audio>` and adopted by an
/// inert document (`createHTMLDocument`). Chrome 159 and Edge 159 set its `readyState` back to `HAVE_NOTHING` in the adoption itself,
/// as they do for a playing `<video>` moved to a pop-up's document; Firefox 162 keeps it, and plays on in the pop-up.
bool? _adoptionRestarts;
Future<void>? _probing;

Future<void> _probe() => _probing ??= () async {
  final samples = 64;
  final wav = Uint8List(44 + samples);
  final data = ByteData.sublistView(wav);
  void ascii(int at, String text) {
    for (var i = 0; i < text.length; i++) {
      wav[at + i] = text.codeUnitAt(i);
    }
  }

  ascii(0, 'RIFF');
  data.setUint32(4, 36 + samples, Endian.little);
  ascii(8, 'WAVE');
  ascii(12, 'fmt ');
  data
    ..setUint32(16, 16, Endian.little)
    ..setUint16(20, 1, Endian.little)
    ..setUint16(22, 1, Endian.little)
    ..setUint32(24, 8000, Endian.little)
    ..setUint32(28, 8000, Endian.little)
    ..setUint16(32, 1, Endian.little)
    ..setUint16(34, 8, Endian.little);
  ascii(36, 'data');
  data.setUint32(40, samples, Endian.little);
  wav.fillRange(44, wav.length, 128);
  final url = web.URL.createObjectURL(
    web.Blob(<JSAny>[wav.toJS].toJS, web.BlobPropertyBag(type: 'audio/wav')),
  );
  final audio = web.document.createElement('audio') as web.HTMLAudioElement;
  final loaded = Completer<bool>();
  final onLoaded = ((web.Event _) {
    if (!loaded.isCompleted) loaded.complete(true);
  }).toJS;
  final onError = ((web.Event _) {
    if (!loaded.isCompleted) loaded.complete(false);
  }).toJS;
  audio
    ..addEventListener('loadedmetadata', onLoaded)
    ..addEventListener('error', onError)
    ..preload = 'auto'
    ..src = url;
  final ok = await loaded.future.timeout(
    const Duration(seconds: 5),
    onTimeout: () => false,
  );
  audio
    ..removeEventListener('loadedmetadata', onLoaded)
    ..removeEventListener('error', onError);
  if (ok) {
    final before = audio.readyState;
    web.document.implementation.createHTMLDocument('').body!.append(audio);
    _adoptionRestarts =
        before >= web.HTMLMediaElement.HAVE_METADATA && audio.readyState == 0;
  } else {
    // Where the test cannot run, a stream is shown where one can be captured and an element moved is watched for a reload all the same.
    _adoptionRestarts = true;
  }
  audio
    ..remove()
    ..removeAttribute('src');
  web.URL.revokeObjectURL(url);
}();

/// The page's own place for elements no surface shows: in the document, so they play on, but not displayed to the person, out of the
/// accessibility tree and of the pointer's way. Not `display:none`, which a browser may take as a reason to stop drawing frames.
web.HTMLElement _holder() {
  final existing = _held;
  if (existing != null && existing.isConnected) return existing;
  final holder =
      existing ?? web.document.createElement('div') as web.HTMLElement;
  holder
    ..setAttribute('aria-hidden', 'true')
    ..setAttribute('inert', '')
    ..setAttribute('data-caney', 'picture-holder');
  holder.style.cssText = 'position:fixed;left:0;top:0;width:1px;height:1px;overflow:hidden;opacity:0;pointer-events:none;z-index:-1';
  web.document.body!.append(holder);
  return _held = holder;
}

web.HTMLElement? _held;

final JSFunction _stopTrack = ((
  web.MediaStreamTrackEvent event,
) => event.track.stop()).toJS;

/// Ends a captured [stream] nothing shows any more. Chrome 159 and Edge 159 give every stream an element was ever captured into new
/// live tracks at each new source, so those are stopped as they come.
void _retire(web.MediaStream stream) {
  stream.addEventListener('addtrack', _stopTrack);
  for (final track in stream.getTracks().toDart) {
    track.stop();
  }
}

/// One surface's place: the `<div>` its platform view made, and the muted copy of the captured stream shown in it.
final class _Slot {
  web.HTMLElement? div;
  web.HTMLVideoElement? copy;
  web.MutationObserver? watch;
  web.Element? watched;
  BoxFit fit = BoxFit.contain;
  bool takesPointer = false;
  Size size = Size.zero;
}

/// Puts one element where its shown seat is, in whichever window's document that seat's platform view is.
final class WebElementStage implements ElementStage {
  WebElementStage(this._element, this._resume)
    : _style = _element.getAttribute('style'),
      _homeParent = _element.parentNode,
      _homeNext = _element.nextSibling {
    for (final type in _events) {
      _element.addEventListener(type, _onEvent);
    }
    _moveElement(_holder());
    unawaited(
      _probe().then((_) {
        if (_disposed) return;
        _retest();
        _reconcile();
      }),
    );
  }

  static const _events = [
    'loadedmetadata',
    'encrypted',
    'emptied',
    'error',
    'resize',
  ];

  final web.HTMLMediaElement _element;
  final PictureResume? _resume;
  final String? _style;
  final web.Node? _homeParent;
  final web.Node? _homeNext;
  final _slots = <PictureSeat, _Slot>{};
  final _move = ValueNotifier(PictureMove.continuous);
  final _pagehides = <(web.Window, JSFunction)>[];
  final _dead = <web.Window>[];
  PictureSeat? _shown;
  web.MediaStream? _stream;
  bool _capturable = true;
  PictureRestart? _restart;
  String _restartSource = '';
  bool _disposed = false;

  late final JSFunction _onEvent = ((web.Event event) {
    if (_disposed) return;
    switch (event.type) {
      case 'loadedmetadata' || 'error':
        _reloaded(loaded: event.type == 'loadedmetadata');
        if (event.type == 'loadedmetadata') {
          _retest();
          _refreshCopies();
        }
      case 'encrypted':
        _retest();
      case 'emptied':
        // A reload a move of caney's made empties the element too; only a source the app changed is tested again.
        if (_restart == null) _retest();
      case 'resize':
        _fitAll();
    }
  }).toJS;

  late final JSFunction _onTracks = ((web.Event _) => _refreshCopies()).toJS;

  void _refreshCopies() {
    for (final slot in _slots.values) {
      final copy = slot.copy;
      if (copy == null) continue;
      final newest = _stream?.getVideoTracks().toDart.lastOrNull;
      final shown = (copy.srcObject as web.MediaStream?)
          ?.getVideoTracks()
          .toDart
          .firstOrNull;
      if (newest != null && shown != null && _same(newest, shown)) continue;
      copy.srcObject = _picture();
      _play(copy);
    }
  }

  /// What a copy shows: the captured stream's newest video track. A captured stream gains tracks as its source changes, and Chrome
  /// 159 keeps the old ones `live` beside them with no frames, where a `<video>` given the whole stream keeps showing an old one.
  web.MediaStream? _picture() {
    final stream = _stream;
    if (stream == null) return null;
    final video = stream.getVideoTracks().toDart;
    return web.MediaStream(
      <web.MediaStreamTrack>[...video.reversed.take(1)].toJS,
    );
  }

  @override
  ValueListenable<PictureMove> get move => _move;

  @override
  Widget build(
    BuildContext context,
    PictureSeat seat, {
    required BoxFit fit,
    required bool takesPointer,
  }) {
    final slot = _slots.putIfAbsent(seat, _Slot.new);
    final changed = slot.fit != fit || slot.takesPointer != takesPointer;
    slot
      ..fit = fit
      ..takesPointer = takesPointer;
    _watch(slot, View.of(context).viewId);
    if (changed) _styleSlot(slot);
    return LayoutBuilder(
      builder: (context, box) {
        if (slot.size != box.biggest) {
          slot.size = box.biggest;
          _fit(slot);
        }
        return HtmlElementView.fromTagName(
          key: ObjectKey(seat),
          tagName: 'div',
          hitTestBehavior: takesPointer
              ? PlatformViewHitTestBehavior.opaque
              : PlatformViewHitTestBehavior.transparent,
          onElementCreated: (div) {
            if (_disposed || !_slots.containsKey(seat)) return;
            slot.div = div as web.HTMLElement;
            _styleSlot(slot);
            _reconcile();
          },
        );
      },
    );
  }

  @override
  void showIn(PictureSeat? seat) {
    final before = _shown == null ? null : _slots[_shown];
    _shown = seat;
    if (before != null) _clear(before);
    _reconcile();
  }

  // A slot is kept while its seat waits: a surface moved with a GlobalKey keeps its platform view, whose `<div>` is not made again.
  @override
  void park(PictureSeat seat) {
    final slot = _slots[seat];
    if (slot != null) _clear(slot);
  }

  @override
  void leave(PictureSeat seat) => _forget(seat);

  void _forget(PictureSeat seat) {
    final slot = _slots.remove(seat);
    if (slot == null) return;
    _clear(slot);
    slot.watch?.disconnect();
  }

  /// Takes the element and the copy out of [slot]'s nodes.
  void _clear(_Slot slot) {
    _dropCopy(slot);
    final div = slot.div;
    if (div != null && div.contains(_element)) _moveElement(_holder());
  }

  void _dropCopy(_Slot slot) {
    final copy = slot.copy;
    if (copy == null) return;
    slot.copy = null;
    copy
      ..pause()
      ..srcObject = null
      ..remove();
  }

  /// Watches the host of the view [viewId] for the platform view's nodes arriving, which the engine appends while it draws a frame.
  void _watch(_Slot slot, int viewId) {
    final host = hostOfView(viewId);
    if (host == null || _same(host, slot.watched)) return;
    slot.watch?.disconnect();
    final watch = slot.watch ??= web.MutationObserver(
      ((
        JSArray<web.MutationRecord> _,
        web.MutationObserver _,
      ) => _reconcile()).toJS,
    );
    slot.watched = host;
    watch.observe(
      host,
      web.MutationObserverInit(childList: true, subtree: true),
    );
  }

  bool _alive(web.Document? document) {
    // A closed window says so itself; kept here it would hold its document in memory.
    _dead.removeWhere((each) => each.closed);
    final window = document?.defaultView;
    if (window == null || window.closed) return false;
    return !_dead.any((each) => _same(each, window));
  }

  /// Puts the element, or a copy of its stream, where the shown seat is, once its `<div>` is in a live document.
  void _reconcile() {
    if (_disposed) return;
    final seat = _shown;
    final slot = seat == null ? null : _slots[seat];
    final div = slot?.div;
    final document = div?.ownerDocument;
    if (slot == null || div == null || !div.isConnected || !_alive(document)) {
      _toHolder();
      return;
    }
    for (final other in _slots.values) {
      if (other != slot) _clear(other);
    }
    if (_same(document, web.document)) {
      _dropCopy(slot);
      _moveElement(div);
    } else if (_adoptionRestarts == null) {
      // The probe answers in a few milliseconds; until then the element stays where it plays on.
      _toHolder();
      return;
    } else if (_adoptionRestarts! && _capturable) {
      if (_capture() == null) {
        _reconcile();
        return;
      }
      if (!_same(_element.ownerDocument, web.document) ||
          div.contains(_element)) {
        _moveElement(_holder());
      }
      _showCopy(slot, div);
    } else {
      _dropCopy(slot);
      _moveElement(div);
    }
    _fit(slot);
  }

  void _toHolder() {
    for (final slot in _slots.values) {
      _dropCopy(slot);
    }
    _moveElement(_holder());
  }

  /// Moves the element into [into], and notes a reload that move made.
  void _moveElement(web.Element into) {
    if (_same(_element.parentNode, into)) return;
    final crossing = !_same(_element.ownerDocument, into.ownerDocument);
    final at = _element.currentTime;
    final playing = !_element.paused;
    final before = _element.readyState;
    if (crossing) _watchPagehide(into.ownerDocument);
    into.append(_element);
    _styleElement();
    if (crossing &&
        before >= web.HTMLMediaElement.HAVE_METADATA &&
        _element.readyState == web.HTMLMediaElement.HAVE_NOTHING) {
      // A move during the reload of an earlier one keeps the earlier place: the element is at 0 then.
      if (_restart == null) {
        _restart = PictureRestart(
          at: Duration(microseconds: (at * 1e6).round()),
          playing: playing,
        );
        _restartSource = _element.currentSrc;
      }
      _move.value = PictureMove.restarts;
    }
    // The media session belongs to the window whose element plays.
    if (crossing) pictureCrossed(_element);
  }

  /// The reload a move made has its metadata, or failed: the app (or caney) puts the element back where it was.
  void _reloaded({required bool loaded}) {
    final restart = _restart;
    if (restart == null) return;
    _restart = null;
    // The app gave the element another source meanwhile: the place was in the one before.
    if (_element.currentSrc != _restartSource) return;
    final resume = _resume;
    if (resume != null) {
      unawaited(
        Future<void>.sync(() => resume(restart)).catchError(
          (Object error, StackTrace stack) => FlutterError.reportError(
            FlutterErrorDetails(
              exception: error,
              stack: stack,
              library: 'caney',
              context: ErrorDescription(
                'while resuming a picture after a move',
              ),
            ),
          ),
        ),
      );
    } else if (loaded) {
      _element.currentTime = restart.at.inMicroseconds / 1e6;
      if (restart.playing) _play(_element);
    }
  }

  /// A window the element or a copy went to: when it goes, the element comes back to the page before its document dies.
  void _watchPagehide(web.Document? document) {
    final window = document?.defaultView;
    if (window == null ||
        _same(window, web.window) ||
        _pagehides.any((each) => _same(each.$1, window))) {
      return;
    }
    final listener = ((web.Event _) {
      _dead.add(window);
      _pagehides.removeWhere((each) => _same(each.$1, window));
      if (_same(_element.ownerDocument, window.document)) _toHolder();
      for (final slot in _slots.values) {
        if (_same(slot.copy?.ownerDocument, window.document)) _dropCopy(slot);
      }
      _reconcile();
    }).toJS;
    window.addEventListener('pagehide', listener);
    _pagehides.add((window, listener));
  }

  /// The element's captured stream, one for its life; null where it cannot be captured.
  web.MediaStream? _capture() {
    final existing = _stream;
    if (existing != null) return existing;
    final JSObject element = _element;
    if (!element.has('captureStream')) {
      _setCapturable(false);
      return null;
    }
    try {
      final stream = element.callMethod<web.MediaStream>('captureStream'.toJS);
      stream
        ..addEventListener('addtrack', _onTracks)
        ..addEventListener('removetrack', _onTracks);
      return _stream = stream;
    } on Object {
      _setCapturable(false);
      return null;
    }
  }

  /// Asks again whether the element can be captured, as its source changes: protected content and a cross-origin source without
  /// CORS cannot be. Only where a move would reload it; elsewhere the element itself moves.
  void _retest() {
    if (_adoptionRestarts != true) {
      _setCapturable(true);
      return;
    }
    final JSObject element = _element;
    if (!element.has('captureStream')) {
      _setCapturable(false);
      return;
    }
    try {
      // The stream kept is made when a window first shows the element; this one only answers the question.
      final test = element.callMethod<web.MediaStream>('captureStream'.toJS);
      _retire(test);
      _setCapturable(true);
    } on Object {
      _setCapturable(false);
    }
    _reconcile();
  }

  void _setCapturable(bool capturable) {
    _capturable = capturable;
    _move.value = _adoptionRestarts == true && !capturable
        ? PictureMove.restarts
        : PictureMove.continuous;
  }

  void _showCopy(_Slot slot, web.HTMLElement div) {
    final existing = slot.copy;
    if (existing != null && _same(existing.parentNode, div)) return;
    _dropCopy(slot);
    // Made in the window's own document once the slot is there, and given the stream after: a copy adopted from the page would load
    // again.
    final copy =
        div.ownerDocument!.createElement('video') as web.HTMLVideoElement;
    copy
      ..muted = true
      ..defaultMuted = true
      ..autoplay = true
      ..playsInline = true
      ..setAttribute('data-caney', 'picture-copy');
    slot.copy = copy;
    _watchPagehide(div.ownerDocument);
    div.append(copy);
    copy.srcObject = _picture();
    copy.addEventListener('resize', _onEvent);
    _styleVideo(copy, slot);
    _play(copy);
  }

  void _play(web.HTMLMediaElement media) {
    unawaited(media.play().toDart.then<void>((_) {}, onError: (Object _) {}));
  }

  void _styleSlot(_Slot slot) {
    final div = slot.div;
    if (div == null) return;
    div.style.cssText =
        'width:100%;height:100%;overflow:hidden;position:relative;pointer-events:${slot.takesPointer ? 'auto' : 'none'}';
    _fit(slot);
  }

  _Slot? get _shownSlot => _shown == null ? null : _slots[_shown];

  void _styleElement() {
    final slot = _shownSlot;
    final inSlot = slot?.div?.contains(_element) ?? false;
    final style = _element.style;
    style
      ..setProperty('display', 'block')
      ..setProperty('width', '100%')
      ..setProperty('height', '100%')
      ..setProperty(
        'pointer-events',
        inSlot && slot!.takesPointer ? 'auto' : 'none',
      );
    if (inSlot) _styleVideo(_element, slot!);
  }

  void _styleVideo(web.HTMLMediaElement media, _Slot slot) {
    media.style
      ..setProperty('display', 'block')
      ..setProperty('width', '100%')
      ..setProperty('height', '100%')
      ..setProperty('object-fit', _objectFit(media, slot))
      ..setProperty('pointer-events', slot.takesPointer ? 'auto' : 'none');
  }

  void _fitAll() {
    for (final slot in _slots.values) {
      _fit(slot);
    }
  }

  void _fit(_Slot slot) {
    final copy = slot.copy;
    if (copy != null) _styleVideo(copy, slot);
    if (slot.div?.contains(_element) ?? false) _styleVideo(_element, slot);
  }

  /// `object-fit` for [slot]'s fit. `fitWidth` and `fitHeight` are `contain` or `cover`, whichever matches the width or the height
  /// for the picture's size now; `contain` until the size is known.
  String _objectFit(web.HTMLMediaElement media, _Slot slot) {
    switch (slot.fit) {
      case BoxFit.contain:
        return 'contain';
      case BoxFit.cover:
        return 'cover';
      case BoxFit.fill:
        return 'fill';
      case BoxFit.none:
        return 'none';
      case BoxFit.scaleDown:
        return 'scale-down';
      case BoxFit.fitWidth || BoxFit.fitHeight:
        final JSObject video = media;
        final width = (video['videoWidth'] as JSNumber?)?.toDartDouble ?? 0;
        final height = (video['videoHeight'] as JSNumber?)?.toDartDouble ?? 0;
        final box = slot.size;
        if (width <= 0 || height <= 0 || box.isEmpty || !box.isFinite) {
          return 'contain';
        }
        final wider = width / height >= box.width / box.height;
        return (slot.fit == BoxFit.fitWidth) == wider ? 'contain' : 'cover';
    }
  }

  @override
  void dispose() {
    if (_disposed) return;
    for (final seat in [..._slots.keys]) {
      _forget(seat);
    }
    _disposed = true;
    for (final type in _events) {
      _element.removeEventListener(type, _onEvent);
    }
    for (final (window, listener) in _pagehides) {
      window.removeEventListener('pagehide', listener);
    }
    _pagehides.clear();
    final stream = _stream;
    _stream = null;
    if (stream != null) {
      stream
        ..removeEventListener('addtrack', _onTracks)
        ..removeEventListener('removetrack', _onTracks);
      _retire(stream);
    }
    final home = _homeParent;
    if (home != null && home.isConnected) {
      final next = _homeNext;
      home.insertBefore(
        _element,
        next != null && _same(next.parentNode, home) ? next : null,
      );
    } else {
      _element.remove();
    }
    pictureGone(_element);
    final style = _style;
    if (style == null) {
      _element.removeAttribute('style');
    } else {
      _element.setAttribute('style', style);
    }
    _move.dispose();
  }
}
