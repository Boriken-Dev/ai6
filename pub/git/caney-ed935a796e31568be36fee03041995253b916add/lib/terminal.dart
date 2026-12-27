/// A terminal: what a program on another computer or in a pseudo console prints, drawn, and what the person types, given to it.
///
/// Not in `caney.dart`, so an app without a terminal has none of it in its build; on the web it can be a deferred library.
///
/// [TerminalScreen] is what the app keeps; it takes the program's bytes and gives the person's. [TerminalScreenView] draws it, in the
/// font and colours of a [TerminalLook].
library;

export 'src/terminal/terminal_look.dart' show TerminalLook;
export 'src/terminal/terminal_screen.dart'
    show ProgramCopies, TerminalPaste, TerminalScreen;
export 'src/terminal/terminal_screen_view.dart' show TerminalScreenView;
