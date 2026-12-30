// Held briefs, charges, reports and the knowledge they carry.
part of '../main.dart';

// ignore_for_file: invalid_use_of_protected_member, invalid_use_of_visible_for_testing_member

/// Why a read of an Operation failed, in a few words.
String _unreadWhy(Object error) => switch (error) {
  GatewayRefused(statusCode: 404) => 'not found',
  GatewayRefused() => 'refused',
  _ => 'unreachable',
};

extension MissionBoardBoardReports on MissionBoard {
  /// The scopes whose Reports this account may read: its Operations (`mission.read`), its
  /// Stations (`station.read`) and M's own (`station.read` on `config:reports`).
  List<String> get reportScopes => [
    for (final operation in _operationsWith('mission.read'))
      'operation:$operation',
    for (final station in userSession?.stations ?? const <UserStationAccess>[])
      if (station.actions.contains('station.read'))
        'station:${station.stationId}',
    if (demo || (userSession?.reports.contains('station.read') ?? false)) 'm',
  ];

  /// Where this person keeps what is known: their own memory, everyone's, and each Operation
  /// they read. The first is where a new entry starts.
  List<String> get knowledgeScopes => [
    if (userSession?.personId case final person?) 'person:$person',
    'global',
    for (final operation in _operationsWith('mission.read'))
      'operation:$operation',
  ];

  /// Whether this account may assess or reopen a Report of [scope]: `mission.control` on an
  /// Operation, `station.configure` on a Station or on M's own.
  bool controlsReports(String scope) {
    if (demo) return true;
    if (scope == 'm') {
      return userSession?.reports.contains('station.configure') ?? false;
    }
    if (scope.startsWith('operation:')) {
      return _operationsWith('mission.control')
          .contains(scope.substring('operation:'.length));
    }
    if (scope.startsWith('station:')) {
      final id = scope.substring('station:'.length);
      return userSession?.stations.any(
            (station) =>
                station.stationId == id &&
                station.actions.contains('station.configure'),
          ) ??
          false;
    }
    return false;
  }

  /// What a Reports call says when the gateway refuses: its own words, else [fallback].
  GatewayRefused _reportsRefused(http.Response response, String fallback) {
    try {
      final body = jsonDecode(response.body);
      if (body is Map<String, dynamic> && body['error'] is String) {
        final report = body['report'];
        final marks = report is Map<String, dynamic>
            ? [
                if (report['classification'] case final String level) level,
                if (report['handling'] case final String handling) handling,
                ...(report['compartments'] as List<dynamic>? ?? const [])
                    .cast<String>(),
              ]
            : const <String>[];
        return GatewayRefused(
          response.statusCode,
          marks.isEmpty
              ? body['error'] as String
              : '${body['error']} Its markings: ${marks.join(', ')}.',
        );
      }
    } on FormatException {
      // The fallback says it.
    }
    return GatewayRefused(response.statusCode, fallback);
  }

  Future<Map<String, dynamic>> _reportsCall(
    String method,
    String path,
    String what, {
    Object? body,
  }) async {
    final response = await _userRequest(method, path, body: body);
    if (response.statusCode < 200 || response.statusCode >= 300) {
      throw _reportsRefused(response, 'The gateway refused $what.');
    }
    return jsonDecode(response.body) as Map<String, dynamic>;
  }

  /// Asks the Station that holds the charge [scope] to run its next turn now. Answers what the
  /// gateway says came of it: `requested`, `pending` (a wake already waits) or `running` (a turn
  /// is under way and no second one was asked for).
  Future<String> wakeCharge(String scope) async {
    if (demo) return 'requested';
    final response = await _userRequest(
      'POST',
      '/v1/user/charges/${Uri.encodeComponent(scope)}/wake',
    );
    if (response.statusCode != 200) {
      throw GatewayRefused(
        response.statusCode,
        response.statusCode == 403
            ? 'Running a charge now needs charge.converse and its control.'
            : 'The gateway refused to wake $scope.',
      );
    }
    return (jsonDecode(response.body) as Map<String, dynamic>)['state']
            as String? ??
        'requested';
  }

  /// Asks the Station that holds the charge [scope] to end its standing Run and take its next
  /// turn in a fresh one with its logbook. Answers what the gateway says: `requested` or `pending`
  /// (a restart already waits). A turn under way is never cut.
  Future<String> restartCharge(String scope) async {
    if (demo) return 'requested';
    final response = await _userRequest(
      'POST',
      '/v1/user/charges/${Uri.encodeComponent(scope)}/restart',
    );
    if (response.statusCode != 200) {
      throw GatewayRefused(
        response.statusCode,
        response.statusCode == 403
            ? 'Restarting a charge needs charge.converse and its control.'
            : 'The gateway refused to restart $scope.',
      );
    }
    return (jsonDecode(response.body) as Map<String, dynamic>)['state']
            as String? ??
        'requested';
  }

