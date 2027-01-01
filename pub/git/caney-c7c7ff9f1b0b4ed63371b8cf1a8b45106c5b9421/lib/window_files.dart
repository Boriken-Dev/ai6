/// Files and links from any window: take dropped and pasted files, pick files or a folder, open a link, save a file.
///
/// Each works from the window of the widget it is given, which is the browser window the person's click was in, so it also works in
/// the windows `AppWindows.open` makes. See [FileDropArea], [FilePasteArea], [clipboardFiles], [clipboardText], [copyText], [pickFiles], [pickFolder],
/// [pickNewFile], [pickersGivePaths], [openLink], [openLinkWhen] and [saveFile]. The clipboard as a whole, with its kinds and its changes: [clipboardWatch], [readClipboard] and
/// [writeClipboard]. A secret on the clipboard that goes again: [copySecret].
library;

export 'src/files/calls.dart'
    show
        clipboardFiles,
        clipboardText,
        copyText,
        openLink,
        openLinkWhen,
        pickFiles,
        pickFolder,
        pickNewFile,
        pickersGivePaths,
        saveFile;
export 'src/files/clipboard_calls.dart';
export 'src/files/clipboard_types.dart';
export 'src/files/drop_area.dart' show FileDropArea, FilePasteArea;
export 'src/files/secret_clearing.dart';
export 'src/files/secret_copy.dart'
    show
        SecretCopied,
        SecretCopyAnswer,
        SecretCopyRefused,
        SecretFetchFailed,
        SecretNotGiven,
        clearSecretCopy,
        copySecret;
export 'src/files/window_file.dart';
