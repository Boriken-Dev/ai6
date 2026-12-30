import 'package:material_ui/material_ui.dart';

import '../look/look_tokens.dart';
import '../markdown/calls.dart';
import 'syntax.dart';

/// What a code block of the Markdown reader is coloured by: `MarkdownView(text, code: codeColours())`.
///
/// The language is the one the fence names, or else the one the code begins as; a language nobody knows stays plain, and
/// so does code longer than [maxChars]. The colours are `LookTokens`'s, but for the kinds [colors] names.
///
/// Equal arguments give the same function, so that asking for it at each build changes nothing.
MarkdownCode codeColours({
  Map<CodeKind, Color>? colors,
  int maxChars = 128 * 1024,
}) {
  final asked = colors == null
      ? ''
      : [for (final kind in CodeKind.values) colors[kind]?.toARGB32()]
            .join(',');
  // An app whose colours move would leave one behind at each step.
  if (_made.length > 32) _made.clear();
  return _made[(asked, maxChars)] ??= _colouring(
    colors == null ? const {} : Map.of(colors),
    maxChars,
  );
}

final _made = <(String, int), MarkdownCode>{};

MarkdownCode _colouring(Map<CodeKind, Color> colors, int maxChars) =>
    (context, code, info, style) {
      if (code.length > maxChars) return null;
      final named = info?.trim().isNotEmpty ?? false;
      final language = named ? languageForInfo(info) : sniffLanguage(code);
      if (language == null) return null;
      final look = LookTokens.of(context);
      TextStyle of(CodeKind kind) {
        final own = switch (kind) {
          CodeKind.plain => const TextStyle(),
          CodeKind.keyword => TextStyle(color: look.accent),
          CodeKind.type => TextStyle(
            color: look.text,
            fontWeight: FontWeight.w600,
          ),
          CodeKind.literal || CodeKind.number => TextStyle(color: look.warning),
          CodeKind.string => TextStyle(color: look.success),
          CodeKind.comment => TextStyle(
            color: look.muted,
            fontStyle: FontStyle.italic,
          ),
          CodeKind.meta => TextStyle(
            color: Color.lerp(look.muted, look.accent, .5),
          ),
          CodeKind.inserted => TextStyle(color: look.success),
          CodeKind.deleted => TextStyle(color: look.danger),
        };
        final given = colors[kind];
        return given == null ? own : own.copyWith(color: given);
      }

      final styles = {for (final kind in CodeKind.values) kind: of(kind)};
      final spans = <TextSpan>[];
      var state = 0;
      final lines = code.split('\n');
      for (final (i, line) in lines.indexed) {
        final (found, next) = lexLine(language, line, state);
        state = next;
        var at = 0;
        for (final span in found) {
          if (span.start > at) {
            spans.add(TextSpan(text: line.substring(at, span.start)));
          }
          spans.add(
            TextSpan(
              text: line.substring(span.start, span.end),
              style: styles[span.kind],
            ),
          );
          at = span.end;
        }
        final rest = i == lines.length - 1
            ? line.substring(at)
            : '${line.substring(at)}\n';
        if (rest.isNotEmpty) spans.add(TextSpan(text: rest));
      }
      return TextSpan(style: styles[CodeKind.plain], children: spans);
    };
