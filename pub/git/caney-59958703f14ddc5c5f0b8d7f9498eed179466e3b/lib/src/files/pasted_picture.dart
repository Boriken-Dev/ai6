import 'dart:isolate';
import 'dart:typed_data';

import 'window_file.dart';

/// A picture pasted, named `image.png`: a PNG as it was, or another form made into one when it is read, away from the UI's
/// isolate.
final class PastedPicture implements WindowFile {
  PastedPicture.png(Uint8List this._png) : _raw = null, _convert = null;

  /// [convert] makes the PNG of [raw], or null; it runs in another isolate, so it holds nothing of this one.
  PastedPicture.converted(
    Uint8List this._raw,
    Uint8List? Function(Uint8List raw) this._convert,
  ) : _png = null;

  final Uint8List? _png;
  final Uint8List? _raw;
  final Uint8List? Function(Uint8List raw)? _convert;

  @override
  String get name => 'image.png';

  @override
  String get mimeType => 'image/png';

  /// Known for a PNG; another form's PNG is made when it is read.
  @override
  int? get size => _png?.length;

  @override
  String? get path => null;

  @override
  Future<Uint8List> readAsBytes() async {
    final given = _png;
    if (given != null) return given;
    final raw = _raw!;
    final convert = _convert!;
    final png = await Isolate.run(() => convert(raw));
    if (png == null) {
      throw const FormatException('The pasted picture cannot be read.');
    }
    return png;
  }
}
