# Files and links from any window

## Files and links

`package:caney/window_files.dart` (also in `caney.dart`): take files dropped or pasted, ask for files, open a link and save a file, from the page
and from every window of the app. Each works through the window of the widget it is given, which in a browser is the window the person's click
was in: a browser opens a tab or a chooser only for the window that has the click, and `url_launcher` and the usual file pickers use the page's.

The clipboard as a whole (its changes, every kind read and written at once, contents fetched at the paste, private contents) is in [CLIPBOARD.md](CLIPBOARD.md).

```dart
abstract interface class WindowFile {                    // a file the person gave; read when asked, never before
  String get name;  String? get mimeType;  int? get size;
  String? get path;                                      // on a desktop; null in a browser
  Future<Uint8List> readAsBytes();
}

class FileDropArea extends StatefulWidget {
  const FileDropArea({required void Function(List<WindowFile> files) onFiles, bool enabled = true,
      Widget Function(BuildContext, bool over, Widget child)? builder, required Widget child});
}
class FilePasteArea extends StatefulWidget {
  const FilePasteArea({required void Function(List<WindowFile> files) onFiles, bool enabled = true, bool alsoWithText = false, required Widget child});
}

Future<List<WindowFile>> clipboardFiles(BuildContext context, {bool alsoWithText = false});   // what a paste would give now; empty for none
Future<PasteAnswer> clipboardText(BuildContext context, {Duration? timeout});   // null: 5 seconds, and 30 in a browser
Future<bool> copyText(BuildContext context, String text, {Duration timeout = const Duration(seconds: 5)});   // true: it is there
Future<PickAnswer> pickFiles(BuildContext context, {bool multiple = true, List<String> accept = const []});
Future<FolderAnswer> pickFolder(BuildContext context, {String? start});   // start: the folder it opens at
Future<NewFileAnswer> pickNewFile(BuildContext context, {String? name, String? start});   // where a file is to be made; writes nothing
bool get pickersGivePaths;   // pickFiles, pickFolder and pickNewFile name a path the app may keep: Windows, macOS, Linux
// package:caney/shell.dart, for a file that is there or is to be made: pickExistingOrNewFile (../shell/ACTIONS.md)
Future<bool> openLink(BuildContext context, Uri address);            // true: asked for; false: refused, so show the address
Future<bool> openLinkWhen(BuildContext context, Future<Uri> address);  // for an address not known yet at the click
Future<SaveAnswer> saveFile(BuildContext context, {required String name, required Uint8List bytes, String? mimeType, String? folder});
sealed class PickAnswer {}   // PickedFiles(files), PickCancelled(), PickRefused()
sealed class FolderAnswer {} // PickedFolder(path), FolderCancelled(), FolderRefused()
sealed class NewFileAnswer {} // PickedNewFile(path), NewFileCancelled(), NewFileRefused()
sealed class PasteAnswer {}  // PastedText(text), '' for none; PasteRefused(), PasteUnanswered()
sealed class SaveAnswer {}   // Saved(path), SaveCancelled(), SaveRefused()

// package:caney/testing.dart, not in caney.dart: drops and pastes in an app's widget test, off the web
enum TestClipboard { windowsOrLinux, macOS, browser }                            // whose answers readClipboard and writeClipboard give
final class TestDesktopFiles {
  TestDesktopFiles({List<WindowFile> Function(List<String> paths)? filesOf, bool answersLate = false,
      TestClipboard clipboardLike = TestClipboard.windowsOrLinux,
      bool pickersGivePaths = true});                                            // in place until dispose; one at a time
  void answer();                                    // answersLate: answers the reads that wait; StateError when none does
  bool listening({int? viewId});                                               // an area of the view takes drops
  bool over(List<String> paths, Offset where, {int? viewId, bool copyAllowed = true});   // true: an area there would take them
  void leave({int? viewId});
  bool drop(List<String> paths, Offset where, {int? viewId, bool copyAllowed = true});   // true: an area took them
  void copy({List<String> paths = const [], Uint8List? picture, String? text, String? html, bool isPrivate = false});   // the clipboard a paste key reads
  ClipboardOffer? get written;                                                 // what writeClipboard put there
  set clipboardHeld(bool held);   int get clipboardReads;   List<String> get said;   void dispose();
}
```

