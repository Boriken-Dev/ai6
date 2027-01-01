/// The pieces a shell is built from: sections and their rail, splits, a layout that is remembered, a
/// command palette, shortcuts and notices. Data and callbacks only; the app fills the slots.
library;

export 'package:caney_core/search.dart' show foldForSearch;

// What `pickExistingOrNewFile` answers, for who imports this library alone.
export 'src/files/window_file.dart'
    show NewFileAnswer, NewFileCancelled, NewFileRefused, PickedNewFile;
export 'src/selected_lines.dart' show CopiedBlock, CopiedList;
export 'src/shell/anywhere_key.dart' show AnywhereKey, AnywhereKeyState;
export 'src/shell/back_handler.dart' show BackHandler;
export 'src/shell/badge_row.dart';
export 'src/shell/breakpoints.dart';
export 'src/shell/brief_card.dart';
export 'src/shell/choice_strip.dart';
export 'src/shell/command_palette.dart';
export 'src/shell/confirm.dart';
export 'src/shell/copy.dart';
export 'src/shell/deferred.dart';
export 'src/shell/dialog.dart'
    show ShellDialog, ShellDismissal, showShellDialog;
export 'src/shell/edge_bar.dart';
export 'src/shell/empty_state.dart';
export 'src/shell/escape_leaves.dart';
export 'src/shell/existing_or_new.dart';
export 'src/shell/file_layout_store_io.dart'
    if (dart.library.js_interop) 'src/shell/file_layout_store_web.dart'
    show fileLayoutStore;
export 'src/shell/first_focus.dart';
export 'src/shell/frame.dart';
export 'src/shell/held_back.dart';
export 'src/shell/hint_button.dart';
export 'src/shell/item_brief.dart';
export 'src/shell/item_table.dart';
export 'src/shell/item_tree.dart';
export 'src/shell/kept_alive.dart' show KeptAlive;
export 'src/shell/layout.dart' hide PanelsHeldBack;
export 'src/shell/list_detail.dart';
export 'src/shell/notices.dart';
export 'src/shell/open_address.dart';
export 'src/shell/page_action.dart' show PageAction;
export 'src/shell/panels.dart';
export 'src/shell/picture_frame.dart';
export 'src/shell/reach.dart';
export 'src/shell/routes.dart';
export 'src/shell/screen_address.dart'
    show AddressStep, PageStack, ScreenAddress, StackPage;
export 'src/shell/search_field.dart';
export 'src/shell/section.dart';
export 'src/shell/section_rail.dart';
export 'src/shell/segmented_choice.dart';
export 'src/shell/selectable_text_area.dart' show SelectableTextArea;
export 'src/shell/settings_rows.dart';
export 'src/shell/shell_look.dart';
export 'src/shell/shell_words.dart';
export 'src/shell/shortcut_settings.dart';
export 'src/shell/shortcuts.dart';
export 'src/shell/side_pane.dart' show SidePane, SideRow;
export 'src/shell/split.dart';
export 'src/shell/tab_strip.dart';
export 'src/shell/table_filter_bar.dart';
export 'src/shell/table_filters.dart';
export 'src/shell/tool_button.dart'
    show MenuArea, ShellMenuItem, ShellMenuItems, ToolButton, ToolMenu;
