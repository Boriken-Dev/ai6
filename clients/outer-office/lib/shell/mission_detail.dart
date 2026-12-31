import 'operation_names.dart';

import 'package:material_ui/material_ui.dart';

import '../controls/mission_actions.dart';
import '../issues/linked_issues.dart';
import '../reports/mission_reports.dart';
import '../reviews/mission_reviews.dart';
import '../main.dart';
import '../routes/oo_route.dart';
import '../theme/oo_theme.dart';
import '../theme/oo_icon.dart';
import '../charges/mission_attach.dart';
import 'mission_outcome.dart';
import 'mission_delete.dart';
import 'mission_rename.dart';
import 'mission_pending.dart';
import 'mission_verification.dart';
import 'missions_board.dart';
import 'oo_freshness.dart';
import 'oo_link.dart';
import 'oo_shell.dart';
import 'oo_document_view.dart';
import '../green_ink/green_ink_page.dart';
import '../timeline/timeline_page.dart';
import '../widgets/oo_entity_hub.dart';
import '../wire/vocabularies.dart';

/// The tabs of a Mission's hub this person may see, in order.
List<String> missionHubTabs(
  MissionBoard board,
  MissionGroup mission,
  List<OoPage> pages,
) {
  final operationId = mission.operationId;
  final live = MissionAttachSection(
    board: board,
    operationId: operationId,
    missionId: mission.missionId,
    state: mission.state,
  ).shown;
  return [
    'brief',
    if (live) 'live',
    'runs',
    if (Vocabularies.current.verdictStates.contains(mission.state))
      'verification',
    'review',
    'issues',
    if (pages.contains(OoPage.timeline) &&
        board.timelineOperations.contains(operationId))
      'timeline',
  ];
}

/// One Mission as a page: its handle, state and actions at the head, and tabs for its brief,
/// live Run, every Run with what it produced, verification, reviews, linked issues and
/// timeline, each with an address of its own (`tab=`).
///
/// Links go to routes; nothing here changes anything but the person's own click on an action.
class MissionDetail extends StatelessWidget {
  const MissionDetail({
    required this.board,
    required this.mission,
    required this.pages,
    required this.onRoute,
    required this.onOpenRun,
    required this.onClose,
    this.route = const OoRoute(OoPage.missions),
    super.key,
  });

  final MissionBoard board;
  final MissionGroup mission;

  /// A Missions route: `tab` picks the tab.
  final OoRoute route;

  /// The pages this person may open; a link goes only to one of these.
  final List<OoPage> pages;
  final ValueChanged<OoRoute> onRoute;
  final ValueChanged<RunSummary> onOpenRun;
  final VoidCallback onClose;

