import '../shell/operation_names.dart';

import 'dart:async';

import 'package:material_ui/material_ui.dart';

import '../main.dart';
import '../held/held_briefs_page.dart' show revealInvisible;
import '../routes/oo_route.dart';
import '../settings/oo_config.dart';
import '../shell/oo_empty.dart';
import '../shell/oo_freshness.dart';
import '../shell/oo_link.dart';
import '../shell/oo_shell.dart' show OoPage;
import '../theme/oo_icon.dart';
import '../widgets/oo_data_table.dart';
import '../widgets/oo_phone.dart';
import '../widgets/oo_principals.dart';

import 'package:caney/shell.dart' show ItemBrief, ToolButton;

import '../widgets/oo_list_bar.dart';
import '../routes/oo_scope.dart';

/// The width of the scope row below which the Mission filter has a row of its own.
const _scopeRowFits = 440.0;

/// One entry of an Operation's activity timeline: metadata only.
@immutable
class TimelineItemSummary {
  const TimelineItemSummary({
    required this.id,
    required this.at,
    required this.kind,
    required this.action,
    required this.operationId,
    this.stationId,
    this.missionId,
    this.handle,
    this.runId,
    this.actor,
    this.target,
    this.detail = const {},
  });

  final String id;

  /// Unix seconds.
  final double at;

  /// `lifecycle`, `control`, `cable`, `sleeper` or `audit`.
  final String kind;
  final String action;
  final String operationId;
  final String? stationId;
  final String? missionId;

  /// What the Mission is called now.
  final String? handle;
  final String? runId;
  final String? actor;
  final String? target;
  final Map<String, String> detail;

  factory TimelineItemSummary.fromJson(Map<String, dynamic> json) =>
      TimelineItemSummary(
        id: json['id'] as String,
        at: (json['at'] as num).toDouble(),
        kind: json['kind'] as String,
        action: json['action'] as String,
        operationId: json['operation_id'] as String,
        stationId: json['station_id'] as String?,
        missionId: json['mission_id'] as String?,
        handle: json['handle'] as String?,
        runId: json['run_id'] as String?,
        actor: json['actor'] as String?,
        target: json['target'] as String?,
        detail: {
          for (final entry
              in (json['detail'] as Map<String, dynamic>? ?? const {}).entries)
            entry.key: entry.value as String,
        },
      );

  /// Where it happened, each thing named as what opens it.
  List<(String, OoRoute?)> get places => [
    (
      'Operation ${OperationNames.of(operationId)}',
      OoLinkTo.operation(operationId),
    ),
    if (missionId case final mission?)
      ('Mission ${handle ?? mission}', OoLinkTo.mission(operationId, mission)),
    if (runId case final run?) ('Run $run', OoLinkTo.run(operationId, run)),
    if (stationId case final station?)
      ('Station $station', OoLinkTo.station(station)),
    if (target case final target? when target != missionId) (target, null),
  ];

  /// Where it happened and who acted, each thing named as what opens it.
  List<(String, OoRoute?)> get names => [
    ...places,
    if (actor case final actor?) ('by $actor', null),
  ];

  /// Where it happened and who acted, as one line.
  String get context => [
    if (missionId != null) 'Mission ${handle ?? missionId}',
    if (runId != null) 'Run $runId',
    if (stationId != null) 'Station $stationId',
    if (target != null && target != missionId) target!,
    if (actor != null) 'by $actor',
  ].join(' · ');
}

/// One page of a timeline, newest first.
@immutable
class TimelinePageSummary {
  const TimelinePageSummary({required this.items, this.nextCursor});

  final List<TimelineItemSummary> items;

  /// Pass back to load the next, older page; `null` on the last one.
  final String? nextCursor;

  factory TimelinePageSummary.fromJson(Map<String, dynamic> json) =>
      TimelinePageSummary(
        items: [
          for (final item in json['items'] as List<dynamic>)
            TimelineItemSummary.fromJson(item as Map<String, dynamic>),
        ],
        nextCursor: json['next_cursor'] as String?,
      );
}

/// `resume.applied` as "Resume applied".
String timelineSentence(String action) {
  final words = action.replaceAll(RegExp(r'[._-]+'), ' ').trim();
  return words.isEmpty
      ? action
      : '${words[0].toUpperCase()}${words.substring(1)}';
}

IconData _kindIcon(String kind) => switch (kind) {
  'lifecycle' => Icons.timeline,
  'control' => Icons.tune,
  'cable' => Icons.mail_outline,
  'sleeper' => Icons.alarm,
  _ => Icons.fact_check_outlined,
};

