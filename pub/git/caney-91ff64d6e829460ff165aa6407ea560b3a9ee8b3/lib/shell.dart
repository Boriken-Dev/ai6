/// The pieces a shell is built from: sections and their rail, splits, a layout that is remembered, a
/// command palette, shortcuts and notices. Data and callbacks only; the app fills the slots.
library;

export 'src/shell/breakpoints.dart';
export 'src/shell/command_palette.dart';
export 'src/shell/dialog.dart'
    show ShellDialog, ShellDismissal, showShellDialog;
export 'src/shell/frame.dart';
export 'src/shell/item_table.dart';
export 'src/shell/kept_alive.dart' show KeptAlive;
export 'src/shell/layout.dart';
export 'src/shell/list_detail.dart';
export 'src/shell/notices.dart';
export 'src/shell/panels.dart';
export 'src/shell/section.dart';
export 'src/shell/section_rail.dart';
export 'src/shell/segmented_choice.dart';
export 'src/shell/shell_look.dart';
export 'src/shell/shell_words.dart';
export 'src/shell/shortcuts.dart';
export 'src/shell/side_pane.dart';
export 'src/shell/split.dart';
