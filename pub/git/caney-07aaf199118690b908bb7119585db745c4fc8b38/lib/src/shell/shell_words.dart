import 'package:caney_core/caney_core.dart' show AppWords;
import 'package:caney_core/measures.dart';
import 'package:material_ui/material_ui.dart';

import '../../windows.dart' show AppWindows, WindowRefusal;
import 'anywhere_key.dart';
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

  /// The position of a choice in a strip, as a screen reader says it.
  String choicePosition(int position, int total) => '$position of $total';

  String get choiceScrollBack => 'Scroll back';
  String get choiceScrollForward => 'Scroll forward';

  /// The button of a command to copy, what it says once it did, and what to do where it could not.
  // Where the person changes the shortcuts.
  String get shortcutPress => 'Press the keys';
  String shortcutChange(String what, String keys) =>
      '$what: $keys. Change the keys';
  String shortcutReset(String keys) => 'Back to $keys';

  /// The button that leaves a shortcut without keys.
  String shortcutTakeAway(String keys) => 'Take $keys away';

  String get shortcutUnusable => 'These keys cannot be used.';

  /// A key that another shortcut has in its `also`, which nothing takes from it.
  String shortcutKept(String keys, String what) =>
      '$keys is always “$what”. Choose other keys.';
  String shortcutTaken(String keys, String what) =>
      '$keys is “$what”. Change that one first.';

  /// In place of the keys of a shortcut that has none.
  String get shortcutNone => 'None';

  /// Under a shortcut that is to work in every program: what the system says of it. Nothing where it works with the keys beside it.
  String? shortcutAnywhere(AnywhereKey key) => switch (key.state) {
    AnywhereKeyState.on =>
      key.chosen == null ? null : 'In your system: ${key.chosen}',
    AnywhereKeyState.taken => 'Another program has these keys.',
    AnywhereKeyState.waiting => 'Your system asks you about these keys.',
    AnywhereKeyState.refused =>
      'You or your desktop did not give the app these keys.',
    AnywhereKeyState.unusable =>
      'These keys cannot be taken from every program.',
    AnywhereKeyState.notHere =>
      'This computer has no keys that work in every program.',
  };

  // A link's menu.
  String get linkOpen => 'Open';
  String get linkNewTab => 'Open in a new tab';
  String get linkNewWindow => 'Open in a new window';
  String get linkCopy => 'Copy the address';

  /// The address follows, to be read off or selected.
  String get linkNotCopied => 'It could not be copied:';

  /// In the Markdown reader: what a screen reader is told a long press on a link does, what stands for a picture with no
  /// words of its own, a code block's button, and what a screen reader is told of a footnote's [number].
  String get markdownShowAddress => 'show the address';
  String get markdownPicture => 'Picture';
  String get markdownCopyCode => 'Copy the code';
  String markdownFootnote(int number) => 'Footnote $number';

  /// Why a picture was refused or could not be shown.
  String pictureTooLarge(int width, int height) =>
      'Picture is too large ($width × $height)';
  String pictureTooLargeFrames(int width, int height, int frames) =>
      'Picture is too large ($width × $height, $frames frames)';
  String get pictureTooManyBytes => 'Picture file is too large';
  String get pictureRefused => 'Picture address was not allowed';
  String get pictureFailed => 'Picture could not be loaded';
  String get pictureUnreadable => 'Picture could not be read';

  /// Why a picture the person gave cannot be sent.
  String get pictureNotAPicture => 'This is not a picture that can be read';
  String get pictureTooLargeToOpen => 'Picture is too large to open';
  String get pictureDoesNotFit => 'Picture is too large, even scaled down';

  /// On a thumbnail of a picture not sent yet: the press that shows it large, and what takes it away.
  String pictureShow(String name) => 'Show $name larger';
  String pictureRemove(String name) => 'Remove $name';

  String get copyCommand => 'Copy the command';
  String get copy => 'Copy';
  String get copied => 'Copied';
  String get notCopied => 'Not copied';

  /// The question before an address is opened, the two answers, and why one is not opened.
  String get openAddressAsk => 'Open this address?';
  String get open => 'Open';
  String get cancel => 'Cancel';
  String get addressNotOpened => 'This address is not opened';
  String get addressNotWeb => 'Only http and https addresses are opened.';
  String get addressNamesUser =>
      'It has a name before its host, which hides where it goes.';
  String get addressRefused =>
      'The system did not open it. Copy it and open it yourself.';
  String get addressHostReads => 'Its host reads as';
  String addressHostEnds(String end) => 'Its host ends in $end';
  String addressHost(String host) => 'host: $host';
  String get addressNotRead =>
      'It is not written as an address that can be opened.';
  String get addressShownOnly =>
      'Addresses in this text are only shown, never opened.';

  /// The answer that keeps what was about to be removed.
  String get keepIt => 'Keep it';

  /// The question before a file that is there or is to be made is chosen, what it says under that, and the two answers.
  String get fileThereAsk => 'Is the file there already?';
  String get fileThereNote =>
      'Choose the file, or the place where a new one will be made. Nothing is written yet.';
  String get fileThereNo => 'A new file';
  String get fileThereYes => 'It is there';

  /// A part loaded later: on its way, not come, and the offer of a browser's page loaded again.
  String get partLoading => 'Loading';
  String get partFailed => 'This part could not be loaded.';
  String get partUpdated => 'If the app has been updated, load the page again.';
  String get reloadPage => 'Load the page again';

  /// A field that searches, while empty, and its button that empties it.
  String get search => 'Search';
  String get clearSearch => 'Clear the search';

  /// The button that closes the search of a folded filter bar, and the button that offers what a table sorts by.
  String get closeSearch => 'Close the search';
  String get tableSort => 'Sort';

  String get filters => 'Filters';
  String filtersCount(int count) => 'Filters ($count)';
  String get clearFilters => 'Clear filters';
  String filterValue(String facet, String value) => '$facet: $value';
  String removeFilterValue(String label) => 'Remove filter: $label';
  String facetValueCount(String value, int count) => '$value ($count)';
  String filteredRows(int shown, int total) =>
      '$shown of $total ${total == 1 ? 'row' : 'rows'}';
  String tableSelectedCount(int count) => '$count selected';
  String tableHiddenSelection(int count) => count == 1
      ? '1 selected row hidden, left out'
      : '$count selected rows hidden, left out';
  String get clearTableSelection => 'Clear selection';
  String get tableNoRows => 'No rows';
  String get tableNoMatches => 'No rows match the filters';
  String get facetNothing => 'Nothing found';
  String get copyRefused =>
      'It could not be copied. Select it (press and hold on a touch screen) and copy it yourself.';

  /// The buttons of a secret called [name], and what a screen reader hears while it is hidden.
  String secretShow(String name) => 'Show $name';
  String secretHide(String name) => 'Hide $name';
  String secretCopy(String name) => 'Copy $name';
  String secretHidden(String name) => '$name: hidden';

  /// While a secret is on its way, when it is not to be had (a locked app says so), and when it did not come or was not copied.
  String get secretWaiting => 'One moment…';
  String get secretRefused => 'Not available now';
  String get secretFailed => 'This did not work. Try again.';
  String get secretNotCopied => 'It could not be copied. Try again.';

  /// A secret was copied and goes from the clipboard [after] this time; in a browser only if its window is not left until then; and not by
  /// itself, with the button that clears the clipboard, whatever is there by then, and what is said once it did.
  String secretCopied(Duration after) => 'Copied, cleared in ${_span(after)}';
  String secretCopiedIfFocused(Duration after) =>
      'Copied, cleared in ${_span(after)} if you stay on this page';
  String get secretCopiedStays =>
      'Copied. It stays on the clipboard until something else is copied.';
  String get secretClear => 'Clear the clipboard';
  String get secretCleared => 'Cleared';

  static final _english = AppWords('en');
  static String _span(Duration time) => _english.span(time);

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

  /// A menu whose entries are on their way, did not come, or are none; the first and the last for a tree's row too.
  String get menuLoading => 'Loading…';
  String get menuFailed => 'This could not be loaded';
  String get menuEmpty => 'Nothing here';

  /// A tree's row for a screen reader, which no system can be told of in another way: its [name], how deep it is, which of
  /// [count] beside each other, and whether what is in it shows; null where nothing is.
  String treeRow(
    String name, {
    required int level,
    required int place,
    required int count,
    required bool? open,
  }) => [
    name,
    'level $level',
    '$place of $count',
    if (open != null) open ? 'open' : 'closed',
  ].join(', ');

  /// The "+N" at the end of a row of badges, and what folds them again.
  String showMore(int count) => 'Show $count more';
  String get showFewer => 'Show fewer';

  /// The "i" beside [name] that opens its explanation.
  String hintAbout(String name) => 'About $name';

  /// The arrow of a table's brief row, [open] while the row is unfolded.
  String briefArrow(String name, {required bool open}) =>
      open ? 'Less about $name' : 'More about $name';

  /// The arrow of a tree's row.
  String treeArrow(String name, {required bool open}) =>
      open ? 'Close $name' : 'Open $name';

  /// What a screen reader says of opening the item of a tree's row, as a double press does.
  String get treeOpen => 'Open it';

  /// Why what is in a tree's row did not come, and the button that asks again.
  String treeFailed(Object reason) => 'This could not be read: $reason';
  String get treeAgain => 'Try again';

  /// A tree whose filter nothing matches, and one of which not all was looked in.
  String get treeNoMatch => 'Nothing matches';
  String get treePartly => 'Only what was opened before is searched';

  /// What a screen reader calls a picture whose controls are away, to press it and have them.
  String get showControls => 'Show the controls';

  // Differences between two texts (`diff.dart`): what a screen reader is told of a line, the folded and left out runs,
  // what was not done, and the way from change to change.
  String get diffLabel => 'Changes';
  String diffAdded(int line, String text) => 'Added, line $line: $text';
  String diffRemoved(int line, String text) => 'Removed, line $line: $text';
  String diffKept(int line, String text) => 'Line $line: $text';
  String get diffBlank => 'blank';
  String diffAddedCount(int count) =>
      count == 1 ? '1 line added' : '$count lines added';
  String diffRemovedCount(int count) => '$count removed';
  String get diffNone => 'No differences';
  String diffSame(int count) =>
      count == 1 ? '1 line the same' : '$count lines the same';
  String diffSkipped(int count) =>
      count == 1 ? '1 line not in this diff' : '$count lines not in this diff';
  String get diffTooLarge => 'Too large to compare here';
  String get diffRough =>
      'Too different to compare line by line: some old lines are shown removed and then the new ones added';
  String get diffCut => 'This diff is too long: only its start is shown';
  String get diffSpaces => 'only spaces differ';
  String diffOnlyEnding(String from, String to) =>
      'only the line ending differs: $from to $to';
  String get diffNoLineEnd => 'no line end';
  String get diffNoNewline => 'no newline at the end';
  String diffMore(int count) => count == 1
      ? '1 more character not shown'
      : '$count more characters not shown';
  String get diffUncounted => "the part's header counts wrong: read no further";
  String get diffShowMore => 'Show more';
  String get diffNext => 'Next change';
  String get diffPrevious => 'Previous change';
  String diffChange(int at, int count) => 'Change $at of $count';
  String diffChanges(int count) => count == 1 ? '1 change' : '$count changes';
  String get diffNewFile => 'new file';
  String get diffDeletedFile => 'deleted';
  String diffRenamed(String from, String to) => '$from renamed to $to';
  String diffCopied(String from, String to) => '$from copied to $to';
  String diffNames(String from, String to) => '$from \u2192 $to';

  // A `FindBar`: its field, its buttons, and what was found: the match [at] of [count], or of [more] than that. An [at]
  // of 0 is none gone to yet.
  String get findHint => 'Find';
  String get findNext => 'Next match';
  String get findPrevious => 'Previous match';
  String get findClose => 'Close the search';
  String get findCase => 'Match case';
  String findMatches(int at, int count, {bool more = false}) => count == 0
      ? 'Not found'
      : '${at == 0 ? '–' : at} of $count${more ? '+' : ''}';

  // A file shown (`viewers.dart`): the names of the ways to show one, its buttons, and what was not read or shown.
  String get viewAs => 'Show as';
  String get viewPreview => 'Preview';
  String get viewSource => 'Source';
  String get viewTree => 'Tree';
  String get viewTable => 'Table';
  String get viewChanges => 'Changes';
  String get viewPicture => 'Picture';
  String get viewDetails => 'Details';
  String get viewText => 'Text';
  String get viewCut => 'Only a part of this file was read';
  String get viewReadRest => 'Read the rest';
  String get viewEmpty => 'This file is empty';
  String get viewSelectAll => 'Select all';
  String get viewCopyAll => 'Copy all';
  String get viewCopySelection => 'Copy the selection';
  String get viewWrap => 'Wrap long lines';
  String get viewFollow => 'Follow the end';
  String get viewContents => 'Contents';
  String get viewZoomIn => 'Zoom in';
  String get viewZoomOut => 'Zoom out';
  String get viewZoomFit => 'Fit';
  String get viewZoomActual => 'Actual size';
  String get viewShowSource => 'Show the source';
  String get viewCopyValue => 'Copy the value';
  String get viewCopyPath => 'Copy the path';
  String viewPartly(String read, String size) => 'Read in part: $read of $size';
  String viewLine(int line, String text) => 'Line $line: $text';
  String viewUnreadable(String format, String reason) =>
      'Not read as $format: $reason';
  String viewTooLarge(String format) =>
      'Too large or too deep to show as $format';
  String get viewTreeCut =>
      'Not all of this file is in the tree; the source has it';
  String viewTreeMore(int count) =>
      count == 1 ? '1 more not shown' : '$count more not shown';
  String viewRowsCut(int count) => count == 1
      ? 'The table shows the first row'
      : 'The table shows the first $count rows';
  String viewColumnsCut(int count) => count == 1
      ? 'Only the first column is shown'
      : 'Only the first $count columns are shown';

  /// What a screen reader says of opening a menu that has no button.
  String get openMenu => 'Open the menu';

  // A terminal, for a screen reader and its menu.
  String get terminal => 'Terminal';
  String get terminalCopy => 'Copy';
  String get terminalPaste => 'Paste';
  String get terminalSelectAll => 'Select all';

  /// The search in a terminal, its buttons, and what was found: the match [at] of [count], or of [more] than that.
  String get terminalFind => 'Find';
  String get terminalFindOlder => 'The match above';
  String get terminalFindNewer => 'The match below';
  String get terminalFindClose => 'Close the search';
  String terminalMatches(int at, int count, {bool more = false}) =>
      count == 0 ? 'Not found' : '$at of $count${more ? '+' : ''}';

  /// A terminal to a screen reader: how the keyboard leaves it, what stands before a long text that was printed, and the arrows of the
  /// phone's keys.
  String get terminalLeave => 'Control, Alt, Shift and Escape leave it';
  String terminalLinesBefore(int count) =>
      count == 1 ? '1 line before this' : '$count lines before this';
  String terminalArrow(AxisDirection to) => switch (to) {
    AxisDirection.up => 'Up',
    AxisDirection.down => 'Down',
    AxisDirection.left => 'Left',
    AxisDirection.right => 'Right',
  };

  /// In a terminal's menu: puts back the colours and modes a program that ended left on.
  String get terminalReset => 'Reset the terminal';

  /// The size of a terminal's text, in its menu.
  String get terminalBigger => 'Bigger text';
  String get terminalSmaller => 'Smaller text';
  String get terminalNormalSize => 'Normal text size';

  /// A link in a terminal, in its menu: the [host] it goes to, whatever its text says; and what opens it, beside its address.
  String terminalOpenLink(String host) => 'Open the link to $host';
  String get terminalCopyLink => 'Copy the address of the link';
  String terminalLinkKeys({required bool apple}) =>
      apple ? '⌘ and a click open it' : 'Ctrl and a click open it';
  String get terminalLinkRefused =>
      'The link was not opened. Its address can be copied from the menu.';

  /// A program in a terminal wants [characters] characters on the clipboard, and the answers beside "copy".
  String terminalCopyAsked(int characters, {int lines = 1}) =>
      'A program here wants to copy '
      '${characters == 1 ? '1 character' : '$characters characters'}'
      '${lines > 1 ? ' in $lines lines' : ''}';
  String get terminalAlways => 'Always in this terminal';
  String get terminalDont => 'Don’t';

  /// After the second "don't" to one program.
  String get terminalCopiesOver =>
      'You will not be asked again about what this program wants to copy.';

  /// A paste of [lines] lines, where the program would run each; and pasting it without being asked from now on.
  String terminalPasteAsked(int lines) =>
      'This text has $lines lines, and each would run as it arrives';
  String get terminalPasteUnasked => 'Paste, and do not ask again';

  /// Why nothing was pasted or copied in a terminal.
  String get terminalTakesNothing =>
      'This terminal takes no input now. Nothing was pasted.';
  String get terminalNothingToPaste => 'There is no text to paste.';
  String get terminalPasteRefused =>
      'The clipboard could not be read. In a browser, paste with the keyboard.';
  String get terminalPasteLate =>
      'The clipboard did not answer in time. Nothing was pasted.';
  String get terminalCopyRefused => 'The text could not be copied.';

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
