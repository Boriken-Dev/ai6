// A file as the app read it, what type it is and its text.
import 'dart:convert';
import 'dart:typed_data';

import '../pictures/header.dart';

/// A file as the app read it, or as much of it as it read. Nothing is opened by its name.
final class ViewedFile {
  ViewedFile(
    this.name, {
    this.bytes,
    String? text,
    this.size,
    this.mimeType,
    this._cut = false,
  }) : assert(bytes != null || text != null, 'a file has bytes or text'),
       _given = text;

  /// Its name, or a path: the ending says what a text is.
  final String name;

  /// What was read. Null where the app gave text.
  final Uint8List? bytes;

  /// The size of the whole file in bytes, where only a part was read.
  final int? size;

  /// What the app knows it as. The bytes are believed first.
  final String? mimeType;

  final String? _given;
  final bool _cut;

  /// Whether only a part of the file is here.
  late final bool cut = _cut || (size != null && size! > read);

  /// The bytes that are here.
  late final int read = bytes?.length ?? utf8.encode(_given!).length;

  /// The name's ending in lower case, without the dot; empty for none.
  late final String extension = () {
    final base = name.substring(name.lastIndexOf(RegExp(r'[/\\]')) + 1);
    final dot = base.lastIndexOf('.');
    return dot <= 0 ? '' : base.substring(dot + 1).toLowerCase();
  }();

  /// Its MIME type: from what its bytes are, then from [mimeType], then from its name, then from how its text begins.
  late final String type = _type();

  /// Its text, or null for a file that is not text.
  late final String? text = () {
    final given = _given;
    if (given != null) return given.contains('\u0000') ? null : given;
    return _binary ? null : _decode(bytes!, cut: cut);
  }();

  late final bool _binary = _looksBinary();

  bool _starts(List<int> magic, [int at = 0]) {
    final b = bytes;
    if (b == null || b.length < at + magic.length) return false;
    for (var i = 0; i < magic.length; i++) {
      if (b[at + i] != magic[i]) return false;
    }
    return true;
  }

  /// What the first bytes say it is, for what has a signature.
  late final String? _signature = () {
    final b = bytes;
    if (b == null) return null;
    if (_starts('%PDF-'.codeUnits)) return 'application/pdf';
    if (_starts(const [0x50, 0x4b, 0x03, 0x04])) return 'application/zip';
    if (_starts(const [0x1f, 0x8b])) return 'application/gzip';
    return switch (pictureFormatOf(b)) {
      PictureFormat.png => 'image/png',
      PictureFormat.jpeg => 'image/jpeg',
      PictureFormat.gif => 'image/gif',
      PictureFormat.webp => 'image/webp',
      // Two letters alone say little: a text may begin with them.
      PictureFormat.bmp when _controls(b) => 'image/bmp',
      PictureFormat.heif =>
        _starts('avif'.codeUnits, 8) ? 'image/avif' : 'image/heic',
      _ => null,
    };
  }();

  static bool _controls(Uint8List b) =>
      b.take(64).any((byte) => byte < 9 || byte == 0);

  bool get _utf16 => _starts(const [0xff, 0xfe]) || _starts(const [0xfe, 0xff]);

  bool _looksBinary() {
    if (_signature != null) return true;
    final b = bytes!;
    if (_utf16) return false;
    final head = b.length > 65536 ? b.sublist(0, 65536) : b;
    var odd = 0;
    for (final byte in head) {
      if (byte == 0) return true;
      if (byte < 32 &&
          byte != 9 &&
          byte != 10 &&
          byte != 12 &&
          byte != 13 &&
          byte != 27) {
        odd++;
      }
    }
    if (odd > head.length ~/ 10) return true;
    final read = utf8.decode(head, allowMalformed: true);
    var bad = 0;
    for (var i = 0; i < read.length; i++) {
      if (read.codeUnitAt(i) == 0xfffd) bad++;
    }
    return bad > 2 && bad > read.length ~/ 10;
  }