  @override
  Widget build(BuildContext context) {
    final tokens = OoTokens.of(context);
    final text = Theme.of(context).textTheme;
    final operationId = mission.operationId;
    final missionId = mission.missionId;
    final attempts =
        mission.registryHistory ?? board.history(operationId, missionId);
    final current = attempts.fold<MissionRunSummary?>(
      null,
      (latest, attempt) =>
          latest == null || attempt.number > latest.number ? attempt : latest,
    );
    final brief = board.missionBrief(operationId, missionId);
    final latest = mission.latest;
    final control = board.controls[(operationId, missionId)];
    final handle =
        mission.registryHandle ?? board.handleOf(operationId, missionId);
    final routeHere = route
        .withField('operation_id', operationId)
        .withField('mission_id', missionId);
    final waitingOnGreenInk =
        mission.reason == 'green-ink' &&
        board.greenInkOperations.contains(operationId);
    // What stands above the tabs. [embedded]: the whole page scrolls, so the request is drawn
    // in full and not in a box of its own.
    List<Widget> head({required bool embedded}) {
      final request = GreenInkPage(
        board: board,
        route: const OoRoute(OoPage.greenInk)
            .withField('operation_id', operationId)
            .withField('mission_id', missionId),
        onRoute: onRoute,
        embedded: embedded,
        heading: 'Waiting on green ink: decide it here',
      );
      return [
        OoEntityHeader(
          breadcrumb: [
            OoCrumb('Missions', onTap: onClose),
            OoCrumb(
              OperationNames.of(operationId),
              onTap: () => onRoute(OoLinkTo.operation(operationId)),
            ),
            OoCrumb(handle),
          ],
          icon: const OoIcon(OoIconName.missions),
          title: handle,
          id: handle == missionId ? null : missionId,
          chips: [
            Chip(
              key: const ValueKey('hub-state'),
              avatar: OoStateMark(mission.state, reason: mission.reason),
              label: Text(stateLine(mission.state, mission.reason)),
              visualDensity: VisualDensity.compact,
            ),
          ],
          actions: [
            RenameMissionButton(
              board: board,
              operationId: operationId,
              missionId: missionId,
            ),
            DeleteMissionButton(
              board: board,
              operationId: operationId,
              missionId: missionId,
              state: mission.state,
              runs: attempts.length,
              onDeleted: onClose,
            ),
            MissionActionsMenu(
              board: board,
              operationId: operationId,
              missionId: missionId,
              runs: mission.runs,
              state: mission.state,
            ),
          ],
        ),
        Padding(
          padding: const EdgeInsets.symmetric(horizontal: 24),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              if (mission.registryHandle != null)
                const Text('Loaded from the Registry.'),
              if (brief != null) MissionNameLine(brief: brief),
              OoTime(mission.updatedAt, prefix: 'Updated '),
              if (mission.pending case final pending?)
                MissionPendingNote(pending: pending)
              else if (mission.wait case final wait?)
                Text(
                  localTimes(wait.words),
                  key: const ValueKey('mission-wait'),
                  style: text.bodyMedium,
                )
              else if (latest != null)
                Text(
                  [
                    'State from',
                    if (current != null) 'Run ${current.number}',
                    latest.runId,
                  ].join(' · '),
                  style: text.bodySmall?.copyWith(color: tokens.muted),
                ),
              if (board.conversationTokens(operationId, missionId)
                  case final size?)
                Text(
                  'Conversation: $size tokens',
                  style: text.bodySmall?.copyWith(color: tokens.muted),
                ),
              if (control != null)
                Text(control.describe(), style: text.labelMedium),
            ],
          ),
        ),
        if (waitingOnGreenInk)
          Padding(
            padding: EdgeInsets.fromLTRB(
              embedded ? 8 : 24,
              8,
              embedded ? 8 : 24,
              0,
            ),
            child: Card(
              key: const ValueKey('hub-green-ink'),
              child: embedded ? request : SizedBox(height: 460, child: request),
            ),
          ),
      ];
    }

    final tabs = OoHubTabs(
      selected: route['tab'],
      onSelect: (tab) => onRoute(routeHere.withField('tab', tab)),
      tabs: [
        for (final tab in missionHubTabs(board, mission, pages))
          switch (tab) {
            'brief' => OoHubTab(
              tab,
              'Brief',
              ListView(
                padding: const EdgeInsets.all(24),
                children: [
                  OoDocumentView(
                    key: ValueKey(('brief', operationId, missionId)),
                    load: () => board.loadBriefDocument(operationId, missionId),
                    fallback: brief?.prompt,
                  ),
                ],
              ),
            ),
            'live' => OoHubTab(
              tab,
              'Live Run',
              ListView(
                padding: const EdgeInsets.all(24),
                children: [
                  MissionAttachSection(
                    key: ValueKey(('live', operationId, missionId)),
                    board: board,
                    operationId: operationId,
                    missionId: missionId,
                    state: mission.state,
                    agent: latest?.agent,
                  ),
                ],
              ),
            ),
            'runs' => OoHubTab(
              tab,
              'Runs',
              MissionRunsTab(
                board: board,
                mission: mission,
                attempts: attempts,
                pages: pages,
                onRoute: onRoute,
                onOpenRun: onOpenRun,
              ),
            ),
            'verification' => OoHubTab(
              tab,
              'Verification',
              ListView(
                padding: const EdgeInsets.all(24),
                children: [
                  if (mission.state == 'verifying')
                    MissionVerificationPanel(
                      key: ValueKey(('verifying', operationId, missionId)),
                      board: board,
                      operationId: operationId,
                      missionId: missionId,
                    ),
                  MissionOutcomeSection(
                    board: board,
                    operationId: operationId,
                    missionId: missionId,
                    state: mission.state,
                  ),
                ],
              ),
            ),
            'review' => OoHubTab(
              tab,
              'Review',
              ListView(
                padding: const EdgeInsets.all(24),
                children: [
                  MissionReviewsSection(
                    key: ValueKey(('reviews', operationId, missionId)),
                    board: board,
                    operationId: operationId,
                    missionId: missionId,
                  ),
                  if (board.reportScopes.contains(
                    'operation:$operationId',
                  )) ...[
                    const SizedBox(height: 16),
                    MissionReportsSection(
                      key: ValueKey(('reports', operationId, missionId)),
                      board: board,
                      missionId: missionId,
                      pages: pages,
                      onRoute: onRoute,
                    ),
                  ],
                ],
              ),
            ),
            'issues' => OoHubTab(
              tab,
              'Linked issues',
              ListView(
                padding: const EdgeInsets.all(24),
                children: [
                  LinkedIssuesSection(
                    key: ValueKey((operationId, missionId)),
                    board: board,
                    operationId: operationId,
                    missionId: missionId,
                  ),
                ],
              ),
            ),
            _ => OoHubTab(
              tab,
              'Timeline',
              OperationTimelinePage(
                board: board,
                route: const OoRoute(OoPage.timeline)
                    .withField('operation_id', operationId)
                    .withField('mission_id', missionId),
                onRoute: onRoute,
                refreshEvery: board.limits.refresh.timeline,
              ),
            ),
          },
      ],
    );

    // A box of the request's own above the tabs needs a tall page; a lower one scrolls as a
    // whole, with the tabs a screen high under the request.
    return FocusTraversalGroup(
      child: LayoutBuilder(
        builder: (context, page) {
          // The head and the box take about 780; the tabs need the rest.
          final scrolls = waitingOnGreenInk && page.maxHeight < 940;
          if (!scrolls) {
            return Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                ...head(embedded: false),
                Expanded(child: tabs),
              ],
            );
          }
          return NestedScrollView(
            key: const ValueKey('mission-scroll'),
            headerSliverBuilder: (context, _) => [
              SliverToBoxAdapter(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: head(embedded: true),
                ),
              ),
            ],
            // As high as the page from the start: the scroll view offers only the strip that
            // is in view yet, too low for a tab's own head.
            body: OverflowBox(
              alignment: Alignment.topCenter,
              minHeight: page.maxHeight,
              maxHeight: page.maxHeight,
              child: tabs,
            ),
          );
        },
      ),
    );
  }
}

