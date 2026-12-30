import 'dart:async';

import 'package:caney/caney.dart'
    show ListDetail, SegmentOption, SegmentedChoice, SplitPart;
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../main.dart';
import '../routes/oo_filters.dart';
import '../widgets/in_one_piece.dart';
import 'attention_summary.dart';
import 'missions_board.dart' show openRunWindow;
import 'operation_names.dart';
import 'run_detail.dart';
import '../routes/oo_route.dart';
import '../theme/oo_code.dart';
import '../theme/oo_icon.dart';
import '../theme/oo_tokens.dart';
import '../widgets/oo_data_table.dart';
import '../widgets/oo_phone.dart';
import '../widgets/oo_search_field.dart';
import 'oo_empty.dart';
import 'oo_freshness.dart';
import 'oo_link.dart';
import 'oo_shell.dart';
import '../wire/vocabularies.dart';

/// The Runs a Runs [route] selects from the board, in its order: by Operation,
/// Mission and Run unless it sorts, ties kept in that order.
List<RunSummary> routeRuns(MissionBoard board, OoRoute route) {
  final text = route['text']?.toLowerCase();
  bool matches(RunSummary run) =>
      (route['operation_id'] == null ||
          run.operationId == route['operation_id']) &&
      (route['state'] == null || (run.state ?? 'working') == route['state']) &&
      (route['station_id'] == null || run.stationId == route['station_id']) &&
      (route['agent'] == null || run.agent == route['agent']) &&
      (text == null ||
          [
            run.operationId,
            OperationNames.of(run.operationId),
            run.missionId,
            board.handleOf(run.operationId, run.missionId),
            run.runId,
            ?run.stationId,
            ?run.agent,
          ].any((item) => item.toLowerCase().contains(text)));

  int byBoard(RunSummary left, RunSummary right) {
    for (final (a, b) in [
      (left.operationId, right.operationId),
      (left.missionId, right.missionId),
      (left.runId, right.runId),
    ]) {
      final order = a.compareTo(b);
      if (order != 0) return order;
    }
    return 0;
  }

  // The board holds no creation time: a Run's one update time stands in for it.
  final Comparable<Object>? Function(RunSummary)? key = switch (route.sort) {
    'updated' || 'created' => (run) => run.updatedAt ?? 0,
    'state' => (run) => Vocabularies.current.boardStates.order(
      run.state ?? 'working',
    ),
    'operation' => (run) => OperationNames.of(run.operationId),
    'mission' => (run) => run.missionId,
    'run' => (run) => run.runId,
    _ => null,
  };
  final runs = board.runs.where(matches).toList()
    ..sort((left, right) {
      final order = key == null ? 0 : key(left)!.compareTo(key(right)!);
      return order != 0 ? order : byBoard(left, right);
    });
  return route['order'] == 'desc' ? runs.reversed.toList() : runs;
}

/// What a Run is for the list: the gateway's word where it gives one, else where the Run stands.
enum RunGroup {
  needsPerson('Needs a person'),
  worthALook('Worth a look'),
  goingOn('Going on'),
  finished('Finished');

  const RunGroup(this.title);

  /// The heading, which a screen reader reads with the count.
  final String title;
}

/// The list of Runs behind [route]. With no Run named it is [route] itself. With one named, the
/// address's `operation_id` only says where that Run is: the list is as the person last had it,
/// or, when they have had none, what the address's other filters select.
OoRoute runsListRoute(MissionBoard board, OoRoute route) =>
    route['run_id'] == null
    ? route
    : board.runsList ?? route.without('run_id').without('operation_id');

/// The Run [route] holds open, when the board has it.
RunSummary? openRunOf(MissionBoard board, OoRoute route) {
  final id = route['run_id'];
  if (id == null) return null;
  final operationId = route['operation_id'];
  return board.runs
      .where(
        (run) =>
            run.runId == id &&
            (operationId == null || run.operationId == operationId),
      )
      .firstOrNull;
}

/// The group of [run]: needs a person and worth a look are the gateway's rule (`attention`),
/// never the app's; with neither, a Run that ended or is parked is finished and any other goes on.
RunGroup runGroupOf(RunSummary run) => switch (run.attention) {
  Attention.needsPerson => RunGroup.needsPerson,
  Attention.worthALook => RunGroup.worthALook,
  null => switch (run.state ?? 'working') {
    'done' || 'parked' || 'abandoned' => RunGroup.finished,
    _ => RunGroup.goingOn,
  },
};

