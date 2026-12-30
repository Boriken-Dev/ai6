import '../shell/oo_notices.dart';
import '../shell/operation_names.dart';

import 'dart:async';
import 'dart:convert';

import 'package:caney/shell.dart' show confirmRemoval;
import 'package:caney_forms/caney_forms.dart' show CaneyForm;
import 'package:material_ui/material_ui.dart';

import '../assistant/assistant_view.dart' show diffLines;
import '../forms/form_model.dart' show OoFormModel, ooFormModel;
import '../held/held_briefs_page.dart' show revealInvisible;
import '../main.dart';
import '../routes/oo_filters.dart';
import '../routes/oo_route.dart';
import '../routes/oo_scope.dart';
import '../shell/oo_freshness.dart';
import '../shell/oo_empty.dart';
import '../shell/oo_link.dart';
import '../shell/oo_markdown.dart';
import '../theme/oo_code.dart';
import '../theme/oo_icon.dart';
import '../theme/oo_tokens.dart';
import 'green_ink_moved.dart';
import 'green_ink_reason.dart';
import 'note_limit.dart';
import 'referral.dart';
import '../widgets/oo_fact.dart';
import '../widgets/oo_inline.dart';
import '../widgets/oo_one_row.dart';

export 'green_ink_reason.dart' show GreenInkLink, SourcePageSummary;

const _offlineWords = 'Signing needs a connection.';

/// One bounded option an Agent offers on a green ink request.
@immutable
class GreenInkOption {
  const GreenInkOption({
    required this.id,
    required this.title,
    required this.target,
    this.detail = '',
  });

  final String id;

  /// The Agent's own words: untrusted title.
  final String title;
  final String target;

  /// The Agent's own words: untrusted Markdown.
  final String detail;

  factory GreenInkOption.fromJson(Map<String, dynamic> json) => GreenInkOption(
    id: json['id'] as String,
    title: json['title'] as String,
    target: json['target'] as String,
    detail: json['detail'] as String? ?? '',
  );
}

/// An earlier revision of a green ink request after rework.
@immutable
class GreenInkRevision {
  const GreenInkRevision({
    required this.revision,
    required this.target,
    required this.reason,
    this.options = const [],
    this.form,
    this.at = 0,
  });

  final int revision;
  final String target;
  final String reason;
  final List<GreenInkOption> options;

  /// The schema of the form asked then.
  final Map<String, Object?>? form;
  final double at;

  factory GreenInkRevision.fromJson(Map<String, dynamic> json) =>
      GreenInkRevision(
        revision: json['revision'] as int,
        target: json['target'] as String,
        reason: json['reason'] as String,
        options: [
          for (final option in json['options'] as List<dynamic>? ?? const [])
            GreenInkOption.fromJson(option as Map<String, dynamic>),
        ],
        form: (json['form'] as Map?)?.cast<String, Object?>(),
        at: (json['at'] as num?)?.toDouble() ?? 0,
      );
}

/// One message in a green ink request's thread.
@immutable
class GreenInkThreadEntry {
  const GreenInkThreadEntry({
    required this.at,
    required this.by,
    required this.kind,
    required this.text,
    this.revision = 1,
  });

  final double at;
  final String by;

  /// `rework`, `say`, or `reply`.
  final String kind;
  final String text;
  final int revision;

  factory GreenInkThreadEntry.fromJson(Map<String, dynamic> json) =>
      GreenInkThreadEntry(
        at: (json['at'] as num).toDouble(),
        by: json['by'] as String,
        kind: json['kind'] as String,
        text: json['text'] as String,
        revision: json['revision'] as int? ?? 1,
      );
}

/// An Agent's request to take one irreversible step, waiting for green ink.
@immutable
class GreenInkRequestSummary {
  const GreenInkRequestSummary({
    required this.id,
    required this.operationId,
    required this.missionId,
    required this.runId,
    required this.agent,
    required this.kind,
    required this.target,
    required this.reason,
    required this.requestedAt,
    required this.expiresAt,
    this.links = const [],
    this.revision = 1,
    this.earlier = const [],
    this.thread = const [],
    this.awaiting = 'person',
    this.options = const [],
    this.question = false,
    this.title,
    this.form,
    this.recommended,
    this.onExpiry = 'park',
    this.referral,
    this.wordsRefused,
  });

  final String id;
  final String operationId;
  final String missionId;
  final String runId;
  final String agent;

  /// `push`, `merge`, `release`, `delete`, `clearance`, `question`, or a kind the Operation adds.
  final String kind;
  final String target;

  /// The Agent's own words: untrusted Markdown.
  final String reason;

  /// What the request is about, as the Agent named it: untrusted too.
  final List<GreenInkLink> links;
  final double requestedAt;

  /// When the request expires undecided.
  final double expiresAt;

  /// The ID of the offered option the Agent recommends, if any.
  final String? recommended;

  /// What becomes of the request if no one decides it in time: `park`, `re_ask` or
  /// `enact_recommendation`.
  final String onExpiry;

  /// What the charge that referred the question says of it, when one did.
  final QuestionReferral? referral;

  /// Why it cannot be sent back or talked over, when nobody would answer.
  final String? wordsRefused;
  final int revision;
  final List<GreenInkRevision> earlier;
  final List<GreenInkThreadEntry> thread;

  /// `person` or `agent`.
  final String awaiting;
  final List<GreenInkOption> options;
  final bool question;
  final String? title;
  final Map<String, Object?>? form;

  factory GreenInkRequestSummary.fromJson(Map<String, dynamic> json) {
    final scope = json['scope'] as Map<String, dynamic>;
    final rawForm = json['form'];
    return GreenInkRequestSummary(
      id: json['id'] as String,
      operationId: json['operation'] as String,
      missionId: json['mission'] as String,
      runId: json['run'] as String,
      agent: json['agent'] as String,
      kind: scope['kind'] as String,
      target: scope['target'] as String,
      reason: json['reason'] as String,
      links: [
        for (final link in json['links'] as List<dynamic>? ?? const [])
          GreenInkLink.fromJson(link as Map<String, dynamic>),
      ],
      requestedAt: (json['requested_at'] as num).toDouble(),
      expiresAt: (json['expires_at'] as num).toDouble(),
      revision: json['revision'] as int? ?? 1,
      earlier: [
        for (final rev in json['earlier'] as List<dynamic>? ?? const [])
          GreenInkRevision.fromJson(rev as Map<String, dynamic>),
      ],
      thread: [
        for (final entry in json['thread'] as List<dynamic>? ?? const [])
          GreenInkThreadEntry.fromJson(entry as Map<String, dynamic>),
      ],
      awaiting: json['awaiting'] as String? ?? 'person',
      options: [
        for (final option in json['options'] as List<dynamic>? ?? const [])
          GreenInkOption.fromJson(option as Map<String, dynamic>),
      ],
      question: json['question'] as bool? ?? false,
      title: json['title'] as String?,
      form: rawForm is Map
          ? Map<String, Object?>.from(rawForm.cast<String, Object?>())
          : null,
      recommended: json['recommended'] as String?,
      onExpiry: json['on_expiry'] as String? ?? 'park',
      referral: QuestionReferral.of(json),
      wordsRefused: json['words_refused'] as String?,
    );
  }

  /// What the signer is told happens when the deadline passes, in words.
  String get onExpiryText {
    if (referral case final referral?) return referral.onExpiryText;
    final option = recommended;
    return switch (onExpiry) {
      're_ask' => 'asked again',
      'enact_recommendation' =>
        option == null
            ? 'its recommendation is enacted'
            : 'option ${revealInvisible(option)} is enacted',
      _ => 'parked, not refused',
    };
  }

  /// The Agent's codename, the step's kind and its target as they are drawn: a character that
  /// renders as nothing is told ([revealInvisible]).
  String get shownAgent => revealInvisible(agent);
  String get shownKind => revealInvisible(kind);
  String get shownTarget => revealInvisible(target);

  /// The branch a push names, when the request says surely what it lets its Agent do: a push of
  /// one branch, with no options that name targets of their own. Otherwise `null`.
  String? get pushedBranch => kind == 'push' && !question && options.isEmpty
      ? _branchTarget.firstMatch(target)?.group(1)
      : null;

  static final _branchTarget = RegExp(r'^[^:\s*]+:refs/heads/([^\s*]+)$');

  /// What happens if no one decides, and when.
  String get unsigned {
    // The Station gives every request a deadline; one without any is not said to have one.
    if (expiresAt <= 0) return 'It waits: there is no deadline';
    final then = onExpiryText;
    return '${then[0].toUpperCase()}${then.substring(1)}, ${ooDayTime(expiresAt)}';
  }
}

/// A request that expired with no decision.
@immutable
class ExpiredGreenInkSummary {
  const ExpiredGreenInkSummary({
    required this.request,
    required this.expiredAt,
    this.decision = 'expired',
    this.notifiedAt,
    this.referral,
  });

  final GreenInkRequestSummary request;
  final double expiredAt;

  /// `expired` or `rejected`.
  final String decision;

  /// When the Station told the Agent, as Unix seconds; `null` while it has not.
  final double? notifiedAt;

