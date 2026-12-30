import 'operation_names.dart';

import 'dart:async';

import 'package:material_ui/material_ui.dart';

import '../held/held_briefs_page.dart' show revealInvisible;
import '../settings/oo_config.dart';
import '../main.dart';
import '../stations/station_health.dart';
import '../theme/oo_decor.dart';
import '../theme/oo_icon.dart';
import '../theme/oo_theme.dart';
import '../timeline/timeline_page.dart';
import '../routes/oo_route.dart';
import 'attention_summary.dart';
import 'missions_board.dart';
import 'oo_freshness.dart';
import 'oo_link.dart';
import 'oo_shell.dart';
import 'top_bar.dart';
import '../widgets/oo_inline.dart';
import '../widgets/oo_search_field.dart';
import '../wire/vocabularies.dart';
import '../widgets/oo_phone.dart';
import '../routes/oo_filters.dart' show OoFilterMenu;

/// The command overview, all from what the board has loaded. Four columns, each a count that
/// opens its page with the list behind it under it: every Operation and every Station (each
/// searchable and filterable), the Missions waiting to run, and recent activity. Each list
/// scrolls inside its own panel, so the page does not grow with them. Below, what needs the
/// person's attention, without what a list above already shows. The theme's map is the page's
/// background.
class OverviewPage extends StatelessWidget {
  const OverviewPage({
    required this.board,
    required this.pages,
    required this.onOpen,
    required this.onRoute,
    this.activityEvery = RefreshSettings.defaultOverview,
    super.key,
  });

  final MissionBoard board;

  /// The pages this person may open; links go only to these.
  final List<OoPage> pages;
  final ValueChanged<OoPage> onOpen;

  /// Opens the page an attention item points to, with its filters.
  final ValueChanged<OoRoute> onRoute;

  /// How often Recent Activity is fetched again while shown; `null` only once.
  final Duration? activityEvery;

  /// The narrowest a stat tile reads well: its icon, count and a short label on one row.
  static const double statTileWidth = 230;

  /// The tallest a list panel grows before it scrolls, when the window gives no better guide.
  static const double listHeight = 340;

  /// The tallest the attention list grows before it scrolls.
  static const double attentionHeight = 420;

  // Sized by the width the page has, not the window's: a docked chat takes part of it.
  @override
  Widget build(BuildContext context) => LayoutBuilder(
    builder: (context, constraints) => _page(context, constraints),
  );

