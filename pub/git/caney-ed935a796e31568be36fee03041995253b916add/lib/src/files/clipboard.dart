import 'dart:typed_data';

import 'desktop_hub.dart';
import 'dib_png.dart';
import 'hdrop.dart';
import 'pasted_picture.dart';
import 'window_file.dart';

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

/// Opens the clipboard, by [open] where it is not [ClipboardCalls.open], tried again for a moment while another program holds it (a
/// clipboard manager reading it).
bool openClipboard(ClipboardCalls calls, [bool Function()? open]) {
  for (var attempt = 0; attempt < ClipboardFormats.attempts; attempt++) {
    if (attempt > 0) calls.wait();
    if ((open ?? calls.open)()) return true;
  }
  return false;
}

/// What a paste finds on the clipboard: files (`CF_HDROP`), else a picture (`PNG`, else `CF_DIBV5`, else `CF_DIB`), and whether
/// there is text. The clipboard is opened only when there are files or a picture, for the least time, and always closed.
final class ClipboardFormats implements ClipboardReader {
  ClipboardFormats(this.calls, {this.filesOf = desktopFilesOf});

  final ClipboardCalls calls;
  final List<WindowFile> Function(List<String> paths) filesOf;

  /// How many times the clipboard is tried while another program holds it.
  static const attempts = 10;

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
    if (!openClipboard(calls)) return null;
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
              files.add(PastedPicture.converted(dib, pngOfDib));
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