  /// What the charge that referred the question says of it, when one did.
  final QuestionReferral? referral;

  /// Whether the request expired with a mode to carry out and the Station has not yet: it waits
  /// for its Mission to go on, and is then judged under the policy of that moment. A question a
  /// charge referred waits for no Mission.
  bool get waitsForMission =>
      decision == 'expired' &&
      request.onExpiry != 'park' &&
      notifiedAt == null &&
      referral == null;

  factory ExpiredGreenInkSummary.fromJson(Map<String, dynamic> json) =>
      ExpiredGreenInkSummary(
        request: GreenInkRequestSummary.fromJson(
          json['request'] as Map<String, dynamic>,
        ),
        expiredAt: (json['at'] as num).toDouble(),
        decision: json['decision'] as String? ?? 'expired',
        notifiedAt: (json['notified_at'] as num?)?.toDouble(),
        referral: QuestionReferral.of(json),
      );
}

/// A standing approval of a kind of step.
@immutable
class ClassAuthorizationSummary {
  const ClassAuthorizationSummary({
    required this.id,
    required this.kinds,
    required this.targetPattern,
    required this.agents,
    required this.roles,
    required this.clearanceMin,
    required this.uses,
    required this.expiresAt,
    required this.signer,
    this.maxUses,
    this.revokedBy,
  });

  final String id;
  final List<String> kinds;
  final String targetPattern;
  final List<String> agents;
  final List<String> roles;
  final String clearanceMin;
  final int? maxUses;
  final int uses;
  final double expiresAt;
  final String signer;
  final String? revokedBy;

  factory ClassAuthorizationSummary.fromJson(Map<String, dynamic> json) =>
      ClassAuthorizationSummary(
        id: json['id'] as String,
        kinds: [for (final kind in json['kinds'] as List<dynamic>) '$kind'],
        targetPattern: json['target_pattern'] as String,
        agents: [
          for (final agent in json['agents'] as List<dynamic>? ?? const [])
            '$agent',
        ],
        roles: [
          for (final role in json['roles'] as List<dynamic>? ?? const [])
            '$role',
        ],
        clearanceMin: json['clearance_min'] as String,
        maxUses: json['max_uses'] as int?,
        uses: json['uses'] as int? ?? 0,
        expiresAt: (json['expires_at'] as num).toDouble(),
        signer: json['signer'] as String,
        revokedBy: (json['revoked'] as Map<String, dynamic>?)?['by'] as String?,
      );

  /// `revoked`, `expired`, `used up` or `live` at [now] (Unix seconds).
  String status(double now) {
    if (revokedBy != null) return 'revoked';
    if (expiresAt <= now) return 'expired';
    if (maxUses case final max? when uses >= max) return 'used up';
    return 'live';
  }
}

/// How long an approval lasts, as the signer may choose it.
const approvalLifetimes = <(String, int)>[
  ('15 minutes', 15 * 60),
  ('1 hour', 60 * 60),
  ('4 hours', 4 * 60 * 60),
  ('24 hours', 24 * 60 * 60),
];

double _now() => DateTime.now().millisecondsSinceEpoch / 1000;

/// What one read of a page's Operations gave: rows with their Operation, and what failed.
typedef _Read<T> = ({List<(String, T)> rows, Map<String, String> failed});

/// A read, and by Operation what the gateway says its list left out.
typedef _Listed<T> = ({_Read<T> read, Map<String, String> leftOut});

/// Reads each of [operations] with [load], keeping what each list left out.
Future<_Listed<T>> _readListed<T>(
  List<String> operations,
  Future<List<T>> Function(String, {ValueChanged<String>? leftOut}) load,
) async {
  final leftOut = <String, String>{};
  final read = await readEach<T>(
    operations,
    (operation) =>
        load(operation, leftOut: (notice) => leftOut[operation] = notice),
    const [],
  );
  return (read: read, leftOut: leftOut);
}

/// The Green ink inbox: steps Agents wait to take, each approved for a chosen time or
/// rejected with a reason. Needs `approval.decide`.
///
/// The [route] (page `green_ink`) names the Operation and may narrow the inbox to one
/// `request_id`.
class GreenInkPage extends StatefulWidget {
  const GreenInkPage({
    required this.board,
    required this.route,
    required this.onRoute,
    this.embedded = false,
    this.heading,
    super.key,
  });

  final MissionBoard board;
  final OoRoute route;
  final ValueChanged<OoRoute> onRoute;

  /// Within a page that has chosen what is shown, such as a Mission's: said in place of the
  /// Operation picker, the filters and the inbox's own heading.
  final String? heading;

  /// Within a page that scrolls as a whole: it takes the height it needs and scrolls nothing
  /// itself.
  final bool embedded;

  @override
  State<GreenInkPage> createState() => _GreenInkPageState();
}

class _GreenInkPageState extends State<GreenInkPage> {
  Future<_Listed<GreenInkRequestSummary>>? _requests;
  OoScope get _scope =>
      OoScope(widget.route, widget.board.greenInkInboxOperations);

  @override
  void initState() {
    super.initState();
    _reload();
  }

  @override
  void didUpdateWidget(GreenInkPage oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.route['operation_id'] != widget.route['operation_id']) {
      _reload();
    }
  }

  void _reload() {
    final shown = _scope.shown;
    setState(() {
      _requests = shown.isEmpty
          ? null
          : _readListed(shown, widget.board.loadGreenInk);
    });
  }

  @override
  Widget build(BuildContext context) {
    final operations = widget.board.greenInkInboxOperations;
    final scope = _scope;
    final operationId = scope.operation;
    if (operations.isEmpty) {
      return const Center(
        child: Text(
          'No Operations grant approval.decide or mission.read to this account.',
        ),
      );
    }
    final picker = OoOperationPicker(
      scope: scope,
      onRoute: widget.onRoute,
      narrower: const ['request_id'],
    );
    final filters = OoFilterBar(
      route: widget.route,
      onRoute: widget.onRoute,
      padding: const EdgeInsets.only(top: 8),
    );
    if (scope.unreadable) {
      return Padding(
        padding: const EdgeInsets.all(24),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            picker,
            filters,
            Expanded(
              child: Center(
                child: Text(
                  'Operation ${OperationNames.of('${widget.route['operation_id']}')} does not grant '
                  'approval.decide to this account.',
                ),
              ),
            ),
          ],
        ),
      );
    }
    final requestId = widget.route['request_id'];
    final embedded = widget.embedded;
    final heading = widget.heading;
    Widget fill(Widget child) => embedded ? child : Expanded(child: child);
    return Padding(
      padding: EdgeInsets.all(embedded ? 12 : 24),
      child: Column(
        mainAxisSize: embedded ? MainAxisSize.min : MainAxisSize.max,
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          if (heading == null) ...[picker, filters, const SizedBox(height: 16)],
          Row(
            children: [
              Expanded(
                child: Text(
                  heading ??
                      'Irreversible steps wait here for a person to sign.',
                  style: heading == null
                      ? Theme.of(context).textTheme.titleMedium
                      : Theme.of(context).textTheme.titleSmall,
                ),
              ),
              IconButton(
                tooltip: 'Refresh green ink',
                onPressed: _reload,
                icon: const Icon(Icons.refresh),
              ),
            ],
          ),
          if (widget.board.demo)
            const Chip(label: Text('Demo data: decisions are off')),
          const SizedBox(height: 8),
          fill(
            FutureBuilder<_Listed<GreenInkRequestSummary>>(
              future: _requests,
              builder: (context, snapshot) {
                if (snapshot.hasError) {
                  return Center(child: Text(snapshot.error.toString()));
                }
                if (!snapshot.hasData) {
                  return const Center(child: CircularProgressIndicator());
                }
                final (:read, :leftOut) = snapshot.data!;
                final several = scope.shown.length > 1;
                final agent = widget.route['agent'];
                final mission = widget.route['mission_id'];
                final requests = [
                  for (final (_, request) in read.rows)
                    if ((requestId == null || request.id == requestId) &&
                        (agent == null || request.agent == agent) &&
                        (mission == null || request.missionId == mission))
                      request,
                ];
                final narrow = OoAddFilter(
                  route: widget.route,
                  onRoute: widget.onRoute,
                  choices: [
                    (
                      field: 'agent',
                      values: [for (final (_, r) in read.rows) r.agent],
                    ),
                    (
                      field: 'mission_id',
                      values: [for (final (_, r) in read.rows) r.missionId],
                    ),
                  ],
                );
                if (requests.isEmpty && read.failed.isNotEmpty && !several) {
                  return Center(child: Text(read.failed.values.single));
                }
                final failures = read.failed.isEmpty
                    ? null
                    : OoReadFailures(failed: read.failed, several: several);
                final omitted = leftOut.isEmpty
                    ? null
                    : OoReadFailures(failed: leftOut, several: several);
                if (requests.isEmpty) {
                  final empty = OoEmptyState(
                    icon: OoIconName.greenInk,
                    title: switch ((requestId, operationId)) {
                      (null, _) when leftOut.isNotEmpty =>
                        'No step that could be read is waiting for green ink.',
                      (null, _) => 'No steps are waiting for green ink.',
                      (_, null) =>
                        'Request $requestId is not waiting in an Operation '
                            'you may sign for.',
                      (_, _) =>
                        'Request $requestId is not waiting in Operation '
                            '$operationId.',
                    },
                    body:
                        'An Agent asks here before an irreversible step, such as a push, '
                        'and waits for your signature.',
                  );
                  return Column(
                    mainAxisSize: embedded
                        ? MainAxisSize.min
                        : MainAxisSize.max,
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      if (heading == null) narrow,
                      ?failures,
                      ?omitted,
                      fill(empty),
                    ],
                  );
                }
                final list = ListView.separated(
                  shrinkWrap: embedded,
                  physics: embedded
                      ? const NeverScrollableScrollPhysics()
                      : null,
                  itemCount: requests.length,
                  separatorBuilder: (context, index) =>
                      const SizedBox(height: 8),
                  itemBuilder: (context, index) {
                    final request = requests[index];
                    return GreenInkRequestView(
                      key: ValueKey('${request.id}@${request.revision}'),
                      board: widget.board,
                      request: request,
                      operationId: operationId,
                      onDone: (_) => _reload(),
                    );
                  },
                );
                return Column(
                  mainAxisSize: embedded ? MainAxisSize.min : MainAxisSize.max,
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    if (heading == null) narrow,
                    ?failures,
                    ?omitted,
                    fill(list),
                  ],
                );
              },
            ),
          ),
        ],
      ),
    );
  }
}

