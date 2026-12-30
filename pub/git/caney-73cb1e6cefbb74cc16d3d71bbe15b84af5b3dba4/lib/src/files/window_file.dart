import 'dart:typed_data';

/// A file the person gave: dropped, pasted or picked. Its bytes are read when asked, never before.
abstract interface class WindowFile {
  /// The file's name, without a folder.
  String get name;

  /// The media type the platform knows for it, or null.
  String? get mimeType;

  /// The size in bytes, known before reading; null when the platform does not say.
  int? get size;

  /// Where the file is on a desktop; null in a browser, which gives no path.
  String? get path;

  /// Reads the whole file.
  Future<Uint8List> readAsBytes();
}

/// What [pickFiles] came back with.
sealed class PickAnswer {
  const PickAnswer();
}

/// The person chose [files] (at least one).
final class PickedFiles extends PickAnswer {
  const PickedFiles(this.files);

  final List<WindowFile> files;
}

/// The person closed the chooser without choosing.
final class PickCancelled extends PickAnswer {
  const PickCancelled();
}

/// The platform did not open a chooser: in a browser, the click is not counted (it has run out).
final class PickRefused extends PickAnswer {
  const PickRefused();
}

/// What [pickFolder] came back with.
sealed class FolderAnswer {
  const FolderAnswer();
}

/// The person chose the folder at [path].
final class PickedFolder extends FolderAnswer {
  const PickedFolder(this.path);

  final String path;
}

/// The person closed the chooser without choosing.
final class FolderCancelled extends FolderAnswer {
  const FolderCancelled();
}

/// No folder's path can be had: a browser gives none, or the platform did not open a chooser.
final class FolderRefused extends FolderAnswer {
  const FolderRefused();
}

/// What [pickNewFile] came back with.
sealed class NewFileAnswer {
  const NewFileAnswer();
}

/// The person chose [path] for a file to be made, or with `pickExistingOrNewFile` one that is there. Nothing was made there;
/// look before writing.
final class PickedNewFile extends NewFileAnswer {
  const PickedNewFile(this.path);

  final String path;
}

/// The person closed the chooser without choosing.
final class NewFileCancelled extends NewFileAnswer {
  const NewFileCancelled();
}

/// No path can be had: a browser gives none, or the platform did not open a chooser.
final class NewFileRefused extends NewFileAnswer {
  const NewFileRefused();
}

/// What [saveFile] came back with.
sealed class SaveAnswer {
  const SaveAnswer();
}

/// The file was handed on. [path] is where on a desktop; a browser says neither where nor whether the person kept it, so it is null.
final class Saved extends SaveAnswer {
  const Saved({this.path});

  final String? path;
}

/// The person closed the save dialog without choosing a place.
final class SaveCancelled extends SaveAnswer {
  const SaveCancelled();
}

/// The platform could not save: in a browser, there is no window to download from.
final class SaveRefused extends SaveAnswer {
  const SaveRefused();
}

/// What `clipboardText` gave.
sealed class PasteAnswer {
  const PasteAnswer();
}

/// The clipboard's text; empty when it holds none.
final class PastedText extends PasteAnswer {
  const PastedText(this.text);

  final String text;
}

/// The platform did not give it: a browser with no permission, no click, or a page that is not on https.
final class PasteRefused extends PasteAnswer {
  const PasteRefused();
}

/// The platform did not answer in time, as a browser whose question to the person is still open.
final class PasteUnanswered extends PasteAnswer {
  const PasteUnanswered();
}
