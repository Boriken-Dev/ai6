import 'package:flutter/services.dart' show TextEditingValue;

/// Off the web a copy from a field is made by Flutter alone.
void Function() hearFieldCopies(
  int viewId, {
  required bool Function(String text) isSeen,
  required bool Function(TextEditingValue shown, {required bool cut}) copies,
}) => () {};
