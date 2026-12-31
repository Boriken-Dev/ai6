import 'dart:io';
import 'dart:typed_data';

import 'package:file_selector/file_selector.dart';
import 'package:flutter/services.dart'
    show Clipboard, ClipboardData, PlatformException;
import 'package:flutter/widgets.dart';
import 'package:url_launcher/url_launcher.dart';

import 'desktop_file.dart';
import 'listen_io.dart';
import 'rules.dart';
import 'whole_file.dart';
import 'win32_dialog_thread.dart';
import 'win32_dialogs.dart';
import 'window_file.dart';

// What a platform with `dart:io` does: Windows' file dialogs are caney's own, over the window that asks; the rest is the Flutter
// team's plug-ins, which have no notion of a window.

// Windows has caney's own dialogs: the plug-in's ask the runner for its view, which an app whose main window is made in Dart has
// none of. `flutter test` sets FLUTTER_TEST: a test opens no dialog on the machine of whoever runs it.
final FileDialogs? _own =
    Platform.isWindows && !Platform.environment.containsKey('FLUTTER_TEST')
    ? FileDialogs(Win32DialogHost())
    : null;

/// caney's own dialogs put in place for a test.
FileDialogs? fileDialogsForTesting;

FileDialogs? get _dialogs => fileDialogsForTesting ?? _own;

/// What `TestDesktopFiles` says [pickersGivePathsHere] is, while one is in place.
bool? pickersGivePathsForTesting;

/// Whether the choosers of [system] (`Platform.operatingSystem`) name what was chosen where it is, by a path that stays.
/// Android's and iOS' hand over a copy, or what the app may not open again.
bool systemGivesPaths(String system) =>
    const {'windows', 'macos', 'linux'}.contains(system);

/// The one place that decides what `pickersGivePaths` answers and which pickers refuse.
bool get pickersGivePathsHere =>
    pickersGivePathsForTesting ?? systemGivesPaths(Platform.operatingSystem);

// The view of the window that asks; null for a context in no window, or one that is gone.
int? _viewOf(BuildContext context) =>
    context.mounted ? View.maybeOf(context)?.viewId : null;

void _say(DialogRefused refused) =>
    debugPrint('caney: no file dialog (${refused.why}).');

/// Whether the window of [context] has a dialog of caney's own open, so that another would be refused.
bool fileDialogOpenIn(BuildContext context) =>
    _dialogs?.isOpen(_viewOf(context)) ?? false;

/// The extensions of the media types an app is likely to ask for, where a dialog filters by extension (Windows).
/// A wildcard stands for all of its kind here.
const _extensions = <String, List<String>>{
  'application/epub+zip': ['epub'],
  'application/gzip': ['gz'],
  'application/json': ['json'],
  'application/msword': ['doc'],
  'application/pdf': ['pdf'],
  'application/rtf': ['rtf'],
  'application/toml': ['toml'],
  'application/vnd.ms-excel': ['xls'],
  'application/vnd.ms-powerpoint': ['ppt'],
  'application/vnd.oasis.opendocument.presentation': ['odp'],
  'application/vnd.oasis.opendocument.spreadsheet': ['ods'],
  'application/vnd.oasis.opendocument.text': ['odt'],
  'application/vnd.openxmlformats-officedocument.presentationml.presentation': [
    'pptx',
  ],
  'application/vnd.openxmlformats-officedocument.spreadsheetml.sheet': ['xlsx'],
  'application/vnd.openxmlformats-officedocument.wordprocessingml.document': [
    'docx',
  ],
  'application/xml': ['xml'],
  'application/yaml': ['yaml', 'yml'],
  'application/zip': ['zip'],
  'audio/aac': ['aac'],
  'audio/flac': ['flac'],
  'audio/mp4': ['m4a'],
  'audio/mpeg': ['mp3'],
  'audio/ogg': ['ogg', 'oga', 'opus'],
  'audio/wav': ['wav'],
  'audio/webm': ['weba'],
  'image/avif': ['avif'],
  'image/bmp': ['bmp'],
  'image/gif': ['gif'],
  'image/heic': ['heic'],
  'image/heif': ['heif'],
  'image/jpeg': ['jpg', 'jpeg'],
  'image/png': ['png'],
  'image/svg+xml': ['svg'],
  'image/tiff': ['tif', 'tiff'],
  'image/webp': ['webp'],
  'text/calendar': ['ics'],
  'text/css': ['css'],
  'text/csv': ['csv'],
  'text/html': ['html', 'htm'],
  'text/javascript': ['js', 'mjs'],
  'text/markdown': ['md', 'markdown'],
  'text/plain': ['txt'],
  'text/tab-separated-values': ['tsv'],
  'text/xml': ['xml'],
  'video/mp4': ['mp4', 'm4v'],
  'video/mpeg': ['mpeg', 'mpg'],
  'video/quicktime': ['mov'],
  'video/webm': ['webm'],
  'video/x-matroska': ['mkv'],
  'video/x-msvideo': ['avi'],
};

