import 'dart:convert';
import 'dart:typed_data';

import 'package:caney/window_files.dart';
import 'package:flutter/foundation.dart' show visibleForTesting;
import 'package:flutter/widgets.dart' show BuildContext;

import 'assistant_controller.dart';
import 'downloads_folder_stub.dart'
    if (dart.library.io) 'downloads_folder_io.dart'
    as platform;

/// A conversation as a Markdown document: frontmatter naming it, then each entry under a
/// heading with who said it and when (UTC). Her words and the person's are kept as written;
/// a proposal, view or page keeps its data as a JSON block.
String conversationMarkdown({
  required String? conversationId,
  required List<AssistantEntry> entries,
  required DateTime exportedAt,
}) {
  final out = StringBuffer()
    ..writeln('---')
    ..writeln('conversation: ${jsonEncode(conversationId ?? 'not started')}')
    ..writeln('exported_at: ${exportedAt.toUtc().toIso8601String()}')
    ..writeln('entries: ${entries.length}')
    ..writeln('---');
  for (final entry in entries) {
    final when = DateTime.fromMillisecondsSinceEpoch(
      (entry.at * 1000).round(),
      isUtc: true,
    ).toIso8601String();
    final who = switch (entry.role) {
      'person' => 'You',
      'moneypenny' => 'Moneypenny',
      'tools' => 'Tools',
      final other => other[0].toUpperCase() + other.substring(1),
    };
    out
      ..writeln()
      ..writeln('## $who · $when')
      ..writeln();
    if (entry.text.isNotEmpty) out.writeln(entry.text);
    if (entry.data case final data? when data.isNotEmpty) {
      final json = const JsonEncoder.withIndent('  ').convert(data);
      // A fence longer than any backtick run in the data, so it cannot close early.
      final run = RegExp('`+')
          .allMatches(json)
          .fold(
            0,
            (most, match) =>
                match.end - match.start > most ? match.end - match.start : most,
          );
      final fence = '`' * (run < 3 ? 3 : run + 1);
      out
        ..writeln()
        ..writeln('${fence}json')
        ..writeln(json)
        ..writeln(fence);
    }
  }
  return out.toString();
}

/// The file name an export gets: `moneypenny-<conversation>.md`, safe on every platform.
String exportFileName(String? conversationId) {
  final id = (conversationId ?? 'conversation').replaceAll(
    RegExp(r'[^A-Za-z0-9_-]'),
    '-',
  );
  return 'moneypenny-$id.md';
}

/// A file the platform would not take: a browser with no window to download from.
class SaveNotTaken implements Exception {
  const SaveNotTaken(this.name);

  final String name;

  @override
  String toString() => 'the browser would not download $name here';
}

/// Where a save of [saveFile] went when it was asked to save without a dialog; a test replaces
/// it with a folder of its own.
String? Function() saveFolder = platform.downloadsFolder;

/// The media type a file called [name] is saved as.
@visibleForTesting
String saveMediaType(String name) => name.endsWith('.md')
    ? 'text/markdown;charset=utf-8'
    : name.endsWith('.jsonl')
    ? 'application/x-ndjson;charset=utf-8'
    : 'text/plain;charset=utf-8';

/// Saves [text] as [name] from the window [context] is drawn in: a download in a browser, a file
/// in the Downloads folder on a desktop, with no dialog and never over a file that is there.
/// Returns where it went, or `null` when the browser chose. Throws [SaveNotTaken] when the
/// platform would not take it.
Future<String?> saveText(BuildContext context, String name, String text) async {
  final answer = await saveFile(
    context,
    name: name,
    bytes: Uint8List.fromList(utf8.encode(text)),
    mimeType: saveMediaType(name),
    folder: saveFolder(),
  );
  return switch (answer) {
    Saved(:final path) => path,
    SaveCancelled() => null,
    SaveRefused() => throw SaveNotTaken(name),
  };
}

/// What saves a document: [saveText], which a test replaces.
typedef SaveText = Future<String?> Function(
  BuildContext context,
  String name,
  String text,
);
