import 'package:material_ui/material_ui.dart';

import '../theme/oo_tokens.dart';
import 'assistant_controller.dart';

/// What the chat draws for one place in a conversation: an entry, or the tools one turn used
/// folded into a single row.
sealed class TurnItem {
  const TurnItem();
}

/// An entry drawn as it is.
class EntryItem extends TurnItem {
  const EntryItem(this.entry);

  final AssistantEntry entry;
}

/// One read of a source by one of her tools, as the gateway tagged it.
class SourceRead {
  const SourceRead({
    required this.source,
    required this.scope,
    required this.ok,
    required this.at,
    this.reason,
  });

  /// The entry of a `tools` row the gateway tagged, or null for a row that only names tools.
  static SourceRead? of(AssistantEntry entry) {
    final data = entry.data;
    if (entry.role != 'tools' || data == null) return null;
    final source = data['source'];
    final ok = data['ok'];
    if (source is! String || ok is! bool) return null;
    return SourceRead(
      source: source,
      scope: {
        for (final MapEntry(:key, :value)
            in ((data['scope'] as Map?) ?? const {}).entries)
          '$key': '$value',
      },
      ok: ok,
      at: entry.at,
      reason: data['reason'] as String?,
    );
  }

  final String source;

  /// The identifiers the call named; none means every Operation the person may read.
  final Map<String, String> scope;

  /// Whether the read answered.
  final bool ok;

  /// Unix seconds.
  final double at;
  final String? reason;

  /// What the read covered, as the person reads it.
  String get scopeText => scope.isEmpty
      ? 'all accessible Operations'
      : scope.entries
            .map((e) => '${e.key.replaceAll('_', ' ')} ${e.value}')
            .join(', ');
}

/// The tools one turn used, in one row. [live] while the turn is still being answered.
///
/// A chat turn carries [reads]: only those that answered are sources checked, and the rest are
/// coverage gaps. A row built from [tools] alone counts every call as a tool used, for a view
/// that has no gateway to tag them.
class SourcesItem extends TurnItem {
  const SourcesItem(this.tools, {required this.live}) : reads = null;

  const SourcesItem.reads(List<SourceRead> this.reads, {required this.live})
    : tools = const [];

  /// The tool names, one per call, in the order they were called.
  final List<String> tools;
  final List<SourceRead>? reads;
  final bool live;

  /// The reads that answered.
  List<SourceRead> get checked => [
    for (final read in reads ?? const <SourceRead>[])
      if (read.ok) read,
  ];

  /// The attempts that failed or were refused.
  List<SourceRead> get gaps => [
    for (final read in reads ?? const <SourceRead>[])
      if (!read.ok) read,
  ];

  /// What the row counts.
  int get count => reads == null ? tools.length : checked.length;

  /// Its heading. Only a read is a source: a call known by its tool's name may have failed or
  /// have looked at nothing.
  String get title => switch ((reads == null, live)) {
    (false, true) => 'Checking sources… ($count)',
    (false, false) => 'Sources checked ($count)',
    (true, true) => 'Using tools… ($count)',
    (true, false) => 'Tools used ($count)',
  };
}

/// Lays [entries] out for reading, oldest first: a turn runs from one message of the person to
/// the next, and the tools it called are one row. A finished turn puts that row after what
/// she said, so the answer leads; a turn still being answered keeps it where the first call
/// was, so progress shows where it began. Failures, proposals, questions and views stay
/// where they came: only the tool names fold. With [byReads] the row counts the reads the
/// gateway tagged; a row that only names tools is not a source.
List<TurnItem> turnsOf(
  List<AssistantEntry> entries, {
  required bool busy,
  bool byReads = true,
}) {
  final result = <TurnItem>[];
  var start = 0;
  for (var index = 0; index <= entries.length; index++) {
    final atEnd = index == entries.length;
    if (!atEnd && (entries[index].role != 'person' || index == start)) continue;
    _turn(
      entries.sublist(start, index),
      live: busy && atEnd,
      byReads: byReads,
      into: result,
    );
    start = index;
  }
  return result;
}

