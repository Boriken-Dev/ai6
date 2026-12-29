/// Windows names the folder of the app's preferences after its publisher, so a change of
/// publisher has to bring the folder along.
library;

export 'settings_folder_none.dart'
    if (dart.library.io) 'settings_folder_io.dart';
