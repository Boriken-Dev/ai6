import 'package:xterm2/xterm.dart';

/// An address in what a program printed.
final class TerminalLink {
  const TerminalLink(this.address, this.uri);

  /// As it is shown: what would be opened, or what the program gave where that is not opened.
  final String address;

  /// Null where it is not opened: caney opens `http` and `https` alone, and none with a user name, which can pass for the host.
  final Uri? uri;
}

final _address = RegExp(r'https?://[^\s<>"`{}|\\^]+', caseSensitive: false);
final _after = RegExp(r'''[.,;:!?'*_~]$''');

/// How many rows of one long line are read on each side, and how much of an address is taken: a program can print either without end.
const _rows = 20;
const _longest = 2000;

/// The address at the cell [at]: the one a program gave the text there, which may say another, or one the text itself is.
TerminalLink? linkAt(Terminal terminal, CellOffset at) {
  final lines = terminal.buffer.lines;
  if (at.y < 0 || at.y >= lines.length || at.x < 0) return null;
  if (terminal.hyperlinkAt(at) case final given?) return _linkOf(given);

  var first = at.y;
  while (first > 0 && lines[first].isWrapped && at.y - first < _rows) {
    first--;
  }
  final text = StringBuffer();
  int? under;
  for (var y = first; y < lines.length && y - at.y <= _rows; y++) {
    if (y > first && !lines[y].isWrapped) break;
    final line = lines[y];
    for (var x = 0; x < terminal.viewWidth && x < line.length; x++) {
      // The second half of a wide letter belongs to the first.
      final half = x > 0 && line.getWidth(x) == 0 && line.getWidth(x - 1) == 2;
      if (!half) {
        if (y == at.y && x <= at.x) under = text.length;
        final code = line.getCodePoint(x);
        text.writeCharCode(code == 0 ? 0x20 : code);
      }
    }
  }
  if (under == null) return null;
  for (final match in _address.allMatches(text.toString())) {
    if (match.start > under) return null;
    final address = _withoutTheEnd(match[0]!);
    if (under < match.start + address.length) return _linkOf(address);
  }
  return null;
}

/// Without what a sentence puts after an address, and a bracket that was opened before it.
String _withoutTheEnd(String address) {
  var left = address;
  while (true) {
    final last = left[left.length - 1];
    final open = switch (last) {
      ')' => '(',
      ']' => '[',
      _ => null,
    };
    final unopened =
        open != null &&
        open.allMatches(left).length < last.allMatches(left).length;
    if (!unopened && !_after.hasMatch(left)) return left;
    left = left.substring(0, left.length - 1);
  }
}

TerminalLink _linkOf(String address) {
  if (address.length > _longest) {
    return TerminalLink('${address.substring(0, _longest)}…', null);
  }
  final uri = Uri.tryParse(address);
  final opens =
      uri != null &&
      (uri.isScheme('http') || uri.isScheme('https')) &&
      uri.host.isNotEmpty &&
      uri.userInfo.isEmpty;
  return opens ? TerminalLink('$uri', uri) : TerminalLink(address, null);
}
