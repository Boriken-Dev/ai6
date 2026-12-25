import 'package:material_ui/material_ui.dart';

import '../../windows.dart' show AppWindows, WindowRefusal;
import 'layout.dart' show PanelPlacement;
import 'notices.dart' show NoticeKind;

/// Every word the shell shows or says to a screen reader, in English.
///
/// An app replaces them by extending the class and overriding what it translates or rewords, and
/// putting the result in a [ShellWordsScope] above the shell.
class ShellWords {
  const ShellWords();

  /// The words in scope at [context], else the English ones.
  static ShellWords of(BuildContext context) =>
      context.dependOnInheritedWidgetOfExactType<ShellWordsScope>()?.words ??
      const ShellWords();

  /// The rail's name for a screen reader.
  String get sections => 'Sections';

  /// What a badge on an entry says: [count] things need a look.
  String badge(int count) => '$count new';

  /// A divider's name for a screen reader when the app gave none.
  String get resize => 'Resize';

  /// How a divider is used, said after its name.
  String get resizeHint => 'Drag, or use the arrow keys; Home resets';

  /// A divider's value: the size of the pane it moves, [count] logical pixels.
  String pixels(int count) => '$count pixels';

  /// The command palette's name for a screen reader.
  String get paletteLabel => 'Command palette';

  /// What the palette's field says while it is empty.
  String get paletteHint => 'Type to find a command';

  /// The palette when nothing matches what was typed.
  String get paletteNothing => 'Nothing matches';

  /// The palette while it waits for an answer.
  String get paletteSearching => 'Searching…';

  /// The palette when the search failed.
  String get paletteFailed => 'The search failed';

  /// A notice's close button, for a tooltip and a screen reader.
  String get dismissNotice => 'Dismiss';

  /// Under a notice: [count] more wait behind it.
  String noticesWaiting(int count) => '$count more';

  /// What a screen reader hears before a notice of [kind]; nothing for a plain one.
  String noticeKind(NoticeKind kind) => switch (kind) {
    NoticeKind.info => '',
    NoticeKind.success => 'Success',
    NoticeKind.warning => 'Warning',
    NoticeKind.error => 'Error',
  };

  /// The palette's count of what matches, [count] commands.
  String paletteResults(int count) =>
      count == 1 ? '1 result' : '$count results';

  /// The palette's count when only the first [shown] of the [count] that match are listed.
  String paletteFirst(int shown, int count) => 'First $shown of $count results';

  /// A button's tooltip [what] with the [keys] that do the same.
  String withKeys(String what, String keys) => '$what ($keys)';

  /// The phone bar's entry that opens the sections it has no room for.
  String get more => 'More';

  /// What a screen reader calls the divider beside a side pane, and the one beside the panel called
  /// [title].
  String get resizeSide => 'Resize the side pane';
  String resizePanel(String title) => 'Resize $title';

  /// The panel's button that sends it out to a window of its own.
  String get panelWindow => 'Open in a window';

  /// The window's button that brings the panel back into the main window.
  String get panelBack => 'Back to the main window';

  /// A window did not open: [why], as [AppWindows.lastRefusal] says it.
  String windowRefused(WindowRefusal? why) => why == WindowRefusal.blocked
      ? 'The browser blocked the window. Allow pop-ups for this page, then try again.'
      : 'A window cannot be opened here.';

  /// The button of that notice, where asking again may help.
  String get tryAgain => 'Try again';

  /// What a screen reader calls the dark ground around a dialog and the handle of its sheet.
  String get closeDialog => 'Close';

  /// The button of a command to copy, what it says once it did, and what to do where it could not.
  // Where the person changes the shortcuts.
  String get shortcutPress => 'Press the keys';
  String shortcutChange(String what, String keys) =>
      '$what: $keys. Change the keys';
  String shortcutReset(String keys) => 'Back to $keys';
  String get shortcutUnusable => 'These keys cannot be used.';
  String shortcutTaken(String keys, String what) =>
      '$keys is “$what”. Change that one first.';

  // A link's menu.
  String get linkOpen => 'Open';
  String get linkNewTab => 'Open in a new tab';
  String get linkNewWindow => 'Open in a new window';
  String get linkCopy => 'Copy the address';

  /// The address follows, to be read off or selected.
  String get linkNotCopied => 'It could not be copied:';

  String get copyCommand => 'Copy the command';
  String get copied => 'Copied';
  String get copyRefused =>
      'It could not be copied. Select it (press and hold on a touch screen) and copy it yourself.';

  /// A table's checkbox for all the rows it shows, and the one of a row called [name], where it has a name.
  String get selectAll => 'Select all shown';
  String selectRow(String? name) => name == null ? 'Select' : 'Select $name';

  /// The header of a table's column [label] while the rows are sorted by it.
  String sortedBy(String label, {required bool ascending}) =>
      '$label, sorted ${ascending ? 'ascending' : 'descending'}';

  /// Where a tab is among [count], and what is said once it was moved there.
  String tabPlace(int place, int count) => 'tab $place of $count';
  String tabMoved(String label, int place, int count) =>
      '$label, moved to $place of $count';

  /// The button of the [count] tabs there is no room for, and the one that adds a tab.
  String tabsMore(int count) => count == 1 ? '1 more tab' : '$count more tabs';
  String get tabAdd => 'New tab';

  /// A tab's menu, and the field its name is typed in.
  String get tabRename => 'Rename';
  String get tabClose => 'Close';
  String tabMove({required bool right}) => right ? 'Move right' : 'Move left';
  String get tabName => 'Name';

  /// A menu whose entries are on their way, did not come, or are none.
  String get menuLoading => 'Loading…';
  String get menuFailed => 'This could not be loaded';
  String get menuEmpty => 'Nothing here';

  /// The panel's menu: the app's entries, a window of its own and the placements.
  String get panelMenu => 'More';

  /// The panel's menu of placements alone.
  String get panelPlace => 'Place the panel';

  /// A placement in that menu; null is the one the window's width decides.
  String panelPlacement(PanelPlacement? placement) => switch (placement) {
    null => 'As the width decides',
    PanelPlacement.side => 'Beside',
    PanelPlacement.sheet => 'Over the page',
    PanelPlacement.fullScreen => 'Full screen',
    PanelPlacement.window => 'In a window',
    PanelPlacement.hidden => 'Hidden',
  };

  /// The panel's button that gives it the whole work area, and the one that gives the area back.
  String get panelFocus => 'Fill the work area';
  String get panelRestore => 'Restore the layout';

  /// The panel's close button.
  String get panelClose => 'Close the panel';
}

/// Gives the widgets below it [words].
class ShellWordsScope extends InheritedTheme {
  const ShellWordsScope({super.key, required this.words, required super.child});

  final ShellWords words;

  // An InheritedTheme, so that dialogs, sheets and menus of the app's navigator have it too.
  @override
  Widget wrap(BuildContext context, Widget child) =>
      ShellWordsScope(words: words, child: child);

  @override
  bool updateShouldNotify(ShellWordsScope oldWidget) =>
      words != oldWidget.words;
}
