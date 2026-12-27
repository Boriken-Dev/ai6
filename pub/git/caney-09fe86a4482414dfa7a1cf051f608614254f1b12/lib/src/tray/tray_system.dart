import 'dart:async';
import 'dart:ui' as ui;

import 'package:flutter/foundation.dart';

import 'tray.dart';

/// A system's tray, with the app's icon in it.
abstract interface class TraySystem {
  /// Puts the icon there, and answers within 10 seconds. [host] hears of everything after.
  Future<TrayState> start(TrayHost host, TrayLook look);

  void update(TrayLook look);

  Future<void> stop();

  /// The same where nothing can be waited for: the app's process ends now.
  void stopAtOnce();
}

/// What a system tells of the icon, and asks.
abstract interface class TrayHost {
  /// Whether a click opens something other than the menu.
  bool get opens;

  void changed(TrayState state);

  /// A click on the icon; [token] is Wayland's activation token.
  void opened({String? token});

  /// The menu as it is now.
  List<TrayLine> menu();

  /// The line [id] of any menu given before.
  void chosen(int id, {String? token});

  /// The person signs out, or the computer goes off: does what has to be done before the process is ended.
  Future<void> sessionEnds();
}

/// A line of a menu, with a number no other line had. Two are equal when a person sees no difference.
@immutable
final class TrayLine {
  const TrayLine({
    required this.id,
    required this.label,
    required this.divider,
    required this.checked,
    required this.enabled,
    required this.children,
  });

  final int id;
  final String label;
  final bool divider, enabled;
  final bool? checked;
  final List<TrayLine>? children;

  @override
  bool operator ==(Object other) =>
      other is TrayLine &&
      other.id == id &&
      other.label == label &&
      other.divider == divider &&
      other.enabled == enabled &&
      other.checked == checked &&
      listEquals(other.children, children);

  @override
  int get hashCode => Object.hash(id, label);
}

/// A square picture: [size] pixels a side, red, green, blue and opacity for each, the colours not multiplied by it.
typedef TrayPicture = ({int size, Uint8List pixels});

/// [look]'s picture in each of [sizes].
Future<List<TrayPicture>> paintTray(
  TrayLook look,
  Iterable<int> sizes,
  ui.Brightness bar,
) => Future.wait([
  for (final size in sizes)
    () async {
      final recorder = ui.PictureRecorder();
      final square = ui.Size.square(size.toDouble());
      look.paint(ui.Canvas(recorder, ui.Offset.zero & square), square, bar);
      final picture = recorder.endRecording();
      final image = await picture.toImage(size, size);
      picture.dispose();
      final data = await image.toByteData(
        format: ui.ImageByteFormat.rawStraightRgba,
      );
      image.dispose();
      return (size: size, pixels: data!.buffer.asUint8List());
    }(),
]);

/// Paints one look after another, and gives [show] the newest that is ready: an older one never comes after it.
final class TrayPainter {
  TrayPainter(this.show);

  final void Function(TrayLook look, List<TrayPicture> pictures) show;
  int _asked = 0, _shown = 0;

  Future<void> paint(
    TrayLook look,
    Iterable<int> sizes,
    ui.Brightness bar,
  ) async {
    final asked = ++_asked;
    final List<TrayPicture> pictures;
    try {
      pictures = await paintTray(look, sizes, bar);
    } catch (error, stack) {
      FlutterError.reportError(
        FlutterErrorDetails(
          exception: error,
          stack: stack,
          library: 'caney',
          context: ErrorDescription('while painting the tray icon'),
        ),
      );
      return;
    }
    if (asked < _shown) return;
    _shown = asked;
    show(look, pictures);
  }
}