/// [runs] in their groups, each in the order a person reads it: what waits longest first in the two
/// that ask for a look, the newest first in the others. A group with no Run is left out.
List<(RunGroup, List<RunSummary>)> groupRuns(List<RunSummary> runs) {
  final by = {for (final group in RunGroup.values) group: <RunSummary>[]};
  for (final run in runs) {
    by[runGroupOf(run)]!.add(run);
  }
  int oldest(RunSummary a, RunSummary b) => (a.updatedAt ?? double.infinity)
      .compareTo(b.updatedAt ?? double.infinity);
  int newest(RunSummary a, RunSummary b) =>
      (b.updatedAt ?? 0).compareTo(a.updatedAt ?? 0);
  for (final group in RunGroup.values) {
    by[group]!.sort(switch (group) {
      RunGroup.needsPerson || RunGroup.worthALook => oldest,
      _ => newest,
    });
  }
  return [
    for (final group in RunGroup.values)
      if (by[group]!.isNotEmpty) (group, by[group]!),
  ];
}

/// How many Runs of the finished group show before "Show more".
const _finishedAtFirst = 10;

/// The Runs on the board, in groups by what needs a person, and the open Run beside them from
/// 1040 of the page's width or a page of its own below. A sorted column or a filter on state shows
/// one plain list, as does the person's choice of the table, which keeps today's columns.
///
/// The route's `run_id` is the open Run; Back leaves it, and the list is as it was.
class RunsPage extends StatefulWidget {
  const RunsPage({
    required this.board,
    required this.route,
    required this.onRoute,
    this.desktopWindows = false,
    this.underBar = false,
    super.key,
  });

  final MissionBoard board;
  final OoRoute route;
  final ValueChanged<OoRoute> onRoute;

  /// Whether the app opens a Run in a window of its own, which the Run's menu then offers.
  final bool desktopWindows;

  /// Whether the bar above is the open Run's, as on a phone ([openRunOf]).
  final bool underBar;

  @override
  State<RunsPage> createState() => _RunsPageState();
}

class _RunsPageState extends State<RunsPage> {
  MissionBoard get board => widget.board;
  OoRoute get route => widget.route;

  Future<RunSummary?>? _filedRun;
  bool _full = false;
  int _finishedShown = _finishedAtFirst;

  /// The width of the Run beside the list that somebody dragged it to, kept while the app runs:
  /// opening another Run, a page of its own and back, or another page and back leave it as it was.
  static double? _paneWidth;

  /// Keeps the list as it is while no Run is open, for when one is.
  void _remember() {
    if (route['run_id'] == null) board.runsList = route;
  }

  @override
  void initState() {
    super.initState();
    _remember();
  }

  @override
  void didUpdateWidget(RunsPage oldWidget) {
    super.didUpdateWidget(oldWidget);
    _remember();
    if (oldWidget.board != board ||
        oldWidget.route['run_id'] != route['run_id']) {
      _filedRun = null;
    }
    if (route['run_id'] == null) _full = false;
  }

  /// Opens [run] over the list as it is, or closes the open one.
  void _choose(RunSummary? run) => widget.onRoute(
    run == null
        ? _listRoute
        : _listRoute.without('operation_id').withField('run_id', run.runId),
  );

  void _close() {
    setState(() => _full = false);
    widget.onRoute(_listRoute);
  }

  // The width the page has, not the window's: a docked chat takes part of it.
  @override
  Widget build(BuildContext context) => LayoutBuilder(
    builder: (context, constraints) => _page(constraints.maxWidth),
  );

  /// The route the list's own controls edit: the open Run is not a filter of it.
  OoRoute get _listRoute => runsListRoute(board, route);

  void _listRouted(OoRoute next) {
    final open = route['run_id'];
    if (open == null) return widget.onRoute(next);
    // The address may not change: its `operation_id` is the open Run's, not the list's.
    setState(() => board.runsList = next);
    widget.onRoute(
      next
          .withField('operation_id', route['operation_id'])
          .withField('run_id', open),
    );
  }

