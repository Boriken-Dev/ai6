import 'dart:async';
import 'dart:convert';

import 'package:material_ui/material_ui.dart';

import '../main.dart';
import '../routes/oo_filters.dart';
import '../routes/oo_route.dart';
import '../theme/oo_icon.dart';
import '../theme/oo_tokens.dart';
import '../widgets/in_one_piece.dart';
import 'mission_detail.dart';
import 'missions_board.dart';
import 'missions_search.dart';
import 'missions_table.dart';
import '../widgets/oo_data_table.dart' show OoTablePreferences;
import '../widgets/oo_phone.dart';

import 'package:caney/shell.dart' show SegmentOption, SegmentedChoice;

import 'oo_empty.dart';
import 'oo_link.dart';
import 'oo_freshness.dart';
import 'oo_shell.dart';
import '../tasks/demo_tasks.dart';
import 'operation_names.dart';
import '../wire/vocabularies.dart';

/// The Mission queue: the Missions a Missions route selects, newest update first unless the
/// route sorts, each row saying its state, where it runs and when the board last heard of it.
///
/// A route naming `mission_id` opens that Mission's detail beside the queue where the page is
/// wide enough, and in place of it below that; closing it returns focus to the row that
/// opened it. Briefs vetting holds and Mission proposals are not Missions: when the queue
/// shows queued Missions, a strip counts them and links to Briefings.
class MissionsPage extends StatefulWidget {
  const MissionsPage({
    required this.board,
    required this.route,
    required this.onRoute,
    required this.desktopWindows,
    required this.pages,
    this.onDraftMission,
    super.key,
  });

  /// Asks Moneypenny to draft a Mission in an Operation, the second way in beside the New
  /// Mission page; without her there is no such button.
  final ValueChanged<String>? onDraftMission;

  final MissionBoard board;
  final OoRoute route;
  final ValueChanged<OoRoute> onRoute;
  final bool desktopWindows;

  /// The pages this person may open.
  final List<OoPage> pages;

  @override
  State<MissionsPage> createState() => _MissionsPageState();
}

class _MissionsPageState extends State<MissionsPage> {
  RunSummary? _selectedWebRun;

  /// The route's Mission IDs the gateway was asked about because no Mission on the board goes
  /// by them, each with what it answered: a handle a Mission had before a rename still opens it.
  final _asked = <String, String?>{};
  final _resolved = <String>{};

  /// Asks the gateway which Mission [id] names, then opens it by its UID.
  Future<void> _lookUp(String id) async {
    final found = await board.resolveMission(route['operation_id'], id);
    if (!mounted) return;
    setState(() {
      _asked[id] = found;
      _resolved.add(id);
    });
    if (found != null && found != id && route['mission_id'] == id) {
      widget.onRoute(route.withField('mission_id', found));
    }
  }

  Future<MissionGroup?>? _filedMission;

  /// The Missions the route's compartment covers, as (Operation, Mission), once read.
  Set<(String, String)>? _inCompartment;

  /// Asks the gateway what the route's compartment covers, which only it can say.
  Future<void> _readCompartment() async {
    final compartment = route['compartment'];
    if (compartment == null) {
      setState(() => _inCompartment = null);
      return;
    }
    final response = await board.accessRequest(
      'GET',
      '/v1/missions?compartment=${Uri.encodeQueryComponent(compartment)}',
    );
    if (!mounted || route['compartment'] != compartment) return;
    final listed = response.statusCode == 200
        ? jsonDecode(response.body) as List<dynamic>
        : const <dynamic>[];
    setState(
      () => _inCompartment = {
        for (final mission in listed.cast<Map<String, dynamic>>())
          (mission['operation_id'] as String, mission['mission_id'] as String),
      },
    );
  }

  /// The Missions the route's `mine` and `via` select, as (Operation, Mission), once the
  /// gateway answered; null with neither on the route.
  Set<(String, String)>? _through;

