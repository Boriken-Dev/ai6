/// What the system the app runs on gives it. Set once by `main`; a test that changes it puts
/// [OoPlatform.desktop] back.
class OoPlatform {
  const OoPlatform({
    required this.windows,
    required this.savesFiles,
    required this.pastesPictures,
    required this.editsConfigFile,
  });

  /// A desktop, and what a browser page is taken for.
  static const desktop = OoPlatform(
    windows: true,
    savesFiles: true,
    pastesPictures: true,
    editsConfigFile: true,
  );

  /// Android, where caney opens no second window, saves no file and reads no picture from the
  /// clipboard, and where no person can reach `ai6.cfg`.
  static const android = OoPlatform(
    windows: false,
    savesFiles: false,
    pastesPictures: false,
    editsConfigFile: false,
  );

  static OoPlatform current = desktop;

  /// Whether Moneypenny may be given a window of her own.
  final bool windows;

  /// Whether a document can be saved as a file.
  final bool savesFiles;

  /// Whether a picture can be taken from the clipboard.
  final bool pastesPictures;

  /// Whether the person can edit the `ai6.cfg` the app reads.
  final bool editsConfigFile;
}
