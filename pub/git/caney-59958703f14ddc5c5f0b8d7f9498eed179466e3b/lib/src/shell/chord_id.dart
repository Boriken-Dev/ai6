// What tells one chord from another. Flutter's own description of an activator is for debugging, and empty in a release build.
// caney's own: no library exports it.
import 'package:flutter/widgets.dart';

(int, bool, bool, bool, bool) chordId(SingleActivator activator) => (
  activator.trigger.keyId,
  activator.control,
  activator.shift,
  activator.alt,
  activator.meta,
);