/// An Operation's activity, newest first, filterable by Mission. Refreshing adds what is
/// new above what is already loaded, so older pages and the scroll position stay.
///
/// The [route] (page `timeline`) names the Operation and the Mission filter (`mission_id`).
class OperationTimelinePage extends StatefulWidget {
  const OperationTimelinePage({
    required this.board,
    required this.route,
    required this.onRoute,
    this.refreshEvery = RefreshSettings.defaultTimeline,
    super.key,
  });

  final MissionBoard board;
  final OoRoute route;
  final ValueChanged<OoRoute> onRoute;

  /// How often new activity is fetched while the page is shown; `null` only on request.
  final Duration? refreshEvery;

  @override
  State<OperationTimelinePage> createState() => _OperationTimelinePageState();
}

class _OperationTimelinePageState extends State<OperationTimelinePage> {
  final _missionFilter = TextEditingController();
  List<TimelineItemSummary> _items = const [];
  String? _nextCursor;
  bool _loading = false;
  String? _error;
  Timer? _timer;

  /// The route's Operation when the person may read it, `null` when not, else the first.
  String? get _operation {
    final operations = widget.board.timelineOperations;
    final named = widget.route['operation_id'];
    if (named != null) return operations.contains(named) ? named : null;
    return operations.isEmpty ? null : operations.first;
  }

  String? get _mission => widget.route['mission_id'];

  @override
  void initState() {
    super.initState();
    _missionFilter.text = _mission ?? '';
    unawaited(_reload());
    if (widget.refreshEvery case final every?) {
      _timer = Timer.periodic(every, (_) {
        if (widget.board.visible) unawaited(_refresh());
      });
    }
  }

  @override
  void didUpdateWidget(OperationTimelinePage oldWidget) {
    super.didUpdateWidget(oldWidget);
    final mission = _mission ?? '';
    if (_missionFilter.text.trim() != mission) _missionFilter.text = mission;
    if (oldWidget.route['operation_id'] != widget.route['operation_id'] ||
        oldWidget.route['mission_id'] != _mission) {
      unawaited(_reload());
    }
  }

  @override
  void dispose() {
    _timer?.cancel();
    _missionFilter.dispose();
    super.dispose();
  }

  Future<TimelinePageSummary?> _fetch({String? cursor}) async {
    final operation = _operation;
    if (operation == null) return null;
    try {
      final page = await widget.board.loadTimeline(
        operationId: operation,
        missionId: _mission,
        cursor: cursor,
      );
      if (mounted) setState(() => _error = null);
      return page;
    } on StateError catch (error) {
      if (mounted) setState(() => _error = error.message);
      return null;
    }
  }

  /// Starts over: another Operation or Mission filter was chosen.
  Future<void> _reload() async {
    setState(() {
      _items = const [];
      _nextCursor = null;
      _loading = true;
    });
    final asked = (_operation, _mission);
    final page = await _fetch();
    // A later choice of Operation or Mission has its own reload.
    if (!mounted || asked != (_operation, _mission)) return;
    setState(() {
      _loading = false;
      if (page != null) {
        _items = page.items;
        _nextCursor = page.nextCursor;
      }
    });
  }

  /// Adds new activity above what is loaded, keeping older pages and their cursor.
  Future<void> _refresh() async {
    final page = await _fetch();
    if (!mounted || page == null) return;
    final known = {for (final item in _items) item.id};
    final fresh = page.items.where((item) => !known.contains(item.id));
    setState(() {
      _items = [...fresh, ..._items];
      if (_items.length == page.items.length) _nextCursor = page.nextCursor;
    });
  }

  Future<void> _loadOlder() async {
    final cursor = _nextCursor;
    if (cursor == null) return;
    setState(() => _loading = true);
    final page = await _fetch(cursor: cursor);
    if (!mounted) return;
    setState(() {
      _loading = false;
      if (page != null) {
        final known = {for (final item in _items) item.id};
        _items = [
          ..._items,
          ...page.items.where((item) => !known.contains(item.id)),
        ];
        _nextCursor = page.nextCursor;
      }
    });
  }

  void _pickOperation(String? chosen) {
    if (chosen == null || chosen == _operation) return;
    widget.onRoute(
      widget.route.without('mission_id').withField('operation_id', chosen),
    );
  }

