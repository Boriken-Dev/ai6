import 'dart:convert';
import 'dart:math' as math;

import 'package:caney_core/text.dart';
import 'package:flutter/foundation.dart';

import '../odd_address.dart';

final _scripted = RegExp(r'^(javascript|vbscript):');
final _noise = RegExp(r'[\s\p{Cc}\p{Cf}]', unicode: true);
final _coded = RegExp(r'(?:%[0-9a-fA-F]{2})+');

String _decodePercent(String text) => text.replaceAllMapped(_coded, (match) {
  final codes = match[0]!;
  return utf8.decode([
    for (var at = 1; at < codes.length; at += 3)
      int.parse(codes.substring(at, at + 2), radix: 16),
  ], allowMalformed: true);
});

/// Internal validated representation of a picture address.
@immutable
final class ParsedPictureAddress {
  const ParsedPictureAddress({required this.uri, this.data});

  /// The address; of a `data:` one its scheme alone, as parsing the whole text costs a pass of its length.
  final Uri uri;

  /// The whole text of a `data:` address.
  final String? data;

  bool get isData => data != null;
}

/// The most a `data:` address may hold, in bytes: it is decoded on the UI thread.
const maxDataPictureBytes = 2 * 1024 * 1024;

bool isDataPictureAddress(String address) =>
    address.length >= 5 && address.substring(0, 5).toLowerCase() == 'data:';

// Where the comma of a `data:image/*` address is looked for.
const _longestPrefix = 1024;

int _comma(String address) =>
    address.substring(0, math.min(address.length, _longestPrefix)).indexOf(',');

/// The bytes the `data:` address [address] holds at least, told from its length.
int dataPictureBytes(String address) {
  final comma = _comma(address);
  if (comma < 0) return 0;
  final length = address.length - comma - 1;
  final base64 = address.substring(0, comma).toLowerCase().endsWith(';base64');
  // Base64 is 4 characters for 3 bytes; percent-encoding is at most 3 characters for 1.
  return math.max(0, base64 ? length * 3 ~/ 4 - 2 : length ~/ 3);
}

bool _odd(String text) => oddAddress.hasMatch(text) || showHidden(text) != text;

bool _isScripted(String text) => _scripted.hasMatch(
  _decodePercent(text).replaceAll(_noise, '').toLowerCase(),
);

/// [address] resolved, or null when it is refused. Taken: `http` or `https` with a host and no user name,
/// `data:image/*` but SVG, in a browser a path of the app's own server, and what [allowsAlso] says yes to. Of a `data:`
/// one the rules are for what stands before its comma: the rest is only ever decoded as bytes.
ParsedPictureAddress? parsePictureAddress(
  String address, {
  bool Function(Uri address)? allowsAlso,
  bool web = kIsWeb,
  Uri? base,
}) {
  if (address.isEmpty) return null;

  if (isDataPictureAddress(address)) {
    final comma = _comma(address);
    if (comma < 0) return null;
    final prefix = address.substring(0, comma);
    if (_odd(prefix)) return null;
    final mime = _decodePercent(prefix.substring(5).split(';').first)
        .toLowerCase();
    if (!mime.startsWith('image/') || mime == 'image/svg+xml') return null;
    return ParsedPictureAddress(
      uri: Uri(scheme: 'data'),
      data: address,
    );
  }

  if (_odd(address) || _isScripted(address)) return null;
  final uri = Uri.tryParse(address);
  if (uri == null || uri.userInfo.isNotEmpty) return null;

  final scheme = uri.scheme.toLowerCase();
  if (scheme == 'javascript' || scheme == 'vbscript') return null;

  if (scheme == 'http' || scheme == 'https') {
    if (uri.host.isEmpty || !address.startsWith('//', uri.scheme.length + 1)) {
      return null;
    }
    return ParsedPictureAddress(uri: uri);
  }

  // On the web, a relative path with no authority resolves against the app's own origin.
  if (scheme.isEmpty && !uri.hasAuthority && !address.startsWith('//') && web) {
    final page = base ?? Uri.base;
    if ((page.scheme == 'http' || page.scheme == 'https') &&
        page.host.isNotEmpty) {
      final resolved = page.resolveUri(uri);
      if (resolved.origin == page.origin && resolved.userInfo.isEmpty) {
        return ParsedPictureAddress(uri: resolved);
      }
    }
  }

  if (allowsAlso != null && allowsAlso(uri)) {
    return ParsedPictureAddress(uri: uri);
  }
  return null;
}

/// What may be told of [uri]: its origin. A path can hold what a query does.
String redactPictureAddress(Uri uri) {
  final scheme = uri.scheme.toLowerCase();
  if (scheme == 'data') return 'data:image';
  if (uri.host.isEmpty) {
    return scheme.isEmpty ? 'a path of the app' : '$scheme:';
  }
  final port = uri.hasPort ? ':${uri.port}' : '';
  return '${scheme.isEmpty ? '' : '$scheme:'}//${uri.host}$port';
}
