import 'package:flutter/rendering.dart';
import 'package:flutter/widgets.dart';

import 'notices.dart';

final _rooms = Expando<_NoticeRoom>();

/// The height the card of [notices] takes where it is drawn, 0 while there is none: what floats over the bottom
/// of a page goes up by it.
ValueNotifier<double> noticeRoom(ShellNotices notices) =>
    _rooms[notices] ??= _NoticeRoom();

class _NoticeRoom extends ValueNotifier<double> {
  _NoticeRoom() : super(0);

  /// The card measured last: a view that takes another's place may come before the other goes.
  Object? owner;
}

/// Says the height of [child] to [noticeRoom].
class NoticeMeasure extends SingleChildRenderObjectWidget {
  const NoticeMeasure({super.key, required this.notices, required super.child});

  final ShellNotices notices;

  @override
  RenderObject createRenderObject(BuildContext context) =>
      _RenderMeasure(noticeRoom(notices) as _NoticeRoom);

  @override
  void updateRenderObject(BuildContext context, RenderObject renderObject) =>
      (renderObject as _RenderMeasure).room =
          noticeRoom(notices) as _NoticeRoom;
}

class _RenderMeasure extends RenderProxyBox {
  _RenderMeasure(this._room);

  _NoticeRoom _room;

  set room(_NoticeRoom value) {
    if (value == _room) return;
    _tell(_room, 0);
    _room = value;
    markNeedsLayout();
  }

  // After the frame: a listener is not built again during a layout.
  void _tell(_NoticeRoom room, double height) {
    if (height > 0) room.owner = this;
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (room.owner == this) room.value = height;
    });
  }

  @override
  void performLayout() {
    super.performLayout();
    _tell(_room, size.height);
  }

  @override
  void detach() {
    _tell(_room, 0);
    // A notice gone by a tap builds no other frame of its own.
    WidgetsBinding.instance.scheduleFrame();
    super.detach();
  }
}
