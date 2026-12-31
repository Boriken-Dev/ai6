import 'dart:convert';

import 'package:material_ui/material_ui.dart';

import 'app_look.dart';

final _listed = RegExp(r'[ \t]*<meta name="caney-looks"[^>]*>\r?\n?');
final _script = RegExp(r'<script[^>]*\ssrc="caney_mode\.js"');

/// [page], the app's `web/index.html`, with the grounds of [looks] in it, the app's default first: `caney_mode.js` draws
/// the first paint in the ground of the look the app kept. An [ArgumentError] where the page loads no `caney_mode.js`,
/// or [looks] is empty.
///
/// An app's test keeps its page so: the page is what this makes of it.
String pageWithLookGrounds(String page, List<AppLook> looks) {
  if (looks.isEmpty) throw ArgumentError.value(looks, 'looks', 'none');
  final without = page.replaceAll(_listed, '');
  final script = _script.firstMatch(without);
  if (script == null) {
    throw ArgumentError.value(page, 'page', 'loads no caney_mode.js');
  }
  final list = jsonEncode([
    for (final look in looks)
      [look.id, _hex(look.light.tokens.bg), _hex(look.dark.tokens.bg)],
  ]);
  final content = list
      .replaceAll('&', '&amp;')
      .replaceAll("'", '&#39;')
      .replaceAll('<', '&lt;')
      .replaceAll('>', '&gt;');
  final meta = '<meta name="caney-looks" content=\'$content\'>';
  // Before the script, which reads only what the browser has parsed: on a line of its own where the script has one.
  final line = without.lastIndexOf('\n', script.start) + 1;
  final indent = without.substring(line, script.start);
  if (indent.trim().isNotEmpty) {
    return without.replaceRange(script.start, script.start, meta);
  }
  final end = without.contains('\r\n') ? '\r\n' : '\n';
  return without.replaceRange(line, line, '$indent$meta$end');
}

String _hex(Color colour) =>
    '#${(colour.toARGB32() & 0xFFFFFF).toRadixString(16).padLeft(6, '0').toUpperCase()}';
