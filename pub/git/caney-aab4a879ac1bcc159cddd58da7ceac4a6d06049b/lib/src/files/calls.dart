import 'dart:typed_data';

import 'package:flutter/widgets.dart';

import 'calls_io.dart' if (dart.library.js_interop) 'calls_web.dart' as calls;
import 'rules.dart';
import 'window_file.dart';

/// Asks the person for files with the platform's chooser.
///
/// Call it from the click that asked, with the [context] of what was clicked: a browser opens a chooser only for the window that has
/// the person's click. Called later, it works while the browser still counts the click (a few seconds, its own rule) and answers
/// [PickRefused] at once once it does not, instead of waiting for a chooser that never opens.
///
/// [multiple] allows more than one file; [accept] lists media types or extensions (`image/*`, `.pdf`), empty for any.
Future<PickAnswer> pickFiles(
  BuildContext context, {
  bool multiple = true,
  List<String> accept = const [],
}) => calls.pickFilesIn(context, multiple: multiple, accept: accept);

/// The files and the picture a paste would give now, for a Paste button: empty when the clipboard holds none.
///
/// Call it from the click, with the [context] of what was clicked: a browser reads its clipboard only for the window that has the
/// click, so await nothing before it. It reads what a `FilePasteArea` reads for a paste, by the same rules, wherever the focus
/// is: files alone are given; beside text they are given only with [alsoWithText]. It never throws for a refusal: a clipboard
/// another program holds, one that does not answer, a browser that refuses or has no clipboard to read, each give an empty list.
Future<List<WindowFile>> clipboardFiles(
  BuildContext context, {
  bool alsoWithText = false,
}) => calls.clipboardFilesIn(context, alsoWithText: alsoWithText);

/// Opens [address] outside the app, in a new browser tab or the platform's handler, from the window [context] is drawn in.
///
/// Returns true when it was asked for, and false when it was refused, so the caller shows the address: in a browser the click no
/// longer counts. A browser answers the same whether or not a tab opened (it opens with `noopener`), so true does not say one was
/// seen to open. Throws an [ArgumentError] for anything but an `http`, `https` or `mailto` address.
Future<bool> openLink(BuildContext context, Uri address) {
  checkLinkAddress(address);
  return calls.openLinkIn(context, address);
}

/// Opens the address [address] comes to, for a link not known yet at the click (one the server makes when it is asked).
///
/// In a browser an empty tab is opened in the click itself, with no way back to the app, and sent to the address when it comes. It
/// is closed when [address] fails, whose error is thrown here, and when the person closed the window meanwhile. A tab the person
/// closed gets nothing and the result is false. Without a click that counts, or where the browser refuses the tab, the result is false
/// at once and what [address] comes to is dropped, an error too. Throws an [ArgumentError] for an address that is not `http`, `https` or `mailto`.
Future<bool> openLinkWhen(BuildContext context, Future<Uri> address) =>
    calls.openLinkWhenIn(context, address);

/// Gives [bytes] to the person as a file called [name].
///
/// A browser downloads it and says neither where it went nor whether it was kept: [Saved.path] is null. On a desktop the person
/// chooses where, or, with [folder], it is saved there without asking and never over a file that is there (`name (2).txt`).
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
