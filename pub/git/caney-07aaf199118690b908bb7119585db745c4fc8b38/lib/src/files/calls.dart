import 'dart:typed_data';

import 'package:flutter/widgets.dart';

import 'calls_io.dart' if (dart.library.js_interop) 'calls_web.dart' as calls;
import 'rules.dart';
import 'window_file.dart';

// For `pickExistingOrNewFile`, in the shell, which takes what it needs of this folder from here.
export 'rules.dart' show checkFileName;
export 'window_file.dart'
    show
        NewFileAnswer,
        NewFileCancelled,
        NewFileRefused,
        PickAnswer,
        PickCancelled,
        PickRefused,
        PickedFiles,
        PickedNewFile;

/// Whether [pickFiles], [pickFolder] and [pickNewFile] answer with a path of this computer that the app may keep: true on Windows,
/// macOS and Linux, false in a browser and on Android and iOS. Known before any click, so that an app shows no button that cannot
/// work. Where it is false [pickFolder] and [pickNewFile] are refused at once; [pickFiles] still gives the files to be read, and a
/// `path` it may name there is a copy's.
///
/// On macOS a sandboxed app may open a chosen path while it runs; see `AGENTS.md` here before keeping one.
bool get pickersGivePaths => calls.pickersGivePathsHere;

/// Asks the person for files with the platform's chooser.
///
/// Call it from the click that asked, with the [context] of what was clicked: a browser opens a chooser only for the window that has
/// the person's click. Called later, it works while the browser still counts the click (a few seconds, its own rule) and answers
/// [PickRefused] at once once it does not, instead of waiting for a chooser that never opens.
///
/// [multiple] allows more than one file; [accept] lists media types or extensions (`image/*`, `.pdf`), empty for any.
///
/// On Windows the chooser belongs to the window of [context], one a window at a time, and is cancelled with that window or the app.
Future<PickAnswer> pickFiles(
  BuildContext context, {
  bool multiple = true,
  List<String> accept = const [],
}) => calls.pickFilesIn(context, multiple: multiple, accept: accept);

/// [pickFiles] for one file, opened at [start]: for `pickExistingOrNewFile`.
Future<PickAnswer> pickOneFileAt(
  BuildContext context, {
  required String? start,
  required List<String> accept,
}) => calls.pickFilesIn(context, multiple: false, accept: accept, start: start);

/// Whether the window of [context] has a file dialog that would refuse another. For `pickExistingOrNewFile`.
bool fileDialogOpen(BuildContext context) => calls.fileDialogOpenIn(context);

/// Asks the person for a folder with the platform's chooser, and answers its path.
///
/// [start] is the absolute path of the folder it opens at; one that is not there is no error, the platform then chooses. A browser
/// gives no path of a folder: the answer is [FolderRefused] at once, with nothing shown, and so it is wherever
/// [pickersGivePaths] is false. On Windows the chooser belongs to the window of [context] as that of [pickFiles] does.
Future<FolderAnswer> pickFolder(BuildContext context, {String? start}) =>
    calls.pickFolderIn(context, start: start);

/// Asks the person where a file is to be made, with the platform's save dialog, and answers its path. For a file the app makes itself;
/// one whose bytes are there already is [saveFile]'s.
///
/// Nothing is written: no file is made, emptied or replaced. The dialog asks before it answers the path of a file that is there, and
/// the person's yes is only an answer: look before writing. [name] is the file name suggested, and [start] the absolute path of the
/// folder it opens at, as for [pickFolder]. A browser gives no path: the answer is [NewFileRefused] at once, with nothing shown, as
/// wherever [pickersGivePaths] is false. On Windows the dialog belongs to the window of [context] as that of [pickFiles] does.
/// Throws an [ArgumentError] when [name] is given and is not a file name alone.
Future<NewFileAnswer> pickNewFile(
  BuildContext context, {
  String? name,
  String? start,
}) {
  if (name != null) checkFileName(name);
  return calls.pickNewFileIn(context, name: name, start: start);
}

