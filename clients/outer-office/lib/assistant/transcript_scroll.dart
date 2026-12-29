import 'dart:ui' show clampDouble;

import 'package:coqui_acp_chat_ui/coqui_acp_chat_ui.dart'
    show ChatTranscriptState;
import 'package:flutter/rendering.dart' show RenderSliverMultiBoxAdaptor;
import 'package:material_ui/material_ui.dart';

/// Keeps a chat's transcript where it is read while its size changes: at its end for who was at
/// its end, and for who reads further up at the same place of the same entry, though the
/// entries wrap anew. The `ChatTranscript` that [builder] makes takes the controller.
class SteadyTranscript extends StatefulWidget {
  const SteadyTranscript({
    required this.transcript,
    required this.builder,
    super.key,
  });

  final GlobalKey<ChatTranscriptState> transcript;
  final Widget Function(ScrollController scroll) builder;

  @override
  State<SteadyTranscript> createState() => _SteadyTranscriptState();
}

/// Where the top of the view is: [into] the entry at [index], as a share of its height, or in
/// pixels where it is above the entry's start.
typedef _Place = ({int index, double into});

class _SteadyTranscriptState extends State<SteadyTranscript> {
  final _scroll = _TranscriptScrollController();
  double? _width;

  /// The place to bring back after the frame that wraps the entries anew.
  _Place? _place;

  @override
  void dispose() {
    _scroll.dispose();
    super.dispose();
  }

  bool get _following => widget.transcript.currentState?.following ?? true;

  RenderSliverMultiBoxAdaptor? _list() {
    if (!_scroll.hasClients) return null;
    RenderSliverMultiBoxAdaptor? found;
    void visit(RenderObject object) {
      if (found != null) return;
      if (object is RenderSliverMultiBoxAdaptor) {
        found = object;
      } else {
        object.visitChildren(visit);
      }
    }

    final root = _scroll.position.context.storageContext.findRenderObject();
    if (root != null) visit(root);
    return found;
  }

  static double _start(RenderSliverMultiBoxAdaptor list, RenderBox entry) =>
      list.constraints.precedingScrollExtent + list.childScrollOffset(entry)!;

  /// Called before the entries are laid out at a new width, so their places are the old ones.
  void _hold() {
    if (_following || _place != null) return;
    final list = _list();
    if (list == null) return;
    final top = _scroll.position.pixels;
    for (var e = list.firstChild; e != null; e = list.childAfter(e)) {
      final start = _start(list, e);
      final height = e.size.height;
      if (height <= 0 || start + height <= top) continue;
      _place = (
        index: list.indexOf(e),
        into: top < start ? top - start : (top - start) / height,
      );
      // An entry the wrapping pushed far off is not built yet, and is walked to.
      _restore(tries: 20);
      return;
    }
  }

  void _restore({required int tries}) {
    WidgetsBinding.instance.addPostFrameCallback((_) {
      final place = _place;
      final list = mounted && !_following ? _list() : null;
      if (place == null || list == null || list.firstChild == null) {
        _place = null;
        return;
      }
      var entry = list.firstChild!;
      while (list.indexOf(entry) < place.index) {
        final next = list.childAfter(entry);
        if (next == null) break;
        entry = next;
      }
      final found = list.indexOf(entry) == place.index;
      final into = place.into < 0 ? place.into : place.into * entry.size.height;
      final position = _scroll.position;
      final to = clampDouble(
        _start(list, entry) + (found ? into : 0),
        position.minScrollExtent,
        position.maxScrollExtent,
      );
      final moves = (to - position.pixels).abs() > 0.5;
      if (moves) position.jumpTo(to);
      if (found || !moves || tries == 0) {
        _place = null;
      } else {
        _restore(tries: tries - 1);
      }
    });
    WidgetsBinding.instance.scheduleFrame();
  }

  @override
  Widget build(BuildContext context) {
    // Made here, so a change of size alone does not build the transcript again.
    final transcript = widget.builder(_scroll);
    return LayoutBuilder(
      builder: (context, constraints) {
        if (_width != null && _width != constraints.maxWidth) _hold();
        _width = constraints.maxWidth;
        return transcript;
      },
    );
  }
}

/// A list nobody is scrolling is put back within its length as it is laid out. The length of a
/// long list is an estimate that shrinks as its end is built, as after a window is resized.
/// Left to spring back, the view moves backwards, which `ChatTranscript` takes for the person
/// scrolling up, and it stops following its end.
class _TranscriptScrollController extends ScrollController {
  @override
  ScrollPosition createScrollPosition(
    ScrollPhysics physics,
    ScrollContext context,
    ScrollPosition? oldPosition,
  ) => super.createScrollPosition(
    _HeldInLength(parent: physics),
    context,
    oldPosition,
  );
}

class _HeldInLength extends ScrollPhysics {
  const _HeldInLength({super.parent});

  @override
  _HeldInLength applyTo(ScrollPhysics? ancestor) =>
      _HeldInLength(parent: buildParent(ancestor));

  @override
  double adjustPositionForNewDimensions({
    required ScrollMetrics oldPosition,
    required ScrollMetrics newPosition,
    required bool isScrolling,
    required double velocity,
  }) {
    final adjusted = super.adjustPositionForNewDimensions(
      oldPosition: oldPosition,
      newPosition: newPosition,
      isScrolling: isScrolling,
      velocity: velocity,
    );
    if (isScrolling) return adjusted;
    return clampDouble(
      adjusted,
      newPosition.minScrollExtent,
      newPosition.maxScrollExtent,
    );
  }
}