  /// The query `GET /v1/missions` takes for the route's `mine` and `via`, or null for neither.
  static String? throughQuery(OoRoute route) {
    final parts = [
      if (route['mine'] == 'true') 'mine=true',
      if (route['via'] case final via?) 'via=${Uri.encodeQueryComponent(via)}',
    ];
    return parts.isEmpty ? null : parts.join('&');
  }

  /// Asks the gateway which Missions were typed by the person or queued through a door, which
  /// only it knows.
  Future<void> _readThrough() async {
    final query = throughQuery(route);
    if (query == null) {
      setState(() {
        _through = null;
        _throughError = null;
      });
      return;
    }
    if (board.demo) {
      final via = route['via'];
      setState(
        () => _through = {
          for (final entry in DemoTasks.via.entries)
            if (via == null || entry.value.word == via) entry.key,
        },
      );
      return;
    }
    try {
      final response = await board.accessRequest('GET', '/v1/missions?$query');
      if (!mounted || throughQuery(route) != query) return;
      if (response.statusCode != 200) {
        // Not an empty list: the gateway did not say.
        setState(() {
          _through = null;
          _throughError = 'Universal Exports answered ${response.statusCode}.';
        });
        return;
      }
      final listed = jsonDecode(response.body) as List<dynamic>;
      setState(() {
        _throughError = null;
        _through = {
          for (final mission in listed.cast<Map<String, dynamic>>())
            (
              mission['operation_id'] as String,
              mission['mission_id'] as String,
            ),
        };
      });
    } on Object catch (error) {
      if (!mounted || throughQuery(route) != query) return;
      setState(() {
        _through = null;
        _throughError = 'Universal Exports could not be asked ($error).';
      });
    }
  }

  /// Why the chips' read failed, when it did: the queue is then not shown as empty.
  String? _throughError;

  @override
  void initState() {
    super.initState();
    if (route['compartment'] != null) unawaited(_readCompartment());
    if (throughQuery(route) != null) unawaited(_readThrough());
  }

  /// The "Mission details" button of each row, by (Operation, Mission).
  final _focus = <(String, String), FocusNode>{};

  MissionBoard get board => widget.board;
  OoRoute get route => widget.route;

  FocusNode _nodeFor(String operationId, String missionId) =>
      _focus.putIfAbsent((operationId, missionId), FocusNode.new);