  Widget _page(BuildContext context, BoxConstraints box) {
    final width = box.maxWidth;
    final tokens = OoTokens.of(context);
    final text = Theme.of(context).textTheme;
    final phone = width < OoBreakpoints.phone;
    final missions = board.missionGroups();
    final active = missions.where((mission) => !mission.finished).toList();
    final working = active.where((mission) => mission.state == 'working');
    final stations = board.stationBoard.stations;
    final healths = [for (final station in stations) StationHealth.of(station)];
    final waiting = board.runs.where((run) => run.state == 'blocked').toList();
    final read = board.userSession;
    final operations = read?.operations ?? const [];
    // A profile never read is not an empty one: zero is said only after a read that held none.
    final profile = board.freshness(BoardSource.profile);
    final operationsReading = read == null
        ? profile == OoFreshness.loading
              ? _Reading.loading
              : _Reading.unread
        : profile == OoFreshness.stale || profile == OoFreshness.unavailable
        ? _Reading.stale
        : _Reading.live;
    final busyOperations = active.map((mission) => mission.operationId).toSet();
    final attention = attentionItems(board, tokens);
    // A dark Station and a held brief each have their home in a list above.
    bool homed(OoAttention item) =>
        item.kind == 'station_dark' &&
            stations.any((station) => station.stationId == item.subject) ||
        item.kind == 'held_brief' &&
            board.heldBriefs.any(
              (brief) => '${brief.operationId}:${brief.key}' == item.subject,
            );
    final open = [
      for (final item in attention)
        if (item.condition != AttentionCondition.historical && !homed(item))
          item,
    ];
    final past = [
      for (final item in attention)
        if (item.condition == AttentionCondition.historical) item,
    ];
    final elsewhere = attention.any(
      (item) => item.condition != AttentionCondition.historical && homed(item),
    );
    final gaps = attentionGaps(board);
    final muted = TextStyle(color: tokens.muted);

    final gap = phone ? 12.0 : 16.0;
    // Four columns, two, or one: never three and an orphan.
    final fit = ((width - gap) / (statTileWidth + gap)).floor();
    final columns = phone || fit < 2
        ? 1
        : fit >= 4
        ? 4
        : 2;
    final columnWidth = (width - 2 * gap - gap * (columns - 1)) / columns;
    // One row of four fills the window's height, the rest has a fixed bound; each list
    // scrolls inside it.
    final panelHeight = columns == 4 && box.hasBoundedHeight
        ? (box.maxHeight - 340).clamp(300.0, 640.0)
        : phone
        ? 420.0
        : listHeight;

    final operationsPanel = _OperationsPanel(
      board: board,
      missions: missions,
      maxHeight: panelHeight,
    );
    final stationsPanel = _StationsPanel(board: board, maxHeight: panelHeight);
    final activity = _RecentActivity(
      board: board,
      every: activityEvery,
      maxHeight: panelHeight,
      onOpen: pages.contains(OoPage.timeline)
          ? () => onOpen(OoPage.timeline)
          : null,
    );
    final upcoming = _Upcoming(
      board: board,
      missions: missions,
      maxHeight: panelHeight,
      onOpen: (page) => pages.contains(page) ? () => onOpen(page) : null,
    );
    final sections = [
      (
        _Stat(
          compact: phone,
          icon: OoIconName.operations,
          label: 'Operations',
          count: operations.length,
          reading: operationsReading,
          route: const OoRoute(OoPage.operations),
          detail: TextSpan(
            text: switch (operationsReading) {
              _Reading.loading => 'Reading your Operations',
              _Reading.unread => 'Could not read your Operations',
              _ =>
                '${operations.where((operation) => busyOperations.contains(operation.operationId)).length} with active Missions',
            },
            style: TextStyle(color: tokens.accent),
          ),
        ),
        operationsPanel,
      ),
      (
        _Stat(
          compact: phone,
          icon: OoIconName.stations,
          label: 'Stations',
          count: stations.length,
          route: const OoRoute(OoPage.stations),
          // Each count stays with its word; a line too long for the tile breaks before a dot.
          detail: TextSpan(
            children: [
              for (final (at, health)
                  in StationHealth.values.where(healths.contains).indexed) ...[
                if (at > 0) TextSpan(text: '\u00a0· ', style: muted),
                TextSpan(
                  text:
                      '${healths.where((each) => each == health).length}'
                      '\u00a0${health.label.toLowerCase()}',
                  style: TextStyle(color: health.color(tokens)),
                ),
              ],
              if (healths.isEmpty)
                TextSpan(text: 'none reported', style: muted),
            ],
          ),
          // Every state is named, on as many lines as that takes.
          detailLines: null,
        ),
        stationsPanel,
      ),
      (
        _Stat(
          compact: phone,
          icon: OoIconName.missions,
          label: 'Missions',
          count: active.length,
          route: OoLinkTo.missions(states: Vocabularies.current.activeStates),
          detail: TextSpan(
            children: [
              TextSpan(
                text: '${working.length} working',
                style: TextStyle(color: tokens.accent),
              ),
              TextSpan(
                text: ' · ${missions.length} on the board',
                style: muted,
              ),
            ],
          ),
        ),
        upcoming,
      ),
      (
        _Stat(
          compact: phone,
          icon: OoIconName.runs,
          label: 'Runs waiting',
          count: waiting.length,
          route: OoLinkTo.runs(state: 'blocked'),
          detail: TextSpan(
            text: 'of ${board.runs.length} Runs',
            style: TextStyle(
              color: waiting.isEmpty ? tokens.muted : tokens.warning,
            ),
          ),
        ),
        activity,
      ),
    ];
    final heading = Card(
      color: tokens.decorated
          ? tokens.surface.withValues(alpha: ooArtPanelOpacity)
          : null,
      child: Padding(
        padding: EdgeInsets.symmetric(horizontal: 16, vertical: 12),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Text(
              'AI6 / UNIVERSAL EXPORTS',
              style: ooSectionLabel(context).copyWith(fontSize: 11.5),
            ),
            const SizedBox(height: 4),
            Text(
              'Command overview',
              style: text.headlineSmall?.copyWith(fontWeight: FontWeight.w600),
            ),
          ],
        ),
      ),
    );
    // What needs a person stands apart from what is worth a look; the read's gaps and scope close the
    // last panel shown.
    final needsPerson = [
      for (final item in open)
        if (item.attention == Attention.needsPerson) item,
    ];
    final worthALook = [
      for (final item in open)
        if (item.attention != Attention.needsPerson) item,
    ];
    Widget attentionPanel(
      String title,
      List<OoAttention> items, {
      required bool last,
    }) => OoPanel(
      title: title,
      trailing: Text('${items.length}', style: text.titleMedium),
      child: ConstrainedBox(
        constraints: const BoxConstraints(maxHeight: attentionHeight),
        child: SingleChildScrollView(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              for (final item in items)
                _AttentionTile(
                  item: item,
                  phone: phone,
                  pages: pages,
                  onRoute: onRoute,
                ),
              if (last && gaps != null) Text(gaps, style: muted),
              if (last) _Checked(board: board),
            ],
          ),
        ),
      ),
    );
    final attentionFirst = [
      if (open.isEmpty)
        Card(
          child: Padding(
            padding: const EdgeInsets.all(20),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(
                  gaps != null
                      ? 'Nothing found in what loaded. $gaps'
                      : elsewhere
                      ? 'Nothing else needs a person or a look.'
                      : 'Nothing needs a person or a look.',
                ),
                _Checked(board: board),
              ],
            ),
          ),
        )
      else ...[
        if (needsPerson.isNotEmpty)
          attentionPanel(
            'NEEDS A PERSON',
            needsPerson,
            last: worthALook.isEmpty,
          ),
        if (needsPerson.isNotEmpty && worthALook.isNotEmpty)
          SizedBox(height: gap),
        if (worthALook.isNotEmpty)
          attentionPanel('WORTH A LOOK', worthALook, last: true),
      ],
    ];
    // A column, not a lazy list: Overview is a few panels, and every one of them is
    // built so search and screen readers see the whole page.
    return SingleChildScrollView(
      child: OoMapBackground(
        minBandHeight: phone ? 200 : 240,
        child: Padding(
          padding: EdgeInsets.fromLTRB(gap, gap, gap, 32),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              // A phone's bar has the page's name, and what needs a person comes first.
              if (phone) ...attentionFirst else heading,
              SizedBox(height: gap),
              for (var at = 0; at < sections.length; at += columns) ...[
                if (at > 0) SizedBox(height: gap),
                // The tiles of a row are one height, so the panels under them start level.
                IntrinsicHeight(
                  child: Row(
                    crossAxisAlignment: CrossAxisAlignment.stretch,
                    spacing: gap,
                    children: [
                      for (final (tile, _) in sections.skip(at).take(columns))
                        SizedBox(width: columnWidth, child: tile),
                    ],
                  ),
                ),
                SizedBox(height: gap / 2),
                Row(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  spacing: gap,
                  children: [
                    for (final (_, panel) in sections.skip(at).take(columns))
                      SizedBox(width: columnWidth, child: panel),
                  ],
                ),
              ],
              SizedBox(height: gap),
              if (!phone) ...attentionFirst,
              if (past.isNotEmpty) ...[
                SizedBox(height: gap),
                OoPanel(
                  title: 'PAST CONDITIONS',
                  trailing: Text('${past.length}', style: text.titleMedium),
                  child: ConstrainedBox(
                    constraints: const BoxConstraints(
                      maxHeight: attentionHeight,
                    ),
                    child: SingleChildScrollView(
                      child: Column(
                        children: [
                          for (final item in past)
                            _AttentionTile(
                              item: item,
                              phone: phone,
                              pages: pages,
                              onRoute: onRoute,
                            ),
                        ],
                      ),
                    ),
                  ),
                ),
              ],
            ],
          ),
        ),
      ),
    );
  }
}

