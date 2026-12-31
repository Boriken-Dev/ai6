import 'package:coqui_acp_chat_ui/accounts.dart';
import 'package:flutter/services.dart' show FilteringTextInputFormatter;
import 'package:material_ui/material_ui.dart';

import '../assistant/chat_look.dart';
import '../main.dart' show MissionBoard;
import '../shell/operation_names.dart';
import '../theme/oo_tokens.dart';
import '../widgets/oo_inline.dart' show withoutBackticks;
import 'account_sign_ins.dart';
import 'account_words.dart';
import 'sign_in_messages.dart';

/// The account a person signs in to again.
typedef AgainAccount = ({String service, String pool, String account});

/// The shared account dialog for a page whose button is not its own, such as caney's `PageAction`:
/// [builder] gets the button's words and what a press does.
class AccountDialogOpener extends StatelessWidget {
  const AccountDialogOpener({
    required this.board,
    required this.builder,
    this.operation,
    super.key,
  });

  final MissionBoard board;
  final String? operation;

  /// [open] adds an account, or signs in [again] to one.
  final Widget Function(
    BuildContext context,
    String label,
    void Function([AgainAccount? again]) open,
  )
  builder;

  @override
  Widget build(BuildContext context) {
    final words = AccountPageWords.of(context);
    return OoChatTheme(
      look: ooChatLook(OoTokens.of(context)),
      child: Builder(
        builder: (context) => builder(
          context,
          words.add,
          ([again]) => AccountDialogButton(
            board: board,
            operation: operation,
            again: again,
          )._open(context, words),
        ),
      ),
    );
  }
}

/// A button that opens the shared account dialog: to add an account, started from [operation] where
/// the page shows one, or to sign in [again] to one.
class AccountDialogButton extends StatelessWidget {
  const AccountDialogButton({
    required this.board,
    this.operation,
    this.again,
    super.key,
  });

  final MissionBoard board;
  final String? operation;
  final AgainAccount? again;

  @override
  Widget build(BuildContext context) {
    final words = AccountPageWords.of(context);
    // The dialog takes the look of where it was opened, so the button stands in the chat's.
    return OoChatTheme(
      look: ooChatLook(OoTokens.of(context)),
      child: Builder(
        builder: (context) => FilledButton.icon(
          onPressed: () => _open(context, words),
          icon: Icon(again == null ? Icons.add : Icons.login, size: 18),
          label: Text(again == null ? words.add : words.again),
        ),
      ),
    );
  }

  Future<void> _open(BuildContext context, AccountPageWords words) {
    final again = this.again;
    final choices = AccountChoices(operation: operation);
    return showAccountDialog(
      context,
      host: AccountSignInHost(
        board.accountSignIns..words = words,
        choices,
        words,
        again: again,
      ),
      away: true,
      again: again == null
          ? null
          : AccountAgain(
              provider: again.service,
              name: again.account,
              key: accountKey(again.pool, again.account),
            ),
      options: AccountOptions(
        words: words.dialog,
        suggestName: (provider) {
          choices.service = provider.id;
          return provider.id;
        },
        taken: choices.taken,
        more: again != null
            ? null
            : (context, draft) =>
                  AccountMore(choices: choices, draft: draft, words: words),
      ),
    );
  }
}

/// What the person has chosen under "More" for a new account. What they leave alone is not sent,
/// so the gateway's defaults hold.
class AccountChoices extends ChangeNotifier {
  AccountChoices({this.operation});

  /// The Operation the sign-in is started from, one whose pools the person manages.
  final String? operation;

  AccountOffers offers = AccountOffers.none;

  /// The service chosen now, by ID.
  String service = '';

  String? _pool;
  bool _newPool = false;
  String _newPoolName = '';
  Set<String>? _operations;
  bool _everyOperation = false;
  bool _outside = false;
  Set<String>? _stations;
  String _runs = '';

  void _set(VoidCallback change) {
    change();
    notifyListeners();
  }

  /// The pools the person may add an account of the service to.
  List<OfferedPool> get pools {
    final handlers = offers.service(service)?.handlers ?? const [];
    return [
      for (final pool in offers.pools)
        if (pool.mayAdd && handlers.contains(pool.handler)) pool,
    ];
  }