/// The type identifiers of the wildcards, where a dialog filters by them (macOS).
const _identifiers = {
  'audio/*': 'public.audio',
  'image/*': 'public.image',
  'text/*': 'public.text',
  'video/*': 'public.movie',
};

/// The type group the entries of an `accept` list make: `.pdf` an extension, a media type or a wildcard itself with
/// its extensions and type identifier. With [byExtension] (Windows) a dialog knows extensions alone: a media type
/// whose extensions are not known gives no filter, since one would hide the files asked for.
List<XTypeGroup> acceptGroups(List<String> accept, {bool? byExtension}) {
  final extensions = <String>{};
  final mimeTypes = <String>{};
  final identifiers = <String>{};
  for (final entry in accept) {
    final text = entry.trim().toLowerCase();
    if (text.startsWith('.')) {
      if (text.length > 1) extensions.add(text.substring(1));
    } else if (text.contains('/')) {
      mimeTypes.add(text);
      identifiers.addAll([?_identifiers[text]]);
      final kind = text.endsWith('/*')
          ? text.substring(0, text.length - 1)
          : null;
      final known = [
        for (final MapEntry(:key, :value) in _extensions.entries)
          if (kind == null ? key == text : key.startsWith(kind)) ...value,
      ];
      if (known.isEmpty && (byExtension ?? Platform.isWindows)) return const [];
      extensions.addAll(known);
    }
  }
  if (extensions.isEmpty && mimeTypes.isEmpty) return const [];
  return [
    XTypeGroup(
      extensions: extensions.isEmpty ? null : extensions.toList(),
      mimeTypes: mimeTypes.isEmpty ? null : mimeTypes.toList(),
      uniformTypeIdentifiers: identifiers.isEmpty ? null : identifiers.toList(),
    ),
  ];
}

Future<PickAnswer> pickFilesIn(
  BuildContext context, {
  required bool multiple,
  required List<String> accept,
  String? start,
}) async {
  if (_dialogs case final dialogs?) {
    final outcome = await dialogs.show(
      _viewOf(context),
      OpenAsk(
        multiple: multiple,
        extensions: [
          for (final group in acceptGroups(accept, byExtension: true))
            ...?group.extensions,
        ],
        start: start,
      ),
    );
    switch (outcome) {
      case DialogChosen(:final paths):
        return PickedFiles([
          for (final path in paths) DesktopFile(XFile(path)),
        ]);
      case DialogCancelled():
        return const PickCancelled();
      case DialogRefused():
        _say(outcome);
        return const PickRefused();
    }
  }
  final groups = acceptGroups(accept);
  final List<XFile> chosen;
  if (multiple) {
    chosen = await openFiles(
      acceptedTypeGroups: groups,
      initialDirectory: start,
    );
  } else {
    final one = await openFile(
      acceptedTypeGroups: groups,
      initialDirectory: start,
    );
    chosen = one == null ? const [] : [one];
  }
  if (chosen.isEmpty) return const PickCancelled();
  return PickedFiles([for (final file in chosen) DesktopFile(file)]);
}