/// A count that opens [route], the page filtered to what it counted.
/// How a stat's number was come by.
enum _Reading {
  /// Read on the last attempt.
  live,

  /// Not read yet: a spinner, never a zero.
  loading,

  /// The last attempt failed and an earlier read's number stays, marked.
  stale,

  /// Never read, and the last attempt failed.
  unread,
}

class _Stat extends StatelessWidget {
  const _Stat({
    required this.compact,
    required this.icon,
    required this.label,
    required this.count,
    required this.detail,
    required this.route,
    this.detailLines = 1,
    this.reading = _Reading.live,
  });

  final OoRoute route;

  /// A phone-sized page: a smaller tile.
  final bool compact;
  final OoIconName icon;
  final String label;
  final int count;
  final TextSpan detail;

  /// How many lines [detail] may take before it is cut; `null` never cuts it.
  final int? detailLines;

  /// Whether [count] was read, is the last read's after a failed one, or was not read.
  final _Reading reading;

  @override
  Widget build(BuildContext context) {
    final tokens = OoTokens.of(context);
    final text = Theme.of(context).textTheme;
    final open = OoLinks.opener(context, route);
    final number = text.headlineMedium?.copyWith(
      fontWeight: FontWeight.w600,
      height: 1.25,
    );
    final value = switch (reading) {
      _Reading.loading => SizedBox(
        height: 40,
        child: Align(
          alignment: Alignment.centerLeft,
          child: SizedBox.square(
            dimension: 24,
            child: CircularProgressIndicator(
              key: ValueKey('stat-loading-$label'),
              strokeWidth: 3,
            ),
          ),
        ),
      ),
      _Reading.unread => Text(
        'Not read',
        key: ValueKey('stat-unread-$label'),
        style: number?.copyWith(color: tokens.muted),
      ),
      _ => Row(
        crossAxisAlignment: CrossAxisAlignment.baseline,
        textBaseline: TextBaseline.alphabetic,
        children: [
          Text('$count', style: number),
          if (reading == _Reading.stale) ...[
            const SizedBox(width: 8),
            Text(
              'stale',
              key: ValueKey('stat-stale-$label'),
              style: text.labelMedium?.copyWith(color: tokens.danger),
            ),
          ],
        ],
      ),
    };
    return Card(
      clipBehavior: Clip.antiAlias,
      child: Semantics(
        link: open != null,
        label: switch (reading) {
          _Reading.loading => 'Loading $label',
          _Reading.unread => 'Open $label: not read',
          _Reading.stale => 'Open $label: $count, stale',
          _Reading.live => 'Open $label: $count',
        },
        child: InkWell(
          onTap: open,
          focusColor: tokens.accent.withValues(alpha: 0.2),
          child: Padding(
            padding: EdgeInsets.all(compact ? 12 : 16),
            child: Row(
              children: [
                OoTile(icon, size: compact ? 48 : 60),
                const SizedBox(width: 16),
                Expanded(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Text(
                        label,
                        style: text.labelLarge?.copyWith(color: tokens.muted),
                      ),
                      value,
                      Text.rich(
                        detail,
                        style: text.bodySmall,
                        maxLines: detailLines,
                        overflow: detailLines == null
                            ? null
                            : TextOverflow.ellipsis,
                      ),
                    ],
                  ),
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }
}

/// A card whose list scrolls inside it: the card is at most [maxHeight] tall, whatever the
/// list holds, and shorter when the list is.
class _ListCard extends StatelessWidget {
  const _ListCard({
    required this.maxHeight,
    required this.body,
    this.title,
    this.trailing,
    this.header,
  });

  final double maxHeight;
  final String? title;
  final Widget? trailing;

  /// What stays above the list: a search field and its filters.
  final Widget? header;

  /// The list, a shrink-wrapped scrolling view.
  final Widget body;

  @override
  Widget build(BuildContext context) => Card(
    child: ConstrainedBox(
      // Large text grows the panel with it, so the header never crowds the list out.
      constraints: BoxConstraints(
        maxHeight:
            maxHeight *
            MediaQuery.textScalerOf(context).scale(1).clamp(1.0, 3.0),
      ),
      child: Padding(
        padding: const EdgeInsets.all(16),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            if (title != null || trailing != null)
              Row(
                children: [
                  Expanded(
                    child: Semantics(
                      header: true,
                      child: Text(title ?? '', style: ooSectionLabel(context)),
                    ),
                  ),
                  ?trailing,
                ],
              ),
            if (title != null || trailing != null) const SizedBox(height: 12),
            ?header,
            Flexible(child: body),
          ],
        ),
      ),
    ),
  );
}

/// One row of a filtered list: [search] is what the search field matches, [group] the filter it
/// belongs to.
class _Entry {
  const _Entry({required this.search, required this.group, required this.row});

  final String search;
  final String group;
  final Widget row;
}

/// Every entry of a list, scrolling inside its card, with a search field and one filter chip
/// per group, each counting what it holds.
class _FilteredList extends StatefulWidget {
  const _FilteredList({
    required this.noun,
    required this.entries,
    required this.filters,
    required this.empty,
    required this.maxHeight,
  });

  /// What the list holds, plural: `Operations`.
  final String noun;
  final List<_Entry> entries;

  /// The group keys with their labels, in the order the chips show them; `All` comes first.
  final List<(String, String)> filters;

  /// Said when there are no entries at all.
  final String empty;
  final double maxHeight;

  @override
  State<_FilteredList> createState() => _FilteredListState();
}

class _FilteredListState extends State<_FilteredList> {
  String _query = '';
  final _search = TextEditingController();
  final _focus = FocusNode();

  @override
  void dispose() {
    _search.dispose();
    _focus.dispose();
    super.dispose();
  }

  String? _group;

  @override
  Widget build(BuildContext context) {
    final tokens = OoTokens.of(context);
    final entries = widget.entries;
    if (entries.isEmpty) {
      return _ListCard(
        maxHeight: widget.maxHeight,
        body: Text(widget.empty, style: TextStyle(color: tokens.muted)),
      );
    }
    final query = _query.trim().toLowerCase();
    // A filter can leave the list's filters while it is the chosen one.
    final chosen = widget.filters.any((filter) => filter.$1 == _group)
        ? _group
        : null;
    final shown = [
      for (final entry in entries)
        if ((chosen == null || entry.group == chosen) &&
            (query.isEmpty || entry.search.toLowerCase().contains(query)))
          entry,
    ];
    int count(String? group) => group == null
        ? entries.length
        : entries.where((entry) => entry.group == group).length;
    final phone = onPhone(context);
    void look(String value) => setState(() => _query = value);
    final groups = [(null, 'All'), ...widget.filters];
    return _ListCard(
      maxHeight: widget.maxHeight,
      header: phone
          ? OoToolRow(
              count: '${shown.length} ${widget.noun}',
              search: OoToolSearch(
                fieldKey: ValueKey('overview-search-${widget.noun}'),
                hint: 'Search ${widget.noun}',
                controller: _search,
                focusNode: _focus,
                onChanged: look,
                onSubmitted: look,
                onClear: () {
                  _search.clear();
                  look('');
                },
              ),
              tools: [
                OoFilterMenu(
                  compact: true,
                  menuChildren: [
                    for (final (key, label) in groups)
                      CheckboxMenuButton(
                        value: chosen == key,
                        closeOnActivate: true,
                        onChanged: (_) => setState(() => _group = key),
                        child: Text('$label  ${count(key)}'),
                      ),
                  ],
                ),
              ],
              chips: [
                if (chosen != null)
                  OoSetChip(
                    label: widget.filters
                        .firstWhere((filter) => filter.$1 == chosen)
                        .$2,
                    onRemove: () => setState(() => _group = null),
                  ),
              ],
            )
          : Padding(
              padding: const EdgeInsets.only(bottom: 10),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  OoSearchField(
                    fieldKey: ValueKey('overview-search-${widget.noun}'),
                    hint: 'Search ${widget.noun}',
                    onChanged: (value) => setState(() => _query = value),
                  ),
                  const SizedBox(height: 8),
                  // One line, scrolled sideways: the chips never take the list's height.
                  SingleChildScrollView(
                    scrollDirection: Axis.horizontal,
                    child: Row(
                      children: [
                        for (final (key, label) in [
                          (null, 'All'),
                          for (final (key, label) in widget.filters)
                            (key, label),
                        ])
                          Padding(
                            padding: const EdgeInsets.only(right: 6),
                            child: ChoiceChip(
                              label: Text('$label  ${count(key)}'),
                              selected: chosen == key,
                              onSelected: (_) => setState(() => _group = key),
                            ),
                          ),
                      ],
                    ),
                  ),
                ],
              ),
            ),
      body: shown.isEmpty
          ? Padding(
              padding: const EdgeInsets.symmetric(vertical: 8),
              child: Text(
                'No ${widget.noun} match.',
                style: TextStyle(color: tokens.muted),
              ),
            )
          : ListView.builder(
              key: ValueKey('overview-list-${widget.noun}'),
              shrinkWrap: true,
              itemCount: shown.length,
              itemBuilder: (context, index) => shown[index].row,
            ),
    );
  }
}

/// The status dot of a list row of two lines or more, beside its name.
class _ListDot extends StatelessWidget {
  const _ListDot(this.color);

