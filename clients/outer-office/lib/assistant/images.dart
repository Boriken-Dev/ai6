import 'dart:async';
import 'dart:convert';
import 'dart:typed_data';

import 'package:caney/pictures.dart'
    show FittedPicture, PictureRow, PictureUnfit, fitPicture, picturesAmong;
import 'package:caney/window_files.dart' show PickAnswer, WindowFile;
import 'package:material_ui/material_ui.dart';

/// The most bytes and pixels of an edge a picture is sent with: the gateway's default for a
/// message's image, and more than a model looks at.
const _sentBytes = 5 * 1024 * 1024;
const _sentEdge = 2048;

/// An image the person adds to a message, before it is sent.
class OutgoingImage {
  const OutgoingImage(this.mediaType, this.bytes);

  /// `image/png`, `image/jpeg`, `image/webp` or `image/gif`.
  final String mediaType;
  final Uint8List bytes;

  /// The message frame's form: `{media_type, data}`, the bytes as base64.
  Map<String, Object?> toJson() => {
    'media_type': mediaType,
    'data': base64Encode(bytes),
  };
}

/// The media types the file chooser offers, and the extensions a desktop's chooser filters by.
const imageAccept = [
  'image/png',
  'image/jpeg',
  'image/webp',
  'image/gif',
  '.png',
  '.jpg',
  '.jpeg',
  '.webp',
  '.gif',
];

/// Asks the person for files from the window [context] is in: caney's `pickFiles`, which a test
/// replaces.
typedef FilePicker = Future<PickAnswer> Function(
  BuildContext context, {
  bool multiple,
  List<String> accept,
});

/// The files and picture a paste would give now, read in the click that asks: caney's
/// `clipboardFiles`, which a test replaces. It is alsoWithText for the chat's own paste, so the
/// button gives what the key would.
typedef ClipboardReader = Future<List<WindowFile>> Function(
  BuildContext context, {
  bool alsoWithText,
});

/// A file that did not become a picture, and why.
typedef RefusedImage = ({String name, PictureUnfit why});

/// The pictures among the files the person gave, as they are sent, and the files that are none.
typedef ImagesFound = ({
  List<OutgoingImage> images,
  List<RefusedImage> refused,
});

/// Each picture of [files] made small enough to send and without its metadata, a photograph's
/// place among it, turned upright since a model may not heed EXIF. Every other file is in
/// `refused`, never dropped in silence.
Future<ImagesFound> imagesToSend(List<WindowFile> files) async {
  final found = await picturesAmong(files);
  final images = <OutgoingImage>[];
  final refused = <RefusedImage>[...found.others];
  for (final (:name, :bytes) in found.pictures) {
    switch (await fitPicture(
      bytes,
      maxBytes: _sentBytes,
      maxEdge: _sentEdge,
      upright: true,
    )) {
      case FittedPicture(:final bytes, :final type):
        images.add(OutgoingImage(type, bytes));
      case final PictureUnfit why:
        refused.add((name: name, why: why));
    }
  }
  return (images: images, refused: refused);
}

/// What the person says of the files [imagesToSend] refused; null when there are none.
String? refusedImagesNotice(BuildContext context, List<RefusedImage> refused) {
  if (refused.isEmpty) return null;
  final unread = [
    for (final file in refused)
      if (file.why == PictureUnfit.notAPicture) file.name,
  ];
  final names = unread.length > 3
      ? '${unread.take(3).join(', ')} and ${unread.length - 3} more'
      : unread.join(', ');
  return [
    if (unread.length == 1)
      '$names is not a picture that can be read, so it was not added.',
    if (unread.length > 1)
      '$names are not pictures that can be read, so they were not added.',
    for (final (:name, :why) in refused)
      if (why != PictureUnfit.notAPicture) '$name: ${why.message(context)}',
  ].join('\n');
}

/// The pictures added to the message being written. It lives beside the draft's text in the
/// chat's state, so the chat shows the same ones in the page and in its window.
class ComposerImages extends ChangeNotifier {
  List<OutgoingImage> _images = const [];

  /// The pictures, in the order they were added.
  List<OutgoingImage> get images => _images;

  /// Adds [more] after the ones there.
  void addAll(Iterable<OutgoingImage> more) {
    if (more.isEmpty) return;
    _images = [..._images, ...more];
    notifyListeners();
  }

  /// Takes the picture at [index] away.
  void removeAt(int index) {
    _images = [..._images]..removeAt(index);
    notifyListeners();
  }

  /// Takes every picture away, as a sent message does.
  void clear() {
    if (_images.isEmpty) return;
    _images = const [];
    notifyListeners();
  }
}

/// Reads an image of the conversation by its digest; `null` when it is not there any more.
typedef ImageLoader = Future<Uint8List?> Function(String sha256);

/// An image of the conversation, stored at the gateway, read through [loader].
class StoredImage extends StatefulWidget {
  const StoredImage({
    required this.sha256,
    required this.loader,
    this.label = 'Image',
    this.size = 96,
    super.key,
  });

  final String sha256;
  final ImageLoader loader;
  final String label;
  final double size;

  @override
  State<StoredImage> createState() => _StoredImageState();
}

class _StoredImageState extends State<StoredImage> {
  late Future<Uint8List?> _bytes = widget.loader(widget.sha256);

  @override
  void didUpdateWidget(StoredImage old) {
    super.didUpdateWidget(old);
    if (old.sha256 != widget.sha256) _bytes = widget.loader(widget.sha256);
  }

  @override
  Widget build(BuildContext context) => FutureBuilder<Uint8List?>(
    future: _bytes,
    builder: (context, snapshot) => switch (snapshot.data) {
      final bytes? => PictureRow(
        pictures: [(name: widget.label, bytes: bytes)],
        size: widget.size,
      ),
      null => SizedBox.square(
        dimension: widget.size,
        child: Center(
          child: snapshot.connectionState == ConnectionState.done
              ? Tooltip(
                  message: 'This image is no longer kept.',
                  child: const Icon(Icons.hide_image_outlined),
                )
              : const CircularProgressIndicator(),
        ),
      ),
    },
  );
}

/// A drawing enlarged over the app, panned and zoomed with the pointer, the wheel or two fingers.
class ImageViewer extends StatelessWidget {
  const ImageViewer({required this.child, this.label = 'Image', super.key});

  /// What is enlarged.
  final Widget child;
  final String label;

  /// Opens [child] enlarged; Escape or the close control ends it.
  static Future<void> showWidget(
    BuildContext context,
    Widget child, {
    String label = 'Image',
  }) => showDialog<void>(
    context: context,
    barrierLabel: 'Close the enlarged image',
    builder: (context) => ImageViewer(label: label, child: child),
  );

  @override
  Widget build(BuildContext context) => Dialog.fullscreen(
    backgroundColor: Colors.black87,
    child: Stack(
      children: [
        Positioned.fill(
          child: InteractiveViewer(
            key: const ValueKey('image-viewer'),
            minScale: 0.5,
            maxScale: 8,
            child: Center(child: child),
          ),
        ),
        Positioned(
          top: 8,
          right: 8,
          child: IconButton.filled(
            tooltip: 'Close',
            onPressed: () => Navigator.pop(context),
            icon: const Icon(Icons.close),
          ),
        ),
      ],
    ),
  );
}
