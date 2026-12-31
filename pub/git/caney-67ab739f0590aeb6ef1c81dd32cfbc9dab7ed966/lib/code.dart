/// Code in colours: a small lexer over a table of languages, and what colours a code block of the Markdown reader by the
/// look.
///
/// Not in `caney.dart`, nor in `markdown.dart`, so an app that colours no code has none of it in its build.
library;

export 'src/code/colours.dart' show codeColours;
export 'src/code/syntax.dart'
    show
        CodeKind,
        CodeLanguage,
        CodeSpan,
        KeyStyle,
        LexState,
        StringRule,
        codeLanguages,
        languageForInfo,
        languageForPath,
        lexLine,
        sniffLanguage;
export 'src/markdown/calls.dart' show MarkdownCode;