  final Color color;

  @override
  Widget build(BuildContext context) => Padding(
    // A phone's tap target sets the name lower.
    padding: EdgeInsets.only(
      top: MediaQuery.sizeOf(context).width < OoBreakpoints.phone ? 20 : 6,
    ),
    child: OoStatusDot(color),
  );
}

/// Every Operation the person can see, with a status dot read from its Missions' filed
/// dispositions and the share of its settled Missions that succeeded, searchable by name and
/// filterable by status.
class _OperationsPanel extends StatelessWidget {
  const _OperationsPanel({
    required this.board,
    required this.missions,
    required this.maxHeight,
  });

  final MissionBoard board;
  final List<MissionGroup> missions;
  final double maxHeight;

  @override
  Widget build(BuildContext context) {
    final byOperation = <String, List<MissionGroup>>{};
    for (final mission in missions) {
      (byOperation[mission.operationId] ??= []).add(mission);
    }
    final operations = board.userSession?.operations ?? const [];
    return _FilteredList(
      noun: 'Operations',
      maxHeight: maxHeight,
      empty: 'No Operations you can see. A controller grants access to Operations.',
      filters: const [
        ('attention', 'Needs a look'),
        ('active', 'Active'),
        ('idle', 'Idle'),
        ('unknown', 'Unknown'),
      ],
      entries: [
        for (final operation in operations)
          _operationEntry(
            context,
            operation.operationId,
            byOperation[operation.operationId] ?? const [],
          ),
      ],
    );
  }