/// The requests no one decided before they expired. One can be re-armed: it waits for a decision
/// again, and its Mission with it. Needs `approval.decide`.
///
/// The [route] (page `green_ink`) names the Operation.
class ExpiredGreenInkPage extends StatefulWidget {
  const ExpiredGreenInkPage({
    required this.board,
    required this.route,
    required this.onRoute,
    super.key,
  });

  final MissionBoard board;
  final OoRoute route;
  final ValueChanged<OoRoute> onRoute;

  @override
  State<ExpiredGreenInkPage> createState() => _ExpiredGreenInkPageState();
}

class _ExpiredGreenInkPageState extends State<ExpiredGreenInkPage> {
  Future<List<_Listed<ExpiredGreenInkSummary>>>? _records;
  bool _rearming = false;

  OoScope get _scope => OoScope(widget.route, widget.board.greenInkOperations);

  @override
  void initState() {
    super.initState();
    _reload();
  }

  @override
  void didUpdateWidget(ExpiredGreenInkPage oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.route['operation_id'] != widget.route['operation_id']) {
      _reload();
    }
  }

  void _reload() {
    final shown = _scope.shown;
    setState(() {
      _records = shown.isEmpty
          ? null
          : Future.wait([
              _readListed(shown, widget.board.loadExpiredGreenInk),
              _readListed(shown, widget.board.loadRejectedGreenInk),
            ]);
    });
  }

  Future<void> _rearm(GreenInkRequestSummary request, {bool ask = true}) async {
    var note = '';
    if (ask) {
      final given = await showDialog<String>(
        context: context,
        builder: (context) => _RearmDialog(
          request: request,
          noteBytes: widget.board.limits.inputs.noteBytes,
        ),
      );
      if (given == null || !mounted) return;
      note = given;
    }
    setState(() => _rearming = true);
    try {
      await widget.board.rearmGreenInk(
        operationId: request.operationId,
        requestId: request.id,
        note: note.trim().isEmpty ? null : note.trim(),
      );
      if (!mounted) return;
      _reload();
      OoNotice.of(context).show('It is waiting for a decision again.');
    } on Object catch (error) {
      if (mounted) {
        OoNotice.of(context).error(error.toString());
      }
    } finally {
      if (mounted) setState(() => _rearming = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final operations = widget.board.greenInkOperations;
    final scope = _scope;
    if (operations.isEmpty) {
      return const Center(
        child: Text('No Operations grant approval.decide to this account.'),
      );
    }
    final picker = OoOperationPicker(scope: scope, onRoute: widget.onRoute);
    if (scope.unreadable) {
      return Padding(
        padding: const EdgeInsets.all(24),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            picker,
            Expanded(
              child: Center(
                child: Text(
                  'Operation ${OperationNames.of('${widget.route['operation_id']}')} does not grant '
                  'approval.decide to this account.',
                ),
              ),
            ),
          ],
        ),
      );
    }
    return Padding(
      padding: const EdgeInsets.all(24),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          picker,
          const SizedBox(height: 16),
          Row(
            children: [
              Expanded(
                child: Text(
                  'Steps no one decided in time. They count as refused until re-armed.',
                  style: Theme.of(context).textTheme.titleMedium,
                ),
              ),
              IconButton(
                tooltip: 'Refresh expired green ink',
                onPressed: _rearming ? null : _reload,
                icon: const Icon(Icons.refresh),
              ),
            ],
          ),
          const SizedBox(height: 8),
          Expanded(
            child: FutureBuilder<List<_Listed<ExpiredGreenInkSummary>>>(
              future: _records,
              builder: (context, snapshot) {
                if (snapshot.hasError) {
                  return Center(child: Text(snapshot.error.toString()));
                }
                if (!snapshot.hasData) {
                  return const Center(child: CircularProgressIndicator());
                }
                final (:read, :leftOut) = snapshot.data![0];
                final (read: rejected, leftOut: rejectedLeftOut) =
                    snapshot.data![1];
                final several = scope.shown.length > 1;
                // The rejected section, where it has anything to say.
                final rejectedSays =
                    rejected.rows.isNotEmpty ||
                    rejected.failed.isNotEmpty ||
                    rejectedLeftOut.isNotEmpty;
                if (read.rows.isEmpty &&
                    read.failed.isNotEmpty &&
                    !several &&
                    !rejectedSays) {
                  return Center(child: Text(read.failed.values.single));
                }
                if (read.rows.isEmpty &&
                    read.failed.isEmpty &&
                    rejected.rows.isEmpty &&
                    rejected.failed.isEmpty &&
                    leftOut.isEmpty &&
                    rejectedLeftOut.isEmpty) {
                  return const OoEmptyState(
                    icon: OoIconName.greenInk,
                    title: 'No step has expired without a decision.',
                    body:
                        'A request no one decides before it expires counts as refused '
                        'and is kept here.',
                  );
                }
                return ListView(
                  children: [
                    if (read.failed.isNotEmpty)
                      OoReadFailures(failed: read.failed, several: several),
                    if (leftOut.isNotEmpty)
                      OoReadFailures(failed: leftOut, several: several),
                    for (final (_, record) in read.rows)
                      _ExpiredCard(
                        board: widget.board,
                        record: record,
                        onRearm: _rearming || widget.board.demo
                            ? null
                            : () => _rearm(record.request),
                      ),
                    if (rejectedSays)
                      Padding(
                        padding: const EdgeInsets.symmetric(vertical: 8),
                        child: Text(
                          'Rejected. A rejection stands until it is reopened.',
                          style: Theme.of(context).textTheme.titleMedium,
                        ),
                      ),
                    if (rejected.failed.isNotEmpty)
                      OoReadFailures(failed: rejected.failed, several: several),
                    if (rejectedLeftOut.isNotEmpty)
                      OoReadFailures(failed: rejectedLeftOut, several: several),
                    for (final (_, record) in rejected.rows)
                      _ExpiredCard(
                        board: widget.board,
                        record: record,
                        decided: 'rejected ',
                        action: 'Reopen',
                        onRearm: _rearming || widget.board.demo
                            ? null
                            : () => _rearm(record.request, ask: false),
                      ),
                  ],
                );
              },
            ),
          ),
        ],
      ),
    );
  }
}

class _ExpiredCard extends StatelessWidget {
  const _ExpiredCard({
    required this.board,
    required this.record,
    required this.onRearm,
    this.decided = 'expired ',
    this.action = 'Re-arm…',
  });

  final MissionBoard board;
  final ExpiredGreenInkSummary record;
  final VoidCallback? onRearm;
  final String decided;
  final String action;

  @override
  Widget build(BuildContext context) {
    final request = record.request;
    return Padding(
      padding: const EdgeInsets.only(bottom: 12),
      child: Card(
        child: Padding(
          padding: const EdgeInsets.all(16),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Text(
                '${request.shownKind} · ${request.shownTarget}',
                style: Theme.of(context).textTheme.titleMedium,
              ),
              const SizedBox(height: 4),
              Wrap(
                crossAxisAlignment: WrapCrossAlignment.center,
                children: [
                  OoLinkLine([
                    (
                      'Agent ${request.shownAgent}',
                      OoLinkTo.agent(
                        request.agent,
                        operation: request.operationId,
                      ),
                    ),
                    (
                      'Mission ${board.handleOf(request.operationId, request.missionId)}',
                      OoLinkTo.mission(request.operationId, request.missionId),
                    ),
                  ], style: DefaultTextStyle.of(context).style),
                  const Text(' · '),
                  OoTime(
                    record.expiredAt,
                    prefix: decided,
                    style: DefaultTextStyle.of(context).style,
                  ),
                ],
              ),
              const SizedBox(height: 8),
              if (record.waitsForMission) ...[
                Wrap(
                  key: const ValueKey('expired-waits-for-mission'),
                  crossAxisAlignment: WrapCrossAlignment.center,
                  children: [
                    const Text('It waits for its Mission to go on: '),
                    OoLinkLine([
                      (
                        'Mission ${board.handleOf(request.operationId, request.missionId)}',
                        OoLinkTo.mission(
                          request.operationId,
                          request.missionId,
                        ),
                      ),
                    ], style: DefaultTextStyle.of(context).style),
                    Text(
                      ', then it is ${request.onExpiryText}, under the policy of that moment.',
                    ),
                  ],
                ),
                const SizedBox(height: 8),
              ],
              GreenInkReason(
                reason: request.reason,
                links: request.links,
                sources: board.loadSourcePages(request.operationId),
                readAll: () =>
                    board.loadGreenInkDocument(request.operationId, request.id),
              ),
              if (record.referral case final referral?) ReferralFacts(referral),
              const SizedBox(height: 8),
              OutlinedButton(onPressed: onRearm, child: Text(action)),
            ],
          ),
        ),
      ),
    );
  }
}

