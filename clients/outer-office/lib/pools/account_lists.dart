part of 'pools_page.dart';

/// One account of a pool, as the Logins and Pools lists know it.
typedef _Login = OoGrouped<PoolAccountSummary>;

/// One pool: its record, while the person may read it, and the accounts read of it.
class _Pool {
  const _Pool(this.name, this.record, this.accounts);

  final String name;
  final RosterRecord? record;
  final List<_Login> accounts;

  /// The accounts its record names, else the ones read.
  int get logins => switch (record?.definition['account']) {
    final Map<String, dynamic> accounts => accounts.length,
    _ => accounts.length,
  };

  List<String> get serviceIds => {
    for (final row in accounts) row.row.service,
    if (accounts.isEmpty) ?record?.definition['handler'] as String?,
  }.toList()..sort();

  /// Who may use it, in words.
  String get openTo {
    final record = this.record;
    if (record == null) {
      return {
        for (final row in accounts)
          for (final operation in row.operations) OperationNames.of(operation),
      }.join(', ');
    }
    final named =
        (record.definition['operations'] as List<dynamic>?)?.cast<String>() ??
        const [];
    if (named.isEmpty) return 'Every Operation';
    return [
      for (final operation in named) OperationNames.of(operation),
      if (record.definition['outside_operations'] == true)
        'M and Stations\' charges',
    ].join(', ');
  }
}

/// Where a login stands, in a few words.
String _stateWords(PoolAccountSummary account) {
  if (account.needsPerson != null) return 'Needs you to sign in';
  if (account.off) return 'Off';
  if (account.limitedUntil case final until? when account.isLimited) {
    return 'Limited, back ${ooRelativeTime(until)}';
  }
  return account.active.isNotEmpty || account.otherRuns > 0
      ? 'In use'
      : 'Ready';
}

/// What is left of the fullest window of its allowance.
String? _leftWords(PoolAccountSummary account) => switch (account.highestUse) {
  final use? => '${((1 - use).clamp(0, 1) * 100).round()}% left',
  null => null,
};

/// When it was last checked and how that went.
String? _checkedWords(PoolAccountSummary account) {
  if (account.usageRead case final read?) {
    final at = read.answeredAt;
    if (at == null) return 'Checking…';
    final failed = read.result?.startsWith('not read') ?? false;
    return '${failed ? 'Check failed' : 'Checked'} ${ooRelativeTime(at)}';
  }
  final observed = [for (final window in account.windows) ?window.observedAt];
  if (observed.isEmpty) return null;
  final newest = observed.reduce((a, b) => a > b ? a : b);
  return newest > 0 ? 'Checked ${ooRelativeTime(newest)}' : null;
}

/// The Logins and Pools tabs: their rows and what a person does to them.
extension _AccountLists on _AccountPoolsPageState {
  String _serviceName(String id) => _offers.serviceFor(null, id)?.title ?? id;

  bool get _editsRecords =>
      !widget.board.demo && widget.board.canManageRecords('pools');

  Widget _loginsList(
    List<(String, PoolAccountSummary)> accounts,
    List<Widget> tools,
  ) => OoDataTable<_Login>(
    rows: groupByEntity(
      accounts,
      (account) => '${account.pool}/${account.account}',
    ),
    rowId: (row) => '${row.row.pool}/${row.row.account}',
    noun: 'logins',
    tools: tools,
    route: widget.route,
    onRoute: widget.onRoute,
    defaultSort: ('login', true),
    beside: [_offers],
    searchText: (row) =>
        '${row.row.account} ${_serviceName(row.row.service)} '
        '${row.row.pool} ${_stateWords(row.row)}',
    fieldChoices: [
      (
        field: 'pool',
        values: [for (final (_, account) in _accounts) account.pool],
      ),
    ],
    facets: [
      OoFacet(
        id: 'handler',
        label: 'Service',
        values: (row) => [row.row.service],
        valueLabel: _serviceName,
      ),
    ],
    columns: _loginColumns(),
    brief: _loginBrief,
  );

  ItemBrief _loginBrief(BuildContext context, _Login row) {
    final account = row.row;
    final state = PoolAccountState.of(account);
    return ItemBrief(
      name: account.account,
      sign: _accountSign(context, account),
      wrong: state == PoolAccountState.ready ? null : _stateWords(account),
      tone: state == PoolAccountState.limited
          ? ItemTone.danger
          : ItemTone.warning,
      rest: [
        if (state == PoolAccountState.ready) _stateWords(account),
        _serviceName(account.service),
        account.pool,
        ?_leftWords(account),
        ?_checkedWords(account),
      ],
    );
  }

