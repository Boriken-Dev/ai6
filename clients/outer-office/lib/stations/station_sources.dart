import 'package:material_ui/material_ui.dart';

import '../held/held_briefs_page.dart' show revealInvisible;
import '../main.dart';
import '../shell/oo_freshness.dart';
import '../shell/operation_names.dart';
import '../theme/oo_theme.dart';

/// A poll's state as the gateway names it, in words: one this app does not know is shown as it
/// came.
String _stateWords(String state) => revealInvisible(state.replaceAll('_', ' '));

/// How many Sources a Station polls and how they stand, in one line: `Source polls: 3 ok, 1
/// failed`.
String sourcePollsLine(List<SourcePoll> polls) {
  final counts = <String, int>{};
  for (final poll in polls) {
    counts.update(poll.state, (count) => count + 1, ifAbsent: () => 1);
  }
  final stood = [
    for (final MapEntry(:key, :value) in counts.entries)
      '$value ${_stateWords(key)}',
  ];
  return 'Source polls: ${stood.join(', ')}';
}

/// How the polls of each Source go: how the last one ended, and when one last began, finished
/// and succeeded, so one that hangs is told from one that fails.
class StationSources extends StatelessWidget {
  const StationSources({required this.station, super.key});

  final StationSummary station;

  @override
  Widget build(BuildContext context) => Column(
    crossAxisAlignment: CrossAxisAlignment.start,
    children: [
      const SizedBox(height: 14),
      Text('SOURCE POLLS', style: ooSectionLabel(context)),
      for (final poll in station.sourcePolls) _SourceRow(poll),
    ],
  );
}

class _SourceRow extends StatelessWidget {
  const _SourceRow(this.poll);

  final SourcePoll poll;

  @override
  Widget build(BuildContext context) {
    final tokens = OoTokens.of(context);
    final text = Theme.of(context).textTheme;
    final muted = text.bodySmall?.copyWith(color: tokens.muted);
    final (icon, color) = switch (poll.state) {
      'ok' => (Icons.check_circle, tokens.success),
      'failed' => (Icons.warning_amber, tokens.warning),
      'running' => (Icons.sync, tokens.accent),
      _ => (Icons.schedule, tokens.muted),
    };
    return Padding(
      key: ValueKey('source-poll-${poll.operationId}/${poll.source}'),
      padding: const EdgeInsets.only(top: 8),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Row(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Icon(icon, size: 16, color: color),
              const SizedBox(width: 6),
              Expanded(
                child: Text(
                  '${OperationNames.of(poll.operationId)} › '
                  '${revealInvisible(poll.source)}: ${_stateWords(poll.state)}',
                  style: text.labelLarge,
                ),
              ),
            ],
          ),
          if (poll.failed case final failed?)
            Text(
              // While a poll runs, the failure is the one before it.
              '${poll.state == 'running' ? 'The last one failed' : 'Failed'} at '
              '${revealInvisible(failed.step)}'
              '${switch (failed.error) {
                final error? => ': ${localTimes(revealInvisible(error))}',
                null => '',
              }}',
              style: text.bodySmall?.copyWith(color: tokens.warning),
            ),
          Wrap(
            spacing: 14,
            children: [
              _when('Began', poll.lastStarted, muted),
              _when('Finished', poll.lastCompleted, muted),
              _when('Succeeded', poll.lastOk, muted),
              if (poll.deferredUntil case final until?)
                OoTime(until, prefix: 'Held back by its tracker, next '),
              if (poll.cursorUpdated case final moved?)
                OoTime(moved, prefix: 'Cursor moved '),
            ],
          ),
        ],
      ),
    );
  }

  Widget _when(String what, double? at, TextStyle? style) => at == null
      ? Text('$what never', style: style)
      : OoTime(at, prefix: '$what ');
}