class _RearmDialog extends StatefulWidget {
  const _RearmDialog({required this.request, required this.noteBytes});

  final GreenInkRequestSummary request;

  /// `[oo.limits] note_bytes`; `0` for no bound.
  final int noteBytes;

  @override
  State<_RearmDialog> createState() => _RearmDialogState();
}

class _RearmDialogState extends State<_RearmDialog> {
  final _note = TextEditingController();
  String? _error;

  @override
  void dispose() {
    _note.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final request = widget.request;
    return AlertDialog(
      title: const Text('Re-arm this request?'),
      content: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Text(
            '${request.shownAgent} waits again for a decision to ${request.shownKind} '
            '${request.shownTarget} in Mission ${request.missionId}.',
          ),
          TextField(
            controller: _note,
            decoration: InputDecoration(
              labelText: 'Why (recorded)',
              errorText: _error,
            ),
          ),
        ],
      ),
      actions: [
        TextButton(
          onPressed: () => Navigator.of(context).pop(),
          child: const Text('Cancel'),
        ),
        FilledButton(
          onPressed: () {
            final reason = noteLimitReason(_note.text, widget.noteBytes);
            if (reason != null) {
              setState(() => _error = reason);
              return;
            }
            Navigator.of(context).pop(_note.text);
          },
          child: const Text('Re-arm'),
        ),
      ],
    );
  }
}

/// What the signer chose: how long an approval lasts, and what to tell the Agent.
typedef _Decision = ({int lifetime, String? note});

/// How a decision dialog ended: [signed] after one post the gateway recorded, or [read], the
/// revision the person closed it to read, with their [note] kept for the next dialog.
typedef _Closed = ({bool signed, int? read, String? note});

/// What a person did with a request, as the gateway recorded it: never that the step worked, which
/// the Run tells.
enum GreenInkDone { signed, refused, reworked, said, answered }

/// A decision recorded: what was done and the note that went with it.
@immutable
class GreenInkOutcome {
  const GreenInkOutcome(this.done, {this.note});

  final GreenInkDone done;
  final String? note;
}

/// One request as a card with its actions, and the dialogs they open: the same view on the Green Ink
/// page and in the Run a request belongs to. Deciding stays an act of its own, in its dialog, which
/// posts the revision it opened with; nothing here signs from a list row, or all at once.
///
/// Key it by the request's id and revision: another one is another card, with nothing chosen.
class GreenInkRequestView extends StatefulWidget {
  const GreenInkRequestView({
    required this.board,
    required this.request,
    required this.operationId,
    required this.onDone,
    this.pinned = false,
    this.trailing,
    this.showRun = true,
    super.key,
  });

  final MissionBoard board;
  final GreenInkRequestSummary request;

  /// The Operation the page is narrowed to; `null` when it shows several, and the card names it.
  final String? operationId;

  /// After a post the gateway recorded: the page reads again, a Run says what was recorded.
  final ValueChanged<GreenInkOutcome> onDone;

  /// The actions stand in a bar under the card, which scrolls above it: on a phone, so that
  /// signing is in view whatever the reason's length.
  final bool pinned;

  /// What follows the card in the part that scrolls, when [pinned].
  final Widget? trailing;

  /// Whether the card links to its Run; not where it is the Run's own.
  final bool showRun;

  @override
  State<GreenInkRequestView> createState() => _GreenInkRequestViewState();
}

class _GreenInkRequestViewState extends State<GreenInkRequestView> {
  bool _deciding = false;

  /// Whether a dialog of this request is open. A button is off only once it is drawn again, so a
  /// second press may come before that: what a press starts asks this, or [_deciding], itself.
  bool _asking = false;
  String? _selectedOption;
  OoFormModel? _formModel;
  Map<String, String> _formProblems = const {};
  String? _formProblem;
  bool _showDiff = false;

  GreenInkRequestSummary get _request => widget.request;

  @override
  void initState() {
    super.initState();
    _initForm();
  }

