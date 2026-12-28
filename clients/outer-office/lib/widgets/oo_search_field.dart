import 'package:material_ui/material_ui.dart';

/// The search field of a list, a table or a form: a magnifier and the text, their middles on
/// one line, with a button that clears it once it holds something.
class OoSearchField extends StatelessWidget {
  const OoSearchField({
    required this.hint,
    this.fieldKey,
    this.controller,
    this.focusNode,
    this.onChanged,
    this.onSubmitted,
    this.onClear,
    this.border,
    super.key,
  });

  final String hint;

  /// The key of the text field itself.
  final Key? fieldKey;
  final TextEditingController? controller;
  final FocusNode? focusNode;
  final ValueChanged<String>? onChanged;
  final ValueChanged<String>? onSubmitted;

  /// What the clear button does; it shows while [controller] holds text, as of the last build.
  final VoidCallback? onClear;

  /// The theme's own (a line under the field) when null.
  final InputBorder? border;

  @override
  Widget build(BuildContext context) => TextField(
    key: fieldKey,
    controller: controller,
    focusNode: focusNode,
    onChanged: onChanged,
    onSubmitted: onSubmitted,
    // A field with a line under it sets its text at the top, while the icon's box, which
    // is taller than a line of text, holds the icon in the middle.
    textAlignVertical: TextAlignVertical.center,
    decoration: InputDecoration(
      isDense: true,
      border: border,
      prefixIcon: const Icon(Icons.search, size: 18),
      hintText: hint,
      suffixIcon: onClear == null || (controller?.text.isEmpty ?? true)
          ? null
          : IconButton(
              tooltip: 'Clear search',
              icon: const Icon(Icons.close, size: 16),
              onPressed: onClear,
            ),
    ),
  );
}
