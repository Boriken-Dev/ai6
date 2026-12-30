import 'dart:async';
import 'dart:js_interop';
import 'dart:js_interop_unsafe';
import 'dart:typed_data';

import 'package:flutter/widgets.dart';
import 'package:web/web.dart' as web;

import '../web/view_document_web.dart';
import 'browser_file.dart';
import 'clipboard_platform_web.dart' show copyElsewhere;
import 'rules.dart';
import 'window_file.dart';

// What needs the person's click goes through the window the click was in: a browser gives the click to that window's own document,
// and refuses a chooser or a tab asked for by another window, the opener's among them.

web.Document _documentOf(BuildContext context) {
  final view = View.maybeOf(context)?.viewId;
  return (view == null ? null : documentOfView(view)) ?? web.document;
}

web.Window? _windowOf(web.Document document) => document.defaultView;

// Whether the browser still counts the click (a few seconds, its own rule). A call it would refuse in silence is answered here.
bool _counts(web.Window window) => window.navigator.userActivation.isActive;

/// A browser gives no path of anything chosen.
bool get pickersGivePathsHere => false;

bool fileDialogOpenIn(BuildContext context) => false;

/// A browser's chooser opens where it chooses: [start] says nothing to it.
Future<PickAnswer> pickFilesIn(
  BuildContext context, {
  required bool multiple,
  required List<String> accept,
  String? start,
}) {
  final document = _documentOf(context);
  final window = _windowOf(document);
  final body = document.body;
  if (window == null || body == null || !_counts(window)) {
    return Future.value(const PickRefused());
  }
  final input = document.createElement('input') as web.HTMLInputElement
    ..type = 'file'
    ..multiple = multiple
    ..accept = accept.join(',')
    ..style.display = 'none';
  final done = Completer<PickAnswer>();
  input.addEventListener(
    'change',
    ((web.Event _) {
      final files = browserFilesOf(input.files);
      if (!done.isCompleted) {
        done.complete(
          files.isEmpty ? const PickCancelled() : PickedFiles(files),
        );
      }
    }).toJS,
  );
  input.addEventListener(
    'cancel',
    ((web.Event _) {
      if (!done.isCompleted) done.complete(const PickCancelled());
    }).toJS,
  );
  // A window that goes takes its chooser along, and the input hears nothing.
  final leaves = ((web.Event _) {
    if (!done.isCompleted) done.complete(const PickCancelled());
  }).toJS;
  window.addEventListener('pagehide', leaves);
  // Some browsers only report a choice for an input that is in the page.
  body.append(input);
  input.click();
  return done.future.whenComplete(() {
    window.removeEventListener('pagehide', leaves);
    input.remove();
  });
}

Future<List<WindowFile>> clipboardFilesIn(
  BuildContext context, {
  required bool alsoWithText,
}) => _clipboardFiles(
  context,
  alsoWithText: alsoWithText,
).timeout(clipboardPatience, onTimeout: () => const []);

Future<List<WindowFile>> _clipboardFiles(
  BuildContext context, {
  required bool alsoWithText,
}) async {
  final window = _windowOf(_documentOf(context));
  if (window == null) return const [];
  final navigator = window.navigator as JSObject;
  // No clipboard outside a secure context, and no `read` in an older browser.
  if (!navigator.has('clipboard') ||
      !(navigator['clipboard'] as JSObject).has('read')) {
    return const [];
  }
  final JSPromise<web.ClipboardItems> asked;
  try {
    // Asked before anything is awaited, while the click still counts.
    asked = window.navigator.clipboard.read();
  } on Object {
    return const [];
  }
  try {
    final items = (await asked.toDart).toDart;
    final files = <WindowFile>[];
    var hasText = false;
    for (final item in items) {
      for (final type in item.types.toDart.map((type) => type.toDart)) {
        if (type == 'text/plain' && !hasText) {
          final blob = await item.getType(type).toDart;
          hasText = (await blob.text().toDart).toDart.isNotEmpty;
        } else if (type.startsWith('image/')) {
          final blob = await item.getType(type).toDart;
          final name = 'image.${type.substring(6).split(RegExp('[+;]')).first}';
          files.add(
            BrowserFile(
              web.File(
                <JSAny>[blob].toJS,
                name,
                web.FilePropertyBag(type: type),
              ),
            ),
          );
        }
      }
    }
    final verdict = pasteVerdict(
      hasFiles: files.isNotEmpty,
      hasText: hasText,
      alsoWithText: alsoWithText,
    );
    return verdict.give ? files : const [];
  } on Object {
    // A refusal (`NotAllowedError`: no permission, no click, the person said no) or a clipboard that changed under the read.
    return const [];
  }
}