  Widget _page(double width) {
    final selectedId = route['run_id'];
    if (board.runs.isEmpty && selectedId == null) {
      if (boardProblem(board, BoardSource.board) case final problem?) {
        return problem;
      }
      if (board.loading) {
        return const Center(child: CircularProgressIndicator());
      }
      return const OoEmptyState(
        icon: OoIconName.runs,
        backdrop: true,
        title: 'No Runs yet',
        body: 'A Run is one run of an Agent on a Mission. They show here once a Mission starts.',
        link: ('Go to Missions', OoRoute(OoPage.missions)),
      );
    }
    final detail = _detail(selectedId);
    if (detail != null && _full) return detail;
    return ListDetail(
      list: _list(width),
      detail: detail,
      onClose: _close,
      sized: SplitPart.second,
      size: _paneWidth ?? 520,
      maxSize: 640,
      onResized: (width) => _paneWidth = width,
      // 640 and 400 are the least of each: from 1040 they stand beside each other.
      listMin: 640,
      detailMin: 399,
      label: 'Resize the Run beside the list',
      detailLabel: 'Run ${selectedId == null ? '' : shortRunId(selectedId)}',
    );
  }

  /// The open Run, or null; one the board does not hold is read from the Registry.
  Widget? _detail(String? selectedId) {
    if (selectedId == null) return null;
    final operationId = route['operation_id'];
    final found = openRunOf(board, route);
    Widget shown(RunSummary run, {bool filed = false}) => RunDetail(
      key: ValueKey(('run', run.runId)),
      filed: filed,
      underBar: widget.underBar && !filed,
      run: run,
      board: board,
      onRoute: widget.onRoute,
      onOpenRun: _choose,
      onClose: _close,
      full: _full,
      onToggleFull: () => setState(() => _full = !_full),
      onOpenWindow: widget.desktopWindows
          ? () => openRunWindow(context, run, board)
          : null,
    );
    if (found != null) return shown(found);
    return FutureBuilder<RunSummary?>(
      key: ValueKey(selectedId),
      future: _filedRun ??= board.findRun(selectedId),
      builder: (context, read) {
        Widget note(Widget child) => Padding(
          padding: const EdgeInsets.all(16),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              IconButton(
                tooltip: 'Back to the Runs',
                onPressed: _close,
                icon: const Icon(Icons.arrow_back),
              ),
              child,
            ],
          ),
        );
        if (read.connectionState != ConnectionState.done) {
          return note(const LinearProgressIndicator());
        }
        if (read.hasError) {
          return note(
            TextButton(
              onPressed: () => setState(() => _filedRun = null),
              child: const Text('Could not read the Run. Try again'),
            ),
          );
        }
        final run = read.data;
        if (run == null ||
            (operationId != null && operationId != run.operationId)) {
          return note(Text('Run $selectedId was not found.'));
        }
        return shown(run, filed: true);
      },
    );
  }

  /// What "Add filter" offers: each field the Runs on the board hold a value of.
  List<OoFilterChoice> get _choices => [
    (
      field: 'state',
      values: {for (final run in board.runs) run.state ?? 'working'}.toList(),
    ),
    (
      field: 'operation_id',
      values: {for (final run in board.runs) run.operationId}.toList(),
    ),
    (
      field: 'station_id',
      values: {for (final run in board.runs) ?run.stationId}.toList(),
    ),
    (
      field: 'agent',
      values: {for (final run in board.runs) ?run.agent}.toList(),
    ),
  ];

  /// The person's choice of groups or table: one control, in the row of the search and the filter.
  Widget _viewChoice() => ValueListenableBuilder<bool>(
    valueListenable: OoTablePreferences.runsAsTable,
    builder: (context, asTable, _) => InOnePiece(
      child: SegmentedChoice<bool>(
        key: const ValueKey('runs-view'),
        label: 'Show Runs as',
        compact: true,
        options: const [
          SegmentOption(value: false, label: 'Groups'),
          SegmentOption(value: true, label: 'Table'),
        ],
        selected: asTable,
        onChanged: (table) =>
            unawaited(OoTablePreferences.chooseRunsView(table: table)),
      ),
    ),
  );

  Widget _list(double pageWidth) => LayoutBuilder(
    builder: (context, box) {
      final width = box.maxWidth;
      final list = _listRoute;
      final runs = routeRuns(board, list);
      final selectedId = route['run_id'];
      final wide = width >= OoBreakpoints.phone;
      return ValueListenableBuilder<bool>(
        valueListenable: OoTablePreferences.runsAsTable,
        builder: (context, asTable, _) {
          final table = asTable && wide;
          // A sort, or a filter on state, is the person's order: one plain list.
          final plain = list.sort != null || list['state'] != null;
          return Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              if (!table)
                _RunsToolbar(
                  route: _listRoute,
                  onRoute: _listRouted,
                  choices: _choices,
                  count: runs.length,
                  view: wide ? _viewChoice() : null,
                  padding: EdgeInsets.fromLTRB(wide ? 24 : 16, 12, 16, 4),
                ),
              if (!onPhone(context))
                OoFilterBar(
                  route: _listRoute,
                  onRoute: _listRouted,
                  padding: EdgeInsets.fromLTRB(wide ? 24 : 16, 4, 16, 4),
                ),
              Expanded(
                child: runs.isEmpty
                    ? const Padding(
                        padding: EdgeInsets.all(24),
                        child: Center(
                          child: Text('No Runs match these filters.'),
                        ),
                      )
                    : table
                    ? _table(runs, selectedId)
                    : _rows(
                        runs,
                        selectedId: selectedId,
                        width: width,
                        grouped: !asTable && !plain,
                      ),
              ),
            ],
          );
        },
      );
    },
  );

  Widget _rows(
    List<RunSummary> runs, {
    required String? selectedId,
    required double width,
    required bool grouped,
  }) {
    final groups = grouped
        ? groupRuns(runs)
        : [(null as RunGroup?, runs)].cast<(RunGroup?, List<RunSummary>)>();
    // What the keys walk through, in the order it is drawn.
    final shown = <RunSummary>[];
    final children = <Widget>[];
    for (final (group, members) in groups) {
      var visible = members;
      var hidden = 0;
      if (group == RunGroup.finished && members.length > _finishedShown) {
        visible = members.take(_finishedShown).toList();
        hidden = members.length - visible.length;
      }
      shown.addAll(visible);
      if (group != null) {
        children.add(_GroupHeader(group: group, count: members.length));
      }
      for (final run in visible) {
        children.add(
          _RunRow(
            key: ValueKey(('run-row', run.runId)),
            run: run,
            handle: board.handleOf(run.operationId, run.missionId),
            selected: run.runId == selectedId,
            note: board.runNote(run),
            onTap: () => _choose(run),
          ),
        );
      }
      if (hidden > 0) {
        children.add(
          Padding(
            padding: const EdgeInsets.fromLTRB(16, 4, 16, 8),
            child: Align(
              alignment: Alignment.centerLeft,
              child: TextButton(
                onPressed: () =>
                    setState(() => _finishedShown += _finishedAtFirst),
                child: Text('Show more finished Runs ($hidden)'),
              ),
            ),
          ),
        );
      }
    }
    void step(int by) {
      if (shown.isEmpty) return;
      final at = shown.indexWhere((run) => run.runId == selectedId);
      final next = (at < 0 ? (by > 0 ? 0 : shown.length - 1) : at + by).clamp(
        0,
        shown.length - 1,
      );
      _choose(shown[next]);
    }

    return Focus(
      canRequestFocus: false,
      onKeyEvent: (node, event) {
        if (event is KeyUpEvent) return KeyEventResult.ignored;
        if (event.logicalKey == LogicalKeyboardKey.arrowDown) {
          step(1);
          return KeyEventResult.handled;
        }
        if (event.logicalKey == LogicalKeyboardKey.arrowUp) {
          step(-1);
          return KeyEventResult.handled;
        }
        return KeyEventResult.ignored;
      },
      child: ListView(
        key: const PageStorageKey('runs-list'),
        padding: const EdgeInsets.only(bottom: 16),
        children: children,
      ),
    );
  }

  Widget _table(
    List<RunSummary> runs,
    String? selectedId,
  ) => OoDataTable<RunSummary>(
    rows: runs,
    current: selectedId,
    leading: [_viewChoice()],
    fieldChoices: _choices,
    rowId: (run) => run.runId,
    narrowed: true,
    beside: [OperationNames.known],
    noun: 'Runs',
    route: _listRoute,
    onRoute: _listRouted,
    onOpen: _choose,
    searchText: (run) => run.runId,
    address: (run) => _listRoute
        .without('operation_id')
        .withField('run_id', run.runId)
        .addressAt(board.apiOrigin),
    defaultSort: ('operation', true),
    cardsBelow: OoBreakpoints.phone,
    columns: [
      OoColumn(
        id: 'operation',
        label: 'Operation',
        sortKey: (run) => OperationNames.of(run.operationId),
        cell: (context, run) => OoLink(
          OperationNames.of(run.operationId),
          route: OoLinkTo.operation(run.operationId),
          semanticLabel: 'Open Operation ${OperationNames.of(run.operationId)}',
        ),
      ),
      OoColumn(
        id: 'mission',
        label: 'Mission',
        sortKey: (run) => run.missionId,
        cell: (context, run) => OoLink(
          board.handleOf(run.operationId, run.missionId),
          route: OoLinkTo.mission(run.operationId, run.missionId),
          semanticLabel:
              'Open Mission '
              '${board.handleOf(run.operationId, run.missionId)}',
        ),
      ),
      OoColumn(
        id: 'run',
        label: 'Run',
        sortKey: (run) => run.runId,
        cell: (context, run) => Tooltip(
          message: run.runId,
          child: Text(shortRunId(run.runId), style: ooCode),
        ),
      ),
      OoColumn(
        id: 'state',
        label: 'State',
        flex: 2,
        sortKey: (run) =>
            Vocabularies.current.boardStates.order(run.state ?? 'working'),
        cell: (context, run) => Row(
          children: [
            OoStateMark(run.state ?? 'working', reason: run.reason),
            const SizedBox(width: 8),
            Flexible(
              child: Text(
                [
                  run.state ?? 'working',
                  if (run.reason case final reason?) reasonWords(reason),
                ].join(' · '),
                overflow: TextOverflow.ellipsis,
              ),
            ),
          ],
        ),
      ),
      OoColumn(
        id: 'updated',
        label: 'Updated',
        sortKey: (run) => run.updatedAt ?? 0,
        cell: (context, run) => OoTime(run.updatedAt, style: null),
      ),
      OoColumn(
        id: 'station',
        label: 'Station',
        cell: (context, run) => run.stationId == null
            ? const Text('—')
            : OoLink(
                run.stationId!,
                route: OoLinkTo.station(run.stationId!),
                semanticLabel: 'Open Station ${run.stationId}',
              ),
      ),
      OoColumn(
        id: 'agent',
        label: 'Agent',
        cell: (context, run) => run.agent == null
            ? const Text('—')
            : OoLink(
                run.agent!,
                route: OoLinkTo.agent(run.agent!, operation: run.operationId),
                semanticLabel: 'Open Agent ${run.agent}',
              ),
      ),
    ],
  );
}

