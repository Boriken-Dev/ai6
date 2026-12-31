import 'dart:async';

import 'package:caney/command_line.dart' show CommandLine;
import 'package:material_ui/material_ui.dart';

import '../main.dart';
import '../shell/oo_notices.dart';
import '../widgets/oo_inline.dart';
import '../widgets/oo_data_table.dart';
import '../widgets/oo_phone.dart';
import '../routes/oo_route.dart';
import '../routes/oo_scope.dart';
import '../settings/oo_config.dart';
import '../theme/oo_icon.dart';
import '../theme/oo_tokens.dart';
import 'account_sign_ins.dart';
import 'add_account.dart';
import 'models_section.dart';
import 'sign_in_messages.dart';
import '../shell/oo_empty.dart';
import '../shell/oo_freshness.dart';
import '../shell/oo_link.dart';
import '../shell/operation_names.dart';
import '../theme/oo_code.dart';

import 'package:caney/shell.dart'
    show ItemBrief, ItemTone, ShellMenuItem, ToolButton, ToolMenu;

import '../roster/record_editor.dart' show RosterChanged;
import '../roster/roster_page.dart';
import '../widgets/oo_list_bar.dart';
import 'account_dialogs.dart';

part 'account_lists.dart';

/// How much of one provider quota window an account has used.
@immutable
class QuotaWindowSummary {
  const QuotaWindowSummary({
    required this.name,
    this.usedPermille,
    this.resetsAt,
    this.status,
    this.models = const [],
    this.observedAt,
  });

  final String name;

  /// The models it covers, when the provider names them; empty for every model.
  final List<String> models;

  /// When it was last read, in Unix seconds.
  final double? observedAt;

  /// Thousandths used, when the provider reported a figure.
  final int? usedPermille;

  /// Unix seconds.
  final double? resetsAt;
  final String? status;

  factory QuotaWindowSummary.fromJson(Map<String, dynamic> json) =>
      QuotaWindowSummary(
        name: json['name'] as String,
        usedPermille: json['used_permille'] as int?,
        resetsAt: (json['resets_at'] as num?)?.toDouble(),
        status: json['status'] as String?,
        models: [...?(json['models'] as List<dynamic>?)?.cast<String>()],
        observedAt: (json['observed_at'] as num?)?.toDouble(),
      );

  /// `five hour 42.5%`, or `five hour unknown` when no figure was reported.
  String get label {
    final window =
        '${name.replaceAll('_', ' ')}${models.isEmpty ? '' : ' (${models.join(', ')})'}';
    return switch (usedPermille) {
      final used? => '$window ${used ~/ 10}.${used % 10}%',
      null => '$window ${status ?? 'unknown'}',
    };
  }
}

/// A request waiting for a Station that holds a login to act on it.
@immutable
class PoolLoginRequest {
  const PoolLoginRequest({
    required this.action,
    this.station,
    this.by = '',
    this.at,
  });

  /// `add_station`, `remove_station` or `sign_out_and_forget`.
  final String action;
  final String? station;
  final String by;

  /// Unix seconds.
  final double? at;

  factory PoolLoginRequest.fromJson(Map<String, dynamic> json) =>
      PoolLoginRequest(
        action: json['action'] as String,
        station: json['station'] as String?,
        by: json['by'] as String? ?? '',
        at: (json['at'] as num?)?.toDouble(),
      );

  /// What it asks, as `adding Station x`.
  String get label => switch (action) {
    'add_station' => 'adding Station ${station ?? ''}'.trim(),
    'remove_station' => 'removing Station ${station ?? ''}'.trim(),
    'sign_out_and_forget' => 'signing out and forgetting the login',
    _ => action.replaceAll('_', ' '),
  };
}

/// The state of a pool account's sealed login: never its contents.
@immutable
class PoolLogin {
  const PoolLogin({
    this.stations = const [],
    this.expiresAt,
    this.renewedAt,
    this.renewalHeldBy,
    this.renewalHeldUntil,
    this.lastResult,
    this.lastAttemptAt,
    this.failures = 0,
    this.needsPerson,
    this.needsPersonCommand,
    this.requests = const [],
  });

  /// The Stations the login is sealed to.
  final List<String> stations;

  /// Unix seconds, when its files say.
  final double? expiresAt;
  final double? renewedAt;
  final String? renewalHeldBy;
  final double? renewalHeldUntil;

