import 'package:flutter/foundation.dart';
import 'package:flutter/widgets.dart';

/// What a player has to show: a browser's `<video>` ([ElementPicture]), a texture ([TexturePicture]) or a widget of its own
/// ([WidgetPicture]).
sealed class PlayerPicture {
  const PlayerPicture();
}

/// A player's own widget, for one that offers no texture and no element: a platform view over a native video surface, say.
///
/// It is in one surface at a time and moves between them with its `State`. The player belongs to the app, not to the widget: the
/// widget is built anew when the surface that draws it leaves the tree, unless the one shown next is built after it has gone, in
/// that same frame.
final class WidgetPicture extends PlayerPicture {
  /// The picture [widget] draws, [size] large.
  const WidgetPicture(this.widget, {required this.size});

  /// What draws the picture. It fills the box it is given, which has the aspect ratio [size] says in the surface's fit.
  final Widget widget;

  /// The picture's size, whose aspect ratio the fit keeps; `none` and `scaleDown` take it in logical pixels. Null or empty while
  /// there is none yet: the widget then fills the surface's box, under the placeholder.
  final ValueListenable<Size?> size;
}

/// A browser's `<video>` (or `<audio>`) element, made by the app once and kept by its player.
///
/// [element] is a `web.HTMLMediaElement` of the page's own document; `Object` here so a desktop build does not import
/// `package:web`. Off the web a surface of it shows its placeholder.
final class ElementPicture extends PlayerPicture {
  /// The element [element].
  const ElementPicture(this.element);

  /// The media element.
  final Object element;
}

/// A desktop or phone player's texture, which changes while it plays: a new resolution, a rotation, a graphics device lost.
final class TexturePicture extends PlayerPicture {
  /// The texture [frame] says, or nothing while it is null.
  const TexturePicture(this.frame);

  /// The texture now; null while there is none (before the first frame, after the player stops).
  final ValueListenable<TextureFrame?> frame;
}

/// One texture as a player gives it: its [id] in the engine, its [size] in pixels and the [quarterTurns] it is drawn turned by.
@immutable
final class TextureFrame {
  /// A frame of [id] at [size], turned clockwise by [quarterTurns].
  const TextureFrame({
    required this.id,
    required this.size,
    this.quarterTurns = 0,
  });

  /// The engine's texture id.
  final int id;

  /// The picture's size before it is turned; its aspect ratio is what the fit keeps.
  final Size size;

  /// Clockwise quarter turns the picture is drawn with.
  final int quarterTurns;

  @override
  bool operator ==(Object other) =>
      other is TextureFrame &&
      other.id == id &&
      other.size == size &&
      other.quarterTurns == quarterTurns;

  @override
  int get hashCode => Object.hash(id, size, quarterTurns);

  @override
  String toString() => 'TextureFrame($id, $size, $quarterTurns)';
}

/// Where an element was and whether it played, just before a move that made the browser load it again from the start.
@immutable
final class PictureRestart {
  /// A restart from [at], playing or paused as [playing] says.
  const PictureRestart({required this.at, required this.playing});

  /// The element's `currentTime` before the move.
  final Duration at;

  /// Whether the element was playing (`!paused`) before the move.
  final bool playing;

  @override
  bool operator ==(Object other) =>
      other is PictureRestart && other.at == at && other.playing == playing;

  @override
  int get hashCode => Object.hash(at, playing);

  @override
  String toString() => 'PictureRestart($at, playing: $playing)';
}

/// What showing a picture in another window does to it.
enum PictureMove {
  /// It plays on with no gap: a texture, a captured stream, an element the browser moves without loading it again, a widget moved
  /// between surfaces. A widget that is built anew as its surface leaves the tree is the exception (`WidgetPicture`).
  continuous,

  /// The browser loads the element again from the start when it moves to another window's document; `resume` puts it back.
  restarts,
}
