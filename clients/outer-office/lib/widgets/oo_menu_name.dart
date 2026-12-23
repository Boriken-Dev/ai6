import 'package:flutter/foundation.dart' show kIsWeb;
import 'package:material_ui/material_ui.dart';

/// Names a `DropdownMenu` that opens on a tap (`requestFocusOnTap: false`) for a screen reader.
///
/// In the browser such a menu is a button whose text field Flutter leaves out of the semantics, so
/// the button the screen reader finds has no name of its own: this gives it [label] and the
/// chosen [value]. Elsewhere the field names itself, and [child] is returned as it is.
class OoMenuName extends StatelessWidget {
  const OoMenuName({
    required this.label,
    required this.value,
    required this.child,
    super.key,
  });

  final String label;

  /// What is chosen now, in words.
  final String value;
  final Widget child;

  @override
  Widget build(BuildContext context) =>
      kIsWeb ? Semantics(label: label, value: value, child: child) : child;
}
