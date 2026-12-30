import 'package:flutter/widgets.dart';

import 'clipboard_platform_io.dart'
    if (dart.library.js_interop) 'clipboard_platform_web.dart'
    as platform;
import 'clipboard_types.dart';
import 'rules.dart';

/// Tells that somebody else changed the clipboard: another program, or another computer through it. What this app puts there itself is
/// never told as somebody else's, so two clipboards linked by an app do not answer each other for ever.
///
/// Nothing is watched until the first listener is there, and nothing after the last has gone. The contents are not read for it. Each
/// change by others is told, although its `value` may say the same as the last one's; one of the app's own is told only when it takes the
/// place of others' contents.
ClipboardWatch get clipboardWatch => platform.clipboardWatch;

/// Reads the clipboard: all of [kinds] that are there, in one go.
///
/// Call it from the click or key, with the [context] of what it was in, and await nothing before it: a browser reads its clipboard only
/// then, and may ask the person. It never throws, and answers [ClipboardUnanswered] after [timeout], which is 5 seconds if none is given,
/// and 30 in a browser, whose question a person has to read; on macOS the app waits in the
/// system's call while another program gives what it promised, and [timeout] does not end that.
///
/// Private contents ([ClipboardNews.isPrivate]) are not read and give [ClipboardIsPrivate]; with [alsoPrivate] they are, for a person who
/// asked for this very paste. A kind of more than [maxBytes] is left out and told in [ClipboardRead.tooLarge].
Future<ClipboardAnswer> readClipboard(
  BuildContext context, {
  Set<ClipKind> kinds = const {
    ClipKind.text,
    ClipKind.html,
    ClipKind.picture,
    ClipKind.files,
  },
  int maxBytes = 64 * 1024 * 1024,
  bool alsoPrivate = false,
  Duration? timeout,
}) => platform
    .clipboardOf(context)
    .read((kinds: kinds, maxBytes: maxBytes, alsoPrivate: alsoPrivate))
    .timeout(
      timeout ?? clipboardPatience,
      onTimeout: () => const ClipboardUnanswered(),
    );

/// Puts [offer] on the clipboard in place of what is there, all its kinds at once, or answers why not.
///
/// The last copy stays: when something else is copied, here or in another program, while [offer] is fetched or made ready, it is refused.
///
/// Call it from the click or key, with the [context] of what it was in, and await nothing before it. It throws only an [ArgumentError], for
/// an offer that holds nothing.
///
/// Contents may be fetched when somebody pastes ([ClipValue.later]). Where a system has no such thing nothing is written and the answer
/// is a [ClipboardWriteUnavailable]; with [fetchNow] they are fetched at once instead, before the clipboard is changed, and
/// [ClipboardWritten.fetchedNow] says so. Contents still to be fetched go with the app.
Future<ClipboardWriteAnswer> writeClipboard(
  BuildContext context,
  ClipboardOffer offer, {
  bool fetchNow = false,
}) => platform.clipboardOf(context).write(offer, fetchNow: fetchNow);
