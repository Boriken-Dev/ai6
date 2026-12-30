import 'pointer_lock.dart';
import 'pointer_picture.dart';
import 'system_keys.dart';
import 'web_input.dart';

KeyHold createKeyHold() => BrowserKeys();
PointerHold createPointerHold() => BrowserPointer();
PictureCursors? createPictureCursors() => PictureCursors(BrowserPictures());