- **Where an area listens.** In the document of the window its view is drawn in (`View.maybeOf(context)`; the page's when there is no view), looked
  up again when the widget moves between the page and a window: the old document's listener goes and the new one's comes. One pair of drag
  listeners and one paste listener answer for all the areas of a document, and let go of it when none is left.
- **A drop goes to what the person sees.** Flutter's hit test at the point, in that view, decides: the innermost `FileDropArea` on the path takes
  it, so a tab kept under `Offstage`, a place under a dialog and one scrolled out of sight take nothing. The area counts wherever its box is
  (`MetaData`, translucent). `builder` is told whether a drag of files is over the area. Each file goes to one place only.
- **A file dropped anywhere else never opens in the browser.** `WindowsHost` (`wrap` and `run`) answers every drag of files over the page's document
  from the first build, and over each undocked window's document from the moment the window exists, whether or not an area is drawn there: the
  drag is cancelled and its drop effect is `none` (the browser shows that it cannot be dropped), the drop is cancelled and given to no one. A
  drag with no files in it (text dragged inside a field) is the browser's own. The listeners go with the window.
- **A paste goes to the innermost `FilePasteArea` that has the focus**, and to none when nobody has. Only the `paste` event is read, never the
  clipboard by itself (a browser may ask the person first): a paste button
  calls `clipboardFiles`. A paste of files alone is given and cancelled, so nothing goes into the field. A paste that carries text (a non-empty
  `text/plain`) as well is the field's: the text goes in, and the files are given only with `alsoWithText` (cells copied from a spreadsheet carry
  a picture of themselves nobody asked for; a message box may want the picture beside the text). A paste of text alone is left alone.
- **No wait without end.** A browser that refuses a chooser says nothing, so `pickFiles` first asks `navigator.userActivation` whether the click
  still counts and answers `PickRefused` at once when it does not. Called later than the click, each call works while the browser still counts it
  (a few seconds, its own rule) and answers "refused" (`false`, `PickRefused`) once it does not. `pickFiles` builds an `<input type="file">` in
  the view's document with `multiple` and `accept` as given; it answers `PickCancelled` on the input's `cancel` event, on a change with no file, and when the window closes before an answer.
- **`pickersGivePaths`** is known before any click, so that an app shows no button that cannot work. False in a browser and on Android
  and iOS: `pickFolder` and `pickNewFile` are refused at once there, with nothing shown, and `pickFiles` still gives files to be read, whose
  `path`, where one is named, is a copy's. It goes by the system, not by `defaultTargetPlatform`, so a widget test that plays a phone
  keeps the computer's: `TestDesktopFiles(pickersGivePaths: false)` sets it.
  - **Keeping a path on macOS.** By Apple's App Sandbox, a sandboxed app (Flutter's macOS template makes one) may open what was
    chosen in a dialog while it runs, and that file alone: after a restart the same path is refused unless the app kept a
    security-scoped bookmark of it, which caney does not make. An app that stores a path either keeps such a bookmark, or asks
    again, or is not sandboxed. A sandboxed app's dialogs also need the entitlement `com.apple.security.files.user-selected.read-write`
    (or `read-only`), which `file_selector` asks for and the template does not add. caney has not tried any of this in a sandboxed app.
- **`pickFolder`** answers the path of a folder the person chose. `start` is an absolute path; one that names nothing is no error, the
  system then chooses where its chooser opens. Where `pickersGivePaths` is false, `FolderRefused` at once, with nothing shown. On
  macOS and Linux it is `file_selector`'s `getDirectoryPath`; Windows' is in [DIALOGS.md](DIALOGS.md).
