import 'dart:js_interop';
import 'dart:ui' show Offset, VoidCallback;

import 'package:flutter/services.dart' show KeyEvent;
import 'package:web/web.dart' as web;

import '../web/view_document_web.dart';
import 'browser_file.dart';
import 'rules.dart';
import 'window_file.dart';

typedef _DropPlace = ({
  web.Element? host,
  int? Function(Offset where) hit,
  void Function(List<WindowFile> files) onFiles,
  void Function(bool over) onOver,
});

typedef _PastePlace = ({
  bool Function() focused,
  int Function() depth,
  bool alsoWithText,
  void Function(List<WindowFile> files) onFiles,
});

typedef _TextPlace = ({
  bool Function() focused,
  void Function(String text) onText,
});

bool _same(JSAny? a, JSAny? b) => a.strictEquals(b).toDart;

/// What answers for the drops and pastes of one window's document: one pair of drag listeners and one paste listener, whoever
/// asks for them. It lets go of the document when nobody does.
final class _Hub {
  _Hub(this.document) {
    for (final type in const ['dragenter', 'dragover']) {
      document.addEventListener(type, _over, true.toJS);
    }
    document.addEventListener('dragleave', _leave, true.toJS);
    document.addEventListener('drop', _drop, true.toJS);
    document.addEventListener('paste', _paste, true.toJS);
  }

  final web.Document document;
  final drops = <_DropPlace>[];
  final pastes = <_PastePlace>[];
  final texts = <_TextPlace>[];
  int guards = 0;
  _DropPlace? _current;

  bool get unused =>
      drops.isEmpty && pastes.isEmpty && texts.isEmpty && guards == 0;

  late final JSFunction _over = ((web.Event event) {
    final drag = event as web.DragEvent;
    // Only a drag that carries files is answered; a drag of text inside a field is the browser's own.
    if (!_carriesFiles(drag)) return;
    event.preventDefault();
    final taker = _taker(drag);
    drag.dataTransfer?.dropEffect = taker == null ? 'none' : 'copy';
    _setOver(taker);
  }).toJS;

  late final JSFunction _leave = ((web.Event event) {
    final drag = event as web.DragEvent;
    // The pointer left the document, not one element for another.
    if (drag.relatedTarget == null) _setOver(null);
  }).toJS;

  late final JSFunction _drop = ((web.Event event) {
    final drag = event as web.DragEvent;
    if (!_carriesFiles(drag)) return;
    // Cancelled wherever it lands, so the browser never opens the file and takes the window away from the app.
    event.preventDefault();
    final place = _taker(drag);
    _setOver(null);
    if (place == null) return;
    final files = browserFilesOf(drag.dataTransfer?.files);
    if (files.isEmpty) return;
    event.stopImmediatePropagation();
    place.onFiles(files);
  }).toJS;

  late final JSFunction _paste = ((web.Event event) {
    final clip = (event as web.ClipboardEvent).clipboardData;
    if (clip == null) return;
    if (!_pasteFiles(event, clip)) _pasteText(event, clip);
  }).toJS;

  void _pasteText(web.Event event, web.DataTransfer clip) {
    for (final place in texts.toList()) {
      if (!place.focused()) continue;
      // Or the browser types it into the engine's field a second time.
      event.preventDefault();
      event.stopImmediatePropagation();
      place.onText(clip.getData('text/plain'));
      return;
    }
  }

  /// Whether an area took the files.
  bool _pasteFiles(web.Event event, web.DataTransfer clip) {
    final files = browserFilesOf(clip.files);
    if (files.isEmpty) return false;
    _PastePlace? place;
    for (final candidate in pastes.toList()) {
      if (!candidate.focused()) continue;
      if (place == null || candidate.depth() > place.depth()) place = candidate;
    }
    if (place == null) return false;
    final verdict = pasteVerdict(
      hasFiles: true,
      hasText: clip.getData('text/plain').isNotEmpty,
      alsoWithText: place.alsoWithText,
    );
    if (verdict.keepsFromField) event.preventDefault();
    if (verdict.give) {
      event.stopImmediatePropagation();
      place.onFiles(files);
    }
    return verdict.give;
  }