/// A group's heading: a mark, its name and its count. The mark's colour repeats the mark and the
/// word, and none of them is the only sign of it. What needs a person has its count filled, the
/// others outlined.
class _GroupHeader extends StatelessWidget {
  const _GroupHeader({required this.group, required this.count});

  final RunGroup group;
  final int count;

  @override
  Widget build(BuildContext context) {
    final tokens = OoTokens.of(context);
    final (color, icon) = switch (group) {
      RunGroup.needsPerson => (tokens.warning, OoIconName.greenInk),
      RunGroup.worthALook => (tokens.danger, OoIconName.interrupt),
      RunGroup.goingOn => (tokens.success, OoIconName.resume),
      RunGroup.finished => (tokens.muted, null),
    };
    final filled = group == RunGroup.needsPerson;
    return Semantics(
      header: true,
      label: '${group.title}, $count',
      excludeSemantics: true,
      child: Padding(
        padding: onPhone(context)
            ? const EdgeInsets.fromLTRB(12, 8, 16, 4)
            : const EdgeInsets.fromLTRB(24, 16, 16, 6),
        child: Row(
          children: [
            IconTheme.merge(
              data: IconThemeData(color: color, size: 18),
              child: icon == null ? const Icon(Icons.check) : OoIcon(icon),
            ),
            const SizedBox(width: 8),
            Text(
              group.title,
              style: Theme.of(context).textTheme.titleSmall
                  ?.copyWith(fontWeight: FontWeight.w600),
            ),
            const SizedBox(width: 8),
            DecoratedBox(
              key: ValueKey(('group-count', group)),
              decoration: BoxDecoration(
                color: filled ? color : null,
                border: Border.all(color: color),
                borderRadius: BorderRadius.circular(12),
              ),
              child: Padding(
                padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 1),
                child: Text(
                  '$count',
                  style: Theme.of(context).textTheme.labelMedium?.copyWith(
                    color: filled
                        ? (ThemeData.estimateBrightnessForColor(color) ==
                                  Brightness.dark
                              ? const Color(0xFFFFFFFF)
                              : const Color(0xFF000000))
                        : null,
                    fontWeight: filled ? FontWeight.w700 : null,
                  ),
                ),
              ),
            ),
          ],
        ),
      ),
    );
  }
}