  /// What this person and the charge [scope] said to each other: the newest page, or the one
  /// before [before].
  Future<TalkPage> chargeConversation(String scope, {int? before}) async {
    final response = await _userRequest(
      'GET',
      '/v1/user/charges/${Uri.encodeComponent(scope)}/conversation'
          '${before == null ? '' : '?before=$before'}',
    );
    if (response.statusCode != 200) {
      throw _reportsRefused(response, 'the gateway refused them.');
    }
    return TalkPage.fromJson((jsonDecode(response.body) as Map).cast());
  }

  /// Sends [text] to the charge [scope]: the gateway keeps it for the Station that runs the
  /// charge now or next, and says why it waits when no Run may start.
  Future<({KeptMessage kept, WakeBlocked? blocked})> sendToCharge(
    String scope,
    String text,
  ) async {
    final response = await _userRequest(
      'POST',
      '/v1/user/charges/${Uri.encodeComponent(scope)}/messages',
      body: {'text': text},
    );
    if (response.statusCode != 200) {
      throw _reportsRefused(response, 'the gateway refused the message.');
    }
    final answer = jsonDecode(response.body) as Map<String, dynamic>;
    return (
      kept: KeptMessage(
        id: answer['control'] as String? ?? '',
        at: ooClock().millisecondsSinceEpoch / 1000,
        text: text,
      ),
      blocked: answer['blocked'] is Map<String, dynamic>
          ? WakeBlocked.fromJson(answer['blocked'] as Map<String, dynamic>)
          : null,
    );
  }

  /// Every Report of one scope, a page at a time until a page is not full: the gateway cuts a
  /// page at its own limit, and what is past it is read by passing over what was read.
  Future<ReportsRead> _readScopeReports(String scope) async {
    var read = ReportsRead.fromJson(
      await _reportsCall(
        'GET',
        '/v1/reports?scope=${Uri.encodeQueryComponent(scope)}',
        'the Reports of $scope',
      ),
    );
    while (read.more) {
      final next = ReportsRead.fromJson(
        await _reportsCall(
          'GET',
          '/v1/reports?scope=${Uri.encodeQueryComponent(scope)}'
              '&offset=${read.reports.length}',
          'the Reports of $scope',
        ),
      );
      if (next.reports.isEmpty) break;
      read = read.followedBy(next);
    }
    return read;
  }

  /// Assesses an open Report; [body] is the PUT's own (`assessment`, `reason` and what that
  /// assessment takes). Answers the Report as it is now.
  Future<ReportSummary> assessReport(
    String id,
    Map<String, Object?> body,
  ) async {
    if (demo) throw StateError('Assessing a report is unavailable in preview.');
    return ReportSummary.fromJson(
      await _reportsCall(
        'PUT',
        '/v1/reports/${Uri.encodeComponent(id)}/assessment',
        'the assessment',
        body: body,
      ),
    );
  }

  /// Opens an assessed or closed Report again, for [reason].
  Future<ReportSummary> reopenReport(String id, String reason) async {
    if (demo) throw StateError('Reopening a report is unavailable in preview.');
    return ReportSummary.fromJson(
      await _reportsCall(
        'POST',
        '/v1/reports/${Uri.encodeComponent(id)}/reopen',
        'reopening the report',
        body: {'reason': reason},
      ),
    );
  }

  /// A source's reliability, how it was earned and the closed Reports behind it.
  Future<ReportSourceStanding> loadReportSource(String key) async => demo
      ? ReportSourceStanding(
          source: key,
          reliability: 'F',
          rated: false,
          counted: 0,
          confirmed: 0,
          minReports: 5,
          counts: const [],
          confirms: const [],
          bands: const [],
          reports: const [],
        )
      : ReportSourceStanding.fromJson(
          await _reportsCall(
            'GET',
            '/v1/reports/sources/${Uri.encodeComponent(key)}',
            'the source',
          ),
        );

  /// Reads one list from each of [operations]; counts the Operations the gateway refused
  /// (403) and those that failed otherwise.
  Future<_Sweep<T>> _sweep<T>(
    List<String> operations,
    Future<List<T>> Function(String operationId) load,
  ) async {
    var refused = 0;
    final unread = <String, String>{};
    final lists = await Future.wait([
      for (final operation in operations)
        load(operation).catchError((Object error) {
          if (error is GatewayRefused && error.statusCode == 403) {
            refused++;
          } else {
            unread[operation] = _unreadWhy(error);
          }
          return <T>[];
        }),
    ]);
    return _Sweep(
      [for (final list in lists) ...list],
      operations.length,
      refused,
      unread,
    );
  }