/// Every Run of a Mission, newest first, each kept after a retry: where it ran, how it ended,
/// what it produced and its Agent's own last message.
class MissionRunsTab extends StatelessWidget {
  const MissionRunsTab({
    required this.board,
    required this.mission,
    required this.attempts,
    required this.pages,
    required this.onRoute,
    required this.onOpenRun,
    super.key,
  });

  final MissionBoard board;
  final MissionGroup mission;
  final List<MissionRunSummary> attempts;
  final List<OoPage> pages;
  final ValueChanged<OoRoute> onRoute;
  final ValueChanged<RunSummary> onOpenRun;

  @override
  Widget build(BuildContext context) {
    final tokens = OoTokens.of(context);
    final held = {for (final attempt in attempts) attempt.station};
    final unattached = [
      for (final run in mission.runs)
        if (!held.contains(run.stationId)) run,
    ];
    final newestFirst = [...attempts]
      ..sort((a, b) => b.number.compareTo(a.number));
    return ListView(
      padding: const EdgeInsets.all(24),
      children: [
        if (attempts.isEmpty)
          Text(
            'No run is recorded for this Mission.',
            style: TextStyle(color: tokens.muted),
          ),
        for (final attempt in newestFirst)
          MissionRunCard(
            board: board,
            operationId: mission.operationId,
            missionId: mission.missionId,
            attempt: attempt,
            wait: mission.wait,
            runs: [
              for (final run in mission.runs)
                if (run.stationId == attempt.station) run,
            ],
            pages: pages,
            onRoute: onRoute,
            onOpenRun: onOpenRun,
          ),
        if (unattached.isNotEmpty) ...[
          const SizedBox(height: 8),
          Text(
            attempts.isEmpty ? 'RUNS' : 'OTHER RUNS',
            style: ooSectionLabel(context),
          ),
          Wrap(
            spacing: 8,
            children: [
              for (final run in unattached)
                TextButton(
                  onPressed: () => onOpenRun(run),
                  child: Text('Open Run ${run.runId}'),
                ),
            ],
          ),
        ],
        if (mission.state == 'queued') ...[
          const SizedBox(height: 20),
          WhyItMayWait(board: board, operationId: mission.operationId),
        ],
      ],
    );
  }
}

