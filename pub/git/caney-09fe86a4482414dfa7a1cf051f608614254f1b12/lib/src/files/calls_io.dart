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
import 'window_file.dart';

// What a platform with `dart:io` does, over the Flutter team's own plug-ins. They have no notion of a window: the dialog's owner and
// the handler that opens an address are the platform's choice, and the BuildContext is not needed.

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
}) async {
  final groups = acceptGroups(accept);
  final List<XFile> chosen;
  if (multiple) {
    chosen = await openFiles(acceptedTypeGroups: groups);
  } else {
    final one = await openFile(acceptedTypeGroups: groups);
    chosen = one == null ? const [] : [one];
  }
  if (chosen.isEmpty) return const PickCancelled();
  return PickedFiles([for (final file in chosen) DesktopFile(file)]);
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
  final FileSaveLocation? location;
  try {
    location = await getSaveLocation(suggestedName: name);
  } on UnimplementedError {
    return const SaveRefused();
  }
  if (location == null) return const SaveCancelled();
  await File(location.path).writeAsBytes(bytes);
  return Saved(path: location.path);
}

/// Writes [bytes] to a new file called [name] in [folder] (made when it is not there) and returns its path. A file that is there is
/// never written over: the new one is `name (2).ext`, `name (3).ext` and so on, taken with an exclusive create so that two saves at
/// once do not meet in one file.
Future<String> writeNew(String folder, String name, Uint8List bytes) async {
  checkFileName(name);
  final directory = await Directory(folder).create(recursive: true);
  final separator = directory.path.endsWith(Platform.pathSeparator)
      ? ''
      : Platform.pathSeparator;
  final dot = name.lastIndexOf('.');
  final stem = dot > 0 ? name.substring(0, dot) : name;
  final extension = dot > 0 ? name.substring(dot) : '';
  for (var number = 1; number < 100000; number++) {
    final candidate = number == 1 ? name : '$stem ($number)$extension';
    final path = '${directory.path}$separator$candidate';
    try {
      final file = await File(path).create(exclusive: true);
      await file.writeAsBytes(bytes);
      return path;
    } on PathExistsException {
      continue;
    }
  }
  throw FileSystemException('no free name for the file', '$folder/$name');
}