  bool _carriesFiles(web.DragEvent event) {
    final types = event.dataTransfer?.types;
    if (types == null) return false;
    for (var at = 0; at < types.length; at++) {
      if (types[at].toDart == 'Files') return true;
    }
    return false;
  }

  _DropPlace? _taker(web.DragEvent event) {
    final positions = <int?>[];
    final candidates = drops.toList();
    for (final place in candidates) {
      final box = place.host?.getBoundingClientRect();
      positions.add(
        place.hit(
          Offset(
            event.clientX - (box?.left ?? 0),
            event.clientY - (box?.top ?? 0),
          ),
        ),
      );
    }
    final at = innermostPlace(positions);
    return at == null ? null : candidates[at];
  }

  void _setOver(_DropPlace? place) {
    if (identical(_current, place)) return;
    _current?.onOver(false);
    _current = place;
    place?.onOver(true);
  }

  void release() {
    if (!unused) return;
    _hubs.remove(this);
    for (final type in const ['dragenter', 'dragover']) {
      document.removeEventListener(type, _over, true.toJS);
    }
    document.removeEventListener('dragleave', _leave, true.toJS);
    document.removeEventListener('drop', _drop, true.toJS);
    document.removeEventListener('paste', _paste, true.toJS);
  }
}

final _hubs = <_Hub>[];

_Hub _hubOf(web.Document document) {
  for (final hub in _hubs) {
    if (_same(hub.document, document)) return hub;
  }
  final hub = _Hub(document);
  _hubs.add(hub);
  return hub;
}

web.Document _documentOf(int? viewId) =>
    (viewId == null ? null : documentOfView(viewId)) ?? web.document;

/// Answers every drag of files over [document] from now until the returned function is called: the browser shows that a file
/// cannot be dropped where no area takes it and never opens it, so a dropped file does not take the window away from the app.
VoidCallback guardDocument(web.Document document) {
  final hub = _hubOf(document);
  hub.guards++;
  var done = false;
  return () {
    if (done) return;
    done = true;
    hub.guards--;
    hub.release();
  };
}

/// Hears the files dropped in the document of the window the view [viewId] is drawn in (the page's own when it is null).
/// [hit] says where on the hit-test path the area is at a point of the view's own coordinates, or null when it is not on it.
VoidCallback listenFileDrops(
  int? viewId, {
  required int? Function(Offset where) hit,
  required void Function(List<WindowFile> files) onFiles,
  required void Function(bool over) onOver,
}) {
  final hub = _hubOf(_documentOf(viewId));
  final place = (
    host: viewId == null ? null : hostOfView(viewId),
    hit: hit,
    onFiles: onFiles,
    onOver: onOver,
  );
  hub.drops.add(place);
  return () {
    hub.drops.remove(place);
    if (identical(hub._current, place)) hub._current = null;
    hub.release();
  };
}

/// Hears the files pasted in the document of the window the view [viewId] is drawn in, while [focused] says the area has the focus;
/// of the areas that do, the one with the greatest [depth] gets them.
VoidCallback listenFilePastes(
  int? viewId, {
  required bool Function() focused,
  required int Function() depth,
  required bool alsoWithText,
  required void Function(List<WindowFile> files) onFiles,
  required VoidCallback Function(KeyEvent event) holdKey,
}) {
  final hub = _hubOf(_documentOf(viewId));
  final place = (
    focused: focused,
    depth: depth,
    alsoWithText: alsoWithText,
    onFiles: onFiles,
  );
  hub.pastes.add(place);
  return () {
    hub.pastes.remove(place);
    hub.release();
  };
}

/// Whether the paste keys are left to the browser, whose `paste` event then has the text and asks for no leave.
const pastesByEvent = true;

/// Hears each paste in the document of the window the view [viewId] is drawn in, while [focused]; the text is '' where the paste has none.
VoidCallback listenTextPastes(
  int? viewId, {
  required bool Function() focused,
  required void Function(String text) onText,
}) {
  final hub = _hubOf(_documentOf(viewId));
  final place = (focused: focused, onText: onText);
  hub.texts.add(place);
  return () {
    hub.texts.remove(place);
    hub.release();
  };
}
