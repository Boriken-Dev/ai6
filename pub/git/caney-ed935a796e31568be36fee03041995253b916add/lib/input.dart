/// Caney's input for an app that shows another computer's screen, alone.
///
/// The system's keys go to the app while the focus is inside a [SystemKeysArea] ([systemKeys] says whether they do), a
/// [PointerPictureArea] has a [PointerPicture] of the app's as its pointer, and a [PointerLockArea] tells the pointer's motion while
/// the pointer itself stays where it is.
library;

export 'src/input/pointer_lock.dart' show PointerLock, PointerLockArea;
export 'src/input/pointer_picture.dart' show PointerPicture, PointerPictureArea;
export 'src/input/system_keys.dart' show SystemKeys, SystemKeysArea, systemKeys;