- **`pickNewFile`** answers the path of a file the app will make itself, chosen in the system's save dialog. It makes, empties and replaces nothing. The
  dialog asks before it answers a file that is there, and that yes is only an answer: look before writing. `name` is the name suggested (the rule of
  `saveFile`'s, else an `ArgumentError`), `start` as for `pickFolder`. Where `pickersGivePaths` is false, or with no save dialog,
  `NewFileRefused` at once.
- **`clipboardFiles`** is for a Paste button, which has no key to hold and no paste event: it answers the files a paste would give now, by
  the paste's rules (files alone; beside text only with `alsoWithText`), whatever has the focus, and needs no `FilePasteArea`. On a desktop
  it reads through the paste's own reader (Windows' clipboard, macOS' pasteboard, GTK's clipboard), on no thread or lock of its own: a
  clipboard another program holds (tried as a paste tries it) or that does not answer in 3 seconds (Linux) gives none, and a read that
  fails is reported to `FlutterError.reportError` and gives none. In a browser it calls the view's window's `navigator.clipboard.read()`
  before anything is awaited, so call it in the click; an `image/*` item is a `WindowFile` named `image.<subtype>` (`image.png`) with
  its type and size and no path, a non-empty `text/plain` is text, and files copied in a file manager are not offered by the browser's
  clipboard at all. No `navigator.clipboard` (a page that is not secure), a refusal (`NotAllowedError`), a failed read or a
  browser's question left alone for 30 seconds gives none; it never throws.
  Checked in Chrome, Edge and Firefox, in the page and in a window it opened, from a click: a picture is given as `image.png`, text alone
  gives none, and a picture beside text is given only with `alsoWithText`. A refusal set in the browser gives none in Chrome and Edge (not
  checked in Firefox, whose driver cannot set it). The content there is the page's own; what a browser asks the person before it reads
  another program's, and Safari, are not checked.
- **`clipboardText`** is for a Paste button and a paste key the app handles itself, and always answers: a browser may ask the person
  first and say nothing while they do not answer, so after `timeout` (30 seconds there, if none is given) it is `PasteUnanswered` and what comes later is dropped. Outside a
  secure context, and for any refusal, `PasteRefused`: say that the keyboard's paste still works. A paste key into a text field is the
  platform's and needs none of this.
- **`copyText`** answers whether the text is on the clipboard, where Flutter's `Clipboard.setData` awaited by nobody says nothing: on false,
  show the text to be selected. In a browser it is written through the clicked view's own window, and by that document's copy command where
  the clipboard is refused to a script (a page that is not on https).
- **`openLink`** takes `http`, `https` and `mailto`; anything else is an `ArgumentError`, thrown by the call itself. An address with a user name before its host
  (`https://bank.example@elsewhere.test`) is not opened, here and in `openLinkWhen`: `false`, so the person is shown where it goes. In a browser it clicks, in the
  view's document, a link with `target="_blank"` and `rel="noopener"` (a `mailto` link has no target). `true` means the click still counted and
  the tab was asked for; with `noopener` a browser answers the same whether it opened one or not, so nothing says it was seen to open.
- **`openLinkWhen`** is for an address that comes after the click. In a browser it opens an empty tab in the click itself, cuts its `opener`, and
  sends it to the address when that arrives: opened after an `await`, a browser takes it for a pop-up nobody asked for. A future that fails closes
  the tab and its error reaches the caller; an address that is not allowed closes it too and is an `ArgumentError`; a window the person closed
  meanwhile closes it. A tab the person closed gets nothing and the result is `false`. Without a click that counts it is `false` at once, and
  nobody awaits the future but the caller. A `mailto` address closes the tab and goes to the mail program.
