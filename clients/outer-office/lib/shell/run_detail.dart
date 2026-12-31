import 'dart:async';

import 'package:caney/caney.dart' show ListDetail;
import 'package:flutter/scheduler.dart' show SchedulerBinding;
import 'package:material_ui/material_ui.dart';

import '../green_ink/green_ink_page.dart';
import '../main.dart';
import '../routes/oo_route.dart';
import '../theme/oo_icon.dart';
import '../theme/oo_tokens.dart';
import '../widgets/oo_copy.dart';
import '../theme/oo_theme.dart' show OoOverPage;
import 'attention_summary.dart';
import 'missions_board.dart';
import 'oo_freshness.dart';
import 'oo_link.dart';
import 'oo_shell.dart';
import 'operation_names.dart';
import 'runs_page.dart' show RunGroup, groupRuns;

/// The open Run's menu: its ID and, where the app can, its own window. Where no breadcrumb is
/// drawn, [onRoute] and [pages] make it open what the breadcrumb linked.
class RunMenu extends StatelessWidget {
  const RunMenu({
    required this.run,
    this.onOpenWindow,
    this.board,
    this.onRoute,
    this.pages = const [],
    this.desktopWindows = false,
    super.key,
  });

  final RunSummary run;
  final VoidCallback? onOpenWindow;

  /// What a window of the Run reads, for [desktopWindows].
  final MissionBoard? board;
  final ValueChanged<OoRoute>? onRoute;
  final List<OoPage> pages;
  final bool desktopWindows;

  @override
  Widget build(BuildContext context) {
    final open = switch (board) {
      final board? when desktopWindows => () => openRunWindow(
        context,
        run,
        board,
      ),
      _ => onOpenWindow,
    };
    return MenuAnchor(
      menuChildren: [
        const OoOverPage(),
        MenuItemButton(
          onPressed: () => unawaited(
            copyToClipboard(
              context,
              run.runId,
              done: 'Copied the Run ID.',
              what: 'the Run ID',
            ),
          ),
          child: const Text('Copy Run ID'),
        ),
        if (onRoute case final onRoute?)
          for (final (words, route) in [
            ('Open Mission', OoLinkTo.mission(run.operationId, run.missionId)),
            ('Open Operation', OoLinkTo.operation(run.operationId)),
          ])
            if (pages.contains(route.page))
              MenuItemButton(
                onPressed: () => onRoute(route),
                child: Text(words),
              ),
        if (open != null)
          MenuItemButton(
            onPressed: open,
            child: const Text('Open in its own window'),
          ),
      ],
      builder: (context, controller, _) => IconButton(
        tooltip: 'Run menu',
        onPressed: () =>
            controller.isOpen ? controller.close() : controller.open(),
        icon: const Icon(Icons.more_vert),
      ),
    );
  }
}

/// An open Run: where it is, why it waits, the request it holds (the same card as on Green Ink,
/// with "Review and sign…"), and under it its prompts, Terminal and Context.
///
/// It stands beside the list of Runs where the page has room and is a page of its own below
/// that, which Back leaves for the list as it was. After a decision it is the same Run again,
/// with what is known: that it was recorded, never that the step worked, which the Run tells.
class RunDetail extends StatefulWidget {
  const RunDetail({
    required this.run,
    required this.board,
    required this.onRoute,
    required this.onOpenRun,
    required this.onClose,
    this.full = false,
    this.onToggleFull,
    this.onOpenWindow,
    this.filed = false,
    this.underBar = false,
    super.key,
  });

  final RunSummary run;
  final MissionBoard board;
  final ValueChanged<OoRoute> onRoute;

  /// Opens another Run in this one's place.
  final ValueChanged<RunSummary> onOpenRun;

  /// Back to the list.
  final VoidCallback onClose;

  /// Whether the Run has the whole page, though the list would fit beside it.
  final bool full;
  final VoidCallback? onToggleFull;

  /// Opens the Run in a window of its own, where the app can.
  final VoidCallback? onOpenWindow;

  /// Whether the Run came from the Registry because the board does not hold it.
  final bool filed;

