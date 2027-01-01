// What an app gives the reader, with nothing but Flutter's widgets, so that `code.dart` names it without the reader.
import 'package:flutter/widgets.dart';

/// Draws the picture at [address] in place of its words [alt], by the app's leave: null leaves the words. caney fetches
/// nothing.
typedef MarkdownPicture = Widget? Function(
  BuildContext context,
  String address,
  String alt,
);

/// A code block's [code] as spans, or null to leave it plain. [info] is what the fence says after its marks, null for none;
/// [style] is the plain code's.
typedef MarkdownCode = TextSpan? Function(
  BuildContext context,
  String code,
  String? info,
  TextStyle style,
);

/// A link was pressed: [address] as the text gives it, [label] its words. Called in the click or key itself.
typedef MarkdownLinkPress = void Function(
  BuildContext context,
  String address,
  String label,
);

/// A link to a file was pressed: [path] as a plain path, percent-decoded once, [label] the link's words. Called in the
/// click or key itself. The text's writer chose the path: show the file, never run it.
typedef MarkdownFilePress = void Function(
  BuildContext context,
  String path,
  String label,
);

/// The app's own words that become links: references, file names.
@immutable
class MarkdownWords {
  const MarkdownWords({
    required this.pattern,
    required this.address,
    this.asCode = false,
  });

  /// What is looked for. With [asCode] the whole of an inline code span has to match, else any stretch of the text outside
  /// code and links.
  final RegExp pattern;

  /// Where the words lead, or null for no link.
  final String? Function(Match match) address;

  /// Whether these words are written as code.
  final bool asCode;

  @override
  bool operator ==(Object other) =>
      other is MarkdownWords &&
      other.pattern == pattern &&
      other.address == address &&
      other.asCode == asCode;

  @override
  int get hashCode => Object.hash(pattern, address, asCode);
}
