/// What the system the app runs on gives it. Set once by `main`; a test that changes it puts
/// [OoPlatform.desktop] back.
class OoPlatform {
  const OoPlatform({
    required this.windows,
    required this.savesFiles,
    required this.pastesPictures,
    required this.editsConfigFile,
    required this.addingAnAuthority,
  });

  /// A desktop, and what a browser page is taken for.
  static const desktop = OoPlatform(
    windows: true,
    savesFiles: true,
    pastesPictures: true,
    editsConfigFile: true,
    addingAnAuthority:
        "add its certificate to this computer's trusted authorities, or name it in ai6.cfg "
        '([unex] ca_file), and open Outer Office again.',
  );

  /// Android, where caney opens no second window, saves no file and reads no picture from the
  /// clipboard, and where no person can reach `ai6.cfg`.
  static const android = OoPlatform(
    windows: false,
    savesFiles: false,
    pastesPictures: false,
    editsConfigFile: false,
    addingAnAuthority:
        "add its certificate in the phone's Settings, under Security and privacy: Install a "
        'certificate, or Install from device storage, then CA certificate (searching '
        'Settings for "certificate" finds it). Then come back and try again.',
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

  /// How this system is told of a certificate authority, ending "To trust that authority, ".
  final String addingAnAuthority;
}