  /// `renewed`, `unchanged`, `added` or `failed: <why>`.
  final String? lastResult;
  final double? lastAttemptAt;
  final int failures;

  /// Why a person is needed, when one is.
  final String? needsPerson;
  final String? needsPersonCommand;
  final List<PoolLoginRequest> requests;

  factory PoolLogin.fromJson(Map<String, dynamic> json) => PoolLogin(
    stations: [...?(json['stations'] as List<dynamic>?)?.cast<String>()],
    expiresAt: (json['expires_at'] as num?)?.toDouble(),
    renewedAt: (json['renewed_at'] as num?)?.toDouble(),
    renewalHeldBy: json['renewal_held_by'] as String?,
    renewalHeldUntil: (json['renewal_held_until'] as num?)?.toDouble(),
    lastResult: json['last_result'] as String?,
    lastAttemptAt: (json['last_attempt_at'] as num?)?.toDouble(),
    failures: json['failures'] as int? ?? 0,
    needsPerson: json['needs_person'] as String?,
    needsPersonCommand: json['needs_person_command'] as String?,
    requests: [
      for (final request in (json['requests'] as List<dynamic>?) ?? const [])
        PoolLoginRequest.fromJson(request as Map<String, dynamic>),
    ],
  );

  /// `Renewal held by station-a until in 4 min`, while a Station holds the renewal.
  String? get holderLabel => switch (renewalHeldBy) {
    final holder? =>
      'Renewal held by $holder'
          '${renewalHeldUntil == null ? '' : ' until ${ooRelativeTime(renewalHeldUntil!)}'}',
    null => null,
  };

  /// `Renewed 3 h ago`, or `Renewal failed: why` when the last attempt failed.
  String? get renewalLabel {
    final result = lastResult;
    if (result != null && result.startsWith('failed')) {
      final why = result.substring(6).replaceFirst(RegExp(r'^:\s*'), '');
      return 'Renewal failed${why.isEmpty ? '' : ': $why'}'
          '${lastAttemptAt == null ? '' : ' (${ooRelativeTime(lastAttemptAt!)})'}';
    }
    if (renewedAt == null) return null;
    final verb = result == 'added' ? 'Added' : 'Renewed';
    return '$verb ${ooRelativeTime(renewedAt!)}';
  }

  /// `Ends in 2 d`, or `Ended 1 h ago`.
  String? get expiryLabel => switch (expiresAt) {
    final at? =>
      at > ooClock().millisecondsSinceEpoch / 1000
          ? 'Ends ${ooRelativeTime(at)}'
          : 'Ended ${ooRelativeTime(at)}',
    null => null,
  };

  /// `May be held by station-a, station-b`, or that no Station may.
  String get stationsLabel => stations.isEmpty
      ? 'No Station may hold it'
      : 'May be held by ${stations.join(', ')}';

  /// One line per request still waiting.
  List<String> get requestLabels => [
    for (final request in requests)
      'Waiting for a Station holding the login: ${request.label}',
  ];

  /// What introduces [needsPersonCommand], drawn as a line that can be copied.
  String? get needsPersonRun => needsPersonCommand == null
      ? null
      : 'Run this on a host where you are signed in:';
}

/// A change to an account's login a person asks for.
sealed class PoolLoginChange {
  const PoolLoginChange();
}

/// Seal the login to one more Station.
class PoolLoginAddStation extends PoolLoginChange {
  const PoolLoginAddStation(this.station);
  final String station;
}

/// Stop sealing the login to a Station.
class PoolLoginRemoveStation extends PoolLoginChange {
  const PoolLoginRemoveStation(this.station);
  final String station;
}

/// Forget the login, first signing it out at the provider when [signOut].
class PoolLoginForget extends PoolLoginChange {
  const PoolLoginForget({this.signOut = false});
  final bool signOut;
}

/// The last request that an account's usage be read now, and how a Station answered.
@immutable
class PoolUsageRead {
  const PoolUsageRead({
    required this.requestedAt,
    this.answeredAt,
    this.result,
  });

  /// Unix seconds.
  final double requestedAt;

  /// Unix seconds, once a Station answered.
  final double? answeredAt;

  /// `read`, `reading from 5s ago` or `not read: why`; never a credential.
  final String? result;

  factory PoolUsageRead.fromJson(Map<String, dynamic> json) => PoolUsageRead(
    requestedAt: (json['requested_at'] as num).toDouble(),
    answeredAt: (json['answered_at'] as num?)?.toDouble(),
    result: json['result'] as String?,
  );

