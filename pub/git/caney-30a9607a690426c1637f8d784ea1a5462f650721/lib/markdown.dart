/// A Markdown reader for a text from anywhere: it fetches nothing, opens nothing without a person's press, shows HTML
/// as the text it is and writes out what cannot be seen.
///
/// Not in `caney.dart`, so an app that reads no Markdown has none of it in its build.
///
/// [MarkdownView] draws a text, one that grows too; [SliverMarkdown] is the same inside a scroll view of the app's.
/// Code is coloured by `package:caney/code.dart`.
library;

export 'src/markdown/calls.dart'
    show
        MarkdownCode,
        MarkdownFilePress,
        MarkdownLinkPress,
        MarkdownPicture,
        MarkdownWords;
export 'src/markdown/plain.dart' show plainMarkdown;
export 'src/markdown/style.dart' show MarkdownStyle;
export 'src/markdown/view.dart' show MarkdownView, SliverMarkdown;