  /// Settles [source] from what its [sweep] gave: live, or not asked, or refused everywhere
  /// (no access, its data gone), or stale. Stale keeps of [current] the rows of the Operations
  /// whose read failed, as [operationOf] names them, and none of one that refused.
  List<T> _settle<T>(
    BoardSource source,
    _Sweep<T> sweep,
    List<T> current,
    String Function(T row) operationOf,
  ) {
    final answered = sweep.asked - sweep.refused - sweep.failed;
    if (sweep.asked == 0 || answered > 0) {
      // Some answered: show them, and name the Operations that did not.
      _live(source);
      if (sweep.unread.isEmpty) {
        _unread.remove(source);
      } else {
        _unread[source] = sweep.unread;
      }
      return sweep.items;
    }
    _unread.remove(source);
    if (sweep.failed == 0) {
      _failed(source, forbidden: true);
      return const [];
    }
    _failed(source);
    return [
      for (final row in current)
        if (sweep.unread.containsKey(operationOf(row))) row,
    ];
  }

  /// The Mission proposals in every Operation where this account may decide them.
  Future<_Sweep<MissionProposalSummary>> _loadAllProposals() =>
      _sweep(proposalOperations, loadMissionProposals);

  /// Releases a held brief to the queue, or refuses it with an optional reason.
  Future<void> decideHeldBrief({
    required String operationId,
    required String key,
    required bool release,
    String? reason,
  }) async {
    if (demo) {
      throw StateError('Held brief decisions are unavailable in preview.');
    }
    final response = await _userRequest(
      'POST',
      '/v1/user/operations/${Uri.encodeComponent(operationId)}'
          '/held-briefs/${Uri.encodeComponent(key)}/'
          '${release ? 'release' : 'refuse'}',
      body: release ? null : {'reason': ?reason},
    );
    switch (response.statusCode) {
      case 200:
        await refresh();
      case 403:
        throw StateError(
          'Your account lacks mission.create in this Operation.',
        );
      case 404:
        throw StateError('The brief is no longer held.');
      default:
        throw StateError('The gateway refused the held brief decision.');
    }
  }

  /// Writes a memory, tradecraft, rule or contact: a new one of [kind] in [scope], or, with
  /// [id], its next revision from [revision], which is refused once it has moved on.
  /// [compartments], when given, protect it; [topics] are kept as they were when null. Answers
  /// the Report as it is now: `standing`, or `open` where the person may only propose.
  Future<ReportSummary> saveKnowledge({
    required String title,
    required String text,
    String? scope,
    String kind = 'memory',
    String summary = '',
    String? id,
    int? revision,
    List<String>? topics,
    List<String>? compartments,
  }) async {
    if (demo) throw StateError('Changes are unavailable in preview.');
    final body = {
      if (id == null) 'scope': scope,
      if (id == null) 'kind': kind,
      'title': title,
      if (summary.isNotEmpty) 'summary': summary,
      'text': text,
      'revision': ?revision,
      'topics': ?topics,
      'compartments': ?compartments,
    };
    return ReportSummary.fromJson(
      await _reportsCall(
        id == null ? 'POST' : 'PUT',
        id == null ? '/v1/reports' : '/v1/reports/${Uri.encodeComponent(id)}',
        'the change',
        body: body,
      ),
    );
  }

  /// Forgets a memory with its earlier revisions, or retires tradecraft, a rule or a contact;
  /// where the person may only propose it, it waits for a verdict.
  Future<void> forgetKnowledge(String id) async {
    if (demo) throw StateError('Changes are unavailable in preview.');
    await _reportsCall(
      'DELETE',
      '/v1/reports/${Uri.encodeComponent(id)}',
      'forgetting it',
    );
  }

  /// Accepts what an Agent proposed for knowledge, or closes it with no action.
  Future<void> decideKnowledge(String id, {required bool approve}) async {
    if (demo) throw StateError('Changes are unavailable in preview.');
    await assessReport(id, {
      'assessment': approve ? 'accepted' : 'no_action',
      'reason': approve
          ? 'Accepted in Outer Office.'
          : 'Declined in Outer Office.',
    });
  }

  /// Why a read of [what] came back with [status]: the person may not, or it failed.
  StateError _readRefused(int status, String what) => status == 403
      ? ReadForbidden('This account may not read $what.')
      : StateError(
          'Universal Exports could not give $what (HTTP $status). Try again.',
        );
}