  @override
  void didUpdateWidget(GreenInkRequestView oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.request.id != widget.request.id ||
        oldWidget.request.revision != widget.request.revision) {
      _selectedOption = null;
      _initForm();
    }
  }

  void _initForm() {
    final form = _request.form;
    _formProblems = const {};
    _formProblem = null;
    _formModel = form == null ? null : ooFormModel(schema: form);
  }

  /// Opens one dialog of this request; none while another is open.
  Future<T?> _dialog<T>({
    required BuildContext context,
    required WidgetBuilder builder,
  }) async {
    if (_asking || _deciding) return null;
    _asking = true;
    try {
      return await showDialog<T>(context: context, builder: builder);
    } finally {
      _asking = false;
    }
  }

  /// The note of a dialog that was closed to read a newer revision, for the next one.
  static (String, String)? _kept;

  Future<void> _ask({
    required bool approve,
    String? option,
    Map<String, Object?>? answers,
  }) async {
    if (_asking || _deciding) return;
    final request = _request;
    // The dialog posts the revision it opened with, whatever the page behind it shows by then.
    final closed = await _dialog<_Closed>(
      context: context,
      builder: (context) => _DecisionDialog(
        request: request,
        approve: approve,
        option: option,
        answers: approve ? answers : null,
        noteBytes: widget.board.limits.inputs.noteBytes,
        initialNote: _kept?.$1 == request.id ? _kept?.$2 : null,
        post: (decision) => widget.board.decideGreenInk(
          operationId: request.operationId,
          requestId: request.id,
          revision: request.revision,
          approve: approve,
          expiresInSecs: approve ? decision.lifetime : null,
          note: decision.note,
          option: approve ? option : null,
          answers: approve ? answers : null,
        ),
        check: _stillWaiting,
      ),
    );
    final note = closed?.note;
    _kept = closed?.read == null || note == null ? null : (request.id, note);
    if (closed == null || !mounted) return;
    if (closed.signed) {
      OoNotice.of(context)
          .show(approve ? 'Signed in green ink.' : 'Step rejected.');
      widget.onDone(
        GreenInkOutcome(
          approve ? GreenInkDone.signed : GreenInkDone.refused,
          note: closed.note,
        ),
      );
    } else {
      widget.onDone(const GreenInkOutcome(GreenInkDone.said));
    }
  }

  /// Reads the request again, for a post that got no answer.
  Future<({String text, bool stillWaiting})> _stillWaiting() async {
    final request = _request;
    final waiting = (await widget.board.loadGreenInk(request.operationId))
        .where((found) => found.id == request.id)
        .firstOrNull;
    if (waiting == null) {
      return (
        text:
            'It is not waiting any more: it was decided or it expired. '
            'Its Run says which.',
        stillWaiting: false,
      );
    }
    if (waiting.revision != request.revision) {
      return (
        text:
            'Revision ${waiting.revision} is waiting now; you read revision '
            '${request.revision}.',
        stillWaiting: false,
      );
    }
    return (
      text: 'It is still waiting at revision ${request.revision}.',
      stillWaiting: true,
    );
  }

  Future<void> _runAction(
    Future<void> Function() action,
    String successMessage,
    GreenInkDone done,
    String? note,
  ) async {
    if (_deciding) return;
    setState(() => _deciding = true);
    try {
      await action();
      if (!mounted) return;
      OoNotice.of(context).show(successMessage);
      widget.onDone(GreenInkOutcome(done, note: note));
    } on Object catch (error) {
      if (mounted) OoNotice.of(context).error(error.toString());
    } finally {
      if (mounted) setState(() => _deciding = false);
    }
  }

  Future<void> _promptRework() async {
    final request = _request;
    final note = await _dialog<String>(
      context: context,
      builder: (_) => _PromptDialog(
        title: 'Send back to Agent?',
        body:
            'Tell ${request.shownAgent} what to change before asking again for '
            '${request.shownKind} ${request.shownTarget}.',
        label: 'Note for the Agent (required)',
        confirmLabel: 'Send back',
        noteBytes: widget.board.limits.inputs.noteBytes,
      ),
    );
    if (note == null || !mounted) return;
    await _runAction(
      () => widget.board.reworkGreenInk(
        operationId: request.operationId,
        requestId: request.id,
        revision: request.revision,
        note: note,
      ),
      'Sent back to Agent for rework.',
      GreenInkDone.reworked,
      note,
    );
  }

  Future<void> _promptSay() async {
    final request = _request;
    final text = await _dialog<String>(
      context: context,
      builder: (_) => _PromptDialog(
        title: 'Talk over request',
        body:
            'Ask ${request.shownAgent} about ${request.shownKind} ${request.shownTarget} '
            'without approving or rejecting it.',
        label: 'Message (required)',
        confirmLabel: 'Send',
        noteBytes: widget.board.limits.inputs.noteBytes,
      ),
    );
    if (text == null || !mounted) return;
    await _runAction(
      () => widget.board.sayGreenInk(
        operationId: request.operationId,
        requestId: request.id,
        revision: request.revision,
        text: text,
      ),
      'Sent message to Agent.',
      GreenInkDone.said,
      text,
    );
  }

  Future<void> _submitQuestionAnswers(Map<String, Object?> answers) {
    final request = _request;
    return _runAction(
      () => widget.board.answerGreenInk(
        operationId: request.operationId,
        requestId: request.id,
        revision: request.revision,
        answers: answers,
      ),
      'Answers submitted.',
      GreenInkDone.answered,
      null,
    );
  }

  (Map<String, Object?>?, bool) _validateForm() {
    final model = _formModel;
    if (model == null) return (null, true);
    final issues = <String, String>{};
    final raw = model.value(issues: issues);
    final out = Map<String, Object?>.from((raw as Map).cast<String, Object?>());
    final schema = _request.form;
    if (schema != null) {
      final props = schema['properties'];
      if (props is Map) {
        for (final entry in props.entries) {
          final key = entry.key;
          final prop = entry.value;
          if (key is String &&
              !out.containsKey(key) &&
              prop is Map &&
              prop.containsKey('default')) {
            out[key] = prop['default'];
          }
        }
      }
      final requiredFields = schema['required'];
      if (requiredFields is List) {
        for (final key in requiredFields) {
          if (key is String &&
              (!out.containsKey(key) ||
                  out[key] == null ||
                  (out[key] is String && (out[key]! as String).isEmpty))) {
            issues.putIfAbsent(key, () => 'This field is required.');
          }
        }
      }
    }
    if (issues.isNotEmpty) {
      // The form takes a judgement by what it holds: it is taken away first, so that the same
      // one is shown again.
      setState(() {
        _formProblems = const {};
        _formProblem = 'Some fields need another look.';
      });
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (mounted) setState(() => _formProblems = issues);
      });
      return (null, false);
    }
    setState(() {
      _formProblems = const {};
      _formProblem = null;
    });
    return (out, true);
  }

  bool get _busy =>
      _deciding || widget.board.demo || _request.awaiting == 'agent';

  /// The actions the person may take: sign, refuse, send back, talk it over; for a question, answer.
  Widget? _actions() {
    final request = _request;
    final canDecide = widget.board.canDecideGreenInk(request.operationId);
    final canAnswerQuestion =
        request.question &&
        widget.board.canAnswerGreenInkQuestions(request.operationId);
    if (!canDecide && !canAnswerQuestion) return null;
    // Offline the answer could not reach the gateway: the buttons are off and say why.
    return ListenableBuilder(
      listenable: widget.board,
      builder: (context, _) {
        final offline = widget.board.unreachable;
        final buttons = _actionButtons(
          request,
          canDecide: canDecide,
          canAnswerQuestion: canAnswerQuestion,
          busy: _busy || offline,
          offReason: offline ? _offlineWords : null,
        );
        if (!offline) return buttons;
        return Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            buttons,
            const SizedBox(height: 8),
            Row(
              children: [
                Icon(
                  Icons.cloud_off,
                  size: 16,
                  color: OoTokens.of(context).warning,
                ),
                const SizedBox(width: 8),
                const Flexible(
                  child: Text(_offlineWords, key: ValueKey('signing-offline')),
                ),
              ],
            ),
          ],
        );
      },
    );
  }

  Widget _actionButtons(
    GreenInkRequestSummary request, {
    required bool canDecide,
    required bool canAnswerQuestion,
    required bool busy,
    required String? offReason,
  }) {
    final reject = OutlinedButton(
      onPressed: busy ? null : () => _ask(approve: false),
      child: const Text('Reject…'),
    );
    if (request.question) {
      return Wrap(
        spacing: 8,
        runSpacing: 8,
        children: [
          if (canAnswerQuestion)
            FilledButton(
              onPressed: busy
                  ? null
                  : () {
                      final (answers, ok) = _validateForm();
                      if (!ok || answers == null) return;
                      _submitQuestionAnswers(answers);
                    },
              child: const Text('Submit answers'),
            ),
          if (canDecide) reject,
        ],
      );
    }
    if (!canDecide) return const SizedBox.shrink();
    final sign = FilledButton(
      onPressed: busy || (request.options.isNotEmpty && _selectedOption == null)
          ? null
          : () {
              final (answers, ok) = _validateForm();
              if (!ok) return;
              _ask(approve: true, option: _selectedOption, answers: answers);
            },
      child: const Text('Review and sign…'),
    );
    // A question nobody answers is approved or rejected, and the note goes with that.
    final talks = request.wordsRefused == null;
    final rework = busy ? null : _promptRework;
    final say = busy ? null : _promptSay;
    // Where the four do not fit in one row, the two that decide stay and the other two are in a
    // menu, in the design's order.
    return OoOneRowOr(
      row: [
        sign,
        reject,
        if (talks) ...[
          OutlinedButton(onPressed: rework, child: const Text('Rework…')),
          OutlinedButton(onPressed: say, child: const Text('Talk it over…')),
        ],
      ],
      otherwise: Row(
        children: [
          Expanded(flex: 5, child: reject),
          const SizedBox(width: 8),
          Expanded(flex: 7, child: sign),
          if (talks) ...[
            const SizedBox(width: 4),
            MenuAnchor(
              menuChildren: [
                MenuItemButton(onPressed: rework, child: const Text('Rework…')),
                MenuItemButton(
                  onPressed: say,
                  child: const Text('Talk it over…'),
                ),
                if (offReason != null)
                  Padding(
                    padding: const EdgeInsets.fromLTRB(12, 4, 12, 8),
                    child: Text(offReason),
                  ),
              ],
              builder: (context, menu, _) => IconButton(
                tooltip: 'More actions',
                onPressed: () => menu.isOpen ? menu.close() : menu.open(),
                icon: const Icon(Icons.more_vert),
              ),
            ),
          ],
        ],
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final actions = _actions();
    final content = _content(context);
    // A request that waits has a border of the green ink colour.
    final base = Theme.of(context).cardTheme.shape;
    final side = BorderSide(color: OoTokens.of(context).warning);
    final shape = base is OutlinedBorder
        ? base.copyWith(side: side)
        : RoundedRectangleBorder(
            borderRadius: BorderRadius.circular(12),
            side: side,
          );
    if (!widget.pinned) {
      return Card(
        shape: shape,
        child: Padding(
          padding: const EdgeInsets.all(16),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              content,
              if (actions != null) ...[const SizedBox(height: 8), actions],
            ],
          ),
        ),
      );
    }
    final tokens = OoTokens.of(context);
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Expanded(
          child: SingleChildScrollView(
            padding: const EdgeInsets.fromLTRB(16, 0, 16, 16),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                Card(
                  shape: shape,
                  child: Padding(
                    padding: const EdgeInsets.all(16),
                    child: content,
                  ),
                ),
                if (widget.trailing case final trailing?) ...[
                  const SizedBox(height: 12),
                  trailing,
                ],
              ],
            ),
          ),
        ),
        if (actions != null)
          DecoratedBox(
            decoration: BoxDecoration(
              color: tokens.surface,
              border: Border(top: BorderSide(color: tokens.border)),
            ),
            child: SafeArea(
              top: false,
              child: Padding(padding: const EdgeInsets.all(10), child: actions),
            ),
          ),
      ],
    );
  }

  Widget _content(BuildContext context) {
    final request = _request;
    final theme = Theme.of(context);
    final tokens = OoTokens.of(context);
    final waitingOnAgent = request.awaiting == 'agent';
    final canDecide = widget.board.canDecideGreenInk(request.operationId);
    final busy = _busy;
    final branch = request.pushedBranch;
    final muted = theme.textTheme.bodySmall?.copyWith(color: tokens.muted);
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        // The state in an icon, its colour and a word: none of them alone.
        Row(
          children: [
            IconTheme.merge(
              data: IconThemeData(color: tokens.warning, size: 20),
              child: const OoIcon(OoIconName.greenInk),
            ),
            const SizedBox(width: 8),
            Flexible(
              child: Text(
                request.question
                    ? 'Question from ${request.shownAgent}'
                    : waitingOnAgent
                    ? 'Waiting for the Agent'
                    : 'Waiting for green ink',
                style: theme.textTheme.labelLarge?.copyWith(
                  color: tokens.warning,
                ),
              ),
            ),
          ],
        ),
        const SizedBox(height: 6),
        Wrap(
          spacing: 8,
          runSpacing: 4,
          crossAxisAlignment: WrapCrossAlignment.center,
          children: [
            Text(
              request.question
                  ? 'Question · ${revealInvisible(request.title ?? request.target)}'
                  : branch != null
                  ? 'Let ${request.shownAgent} push ${revealInvisible(branch)}'
                  : '${request.shownKind} · ${request.shownTarget}',
              style: theme.textTheme.titleMedium,
            ),
            if (request.revision > 1) ...[
              Chip(
                label: Text('Revision ${request.revision}'),
                visualDensity: VisualDensity.compact,
              ),
              if (request.earlier.isNotEmpty)
                TextButton(
                  onPressed: () => setState(() => _showDiff = !_showDiff),
                  child: Text(_showDiff ? 'Hide what changed' : 'What changed'),
                ),
            ],
            if (waitingOnAgent)
              Chip(
                label: const Text('Waiting for Agent'),
                backgroundColor: theme.colorScheme.secondaryContainer,
                labelStyle: TextStyle(
                  color: theme.colorScheme.onSecondaryContainer,
                ),
                visualDensity: VisualDensity.compact,
              ),
          ],
        ),
        if (branch != null) ...[
          const SizedBox(height: 4),
          Text(request.shownTarget, style: muted?.merge(ooCode)),
        ],
        const SizedBox(height: 4),
        OoLinkLine([
          if (widget.operationId == null)
            (
              'Operation ${OperationNames.of(request.operationId)}',
              OoLinkTo.operation(request.operationId),
            ),
          (
            'Agent ${request.shownAgent}',
            OoLinkTo.agent(request.agent, operation: request.operationId),
          ),
          (
            'Mission ${widget.board.handleOf(request.operationId, request.missionId)}',
            OoLinkTo.mission(request.operationId, request.missionId),
          ),
          if (widget.showRun)
            (
              'Run ${shortRunId(request.runId)}',
              OoLinkTo.run(request.operationId, request.runId),
            ),
        ], style: DefaultTextStyle.of(context).style),
        if (_showDiff && request.earlier.isNotEmpty) ...[
          const SizedBox(height: 8),
          _RevisionDiff(previous: request.earlier.last, current: request),
        ],
        const SizedBox(height: 8),
        Text('${request.shownAgent}\'s words', style: muted),
        const SizedBox(height: 2),
        GreenInkReason(
          reason: request.reason,
          links: request.links,
          sources: widget.board.loadSourcePages(request.operationId),
          readAll: canDecide
              ? () => widget.board.loadGreenInkDocument(
                  request.operationId,
                  request.id,
                )
              : null,
        ),
        const SizedBox(height: 8),
        OoFact(
          request.question ? 'If nobody answers' : 'If nobody signs',
          request.unsigned,
          exact: request.expiresAt > 0 ? ooExactTime(request.expiresAt) : null,
        ),
        OoFact('Revision', '${request.revision}'),
        if (request.referral case final referral?)
          ReferralFacts(referral)
        else if (request.recommended case final recommended?)
          OoFact('Recommended', revealInvisible(recommended)),
        if (request.options.isNotEmpty) ...[
          const SizedBox(height: 12),
          Text(
            'Options offered by the Agent (Agent\'s words):',
            style: theme.textTheme.labelMedium,
          ),
          const SizedBox(height: 4),
          RadioGroup<String>(
            groupValue: _selectedOption,
            onChanged: busy
                ? (_) {}
                : (value) => setState(() => _selectedOption = value),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                for (final option in request.options)
                  RadioListTile<String>(
                    value: option.id,
                    contentPadding: EdgeInsets.zero,
                    title: Text(
                      '${revealInvisible(option.title)} · ${revealInvisible(option.target)}',
                    ),
                    subtitle: option.detail.isEmpty
                        ? null
                        : Padding(
                            padding: const EdgeInsets.only(top: 4),
                            child: OoMarkdown(option.detail),
                          ),
                  ),
              ],
            ),
          ),
        ],
        if (_formModel case final formModel?) ...[
          const SizedBox(height: 12),
          Text(
            'Form from the Agent (Agent\'s words):',
            style: theme.textTheme.labelMedium,
          ),
          const SizedBox(height: 4),
          if (_hidden(request.form).toList() case final hidden
              when hidden.isNotEmpty)
            Padding(
              padding: const EdgeInsets.only(bottom: 6),
              child: Text(
                'The form holds characters that render as nothing: '
                '${hidden.map(revealInvisible).join(', ')}',
                style: TextStyle(color: theme.colorScheme.error),
              ),
            ),
          // Nothing is written while the answer is on its way.
          ExcludeFocus(
            excluding: busy,
            child: AbsorbPointer(
              absorbing: busy,
              child: CaneyForm(
                key: ObjectKey(formModel),
                model: formModel,
                problems: _formProblems,
                localPathPickers: false,
              ),
            ),
          ),
          if (_formProblem case final problem?)
            Padding(
              padding: const EdgeInsets.only(top: 6),
              child: Text(
                problem,
                style: TextStyle(color: theme.colorScheme.error),
              ),
            ),
        ],
        if (request.thread.isNotEmpty) ...[
          const SizedBox(height: 12),
          Text('Thread', style: theme.textTheme.labelMedium),
          const SizedBox(height: 4),
          for (final entry in request.thread)
            Padding(
              padding: const EdgeInsets.only(bottom: 6),
              child: Container(
                width: double.infinity,
                padding: const EdgeInsets.all(10),
                decoration: BoxDecoration(
                  border: Border.all(color: theme.colorScheme.outlineVariant),
                  borderRadius: BorderRadius.circular(8),
                ),
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Row(
                      children: [
                        Expanded(
                          child: Text(switch (entry.kind) {
                            'reply' =>
                              'Agent ${request.shownAgent} replied (Agent\'s words)',
                            'rework' => '${entry.by} sent back for rework',
                            _ => '${entry.by} asked',
                          }, style: theme.textTheme.labelMedium),
                        ),
                        OoTime(entry.at, style: theme.textTheme.bodySmall),
                      ],
                    ),
                    const SizedBox(height: 4),
                    if (entry.kind == 'reply')
                      OoMarkdown(entry.text)
                    else
                      SelectableText(revealInvisible(entry.text)),
                  ],
                ),
              ),
            ),
        ],
      ],
    );
  }
}