  /// The pool chosen by name; null for the automatic one and for a new one.
  OfferedPool? get pool =>
      pools.where((each) => !_newPool && each.id == _pool).firstOrNull;
  bool get newPool => _newPool;

  void choosePool(String? id) => _set(() {
    _pool = id;
    _newPool = false;
  });

  void chooseNewPool() => _set(() => _newPool = true);
  void nameNewPool(String name) => _set(() => _newPoolName = name.trim());

  /// The Operations a new pool is open to.
  Set<String> get operations => _everyOperation
      ? const {}
      : _operations ??
            {
              ...(operation == null ? offers.operations : [operation!]),
            };
  bool get everyOperation => _everyOperation;

  void toggleOperation(String id) => _set(() {
    final now = operations;
    _everyOperation = false;
    _operations = now.contains(id) ? ({...now}..remove(id)) : {...now, id};
  });

  void openToEveryOperation(bool every) => _set(() => _everyOperation = every);

  /// Whether a new pool that names Operations also serves what is in none.
  bool get outside => !_everyOperation && _outside;

  void serveOutside(bool outside) => _set(() => _outside = outside);

  /// The Stations that may hold the login; null for every one, later ones too.
  Set<String>? get stations => _stations;

  void toggleStation(String id) => _set(() {
    final now = _stations ?? const {};
    final next = now.contains(id) ? ({...now}..remove(id)) : {...now, id};
    _stations = next.isEmpty ? null : next;
  });

  void everyStation() => _set(() => _stations = null);

  void limitRuns(String text) => _set(() => _runs = text.trim());

  /// The pool there is that the gateway would choose: the service's own, while it is open to just
  /// what is wanted. The gateway decides; this says which names are free, and what to show.
  OfferedPool? get automatic {
    final wanted = operations;
    return pools
        .where(
          (each) =>
              each.id == service &&
              (_everyOperation
                  ? each.operations.isEmpty
                  : each.operations.length == wanted.length &&
                        wanted.containsAll(each.operations) &&
                        each.outsideOperations == outside),
        )
        .firstOrNull;
  }

  OfferedPool? get _into => _newPool ? null : pool ?? automatic;

  /// Whether the pool the account goes to has one called [name].
  bool taken(String name) => _into?.accounts.contains(name) ?? false;

  /// What of the choices cannot be sent, for an account called [name].
  String? problem(String name, AccountPageWords words) {
    if (taken(name)) return words.taken(_into!.id, name);
    if (_newPool) {
      if (_newPoolName.isEmpty) return words.newPoolMissing;
      if (offers.pool(_newPoolName) != null) {
        return words.poolThere(_newPoolName);
      }
    }
    if (pool == null && !_everyOperation && operations.isEmpty) {
      return words.noOperation;
    }
    if (_runs.isNotEmpty && (int.tryParse(_runs) ?? 0) < 1) {
      return words.runsWrong;
    }
    return null;
  }

  /// The pool to ask for by name; null leaves it to the gateway.
  String? get askedPool => _newPool ? _newPoolName : pool?.id;

  /// The mark of an account called [name], as far as it is known before the gateway answers.
  String keyOf(String name) =>
      accountKey(askedPool ?? automatic?.id ?? service, name);

  /// The fields of a `SignInStart` these choices set, for [method].
  Map<String, Object?> asked(OfferedMethod method) {
    final stations = method.keepsSecret ? null : _stations;
    return {
      'pool': ?askedPool,
      'operation': ?operation,
      if (pool == null && _everyOperation)
        'operations': const ['*']
      else if (pool == null && _operations != null)
        'operations': _operations!.toList()..sort(),
      if (pool == null && outside) 'outside_operations': true,
      if (stations != null) ...{
        'stations': stations.toList()..sort(),
        // Made at a server that may keep it, where one of them can.
        'station': ?method.stations.where(stations.contains).firstOrNull,
      },
      if (_runs.isNotEmpty) 'runs': int.parse(_runs),
    };
  }
}

/// A sign-in that cannot be started as it was chosen, in words for the person.
class AccountChoiceRefused implements Exception {
  const AccountChoiceRefused(this.message);
  final String message;