/// One Run of a Mission with its results.
class MissionRunCard extends StatelessWidget {
  const MissionRunCard({
    required this.board,
    required this.operationId,
    required this.missionId,
    required this.attempt,
    required this.runs,
    required this.pages,
    required this.onRoute,
    required this.onOpenRun,
    this.wait,
    super.key,
  });

  final MissionBoard board;
  final String operationId;
  final String missionId;
  final MissionRunSummary attempt;

  /// What the Mission waits for, of this Run or another.
  final MissionWait? wait;

  /// The Runs the board holds on this run's Station.
  final List<RunSummary> runs;
  final List<OoPage> pages;
  final ValueChanged<OoRoute> onRoute;
  final ValueChanged<RunSummary> onOpenRun;

  @override
  Widget build(BuildContext context) {
    final tokens = OoTokens.of(context);
    final text = Theme.of(context).textTheme;
    final stations = OoRoute(OoPage.stations)
        .withField('station_id', attempt.station);
    final canLink = pages.contains(OoPage.stations);
    final runId = attempt.runId;
    // The Registry keeps the lease of a Run that waits for its check, and calls it active.
    final unchecked =
        (wait?.isCheck ?? false) && runId != null && wait?.runId == runId;
    return Card(
      key: ValueKey('run-card-${attempt.number}'),
      margin: const EdgeInsets.only(bottom: 8),
      child: Padding(
        padding: const EdgeInsets.all(14),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Text(
              [
                'Run ${attempt.number}',
                ?attempt.runId,
                unchecked ? endedUnchecked : attempt.status,
              ].join(' · '),
              style: text.titleSmall,
            ),
            Wrap(
              spacing: 8,
              children: [
                TextButton(
                  onPressed: canLink ? () => onRoute(stations) : null,
                  child: Text('Station ${attempt.station}'),
                ),
                if (attempt.theater case final theater?)
                  TextButton(
                    onPressed: canLink
                        ? () => onRoute(
                            stations
                                .withField('tab', 'theaters')
                                .withField('theater_id', theater),
                          )
                        : null,
                    child: Text('Theater $theater'),
                  ),
              ],
            ),
            if (attempt.route case final route?)
              Text(
                'Route $route',
                style: text.bodySmall?.copyWith(color: tokens.muted),
              ),
            if (attempt.lost case final lost?)
              Text(lost, style: text.bodySmall?.copyWith(color: tokens.muted)),
            for (final start in attempt.starts) ...[
              Text(
                'Started: ${start.describe()}',
                style: text.bodySmall?.copyWith(color: tokens.muted),
              ),
              if (start.oldBase case final old?)
                Text(old, style: text.bodySmall),
            ],
            Text(
              [?attempt.outcomeLabel, attempt.changesLabel].join(' · '),
              key: ValueKey('run-result-${attempt.number}'),
              style: text.bodyMedium,
            ),
            if (attempt.verdict case final verdict?)
              Text(verdict.describe(), style: text.bodySmall),
            if (attempt.checkpointBranch case final branch?)
              Text(
                'Checkpointed to branch $branch',
                key: ValueKey('run-branch-${attempt.number}'),
                style: text.bodySmall?.copyWith(color: tokens.muted),
              ),
            for (final deliverable in attempt.deliverables)
              Text('Deliverable: $deliverable', style: text.bodySmall),
            for (final evidence in attempt.evidence)
              Text(
                'Probe: ${evidence.deliverable} ${evidence.result}'
                '${evidence.detail.isEmpty ? '' : ' (${evidence.detail})'}',
                style: text.bodySmall?.copyWith(color: tokens.muted),
              ),
            if (runId != null &&
                (attempt.finalReport != null || attempt.state != null)) ...[
              const SizedBox(height: 8),
              Text(
                "Its Agent's last message, in its own words: not checked.",
                style: text.labelSmall?.copyWith(color: tokens.muted),
              ),
              OoDocumentView(
                key: ValueKey(('run-report', runId)),
                load: () =>
                    board.loadRunDocument(operationId, missionId, runId),
                fallback: attempt.finalReport,
              ),
            ],
            if (runId != null)
              DeleteRunButton(
                board: board,
                operationId: operationId,
                missionId: missionId,
                runId: runId,
                status: attempt.status,
              ),
            if (runs.isEmpty)
              Text(
                'No Run of this Mission is recorded on this Station.',
                style: text.bodySmall?.copyWith(color: tokens.muted),
              )
            else
              Wrap(
                spacing: 8,
                children: [
                  for (final run in runs)
                    TextButton(
                      onPressed: () => onOpenRun(run),
                      child: Text('Open Run ${run.runId}'),
                    ),
                ],
              ),
          ],
        ),
      ),
    );
  }
}