Future<PasteAnswer> clipboardTextIn(BuildContext context) async {
  final window = _windowOf(_documentOf(context));
  if (window == null || !window.isSecureContext) return const PasteRefused();
  try {
    // Asked before anything is awaited, while the click still counts.
    return PastedText(
      (await window.navigator.clipboard.readText().toDart).toDart,
    );
  } on Object {
    return const PasteRefused();
  }
}

Future<bool> copyTextIn(BuildContext context, String text) async {
  final document = _documentOf(context);
  final window = _windowOf(document);
  if (window == null) return false;
  return copyElsewhere(() async {
    if (window.isSecureContext) {
      try {
        await window.navigator.clipboard.writeText(text).toDart;
        return true;
      } on Object {
        // The copy command may still have the click.
      }
    }
    return _copyCommand(document, text);
  });
}

bool _copyCommand(web.Document document, String text) {
  final body = document.body;
  if (body == null) return false;
  final holder = document.createElement('textarea') as web.HTMLTextAreaElement
    ..value = text
    ..readOnly = true;
  holder.style
    ..position = 'fixed'
    ..left = '-9999px'
    ..opacity = '0';
  final before = document.activeElement;
  body.append(holder);
  try {
    holder.select();
    return document.execCommand('copy');
  } on Object {
    return false;
  } finally {
    holder.remove();
    // Of the window's own classes, so a plain cast.
    if (before != null) (before as web.HTMLElement).focus();
  }
}

void _follow(web.Document document, Uri address) {
  final link = document.createElement('a') as web.HTMLAnchorElement
    ..href = address.toString();
  if (address.scheme != 'mailto') {
    link
      ..target = '_blank'
      ..rel = 'noopener';
  }
  document.body!.append(link);
  link.click();
  link.remove();
}

Future<bool> openLinkIn(BuildContext context, Uri address) async {
  final document = _documentOf(context);
  final window = _windowOf(document);
  if (window == null || document.body == null || !_counts(window)) {
    return false;
  }
  _follow(document, address);
  return true;
}

Future<bool> openLinkWhenIn(BuildContext context, Future<Uri> address) async {
  final document = _documentOf(context);
  final window = _windowOf(document);
  if (window == null || document.body == null || !_counts(window)) {
    // Nobody waits for it then, so its failure is nobody's error.
    address.ignore();
    return false;
  }
  // Opened in the click itself: after an await a browser takes it for a pop-up nobody asked for.
  final tab = window.open('', '_blank');
  if (tab == null) {
    address.ignore();
    return false;
  }
  tab.opener = null;
  var windowGone = false;
  final leaves = ((web.Event _) {
    windowGone = true;
    tab.close();
  }).toJS;
  window.addEventListener('pagehide', leaves);
  try {
    final uri = await address;
    if (windowGone || tab.closed) return false;
    checkLinkAddress(uri);
    if (namesUser(uri)) {
      tab.close();
      return false;
    }
    if (uri.scheme == 'mailto') {
      // A mail address is handed to the mail program, not shown in a tab.
      tab.close();
      _follow(document, uri);
    } else {
      tab.location.href = uri.toString();
    }
    return true;
  } on Object {
    tab.close();
    rethrow;
  } finally {
    window.removeEventListener('pagehide', leaves);
  }
}

// No path of a folder, by [pickersGivePathsHere].
Future<FolderAnswer> pickFolderIn(
  BuildContext context, {
  required String? start,
}) async => const FolderRefused();

// Nor of a file.
Future<NewFileAnswer> pickNewFileIn(
  BuildContext context, {
  required String? name,
  required String? start,
}) async => const NewFileRefused();

Future<SaveAnswer> saveFileIn(
  BuildContext context, {
  required String name,
  required Uint8List bytes,
  required String? mimeType,
  required String? folder,
}) async {
  final document = _documentOf(context);
  final body = document.body;
  if (body == null) return const SaveRefused();
  final blob = web.Blob(
    <JSAny>[bytes.toJS].toJS,
    web.BlobPropertyBag(type: mimeType ?? 'application/octet-stream'),
  );
  final url = web.URL.createObjectURL(blob);
  final link = document.createElement('a') as web.HTMLAnchorElement
    ..href = url
    ..download = name
    ..style.display = 'none';
  body.append(link);
  link.click();
  link.remove();
  Timer(const Duration(seconds: 30), () => web.URL.revokeObjectURL(url));
  return const Saved();
}