/// One Run in the list, as the design has it: its Mission over its Operation, its state with an
/// icon and a word and, under it, why when the server says (the Agent's request, what a Station
/// has not said, how it failed), and its age at the end on one line. No ID is in it: the Run has
/// it in its heading and its menu. It is as high as the density says. Pressing it, or Enter,
/// opens it.
/// Below this width of a row the state goes under the Mission.
const _narrowRow = 520.0;

class _RunRow extends StatelessWidget {
  const _RunRow({
    required this.run,
    required this.handle,
    required this.selected,
    required this.onTap,
    this.note,
    super.key,
  });

  final RunSummary run;
  final String handle;
  final bool selected;
  final String? note;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final tokens = OoTokens.of(context);
    final text = Theme.of(context).textTheme;
    final state = run.state ?? 'working';
    final phone = MediaQuery.sizeOf(context).width < OoBreakpoints.phone;
    final words = stateLine(state, run.reason);
    // The person's density: Compact is caney's pointer height, Comfortable the finger's.
    final vertical = tokens.look.density.vertical;
    final pad = phone ? 8.0 : (8 + vertical * 2).clamp(3.0, 12.0);
    return Semantics(
      button: true,
      selected: selected,
      label:
          '$handle, Operation ${OperationNames.of(run.operationId)}, $words'
          '${note == null ? '' : ', $note'}',
      excludeSemantics: true,
      onTap: onTap,
      child: Material(
        color: selected ? tokens.selectedFill : Colors.transparent,
        child: InkWell(
          onTap: onTap,
          child: Container(
            constraints: BoxConstraints(minHeight: phone ? 56 : 0),
            decoration: BoxDecoration(
              border: Border(
                left: BorderSide(
                  width: 3,
                  color: selected ? tokens.accent : Colors.transparent,
                ),
                bottom: BorderSide(color: tokens.border),
              ),
            ),
            padding: EdgeInsets.fromLTRB(
              phone ? 9 : 21,
              pad,
              phone ? 12 : 16,
              pad,
            ),
            child: LayoutBuilder(
              builder: (context, box) {
                final mission = Text(
                  handle,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: text.titleSmall,
                );
                // One width whatever the mark, so the words line up.
                final mark = SizedBox(
                  width: 16,
                  child: Center(child: OoStateMark(state, reason: run.reason)),
                );
                // Why stands under the state's words, not under its mark.
                Widget stateLines(int? lines) => Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text(
                      words,
                      maxLines: lines,
                      overflow: lines == null ? null : TextOverflow.ellipsis,
                      style: text.bodyMedium,
                    ),
                    if (note != null)
                      Text(
                        note!,
                        key: ValueKey(('run-note', run.runId)),
                        maxLines: lines == null ? 2 : 1,
                        overflow: TextOverflow.ellipsis,
                        style: text.bodySmall?.copyWith(color: tokens.muted),
                      ),
                  ],
                );
                Widget stateOf(int? lines) => Row(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    mark,
                    const SizedBox(width: 8),
                    Expanded(child: stateLines(lines)),
                  ],
                );
                final age = OoTime(run.updatedAt, bare: true);
                // A narrow list has no room for two columns: the state goes
                // under the Mission, whole.
                if (box.maxWidth < _narrowRow) {
                  return Column(
                    crossAxisAlignment: CrossAxisAlignment.stretch,
                    mainAxisSize: MainAxisSize.min,
                    children: [
                      Row(
                        children: [
                          Expanded(child: mission),
                          const SizedBox(width: 12),
                          age,
                        ],
                      ),
                      SizedBox(height: phone ? 2 : 4),
                      stateOf(null),
                    ],
                  );
                }
                return Row(
                  children: [
                    Expanded(
                      flex: 4,
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: [
                          mission,
                          Text(
                            OperationNames.of(run.operationId),
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                            style: text.bodySmall?.copyWith(
                              color: tokens.muted,
                            ),
                          ),
                        ],
                      ),
                    ),
                    const SizedBox(width: 12),
                    Expanded(flex: 5, child: stateOf(1)),
                    const SizedBox(width: 12),
                    // One width for every age, so the columns before it start
                    // at one place in every row.
                    ConstrainedBox(
                      constraints: BoxConstraints(
                        minWidth: MediaQuery.textScalerOf(context).scale(64),
                      ),
                      child: Align(
                        alignment: Alignment.centerRight,
                        widthFactor: 1,
                        heightFactor: 1,
                        child: age,
                      ),
                    ),
                  ],
                );
              },
            ),
          ),
        ),
      ),
    );
  }
}

