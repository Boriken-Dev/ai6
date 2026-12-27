import 'package:flutter/foundation.dart';

import 'picture.dart';
import 'stage.dart';
import 'stage_select.dart';
import 'widget_stage.dart';

/// Keeps one player's picture and decides where it shows: held by the app as long as the player, one per player.
///
/// A [TexturePicture] shows in every surface that asks, in every window. An [ElementPicture] and a [WidgetPicture] are in one place
/// at a time: the newest surface of this host that is in the tree with its tickers on shows it, and an older one shows its
/// placeholder until the newer goes. With no surface the element waits in the page, not shown, and plays on; a widget stays, not
/// shown, in the hidden surface that had it last, and is let go with that surface.
///
/// [resume] is called after a move that made the browser load the element again from the start ([PictureMove.restarts]), with where
/// it was and whether it played, once the element has its metadata again or failed to load; the app seeks, plays, or gives it a new
/// address. Without it the host seeks to the place and plays when it was playing.
final class PictureHost {
  /// A host of [picture].
  PictureHost(this.picture, {PictureResume? resume}) {
    final picture = this.picture;
    final stage = switch (picture) {
      ElementPicture(:final element) =>
        debugElementStage?.call(element, resume) ??
            platformElementStage(element, resume),
      WidgetPicture() => WidgetStage(picture),
      TexturePicture() => null,
    };
    if (stage != null) _state.seats = PictureSeats(stage);
  }

  /// What this host shows.
  final PlayerPicture picture;

  final _state = HostState();

  static final ValueListenable<PictureMove> _continuous = ValueNotifier(
    PictureMove.continuous,
  );

  /// What showing the picture in another window does now: [PictureMove.restarts] for an element the browser must load again there
  /// (one it cannot capture, in Chrome and Edge), [PictureMove.continuous] for the rest. It changes with the element's source.
  ValueListenable<PictureMove> get move =>
      _state.seats?.stage.move ?? _continuous;

  /// Lets the picture go: every surface shows its placeholder, a widget leaves the tree, and an element leaves caney's nodes with
  /// the inline styles it had back, in the place it was in before when it had one. Twice does nothing.
  void dispose() {
    if (_state.alive.value == false) return;
    _state.seats?.dispose();
    _state.alive.value = false;
  }
}

/// What a surface reads of its host.
final class HostState {
  /// The seats of a widget, or of an element shown on this platform; null for a texture, and for an element off the web.
  PictureSeats? seats;

  /// False once the host is disposed.
  final alive = ValueNotifier(true);
}

/// The state of [host], for its surfaces.
HostState hostState(PictureHost host) => host._state;