  _Entry _operationEntry(
    BuildContext context,
    String operationId,
    List<MissionGroup> own,
  ) {
    final tokens = OoTokens.of(context);
    final text = Theme.of(context).textTheme;
    final total = own.length;
    final settled = own.where(
      (mission) => mission.badge == MissionBadge.settled,
    );
    final succeeded = settled
        .where((mission) => mission.disposition?.succeeded ?? false)
        .length;
    final badges = [for (final mission in own) mission.badge];
    final (color, status, group) = badges.contains(MissionBadge.attention)
        ? (tokens.warning, 'needs a look', 'attention')
        : badges.contains(MissionBadge.active)
        ? (tokens.success, 'active', 'active')
        : badges.contains(MissionBadge.unknown)
        ? (tokens.muted, 'unknown', 'unknown')
        : (tokens.muted, 'idle', 'idle');
    final progress = settled.isEmpty
        ? 'no Mission settled yet'
        : '$succeeded of ${settled.length} settled Missions succeeded';
    final name = OperationNames.of(operationId);
    return _Entry(
      search: '$operationId $name',
      group: group,
      row: Padding(
        padding: const EdgeInsets.only(bottom: 14),
        child: Row(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            _ListDot(color),
            const SizedBox(width: 12),
            Expanded(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  Align(
                    alignment: Alignment.centerLeft,
                    child: OoLink(
                      'Operation $name',
                      route: OoLinkTo.operation(operationId),
                      style: text.titleSmall,
                    ),
                  ),
                  Text(
                    total == 0
                        ? '$status · no Missions yet'
                        : '$status · $progress',
                    style: text.bodySmall?.copyWith(color: tokens.muted),
                  ),
                  const SizedBox(height: 6),
                  ClipRRect(
                    borderRadius: BorderRadius.circular(3),
                    child: LinearProgressIndicator(
                      value: settled.isEmpty ? 0 : succeeded / settled.length,
                      minHeight: 5,
                      color: color == tokens.muted ? tokens.accent : color,
                      backgroundColor: tokens.border,
                      semanticsLabel: 'Operation $name: $progress',
                    ),
                  ),
                ],
              ),
            ),
          ],
        ),
      ),
    );
  }
}