  /// As a person reads it.
  String get label => answeredAt == null
      ? 'Usage requested ${ooRelativeTime(requestedAt)}, no Station has answered yet'
      : 'Usage request ${ooRelativeTime(answeredAt!)}: ${result ?? 'answered'}';
}

/// One pool account as the board shows it: never a credential.
@immutable
class PoolAccountSummary {
  const PoolAccountSummary({
    required this.pool,
    required this.account,
    required this.handler,
    required this.kind,
    this.provider,
    this.signInNeeded,
    required this.active,
    this.otherRuns = 0,
    this.maxConcurrent,
    this.off = false,
    this.windows = const [],
    this.limitedUntil,
    this.tokensToday = 0,
    this.login,
    this.usageRead,
    this.priority = 0,
    this.notices = const [],
  });

  final int priority;

  /// What using its kind brings with it, as its provider says it.
  final List<String> notices;

  final String pool;
  final String account;
  final String handler;
  final String kind;

  /// The account provider that keeps the kind; null for a harness's own login.
  final String? provider;

  /// Why a person must sign it in again, when its provider refused what it holds.
  final String? signInNeeded;

  /// This Operation's Missions whose Runs use it now.
  final List<String> active;

  /// How many Runs of other Operations use it now.
  final int otherRuns;
  final int? maxConcurrent;

  /// Whether a person switched it off: it takes no new Run.
  final bool off;
  final List<QuotaWindowSummary> windows;

  /// Unix seconds, while its provider refuses work.
  final double? limitedUntil;
  final int tokensToday;

  /// The sealed login it keeps, or null for an account that keeps none.
  final PoolLogin? login;

  /// The last time a person asked for its usage to be read now.
  final PoolUsageRead? usageRead;

  factory PoolAccountSummary.fromJson(Map<String, dynamic> json) =>
      PoolAccountSummary(
        pool: json['pool'] as String,
        account: json['account'] as String,
        handler: json['handler'] as String,
        kind: json['kind'] as String,
        provider: json['provider'] as String?,
        signInNeeded: json['sign_in_needed'] as String?,
        active: [
          for (final claim in json['active'] as List<dynamic>)
            (claim as Map<String, dynamic>)['mission_id'] as String,
        ],
        otherRuns: json['other_runs'] as int? ?? 0,
        maxConcurrent: json['max_concurrent'] as int?,
        off: json['off'] as bool? ?? false,
        priority: json['priority'] as int? ?? 0,
        notices: [...?(json['notices'] as List<dynamic>?)?.cast<String>()],
        windows: [
          for (final window in json['windows'] as List<dynamic>)
            QuotaWindowSummary.fromJson(window as Map<String, dynamic>),
        ],
        limitedUntil: (json['limited_until'] as num?)?.toDouble(),
        tokensToday: json['tokens_today'] as int,
        login: switch (json['login']) {
          final Map<String, dynamic> login => PoolLogin.fromJson(login),
          _ => null,
        },
        usageRead: switch (json['usage_read']) {
          final Map<String, dynamic> read => PoolUsageRead.fromJson(read),
          _ => null,
        },
      );

  /// The service it is signed in to: its provider, or the harness whose login it is.
  String get service => provider ?? handler;

  /// Why it needs a person, when it does.
  String? get needsPerson => login?.needsPerson ?? signInNeeded;

  String? get needsPersonLabel => switch (needsPerson) {
    final why? => '${PoolAccountState.needsPerson.word}: $why.',
    null => null,
  };

  /// `1/2 Runs`, or `1 Run` without a limit.
  String get runs {
    final count = active.length + otherRuns;
    final noun = (maxConcurrent ?? count) == 1 ? 'Run' : 'Runs';
    return maxConcurrent == null
        ? '$count $noun'
        : '$count/$maxConcurrent $noun';
  }

  /// When its usage was last read: the newest of its windows'.
  String? get readLabel {
    final read = [for (final window in windows) ?window.observedAt];
    if (read.isEmpty) return null;
    final newest = read.reduce((a, b) => a > b ? a : b);
    return newest > 0 ? 'Usage read ${ooRelativeTime(newest)}' : null;
  }

  /// The highest window use, as a fraction, when any was reported.
  double? get highestUse {
    final used = [for (final window in windows) ?window.usedPermille];
    if (used.isEmpty) return null;
    return used.reduce((a, b) => a > b ? a : b) / 1000;
  }

