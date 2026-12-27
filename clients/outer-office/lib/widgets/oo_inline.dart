import 'package:material_ui/material_ui.dart';

import '../theme/oo_code.dart';
import '../theme/oo_tokens.dart';

/// [text] split at its backtick pairs: each part and whether it was between backticks. A backtick
/// with no closing one, and an empty pair, stay as written.
List<(String, bool)> inlineParts(String text) {
  final parts = <(String, bool)>[];
  var from = 0;
  final plain = StringBuffer();
  while (from < text.length) {
    final open = text.indexOf('`', from);
    final close = open < 0 ? -1 : text.indexOf('`', open + 1);
    if (open < 0 || close < 0) break;
    if (close == open + 1) {
      plain.write(text.substring(from, close + 1));
      from = close + 1;
      continue;
    }
    plain.write(text.substring(from, open));
    if (plain.isNotEmpty) parts.add((plain.toString(), false));
    plain.clear();
    parts.add((text.substring(open + 1, close), true));
    from = close + 1;
  }
  plain.write(text.substring(from));
  if (plain.isNotEmpty) parts.add((plain.toString(), false));
  return parts;
}

/// What a screen reader says for [text]: the words, without the backticks that mark code.
String withoutBackticks(String text) =>
    [for (final (part, _) in inlineParts(text)) part].join();

/// A text whose `backtick` spans are drawn as code (monospace, on the raised colour of the theme)
/// and read without the backticks. For the texts the app draws that other programs wrote: help
/// texts, notices, findings.
class OoInline extends StatelessWidget {
  const OoInline(
    this.text, {
    this.style,
    this.textAlign,
    this.maxLines,
    this.overflow,
    super.key,
  });

  final String text;
  final TextStyle? style;
  final TextAlign? textAlign;
  final int? maxLines;
  final TextOverflow? overflow;

  @override
  Widget build(BuildContext context) {
    final parts = inlineParts(text);
    if (!parts.any((part) => part.$2)) {
      return Text(
        text,
        style: style,
        textAlign: textAlign,
        maxLines: maxLines,
        overflow: overflow,
      );
    }
    final tokens = OoTokens.of(context);
    final base = DefaultTextStyle.of(context).style.merge(style);
    final code = ooCode.copyWith(
      fontSize: (base.fontSize ?? 14) * 0.92,
      color: tokens.text,
      backgroundColor: tokens.raised,
    );
    return Text.rich(
      TextSpan(
        children: [
          for (final (part, isCode) in parts)
            TextSpan(text: part, style: isCode ? code : null),
        ],
      ),
      style: style,
      textAlign: textAlign,
      maxLines: maxLines,
      overflow: overflow,
      semanticsLabel: withoutBackticks(text),
    );
  }
}
