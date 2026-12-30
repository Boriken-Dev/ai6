/// Whose clipboard `TestDesktopFiles` plays for `readClipboard`, `writeClipboard` and `clipboardWatch`.
enum TestClipboard {
  /// Every kind, private marks, and contents fetched as they are pasted.
  windowsOrLinux,

  /// Every kind and private marks. Contents for later are unavailable, and fetched at once where the app allows it.
  macOS,

  /// As in Chromium: no files and no word of private marks. Contents for later are unavailable, and fetched at once where the app allows
  /// it. A secret is cleared only while the app has been in use (`AppLifecycleState.resumed`) since it was copied, without a break.
  browser,
}