  @override
  void didUpdateWidget(MissionsPage oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.board != board ||
        oldWidget.route['operation_id'] != route['operation_id'] ||
        oldWidget.route['mission_id'] != route['mission_id']) {
      _filedMission = null;
    }
    if (oldWidget.route['mine'] != route['mine'] ||
        oldWidget.route['via'] != route['via']) {
      unawaited(_readThrough());
    }
    if (oldWidget.route['compartment'] != route['compartment']) {
      unawaited(_readCompartment());
    }
    final was = oldWidget.route['mission_id'];
    if (was != null && route['mission_id'] == null) {
      final node = _focus[(oldWidget.route['operation_id']!, was)];
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (mounted) node?.requestFocus();
      });
    }
  }

  @override
  void dispose() {
    for (final node in _focus.values) {
      node.dispose();
    }
    super.dispose();
  }

  void _details(MissionGroup mission) => widget.onRoute(
    route
        .withField('operation_id', mission.operationId)
        .withField('mission_id', mission.missionId),
  );

  /// A Mission's Run opens on the Runs page, where its request is: the same page every link to a
  /// Run goes to. Its window is in the Run's menu.
  void _openRun(BuildContext context, RunSummary run) =>
      widget.onRoute(OoLinkTo.run(run.operationId, run.runId));

  // Sized by the width the page has, not the window's: a docked chat takes part of it.
  @override
  Widget build(BuildContext context) => LayoutBuilder(
    builder: (context, constraints) => _page(context, constraints.maxWidth),
  );

  Widget _page(BuildContext context, double width) {
    final missionId = route['mission_id'];
    // The page's width beside the labelled rail at the wide breakpoint.
    final beside = width >= OoBreakpoints.wide - ooRailWidth - 1;
    final showRunPane = !widget.desktopWindows && beside;
    final listRoute = route.without('mission_id').without('tab');
    final selected = missionId == null
        ? null
        : routeMissions(board, route).firstOrNull;
    final queue = _queue(context, listRoute, showRunPane, selected);
    Widget missionDetail(MissionGroup selected) => MissionDetail(
      key: ValueKey((selected.operationId, selected.missionId)),
      board: board,
      mission: selected,
      route: route,
      pages: widget.pages,
      onRoute: widget.onRoute,
      onOpenRun: (run) => _openRun(context, run),
      onClose: () => widget.onRoute(listRoute),
    );
    if (missionId != null &&
        selected == null &&
        !_resolved.contains(missionId)) {
      if (!_asked.containsKey(missionId)) {
        _asked[missionId] = null;
        unawaited(_lookUp(missionId));
      }
      return EmptyFilter(text: 'Looking for Mission $missionId…');
    }
    final operation = route['operation_id'];
    final detail = selected != null
        ? missionDetail(selected)
        : missionId != null && operation != null
        ? FutureBuilder<MissionGroup?>(
            key: ValueKey((operation, missionId)),
            future: _filedMission ??= board.findMission(
              operation,
              _asked[missionId] ?? missionId,
            ),
            builder: (context, read) {
              if (read.connectionState != ConnectionState.done) {
                return EmptyFilter(text: 'Looking for Mission $missionId…');
              }
              if (read.hasError) {
                return Center(
                  child: TextButton(
                    onPressed: () => setState(() => _filedMission = null),
                    child: Text('Could not read Mission $missionId. Try again'),
                  ),
                );
              }
              if (read.data case final mission?) return missionDetail(mission);
              return EmptyFilter(
                text:
                    'Mission $missionId of Operation ${OperationNames.of(operation)} was not found.',
              );
            },
          )
        : null;
    if (!beside) return detail ?? queue;
    final run = _selectedWebRun;
    final pane = run != null && showRunPane
        ? RunDetailPane(
            key: ValueKey(run.runId),
            run: run,
            board: board,
            onClose: () => setState(() => _selectedWebRun = null),
          )
        : detail;
    if (pane == null) return queue;
    return Row(
      children: [
        Expanded(child: queue),
        const VerticalDivider(width: 1),
        SizedBox(width: 440, child: pane),
      ],
    );
  }

  /// The Operations the person may start a Mission in, when they may open the page for it.
  List<String> get _creatable =>
      board.demo || !widget.pages.contains(OoPage.newMission)
      ? const []
      : [
          for (final operation
              in board.userSession?.operations ?? const <UserOperationAccess>[])
            if (board.canCreateMission(operation.operationId))
              operation.operationId,
        ];

  void _openNewMission(String operation) => widget.onRoute(
    const OoRoute(OoPage.newMission).withField('operation_id', operation),
  );

  Widget _queue(
    BuildContext context,
    OoRoute listRoute,
    bool showRunPane,
    MissionGroup? open,
  ) {
    final inCompartment = listRoute['compartment'] == null
        ? null
        : _inCompartment ?? const <(String, String)>{};
    final missions = [
      for (final mission in routeMissions(board, listRoute))
        if ((inCompartment == null ||
                inCompartment.contains((
                  mission.operationId,
                  mission.missionId,
                ))) &&
            (throughQuery(listRoute) == null ||
                (_through ?? const <(String, String)>{}).contains((
                  mission.operationId,
                  mission.missionId,
                ))))
          mission,
    ];
    final waiting = _alsoWaiting(context, listRoute);
    final phone = onPhone(context);
    final create = _creatable.isEmpty
        ? null
        : FilledButton.icon(
            key: const ValueKey('missions-new'),
            icon: const Icon(Icons.add, size: 18),
            label: const Text('New Mission'),
            onPressed: () => _openNewMission(
              _creatable.contains(listRoute['operation_id'])
                  ? listRoute['operation_id']!
                  : _creatable.first,
            ),
          );
    Widget boardViewFor(bool table) => CustomScrollView(
      slivers: [
        if (phone)
          SliverToBoxAdapter(child: _phoneTools(listRoute, missions.length))
        else ...[
          SliverToBoxAdapter(
            child: BoardHeader(
              missions: board.missionGroups(),
              selectedStates: listRoute.states,
              onSelectStates: (states) =>
                  widget.onRoute(listRoute.withField('state', states)),
              sort: OoSortMenu(
                route: listRoute,
                onRoute: widget.onRoute,
                defaultLabel: 'Last updated, newest first',
              ),
            ),
          ),
          SliverToBoxAdapter(
            child: OoFilterBar(route: listRoute, onRoute: widget.onRoute),
          ),
          SliverToBoxAdapter(child: _throughChips(listRoute)),
          if (!board.demo && listRoute['compartment'] == null)
            SliverToBoxAdapter(
              child: MissionsSearch(
                board: board,
                route: listRoute,
                onRoute: widget.onRoute,
              ),
            ),
          if (_creatable.isNotEmpty && missions.isNotEmpty)
            SliverToBoxAdapter(
              child: Padding(
                padding: const EdgeInsets.fromLTRB(24, 0, 24, 4),
                child: Align(alignment: Alignment.centerLeft, child: create),
              ),
            ),
          if (MediaQuery.sizeOf(context).width >= OoBreakpoints.compact)
            SliverToBoxAdapter(
              child: Padding(
                padding: const EdgeInsets.fromLTRB(24, 0, 24, 4),
                child: Align(
                  alignment: Alignment.centerLeft,
                  child: ValueListenableBuilder<bool>(
                    valueListenable: OoTablePreferences.missionsAsTable,
                    builder: (context, asTable, _) => InOnePiece(
                      child: SegmentedChoice<bool>(
                        key: const ValueKey('missions-view'),
                        label: 'Show Missions as',
                        options: const [
                          SegmentOption(value: false, label: 'Cards'),
                          SegmentOption(value: true, label: 'Table'),
                        ],
                        selected: asTable,
                        onChanged: (table) => unawaited(
                          OoTablePreferences.chooseMissionsView(table: table),
                        ),
                      ),
                    ),
                  ),
                ),
              ),
            ),
        ],
        if (waiting != null) SliverToBoxAdapter(child: waiting),
        if (board.demo && !phone) const SliverToBoxAdapter(child: DemoBanner()),
        if (board.error != null)
          SliverToBoxAdapter(
            child: ErrorBanner(
              apiOrigin: board.apiOrigin,
              onRetry: board.refresh,
            ),
          ),
        if (throughQuery(listRoute) != null && _throughError != null)
          SliverFillRemaining(
            child: OoEmptyState(
              key: const ValueKey('missions-chip-error'),
              icon: OoIconName.missions,
              title: 'Which Missions these are could not be read.',
              body: _throughError!,
              action: ('Try again', _readThrough),
            ),
          )
        else if (board.loading && board.runs.isEmpty)
          const SliverFillRemaining(
            hasScrollBody: false,
            child: Center(child: CircularProgressIndicator()),
          )
        else if (missions.isEmpty &&
            boardProblem(board, BoardSource.board) != null)
          SliverFillRemaining(child: boardProblem(board, BoardSource.board))
        else if (missions.isEmpty && listRoute.filtered)
          const SliverFillRemaining(
            hasScrollBody: false,
            child: EmptyFilter(text: 'No Missions match these filters.'),
          )
        else if (missions.isEmpty && board.error == null)
          SliverFillRemaining(
            child: EmptyBoard(
              operations: board.demo
                  ? const []
                  : [
                      for (final operation
                          in board.userSession?.operations ??
                              const <UserOperationAccess>[])
                        if (board.canCreateMission(operation.operationId))
                          operation.operationId,
                    ],
              onCreate: _openNewMission,
              onDraft: widget.onDraftMission,
              operation: listRoute['operation_id'],
            ),
          )
        else if (missions.isEmpty && board.error != null)
          SliverFillRemaining(
            child: OoEmptyState(
              icon: OoIconName.missions,
              title: 'Missions could not be read.',
              body: 'Universal Exports did not answer. The app keeps trying.',
              action: ('Try again', () => board.refresh()),
            ),
          )
        else if (table)
          SliverFillRemaining(
            child: MissionsTable(
              board: board,
              missions: missions,
              route: listRoute,
              onRoute: widget.onRoute,
              onDetails: _details,
              open: open,
            ),
          )
        else
          SliverPadding(
            padding: phone
                ? const EdgeInsets.fromLTRB(8, 4, 8, ooUnderAction)
                : const EdgeInsets.fromLTRB(24, 8, 24, 36),
            sliver: SliverList.separated(
              itemCount: missions.length,
              separatorBuilder: (_, _) => SizedBox(height: phone ? 6 : 12),
              itemBuilder: (context, index) {
                final mission = missions[index];
                return MissionCard(
                  mission: mission,
                  board: board,
                  desktopWindows: widget.desktopWindows,
                  selected:
                      open != null &&
                      open.operationId == mission.operationId &&
                      open.missionId == mission.missionId,
                  detailsFocus: _nodeFor(
                    mission.operationId,
                    mission.missionId,
                  ),
                  onDetails: () => _details(mission),
                  onSelectRun: showRunPane
                      ? (run) => setState(() => _selectedWebRun = run)
                      : null,
                );
              },
            ),
          ),
      ],
    );
    // A wide queue may be a table; the cards show each Mission's Runs, so they stay the
    // default, and a narrow queue always has them.
    return OoThumbAction(
      // An empty board has the button in its middle.
      action: phone && missions.isNotEmpty ? create : null,
      child: LayoutBuilder(
        builder: (context, box) => ValueListenableBuilder<bool>(
          valueListenable: OoTablePreferences.missionsAsTable,
          builder: (context, asTable, _) =>
              boardViewFor(asTable && box.maxWidth >= OoBreakpoints.compact),
        ),
      ),
    );
  }

  /// Whether a phone shows the search of the Registry, which its icon opens.
  bool _registry = false;

  /// The phone's row: the Registry's search, the states with their counts and the doors behind
  /// the filter, and the sort.
  Widget _phoneTools(OoRoute listRoute, int count) {
    final counts = <String, int>{};
    for (final mission in board.missionGroups()) {
      counts.update(mission.state, (value) => value + 1, ifAbsent: () => 1);
    }
    final states = listRoute.states;
    final search = !board.demo && listRoute['compartment'] == null;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        OoToolRow(
          count: '$count ${count == 1 ? 'Mission' : 'Missions'}',
          tools: [
            if (search)
              IconButton(
                key: const ValueKey('open-search'),
                tooltip: 'Search the Registry',
                isSelected: _registry,
                onPressed: () => setState(() => _registry = !_registry),
                icon: const Icon(Icons.search),
              ),
            OoFilterMenu(
              compact: true,
              menuChildren: [
                for (final state in Vocabularies.current.boardStates.including(
                  counts.keys,
                ))
                  if ((counts[state] ?? 0) > 0 || states.contains(state))
                    CheckboxMenuButton(
                      key: ValueKey('missions-state-$state'),
                      value: states.contains(state),
                      onChanged: (on) => widget.onRoute(
                        listRoute.withField('state', [
                          for (final held in states)
                            if (held != state) held,
                          if (on ?? false) state,
                        ]),
                      ),
                      child: Text('$state ${counts[state] ?? 0}'),
                    ),
                const Divider(height: 1),
                for (final (key, label, field, word) in _doors)
                  CheckboxMenuButton(
                    key: ValueKey(key),
                    value: listRoute[field] == word,
                    onChanged: (on) => widget.onRoute(
                      listRoute.withField(field, on ?? false ? word : null),
                    ),
                    child: Text(label),
                  ),
              ],
            ),
            OoSortMenu(
              route: listRoute,
              onRoute: widget.onRoute,
              defaultLabel: 'Last updated, newest first',
            ),
          ],
          chips: [
            for (final key in listRoute.keys)
              if (key != 'tab' && key != 'section' && key != 'order')
                OoSetChip(
                  key: ValueKey('filter-$key'),
                  label: _doorLabel(listRoute, key),
                  onRemove: () => widget.onRoute(
                    key == 'sort'
                        ? listRoute.without('sort').without('order')
                        : listRoute.without(key),
                  ),
                ),
          ],
        ),
        if (search && _registry)
          MissionsSearch(
            board: board,
            route: listRoute,
            onRoute: widget.onRoute,
            open: true,
          ),
      ],
    );
  }

  /// A chip's words: a door by its own name, anything else as every page says it.
  static String _doorLabel(OoRoute route, String key) {
    for (final (_, label, field, word) in _doors) {
      if (field == key && route[key] == word) return label;
    }
    return routeFieldLabel(route, key);
  }

  static const _doors = [
    ('missions-chip-mine', 'Mine', 'mine', 'true'),
    ('missions-chip-moneypenny', 'Queued by Moneypenny', 'via', 'moneypenny'),
    ('missions-chip-assistant', 'Queued by an assistant', 'via', 'assistant'),
  ];

  /// "Mine", "Queued by Moneypenny" and "Queued by an assistant": which Missions the person
  /// typed or confirmed, and through which door each came. The gateway answers; the app only
  /// asks.
  Widget _throughChips(OoRoute listRoute) {
    Widget chip(String key, String label, String field, String word) =>
        FilterChip(
          key: ValueKey(key),
          label: Text(label),
          selected: listRoute[field] == word,
          onSelected: (on) =>
              widget.onRoute(listRoute.withField(field, on ? word : null)),
        );
    return Padding(
      padding: const EdgeInsets.fromLTRB(24, 0, 24, 4),
      child: Wrap(
        spacing: 8,
        runSpacing: 4,
        children: [
          for (final (key, label, field, word) in _doors)
            chip(key, label, field, word),
        ],
      ),
    );
  }

  /// "Also waiting: N held briefs · N Mission proposals" with a link to each, when the queue
  /// shows queued Missions and either is not zero; `null` otherwise.
  Widget? _alsoWaiting(BuildContext context, OoRoute listRoute) {
    if (!listRoute.states.contains('queued')) return null;
    final operation = listRoute['operation_id'];
    final held = board.heldBriefs
        .where((brief) => operation == null || brief.operationId == operation)
        .length;
    final proposals = board.missionProposals
        .where(
          (proposal) => operation == null || proposal.operationId == operation,
        )
        .length;
    if (held == 0 && proposals == 0) return null;
    final briefings = OoRoute(OoPage.briefings);
    OoRoute link(String tab) => operation == null
        ? briefings.withField('tab', tab)
        : briefings.withField('tab', tab).withField('operation_id', operation);
    final canOpen = widget.pages.contains(OoPage.briefings);
    return Padding(
      padding: const EdgeInsets.fromLTRB(24, 0, 24, 8),
      child: Wrap(
        crossAxisAlignment: WrapCrossAlignment.center,
        spacing: 8,
        children: [
          Text(
            'Also waiting:',
            style: Theme.of(context).textTheme.bodyMedium
                ?.copyWith(color: OoTokens.of(context).muted),
          ),
          TextButton(
            onPressed: canOpen ? () => widget.onRoute(link('held')) : null,
            child: Text('$held held ${held == 1 ? 'brief' : 'briefs'}'),
          ),
          const Text('·'),
          TextButton(
            onPressed: canOpen ? () => widget.onRoute(link('proposals')) : null,
            child: Text(
              '$proposals Mission ${proposals == 1 ? 'proposal' : 'proposals'}',
            ),
          ),
        ],
      ),
    );
  }
}
