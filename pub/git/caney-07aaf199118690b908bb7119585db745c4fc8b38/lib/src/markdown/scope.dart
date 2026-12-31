// What every block of a reader draws with: what the app gave, and the styles of the look.
import 'package:flutter/foundation.dart';
import 'package:material_ui/material_ui.dart';

import '../look/look_tokens.dart';
import '../terminal/terminal_look.dart' show TerminalLook;
import 'calls.dart';
import 'style.dart';

/// What the app gave the reader, above its blocks. The blocks are built again when what they draw changes; what a press
/// does is asked for at the press.
class ReaderScope extends InheritedWidget {
  const ReaderScope({
    super.key,
    required this.style,
    required this.words,
    required this.lineBreaks,
    required this.showHidden,
    required this.copyCode,
    required this.picture,
    required this.code,
    required this.onLink,
    required this.followsAlso,
    required this.onFile,
    required this.onNetworkFile,
    required this.opensLinks,
    required this.place,
    required super.child,
  });

  final MarkdownStyle? style;
  final List<MarkdownWords> words;
  final bool lineBreaks, showHidden, copyCode;
  final MarkdownPicture? picture;
  final MarkdownCode? code;
  final MarkdownLinkPress? onLink;
  final bool Function(String address)? followsAlso;
  final MarkdownFilePress? onFile, onNetworkFile;
  final bool opensLinks;

  /// Tells this reader's places of scrolling from another's.
  final Object place;

  /// Whether a press goes to the app without the address shown first.
  bool get presses => onLink != null || onFile != null || onNetworkFile != null;

  static ReaderScope of(BuildContext context) =>
      context.dependOnInheritedWidgetOfExactType<ReaderScope>()!;

  @override
  bool updateShouldNotify(ReaderScope old) =>
      style != old.style ||
      !listEquals(words, old.words) ||
      lineBreaks != old.lineBreaks ||
      showHidden != old.showHidden ||
      copyCode != old.copyCode ||
      picture != old.picture ||
      code != old.code;
}

/// The styles of one reader where it stands.
class Sheet {
  Sheet._(this.look, this.body, this.code, this.headings, this.gap);

  factory Sheet.of(BuildContext context, MarkdownStyle? own) {
    final theme = Theme.of(context), look = LookTokens.of(context);
    final themed = theme.extension<MarkdownStyle>();
    var body = (theme.textTheme.bodyMedium ?? const TextStyle(fontSize: 14))
        .copyWith(color: look.text, inherit: true)
        .merge(themed?.body)
        .merge(own?.body);
    if (MediaQuery.boldTextOf(context)) {
      body = body.copyWith(fontWeight: FontWeight.bold);
    }
    final size = body.fontSize ?? 14;
    final code = body
        .copyWith(
          fontFamily: 'monospace',
          fontFamilyFallback: TerminalLook.systemFonts,
          fontSize: size * .92,
          letterSpacing: 0,
        )
        .merge(themed?.code)
        .merge(own?.code);
    const scales = [1.7, 1.45, 1.25, 1.1, 1.0, 1.0];
    final headings = [
      for (var i = 0; i < 6; i++)
        body
            .copyWith(
              fontSize: size * scales[i],
              fontWeight: FontWeight.w600,
              color: i == 5 ? look.muted : body.color,
              height: 1.3,
            )
            .merge(themed?.headings?.elementAtOrNull(i))
            .merge(own?.headings?.elementAtOrNull(i)),
    ];
    return Sheet._(
      look,
      body,
      code,
      headings,
      own?.blockGap ?? themed?.blockGap ?? 8,
    );
  }

  final LookTokens look;
  final TextStyle body, code;
  final List<TextStyle> headings;
  final double gap;

  /// The size of the body's text, as the look has it.
  double get size => body.fontSize ?? 14;

  /// Code within a line of text in [around].
  TextStyle inlineCode(TextStyle around) => around.merge(
    TextStyle(
      fontFamily: code.fontFamily,
      fontFamilyFallback: code.fontFamilyFallback,
      fontSize: code.fontSize! * (around.fontSize ?? size) / size,
      backgroundColor: look.raised,
    ),
  );

  /// A link in [around].
  TextStyle link(TextStyle around) => around.copyWith(
    color: look.accent,
    decorationColor: look.accent,
    decoration: TextDecoration.combine([
      TextDecoration.underline,
      ?around.decoration,
    ]),
  );
}