/// The strings of [value], keys among them, that hold a character that renders as nothing.
Iterable<String> _hidden(Object? value) sync* {
  switch (value) {
    case String() when revealInvisible(value) != value:
      yield value;
    case Map():
      for (final entry in value.entries) {
        yield* _hidden(entry.key);
        yield* _hidden(entry.value);
      }
    case List():
      for (final item in value) {
        yield* _hidden(item);
      }
  }
}

class _RevisionDiff extends StatelessWidget {
  const _RevisionDiff({required this.previous, required this.current});

  final GreenInkRevision previous;
  final GreenInkRequestSummary current;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final sections = <(String, List<(String, String)>)>[
      if (previous.target != current.target)
        ('Target', diffLines(previous.target, current.target)),
      ('Reason', diffLines(previous.reason, current.reason)),
      ..._namedChanges(
        'option',
        _optionsRead(previous.options),
        _optionsRead(current.options),
      ),
      ..._namedChanges(
        'form field',
        _fieldsRead(previous.form),
        _fieldsRead(current.form),
      ),
      if (_formRest(previous.form) != _formRest(current.form))
        ('Form', diffLines(_formRest(previous.form), _formRest(current.form))),
    ];
    return Container(
      width: double.infinity,
      padding: const EdgeInsets.all(10),
      decoration: BoxDecoration(
        border: Border.all(color: theme.colorScheme.outlineVariant),
        borderRadius: BorderRadius.circular(8),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Text(
            'Changes from revision ${previous.revision} to ${current.revision} (Agent\'s words)',
            style: theme.textTheme.labelMedium,
          ),
          const SizedBox(height: 6),
          for (final (heading, lines) in sections) ...[
            Semantics(
              header: true,
              child: Text(heading, style: theme.textTheme.labelSmall),
            ),
            for (final (mark, line) in lines)
              Container(
                color: switch (mark) {
                  '-' => theme.colorScheme.errorContainer,
                  '+' => theme.colorScheme.tertiaryContainer,
                  _ => null,
                },
                padding: const EdgeInsets.symmetric(horizontal: 4, vertical: 1),
                child: Text(
                  '$mark ${revealInvisible(line)}',
                  // The mark and the colour are not said aloud as what they mean.
                  semanticsLabel: switch (mark) {
                    '-' => 'Removed: ${revealInvisible(line)}',
                    '+' => 'Added: ${revealInvisible(line)}',
                    _ => revealInvisible(line),
                  },
                  style: ooCode.copyWith(
                    color: switch (mark) {
                      '-' => theme.colorScheme.onErrorContainer,
                      '+' => theme.colorScheme.onTertiaryContainer,
                      _ => null,
                    },
                  ),
                ),
              ),
            const SizedBox(height: 4),
          ],
        ],
      ),
    );
  }
}

