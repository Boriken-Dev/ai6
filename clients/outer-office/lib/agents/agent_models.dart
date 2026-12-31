/// The models an Agent may run on, as one ordered list: how its record holds them, and whether
/// each can run now.
library;

import 'dart:convert';

import 'package:flutter/foundation.dart';

import '../main.dart';
import '../pools/pools_page.dart' show PoolAccountSummary;
import '../roster/reported_providers.dart';
import '../shell/oo_freshness.dart';

/// The members of an Agent's record the list stands for.
const agentModelMembers = [
  'handler',
  'model',
  'models',
  'effort',
  'handler_settings',
  'pool',
  'route',
  'balance',
];

/// What a route takes from the Agent when it leaves it out.
const _shared = ['model', 'effort', 'pool', 'handler_settings'];

/// What one entry may hold and still be stored as the Agent's own fields.
const _flat = {'handler', 'model', 'effort', 'pool', 'handler_settings', 'env'};

/// One model and the way to it: the members a route of the record holds, those the list does
/// not show among them.
@immutable
class AgentEntry {
  const AgentEntry(this.members, {this.fromFlat = false});

  final Map<String, Object?> members;

  /// It is the record's one plain model, so what else belongs to it is still the Agent's.
  final bool fromFlat;

  String? _text(String key) {
    final value = members[key];
    return value is String && value.isNotEmpty ? value : null;
  }

  String? get handler => _text('handler');
  String? get model => _text('model');
  String? get effort => _text('effort');
  String? get pool => _text('pool');

  /// The entry holding [members] instead.
  AgentEntry holding(Map<String, Object?> members) =>
      AgentEntry(members, fromFlat: fromFlat);
}

bool _set(Object? value) => switch (value) {
  null || '' => false,
  Map() => value.isNotEmpty,
  List() => value.isNotEmpty,
  _ => true,
};

/// `members` without what says nothing: an unset value, or a route's default.
Map<String, Object?> _clean(Map<String, Object?> members) => {
  for (final MapEntry(:key, :value) in members.entries)
    if (_set(value) &&
        !(key == 'priority' && value == 0) &&
        !(key == 'trains_on_input' && value == false))
      key: value,
};

Object? _sorted(Object? value) => switch (value) {
  Map() => {
    for (final key in value.keys.cast<String>().toList()..sort())
      key: _sorted(value[key]),
  },
  List() => [for (final item in value) _sorted(item)],
  _ => value,
};

/// Whether a variable says where a harness sends its requests, so belongs to one model.
bool _addresses(String name) {
  final upper = name.toUpperCase();
  return upper.endsWith('_BASE_URL') ||
      upper == 'CLAUDE_CODE_USE_BEDROCK' ||
      upper == 'CLAUDE_CODE_USE_VERTEX';
}

/// An Agent's models in order, and how a Run picks among them (`balance` as stored).
@immutable
class AgentModels {
  const AgentModels(this.entries, this.balance);

  final List<AgentEntry> entries;
  final Object? balance;

  factory AgentModels.of(Map<String, Object?> record) {
    final shared = {
      for (final key in _shared)
        if (_set(record[key])) key: record[key],
    };
    final handler = record['handler'];
    final routes = record['route'];
    final models = record['models'];
    final List<AgentEntry> entries;
    if (routes is List && routes.isNotEmpty) {
      entries = [
        for (final route in routes.whereType<Map<dynamic, dynamic>>())
          AgentEntry({
            ...shared,
            for (final MapEntry(:key, :value) in route.entries)
              if (_set(value)) key as String: value,
          }),
      ];
    } else if (models is List && models.isNotEmpty) {
      entries = [
        for (final model in models)
          AgentEntry({
            if (_set(handler)) 'handler': handler,
            ...shared,
            'model': model,
          }),
      ];
    } else {
      final one = {if (_set(handler)) 'handler': handler, ...shared};
      entries = [if (one.isNotEmpty) AgentEntry(one, fromFlat: true)];
    }
    return AgentModels(entries, record['balance']);
  }

  String get _said => jsonEncode(
    _sorted([
      for (final entry in entries) _clean(entry.members),
      {'balance': balance},
    ]),
  );