/// The row above the groups: the search and "Add filter" as the table has them, then the choice of
/// groups or table and the sort, all in one row that wraps only when the list is too narrow.
class _RunsToolbar extends StatefulWidget {
  const _RunsToolbar({
    required this.route,
    required this.onRoute,
    required this.choices,
    required this.view,
    required this.padding,
    required this.count,
  });

  final OoRoute route;
  final ValueChanged<OoRoute> onRoute;
  final List<OoFilterChoice> choices;

  /// The choice of groups or table, or none where there is no table.
  final Widget? view;
  final EdgeInsetsGeometry padding;
  final int count;

  @override
  State<_RunsToolbar> createState() => _RunsToolbarState();
}

class _RunsToolbarState extends State<_RunsToolbar> {
  late final _search = TextEditingController(text: widget.route['text'] ?? '');
  final _focus = FocusNode();
  Timer? _debounce;

  @override
  void didUpdateWidget(_RunsToolbar oldWidget) {
    super.didUpdateWidget(oldWidget);
    final text = widget.route['text'] ?? '';
    if (_search.text.trim() != text && !_focus.hasFocus) _search.text = text;
  }

  @override
  void dispose() {
    _debounce?.cancel();
    _focus.dispose();
    _search.dispose();
    super.dispose();
  }