/// What was added, changed and removed between two sets of an Agent's named things, each
/// given by ID as its name and the text it reads as.
Iterable<(String, List<(String, String)>)> _namedChanges(
  String what,
  Map<String, (String, String)> before,
  Map<String, (String, String)> after,
) sync* {
  for (final MapEntry(key: id, value: (name, text)) in after.entries) {
    final was = before[id]?.$2;
    final heading = '$what: ${revealInvisible(name)}';
    if (was == null) {
      yield (
        'New $heading',
        [for (final line in text.split('\n')) ('+', line)],
      );
    } else if (was != text) {
      yield ('Changed $heading', diffLines(was, text));
    }
  }
  for (final MapEntry(key: id, value: (name, text)) in before.entries) {
    if (after.containsKey(id)) continue;
    yield (
      'Removed $what: ${revealInvisible(name)}',
      [for (final line in text.split('\n')) ('-', line)],
    );
  }
}

Map<String, (String, String)> _optionsRead(List<GreenInkOption> options) => {
  for (final option in options)
    option.id: (
      option.title,
      [
        'Title: ${option.title}',
        'Target: ${option.target}',
        if (option.detail.isNotEmpty) option.detail,
      ].join('\n'),
    ),
};

/// [value] with the keys of every map in order, so the same schema reads the same.
Object? _inOrder(Object? value) => switch (value) {
  Map() => {
    for (final key in value.keys.cast<String>().toList()..sort())
      key: _inOrder(value[key]),
  },
  List() => [for (final item in value) _inOrder(item)],
  _ => value,
};

String _schemaRead(Object? schema) =>
    const JsonEncoder.withIndent('  ').convert(_inOrder(schema));

/// Each field of a form, by its key: its title and what its schema says of it.
Map<String, (String, String)> _fieldsRead(Map<String, Object?>? form) {
  final fields = form?['properties'];
  final required = form?['required'];
  if (fields is! Map) return const {};
  return {
    for (final MapEntry(:key, :value) in fields.entries)
      '$key': (
        value is Map && value['title'] is String
            ? value['title'] as String
            : '$key',
        'Required: ${required is List && required.contains(key) ? 'yes' : 'no'}\n'
            '${_schemaRead(value)}',
      ),
  };
}

/// What a form says beside its fields.
String _formRest(Map<String, Object?>? form) => form == null
    ? ''
    : _schemaRead(
        {...form}
          ..remove('properties')
          ..remove('required'),
      );

/// Whether [schema], a field's, marks anything in it a secret. One that refers elsewhere is
/// taken for one: what it refers to is not read here.
bool _marksSecret(Object? schema) => switch (schema) {
  Map() =>
    schema['x-sensitive'] == true ||
        schema['writeOnly'] == true ||
        schema['format'] == 'password' ||
        schema.containsKey(r'$ref') ||
        schema.values.any(_marksSecret),
  List() => schema.any(_marksSecret),
  _ => false,
};

/// An answer as the signer is told it is sent.
String _answerRead(Object? value) => switch (value) {
  null || '' => 'nothing',
  true => 'yes',
  false => 'no',
  Map() =>
    value.entries
        .map(
          (entry) =>
              '${revealInvisible('${entry.key}')}: ${_answerRead(entry.value)}',
        )
        .join('\n'),
  List() => value.isEmpty ? 'nothing' : value.map(_answerRead).join(', '),
  _ => revealInvisible('$value'),
};

/// What a signature goes with: the Agent's reason, and the answers to its form that are sent.
/// A secret answer is told as given, never by its value.
class _SignedWith extends StatelessWidget {
  const _SignedWith({required this.request, required this.answers});

  final GreenInkRequestSummary request;
  final Map<String, Object?>? answers;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final muted = TextStyle(color: OoTokens.of(context).muted);
    final form = request.form;
    final fields = form?['properties'];
    (String, String) told(String key, Object? value) {
      final field = fields is Map ? fields[key] : null;
      final title = field is Map ? field['title'] : null;
      final secret =
          form?['x-sensitive'] == true ||
          form?['writeOnly'] == true ||
          _marksSecret(field);
      return (
        revealInvisible(title is String && title.isNotEmpty ? title : key),
        !secret
            ? _answerRead(value)
            : value == null || value == ''
            ? 'not given'
            : 'given',
      );
    }

    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Text('${request.shownAgent}\'s words', style: muted),
        const SizedBox(height: 2),
        Container(
          key: const ValueKey('signing-reason'),
          padding: const EdgeInsets.all(10),
          decoration: BoxDecoration(
            border: Border.all(color: theme.colorScheme.outlineVariant),
            borderRadius: BorderRadius.circular(8),
          ),
          child: Text(revealInvisible(request.reason)),
        ),
        if (answers case final answers? when answers.isNotEmpty) ...[
          const SizedBox(height: 12),
          Semantics(
            header: true,
            child: Text('Your answers, as sent', style: muted),
          ),
          for (final MapEntry(:key, :value) in answers.entries)
            if (told(key, value) case (final name, final said))
              Padding(
                padding: const EdgeInsets.only(top: 6),
                child: MergeSemantics(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.stretch,
                    children: [
                      Text(name, style: theme.textTheme.labelMedium),
                      Text(said),
                    ],
                  ),
                ),
              ),
        ],
      ],
    );
  }
}

class _PromptDialog extends StatefulWidget {
  const _PromptDialog({
    required this.title,
    required this.body,
    required this.label,
    required this.confirmLabel,
    required this.noteBytes,
  });

  final String title;
  final String body;
  final String label;
  final String confirmLabel;

  /// `[oo.limits] note_bytes`; `0` for no bound.
  final int noteBytes;

  @override
  State<_PromptDialog> createState() => _PromptDialogState();
}

class _PromptDialogState extends State<_PromptDialog> {
  final _controller = TextEditingController();
  String? _error;

  @override
  void dispose() {
    _controller.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    return AlertDialog(
      title: Text(widget.title),
      content: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          OoInline(widget.body),
          const SizedBox(height: 12),
          TextField(
            controller: _controller,
            minLines: 2,
            maxLines: 5,
            decoration: InputDecoration(
              labelText: widget.label,
              errorText: _error,
            ),
          ),
        ],
      ),
      actions: [
        TextButton(
          onPressed: () => Navigator.of(context).pop(),
          child: const Text('Cancel'),
        ),
        FilledButton(
          onPressed: () {
            final text = _controller.text.trim();
            if (text.isEmpty) {
              setState(() => _error = 'Enter a message first.');
              return;
            }
            final reason = noteLimitReason(text, widget.noteBytes);
            if (reason != null) {
              setState(() => _error = reason);
              return;
            }
            Navigator.of(context).pop(text);
          },
          child: Text(widget.confirmLabel),
        ),
      ],
    );
  }
}

/// Asks the signer to confirm: an approval with its lifetime and an optional note, or a
/// refusal with an optional reason.
class _DecisionDialog extends StatefulWidget {
  const _DecisionDialog({
    required this.request,
    required this.approve,
    required this.noteBytes,
    required this.post,
    required this.check,
    this.initialNote,
    this.option,
    this.answers,
  });

  final GreenInkRequestSummary request;
  final bool approve;
  final String? option;

  /// The answers to the request's form that [post] sends.
  final Map<String, Object?>? answers;

  /// The note of an earlier dialog on this request, kept when the person went to read what
  /// changed.
  final String? initialNote;

  /// Posts the decision of the revision this dialog opened with, once, when asked.
  final Future<void> Function(_Decision decision) post;

  /// Reads the request again, for a post that got no answer; never posts.
  final Future<({String text, bool stillWaiting})> Function() check;

  /// `[oo.limits] note_bytes`; `0` for no bound.
  final int noteBytes;

  @override
  State<_DecisionDialog> createState() => _DecisionDialogState();
}

class _DecisionDialogState extends State<_DecisionDialog> {
  late final _note = TextEditingController(text: widget.initialNote);
  int _lifetime = approvalLifetimes[1].$2;
  String? _error;
  bool _busy = false;
  GreenInkMoved? _moved;
  bool _unknown = false;
  String? _checked;

  String _timeOfDay(double seconds) {
    final time = DateTime.fromMillisecondsSinceEpoch((seconds * 1000).round());
    String two(int n) => n.toString().padLeft(2, '0');
    return '${two(time.hour)}:${two(time.minute)}';
  }

  String? get _keptNote {
    final note = _note.text.trim();
    return note.isEmpty ? null : note;
  }

