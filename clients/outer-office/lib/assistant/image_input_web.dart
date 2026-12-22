import 'dart:async';
import 'dart:js_interop';
import 'dart:typed_data';

import 'package:web/web.dart' as web;

import 'images.dart';

/// The browser's: images pasted into the document of the window the person is in, and files picked
/// with a dialog of that window. A browser window of the app is its own document, which a listener
/// on the page's `web.document` does not hear.
ImageInput imageInput() => _Browser();

/// [document] as the browser's, which is the page's when null. A window's document is of another
/// realm, so `is` does not know it: a plain cast.
web.Document _documentOf(Object? document) =>
    document == null ? web.document : document as web.Document;

class _Browser implements ImageInput {
  @override
  bool get canPick => true;

  @override
  Future<List<OutgoingImage>> pick({Object? document}) {
    final done = Completer<List<OutgoingImage>>();
    final input =
        _documentOf(document).createElement('input') as web.HTMLInputElement
          ..type = 'file'
          ..accept = 'image/png,image/jpeg,image/webp,image/gif'
          ..multiple = true;
    input.onchange = ((web.Event _) {
      unawaited(_read(input.files).then(done.complete));
    }).toJS;
    input.oncancel = ((web.Event _) {
      if (!done.isCompleted) done.complete(const []);
    }).toJS;
    input.click();
    return done.future;
  }

  @override
  Stream<OutgoingImage> pasted({Object? document}) {
    final target = _documentOf(document);
    late final StreamController<OutgoingImage> images;
    JSFunction? listener;
    images = StreamController<OutgoingImage>(
      onListen: () {
        listener = ((web.ClipboardEvent event) {
          unawaited(
            _read(event.clipboardData?.files).then((found) {
              for (final image in found) {
                if (!images.isClosed) images.add(image);
              }
            }),
          );
        }).toJS;
        target.addEventListener('paste', listener);
      },
      onCancel: () {
        if (listener case final listener?) {
          target.removeEventListener('paste', listener);
        }
      },
    );
    return images.stream;
  }
}

/// The images among [files], by their bytes.
Future<List<OutgoingImage>> _read(web.FileList? files) async {
  final found = <OutgoingImage>[];
  if (files == null) return found;
  for (var index = 0; index < files.length; index++) {
    final file = files.item(index);
    if (file == null) continue;
    final buffer = await file.arrayBuffer().toDart;
    if (OutgoingImage.sniff(Uint8List.view(buffer.toDart)) case final image?) {
      found.add(image);
    }
  }
  return found;
}