/// Every Station the person can see, searchable by name and filterable by whether it is up.
class _StationsPanel extends StatelessWidget {
  const _StationsPanel({required this.board, required this.maxHeight});

  final MissionBoard board;
  final double maxHeight;

  @override
  Widget build(BuildContext context) {
    final tokens = OoTokens.of(context);
    final text = Theme.of(context).textTheme;
    return _FilteredList(
      noun: 'Stations',
      maxHeight: maxHeight,
      empty: 'No Station reports to this account yet.',
      filters: [
        for (final health in StationHealth.values)
          if (board.stationBoard.stations.any(
            (station) => StationHealth.of(station) == health,
          ))
            (health.name, health.label),
      ],
      entries: [
        for (final station in board.stationBoard.stations)
          _stationEntry(station, tokens, text),
      ],
    );
  }

  _Entry _stationEntry(
    StationSummary station,
    OoTokens tokens,
    TextTheme text,
  ) {
    final health = StationHealth.of(station);
    return _Entry(
      search: station.stationId,
      group: health.name,
      row: Padding(
        key: ValueKey('overview-station-${station.stationId}'),
        padding: const EdgeInsets.only(bottom: 14),
        child: Row(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            _ListDot(health.color(tokens)),
            const SizedBox(width: 12),
            Expanded(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  Align(
                    alignment: Alignment.centerLeft,
                    child: OoLink(
                      station.stationId,
                      route: OoLinkTo.station(station.stationId),
                      semanticLabel: 'Open Station ${station.stationId}',
                      style: text.titleSmall,
                    ),
                  ),
                  Text(
                    [
                      if (station.headquarters) 'HQS',
                      // Every state but a whole one is named, since the dot is only a
                      // colour.
                      if (health != StationHealth.online)
                        health.word.toLowerCase(),
                      if (station.healthy)
                        '${station.running} of ${station.capacity} running',
                    ].join(' · '),
                    style: text.bodySmall?.copyWith(
                      color: health == StationHealth.online
                          ? tokens.muted
                          : health.color(tokens),
                    ),
                  ),
                ],
              ),
            ),
          ],
        ),
      ),
    );
  }
}

/// The newest activity across the Operations whose timeline the person may read.
class _RecentActivity extends StatefulWidget {
  const _RecentActivity({
    required this.board,
    required this.every,
    required this.maxHeight,
    required this.onOpen,
  });

  final MissionBoard board;
  final Duration? every;
  final double maxHeight;
  final VoidCallback? onOpen;

  @override
  State<_RecentActivity> createState() => _RecentActivityState();
}

class _RecentActivityState extends State<_RecentActivity> {
  // A page of one Operation's timeline, the most the panel holds.
  int get _shown => widget.board.limits.pages.timeline;
  List<TimelineItemSummary>? _items;
  bool _failed = false;
  Timer? _timer;

  @override
  void initState() {
    super.initState();
    unawaited(_load());
    if (widget.every case final every?) {
      _timer = Timer.periodic(every, (_) {
        if (widget.board.visible) unawaited(_load());
      });
    }
  }

  @override
  void dispose() {
    _timer?.cancel();
    super.dispose();
  }

  Future<void> _load() async {
    final operations = widget.board.timelineOperations;
    if (operations.isEmpty) return;
    var failed = false;
    final pages = await Future.wait([
      for (final operation in operations)
        widget.board
            .loadTimeline(operationId: operation, limit: _shown)
            .then<List<TimelineItemSummary>>((page) => page.items)
            .catchError((Object _) {
              failed = true;
              return const <TimelineItemSummary>[];
            }),
    ]);
    if (!mounted) return;
    final items = [for (final page in pages) ...page]
      ..sort((left, right) => right.at.compareTo(left.at));
    setState(() {
      _items = items.take(_shown).toList();
      _failed = failed && items.isEmpty;
    });
  }

  @override
  Widget build(BuildContext context) {
    final tokens = OoTokens.of(context);
    final text = Theme.of(context).textTheme;
    final items = _items;
    final Widget body;
    if (widget.board.timelineOperations.isEmpty) {
      body = Text(
        'Your account does not read any Operation\'s timeline.',
        style: TextStyle(color: tokens.muted),
      );
    } else if (_failed) {
      body = Text(
        'Recent activity could not be loaded.',
        style: TextStyle(color: tokens.muted),
      );
    } else if (items == null) {
      body = const LinearProgressIndicator();
    } else if (items.isEmpty) {
      body = Text(
        'No activity yet. It shows here once a Mission runs.',
        style: TextStyle(color: tokens.muted),
      );
    } else {
      body = ListView(
        shrinkWrap: true,
        children: [
          for (final item in items)
            Padding(
              padding: const EdgeInsets.only(bottom: 12),
              child: Row(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  SizedBox(
                    width: 84,
                    child: OoTime(
                      item.at,
                      style: text.labelMedium?.copyWith(color: tokens.muted),
                    ),
                  ),
                  OoDuotone(timelineKindIcon(item.kind), size: 26),
                  const SizedBox(width: 12),
                  Expanded(
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        Text(
                          timelineSentence(item.action),
                          style: text.bodyMedium,
                        ),
                        OoLinkLine(item.names),
                      ],
                    ),
                  ),
                ],
              ),
            ),
        ],
      );
    }
    return _ListCard(
      maxHeight: widget.maxHeight,
      title: 'RECENT ACTIVITY',
      trailing: widget.onOpen == null
          ? null
          : TextButton(onPressed: widget.onOpen, child: const Text('View all')),
      body: body,
    );
  }
}

