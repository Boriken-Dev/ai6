import 'dart:typed_data';
import 'dart:ui' show Offset;

/// The paths a `CF_HDROP` block holds: a `DROPFILES` header (offset of the names, a point, two flags), then the names, each ended by a
/// zero, and an empty one at the end. Wide names are UTF-16; narrow ones are given to [narrow], in the system's code page, and left
/// out when it is null. Nothing past the end of [block] is read: a block cut short gives the names it holds.
List<String> dropFilesOf(
  Uint8List block, {
  String Function(Uint8List bytes)? narrow,
}) {
  if (block.length < 20) return const [];
  final data = ByteData.sublistView(block);
  final start = data.getUint32(0, Endian.little);
  final wide = data.getUint32(16, Endian.little) != 0;
  if (start < 20 || start >= block.length) return const [];
  final paths = <String>[];
  if (wide) {
    final units = <int>[];
    for (var at = start; at + 1 < block.length; at += 2) {
      final unit = data.getUint16(at, Endian.little);
      if (unit != 0) {
        units.add(unit);
        continue;
      }
      if (units.isEmpty) break;
      paths.add(String.fromCharCodes(units));
      units.clear();
    }
    if (units.isNotEmpty) paths.add(String.fromCharCodes(units));
  } else {
    if (narrow == null) return const [];
    var from = start;
    for (var at = start; at <= block.length; at++) {
      if (at < block.length && block[at] != 0) continue;
      if (at == from) break;
      paths.add(narrow(Uint8List.sublistView(block, from, at)));
      from = at + 1;
    }
  }
  return paths;
}

/// The point of a view, in logical pixels, of the physical screen point ([x], [y]) over a window whose client area begins at
/// ([clientX], [clientY]) on the screen, at that window's [dpi] (96 is a scale of 1; 0, unknown, is read as 96).
Offset viewPointOf({
  required int x,
  required int y,
  required int clientX,
  required int clientY,
  required int dpi,
}) {
  final scale = dpi <= 0 ? 1.0 : dpi / 96;
  return Offset((x - clientX) / scale, (y - clientY) / scale);
}
