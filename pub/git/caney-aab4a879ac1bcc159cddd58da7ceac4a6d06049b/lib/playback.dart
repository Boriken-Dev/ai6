/// Where a player's picture shows, in any window: the app owns the player (its address, sound, position, bars), and caney only where
/// its picture is.
///
/// A [PictureHost] keeps one player's [PlayerPicture], a browser's `<video>` ([ElementPicture]) or a texture ([TexturePicture]), and a
/// [PictureSurface] shows it wherever it is drawn: a texture in every surface at once, an element in the newest one alone. In a
/// browser window of the app an element is shown by its captured stream where the browser would load it again on a move, and moved
/// there where it plays on.
library;

export 'src/playback/host.dart' show PictureHost;
export 'src/playback/picture.dart';
export 'src/playback/stage.dart' show PictureResume;
export 'src/playback/surface.dart';