/// The icon of a timeline item of [kind].
OoIconName timelineKindIcon(String kind) => switch (kind) {
  'lifecycle' => OoIconName.missions,
  'control' => OoIconName.resume,
  'cable' => OoIconName.cable,
  'sleeper' => OoIconName.sleeper,
  _ => OoIconName.audit,
};

const _months = [
  'Jan',
  'Feb',
  'Mar',
  'Apr',
  'May',
  'Jun',
  'Jul',
  'Aug',
  'Sep',
  'Oct',
  'Nov',
  'Dec',
];

DateTime _local(double seconds) =>
    DateTime.fromMillisecondsSinceEpoch((seconds * 1000).round()).toLocal();

/// The Missions waiting to run: queued Missions on the board, oldest first, then briefs
/// vetting holds for review. A queued Mission is one a Station has queued, one waiting for a
/// place or retrying its start, or a brief no Station has taken, each with why.
class _Upcoming extends StatelessWidget {
  const _Upcoming({
    required this.board,
    required this.missions,
    required this.maxHeight,
    required this.onOpen,
  });

  final MissionBoard board;
  final List<MissionGroup> missions;
  final double maxHeight;
  final VoidCallback? Function(OoPage page) onOpen;

  @override
  Widget build(BuildContext context) {
    final tokens = OoTokens.of(context);
    final text = Theme.of(context).textTheme;
    double? queuedAt(MissionGroup mission) => mission.updatedAt;
    final now = ooClock().millisecondsSinceEpoch / 1000;
    final queued =
        missions.where((mission) => mission.state == 'queued').toList()
          ..sort((left, right) {
            final a = queuedAt(left) ?? double.infinity;
            final b = queuedAt(right) ?? double.infinity;
            return a.compareTo(b);
          });
    final rows = <Widget>[
      for (final mission in queued)
        _UpcomingRow(
          kind: switch (mission.pending) {
            PendingMission(station: null) => 'Unplaced brief',
            PendingMission(kind: 'retrying') => 'Mission retrying its start',
            PendingMission(kind: 'waiting') => 'Mission waiting for a place',
            PendingMission(kind: 'needs_person') => 'Mission needs a person',
            _ => 'Queued Mission',
          },
          at: queuedAt(mission),
          color: tokens.accent,
          title:
              'Mission ${board.handleOf(mission.operationId, mission.missionId)}',
          route: OoLinkTo.mission(mission.operationId, mission.missionId),
          detail: [
            ?board.missionBrief(mission.operationId, mission.missionId)?.name,
            'Operation ${OperationNames.of(mission.operationId)}',
            ?mission.pending?.name,
            mission.pending?.describe(now) ?? 'queued',
            if (mission.pending?.reason case final reason?) localTimes(reason),
            ?mission.pending?.agent,
            ?board
                .missionBrief(mission.operationId, mission.missionId)
                ?.agentId,
            ?board.missionBrief(mission.operationId, mission.missionId)?.roleId,
            if (board
                    .missionBrief(mission.operationId, mission.missionId)
                    ?.sourceIssue
                case final issue?)
              'from $issue',
          ].join(' · '),
        ),
      for (final brief in board.heldBriefs)
        _UpcomingRow(
          kind: 'Held brief',
          at: brief.heldAt,
          color: tokens.warning,
          title: revealInvisible(brief.title),
          route: OoLinkTo.heldBrief(brief.operationId, brief.key),
          detail:
              'Operation ${OperationNames.of(brief.operationId)} · held for review',
        ),
    ];
    final briefings = onOpen(OoPage.briefings);
    return _ListCard(
      maxHeight: maxHeight,
      title: 'UPCOMING',
      trailing: board.heldBriefs.isNotEmpty && briefings != null
          ? TextButton(onPressed: briefings, child: const Text('Review'))
          : null,
      body: rows.isEmpty
          ? Text(
              'No Mission is waiting to run. Queued Missions and held briefs show here.',
              style: text.bodyMedium?.copyWith(color: tokens.muted),
            )
          : ListView(shrinkWrap: true, children: rows),
    );
  }
}

class _UpcomingRow extends StatelessWidget {
  const _UpcomingRow({
    required this.kind,
    required this.at,
    required this.color,
    required this.title,
    required this.detail,
    required this.route,
  });