  /// A login's state; for one that needs a person, why, when it ends and what helps.
  Widget _stateCell(BuildContext context, _Login row) {
    final account = row.row;
    final needs = account.needsPerson;
    final waiting = account.login?.requestLabels ?? const <String>[];
    if (needs == null && waiting.isEmpty) return Text(_stateWords(account));
    final again = needs == null ? null : _signInAgain(account);
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      spacing: 4,
      children: [
        Text(_stateWords(account)),
        if (needs != null) ...[
          OoInline(needs),
          if (account.login?.expiryLabel case final ends?) Text(ends),
          if (again != null)
            again
          else if (account.login?.needsPersonRun case final run?) ...[
            Text(run),
            CommandLine(account.login!.needsPersonCommand!, style: ooCode),
          ],
        ],
        for (final line in waiting) Text(line),
      ],
    );
  }

  List<OoColumn<_Login>> _loginColumns() => [
    OoColumn(
      id: 'login',
      label: 'Login',
      flex: 3,
      sortKey: (row) => '${row.row.account}/${row.row.pool}',
      cell: (context, row) => Row(
        children: [
          _accountSign(context, row.row),
          const SizedBox(width: 6),
          Flexible(
            child: Text(
              row.row.account,
              style: Theme.of(context).textTheme.titleSmall,
              overflow: TextOverflow.ellipsis,
            ),
          ),
        ],
      ),
    ),
    OoColumn(
      id: 'service',
      label: 'Service',
      flex: 2,
      sortKey: (row) => _serviceName(row.row.service),
      cell: (context, row) => Text(_serviceName(row.row.service)),
    ),
    OoColumn(
      id: 'pool',
      label: 'Pool',
      flex: 2,
      sortKey: (row) => '${row.row.pool}/${row.row.account}',
      cell: (context, row) => Text(row.row.pool),
    ),
    OoColumn(
      id: 'state',
      label: 'State',
      flex: 4,
      sortKey: (row) => _stateWords(row.row),
      cell: _stateCell,
    ),
    OoColumn(
      id: 'left',
      label: 'Left',
      flex: 2,
      sortKey: (row) => row.row.highestUse,
      cell: (context, row) => switch (_leftWords(row.row)) {
        final left? => Text(left),
        null => null,
      },
    ),
    OoColumn(
      id: 'checked',
      label: 'Checked',
      flex: 2,
      sortKey: (row) => row.row.usageRead?.answeredAt,
      cell: (context, row) => switch (_checkedWords(row.row)) {
        final checked? => Text(checked),
        null => null,
      },
    ),
    OoColumn(
      id: 'actions',
      label: 'Actions',
      width: 64,
      actions: true,
      cell: _loginMenu,
    ),
  ];

  Widget? _loginMenu(BuildContext context, _Login row) {
    final account = row.row;
    final name = '${account.pool}/${account.account}';
    final read = _readIn(row);
    final manage = account.login == null ? null : _manageIn(row);
    final edits = _editsRecords;
    if (read == null && manage == null && !edits && _again(account) == null) {
      return null;
    }
    return ToolMenu(
      key: ValueKey('login-menu-$name'),
      icon: Icons.more_vert,
      tooltip: 'Actions for $name',
      items: () => [
        if (edits || manage != null)
          ShellMenuItem(
            label: 'Edit',
            onPressed: () => unawaited(_editLogin(row)),
          ),
        if (edits)
          ShellMenuItem(
            label: 'Rename',
            onPressed: () => unawaited(_renameLogin(account)),
          ),
        if (edits)
          ShellMenuItem(
            label: account.off ? 'Turn on' : 'Turn off',
            onPressed: () => unawaited(_switchLogin(account)),
          ),
        ShellMenuItem(
          label: 'Sign in again',
          onPressed: () => _openAgain(account),
        ),
        if (edits)
          ShellMenuItem(
            label: 'Move to another pool',
            onPressed: () => unawaited(_moveLogin(account)),
          ),
        if (read != null)
          ShellMenuItem(
            label: 'Read usage now',
            onPressed: () => unawaited(_readUsage(read, account)),
          ),
        if (edits || manage != null)
          ShellMenuItem(
            label: 'Remove',
            onPressed: () => unawaited(_removeAccount(row)),
          ),
      ],
    );
  }

  /// The record of the pool [name], read now; null where the gateway has none or refuses.
  Future<RosterRecord?> _poolRecord(String name) async {
    final records = await widget.board.loadRoster('pools');
    return records.records.where((each) => each.key == name).firstOrNull;
  }

  /// Runs a change of records, saying its outcome, and reads the page again.
  Future<void> _records(Future<String> Function() change) async {
    final notices = OoNotice.of(context);
    String outcome;
    try {
      outcome = await change();
    } on RosterRefused catch (refused) {
      outcome = refused.reason;
    } on RosterChanged {
      outcome = 'It changed meanwhile: try again.';
    } on RosterHeld {
      outcome =
          'The policy holds this change: make it on the Configuration tab.';
    } on Object catch (error) {
      outcome = error is StateError
          ? error.message
          : 'The change could not be sent.';
    }
    notices.show(outcome);
    if (mounted) unawaited(_load());
  }

  /// Opens the sign-in dialog for [account], or says why it cannot.
  void _openAgain(PoolAccountSummary account) {
    final again = _again(account);
    final open = _openDialog;
    if (again != null && open != null) {
      open(again);
      return;
    }
    OoNotice.of(context).show(
      _whyNotAgain(account) ??
          'Signing it in again takes the right to manage accounts.',
    );
  }

  Future<void> _editLogin(_Login row) async {
    final account = row.row;
    final manage = account.login == null ? null : _manageIn(row);
    var signIn = false;
    final edited = await showDialog<AccountSettings>(
      context: context,
      builder: (context) => AccountEditDialog(
        name: '${account.pool}/${account.account}',
        record: _editsRecords,
        maxConcurrent: account.maxConcurrent,
        priority: account.priority,
        stations: manage == null ? null : account.login!.stations,
        notes: account.notices,
        whyNotAgain: _whyNotAgain(account),
        onSignIn: () => signIn = true,
      ),
    );
    if (signIn && mounted) {
      _openAgain(account);
      return;
    }
    if (edited == null || !mounted) return;
    if (manage != null) {
      for (final station in edited.add) {
        if (!mounted) return;
        await _change(manage, account, PoolLoginAddStation(station));
      }
      for (final station in edited.remove) {
        if (!mounted) return;
        await _change(manage, account, PoolLoginRemoveStation(station));
      }
    }
    if (!mounted ||
        !_editsRecords ||
        (edited.maxConcurrent == account.maxConcurrent &&
            edited.priority == account.priority)) {
      return;
    }
    await _records(() async {
      final record = await _poolRecord(account.pool);
      final accounts = record?.definition['account'];
      final entry = accounts is Map<String, dynamic>
          ? accounts[account.account]
          : null;
      if (record == null || entry is! Map<String, dynamic>) {
        return 'Its pool\'s record does not hold it.';
      }
      final changed = {...entry}
        ..remove('max_concurrent')
        ..remove('priority');
      await widget.board.saveRosterRecord('pools', account.pool, {
        ...record.definition,
        'account': {
          ...accounts! as Map<String, dynamic>,
          account.account: {
            ...changed,
            'max_concurrent': ?edited.maxConcurrent,
            if (edited.priority != 0) 'priority': edited.priority,
          },
        },
      }, revision: record.revision);
      return 'Saved.';
    });
  }

  /// Turned off it takes no new Run; Runs that use it go on, and its login is kept.
  Future<void> _switchLogin(PoolAccountSummary account) => _records(() async {
    final record = await _poolRecord(account.pool);
    final accounts = record?.definition['account'];
    final entry = accounts is Map<String, dynamic>
        ? accounts[account.account]
        : null;
    if (record == null || entry is! Map<String, dynamic>) {
      return 'Its pool\'s record does not hold it.';
    }
    await widget.board.saveRosterRecord('pools', account.pool, {
      ...record.definition,
      'account': {
        ...accounts! as Map<String, dynamic>,
        account.account: {
          for (final MapEntry(:key, :value) in entry.entries)
            if (key != 'off') key: value,
          if (!account.off) 'off': true,
        },
      },
    }, revision: record.revision);
    return account.off ? 'Turned on.' : 'Turned off: it takes no new Run.';
  });

  Future<void> _renameLogin(PoolAccountSummary account) async {
    final to = await askName(
      context,
      title: 'Rename ${account.pool}/${account.account}',
      label: 'Name',
      initial: account.account,
    );
    if (to == null || !mounted) return;
    await _records(
      () => widget.board.renamePool(
        account.pool,
        account: account.account,
        to: to,
      ),
    );
  }

  /// The other pools an account of [pool] may go to: the ones of the same handler.
  Future<List<String>> _poolsBeside(String pool) async {
    if (widget.board.canReadRecords('pools')) {
      final records = (await widget.board.loadRoster('pools')).records;
      final handler = records
          .where((each) => each.key == pool)
          .firstOrNull
          ?.definition['handler'];
      return [
        for (final each in records)
          if (each.key != pool &&
              (handler == null || each.definition['handler'] == handler))
            each.key,
      ];
    }
    final handler = _offers.pool(pool)?.handler;
    return [
      for (final each in _offers.pools)
        if (each.id != pool && each.handler == handler) each.id,
    ];
  }

  Future<void> _moveLogin(PoolAccountSummary account) async {
    final notices = OoNotice.of(context);
    final List<String> pools;
    try {
      pools = await _poolsBeside(account.pool);
    } on Object {
      notices.show('The pools could not be read.');
      return;
    }
    if (!mounted) return;
    if (pools.isEmpty) {
      notices.show('No other pool is for ${_serviceName(account.handler)}.');
      return;
    }
    final to = await choosePool(context, pools);
    if (to == null || !mounted) return;
    await _records(
      () => widget.board.renamePool(
        account.pool,
        account: account.account,
        toPool: to,
      ),
    );
  }

  Future<void> _removeAccount(_Login row) async {
    final account = row.row;
    final manage = account.login == null ? null : _manageIn(row);
    final used = [
      for (final (_, read) in row.reads)
        for (final mission in read.active) 'Mission $mission',
      if (account.otherRuns > 0)
        account.otherRuns == 1
            ? '1 Run of another Operation'
            : '${account.otherRuns} Runs of other Operations',
    ];
    final signOut = await askRemoveAccount(
      context,
      name: '${account.pool}/${account.account}',
      login: manage != null,
      used: used,
    );
    if (signOut == null || !mounted) return;
    if (signOut) {
      await _change(manage!, account, const PoolLoginForget(signOut: true));
      return;
    }
    if (!_editsRecords) {
      await _change(manage!, account, const PoolLoginForget());
      return;
    }
    await _records(() async {
      final record = await _poolRecord(account.pool);
      final accounts = record?.definition['account'];
      final last =
          accounts is Map<String, dynamic> &&
          accounts.length == 1 &&
          accounts.containsKey(account.account);
      // A pool keeps at least one account, so its last one takes it along; the gateway forgets
      // the logins of a pool it removes.
      if (last) {
        await widget.board.deleteRosterRecord(
          'pools',
          account.pool,
          revision: record!.revision,
        );
        return 'Removed.';
      }
      if (manage != null) {
        await widget.board.changePoolLogin(
          manage,
          account.pool,
          account.account,
          const PoolLoginForget(),
        );
      }
      if (record == null ||
          accounts is! Map<String, dynamic> ||
          !accounts.containsKey(account.account)) {
        return 'Its login is forgotten.';
      }
      await widget.board.saveRosterRecord('pools', account.pool, {
        ...record.definition,
        'account': {...accounts}..remove(account.account),
      }, revision: record.revision);
      return 'Removed.';
    });
  }

  List<_Pool> _pools(List<(String, PoolAccountSummary)> accounts) {
    final logins = groupByEntity(
      accounts,
      (account) => '${account.pool}/${account.account}',
    );
    final wanted = widget.route['pool'];
    final operation = _scope.operation;
    final records = {
      for (final record in _poolRecords)
        // Under one Operation, the pools it may draw from.
        if (operation == null ||
            switch (record.definition['operations']) {
              final List<dynamic> named =>
                named.isEmpty || named.contains(operation),
              _ => true,
            })
          record.key: record,
    };
    final names = {
      ...records.keys,
      for (final row in logins) row.row.pool,
    }.toList()..sort();
    return [
      for (final name in names)
        if (wanted == null || name == wanted)
          _Pool(name, records[name], [
            for (final row in logins)
              if (row.row.pool == name) row,
          ]),
    ];
  }

  Widget _poolsList(List<_Pool> pools, List<Widget> tools) =>
      OoDataTable<_Pool>(
        rows: pools,
        rowId: (pool) => pool.name,
        noun: 'pools',
        tools: tools,
        route: widget.route,
        onRoute: widget.onRoute,
        defaultSort: ('pool', true),
        beside: [_offers],
        searchText: (pool) =>
            '${pool.name} ${pool.serviceIds.map(_serviceName).join(' ')} '
            '${pool.openTo}',
        columns: _poolColumns(),
        brief: (context, pool) => ItemBrief(
          name: pool.name,
          sign: const Icon(Icons.group_work_outlined, size: 18),
          rest: [
            pool.serviceIds.map(_serviceName).join(', '),
            _loginCount(pool),
            pool.openTo,
          ],
        ),
      );

  String _loginCount(_Pool pool) =>
      pool.logins == 1 ? '1 login' : '${pool.logins} logins';

  List<OoColumn<_Pool>> _poolColumns() => [
    OoColumn(
      id: 'pool',
      label: 'Pool',
      flex: 3,
      sortKey: (pool) => pool.name,
      cell: (context, pool) =>
          Text(pool.name, style: Theme.of(context).textTheme.titleSmall),
    ),
    OoColumn(
      id: 'service',
      label: 'Service',
      flex: 2,
      sortKey: (pool) => pool.serviceIds.map(_serviceName).join(', '),
      cell: (context, pool) =>
          Text(pool.serviceIds.map(_serviceName).join(', ')),
    ),
    OoColumn(
      id: 'logins',
      label: 'Logins',
      flex: 1,
      sortKey: (pool) => pool.logins,
      cell: (context, pool) => Text(_loginCount(pool)),
    ),
    OoColumn(
      id: 'operations',
      label: 'Operations',
      flex: 3,
      cell: (context, pool) => Text(pool.openTo),
    ),
    OoColumn(
      id: 'actions',
      label: 'Actions',
      width: 64,
      actions: true,
      cell: _poolMenu,
    ),
  ];

  Widget? _poolMenu(BuildContext context, _Pool pool) {
    if (!_editsRecords) return null;
    final record = pool.record;
    return ToolMenu(
      key: ValueKey('pool-menu-${pool.name}'),
      icon: Icons.more_vert,
      tooltip: 'Actions for pool ${pool.name}',
      items: () => [
        if (record != null)
          ShellMenuItem(
            label: 'Edit',
            onPressed: () => unawaited(_editPool(record)),
          ),
        ShellMenuItem(
          label: 'Rename',
          onPressed: () => unawaited(_renamePool(pool.name)),
        ),
        if (record != null)
          ShellMenuItem(
            label: 'Remove',
            onPressed: () => unawaited(_removePool(pool)),
          ),
      ],
    );
  }

  Future<void> _editPool(RosterRecord record) async {
    final notices = OoNotice.of(context);
    final Map<String, Object?> schema;
    try {
      schema = (await widget.board.loadRecordForm('pools')).schema;
    } on Object {
      notices.show('The pool\'s form could not be read.');
      return;
    }
    if (!mounted) return;
    final edited = await showDialog<Map<String, dynamic>>(
      context: context,
      builder: (context) => PoolEditDialog(
        name: record.key,
        definition: record.definition,
        schema: schema,
        operations: widget.board.poolOperations,
      ),
    );
    if (edited == null || !mounted) return;
    await _records(() async {
      await widget.board.saveRosterRecord(
        'pools',
        record.key,
        edited,
        revision: record.revision,
      );
      return 'Saved.';
    });
  }

  Future<void> _renamePool(String pool) async {
    final to = await askName(
      context,
      title: 'Rename pool $pool',
      label: 'Name',
      initial: pool,
    );
    if (to == null || !mounted) return;
    await _records(() => widget.board.renamePool(pool, to: to));
  }

  Future<void> _removePool(_Pool pool) async {
    if (!await askRemovePool(context, pool.name, pool.logins) || !mounted) {
      return;
    }
    await _records(() async {
      await widget.board.deleteRosterRecord(
        'pools',
        pool.name,
        revision: pool.record!.revision,
      );
      return 'Removed.';
    });
  }
}
