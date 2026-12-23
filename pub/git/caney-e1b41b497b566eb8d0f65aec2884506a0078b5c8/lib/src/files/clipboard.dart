import 'dart:isolate';
import 'dart:typed_data';

import 'dib_png.dart';
import 'hdrop.dart';
import 'window_file.dart';
import 'windows_hub.dart';

/// `CF_UNICODETEXT`, `CF_HDROP`, `CF_DIB` and `CF_DIBV5`.
const cfUnicodeText = 13, cfHdrop = 15, cfDib = 8, cfDibV5 = 17;

/// The few clipboard calls a paste makes, one implementation over `dart:ffi` and stand-ins in tests.
abstract interface class ClipboardCalls {
  /// The registered format `PNG`; 0 when it has none.
  int get pngFormat;

  /// `OpenClipboard`: false when another program holds it.
  bool open();

  /// `CloseClipboard`.
  void close();

  /// A short wait before the clipboard is tried again.
  void wait();

  /// `IsClipboardFormatAvailable`; needs no open clipboard.
  bool available(int format);

  /// Whether the text on the open clipboard has a first character.
  bool textNotEmpty();

  /// A copy of the open clipboard's [format].
  Uint8List? data(int format);

  /// Narrow file names in the system's code page.
  String narrow(Uint8List bytes);
}

/// A picture pasted: a PNG, or a bitmap made into one when it is read, away from the UI's isolate.
final class PastedPicture implements WindowFile {
  PastedPicture.png(Uint8List this._png) : _dib = null;

  PastedPicture.dib(Uint8List this._dib) : _png = null;

  final Uint8List? _png;
  final Uint8List? _dib;

  @override
  String get name => 'image.png';

  @override
  String get mimeType => 'image/png';

  /// Known for a PNG; a bitmap's PNG is made when it is read.
  @override
  int? get size => _png?.length;

  @override
  String? get path => null;

  @override
  Future<Uint8List> readAsBytes() async {
    final given = _png;
    if (given != null) return given;
    final dib = _dib!;
    final png = await Isolate.run(() => pngOfDib(dib));
    if (png == null) {
      throw const FormatException('The pasted bitmap cannot be read.');
    }
    return png;
  }
}

/// What a paste finds on the clipboard: files (`CF_HDROP`), else a picture (`PNG`, else `CF_DIBV5`, else `CF_DIB`), and whether
/// there is text. The clipboard is opened only when there are files or a picture, for the least time, and always closed.
final class ClipboardFormats implements ClipboardReader {
  ClipboardFormats(this.calls, {this.filesOf = desktopFilesOf});

  final ClipboardCalls calls;
  final List<WindowFile> Function(List<String> paths) filesOf;

  /// How many times the clipboard is tried while another program holds it (a clipboard manager reading it).
  static const attempts = 10;

  bool _open() {
    for (var attempt = 0; attempt < attempts; attempt++) {
      if (attempt > 0) calls.wait();
      if (calls.open()) return true;
    }
    return false;
  }

  @override
  ClipContents? read({required bool withText}) {
    final png = calls.pngFormat;
    final hasFiles = calls.available(cfHdrop);
    final hasPicture =
        !hasFiles &&
        ((png != 0 && calls.available(png)) ||
            calls.available(cfDibV5) ||
            calls.available(cfDib));
    final mayText = calls.available(cfUnicodeText);
    if (!hasFiles && !hasPicture) {
      return (hasText: mayText, hasFiles: false, files: const []);
    }
    if (!_open()) return null;
    try {
      final hasText = mayText && calls.textNotEmpty();
      if (hasText && !withText) {
        return (hasText: true, hasFiles: true, files: const []);
      }
      final files = <WindowFile>[];
      if (hasFiles) {
        final block = calls.data(cfHdrop);
        final paths = block == null
            ? const <String>[]
            : dropFilesOf(block, narrow: calls.narrow);
        if (paths.isNotEmpty) files.addAll(filesOf(paths));
      } else {
        final bytes = png != 0 && calls.available(png) ? calls.data(png) : null;
        if (bytes != null && bytes.isNotEmpty) {
          files.add(PastedPicture.png(bytes));
        } else {
          for (final format in const [cfDibV5, cfDib]) {
            if (!calls.available(format)) continue;
            final dib = calls.data(format);
            if (dib != null && dibReadable(dib)) {
              files.add(PastedPicture.dib(dib));
              break;
            }
          }
        }
      }
      return (hasText: hasText, hasFiles: files.isNotEmpty, files: files);
    } finally {
      calls.close();
    }
  }
}