- **`saveFile`** takes a file name and nothing with a place in it: an empty name, `.`, `..`, a `/`, a `\`, a `:` or a control character is an
  `ArgumentError`, on every platform. In a browser the bytes are downloaded through a link with `download` in the view's document;
  `Saved.path` is null because a browser says neither where nor whether the person kept it (`SaveRefused` when the document has no body).
- **Desktop.** `pickFiles`, `pickFolder`, `pickNewFile` and `saveFile` are `file_selector` (1.0.0 and later) on macOS and Linux and caney's own on
  Windows ([DIALOGS.md](DIALOGS.md)),
  `openLink` and `openLinkWhen` are `url_launcher` (6.2.0 and later; 6.3.3 with web 2.4.3, windows 3.1.6, macos 3.2.6, linux 3.2.3 and
  platform interface 2.3.2 is accepted). A `WindowFile` has its `path` and
  its `size` is read from the file system when the object is made; its `name` is the path's last part (a folder's too, never empty; a backslash separates on Windows only); `mimeType` is null. `accept` is one type group: `.pdf` an extension, a
  `type/subtype` or a wildcard (`image/*`, `audio/*`, `video/*`, `text/*`) itself with the extensions caney knows for it. Windows' dialog filters by
  extension alone, so there one media type caney knows no extension for means no filter: a file asked for is never hidden. Without `folder`, `saveFile` asks (`SaveCancelled` when the person closes the dialog, `SaveRefused` on a
  platform with no save dialog) and writes where the person chose (Windows' dialog suggests some names changed: [DIALOGS.md](DIALOGS.md)). With `folder` it saves there without asking, makes the folder if it is not
  there, and never writes over a file that is there: the new one is `name (2).ext`, `name (3).ext`, the first name nothing has once all of the
  bytes are written (Android and iOS: before), taken so that two saves at once do not meet; `Saved.path` is where it went. A failed write throws a `FileSystemException` (what it leaves: the next point). `openLinkWhen` awaits the address and
  then opens it; a desktop has no pop-up rule. The program that opens an address is the platform's choice, and off Windows so is the
  dialog's owner window.
- **A saved file is whole or untouched** (Windows, macOS, Linux; Android and iOS write as `dart:io` does). The new contents are first written
  in whole, and flushed, to a file `.caney-….tmp` in the same folder, hidden (by its dot, and on Windows by its mark), so a save needs room for
  both at once. A write of that file that fails (a full disk, a share that goes) throws a `FileSystemException`, leaves the chosen file as it was
  and nothing beside it. Saves of one file by one app run one after another, however its path is spelled, and the last one asked for stays. Two
  hard-link names of one file count as two. A path the system takes more than 3 seconds to resolve (a share that does not answer) is known only as
  typed: it waits for the saves of that same spelling, not of another. Two apps that write one file in place can mix it. What follows depends on what
  is at the path (a link is followed):

  | At the path | The save | A failure or an end part way can leave |
  | --- | --- | --- |
  | a file | the file beside takes its place (Windows `ReplaceFileW`, elsewhere a rename) | the old contents, or all the new |
  | nothing | the file beside is moved there, never over a file made meanwhile (the save fails then) | nothing there, or all the new |
  | nothing, where the file beside cannot be moved there (on Linux and macOS, a volume without hard links) | made and written **in place** | a cut file there; the new contents are whole in the file beside |
  | a file that has to stay itself: other names (hard links), or names that cannot be counted; on Linux and macOS another user's (root replaces it and keeps the owner), or a group or rights the saver cannot give; one the system will not replace (a share that cannot, a file mounted on its own, a file another program holds open and lets be written but not removed) | written **in place**, then the file beside is removed | that file cut or mixed: the old contents can be lost, the new ones are whole in the file beside |
  | where no file can be made beside it (a folder one may not write, a system that grants the one file alone) | made or written in place, with nothing beside | that file cut or mixed, and no other copy |
  | a folder, a device, a pipe, or a link that leads to no file of its own | as `File.writeAsBytes` | as that does |

  - **Before the first byte goes into the chosen file**, the file beside gets a name that is not hidden, `report.txt.caney-….new`. A write in place
    that fails keeps it, and the exception's message names it; an end of the app or a crash during it leaves it. A file that cannot even be opened
    for writing is untouched, and nothing is left. Where the folder lets no file be renamed, it keeps its name `.caney-….tmp`.
    Where the file beside is gone by then (a scanner, a cleaner), nothing is written: the save fails and the chosen file is untouched.
  - **So a `.caney-…` file that is left may hold the only whole copy**: look at the chosen file before removing one.
  - **Windows' two renames.** `ReplaceFileW` moves the chosen file to `report.txt.caney-….old`, then the new one to its name. A process or computer
    stopped between the two leaves **no file at the chosen name**: the old contents are in the `.old` file, the new in `.caney-….tmp`. When it says
    itself that it failed, the save goes by what is on the disk then: the chosen file and the new one both there, it is written in place; the old one
    under `.old`, it is put back and the save fails; the chosen name free, the new one is moved there. Where the old one cannot be put back, or the
    chosen file cannot be seen (a share that went), both stay, as `.old` and `.new` or as near as can be, and the exception names both.
  - **Kept.** The file's rights, attributes and, on Windows, streams and creation time (so a hidden or system file is saved over); on Linux and
    macOS its owner, group, mode, extended attributes and access list, the entries it got from a folder among them. A link stays a link: the file it
    points at is saved (or made). A link the system will not follow (Linux's `fs.protected_symlinks`: another user's link in a sticky folder all may
    write) is not followed round: the save fails. A replaced file is another file to the system: whoever has the old one open reads the old contents.
    A file that may not be written is not replaced, and one another program holds without letting it be written is not saved (Windows' error 32).
  - **The owner on Windows is not kept.** A replaced file of another account's becomes the saver's. Its access list is the same, so the same people
    read and write it; its properties name the saver as owner, who may now change its permissions, and a disk quota counts it to them.
  - **Who can read the file beside.** No more than may read the chosen one: on Linux and macOS it is made its owner's alone (mode 0600) and given
    the old file's rights before its first byte; on Windows it is made with the old file's access list. A new file has the rights any new file there
    has. On macOS an entry the folder hands down applies to the still empty file for the moment before it is taken away. Where a Windows volume
    keeps no access lists, the folder's rights are all there is.
  - **A file beside that cannot be removed.** On Windows it stays, hidden, emptied where it may be written: where neither a file's rights nor its
    folder's let it be removed, every save leaves one such empty `.caney-….tmp`. On macOS one whose access list denies its removal has that list
    taken away first, and should it stay even so, its mode alone says who reads it. Where a Linux or macOS folder lets no name be removed, a new file
    keeps its `.caney-….tmp` name as a second one, and is written in place from then on.
  - **Power cut.** The new bytes are flushed before the file moves, and on Linux and macOS the folder is flushed after it; Windows is asked to write
    a new file's move through, and has no such ask for `ReplaceFileW`. macOS' `fsync` does not empty a drive's own cache, and a drive or a share may
    say a write is done before it is: after a power cut there, neither the old nor the new contents are certain.
  - **As the app ends.** An end that does `lastWork` (Cmd+Q, `quitApp`, the last window's closing) waits up to a second for a save that runs. Past
    that, or at an end nobody can hold back, the table says what can be left.
- **Dialogs on Windows** are caney's own, over the window that asks: one a window, cancelled with it, as the main window is hidden and as the app ends, refused
  where no window is on the screen to ask over. What a caller can rely on there, and what ends an app whose dialog answers nothing: [DIALOGS.md](DIALOGS.md).
- **Drops on Windows.** Dart over `dart:ffi`, no plug-in and no native code: each window that has a `FileDropArea` gets one `IDropTarget`
  (`OleInitialize`, `RegisterDragDrop`) on its top-level window, whoever asks; OLE finds it from the view's `FLUTTERVIEW` under the pointer
  through its parent. It goes (`RevokeDragDrop`) with the last area of the window, and as the window is destroyed: a `WH_CALLWNDPROC` hook of
  the thread sees `WM_DESTROY` before the window's procedure and returns before it runs, since the runner's own window shuts the engine down
  in that procedure, where no Dart call may be under way. Its memory goes with the last `Release`. The same hit test as in a browser picks
  the area. Files are `CF_HDROP` (UTF-16 names of any length, narrow ones in the system's code page): the effect is copy over an area when the
  source allows a copy, and none elsewhere. A drag with no `CF_HDROP` (an Outlook attachment, a file inside an archive, a picture from a
  browser: `CFSTR_FILEDESCRIPTOR` and contents, no path) is not taken: effect none, and no area is told. `builder` is told `over` true while
  the drag is over the area and false when it leaves it, leaves the window, drops, when the area is turned off and when the window closes.
  OLE's point (physical screen pixels) is made the view's logical point at the scale of the view's window then (`GetDpiForWindow`), so a
  window moved to a screen of another scale is followed. A `WindowFile` dropped has its `path`, its `size` read when it is made, and no
  `mimeType`. A folder dropped or pasted is given as well (an app may want its path), with a null `size` and bytes that cannot be read:
  `readAsBytes` throws a `FileSystemException`, and `FileSystemEntity.isDirectorySync(file.path!)` tells one.
  - OLE calls a target on the thread that registered it, from that thread's message loop. Flutter on Windows runs Dart on that thread (the
    UI thread merged with the platform thread, its default): calls made in the process and from another process through COM's
    marshalling were measured to reach the target's `NativeCallable.isolateLocal` functions on the window's thread. Where Dart runs on
    another thread (`GetWindowThreadProcessId` of the window is not `GetCurrentThreadId`), nothing is registered and `debugPrint` says so
    once.
  - A window that has a drop target already (another plug-in's, on the top-level window or on its `FLUTTERVIEW`) is left alone and
    `debugPrint` says so once; caney never revokes another's target. An error thrown by an app's `hit` goes to
    `FlutterError.reportError`, and OLE gets `E_UNEXPECTED`. One thrown by `onFiles` is reported too, on every system, and the drop is
    finished as taken (copy). An `onFiles` may close the window it was dropped on: the target is revoked
    and let go before OLE's `Drop` returns, and nothing reads it after.
  - A hot restart ends the isolate whose callables the hook and the target call. The hook is let go then by a `NativeFinalizer` on
    `UnhookWindowsHookEx`. The target stays with OLE, so each target is named by a window property of caney's own, `CaneyDropTarget`, beside
    OLE's `OleDropTargetInterface`; the next isolate that registers on the window and finds the two naming the same object points it at its
    own code, with a key that names no target, revokes it (its `Release` calls meet live code), frees it, balances the earlier
    `OleInitialize` and registers its own. A pasted file keeps nothing with Windows: the clipboard is opened, read and closed in one call.
- **Pastes on Windows.** Ctrl+V and Shift+Insert, while the focus is inside a `FilePasteArea`: the areas hear the key before the focus tree
  does (one `FocusManager.addEarlyKeyEventHandler` while any area is there), so before a field that handles the key itself and before the
  app's paste shortcut (`WidgetsApp`'s `DefaultTextEditingShortcuts`); the innermost focused area decides once for all. The clipboard gives files (`CF_HDROP`, with paths), else a picture: `PNG`, else `CF_DIBV5`, else `CF_DIB` (1, 4 and 8 bits with a
  palette, 16 and 32 with masks, 24, and one that holds a PNG; run-length and JPEG bitmaps are no picture), as a `WindowFile` named
  `image.png`, `image/png`, with no path; a bitmap is made into a PNG in Dart, in another isolate, when it is read, and its `size` is null.
  With text on the clipboard as well (a non-empty `CF_UNICODETEXT`) the key goes on to the field and the files are given only with
  `alsoWithText`; with files alone they are given and the field gets nothing; with text alone the clipboard is not opened. The clipboard is
  opened only for files or a picture, and always closed; while another program holds it, it is tried 10 times 10 ms apart, then nothing is
  pasted and the key goes on.
- **Drops on macOS.** caney's macOS plug-in (`CaneyPlugin`, the passkeys' plug-in; Swift Package Manager and CocoaPods alike) puts a
  drop view over the Flutter view of each window that has a `FileDropArea`, whoever asks, and takes it away with the last area. The view is
  transparent to the pointer, the size of the Flutter view, and registered for file URLs and promised files. AppKit asks it for the
  operation as the drag enters and moves, and it asks Dart at once: Dart runs on the main thread (Flutter's merged threads, the default),
  so the call is synchronous, through an isolate-local `NativeCallable`, and the answer is exact. The plug-in gives the addresses of its C
  functions to Dart over the channel `caney/files` (no symbol looked up, none the linker may strip); areas built before it answers attach
  when it has. Dart finds a view's window with the engine's `InternalFlutter_Window_GetHandle`, as Flutter's windowing does. The same hub
  as on Windows decides: the innermost area at the point, once, copy where the source allows a copy and none elsewhere, `over` told as on
  Windows; the point is the view's own (logical pixels, y downwards, at the window's backing scale). Files are file URLs with their paths
  (a file reference URL resolved), as macOS gives them: decomposed, so a file Dart wrote as `Ñandú.txt` (one letter `Ñ`) comes back
  with `N` and a combining tilde, the same file to the file system and not the same string; each one's security scope is opened at
  the drop and left open, so a sandboxed app reads it whenever it asks. Files only promised (`NSFilePromiseReceiver`: Mail, Photos, a picture from a browser) are refused and `debugPrint` says so once.
  A view that another plug-in registered for drags (the Flutter view, the view holding it, or a view in that one of any size) is left
  alone and said once; Flutter's text input view, of no size, is not counted. A window that closes tells its areas once, and nothing
  after. Where Dart does not run on the main thread (`FLTEnableMergedPlatformUIThread` false) no drop view is put and `debugPrint` says so
  once. As the isolate ends (a hot restart) a `NativeFinalizer` tells the plug-in to forget the callable; a drop view left in a window
  calls nothing until the next isolate attaches it, and answers none meanwhile. Once the app terminates
  (`NSApplicationWillTerminateNotification`, when the engine ends Dart, before AppKit closes the windows left) no drop view calls
  Dart again. A folder is given as on Windows.
- **Pastes on macOS.** Cmd+V while the focus is inside a `FilePasteArea` (a Mac has no Insert key, and Flutter binds Shift+Insert to
  nothing there; Ctrl+V is no paste), decided as on Windows. The general pasteboard gives file URLs with their paths, else a picture: `PNG`
  as it is, else `TIFF` made into a PNG (ImageIO, in another isolate) when it is read, as `image.png`, `image/png`, no path. Text is the
  pasteboard's string: with files, text whose every line is the name, path or address of one of them (Finder puts the names beside the
  files it copies) is theirs and not the person's, so the paste is one of files alone; any other text makes it the field's, as the rule
  says. The text is compared in the decomposed form the paths have, so a name written precomposed names its file. The picture is read
  only when it will be given.
- **Drops on Linux.** GTK 3 over `dart:ffi` in the app's process, no plug-in and no native code. Each window that has a
  `FileDropArea` makes its `FlView` a drag destination (`gtk_drag_dest_set` with no default behaviour, `text/uri-list`, copy), whoever
  asks, and stops being one with its last area; the signals (`drag-motion`, `drag-leave`, `drag-drop`, `drag-data-received`,
  `destroy`) are `NativeCallable.isolateLocal` functions connected with `g_signal_connect_object` to an invisible widget of the
  isolate's own. A hot restart leaves that widget, and GTK would call the ended isolate's code through it: its address is kept on GDK's
  default display, and `WindowsHost` destroys it as the app starts again. An app with no `WindowsHost` lets it go at its first area.
  Flutter's own windows made in Dart do not survive a hot restart on Linux; the runner's window does.
  The view is found among GTK's toplevels by its engine (`PlatformDispatcher.engineId`) and view id. Dart must run on GTK's thread
  (Flutter's merged threads, the default); where it does not, nothing is registered and `debugPrint` says so once. A view that another
  plug-in made a drag destination is left alone and said once. The same hub as on Windows decides: the innermost area at the point,
  once, copy where the source allows a copy and none elsewhere, `over` told as on Windows; GTK's point is the view's logical point, at
  any scale. The addresses are asked for at the first motion and the motion is answered when they come; GTK 3 on Wayland keeps one
  drop context for every drag of a pointer, so a drag after one that left asks again and passes over an answer still due to the earlier
  one. A drop takes `text/uri-list` (RFC 2483): `file`
  addresses with no host, `localhost` or this machine's name, percent-decoded; another host, an address of no file, an escaped `/` or
  zero and a fragment are left out. A name whose bytes are not UTF-8 is given with U+FFFD for each bad byte, so its `path` names no
  file on the disk. A source that offers only the desktop portal's `application/vnd.portal.filetransfer` (a sandboxed one) is not taken
  and `debugPrint` says so once; beside `text/uri-list` it changes nothing. A folder is given as on Windows. An `onFiles` may close its
  window: GTK keeps the drop until it is finished.
- An app that stops answering on Wayland as its windows open is Flutter's engine: `lib/src/windows/AGENTS.md`. `check_linux.sh` starts the
  app again after this hang alone, known by its stacks, and says so.
- **Pastes on Linux.** Ctrl+V and Shift+Insert while the focus is inside a `FilePasteArea`, decided as on Windows. GTK's clipboard
  answers later, so the key is held: its targets are kept as the clipboard changes owner, a paste of text alone goes on to the field at
  once, and one that may carry files is read (never blocking GTK's thread) and then either gives the files or gives the field a paste
  (`PasteTextIntent`) when the modifiers have been let go, and otherwise the key itself, sent up from the focus as the focus tree sends
  it, so a field with a handler of its own has it; after 3 seconds with no answer the field gets it so too. `onFiles` runs first and
  the field gets the key in the same turn, as everywhere; the held key may be up by then (a quick tap), so `HardwareKeyboard` does
  not tell a paste key from a Paste button. A widget test has this with `TestDesktopFiles(answersLate: true)`. Files are
  `x-special/gnome-copied-files` (a file manager's copy or cut), else `text/uri-list`, by the drop's rules; else a picture: `image/png` as it is, else `image/bmp`,
  `image/x-bmp`, `image/tiff`, `image/jpeg` or `image/gif` made into a PNG by GDK's pixbuf loaders in another isolate when it is read,
  as `image.png`, `image/png`, no path. Text is `UTF8_STRING`, `text/plain;charset=utf-8` or `text/plain`: with files, text
  that only names them (the macOS rule: every line the name, path or address of one) is theirs, and other text makes the paste the
  field's.
- **`desktop_drop` is not a dependency.** Measured on Windows 11 (Arm64) with `desktop_drop` 0.8.4 and Flutter's windowing: the plug-in
  registers its `IDropTarget` on the one `FLUTTERVIEW` window its registrar names, the first window's, so a second window has none, and its one
  channel carries no view id: a drop on the first window was told to the `DropTarget` widget in the second window as well.
- **Tests.** `TestDesktopFiles` (`package:caney/testing.dart`) puts stand-ins in place of the system's drops and clipboard, so a widget
  test of the app's own areas runs caney's rules as the app does and registers and reads nothing of the system. A point is the view's
  own, in logical pixels; a view is the implicit one unless `viewId` names another. `over` and `drop` answer as the system's effect
  would (copy or none); pump after them for a `builder` to draw `over`. A paste is `copy` and then the paste key pressed with the
  `WidgetTester` (Ctrl+V or Shift+Insert; Cmd+V when `defaultTargetPlatform` was macOS as the object was made); `clipboardHeld` is a
  clipboard another program holds. With `answersLate` the clipboard answers at `answer()`, as Linux's does: a key that may carry files
  is held until then, one of text alone is not. Files are made by `filesOf` (by default the file at each path, its size read from the disk when
  there is one); a picture is `image.png`, `image/png`, no path. `flutter_test` is not imported; in a browser the constructor throws
  `UnsupportedError`, since a browser gives drops and pastes through its document.
- **Cost of the two packages.** Measured on the web test app (`flutter build web --release`): `main.dart.js` 1,842,808 to 1,844,959 bytes
  (+2,151) and the licence list `assets/NOTICES` 1,384,177 to 1,397,543 bytes (+13,166, +249 lines), which now names `cross_file`,
  `plugin_platform_interface` and the `file_selector` and `url_launcher` packages with their platform packages (the app's plug-in registrant
  includes `file_selector_web` and `url_launcher_web` whether or not the app calls them); the licences are the Flutter team's BSD-3-Clause.
  Every app that depends on caney gets them, on every platform.
- **Cost of the parts an app does not use.** Release builds of one small app with windows and sign-in: importing `caney.dart`, or `windows.dart` and
  `sign_in.dart` alone, gives the same `main.dart.js` byte for byte. Without the packages those two do not need (`file_selector`,
  `url_launcher`, `dbus`, cabuya) it would be 2,124 bytes smaller (829 in gzip) and `NOTICES` 31,770, and a Windows folder (Arm64, 26 MB) about 0.2 MB,
  196,096 bytes of it the two plug-ins' DLLs. Not measured: other platforms.
- What was measured, and where: `tool/browser_test/MEASURED.md`, "Files and links".
- What was measured, and where: `tool/desktop_test/MEASURED.md`, "Files and links".