  /// Whether the bar above names the Run and holds Back and its menu, as on a phone: the Run
  /// draws no heading of its own.
  final bool underBar;

  @override
  State<RunDetail> createState() => _RunDetailState();
}

class _RunDetailState extends State<RunDetail> {
  Future<GreenInkRequestSummary?>? _request;
  String? _requestFor;
  ({GreenInkOutcome outcome, GreenInkRequestSummary request})? _recorded;
  final _recordedFocus = FocusNode(debugLabel: 'recorded');

  /// The next Run that waited for a person when this one was decided: offered, never opened.
  RunSummary? _next;

  @override
  void dispose() {
    _recordedFocus.dispose();
    super.dispose();
  }

  /// Whether the Run holds a request for green ink: blocked on it.
  static bool _holdsRequest(RunSummary run) =>
      run.state == 'blocked' && run.reason == 'green-ink';

  /// The request of [run], read again when what the Run is changes.
  Future<GreenInkRequestSummary?> _requestOf(RunSummary run) {
    final key = '${run.runId}/${run.state}/${run.reason}/${run.sequence}';
    if (_requestFor != key || _request == null) {
      _requestFor = key;
      _request = _read(run);
    }
    return _request!;
  }

  /// Whether the request of [run] is another person's to decide: this one is told no request of
  /// the Operation, or its questions alone, so reading again gives them no more.
  bool _othersDecide(
    RunSummary run,
    AsyncSnapshot<GreenInkRequestSummary?> read,
  ) {
    final board = widget.board;
    if (board.canDecideGreenInk(run.operationId)) return false;
    return !board.canAnswerGreenInkQuestions(run.operationId) ||
        (!read.hasError && read.data == null);
  }

  Future<GreenInkRequestSummary?> _read(RunSummary run) async {
    final all = await widget.board.loadGreenInk(run.operationId);
    return all
        .where((found) => found.runId == run.runId && found.awaiting != 'agent')
        .firstOrNull;
  }

  void _again() => setState(() {
    _request = null;
    _requestFor = null;
  });

  void _done(GreenInkRequestSummary request, GreenInkOutcome outcome) {
    setState(() {
      _recorded = (outcome: outcome, request: request);
      // The Station may move the Run on much later: what waits is read now, not then.
      _request = null;
      _requestFor = null;
    });
    // What the Run is now is the board's to say.
    unawaited(widget.board.refresh());
    SchedulerBinding.instance.addPostFrameCallback((_) {
      if (mounted) _recordedFocus.requestFocus();
    });
  }