/// Why a queued Mission may not have started: what the Operation's placement preview rules
/// out now. The preview is per Operation, so it is titled as the Operation's and never
/// claims to be this Mission's; it is left out when the gateway answers that the person may
/// not see it.
class WhyItMayWait extends StatefulWidget {
  const WhyItMayWait({
    required this.board,
    required this.operationId,
    super.key,
  });

  final MissionBoard board;
  final String operationId;

  @override
  State<WhyItMayWait> createState() => _WhyItMayWaitState();
}

class _WhyItMayWaitState extends State<WhyItMayWait> {
  late Future<PlacementPreview> _preview = _load();

  Future<PlacementPreview> _load() =>
      widget.board.loadPlacementPreview(widget.operationId);

  @override
  void didUpdateWidget(WhyItMayWait oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.operationId != widget.operationId) _preview = _load();
  }

  @override
  Widget build(BuildContext context) {
    final tokens = OoTokens.of(context);
    final text = Theme.of(context).textTheme;
    return FutureBuilder<PlacementPreview>(
      future: _preview,
      builder: (context, snapshot) {
        if (snapshot.hasError) {
          if (snapshot.error is PlacementForbidden) {
            return const SizedBox.shrink();
          }
          return Text(
            'Placement could not be loaded.',
            style: TextStyle(color: tokens.muted),
          );
        }
        final preview = snapshot.data;
        if (preview == null) return const LinearProgressIndicator();
        return Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Text('WHY IT MAY WAIT', style: ooSectionLabel(context)),
            const SizedBox(height: 4),
            Text(
              'Placement for Operation ${OperationNames.of(widget.operationId)} now',
              style: text.titleSmall,
            ),
            const SizedBox(height: 6),
            if (preview.rejections.isEmpty)
              Text(
                'No Station, Theater or Agent is ruled out for this Operation now.',
                style: TextStyle(color: tokens.muted),
              ),
            for (final rejection in preview.rejections)
              Padding(
                padding: const EdgeInsets.only(bottom: 4),
                child: Text(
                  '${rejection.subject.isEmpty ? 'Any' : rejection.subject}: '
                  '${localTimes(rejection.reason)}',
                  style: text.bodySmall,
                ),
              ),
          ],
        );
      },
    );
  }
}
