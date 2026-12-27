import 'package:flutter/foundation.dart';
import 'package:flutter/scheduler.dart';
import 'package:flutter/widgets.dart';

import 'picture.dart';
import 'stage.dart';

/// Builds a [WidgetPicture]'s widget in one surface at a time, moved from one to the next by a `GlobalKey`.
///
/// A `GlobalKey` keeps a `State` only when the old place gives it up in the frame the new one takes it, so a surface that takes
/// the widget from another waits for the frame to end and both are built again in the next. From a surface that has left the tree
/// it is taken at once: Flutter keeps what was in it until the frame ends.
final class WidgetStage implements PictureStage {
  WidgetStage(this._picture);

  final WidgetPicture _picture;
  final _key = GlobalKey(debugLabel: 'caney widget picture');

  /// The seat shown now.
  PictureSeat? _shown;

  /// The seat whose surface builds the widget: the shown one, or the last shown while none counts, so its `State` is kept.
  PictureSeat? _holder;
  bool _disposed = false;

  @override
  final ValueListenable<PictureMove> move = ValueNotifier(
    PictureMove.continuous,
  );

  /// Whether the surface of [seat] builds the widget, asked as it builds: the shown seat takes a widget that nobody has, or
  /// that is in a surface out of the tree.
  bool holds(PictureSeat seat) {
    if (_shown == seat && !(_holder?.inTree ?? false)) _holder = seat;
    return _holder == seat;
  }

  @override
  void showIn(PictureSeat? seat) {
    _shown = seat;
    _settleBetweenFrames();
  }

  // The widget goes where its surface goes.
  @override
  void park(PictureSeat seat) {}

  @override
  void leave(PictureSeat seat) {
    if (_shown == seat) _shown = null;
    if (_holder == seat) _holder = null;
  }

  /// Both surfaces must be told outside a build, or one is built a frame before the other.
  void _settleBetweenFrames() {
    if (SchedulerBinding.instance.schedulerPhase ==
        SchedulerPhase.persistentCallbacks) {
      SchedulerBinding.instance.addPostFrameCallback((_) => _settle());
    } else {
      _settle();
    }
  }

  void _settle() {
    final next = _shown;
    if (_disposed || next == null || next == _holder) return;
    final before = _holder;
    _holder = next;
    before?.changed.value++;
    next.changed.value++;
  }

  /// What the surface of [seat] draws while it holds the widget.
  Widget build(
    PictureSeat seat, {
    required BoxFit fit,
    required bool takesPointer,
    required Widget placeholder,
  }) => ValueListenableBuilder(
    valueListenable: _picture.size,
    builder: (context, size, _) {
      final hidden = _shown == null;
      final sized = size != null && !size.isEmpty;
      return Stack(
        fit: StackFit.expand,
        children: [
          Offstage(
            offstage: hidden,
            child: ClipRect(
              child: CustomSingleChildLayout(
                delegate: _Fitted(fit, sized ? size : null),
                // As a texture: without the pointer, the picture itself is what a detector around the surface hits.
                child: AbsorbPointer(
                  absorbing: !takesPointer,
                  // Offstage leaves the focus where it is, and the keys with it.
                  child: ExcludeFocus(
                    excluding: hidden || !takesPointer,
                    child: KeyedSubtree(key: _key, child: _picture.widget),
                  ),
                ),
              ),
            ),
          ),
          if (hidden || !sized) placeholder,
        ],
      );
    },
  );

  @override
  void dispose() {
    _disposed = true;
    _shown = null;
    _holder = null;
  }
}

/// Lays the child out at the size a picture of [size] is drawn at in [fit], centred, so it is never drawn scaled: a native view
/// then has that size, which is larger than the box where the fit cuts it. With no size the child fills the box.
final class _Fitted extends SingleChildLayoutDelegate {
  const _Fitted(this.fit, this.size);

  final BoxFit fit;
  final Size? size;

  @override
  BoxConstraints getConstraintsForChild(BoxConstraints constraints) {
    final box = constraints.biggest;
    final size = this.size;
    if (size == null) return BoxConstraints.tight(box);
    final fitted = applyBoxFit(fit, size, box);
    if (fitted.source.isEmpty) return BoxConstraints.tight(Size.zero);
    return BoxConstraints.tight(
      Size(
        size.width * fitted.destination.width / fitted.source.width,
        size.height * fitted.destination.height / fitted.source.height,
      ),
    );
  }

  @override
  Offset getPositionForChild(Size size, Size childSize) => Offset(
    (size.width - childSize.width) / 2,
    (size.height - childSize.height) / 2,
  );

  @override
  bool shouldRelayout(_Fitted old) => old.fit != fit || old.size != size;
}