  void _apply() {
    final text = _search.text.trim();
    try {
      widget.onRoute(
        widget.route.withField('text', text.isEmpty ? null : text),
      );
    } on FormatException {
      // A text the route refuses (too long) is not applied.
    }
  }

  void _typed(String _) {
    _debounce?.cancel();
    _debounce = Timer(const Duration(milliseconds: 350), _apply);
  }

  void _clear() {
    _search.clear();
    _apply();
  }

  @override
  Widget build(BuildContext context) => onPhone(context) ? _phone() : _wide();

  Widget _phone() {
    final route = widget.route;
    return OoToolRow(
      count: '${widget.count} ${widget.count == 1 ? 'Run' : 'Runs'}',
      search: OoToolSearch(
        fieldKey: const ValueKey('runs-search'),
        hint: 'Search Runs',
        controller: _search,
        focusNode: _focus,
        onChanged: _typed,
        onSubmitted: (_) => _apply(),
        onClear: _clear,
      ),
      tools: [
        OoAddFilter(
          compact: true,
          route: route,
          onRoute: widget.onRoute,
          choices: widget.choices,
        ),
        OoSortMenu(route: route, onRoute: widget.onRoute),
      ],
      chips: [
        for (final key in route.keys)
          if (!const ['tab', 'section', 'text', 'order'].contains(key))
            OoSetChip(
              key: ValueKey('filter-$key'),
              label: routeFieldLabel(route, key),
              onRemove: () => widget.onRoute(
                key == 'sort'
                    ? route.without('sort').without('order')
                    : route.without(key),
              ),
            ),
      ],
    );
  }

  Widget _wide() => Padding(
    padding: widget.padding,
    child: Wrap(
      spacing: 8,
      runSpacing: 4,
      crossAxisAlignment: WrapCrossAlignment.center,
      children: [
        ConstrainedBox(
          constraints: const BoxConstraints(minWidth: 200, maxWidth: 260),
          child: OoSearchField(
            fieldKey: const ValueKey('runs-search'),
            controller: _search,
            focusNode: _focus,
            onChanged: _typed,
            onSubmitted: (_) => _apply(),
            hint: 'Search Runs (/)',
            onClear: _clear,
          ),
        ),
        OoAddFilter(
          route: widget.route,
          onRoute: widget.onRoute,
          choices: widget.choices,
        ),
        ?widget.view,
        OoSortMenu(route: widget.route, onRoute: widget.onRoute),
      ],
    ),
  );
}