  static String _decode(Uint8List b, {required bool cut}) {
    if (b.length >= 2 &&
        (b[0] == 0xff && b[1] == 0xfe || b[0] == 0xfe && b[1] == 0xff)) {
      final little = b[0] == 0xff;
      final units = Uint16List(b.length ~/ 2 - 1);
      for (var i = 0; i < units.length; i++) {
        final low = b[2 + i * 2 + (little ? 0 : 1)];
        final high = b[2 + i * 2 + (little ? 1 : 0)];
        units[i] = high << 8 | low;
      }
      return String.fromCharCodes(units);
    }
    var from = 0, end = b.length;
    if (end >= 3 && b[0] == 0xef && b[1] == 0xbb && b[2] == 0xbf) from = 3;
    // A cut may leave the start of a character at the end.
    if (cut) {
      for (var back = 1; back <= 3 && end - back >= from; back++) {
        final byte = b[end - back];
        if (byte & 0xc0 == 0x80) continue;
        final need = byte >= 0xf0
            ? 4
            : byte >= 0xe0
            ? 3
            : byte >= 0xc0
            ? 2
            : 1;
        if (need > back) end -= back;
        break;
      }
    }
    return utf8.decode(
      Uint8List.sublistView(b, from, end),
      allowMalformed: true,
    );
  }

  static const _byEnding = {
    'md': 'text/markdown',
    'markdown': 'text/markdown',
    'mdown': 'text/markdown',
    'diff': 'text/x-diff',
    'patch': 'text/x-diff',
    'json': 'application/json',
    'geojson': 'application/json',
    'yaml': 'application/yaml',
    'yml': 'application/yaml',
    'toml': 'application/toml',
    'csv': 'text/csv',
    'tsv': 'text/tab-separated-values',
    'tab': 'text/tab-separated-values',
    'txt': 'text/plain',
    'log': 'text/plain',
    'svg': 'image/svg+xml',
    'png': 'image/png',
    'jpg': 'image/jpeg',
    'jpeg': 'image/jpeg',
    'gif': 'image/gif',
    'webp': 'image/webp',
    'bmp': 'image/bmp',
    'avif': 'image/avif',
    'heic': 'image/heic',
    'pdf': 'application/pdf',
    'zip': 'application/zip',
    'gz': 'application/gzip',
  };

  static const _others = {
    'text/x-markdown': 'text/markdown',
    'text/x-patch': 'text/x-diff',
    'text/yaml': 'application/yaml',
    'text/x-yaml': 'application/yaml',
    'application/x-yaml': 'application/yaml',
    'text/json': 'application/json',
    'text/toml': 'application/toml',
    'application/csv': 'text/csv',
  };

  /// [mimeType] without its parameters, or null where it says less than the bytes or the name would.
  String? get _said {
    var bare = mimeType?.split(';').first.trim().toLowerCase();
    if (bare == null || bare.isEmpty) return null;
    if (bare == 'application/octet-stream' || bare == 'text/plain') return null;
    bare = _others[bare] ?? bare;
    return bare.endsWith('+json') ? 'application/json' : bare;
  }

  String _type() {
    final signature = _signature;
    if (signature != null) return signature;
    final said = _said;
    final named = _byEnding[extension];
    final words = text;
    if (words == null) {
      bool fits(String? type) =>
          type != null &&
          !type.startsWith('text/') &&
          type != 'application/json' &&
          type != 'image/svg+xml';
      if (fits(said)) return said!;
      return fits(named) ? named! : 'application/octet-stream';
    }
    if (words.startsWith('diff --git ')) return 'text/x-diff';
    // A picture's type on what reads as text is wrong.
    bool fits(String? type) =>
        type != null && (!type.startsWith('image/') || type == 'image/svg+xml');
    if (fits(said)) return said!;
    if (fits(named)) return named!;
    return _sniffed(words) ?? 'text/plain';
  }

  static final _fromTo = RegExp(
    r'^--- .*\r?\n\+\+\+ .*\r?\n@@ -\d',
    multiLine: true,
  );

  String? _sniffed(String words) {
    final head = words.length > 4000 ? words.substring(0, 4000) : words;
    if (_fromTo.hasMatch(head)) return 'text/x-diff';
    final first = head.trimLeft();
    if (first.startsWith('{') || first.startsWith('[')) {
      if (cut) return null;
      final end = words.trimRight();
      if (end.endsWith(first.startsWith('{') ? '}' : ']') &&
          RegExp(r'^[\[{]\s*("|[\]}\[{]|-?\d|true|false|null)')
              .hasMatch(first)) {
        return 'application/json';
      }
    }
    return null;
  }
}