  /// Whether it is limited now: it has a time it comes back, and that time has not passed.
  bool get isLimited => switch (limitedUntil) {
    final until? => until > _now(),
    null => false,
  };

  String? get offLabel => off ? 'Off: takes no new Run' : null;

  /// When it comes back, or that the limit ended: a time that has passed is not "back in" any
  /// more.
  String? get limitedLabel => switch (limitedUntil) {
    final until? when isLimited =>
      '${PoolAccountState.limited.word}, back ${ooRelativeTime(until.toDouble())}',
    final until? => 'Limit ended ${ooRelativeTime(until.toDouble())}',
    null => null,
  };

  static double _now() => ooClock().millisecondsSinceEpoch / 1000;
}

/// How a pool account stands. Its word, sign and colour come from here and nowhere else, so
/// no place draws a sign that says other than the words beside it.
enum PoolAccountState {
  needsPerson('Needs a person', Icons.warning_amber),
  off('Off', Icons.pause_circle_outline),
  limited('Limited', Icons.hourglass_bottom),
  ready(null, Icons.check_circle_outline);

  const PoolAccountState(this.word, this.icon);

  /// Said of the account; nothing is said of one that is ready.
  final String? word;
  final IconData icon;

  /// A login that needs a person says so whether or not the account is also off or limited.
  static PoolAccountState of(PoolAccountSummary account) =>
      account.needsPerson != null
      ? needsPerson
      : account.off
      ? off
      : account.isLimited
      ? limited
      : ready;

  Color color(OoTokens tokens) => switch (this) {
    needsPerson => tokens.warning,
    off => tokens.muted,
    limited => tokens.danger,
    ready => tokens.success,
  };
}

/// One tab of the Accounts page: the pool accounts an Operation may draw from, as `logins`, as
/// `pools` or as their `usage`.
///
/// The [route] (page `pools`) names the Operation and may narrow the list to one `pool`.
class AccountPoolsPage extends StatefulWidget {
  const AccountPoolsPage({
    required this.board,
    required this.route,
    required this.onRoute,
    required this.tab,
    this.refreshEvery = RefreshSettings.defaultPools,
    super.key,
  });

  final String tab;

  final MissionBoard board;
  final OoRoute route;
  final ValueChanged<OoRoute> onRoute;

  /// How often the accounts are fetched again while the page is shown.
  final Duration? refreshEvery;

  @override
  State<AccountPoolsPage> createState() => _AccountPoolsPageState();
}

class _AccountPoolsPageState extends State<AccountPoolsPage> {
  /// The accounts shown, each with the Operation it was read in.
  List<(String, PoolAccountSummary)> _accounts = const [];

  /// The Operations whose accounts could not be read, with why.
  Map<String, String> _failed = const {};
  bool _loading = false;
  Timer? _timer;

  /// What may be signed in to, read while an account shown needs a person and this one may help.
  AccountOffers _offers = AccountOffers.none;
  Set<String> _offeredFor = const {};

  /// The pool records, on the Pools tab of who may read them.
  List<RosterRecord> _poolRecords = const [];

  /// Opens the account dialog, while this person may add accounts.
  void Function([AgainAccount? again])? _openDialog;
  late final AccountSignIns _signIns = widget.board.accountSignIns;

  OoScope get _scope => OoScope(widget.route, widget.board.poolOperations);

  /// The read error to show in place of the list: the one Operation's, when only one is read.
  String? get _error =>
      _scope.shown.length == 1 ? _failed[_scope.shown.single] : null;

  @override
  void initState() {
    super.initState();
    _signIns.addListener(_load);
    unawaited(_load());
    if (widget.refreshEvery case final every?) {
      _timer = Timer.periodic(every, (_) {
        if (widget.board.visible) unawaited(_load());
      });
    }
  }

