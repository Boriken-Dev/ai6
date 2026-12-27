/// When a secret the app put on the clipboard goes from it again, as it is known at the copy.
enum SecretClearing {
  /// As its time is up, whatever the person is at then, and as the app closes.
  onTime,

  /// As its time is up, if the browser's window it was copied in keeps the focus until then. Else it stays: a browser may not tell the page
  /// what was copied elsewhere meanwhile, and that must not be cleared.
  ifFocused,

  /// Not by the app: it stays until something else is copied.
  never,
}

/// Where a copied secret is now, as far as the app knows.
enum SecretPlace {
  /// On the clipboard, to be cleared as its time is up, or as soon as the system allows a clearing that was asked for.
  going,

  /// On the clipboard, and not cleared by itself any more.
  stays,

  /// Cleared, or something else was copied.
  gone,
}
