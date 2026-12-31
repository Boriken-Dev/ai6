/// Where a player's picture shows, in any window: the app owns the player (its address, sound, position, bars), and caney only where
/// its picture is. Beside it, and of use without it, [NowPlaying] shows what plays to the system and [KeepAwake] keeps the screen on.
///
/// A [PictureHost] keeps one player's [PlayerPicture], a browser's `<video>` ([ElementPicture]), a texture ([TexturePicture]) or
/// the player's own widget ([WidgetPicture]), and a [PictureSurface] shows it wherever it is drawn: a texture in every surface at
/// once, an element or a widget in the newest one alone. In a browser window of the app an element is shown by its captured stream
/// where the browser would load it again on a move, and moved there where it plays on.
library;

export 'src/playback/host.dart' show PictureHost;
export 'src/playback/keep_awake.dart';
export 'src/playback/now_playing.dart';
export 'src/playback/picture.dart';
export 'src/playback/stage.dart' show PictureResume;
export 'src/playback/surface.dart';