  @override
  void didUpdateWidget(AccountPoolsPage oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.route['operation_id'] != widget.route['operation_id']) {
      setState(() {
        _accounts = const [];
        _failed = const {};
      });
      unawaited(_load());
    }
  }

  @override
  void dispose() {
    _signIns.removeListener(_load);
    _timer?.cancel();
    super.dispose();
  }

  /// Reads the pool records where the tab lists pools.
  Future<void> _loadRecords() async {
    if (widget.tab != 'pools' || !widget.board.canReadRecords('pools')) return;
    try {
      final records = await widget.board.loadRoster('pools');
      if (mounted) setState(() => _poolRecords = records.records);
    } on Object {
      // The pools the accounts name are still listed; the next read asks again.
    }
  }

  Future<void> _load() async {
    final records = _loadRecords();
    final shown = _scope.shown;
    if (shown.isEmpty) return records;
    setState(() => _loading = true);
    final read = await readEach(shown, widget.board.loadPools, _accounts);
    if (!mounted || shown.join('\n') != _scope.shown.join('\n')) return;
    setState(() {
      _accounts = read.rows;
      _failed = read.failed;
      _loading = false;
    });
    await records;
    await _readOffers();
  }

  /// Reads the offers again when other accounts than before need a person: whether this person may
  /// sign one in is the gateway's to say, since its pool may be open to more than they see.
  Future<void> _readOffers() async {
    if (widget.board.poolManageOperations.isEmpty) return;
    final needing = {
      for (final (_, account) in _accounts)
        if (account.needsPerson != null)
          accountKey(account.pool, account.account),
    };
    // The lists word a service as its offer does, so they read the offers once at least.
    if (_offeredFor.containsAll(needing) &&
        (widget.tab == 'usage' || !identical(_offers, AccountOffers.none))) {
      return;
    }
    try {
      final offers = await widget.board.loadAccountOffers();
      if (!mounted) return;
      setState(() {
        _offers = offers;
        _offeredFor = needing;
      });
    } on Object {
      // Without them no account is offered to be signed in again; the next read asks again.
    }
  }

  /// [account] as the sign-in dialog takes it, where this person may sign it in from here.
  AgainAccount? _again(PoolAccountSummary account) {
    final service = _serviceOf(account);
    final may = _offers.pool(account.pool)?.mayAdd ?? false;
    if (!may || service == null) return null;
    return (service: service.id, pool: account.pool, account: account.account);
  }

  OfferedService? _serviceOf(PoolAccountSummary account) =>
      _offers.serviceFor(account.provider, account.handler);

  /// Why this person cannot sign [account] in from here; null where they can.
  String? _whyNotAgain(PoolAccountSummary account) {
    if (_again(account) != null) return null;
    if (widget.board.poolManageOperations.isEmpty) {
      return 'Signing it in again takes the right to manage accounts.';
    }
    if (identical(_offers, AccountOffers.none)) {
      return 'What can be signed in to could not be read: reload the page.';
    }
    if (_serviceOf(account) == null) {
      return 'It cannot be signed in from here: it uses the login of the '
          'machine it runs on.';
    }
    return 'Its pool is open to Operations you do not manage, so you cannot '
        'sign it in again.';
  }

  /// The button that signs [account] in again; null where [_whyNotAgain] says why.
  Widget? _signInAgain(PoolAccountSummary account) => switch (_again(account)) {
    null => null,
    final again => AccountDialogButton(board: widget.board, again: again),
  };

  /// Why an account needs a person, and what helps: signing in again from here, else the command to
  /// run on a host.
  Widget _needsBlock(PoolAccountSummary account, String needs) {
    final color = PoolAccountState.needsPerson.color(OoTokens.of(context));
    final again = _signInAgain(account);
    return Padding(
      padding: const EdgeInsets.only(top: 6),
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Icon(PoolAccountState.needsPerson.icon, size: 18, color: color),
          const SizedBox(width: 6),
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              spacing: 6,
              children: [
                OoInline(
                  needs,
                  style: TextStyle(color: color, fontWeight: FontWeight.w600),
                ),
                if (again != null)
                  again
                else if (account.login?.needsPersonRun case final run?) ...[
                  Text(run),
                  CommandLine(
                    account.login!.needsPersonCommand!,
                    style: ooCode,
                  ),
                ],
              ],
            ),
          ),
        ],
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final operations = widget.board.poolOperations;
    if (operations.isEmpty &&
        !(widget.tab == 'pools' && _poolRecords.isNotEmpty)) {
      return const Center(
        child: Text('No account pool is visible to this account.'),
      );
    }
    final scope = _scope;
    final operation = scope.operation;
    final shown = scope.shown;
    final pool = widget.route['pool'];
    final mission = widget.route['mission_id'];
    final accounts = [
      for (final row in _accounts)
        if ((pool == null || row.$2.pool == pool) &&
            (mission == null || row.$2.active.contains(mission)))
          row,
    ];
    final phone = onPhone(context);
    final pools = widget.tab == 'pools' ? _pools(accounts) : const <_Pool>[];
    final empty = widget.tab == 'pools' ? pools.isEmpty : accounts.isEmpty;
    final models = widget.board.canReadRoster
        ? ModelsSection(board: widget.board)
        : null;
    final tools = [
      ...ooScopeTools(scope, widget.onRoute, const ['pool']),
      ToolButton(
        icon: Icons.refresh,
        tooltip: 'Refresh account pools',
        onPressed: () => unawaited(_load()),
      ),
    ];
    // Who manages the pools of an Operation may at least make a new one for it.
    final manage = widget.board.demo
        ? const <String>[]
        : widget.board.poolManageOperations;
    OoListPage page(OoAction? action) => OoListPage(
      action: action,
      bar: !empty
          ? null
          : OoListBar<void>(
              route: widget.route,
              onRoute: widget.onRoute,
              searchable: false,
              tools: tools,
            ),
      notes: [
        if (_failed.isNotEmpty && (shown.length > 1 || !empty))
          OoReadFailures(failed: _failed, several: shown.length > 1),
      ],
      body: (context) => scope.unreadable
          ? Center(
              child: Text(
                'Operation ${OperationNames.of('${widget.route['operation_id']}')}\'s account pools '
                'are not visible to this account.',
              ),
            )
          : empty && _error != null
          ? OoEmptyState(
              icon: OoIconName.pools,
              title: _error!,
              body: 'Nothing is shown because it could not be read.',
              action: ('Try again', () => unawaited(_load())),
            )
          : empty && _loading
          ? const Center(child: CircularProgressIndicator())
          : empty
          ? OoEmptyState(
              icon: OoIconName.pools,
              title: switch ((pool, operation)) {
                (null, null) =>
                  'No pool account serves an Operation this account may read.',
                (null, _) => 'No pool account serves this Operation.',
                (_, null) =>
                  'No account pool named $pool in an Operation this account may read.',
                (_, _) =>
                  'No account pool named $pool in Operation ${OperationNames.of('$operation')}.',
              },
              body:
                  'A pool shares logins among Runs. Without one, a Run uses '
                  'the login its Agent is given.',
            )
          : widget.tab == 'logins'
          ? _loginsList(accounts, tools)
          : widget.tab == 'pools'
          ? _poolsList(pools, tools)
          : LayoutBuilder(
              builder: (context, constraints) => Column(
                children: [
                  if (models != null && !phone)
                    ConstrainedBox(
                      constraints: BoxConstraints(
                        maxHeight: constraints.maxHeight.isFinite
                            ? (constraints.maxHeight * 0.45).clamp(
                                80.0,
                                double.infinity,
                              )
                            : double.infinity,
                      ),
                      child: SingleChildScrollView(child: models),
                    ),
                  Expanded(
                    child: OoDataTable<OoGrouped<PoolAccountSummary>>(
                      rows: groupByEntity(
                        accounts,
                        (account) => '${account.pool}/${account.account}',
                      ),
                      rowId: (row) => '${row.row.pool}/${row.row.account}',
                      noun: 'pool accounts',
                      tools: tools,
                      route: widget.route,
                      fieldChoices: [
                        (
                          field: 'pool',
                          values: [
                            for (final (_, account) in _accounts) account.pool,
                          ],
                        ),
                        (
                          field: 'mission_id',
                          values: [
                            for (final (_, account) in _accounts)
                              ...account.active,
                          ],
                        ),
                      ],
                      onRoute: widget.onRoute,
                      defaultSort: ('pool', true),
                      searchText: (row) =>
                          '${row.row.pool} ${row.row.account} ${row.row.handler} '
                          '${row.row.kind} ${row.operations.join(' ')}',
                      facets: [
                        OoFacet(
                          id: 'handler',
                          label: 'Handler',
                          values: (row) => [row.row.handler],
                        ),
                      ],
                      columns: _columns(),
                      brief: _brief,
                      footer: models,
                    ),
                  ),
                ],
              ),
            ),
    );
    if (manage.isEmpty) {
      _openDialog = null;
      return page(null);
    }
    return AccountDialogOpener(
      board: widget.board,
      operation: manage.contains(operation) ? operation : null,
      builder: (context, label, open) {
        _openDialog = open;
        return page((label: label, icon: Icons.add, onPressed: open));
      },
    );
  }

  ItemBrief _brief(BuildContext context, OoGrouped<PoolAccountSummary> row) {
    final account = row.row;
    final state = PoolAccountState.of(account);
    return ItemBrief(
      name: '${account.pool}/${account.account}',
      sign: _accountSign(context, account),
      wrong: switch (state) {
        PoolAccountState.ready => null,
        PoolAccountState.off => account.offLabel,
        PoolAccountState.limited => account.limitedLabel,
        PoolAccountState.needsPerson => account.needsPersonLabel,
      },
      tone: state == PoolAccountState.limited
          ? ItemTone.danger
          : ItemTone.warning,
      rest: [
        if (account.highestUse case final use?) '${(use * 100).round()}% used',
        account.runs,
        if (account.service != account.pool) account.service,
        operationsInShort(row.operations),
      ],
    );
  }

  /// The Operation in which the person may change [row]'s login, when there is one.
  String? _manageIn(OoGrouped<PoolAccountSummary> row) {
    final may = widget.board.poolManageOperations;
    for (final operation in row.operations) {
      if (may.contains(operation)) return operation;
    }
    return null;
  }

  Future<void> _change(
    String operation,
    PoolAccountSummary account,
    PoolLoginChange change,
  ) async {
    final notices = OoNotice.of(context);
    String outcome;
    try {
      outcome = await widget.board.changePoolLogin(
        operation,
        account.pool,
        account.account,
        change,
      );
    } on Object catch (error) {
      outcome = error is StateError
          ? error.message
          : 'The change could not be sent.';
    }
    notices.show(outcome);
    if (mounted) unawaited(_load());
  }

  /// The Operation in which the person may read [row]'s usage: any that shows the account.
  String? _readIn(OoGrouped<PoolAccountSummary> row) {
    final may = widget.board.poolOperations;
    for (final operation in row.operations) {
      if (may.contains(operation)) return operation;
    }
    return null;
  }

  Future<void> _readUsage(String operation, PoolAccountSummary account) async {
    final notices = OoNotice.of(context);
    String outcome;
    try {
      outcome = await widget.board.readPoolUsage(
        operation,
        account.pool,
        account.account,
      );
    } on Object catch (error) {
      outcome = error is StateError
          ? error.message
          : 'The usage could not be read.';
    }
    notices.show(outcome);
    if (mounted) unawaited(_load());
  }

  Future<void> _addStation(String operation, PoolAccountSummary account) async {
    final station = await askName(
      context,
      title: 'Add Station',
      label: 'Station name',
      action: 'Add',
    );
    if (station == null || !mounted) return;
    await _change(operation, account, PoolLoginAddStation(station));
  }

  Future<void> _removeLogin(
    String operation,
    PoolAccountSummary account,
  ) async {
    var signOut = false;
    final confirmed = await showDialog<bool>(
      context: context,
      builder: (context) => StatefulBuilder(
        builder: (context, setState) => AlertDialog(
          title: const Text('Remove login'),
          content: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Text(
                'The login kept for ${account.pool}/${account.account} is '
                'forgotten: no Station keeps it afterwards.',
              ),
              CheckboxListTile(
                contentPadding: EdgeInsets.zero,
                controlAffinity: ListTileControlAffinity.leading,
                value: signOut,
                onChanged: (value) => setState(() => signOut = value ?? false),
                title: const Text('Also sign out at the provider'),
              ),
            ],
          ),
          actions: [
            TextButton(
              onPressed: () => Navigator.of(context).pop(false),
              child: const Text('Cancel'),
            ),
            FilledButton(
              onPressed: () => Navigator.of(context).pop(true),
              child: const Text('Remove login'),
            ),
          ],
        ),
      ),
    );
    if (confirmed != true || !mounted) return;
    await _change(operation, account, PoolLoginForget(signOut: signOut));
  }

  /// The sealed login's state, and what a person may do to it.
  Widget _loginBlock(
    BuildContext context,
    OoGrouped<PoolAccountSummary> row,
    PoolLogin login,
  ) {
    final account = row.row;
    final operation = _manageIn(row);
    final lines = [
      ?login.holderLabel,
      ?login.renewalLabel,
      ?login.expiryLabel,
      login.stationsLabel,
      ...login.requestLabels,
    ];
    return Padding(
      padding: const EdgeInsets.only(top: 6),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Text('Login', style: Theme.of(context).textTheme.labelMedium),
          for (final line in lines) Text(line),
          if (operation != null)
            Wrap(
              spacing: 8,
              runSpacing: 4,
              crossAxisAlignment: WrapCrossAlignment.center,
              children: [
                for (final station in login.stations)
                  InputChip(
                    label: Text(station),
                    deleteButtonTooltipMessage: 'Remove Station $station',
                    onDeleted: () => unawaited(
                      _change(
                        operation,
                        account,
                        PoolLoginRemoveStation(station),
                      ),
                    ),
                  ),
              ],
            ),
        ],
      ),
    );
  }

  /// What a person may do to an account: read its usage, and add a Station to its login or
  /// remove it. One column of a table, and the end of a card.
  Widget _poolActions(BuildContext context, OoGrouped<PoolAccountSummary> row) {
    final account = row.row;
    final read = _readIn(row);
    final manage = _manageIn(row);
    return Wrap(
      spacing: 4,
      runSpacing: 4,
      alignment: WrapAlignment.end,
      crossAxisAlignment: WrapCrossAlignment.center,
      children: [
        if (read != null)
          TextButton(
            onPressed: () => unawaited(_readUsage(read, account)),
            child: const Text('Read usage now'),
          ),
        if (account.login != null && manage != null) ...[
          TextButton(
            onPressed: () => unawaited(_addStation(manage, account)),
            child: const Text('Add Station'),
          ),
          TextButton(
            onPressed: () => unawaited(_removeLogin(manage, account)),
            child: const Text('Remove login'),
          ),
        ],
      ],
    );
  }

  /// Beside an account's name: what is wrong with it, or the key of a login when nothing is.
  Widget _accountSign(BuildContext context, PoolAccountSummary account) {
    final state = PoolAccountState.of(account);
    if (state == PoolAccountState.ready) {
      return const Icon(Icons.vpn_key_outlined, size: 18);
    }
    return Icon(state.icon, size: 18, color: state.color(OoTokens.of(context)));
  }

  List<OoColumn<OoGrouped<PoolAccountSummary>>> _columns() => [
    OoColumn(
      id: 'pool',
      label: 'Pool and account',
      flex: 3,
      sortKey: (row) => '${row.row.pool}/${row.row.account}',
      cell: (context, row) => Row(
        children: [
          _accountSign(context, row.row),
          const SizedBox(width: 6),
          Flexible(
            child: Text(
              '${row.row.pool}/${row.row.account}',
              style: Theme.of(context).textTheme.titleSmall,
              overflow: TextOverflow.ellipsis,
            ),
          ),
        ],
      ),
    ),
    OoColumn(
      id: 'handler',
      label: 'Handler',
      flex: 2,
      sortKey: (row) => row.row.handler,
      cell: (context, row) => Text(row.row.handler),
    ),
    OoColumn(
      id: 'kind',
      label: 'Login kind',
      flex: 2,
      sortKey: (row) => row.row.kind,
      cell: (context, row) => Text(row.row.kind),
    ),
    OoColumn(
      id: 'operations',
      label: 'Operations',
      flex: 2,
      cell: (context, row) => OoOperationBadges(row.operations),
    ),
    OoColumn(
      id: 'use',
      label: 'Use',
      flex: 5,
      cell: (context, row) {
        final account = row.row;
        return Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            if (account.highestUse case final use?)
              LinearProgressIndicator(value: use),
            Text(
              [
                account.runs,
                if (account.windows.isNotEmpty)
                  account.windows.map((window) => window.label).join(', '),
                '${account.tokensToday} tokens today',
                ?account.offLabel,
                ?account.limitedLabel,
              ].join(' · '),
            ),
            if (account.readLabel case final read?) Text(read),
            if (account.usageRead case final asked?) Text(asked.label),
            if (account.needsPersonLabel case final needs?)
              _needsBlock(account, needs),
            if (account.login case final login?)
              _loginBlock(context, row, login),
            for (final (operation, read) in row.reads)
              if (read.active.isNotEmpty)
                OoLinkLine([
                  ('Used by', null),
                  for (final mission in read.active)
                    ('Mission $mission', OoLinkTo.mission(operation, mission)),
                ]),
          ],
        );
      },
    ),
    OoColumn(
      id: 'actions',
      label: 'Actions',
      width: 200,
      actions: true,
      cell: _poolActions,
    ),
  ];
}