  @override
  String toString() => message;
}

/// What one account dialog asks of Outer Office: the offers of the person's gateway, and
/// [AccountSignIns] for the sign-ins.
class AccountSignInHost implements SignInHost {
  AccountSignInHost(this._signIns, this._choices, this._words, {this.again});

  final AccountSignIns _signIns;
  final AccountChoices _choices;
  final AccountPageWords _words;
  final AgainAccount? again;

  @override
  bool get keepsSignIns => true;

  String _why(String reason) =>
      reason.isEmpty ? _words.nowhere : withoutBackticks(reason);

  /// Why [method] cannot be used, by a server's word or for want of the person's right.
  String? _whyNot(OfferedService service, OfferedMethod method) {
    if (service.whyNot(method) case final why?) return _why(why);
    // Signing in again, how the account is kept is its own record's to say, and the gateway judges it.
    return again == null &&
            method.keepsSecret &&
            !_choices.offers.mayKeepSecrets
        ? _words.noKeys
        : null;
  }

  String? _whyNone(OfferedService service) {
    if (service.whyNone case final why?) return _why(why);
    final whys = [for (final each in service.methods) _whyNot(service, each)];
    return whys.contains(null) ? null : whys.firstOrNull;
  }

  @override
  Future<List<AccountProviderInfo>> providers() async {
    _choices.offers = await _signIns.read();
    final all = [
      for (final service in _choices.offers.services)
        AccountProviderInfo(
          id: service.id,
          title: service.title.isEmpty ? service.id : service.title,
          description: service.description,
          unavailable: _whyNone(service),
        ),
    ];
    return [
      for (final each in all)
        if (each.unavailable == null) each,
      for (final each in all)
        if (each.unavailable != null) each,
    ];
  }

  @override
  Future<AccountCatalog> catalog(String provider) async {
    final service = _choices.offers.service(provider);
    return AccountCatalog(
      provider: provider,
      logins: [
        if (service != null)
          for (final method in service.methods)
            LoginMethodInfo(
              id: method.id,
              title: method.title.isEmpty ? method.id : method.title,
              description: method.description,
              produces: '',
              inputs: method.inputs,
              steps: method.steps,
              // What needs somebody at the server itself is offered as unavailable, with why.
              remote: true,
              unavailable: _whyNot(service, method),
            ),
      ],
    );
  }

  @override
  Future<List<SignIn>> underWay() async => _signIns.underWay(_choices.offers);

  @override
  SignIn begin({
    required String provider,
    required String name,
    String? method,
    Map<String, Object?> inputs = const {},
    bool again = false,
    String? key,
  }) {
    final offered = _choices.offers.service(provider)?.method(method);
    if (offered == null) throw AccountChoiceRefused(_words.nowhere);
    final into = this.again;
    if (!again) {
      _choices.service = provider;
      if (_choices.problem(name, _words) case final problem?) {
        throw AccountChoiceRefused(problem);
      }
    }
    return _signIns.start(
      provider: provider,
      name: name,
      method: method,
      again: again,
      key: key ?? _choices.keyOf(name),
      pool: into?.pool ?? _choices.askedPool,
      ask: {
        'service': provider,
        'method': offered.id,
        'inputs': inputs,
        'account': name,
        if (into != null) ...{
          'pool': into.pool,
          'again': true,
        } else
          ..._choices.asked(offered),
      },
    );
  }
}

/// The part of the dialog under "More": the pool, who may use a new one, which servers may use the
/// login and how many Runs at once.
class AccountMore extends StatefulWidget {
  const AccountMore({
    required this.choices,
    required this.draft,
    required this.words,
    super.key,
  });

  final AccountChoices choices;
  final AccountDraft draft;
  final AccountPageWords words;

  @override
  State<AccountMore> createState() => _AccountMoreState();
}

/// The values of the pool menu that are no pool: a pool's ID is never empty and holds no NUL.
const _automatic = '', _new = '\u0000new';

