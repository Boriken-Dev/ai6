import 'package:material_ui/material_ui.dart';

import '../forms/form_tools.dart';
import '../theme/oo_code.dart';

import 'package:caney/shell.dart' show SegmentOption, SegmentedChoice;

import '../widgets/in_one_piece.dart';
import 'record_text.dart';

/// What a save would change in the record, key by key against the record as stored, or the
/// record as the configuration files would hold it.
class ChangesPanel extends StatefulWidget {
  const ChangesPanel({
    required this.changes,
    required this.configuration,
    this.leftOut = const [],
    super.key,
  });

  final List<RecordChange> changes;

  /// The record as configuration text in a format; asked only while the raw view is open.
  final String Function(RecordTextFormat format) configuration;

  /// What the configuration text leaves out (the secrets), named under it.
  final List<String> leftOut;

  @override
  State<ChangesPanel> createState() => _ChangesPanelState();
}

class _ChangesPanelState extends State<ChangesPanel> {
  bool _raw = false;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final mono = theme.textTheme.bodySmall?.merge(ooCode);
    final count = widget.changes.length;
    return Padding(
      padding: const EdgeInsets.only(top: 12),
      child: ExpansionTile(
        key: const Key('record-changes'),
        tilePadding: EdgeInsets.zero,
        title: Text(count == 0 ? 'No changes yet' : 'Review changes ($count)'),
        childrenPadding: const EdgeInsets.only(bottom: 8),
        expandedCrossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Align(
            alignment: Alignment.centerLeft,
            child: InOnePiece(
              child: SegmentedChoice<bool>(
                key: const Key('record-changes-view'),
                label: 'Show the review as',
                compact: true,
                options: const [
                  SegmentOption(value: false, label: 'Changes'),
                  SegmentOption(value: true, label: 'As configuration'),
                ],
                selected: _raw,
                onChanged: (raw) => setState(() => _raw = raw),
              ),
            ),
          ),
          const SizedBox(height: 8),
          if (_raw)
            RecordTextView(
              text: widget.configuration,
              style: mono,
              leftOut: widget.leftOut,
            )
          else if (count == 0)
            Text('Nothing differs from the stored record.', style: mono)
          else
            for (final change in widget.changes)
              Text(
                change.line,
                key: Key('record-change-${change.path}'),
                style: mono?.copyWith(
                  color: switch (change.kind) {
                    ChangeKind.added => theme.colorScheme.primary,
                    ChangeKind.removed => theme.colorScheme.error,
                    ChangeKind.changed => null,
                  },
                ),
              ),
        ],
      ),
    );
  }
}
