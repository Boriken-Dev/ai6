// Which addresses of a stranger's text reach the app to be opened.
import 'dart:convert';

import 'package:caney_core/text.dart';

import '../odd_address.dart';

/// Whether [address] is offered to the app to be opened: `http` or `https` with a host, or `mailto` with no `//`, with no
/// user name, and nothing in it that is not seen.
bool offered(String address) {
  if (oddAddress.hasMatch(address) || showHidden(address) != address) {
    return false;
  }
  final uri = Uri.tryParse(address);
  if (uri == null || uri.userInfo.isNotEmpty) return false;
  return switch (uri.scheme) {
    'http' || 'https' => uri.host.isNotEmpty,
    'mailto' => uri.path.isNotEmpty && !uri.hasAuthority,
    _ => false,
  };
}

final _noise = RegExp(r'[\s\p{Cc}\p{Cf}]', unicode: true);
final _scripted = RegExp(r'^(javascript|vbscript|data|file):');
final _unsafe = RegExp(r'[\\\p{Cc}]', unicode: true);

/// A field named `body` of a query that begins with its `?`: a later `?` is part of the value it stands in.
final _bodyValue = RegExp(r'((?:^\?|&)body=)([^&]*)', caseSensitive: false);
final _codedLines = RegExp('%(?:09|0[ad])', caseSensitive: false);
final _coded = RegExp(r'(?:%[0-9a-fA-F]{2})+');

/// [address] with each `%XX` of it decoded; what is no such code stays as it is written. Without [malformed], codes that
/// are no UTF-8 throw.
String _decoded(String address, {bool malformed = true}) =>
    address.replaceAllMapped(_coded, (match) {
      final codes = match[0]!;
      return utf8.decode([
        for (var at = 1; at < codes.length; at += 3)
          int.parse(codes.substring(at, at + 2), radix: 16),
      ], allowMalformed: malformed);
    });

final _fileScheme = RegExp('^file:', caseSensitive: false);
final _drive = RegExp(r'^[A-Za-z]:[\\/]');
final _slashDrive = RegExp(r'^/[A-Za-z]:[\\/]');

/// A relative path's first name, and a separator: no scheme, and nothing before it that makes it start elsewhere.
final _relative = RegExp(r'^[^\\/:?#\s][^\\/:]*[\\/]');

/// How a path to another computer or to a device begins: two separators, or one and a `?`.
final _elsewhere = RegExp(r'^[\\/][\\/?]');
final _control = RegExp(r'[\p{Cc}\p{Zl}\p{Zp}]', unicode: true);

/// The plain path of a file of this computer that [address], as the parser gives it, leads to; null where it is none:
/// `file:` with no host or `localhost`, a path with a drive letter, or a relative path with a backslash, percent-decoded
/// once. What is judged is what is given: never a path to another computer or to a device, never one with a control or a
/// hidden character.
String? filePath(String address) {
  final file = _fileScheme.hasMatch(address);
  var written = address;
  if (file) {
    written = address.substring('file:'.length);
    if (written.startsWith('//')) {
      final end = written.indexOf('/', 2);
      if (end < 0) return null;
      final host = written.substring(2, end).toLowerCase();
      if (host.isNotEmpty && host != 'localhost') return null;
      written = written.substring(end);
    }
    if (!written.startsWith('/')) return null;
  }
  final String path;
  try {
    path = _decoded(written, malformed: false);
  } on FormatException {
    return null;
  }
  if (_elsewhere.hasMatch(path) ||
      _control.hasMatch(path) ||
      showHidden(path) != path) {
    return null;
  }
  if (file) return _slashDrive.hasMatch(path) ? path.substring(1) : path;
  return _drive.hasMatch(path) ||
          path.contains(r'\') && _relative.hasMatch(path)
      ? path
      : null;
}

/// A computer's plain name or number, what it shares, and a path below that.
final _onNetwork = RegExp(
  r'^\\\\[A-Za-z0-9][A-Za-z0-9._-]*\\[^\\:*?"<>|]+(\\.*)?$',
);

/// The path `\\server\share\...` of a file of another computer that [address] leads to; null where it is none: `file:` with a
/// host or with a path that begins with two slashes, or a path that begins with two backslashes, percent-decoded once.
/// Never one to a device, with a port or a user name, or with a control or a hidden character.
String? networkFilePath(String address) {
  final file = _fileScheme.hasMatch(address);
  final String path;
  try {
    path = _decoded(
      file ? address.substring('file:'.length) : address,
      malformed: false,
    );
  } on FormatException {
    return null;
  }
  if (!file && !path.startsWith(r'\\')) return null;
  if (_control.hasMatch(path) || showHidden(path) != path) return null;
  final found = path
      .replaceFirst(RegExp('^//(localhost)?(?=//)', caseSensitive: false), '')
      .replaceAll('/', r'\');
  return _onNetwork.hasMatch(found) ? found : null;
}

/// [address] of a mail with the coded line ends and tabs of its text, the value of `body`, read as spaces. Elsewhere in
/// it they can add a header, such as another recipient.
String _withoutLines(String address) {
  final from = address.indexOf('?');
  var to = address.indexOf('#');
  if (to < 0) to = address.length;
  if (from < 0 || to < from) return address;
  return address.replaceRange(
    from,
    to,
    address
        .substring(from, to)
        .replaceAllMapped(
          _bodyValue,
          (match) => '${match[1]}${match[2]!.replaceAll(_codedLines, ' ')}',
        ),
  );
}

/// Whether a link of a text never reaches the app to be opened, whatever the app takes: an address that runs or reads
/// something where it is opened, that names a user, which shows one place and leads to another, that is `http` with no
/// `//host`, or that holds a backslash, a control or a hidden character, coded or not.
bool barred(String address) {
  var read = _decoded(address);
  if (_scripted.hasMatch(read.replaceAll(_noise, '').toLowerCase())) {
    return true;
  }
  final uri = Uri.tryParse(address);
  if (uri == null || uri.userInfo.isNotEmpty) return true;
  if ((uri.scheme == 'http' || uri.scheme == 'https') &&
      (uri.host.isEmpty || !address.startsWith('//', uri.scheme.length + 1))) {
    return true;
  }
  // The text of a mail has lines, which its address codes.
  if (uri.scheme == 'mailto') read = _decoded(_withoutLines(address));
  return address.contains(r'\') ||
      showHidden(address) != address ||
      _unsafe.hasMatch(read) ||
      showHidden(read) != read;
}
