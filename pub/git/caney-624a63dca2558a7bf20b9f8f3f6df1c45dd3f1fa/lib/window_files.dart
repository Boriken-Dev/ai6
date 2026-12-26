/// Files and links from any window: take dropped and pasted files, pick files, open a link, save a file.
///
/// Each works from the window of the widget it is given, which is the browser window the person's click was in, so it also works in
/// the windows `AppWindows.open` makes. See [FileDropArea], [FilePasteArea], [clipboardFiles], [clipboardText], [copyText], [pickFiles], [openLink],
/// [openLinkWhen] and [saveFile].
library;

export 'src/files/calls.dart'
    show
        clipboardFiles,
        clipboardText,
        copyText,
        openLink,
        openLinkWhen,
        pickFiles,
        saveFile;
export 'src/files/drop_area.dart' show FileDropArea, FilePasteArea;
export 'src/files/window_file.dart';
