/// Checks and choices that are the same in every window and every platform.
library;

import 'package:flutter/foundation.dart' show kIsWeb;

/// How long a read of the clipboard may take. A browser may ask the person first, who has to read the question: its answer is a press of
/// its own, and it goes away at the next press beside it or stays until it is answered.
const clipboardPatience = Duration(seconds: kIsWeb ? 30 : 5);

const _linkSchemes = {'http', 'https', 'mailto'};

/// Throws an [ArgumentError] unless [address] is an `http`, `https` or `mailto` address.
void checkLinkAddress(Uri address) {
  if (!_linkSchemes.contains(address.scheme)) {
    throw ArgumentError.value(
      address.scheme.isEmpty ? '' : '${address.scheme}:',
      'address',
      'only http, https and mailto addresses are opened',
    );
  }
}

/// Whether [address] has a user name or a password before its host: `https://bank.example@elsewhere.test` goes to `elsewhere.test`,
/// and most people read the other.
bool namesUser(Uri address) => address.userInfo.isNotEmpty;

/// Throws an [ArgumentError] unless [name] is a file name and nothing that has a place in it: no folder, no drive, no stream.
void checkFileName(String name) {
  final bad =
      name.isEmpty ||
      name == '.' ||
      name == '..' ||
      name.contains(RegExp(r'[/\\:\u0000-\u001f]'));
  if (bad) {
    throw ArgumentError.value(
      name,
      'name',
      'must be a file name, with no folder, drive or control character',
    );
  }
}

/// What to do with a paste: [give] the files to the area, and [keepsFromField] the paste from the field.
typedef PasteVerdict = ({bool give, bool keepsFromField});

/// The verdict for a paste that carries files ([hasFiles]) and text ([hasText]).
///
/// Files alone are given and kept from the field. Text is the field's: with it the files are given only for [alsoWithText] (cells
/// copied from a spreadsheet carry a picture of themselves nobody asked for) and the text still goes in.
PasteVerdict pasteVerdict({
  required bool hasFiles,
  required bool hasText,
  required bool alsoWithText,
}) {
  if (!hasFiles) return (give: false, keepsFromField: false);
  if (!hasText) return (give: true, keepsFromField: true);
  return (give: alsoWithText, keepsFromField: false);
}

/// The index of the entry that is innermost, from the position of each place on a hit-test path (null: not on it, lower: nearer
/// the pointer), or null when no place is on the path.
int? innermostPlace(List<int?> positions) {
  int? best;
  for (var at = 0; at < positions.length; at++) {
    final position = positions[at];
    if (position == null) continue;
    if (best == null || position < positions[best]!) best = at;
  }
  return best;
}

/// Whether [text] beside files is only theirs: each line the name, the path or the address of one of [paths], as Finder puts their
/// names beside the files it copies. Such text is not the person's, so the paste is one of files alone.
bool textNamesFiles(String text, List<String> paths) {
  final lines = text
      .split(RegExp(r'\r\n|\r|\n'))
      .where((line) => line.isNotEmpty)
      .toList();
  if (lines.isEmpty) return false;
  final own = <String>{
    for (final path in paths) ...[
      path,
      path.split('/').where((part) => part.isNotEmpty).lastOrNull ?? path,
      Uri.file(path, windows: false).toString(),
    ],
  };
  return lines.every(own.contains);
}
