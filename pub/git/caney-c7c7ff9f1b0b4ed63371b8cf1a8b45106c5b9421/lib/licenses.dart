/// The licences of what an app carries beside its Dart packages, on Flutter's licence page. `dart run caney:notices` writes the
/// file from the app's Rust core and its own texts.
library;

import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';

/// Gives [LicenseRegistry] the texts of [asset], a file `dart run caney:notices` wrote. It is read when the licences are asked
/// for, not before. Call it once, in `main`.
void addLicenses(String asset, {AssetBundle? bundle}) {
  LicenseRegistry.addLicense(() async* {
    final text = await (bundle ?? rootBundle).loadString(asset, cache: false);
    // The format of Flutter's own NOTICES. A checkout may have given the file CRLF ends.
    for (final entry
        in text.replaceAll('\r\n', '\n').split('\n${'-' * 80}\n')) {
      final split = entry.indexOf('\n\n');
      if (split < 0) continue;
      yield LicenseEntryWithLineBreaks(
        entry.substring(0, split).split('\n'),
        entry.substring(split + 2),
      );
    }
  });
}