  bool sameAs(AgentModels other) => _said == other._said;

  /// Why these cannot be stored, or null.
  String? get problem {
    final one = entries.length == 1
        ? _clean(entries.single.members).keys.every(_flat.contains)
        : entries.isEmpty;
    return !one && entries.any((entry) => entry.handler == null)
        ? 'Choose a service for each model.'
        : null;
  }

  /// [form], the record as the form holds it, with these models. Unchanged from what [stored]
  /// says, its members stay exactly as they were; else one plain entry is the Agent's own
  /// `handler`, `model` and `effort`, and more are its routes.
  Map<String, Object?> write(
    Map<String, Object?> form, {
    required Map<String, Object?> stored,
  }) {
    final record = {...form}
      ..removeWhere((key, _) => agentModelMembers.contains(key));
    final before = AgentModels.of(stored);
    if (sameAs(before)) {
      return {
        ...record,
        for (final key in agentModelMembers)
          if (stored.containsKey(key)) key: stored[key],
      };
    }
    if (balance != null) record['balance'] = balance;
    final list = [for (final entry in entries) _clean(entry.members)];
    if (list case [final one] when one.keys.every(_flat.contains)) {
      final env = one.remove('env');
      record.addAll(one);
      if (env is Map) {
        record['env'] = {...?(record['env'] as Map?), ...env};
      }
    } else if (list.isNotEmpty) {
      final first = entries.indexWhere((entry) => entry.fromFlat);
      final env = record['env'];
      if (list.length > 1 && first >= 0 && env is Map) {
        final moved = {
          for (final MapEntry(:key, :value) in env.entries)
            if (_addresses(key as String)) key: value,
        };
        if (moved.isNotEmpty) {
          list[first]['env'] = {...moved, ...?(list[first]['env'] as Map?)};
          final kept = {
            for (final MapEntry(:key, :value) in env.entries)
              if (!moved.containsKey(key)) key as String: value,
          };
          if (kept.isEmpty) {
            record.remove('env');
          } else {
            record['env'] = kept;
          }
        }
      }
      record['route'] = list;
    }
    return record;
  }
}

/// The list as a form holds it while a person changes it.
class AgentModelsDraft extends ChangeNotifier {
  AgentModelsDraft(Map<String, Object?> stored)
    : _first = AgentModels.of(stored),
      _value = AgentModels.of(stored);

  final AgentModels _first;
  AgentModels _value;

  AgentModels get value => _value;
  bool get changed => !_value.sameAs(_first);

  /// The `balance` the record holds.
  Object? get stored => _first.balance;

  void _entries(void Function(List<AgentEntry> entries) change) {
    final entries = [..._value.entries];
    change(entries);
    _value = AgentModels(entries, _value.balance);
    notifyListeners();
  }

  void add(AgentEntry entry) => _entries((entries) => entries.add(entry));
  void replace(int at, AgentEntry entry) =>
      _entries((entries) => entries[at] = entry);
  void remove(int at) => _entries((entries) => entries.removeAt(at));

  void move(int at, int by) =>
      _entries((entries) => entries.insert(at + by, entries.removeAt(at)));

  /// Chooses `headroom` or `priority`, or puts back what was stored.
  void pick(Object? balance) {
    // The default chosen over a record that says nothing stays unsaid.
    final said = balance == 'headroom' && _first.balance == null
        ? null
        : balance;
    _value = AgentModels(_value.entries, said);
    notifyListeners();
  }
}

/// The services' names as people know them, where no host's report names one.
const _serviceNames = {
  'claude': 'Claude Code',
  'codex': 'Codex',
  'antigravity': 'Antigravity CLI',
  'acp': 'ACP agent',
};

/// How an entry stands now, in words; [ready] where a Run could start on it.
typedef EntryStanding = ({String words, bool ready});

/// What the gateway says of the services: their names, where they are installed, and the
/// accounts of the pools.
@immutable
class AgentRoom {
  const AgentRoom({
    this.installed,
    this.accounts = const [],
    this.namedOnly = const {},
    this.names = const {},
  });

  /// The handlers some Station has; null while no Station has reported one.
  final Set<String>? installed;
  final List<PoolAccountSummary> accounts;

