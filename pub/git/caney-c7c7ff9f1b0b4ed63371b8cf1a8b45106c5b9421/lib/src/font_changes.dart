import 'package:flutter/widgets.dart';

/// For a state that keeps a measure of text: a font that comes later, as a page's monospace face may, changes it. The
/// framework lays its own text out again, not what was measured beside it.
mixin FontChanges<T extends StatefulWidget> on State<T> {
  @override
  void initState() {
    super.initState();
    PaintingBinding.instance.systemFonts.addListener(_changed);
  }

  @override
  void dispose() {
    PaintingBinding.instance.systemFonts.removeListener(_changed);
    super.dispose();
  }

  void _changed() => setState(forgetMeasures);

  /// Drops what was measured; a build follows.
  void forgetMeasures();
}
