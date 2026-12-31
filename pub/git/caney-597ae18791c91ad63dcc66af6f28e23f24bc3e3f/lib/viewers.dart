/// A file shown, whatever it is, and a bar to find words in it. Not in `caney.dart`: it brings Markdown and the code
/// lexer. See `src/viewers/AGENTS.md`.
library;

export 'src/viewers/file.dart' show ViewedFile;
export 'src/viewers/file_view.dart' show FileKind, FileView, FileViewing;
export 'src/viewers/find.dart'
    show FindController, FindQuery, FindSource, ListFind;
export 'src/viewers/find_bar.dart' show FindBar;
export 'src/viewers/find_marks.dart' show FindMarked;
