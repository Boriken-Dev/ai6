import 'package:flutter/widgets.dart';

import 'limits.dart';

/// The `<img>` element of a browser; never built elsewhere.
Widget buildWebPictureElement({
  required String address,
  required Size box,
  required BoxFit fit,
  required AlignmentGeometry alignment,
  required bool matchTextDirection,
  required PictureLimits limits,
  required VoidCallback onLoaded,
  required ValueChanged<PictureFailure> onFailed,
}) => const SizedBox.shrink();
