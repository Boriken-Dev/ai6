import 'dart:convert';

/// Why a green ink note cannot be sent, or `null` when it can.
///
/// The gateway and the Registry count a note in bytes, trimmed, so a note of multi-byte
/// characters is longer than it looks; [bytes] is `[oo.limits] note_bytes`, `0` for no bound.
String? noteLimitReason(String note, int bytes) {
  if (bytes == 0) return null;
  final size = utf8.encode(note.trim()).length;
  if (size <= bytes) return null;
  return 'This note is $size bytes and at most $bytes are allowed '
      '(a character can take up to 4): shorten it by ${size - bytes}.';
}
