import 'package:flutter/rendering.dart';
import 'package:flutter/scheduler.dart';
import 'package:material_ui/material_ui.dart';

/// [row] on one line where it fits the width it is given, [otherwise] where it does not.
///
/// The row is measured by a second copy that is not drawn, focused or read, so its widgets
/// hold no `GlobalKey` and no `FocusNode` of their own. The first frame draws [otherwise].
class OoOneRowOr extends StatefulWidget {
  const OoOneRowOr({
    required this.row,
    required this.otherwise,
    this.spacing = 8,
    super.key,
  });

  final List<Widget> row;
  final Widget otherwise;
  final double spacing;

  @override
  State<OoOneRowOr> createState() => _OoOneRowOrState();
}

class _OoOneRowOrState extends State<OoOneRowOr> {
  bool _fits = false;

  void _measured(bool fits) {
    if (mounted && fits != _fits) setState(() => _fits = fits);
  }

  @override
  Widget build(BuildContext context) {
    final line = Row(
      mainAxisSize: MainAxisSize.min,
      spacing: widget.spacing,
      children: widget.row,
    );
    return Column(
      mainAxisSize: MainAxisSize.min,
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Offstage(
          child: ExcludeFocus(
            child: _Probe(onMeasured: _measured, child: line),
          ),
        ),
        _fits ? line : widget.otherwise,
      ],
    );
  }
}

class _Probe extends SingleChildRenderObjectWidget {
  const _Probe({required this.onMeasured, required super.child});

  final ValueChanged<bool> onMeasured;

  @override
  RenderObject createRenderObject(BuildContext context) =>
      _RenderProbe(onMeasured);

  @override
  void updateRenderObject(BuildContext context, _RenderProbe renderObject) =>
      renderObject.onMeasured = onMeasured;
}

/// Lays its child out with no limit and tells, after the frame, whether that fits the width.
class _RenderProbe extends RenderProxyBox {
  _RenderProbe(this.onMeasured);

  ValueChanged<bool> onMeasured;
  bool? _last;

  @override
  void performLayout() {
    child!.layout(const BoxConstraints(), parentUsesSize: true);
    size = constraints.constrain(child!.size);
    final fits = child!.size.width <= constraints.maxWidth;
    if (fits == _last) return;
    _last = fits;
    SchedulerBinding.instance.addPostFrameCallback((_) => onMeasured(fits));
  }
}
