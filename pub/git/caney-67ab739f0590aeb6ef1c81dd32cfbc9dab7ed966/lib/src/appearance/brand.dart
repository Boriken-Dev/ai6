import 'package:caney_core/caney_core.dart';
import 'package:flutter/widgets.dart';

import '../sign_in/model.dart' show SignInBrand;

/// What caney's widgets make of a brand.
extension BrandWidgets on AppBrand {
  /// The sign-in screen's brand. Its mark is an `ImageProvider`, or a widget drawn as the wordmark; its accent is the
  /// look's, which a branded look has moved until it reads.
  SignInBrand signIn() => switch (mark) {
    null => SignInBrand(name: name),
    final ImageProvider<Object> image => SignInBrand(name: name, mark: image),
    final Widget widget => SignInBrand(name: name, wordmark: widget),
    _ => throw ArgumentError.value(
      mark,
      'mark',
      'not an ImageProvider or a Widget',
    ),
  };
}