  final OoRoute route;

  /// What the row is: `Queued Mission` or `Held brief`.
  final String kind;

  /// When it was queued or held, as Unix seconds, when the data says.
  final double? at;
  final Color color;
  final String title;
  final String detail;

  @override
  Widget build(BuildContext context) {
    final tokens = OoTokens.of(context);
    final text = Theme.of(context).textTheme;
    final date = at == null ? null : _local(at!);
    return Padding(
      padding: const EdgeInsets.only(bottom: 12),
      child: IntrinsicHeight(
        child: Row(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Container(
              width: 50,
              padding: const EdgeInsets.symmetric(vertical: 6),
              decoration: BoxDecoration(
                color: tokens.raised,
                borderRadius: BorderRadius.circular(8),
                border: Border.all(color: tokens.border),
              ),
              child: date == null
                  ? Center(
                      child: Text(
                        '—',
                        style: TextStyle(color: tokens.muted),
                        semanticsLabel: 'no date',
                      ),
                    )
                  : Column(
                      mainAxisAlignment: MainAxisAlignment.center,
                      children: [
                        Text(
                          _months[date.month - 1].toUpperCase(),
                          style: text.labelSmall?.copyWith(color: tokens.muted),
                        ),
                        Text('${date.day}', style: text.titleMedium),
                      ],
                    ),
            ),
            const SizedBox(width: 10),
            Container(
              width: 3,
              decoration: BoxDecoration(
                color: color,
                borderRadius: BorderRadius.circular(2),
              ),
            ),
            const SizedBox(width: 10),
            Expanded(
              child: Column(
                mainAxisAlignment: MainAxisAlignment.center,
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(
                    kind,
                    style: text.labelSmall?.copyWith(color: tokens.muted),
                  ),
                  OoLink(
                    title,
                    route: route,
                    maxLines: 1,
                    style: text.bodyMedium,
                  ),
                  Text(
                    detail,
                    maxLines: 4,
                    overflow: TextOverflow.ellipsis,
                    style: text.bodySmall?.copyWith(color: tokens.muted),
                  ),
                ],
              ),
            ),
          ],
        ),
      ),
    );
  }
}

/// One attention item: what it is, whether it still holds, what was checked and when, with
/// the button that opens the page that deals with it.
class _AttentionTile extends StatelessWidget {
  const _AttentionTile({
    required this.item,
    required this.phone,
    required this.pages,
    required this.onRoute,
  });

  final OoAttention item;
  final bool phone;
  final List<OoPage> pages;
  final ValueChanged<OoRoute> onRoute;

  @override
  Widget build(BuildContext context) {
    final tokens = OoTokens.of(context);
    final muted = TextStyle(color: tokens.muted);
    final status = attentionStatus(item);
    final openable = pages.contains(item.route.page);
    return ListTile(
      contentPadding: EdgeInsets.zero,
      leading: IconTheme.merge(
        data: IconThemeData(color: item.color),
        child: OoIcon(item.icon),
      ),
      title: Text(
        item.text,
        maxLines: phone ? 3 : 2,
        overflow: TextOverflow.ellipsis,
      ),
      subtitle: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          if (status != null)
            Text(
              status,
              style: TextStyle(
                color: tokens.warning,
                fontWeight: FontWeight.w600,
              ),
            ),
          if (item.detail case final detail?)
            OoInline(detail, maxLines: 3, overflow: TextOverflow.ellipsis),
          OoTime(item.at),
          // A phone says it once, under the panel.
          if (!phone)
            Wrap(
              crossAxisAlignment: WrapCrossAlignment.center,
              children: [
                Text('Checked ${item.scope} ', style: muted),
                OoTime(item.checkedAt),
              ],
            ),
          if (item.editor case final editor? when pages.contains(editor.page))
            Align(
              alignment: Alignment.centerLeft,
              child: TextButton(
                key: Key('attention-editor-${item.scope}'),
                onPressed: () => onRoute(editor),
                child: const Text('Review the Station records'),
              ),
            ),
        ],
      ),
      trailing: openable && !phone
          ? TextButton(
              onPressed: () => onRoute(item.route),
              child: Text('Open ${item.route.page.label}'),
            )
          : null,
      onTap: openable && phone ? () => onRoute(item.route) : null,
    );
  }
}

/// The scope the attention summary covered and when it was made, so a quiet page still says
/// what it looked at.
class _Checked extends StatelessWidget {
  const _Checked({required this.board});

  final MissionBoard board;

  @override
  Widget build(BuildContext context) {
    final summary = board.attention;
    if (summary == null) return const SizedBox.shrink();
    final muted = TextStyle(color: OoTokens.of(context).muted);
    return Padding(
      padding: const EdgeInsets.only(top: 8),
      child: Wrap(
        crossAxisAlignment: WrapCrossAlignment.center,
        children: [
          Text('Checked ${summary.scopeLabel} ', style: muted),
          OoTime(summary.checkedAt),
          if (summary.hidden case final hidden?)
            Text('. $hidden', style: muted),
        ],
      ),
    );
  }
}