  void _applyMission() {
    final mission = _missionFilter.text.trim();
    final next = mission.isEmpty ? null : mission;
    if (next == _mission) return;
    try {
      widget.onRoute(widget.route.withField('mission_id', next));
    } on FormatException catch (error) {
      setState(() => _error = error.message);
    }
  }

  /// The Mission field over the page, for a phone, whose row has no room for it. Any Mission may
  /// be named: the events shown are only the latest.
  Future<void> _askMission() async {
    final apply = await showDialog<bool>(
      context: context,
      builder: (context) => AlertDialog(
        title: const Text('Filter by Mission'),
        content: TextField(
          controller: _missionFilter,
          autofocus: true,
          decoration: const InputDecoration(labelText: 'Mission'),
          onSubmitted: (_) => Navigator.of(context).pop(true),
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.of(context).pop(false),
            child: const Text('Cancel'),
          ),
          FilledButton(
            onPressed: () => Navigator.of(context).pop(true),
            child: const Text('Apply'),
          ),
        ],
      ),
    );
    if (!mounted) return;
    if (apply ?? false) {
      _applyMission();
    } else {
      _missionFilter.text = _mission ?? '';
    }
  }

  @override
  Widget build(BuildContext context) {
    final operations = widget.board.timelineOperations;
    if (operations.isEmpty) {
      return const OoEmptyState(
        icon: OoIconName.timeline,
        title: 'Your account does not read any Operation\'s timeline.',
        body: 'A controller grants audit.read on an Operation.',
      );
    }
    final operation = _operation;
    final phone = onPhone(context);
    final wideRow = Padding(
      padding: const EdgeInsets.fromLTRB(24, 16, 24, 8),
      child: LayoutBuilder(
        builder: (context, constraints) {
          // Where the Mission filter would get less than its label and its button need, it
          // has a row of its own.
          final narrow = constraints.maxWidth < _scopeRowFits;
          final picker = DropdownButton<String>(
            isExpanded: true,
            value: operation,
            hint: const Text('Operation'),
            items: [
              for (final operation in operations)
                DropdownMenuItem(
                  value: operation,
                  child: Text(OperationNames.of(operation)),
                ),
            ],
            onChanged: _pickOperation,
          );
          final mission = TextField(
            controller: _missionFilter,
            decoration: InputDecoration(
              labelText: 'Filter by Mission',
              suffixIcon: IconButton(
                tooltip: 'Apply Mission filter',
                icon: const Icon(Icons.filter_alt_outlined),
                onPressed: _applyMission,
              ),
            ),
            onSubmitted: (_) => _applyMission(),
          );
          final refresh = IconButton(
            tooltip: 'Refresh timeline',
            onPressed: () => unawaited(_refresh()),
            icon: const Icon(Icons.refresh),
          );
          if (narrow) {
            return Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                Row(
                  children: [
                    Expanded(child: picker),
                    const SizedBox(width: 8),
                    refresh,
                  ],
                ),
                mission,
              ],
            );
          }
          return Row(
            children: [
              Flexible(
                child: ConstrainedBox(
                  constraints: const BoxConstraints(maxWidth: 240),
                  child: picker,
                ),
              ),
              const SizedBox(width: 16),
              Flexible(
                child: ConstrainedBox(
                  constraints: const BoxConstraints(maxWidth: 260),
                  child: mission,
                ),
              ),
              const SizedBox(width: 8),
              refresh,
            ],
          );
        },
      ),
    );
    // A wide page has these in its row of fields.
    final tools = [
      if (phone) ...[
        if (operations.length > 1)
          OoOneOperation(
            all: operations,
            shown: operation,
            pick: _pickOperation,
          ),
        if (operation != null)
          ToolButton(
            icon: Icons.flag_outlined,
            tooltip: 'Filter by Mission',
            onPressed: () => unawaited(_askMission()),
          ),
        ToolButton(
          icon: Icons.refresh,
          tooltip: 'Refresh timeline',
          onPressed: () => unawaited(_refresh()),
        ),
      ],
    ];
    // The timeline is always one Operation's: there is no chip that takes it off.
    final hidden = [if (operation != null) 'operation_id'];
    final lead = phone && operation != null
        ? OperationNames.of(operation)
        : null;
    final table = _items.isNotEmpty && operation != null;
    return OoListPage(
      bar: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        mainAxisSize: MainAxisSize.min,
        children: [
          if (!phone) wideRow,
          // A table has these in its own bar.
          if (!table)
            OoListBar<void>(
              route: widget.route,
              onRoute: widget.onRoute,
              searchable: false,
              hidden: hidden,
              count: lead ?? '',
              tools: tools,
            ),
        ],
      ),
      notes: [
        if (_error case final error? when _items.isNotEmpty)
          Padding(
            padding: const EdgeInsets.symmetric(horizontal: 24),
            child: Text(error),
          ),
      ],
      body: (context) => operation == null
          ? Center(
              child: Text(
                'Operation ${OperationNames.of('${widget.route['operation_id']}')}\'s timeline is '
                'not visible to this account.',
              ),
            )
          : _items.isEmpty && _error != null
          ? OoEmptyState(
              icon: OoIconName.timeline,
              title: _error!,
              body: 'Nothing is shown because it could not be read.',
              action: ('Try again', () => unawaited(_reload())),
            )
          : _items.isEmpty && _loading
          ? const Center(child: CircularProgressIndicator())
          : _items.isEmpty
          ? OoEmptyState(
              icon: OoIconName.timeline,
              title: _mission == null
                  ? 'No activity recorded yet.'
                  : 'No activity of Mission $_mission in Operation '
                        '$operation.',
              body:
                  'What Missions and people do shows here once a Mission runs.',
              link: _mission == null
                  ? const ('Go to Missions', OoRoute(OoPage.missions))
                  : null,
            )
          : Column(
              children: [
                Expanded(
                  child: OoDataTable<TimelineItemSummary>(
                    rows: _items,
                    rowId: (item) => item.id,
                    footer: phone && _nextCursor != null ? _older() : null,
                    tools: tools,
                    lead: lead,
                    hidden: hidden,
                    brief: (context, item) => ItemBrief(
                      name: timelineSentence(item.action),
                      nameLines: 2,
                      sign: Icon(_kindIcon(item.kind), size: 18),
                      end: ooRelativeTime(item.at),
                      rest: [for (final (text, _) in item.places) text],
                    ),
                    noun: 'events',
                    route: widget.route,
                    onRoute: widget.onRoute,
                    defaultSort: ('when', false),
                    searchText: (item) =>
                        '${item.action} ${timelineSentence(item.action)} '
                        '${item.kind} ${item.operationId} ${item.context} '
                        '${item.detail.entries.map((e) => '${e.key} ${e.value}').join(' ')}',
                    facets: [
                      OoFacet(
                        id: 'event',
                        label: 'Event',
                        values: (item) => [item.kind],
                      ),
                    ],
                    columns: [
                      OoColumn(
                        id: 'when',
                        label: 'When',
                        width: 140,
                        sortKey: (item) => item.at,
                        cell: (context, item) => OoTime(
                          item.at,
                          style: Theme.of(context).textTheme.labelMedium,
                        ),
                      ),
                      OoColumn(
                        id: 'event',
                        label: 'Event',
                        flex: 2,
                        sortKey: (item) => item.kind,
                        cell: (context, item) => Row(
                          children: [
                            Tooltip(
                              message: item.kind,
                              child: Icon(_kindIcon(item.kind), size: 18),
                            ),
                            const SizedBox(width: 6),
                            Flexible(child: Text(item.kind)),
                          ],
                        ),
                      ),
                      OoColumn(
                        id: 'action',
                        label: 'What happened',
                        flex: 3,
                        sortKey: (item) => item.action,
                        cell: (context, item) => Tooltip(
                          message: item.action,
                          child: Text(timelineSentence(item.action)),
                        ),
                      ),
                      OoColumn(
                        id: 'operation',
                        label: 'Where',
                        flex: 4,
                        sortKey: (item) => item.operationId,
                        cell: (context, item) => Column(
                          crossAxisAlignment: CrossAxisAlignment.start,
                          children: [
                            OoLinkLine(item.places),
                            for (final entry in item.detail.entries)
                              Text(
                                localTimes(
                                  revealInvisible(
                                    '${entry.key}: ${entry.value}',
                                  ),
                                ),
                              ),
                          ],
                        ),
                      ),
                      OoColumn(
                        id: 'actor',
                        label: 'By',
                        flex: 2,
                        cell: (context, item) => item.actor == null
                            ? const SizedBox.shrink()
                            : OoPrincipalBadge(item.actor!),
                      ),
                    ],
                  ),
                ),
                if (!phone && _nextCursor != null)
                  Padding(padding: const EdgeInsets.all(8), child: _older()),
              ],
            ),
    );
  }

  Widget _older() => TextButton(
    onPressed: _loading ? null : _loadOlder,
    child: const Text('Load older activity'),
  );
}