void _turn(
  List<AssistantEntry> turn, {
  required bool live,
  required bool byReads,
  required List<TurnItem> into,
}) {
  final SourcesItem? sources;
  if (byReads) {
    final reads = [for (final entry in turn) ?SourceRead.of(entry)];
    sources = reads.isEmpty ? null : SourcesItem.reads(reads, live: live);
  } else {
    final tools = [
      for (final entry in turn)
        if (entry.role == 'tools') ...entry.text.split(', '),
    ];
    sources = tools.isEmpty ? null : SourcesItem(tools, live: live);
  }
  if (sources == null) {
    into.addAll(
      turn
          .where((entry) => !byReads || entry.role != 'tools')
          .map(EntryItem.new),
    );
    return;
  }
  var placed = false;
  for (final entry in turn) {
    if (entry.role != 'tools') {
      into.add(EntryItem(entry));
    } else if (live && !placed && (!byReads || SourceRead.of(entry) != null)) {
      into.add(sources);
      placed = true;
    }
  }
  if (!live) into.add(sources);
}

/// The name of a tool as the person reads it: `mcp__moneypenny__held_briefs` is "held briefs".
String toolLabel(String tool) => tool.split('__').last.replaceAll('_', ' ');

/// When a read happened, `HH:MM:SS UTC`.
String checkedTime(double at) {
  final time = DateTime.fromMillisecondsSinceEpoch(
    (at * 1000).round(),
    isUtc: true,
  );
  String two(int n) => n.toString().padLeft(2, '0');
  return '${two(time.hour)}:${two(time.minute)}:${two(time.second)} UTC';
}

/// One collapsed row for the tools a turn used. A chat's row says how many sources were checked
/// and opens to them, each with what it covered and when, and lists the attempts that failed as
/// coverage gaps. A row of tool names alone counts the calls and lists each name with its own.
class SourcesChecked extends StatelessWidget {
  const SourcesChecked({required this.item, super.key});

  final SourcesItem item;

  @override
  Widget build(BuildContext context) {
    final tokens = OoTokens.of(context);
    final text = Theme.of(context).textTheme;
    final calls = item.count;
    final gaps = item.gaps;
    final muted = text.bodySmall?.copyWith(color: tokens.muted);
    final Widget detail;
    if (item.reads == null) {
      final counts = <String, int>{};
      for (final tool in item.tools) {
        counts.update(toolLabel(tool), (count) => count + 1, ifAbsent: () => 1);
      }
      detail = Wrap(
        spacing: 6,
        runSpacing: 4,
        children: [
          for (final MapEntry(:key, :value) in counts.entries)
            Chip(
              visualDensity: VisualDensity.compact,
              avatar: const Icon(Icons.build_outlined, size: 14),
              label: Text(value == 1 ? key : '$key ×$value'),
            ),
        ],
      );
    } else {
      detail = Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          for (final read in item.checked)
            Text(
              '${toolLabel(read.source)} · ${read.scopeText} · ${checkedTime(read.at)}',
              style: muted,
            ),
          if (gaps.isNotEmpty) ...[
            const SizedBox(height: 6),
            Text('Coverage gaps (${gaps.length})', style: text.labelSmall),
            for (final read in gaps)
              Text(
                '${toolLabel(read.source)} · ${read.scopeText} · not read'
                '${read.reason == null ? '' : ': ${read.reason}'}',
                style: muted,
              ),
          ],
        ],
      );
    }
    return Theme(
      data: Theme.of(context).copyWith(dividerColor: Colors.transparent),
      child: ExpansionTile(
        key: ValueKey(item.live ? 'sources-live' : 'sources-checked'),
        dense: true,
        tilePadding: const EdgeInsets.symmetric(horizontal: 8),
        childrenPadding: const EdgeInsets.fromLTRB(8, 0, 8, 8),
        leading: Icon(Icons.fact_check_outlined, size: 18, color: tokens.muted),
        title: Semantics(
          label: switch ((item.reads == null, item.live)) {
            (false, true) =>
              'Checking sources, $calls lookups so far. Expand to list them.',
            (false, false) =>
              'Sources checked, $calls lookups. Expand to list them.',
            (true, true) =>
              'Using tools, $calls calls so far. Expand to list them.',
            (true, false) => 'Tools used, $calls calls. Expand to list them.',
          },
          excludeSemantics: true,
          child: Text(item.title, style: muted),
        ),
        expandedAlignment: Alignment.centerLeft,
        children: [detail],
      ),
    );
  }
}