  @override
  Widget build(BuildContext context) => AnimatedBuilder(
    animation: widget.board,
    builder: (context, _) {
      final board = widget.board;
      final run =
          board.runs
              .where((item) => item.runId == widget.run.runId)
              .firstOrNull ??
          widget.run;
      // Read while nothing is decided: a decision makes the board read again.
      if (_recorded == null) {
        _next = [
          for (final (group, runs) in groupRuns(board.runs))
            if (group == RunGroup.needsPerson)
              for (final each in runs)
                if (each.runId != widget.run.runId) each,
        ].firstOrNull;
      }
      return LayoutBuilder(
        builder: (context, box) {
          final narrow = box.maxWidth < OoBreakpoints.phone;
          // Under the bar only the state is left to say, and the request says it itself.
          final header = !widget.underBar
              ? _header(context, run, narrow)
              : Padding(
                  padding: const EdgeInsets.fromLTRB(16, 12, 16, 8),
                  child: _holdsRequest(run) && _recorded == null
                      ? null
                      : _stateLine(context, run),
                );
          // The tabs get the room that is left, and no less than a terminal needs.
          final tabs = SizedBox(
            height: (box.maxHeight * 0.6).clamp(320.0, 720.0),
            child: runTabsFor(board, run),
          );
          final rest = Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [runPromptsFor(board, run), tabs],
          );
          // On a phone the actions stand under the request, which scrolls above them with
          // the rest of the Run.
          if (narrow && _holdsRequest(run)) {
            return Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                header,
                Expanded(child: _requestSection(context, run, narrow, rest)),
              ],
            );
          }
          final above = _holdsRequest(run)
              ? _requestSection(context, run, narrow, null)
              : _recorded != null
              ? _recordedCard(context, run)
              : _waitsNote(context, run);
          return Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              header,
              Expanded(
                child: SingleChildScrollView(
                  padding: const EdgeInsets.fromLTRB(16, 0, 16, 16),
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.stretch,
                    children: [above, const SizedBox(height: 12), rest],
                  ),
                ),
              ),
            ],
          );
        },
      );
    },
  );

  Widget _stateLine(BuildContext context, RunSummary run) {
    final state = run.state ?? 'working';
    return Row(
      children: [
        OoStateMark(state, reason: run.reason),
        const SizedBox(width: 8),
        Flexible(
          child: Text(
            stateLine(state, run.reason),
            style: Theme.of(context).textTheme.bodyMedium
                ?.copyWith(color: OoTokens.of(context).stateColor(state)),
          ),
        ),
      ],
    );
  }

  Widget _header(BuildContext context, RunSummary run, bool narrow) {
    final theme = Theme.of(context);
    final board = widget.board;
    final handle = board.handleOf(run.operationId, run.missionId);
    final beside = ListDetail.isBeside(context) && !widget.full;
    return Padding(
      padding: const EdgeInsets.fromLTRB(16, 12, 8, 8),
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          if (!beside || widget.full)
            IconButton(
              tooltip: 'Back to the Runs',
              onPressed: widget.onClose,
              icon: const Icon(Icons.arrow_back),
            ),
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                OoLinkLine([
                  (
                    OperationNames.of(run.operationId),
                    OoLinkTo.operation(run.operationId),
                  ),
                  (
                    'Mission $handle',
                    OoLinkTo.mission(run.operationId, run.missionId),
                  ),
                  ('Run ${shortRunId(run.runId)}', null),
                ], separator: ' › '),
                const SizedBox(height: 4),
                Semantics(
                  header: true,
                  child: Text(
                    handle,
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    style: theme.textTheme.titleLarge?.copyWith(
                      fontWeight: FontWeight.w600,
                    ),
                  ),
                ),
                const SizedBox(height: 4),
                _stateLine(context, run),
                if (widget.filed) const Text('Loaded from the Registry.'),
              ],
            ),
          ),
          if (ListDetail.isBeside(context) && widget.onToggleFull != null)
            IconButton(
              tooltip: widget.full
                  ? 'Show the list beside it'
                  : 'Open as a page',
              onPressed: widget.onToggleFull,
              icon: Icon(
                widget.full ? Icons.close_fullscreen : Icons.open_in_full,
              ),
            ),
          RunMenu(run: run, onOpenWindow: widget.onOpenWindow),
        ],
      ),
    );
  }

  /// A Run that needs a person with no request to sign: what it waits for, and where to see it.
  Widget _waitsNote(BuildContext context, RunSummary run) {
    if (run.attention != Attention.needsPerson) return const SizedBox.shrink();
    return Card(
      child: Padding(
        padding: const EdgeInsets.all(16),
        child: Row(
          children: [
            const OoStateMark('verifying'),
            const SizedBox(width: 8),
            Expanded(
              child: Text(
                run.state == 'verifying'
                    ? 'Needs a person: a decision on its outcome waits in its Mission.'
                    : 'Needs a person.',
              ),
            ),
            TextButton(
              onPressed: () => widget.onRoute(
                OoLinkTo.mission(run.operationId, run.missionId),
              ),
              child: const Text('Open Mission'),
            ),
          ],
        ),
      ),
    );
  }

  Widget _requestSection(
    BuildContext context,
    RunSummary run,
    bool narrow,
    Widget? trailing,
  ) => FutureBuilder<GreenInkRequestSummary?>(
    future: _requestOf(run),
    builder: (context, read) {
      Widget alone(Widget child) => narrow
          ? SingleChildScrollView(
              padding: const EdgeInsets.fromLTRB(16, 0, 16, 16),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [child, ?trailing],
              ),
            )
          : child;
      if (_recorded != null && read.connectionState == ConnectionState.done) {
        final done = read.data == null || read.hasError;
        if (done) return alone(_recordedCard(context, run));
      }
      if (read.connectionState != ConnectionState.done) {
        return alone(
          const Padding(
            padding: EdgeInsets.all(16),
            child: LinearProgressIndicator(),
          ),
        );
      }
      final request = read.data;
      if (_othersDecide(run, read)) {
        return alone(
          Card(
            child: Padding(
              padding: const EdgeInsets.all(16),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  const Text(
                    'This Run waits for somebody to sign its request.',
                  ),
                  const SizedBox(height: 8),
                  Text(
                    'You may not decide requests in '
                    '${OperationNames.of(run.operationId)}. Somebody with the '
                    'right to decide there (approval.decide) has to sign or '
                    'reject it; the Run goes on after that.',
                  ),
                ],
              ),
            ),
          ),
        );
      }
      if (read.hasError || request == null) {
        return alone(
          Card(
            child: Padding(
              padding: const EdgeInsets.all(16),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  const Text('Its request could not be read.'),
                  const SizedBox(height: 8),
                  Wrap(
                    spacing: 8,
                    children: [
                      OutlinedButton(
                        onPressed: _again,
                        child: const Text('Try again'),
                      ),
                      TextButton(
                        onPressed: () => widget.onRoute(
                          const OoRoute(OoPage.greenInk)
                              .withField('operation_id', run.operationId),
                        ),
                        child: const Text('Open Green Ink'),
                      ),
                    ],
                  ),
                ],
              ),
            ),
          ),
        );
      }
      return GreenInkRequestView(
        key: ValueKey('${request.id}@${request.revision}'),
        board: widget.board,
        request: request,
        operationId: run.operationId,
        showRun: false,
        pinned: narrow,
        trailing: trailing,
        onDone: (outcome) => _done(request, outcome),
      );
    },
  );

  /// Recorded, then what the Run is: this card never says the step worked.
  /// The next Run that waits for a person, oldest wait first, named and offered, never opened.
  List<Widget> _nextWaiting(BuildContext context, RunSummary run) {
    final next = _next;
    if (next == null) return const [];
    final name = widget.board.handleOf(next.operationId, next.missionId);
    return [
      const SizedBox(height: 8),
      Wrap(
        crossAxisAlignment: WrapCrossAlignment.center,
        spacing: 8,
        children: [
          Text('Next waiting: $name · Run ${shortRunId(next.runId)}'),
          TextButton(
            onPressed: () => widget.onOpenRun(next),
            child: const Text('Open it'),
          ),
        ],
      ),
    ];
  }

  Widget _recordedCard(BuildContext context, RunSummary run) {
    final recorded = _recorded!;
    final request = recorded.request;
    final note = recorded.outcome.note;
    final tokens = OoTokens.of(context);
    final what = request.question ? 'the question' : 'the ${request.shownKind}';
    final said = switch (recorded.outcome.done) {
      GreenInkDone.signed => 'You signed $what in green ink',
      GreenInkDone.refused => 'You refused $what',
      GreenInkDone.reworked => 'You sent $what back to ${request.shownAgent}',
      GreenInkDone.said =>
        'You sent ${request.shownAgent} a message about $what',
      GreenInkDone.answered => 'You answered $what',
    };
    return Focus(
      focusNode: _recordedFocus,
      child: Semantics(
        liveRegion: true,
        container: true,
        child: Card(
          child: Padding(
            padding: const EdgeInsets.all(16),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Row(
                  children: [
                    IconTheme.merge(
                      data: IconThemeData(color: tokens.success, size: 20),
                      child: const Icon(Icons.check_circle_outline),
                    ),
                    const SizedBox(width: 8),
                    Text(
                      'Recorded',
                      style: Theme.of(context).textTheme.labelLarge
                          ?.copyWith(color: tokens.success),
                    ),
                  ],
                ),
                const SizedBox(height: 6),
                Text(said, style: Theme.of(context).textTheme.titleMedium),
                if (note != null && note.isNotEmpty) ...[
                  const SizedBox(height: 4),
                  SelectableText(note),
                ],
                const SizedBox(height: 4),
                const Text('Waiting for the Run.'),
                ..._nextWaiting(context, run),
              ],
            ),
          ),
        ),
      ),
    );
  }
}