  /// The pools only an entry that names them draws from.
  final Set<String> namedOnly;
  final Map<String, String> names;

  String service(String? handler) {
    if (handler == null) return 'No service chosen';
    // A report that gives the ID as the name names the service no better.
    final named = names[handler];
    return named != null && named != handler
        ? named
        : _serviceNames[handler] ?? handler;
  }

  /// The accounts an entry of [handler] may draw on: its pool's, or those of the service's
  /// pools. A `route-…` pool is one route's own.
  List<PoolAccountSummary> drawnOn(String? handler, String? pool) => [
    for (final account in accounts)
      if (pool != null
          ? account.pool == pool
          : account.handler == handler &&
                !namedOnly.contains(account.pool) &&
                !account.pool.startsWith('route-'))
        account,
  ];

  /// Null where the gateway says nothing that tells.
  EntryStanding? standing(String? handler, String? model, String? pool) {
    if (handler != null && !(installed?.contains(handler) ?? true)) {
      return (words: 'Not installed on any Station', ready: false);
    }
    final drawn = drawnOn(handler, pool);
    if (drawn.isEmpty) return null;
    final now = ooClock().millisecondsSinceEpoch / 1000;
    var signIn = 0;
    var usedUp = false;
    double? back;
    for (final account in drawn) {
      if (account.needsPerson != null) {
        signIn++;
        continue;
      }
      final full = [
        for (final window in account.windows)
          if ((window.usedPermille ?? 0) >= 1000 &&
              (window.resetsAt == null || window.resetsAt! > now) &&
              (window.models.isEmpty ||
                  model == null ||
                  window.models.contains(model)))
            window,
      ];
      if (account.isLimited || full.isNotEmpty) {
        usedUp = true;
        // It is back once the last of what stops it has lifted.
        final times = [
          if (account.isLimited) account.limitedUntil,
          for (final window in full) window.resetsAt,
        ];
        if (!times.contains(null)) {
          final until = times.cast<double>().reduce((a, b) => a > b ? a : b);
          if (back == null || until < back) back = until;
        }
        continue;
      }
      final cap = account.maxConcurrent;
      if (cap == null || account.active.length + account.otherRuns < cap) {
        return (words: 'Has room', ready: true);
      }
    }
    if (signIn == drawn.length) {
      return (words: 'Needs a sign-in', ready: false);
    }
    if (usedUp) {
      return (
        words: back == null
            ? 'Used up'
            : 'Used up, back ${ooDayTime(back, now: ooClock())}',
        ready: false,
      );
    }
    return (words: 'Every account is busy', ready: false);
  }
}

/// Reads what [AgentRoom] says; what a person may not read is left out. Moneypenny belongs to
/// no Operation, so hers ([assistant]) are the accounts no Operation draws from.
Future<AgentRoom> loadAgentRoom(
  MissionBoard board, {
  required bool assistant,
  ProvidersReport? providers,
  List<PoolAccountSummary>? accounts,
}) async {
  Future<T?> read<T>(Future<T> Function() load) async {
    try {
      return await load();
    } on Object {
      return null;
    }
  }

  final report = providers ?? await read(board.loadProviders);
  final listed = accounts != null
      ? [accounts]
      : assistant
      ? [await read(board.loadAssistantPools)]
      : await Future.wait([
          for (final operation in board.agentOperations)
            read(() => board.loadPools(operation)),
        ]);
  final found = <(String, String), PoolAccountSummary>{
    for (final pool in listed)
      for (final account in pool ?? const <PoolAccountSummary>[])
        (account.pool, account.account): account,
  };
  final pools = board.canReadRecords('pools')
      ? await read(() => board.loadRoster('pools'))
      : null;
  final installed = {
    for (final station in board.stationBoard.stations) ...station.handlers,
  };
  return AgentRoom(
    installed: installed.isEmpty ? null : installed,
    accounts: found.values.toList(),
    namedOnly: {
      for (final record in pools?.records ?? const [])
        if (record.definition['named_only'] == true) record.key,
    },
    names: {
      for (final provider
          in report?.serving('ai6_agent_handler') ?? const <ReportedProvider>[])
        provider.id: provider.name,
    },
  );
}