/// The files and the picture a paste would give now, for a Paste button: empty when the clipboard holds none.
///
/// Call it from the click, with the [context] of what was clicked: a browser reads its clipboard only for the window that has the
/// click, so await nothing before it. It reads what a `FilePasteArea` reads for a paste, by the same rules, wherever the focus
/// is: files alone are given; beside text they are given only with [alsoWithText]. It never throws for a refusal: a clipboard
/// another program holds, one that does not answer, a browser that refuses or has no clipboard to read, or whose question to the person
/// is left alone for 30 seconds, each give an empty list.
Future<List<WindowFile>> clipboardFiles(
  BuildContext context, {
  bool alsoWithText = false,
}) => calls.clipboardFilesIn(context, alsoWithText: alsoWithText);

/// The text on the clipboard, for a Paste button or a key the app handles itself; always answered within [timeout], which is 5 seconds if
/// none is given, and 30 in a browser.
///
/// Call it from the click or key, with the [context] of what it was in, and await nothing before it. A browser may ask the person
/// first and never say that they did not answer: after [timeout] the result is [PasteUnanswered], and what comes later is dropped, so
/// nothing is pasted long after the click. A question that is closed is a [PasteRefused] at once. It never throws. A paste made with the platform's own key into a text field needs none of
/// this.
Future<PasteAnswer> clipboardText(BuildContext context, {Duration? timeout}) =>
    calls
        .clipboardTextIn(context)
        .timeout(
          timeout ?? clipboardPatience,
          onTimeout: () => const PasteUnanswered(),
        );

/// Puts [text] on the clipboard, and says whether it is there: false when the platform refused it or did not answer within [timeout], so
/// that the app shows the text to be selected instead of saying it was copied.
///
/// Call it from the click or key, with the [context] of what it was in. In a browser it is written through that window, by its copy command
/// where the clipboard is refused to a script (a page that is not on https, for one).
Future<bool> copyText(
  BuildContext context,
  String text, {
  Duration timeout = const Duration(seconds: 5),
}) => calls.copyTextIn(context, text).timeout(timeout, onTimeout: () => false);

/// Opens [address] outside the app, in a new browser tab or the platform's handler, from the window [context] is drawn in.
///
/// Returns true when it was asked for, and false when it was refused, so the caller shows the address: in a browser the click no
/// longer counts; everywhere, [address] has a user name before its host, which hides where it goes (`https://bank.example@elsewhere.test`).
/// A browser answers the same whether or not a tab opened (it opens with `noopener`), so true does not say one was seen to open.
/// Throws an [ArgumentError] for anything but an `http`, `https` or `mailto` address.
Future<bool> openLink(BuildContext context, Uri address) {
  checkLinkAddress(address);
  if (namesUser(address)) return Future.value(false);
  return calls.openLinkIn(context, address);
}

/// Opens the address [address] comes to, for a link not known yet at the click (one the server makes when it is asked).
///
/// In a browser an empty tab is opened in the click itself, with no way back to the app, and sent to the address when it comes. It
/// is closed when [address] fails, whose error is thrown here, and when the person closed the window meanwhile. A tab the person
/// closed gets nothing and the result is false, and so it is for an address with a user name in it, as in [openLink]. Without a click that counts, or where the browser refuses the tab, the result is false
/// at once and what [address] comes to is dropped, an error too. Throws an [ArgumentError] for an address that is not `http`, `https` or `mailto`.
Future<bool> openLinkWhen(BuildContext context, Future<Uri> address) =>
    calls.openLinkWhenIn(context, address);

/// Gives [bytes] to the person as a file called [name].
///
/// A browser downloads it and says neither where it went nor whether it was kept: [Saved.path] is null. On a desktop the person
/// chooses where, or, with [folder], it is saved there without asking and never over a file that is there (`name (2).txt`).
/// On Windows, macOS and Linux [bytes] are first written in whole to a file beside the one chosen, which then takes its place: a
/// failure throws a `FileSystemException` and leaves the old file as it was. A file that has to stay itself (one with hard links,
/// one that cannot be replaced, on Linux and macOS another user's) is written in place after that, and keeps the new contents
/// beside it when that fails. What is promised, and where less is: `AGENTS.md` here.
/// [mimeType] defaults to `application/octet-stream`. Throws an [ArgumentError] when [name] is not a file name alone.
Future<SaveAnswer> saveFile(
  BuildContext context, {
  required String name,
  required Uint8List bytes,
  String? mimeType,
  String? folder,
}) {
  checkFileName(name);
  return calls.saveFileIn(
    context,
    name: name,
    bytes: bytes,
    mimeType: mimeType,
    folder: folder,
  );
}
