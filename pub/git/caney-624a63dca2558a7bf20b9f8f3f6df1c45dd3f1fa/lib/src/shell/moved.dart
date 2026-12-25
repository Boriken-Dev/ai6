import 'package:flutter/rendering.dart';
import 'package:material_ui/material_ui.dart';

/// [child] under a `GlobalKey` that takes it from one place in the frame to another.
///
/// A render object moved to a place that is not read out keeps what the semantics tree knew of its old
/// parent, and the next scroll or layout under it fails an assertion while a screen reader is on.
/// What it knew is forgotten here as it is attached at the new place.
class Moved extends SingleChildRenderObjectWidget {
  const Moved({super.key, required super.child});

  @override
  RenderObject createRenderObject(BuildContext context) => _RenderMoved();
}

class _RenderMoved extends RenderProxyBox {
  @override
  void attach(PipelineOwner owner) {
    super.attach(owner);
    clearSemantics();
  }
}
