import 'dart:async';

import 'package:material_ui/material_ui.dart';

import '../theme/oo_tokens.dart';
import 'oo_copy.dart';

/// One row of what is known of a thing: what it is about, and what it says, under a rule.
class OoFact extends StatelessWidget {
  const OoFact(
    this.name,
    String this.value, {
    this.exact,
    this.copyable = false,
    super.key,
  }) : child = null;

  /// A row whose value is more than a text, such as chips.
  const OoFact.of(this.name, Widget this.child, {super.key})
    : value = null,
      exact = null,
      copyable = false;

  final String name;
  final String? value;
  final Widget? child;

  /// The whole date and time behind [value], where it names one.
  final String? exact;

  /// Whether a button beside the value copies it.
  final bool copyable;

  @override
  Widget build(BuildContext context) {
    final value = this.value;
    final said = child ?? Text(value!);
    final row = Padding(
      padding: const EdgeInsets.symmetric(vertical: 8),
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          SizedBox(
            width: 144,
            child: Text(
              name,
              style: TextStyle(color: OoTokens.of(context).muted),
            ),
          ),
          Expanded(
            child: exact == null ? said : Tooltip(message: exact, child: said),
          ),
        ],
      ),
    );
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        const Divider(height: 1),
        if (child != null)
          row
        else if (!copyable)
          MergeSemantics(child: row)
        else
          Row(
            children: [
              Expanded(child: MergeSemantics(child: row)),
              IconButton(
                key: ValueKey('copy-$name'),
                tooltip: 'Copy: $name',
                icon: const Icon(Icons.copy, size: 16),
                visualDensity: VisualDensity.compact,
                onPressed: () => unawaited(
                  copyToClipboard(
                    context,
                    value!,
                    done: 'Copied $value',
                    what: name,
                    textInNotice: true,
                  ),
                ),
              ),
            ],
          ),
      ],
    );
  }
}