Future<FolderAnswer> pickFolderIn(
  BuildContext context, {
  required String? start,
}) async {
  if (!pickersGivePathsHere) return const FolderRefused();
  if (_dialogs case final dialogs?) {
    final outcome = await dialogs.show(_viewOf(context), FolderAsk(start));
    switch (outcome) {
      case DialogChosen(paths: [final path, ...]):
        return PickedFolder(path);
      case DialogChosen() || DialogCancelled():
        return const FolderCancelled();
      case DialogRefused():
        _say(outcome);
        return const FolderRefused();
    }
  }
  final String? path;
  try {
    path = await getDirectoryPath(initialDirectory: start);
  } on UnimplementedError {
    return const FolderRefused();
  }
  return path == null ? const FolderCancelled() : PickedFolder(path);
}

Future<NewFileAnswer> pickNewFileIn(
  BuildContext context, {
  required String? name,
  required String? start,
}) async {
  if (!pickersGivePathsHere) return const NewFileRefused();
  if (_dialogs case final dialogs?) {
    final outcome = await dialogs.show(
      _viewOf(context),
      SaveAsk(name, start: start),
    );
    switch (outcome) {
      case DialogChosen(paths: [final path, ...]):
        return PickedNewFile(path);
      case DialogChosen() || DialogCancelled():
        return const NewFileCancelled();
      case DialogRefused():
        _say(outcome);
        return const NewFileRefused();
    }
  }
  final FileSaveLocation? location;
  try {
    location = await getSaveLocation(
      suggestedName: name,
      initialDirectory: start,
    );
  } on UnimplementedError {
    return const NewFileRefused();
  }
  return location == null
      ? const NewFileCancelled()
      : PickedNewFile(location.path);
}

Future<List<WindowFile>> clipboardFilesIn(
  BuildContext context, {
  required bool alsoWithText,
}) => readClipboardFiles(alsoWithText: alsoWithText);

Future<PasteAnswer> clipboardTextIn(BuildContext context) async {
  try {
    final data = await Clipboard.getData(Clipboard.kTextPlain);
    return PastedText(data?.text ?? '');
  } on PlatformException {
    return const PasteRefused();
  }
}

Future<bool> copyTextIn(BuildContext context, String text) async {
  try {
    await wholeClipboard.copyByEngine(
      () => Clipboard.setData(ClipboardData(text: text)),
    );
    return true;
  } on PlatformException {
    return false;
  }
}

Future<bool> openLinkIn(BuildContext context, Uri address) => _launch(address);

Future<bool> _launch(Uri address) async {
  try {
    return await launchUrl(address, mode: LaunchMode.externalApplication);
  } on PlatformException {
    return false;
  }
}

Future<bool> openLinkWhenIn(BuildContext context, Future<Uri> address) async {
  // A desktop has no pop-up rule: the address is awaited and then opened.
  final uri = await address;
  checkLinkAddress(uri);
  return namesUser(uri) ? false : _launch(uri);
}

Future<SaveAnswer> saveFileIn(
  BuildContext context, {
  required String name,
  required Uint8List bytes,
  required String? mimeType,
  required String? folder,
}) async {
  if (folder != null) {
    return Saved(path: await writeNew(folder, name, bytes));
  }
  if (_dialogs case final dialogs?) {
    final outcome = await dialogs.show(_viewOf(context), SaveAsk(name));
    switch (outcome) {
      case DialogChosen(paths: [final path, ...]):
        await writeWhole(path, bytes);
        return Saved(path: path);
      case DialogChosen() || DialogCancelled():
        return const SaveCancelled();
      case DialogRefused():
        _say(outcome);
        return const SaveRefused();
    }
  }
  final FileSaveLocation? location;
  try {
    location = await getSaveLocation(suggestedName: name);
  } on UnimplementedError {
    return const SaveRefused();
  }
  if (location == null) return const SaveCancelled();
  await writeWhole(location.path, bytes);
  return Saved(path: location.path);
}

/// Writes [bytes] to a new file called [name] in [folder] (made when it is not there) and returns its path. A file that is there is
/// never written over: the new one is `name (2).ext`, `name (3).ext` and so on.
Future<String> writeNew(String folder, String name, Uint8List bytes) {
  checkFileName(name);
  return writeWholeNew(folder, name, bytes);
}