  Future<void> _sign() async {
    // A second press before the button is drawn off posts nothing.
    if (_busy) return;
    final reason = noteLimitReason(_note.text, widget.noteBytes);
    if (reason != null) {
      setState(() => _error = reason);
      return;
    }
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      await widget.post((lifetime: _lifetime, note: _keptNote));
      if (mounted) {
        Navigator.of(context)
            .pop<_Closed>((signed: true, read: null, note: null));
      }
    } on GreenInkMoved catch (moved) {
      if (mounted) setState(() => _moved = moved);
    } on GreenInkUnknown {
      if (mounted) setState(() => _unknown = true);
    } on Object catch (error) {
      if (mounted) setState(() => _error = error.toString());
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  Future<void> _lookAgain() async {
    setState(() => _busy = true);
    try {
      final read = await widget.check();
      if (mounted) {
        setState(() {
          _checked = read.text;
          // Only a request still waiting at this revision may be signed again, by the person.
          _unknown = !read.stillWaiting;
        });
      }
    } on Object catch (error) {
      if (mounted) setState(() => _checked = error.toString());
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  void _close({int? read}) =>
      Navigator.of(context)
          .pop<_Closed>((signed: false, read: read, note: _keptNote));

  @override
  void dispose() {
    _note.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final moved = _moved;
    if (moved != null) {
      // OO-05: nothing is signed from here, and the note is kept.
      return AlertDialog(
        title: const Text('Nothing was signed'),
        content: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Text(moved.words(_timeOfDay)),
            if (_keptNote != null) ...[
              const SizedBox(height: 12),
              Text('Your note is kept: ${_keptNote!}'),
            ],
          ],
        ),
        actions: [
          TextButton(onPressed: _close, child: const Text('Close')),
          if (moved.canReadNext)
            FilledButton(
              onPressed: () => _close(read: moved.waiting),
              child: Text('Read revision ${moved.waiting}'),
            ),
        ],
      );
    }
    if (_unknown) {
      return AlertDialog(
        title: const Text('No answer'),
        content: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            const Text('It is not known if this was signed.'),
            if (_checked != null) ...[
              const SizedBox(height: 12),
              Text(_checked!),
            ],
          ],
        ),
        actions: [
          TextButton(onPressed: _close, child: const Text('Close')),
          FilledButton(
            onPressed: _busy ? null : _lookAgain,
            child: const Text('Check'),
          ),
        ],
      );
    }
    final request = widget.request;
    final approve = widget.approve;
    final chosen = widget.option == null
        ? null
        : request.options.where((opt) => opt.id == widget.option).firstOrNull;
    final targetText = chosen == null
        ? request.shownTarget
        : '${revealInvisible(chosen.title)} (${revealInvisible(chosen.target)})';
    return AlertDialog(
      scrollable: true,
      title: Text(approve ? 'Sign in green ink?' : 'Reject this step?'),
      // A long reason wraps here; without a width the dialog would grow to its longest line.
      content: ConstrainedBox(
        constraints: const BoxConstraints(maxWidth: 480),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Text(
              '${approve ? 'Let' : 'Refuse'} ${request.shownAgent} '
              '${request.shownKind} $targetText in Mission ${request.missionId}.',
            ),
            const SizedBox(height: 4),
            Text('Revision ${request.revision}'),
            const SizedBox(height: 12),
            _SignedWith(request: request, answers: widget.answers),
            if (_checked != null) ...[
              const SizedBox(height: 4),
              Text(_checked!),
            ],
            const SizedBox(height: 12),
            if (approve)
              DropdownButtonFormField<int>(
                initialValue: _lifetime,
                decoration: const InputDecoration(labelText: 'Approval lasts'),
                items: [
                  for (final (label, seconds) in approvalLifetimes)
                    DropdownMenuItem(value: seconds, child: Text(label)),
                ],
                onChanged: (seconds) =>
                    setState(() => _lifetime = seconds ?? _lifetime),
              ),
            TextField(
              controller: _note,
              decoration: InputDecoration(
                labelText: approve
                    ? 'Note for the Agent (optional)'
                    : 'Reason for the Agent (optional)',
                errorText: _error,
              ),
            ),
          ],
        ),
      ),
      actions: [
        TextButton(
          onPressed: _busy ? null : () => Navigator.of(context).pop(),
          child: const Text('Cancel'),
        ),
        FilledButton(
          onPressed: _busy ? null : _sign,
          child: Text(approve ? 'Approve' : 'Reject'),
        ),
      ],
    );
  }
}

/// An Operation's class authorisations, with a way to revoke the live ones. Needs
/// `approval.class`.
///
/// The [route] (page `green_ink`) names the Operation.
class ClassAuthorizationsPage extends StatefulWidget {
  const ClassAuthorizationsPage({
    required this.board,
    required this.route,
    required this.onRoute,
    super.key,
  });

  final MissionBoard board;
  final OoRoute route;
  final ValueChanged<OoRoute> onRoute;

  @override
  State<ClassAuthorizationsPage> createState() =>
      _ClassAuthorizationsPageState();
}

class _ClassAuthorizationsPageState extends State<ClassAuthorizationsPage> {
  Future<_Read<ClassAuthorizationSummary>>? _records;
  bool _revoking = false;

  OoScope get _scope =>
      OoScope(widget.route, widget.board.classAuthorizationOperations);

  @override
  void initState() {
    super.initState();
    _reload();
  }

  @override
  void didUpdateWidget(ClassAuthorizationsPage oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.route['operation_id'] != widget.route['operation_id']) {
      _reload();
    }
  }

  void _reload() {
    final shown = _scope.shown;
    setState(() {
      _records = shown.isEmpty
          ? null
          : readEach(shown, widget.board.loadClassAuthorizations, const []);
    });
  }

  Future<void> _revoke(
    String operationId,
    ClassAuthorizationSummary record,
  ) async {
    final confirmed = await confirmRemoval(
      context,
      title: 'Revoke class authorisation?',
      body:
          'Requests to ${record.kinds.join(', ')} ${revealInvisible(record.targetPattern)} will '
          'wait for green ink again.',
      action: 'Revoke',
    );
    if (!confirmed || !mounted) return;
    setState(() => _revoking = true);
    try {
      await widget.board.revokeClassAuthorization(
        operationId: operationId,
        id: record.id,
      );
      if (mounted) _reload();
    } on Object catch (error) {
      if (mounted) {
        OoNotice.of(context).error(error.toString());
      }
    } finally {
      if (mounted) setState(() => _revoking = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final operations = widget.board.classAuthorizationOperations;
    final scope = _scope;
    final operationId = scope.operation;
    if (operations.isEmpty) {
      return const Center(
        child: Text('No Operations grant approval.class to this account.'),
      );
    }
    final picker = OoOperationPicker(scope: scope, onRoute: widget.onRoute);
    final filters = OoFilterBar(
      route: widget.route,
      onRoute: widget.onRoute,
      padding: const EdgeInsets.only(top: 8),
    );
    if (scope.unreadable) {
      return Padding(
        padding: const EdgeInsets.all(24),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            picker,
            filters,
            Expanded(
              child: Center(
                child: Text(
                  'Operation ${OperationNames.of('${widget.route['operation_id']}')} does not grant '
                  'approval.class to this account.',
                ),
              ),
            ),
          ],
        ),
      );
    }
    return Padding(
      padding: const EdgeInsets.all(24),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          picker,
          filters,
          const SizedBox(height: 16),
          Text(
            'Standing approvals: a matching request is signed without asking.',
            style: Theme.of(context).textTheme.titleMedium,
          ),
          const SizedBox(height: 8),
          Expanded(
            child: FutureBuilder<_Read<ClassAuthorizationSummary>>(
              future: _records,
              builder: (context, snapshot) {
                if (snapshot.hasError) {
                  return Center(child: Text(snapshot.error.toString()));
                }
                if (!snapshot.hasData) {
                  return const Center(child: CircularProgressIndicator());
                }
                final read = snapshot.data!;
                final several = scope.shown.length > 1;
                if (read.rows.isEmpty && read.failed.isNotEmpty && !several) {
                  return Center(child: Text(read.failed.values.single));
                }
                if (read.rows.isEmpty && read.failed.isEmpty) {
                  return Center(
                    child: Text(
                      operationId == null
                          ? 'No class authorisations in an Operation you may '
                                'manage them in. A class authorisation signs a kind '
                                'of step in advance.'
                          : 'No class authorisations in this Operation. A class '
                                'authorisation signs a kind of step in advance.',
                      textAlign: TextAlign.center,
                    ),
                  );
                }
                final now = _now();
                return ListView(
                  children: [
                    if (read.failed.isNotEmpty)
                      OoReadFailures(failed: read.failed, several: several),
                    for (final (from, record) in read.rows)
                      ListTile(
                        title: Text(
                          '${record.kinds.join(', ')} · ${revealInvisible(record.targetPattern)}',
                        ),
                        subtitle: Text(
                          [
                            if (operationId == null) 'Operation $from',
                            if (record.agents.isNotEmpty)
                              'Agents ${record.agents.join(', ')}',
                            if (record.roles.isNotEmpty)
                              'roles ${record.roles.join(', ')}',
                            '${record.clearanceMin} and above',
                            record.maxUses == null
                                ? '${record.uses} uses'
                                : '${record.uses}/${record.maxUses} uses',
                            'expires ${ooRelativeTime(record.expiresAt)}',
                            'signed by ${record.signer}',
                          ].join(' · '),
                        ),
                        trailing: record.status(now) == 'live'
                            ? TextButton(
                                onPressed: _revoking || widget.board.demo
                                    ? null
                                    : () => _revoke(from, record),
                                child: const Text('Revoke'),
                              )
                            : Chip(
                                label: Text(record.status(now).toUpperCase()),
                              ),
                      ),
                  ],
                );
              },
            ),
          ),
        ],
      ),
    );
  }
}