class _AccountMoreState extends State<AccountMore> {
  Widget _group(String label, List<Widget> chips) => Semantics(
    container: true,
    label: label,
    explicitChildNodes: true,
    child: Padding(
      padding: const EdgeInsets.only(top: 12),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        spacing: 6,
        children: [
          ExcludeSemantics(
            child: Text(label, style: Theme.of(context).textTheme.labelLarge),
          ),
          Wrap(spacing: 8, runSpacing: 6, children: chips),
        ],
      ),
    ),
  );

  Widget _chip(String label, bool selected, VoidCallback onPressed) =>
      FilterChip(
        label: Text(label),
        selected: selected,
        onSelected: (_) => onPressed(),
      );

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: widget.choices,
    builder: (context, _) {
      final choices = widget.choices, words = widget.words;
      choices.service = widget.draft.provider.id;
      final offers = choices.offers;
      final method = offers
          .service(choices.service)
          ?.method(widget.draft.method?.id);
      final servers = offers.stations;
      final problem = choices.problem(widget.draft.name, words);
      return Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          // The dialog clips what it folds away, the label on the first field's edge with it.
          const SizedBox(height: 8),
          DropdownButtonFormField<String>(
            // Another service has other pools, and the menu begins again with them.
            key: ValueKey('account-pool ${choices.service}'),
            initialValue: choices.newPool
                ? _new
                : choices.pool?.id ?? _automatic,
            isExpanded: true,
            decoration: InputDecoration(
              labelText: words.pool,
              border: const OutlineInputBorder(),
              isDense: true,
            ),
            items: [
              DropdownMenuItem(
                value: _automatic,
                child: Text(switch (choices.automatic) {
                  final pool? => words.automaticAs(pool.id),
                  null => words.automatic,
                }, overflow: TextOverflow.ellipsis),
              ),
              for (final pool in choices.pools)
                DropdownMenuItem(
                  value: pool.id,
                  child: Text(pool.id, overflow: TextOverflow.ellipsis),
                ),
              DropdownMenuItem(value: _new, child: Text(words.newPool)),
            ],
            onChanged: (value) => value == _new
                ? choices.chooseNewPool()
                : choices.choosePool(value == _automatic ? null : value),
          ),
          if (choices.newPool)
            Padding(
              padding: const EdgeInsets.only(top: 12),
              child: TextFormField(
                key: const Key('account-new-pool'),
                initialValue: choices._newPoolName,
                decoration: InputDecoration(
                  labelText: words.newPoolName,
                  border: const OutlineInputBorder(),
                  isDense: true,
                ),
                onChanged: choices.nameNewPool,
              ),
            ),
          if (choices.pool == null)
            _group(words.openTo, [
              if (offers.everywhere)
                _chip(
                  words.everyOperation,
                  choices.everyOperation,
                  () => choices.openToEveryOperation(!choices.everyOperation),
                ),
              for (final operation in offers.operations)
                _chip(
                  OperationNames.of(operation),
                  choices.operations.contains(operation),
                  () => choices.toggleOperation(operation),
                ),
              if (!choices.everyOperation)
                _chip(
                  words.outsideOperations,
                  choices.outside,
                  () => choices.serveOutside(!choices.outside),
                ),
            ]),
          // What is stored as a secret can be read by every server that reads the pool's secrets.
          if (method?.keepsSecret != true && servers.isNotEmpty)
            _group(words.servers, [
              _chip(
                words.everyServer,
                choices.stations == null,
                choices.everyStation,
              ),
              for (final server in servers)
                _chip(
                  server,
                  choices.stations?.contains(server) ?? false,
                  () => choices.toggleStation(server),
                ),
            ]),
          Padding(
            padding: const EdgeInsets.only(top: 16, bottom: 4),
            child: TextFormField(
              key: const Key('account-runs'),
              initialValue: choices._runs,
              keyboardType: TextInputType.number,
              inputFormatters: [FilteringTextInputFormatter.digitsOnly],
              decoration: InputDecoration(
                labelText: words.runs,
                helperText: words.runsHelp,
                border: const OutlineInputBorder(),
                isDense: true,
              ),
              onChanged: choices.limitRuns,
            ),
          ),
          if (problem != null)
            Semantics(
              liveRegion: true,
              child: Text(
                problem,
                key: const Key('account-more-problem'),
                style: TextStyle(color: Theme.of(context).colorScheme.error),
              ),
            ),
        ],
      );
    },
  );
}
