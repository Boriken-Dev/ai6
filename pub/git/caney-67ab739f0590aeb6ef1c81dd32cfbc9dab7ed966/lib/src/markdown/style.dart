import 'dart:ui' show lerpDouble;

import 'package:flutter/foundation.dart';
import 'package:material_ui/material_ui.dart';

/// The text styles of the Markdown reader, an extension of the app's theme. What is left null is made from the theme's
/// `bodyMedium`; the colours are `LookTokens`'s unless a style here gives one.
@immutable
class MarkdownStyle extends ThemeExtension<MarkdownStyle> {
  const MarkdownStyle({this.body, this.code, this.headings, this.blockGap});

  /// The text of paragraphs, lists, tables and quotes.
  final TextStyle? body;

  /// Code, in a block and within a line.
  final TextStyle? code;

  /// The heading levels from 1 on; a level past the end of the list is as if the list had none.
  final List<TextStyle>? headings;

  /// The room between blocks, 8 when null.
  final double? blockGap;

  @override
  MarkdownStyle copyWith({
    TextStyle? body,
    TextStyle? code,
    List<TextStyle>? headings,
    double? blockGap,
  }) => MarkdownStyle(
    body: body ?? this.body,
    code: code ?? this.code,
    headings: headings ?? this.headings,
    blockGap: blockGap ?? this.blockGap,
  );

  @override
  MarkdownStyle lerp(MarkdownStyle? other, double t) {
    if (other == null) return this;
    final levels = <TextStyle>[
      for (
        var i = 0;
        i < (headings?.length ?? 0) || i < (other.headings?.length ?? 0);
        i++
      )
        TextStyle.lerp(
          headings?.elementAtOrNull(i),
          other.headings?.elementAtOrNull(i),
          t,
        )!,
    ];
    return MarkdownStyle(
      body: TextStyle.lerp(body, other.body, t),
      code: TextStyle.lerp(code, other.code, t),
      headings: levels.isEmpty ? null : levels,
      blockGap: lerpDouble(blockGap, other.blockGap, t),
    );
  }

  @override
  bool operator ==(Object other) =>
      other is MarkdownStyle &&
      other.body == body &&
      other.code == code &&
      listEquals(other.headings, headings) &&
      other.blockGap == blockGap;

  @override
  int get hashCode => Object.hash(
    body,
    code,
    headings == null ? null : Object.hashAll(headings!),
    blockGap,
  );
}
