import 'package:flutter/foundation.dart';

import 'window_file.dart';

/// A kind of contents of a clipboard.
enum ClipKind { text, html, picture, files }

/// What the system says of contents somebody put on the clipboard, without reading them.
@immutable
final class ClipboardNews {
  const ClipboardNews({this.kinds, this.isPrivate});

  /// The kinds that are there; null where the system does not tell.
  final Set<ClipKind>? kinds;

  /// Whether who put them there asks that they be neither watched nor kept, as a password manager does; null where the system does
  /// not tell (a browser). An app that forwards or keeps a clipboard leaves private contents alone.
  final bool? isPrivate;

  @override
  String toString() =>
      'ClipboardNews(${kinds?.map((kind) => kind.name).join(', ')}, private: $isPrivate)';
}

/// Tells that somebody else changed the clipboard; see `clipboardWatch`.
abstract interface class ClipboardWatch
    implements ValueListenable<ClipboardNews?> {
  /// Whether this system tells an app of it.
  bool get available;

  /// What somebody else put on the clipboard last, since the first listener came; null when nobody did, and when what is there now is the
  /// app's own.
  @override
  ClipboardNews? get value;
}

/// Contents of the clipboard, read.
///
/// They come from any program: nothing of them is checked. [html] is what the program wrote, scripts and all, and is never to be shown as a
/// page of the app's.
@immutable
final class ClipboardContents {
  const ClipboardContents({
    this.text,
    this.html,
    this.picture,
    this.files = const [],
    this.isPrivate,
  });

  /// Null for none.
  final String? text;

  /// The HTML as it was written, null for none.
  final String? html;

  /// A picture as PNG bytes, null for none.
  final Uint8List? picture;

  /// The files, each with its `path` on a desktop; empty for none.
  final List<WindowFile> files;

  /// As [ClipboardNews.isPrivate].
  final bool? isPrivate;

  /// The kinds that are here.
  Set<ClipKind> get kinds => {
    if (text != null) ClipKind.text,
    if (html != null) ClipKind.html,
    if (picture != null) ClipKind.picture,
    if (files.isNotEmpty) ClipKind.files,
  };
}

/// What `readClipboard` came back with.
sealed class ClipboardAnswer {
  const ClipboardAnswer();
}

/// The contents, with none of the kinds asked for when there are none.
final class ClipboardRead extends ClipboardAnswer {
  const ClipboardRead(this.contents, {this.tooLarge = const {}});

  final ClipboardContents contents;

  /// The kinds left out for being larger than was asked for.
  final Set<ClipKind> tooLarge;
}

/// The contents are private and were not read; see [ClipboardNews.isPrivate].
final class ClipboardIsPrivate extends ClipboardAnswer {
  const ClipboardIsPrivate();
}

/// The system did not give them: another program holds the clipboard, or a browser has no permission, no click or no such call.
final class ClipboardRefused extends ClipboardAnswer {
  const ClipboardRefused();
}

/// Nothing answered in time.
final class ClipboardUnanswered extends ClipboardAnswer {
  const ClipboardUnanswered();
}

/// One kind of contents to put on the clipboard: there already, or fetched when somebody pastes it.
@immutable
final class ClipValue<T extends Object> {
  const ClipValue(T this.value) : fetch = null;

  /// [fetch] runs when somebody pastes, once at most, and what it gives is kept until the clipboard is changed. Null, and an error, which
  /// is reported, give the paste nothing.
  ///
  /// The program that pastes waits meanwhile, on Windows with its window frozen, and for ten seconds at most: fetch text at once and leave
  /// for later what is large or slow.
  const ClipValue.later(Future<T?> Function() this.fetch) : value = null;

  final T? value;
  final Future<T?> Function()? fetch;
}

/// What to put on the clipboard: one thing in each kind it can be pasted as.
@immutable
final class ClipboardOffer {
  const ClipboardOffer({
    this.text,
    this.html,
    this.picture,
    this.files,
    this.isPrivate = false,
  });

  final ClipValue<String>? text;

  /// HTML, a whole page or a piece of one.
  final ClipValue<String>? html;

  /// A picture as PNG bytes.
  final ClipValue<Uint8List>? picture;

  /// Files and folders by their paths. Desktops only.
  final ClipValue<List<String>>? files;

  /// Marks them as [ClipboardNews.isPrivate] for the programs that watch or keep the clipboard. A browser has no such mark. Contents that
  /// are fetched when pasted are always marked: a program that keeps every clipboard would fetch them at once.
  final bool isPrivate;

  ClipValue<Object>? operator [](ClipKind kind) => switch (kind) {
    ClipKind.text => text,
    ClipKind.html => html,
    ClipKind.picture => picture,
    ClipKind.files => files,
  };

  /// The kinds offered.
  Set<ClipKind> get kinds => {
    for (final kind in ClipKind.values)
      if (this[kind] != null) kind,
  };

  /// The kinds fetched when somebody pastes.
  Set<ClipKind> get later => {
    for (final kind in ClipKind.values)
      if (this[kind]?.fetch != null) kind,
  };
}

/// What `writeClipboard` came back with.
sealed class ClipboardWriteAnswer {
  const ClipboardWriteAnswer();
}

/// The contents are on the clipboard.
final class ClipboardWritten extends ClipboardWriteAnswer {
  const ClipboardWritten({this.fetchedNow = const {}});

  /// The kinds that were to be fetched when pasted and were fetched at once, as the caller allowed.
  final Set<ClipKind> fetchedNow;
}

/// The system did not take them: another program holds the clipboard, the click or the focus the system asks for is not there, nothing
/// came of the contents to be fetched, or something else was copied while they were fetched or made ready.
///
/// What was on the clipboard is as it was. On Windows and macOS it is gone when the system empties the clipboard and then takes nothing (no
/// memory left).
final class ClipboardWriteRefused extends ClipboardWriteAnswer {
  const ClipboardWriteRefused();
}

/// This system cannot take this offer, now or later, and nothing was written.
final class ClipboardWriteUnavailable extends ClipboardWriteAnswer {
  const ClipboardWriteUnavailable({
    this.kinds = const {},
    this.later = const {},
  });

  /// The kinds it does not take at all: offer them no more.
  final Set<ClipKind> kinds;

  /// The kinds it takes only when they are there already: fetch them first, or allow it with `fetchNow`.
  final Set<ClipKind> later;
}
