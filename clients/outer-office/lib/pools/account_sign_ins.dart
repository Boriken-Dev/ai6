import 'dart:async';
import 'dart:typed_data';

import 'package:coqui_acp_chat_ui/accounts.dart';
import 'package:flutter/foundation.dart' show ChangeNotifier;

import '../routes/browser_link.dart';
import '../shell/oo_freshness.dart' show ooClock;
import 'account_words.dart';
import 'sign_in_messages.dart';

/// The mark of an account across the account screens: its pool and its name.
String accountKey(String pool, String account) => '$pool/$account';

/// Whether a form's field is a secret; a mark that is anything but false counts.
bool _marksSecret(Object? field) {
  bool marked(Object? value) => value != null && value != false;
  return field is Map &&
      (marked(field['writeOnly']) ||
          marked(field['x-sensitive']) ||
          field['format'] == 'password');
}

/// The signed-in person's sign-ins to pool accounts. Each runs on a Station; this keeps its
/// connection while the app is open, whether or not a dialog shows it, since one whose person
/// stays away is ended. It notifies when one has made or renewed an account.
class AccountSignIns extends ChangeNotifier {
  AccountSignIns({
    required this.read,
    required this.open,
    required this.token,
    required this.retryDelay,
    required this.retryMaxDelay,
  });

  /// Reads what the person can sign in to.
  final Future<AccountOffers> Function() read;

  /// Opens a connection for one sign-in: a stream of the person's link, else a socket of its own.
  final Future<BrowserStream> Function() open;

  /// The access token now, null once signed out.
  final String? Function() token;

  /// How long to wait before a dropped connection is opened again, doubled up to the longest.
  final Duration Function() retryDelay, retryMaxDelay;

  /// The words of a failure this app sees by itself.
  AccountPageWords words = const AccountPageWords();

  final List<_Carried> _carried = [];

  /// Starts a sign-in with [ask], the fields of a `SignInStart`.
  SignIn start({
    required String provider,
    required String name,
    required Map<String, Object?> ask,
    String? method,
    bool again = false,
    String? pool,
    String? key,
  }) => _carry(
    _Carried(
      this,
      SignInMark(provider, name, method: method, again: again, key: key),
      ask: ask,
      pool: pool,
    ),
  );

  /// The person's sign-ins still running: those carried here, and those [offers] lists, which are
  /// come back to.
  List<SignIn> underWay(AccountOffers offers) {
    for (final each in offers.underWay) {
      final key = accountKey(each.pool, each.account);
      final known = _carried.any(
        (one) => one.id == each.id || one.id == null && one.signIn.key == key,
      );
      if (known) continue;
      final again =
          offers.pool(each.pool)?.accounts.contains(each.account) ?? false;
      _carry(
        _Carried(
          this,
          SignInMark(each.service, each.account, again: again, key: key),
          id: each.id,
        ),
      );
    }
    return [
      for (final each in _carried)
        if (each.signIn.running) each.signIn,
    ];
  }

  SignIn _carry(_Carried one) {
    _carried.add(one);
    unawaited(one.connect());
    return one.signIn;
  }

  void _made() => notifyListeners();

  /// Lets go of every connection as the person signs out; the sign-ins go on at their Stations
  /// until their person has been away too long.
  void reset() {
    for (final each in _carried.toList()) {
      each.end((signIn) => signIn.fail(words.signedOut));
    }
  }

  @override
  void dispose() {
    reset();
    super.dispose();
  }
}

/// What names a sign-in on the screens.
class SignInMark {
  const SignInMark(
    this.provider,
    this.name, {
    this.method,
    this.again = false,
    this.key,
  });

  final String provider, name;
  final String? method, key;
  final bool again;
}

/// One sign-in, carried over one connection after another.
class _Carried {
  _Carried(this._owner, this._mark, {this.id, this._ask, this._pool});

  final AccountSignIns _owner;
  final SignInMark _mark;

  /// What starts it; null for one come back to.
  final Map<String, Object?>? _ask;

  /// The pool asked for, where one was.
  final String? _pool;

  /// Its ID, once the gateway gave it one.
  String? id;

  late final SignIn signIn = SignIn(
    provider: _mark.provider,
    name: _mark.name,
    method: _mark.method,
    again: _mark.again,
    key: _mark.key,
    onCancel: _cancel,
  );

  BrowserStream? _channel;
  StreamSubscription<Uint8List>? _listening;
  Timer? _retry;
  Duration? _wait;

  /// Which connection is the latest: what an earlier one brings is dropped.
  int _turn = 0;

  /// The token the latest connection said hello with.
  String? _token;

  /// The start was sent, so the gateway may have begun it.
  bool _asked = false;
  bool _cancelled = false;
  bool _over = false;
  int _revision = -1;
  double? _ends;

  /// The form that stands, kept as one object while it does so that what the person has typed
  /// stays in it when anything else of the state changes.
  int? _formNumber;
  SignInAsk<Object?>? _form;

  /// The form was answered on this connection.
  bool _answered = false;

  Future<void> connect() async {
    final turn = ++_turn;
    _retry?.cancel();
    try {
      if (id == null && _asked && !await _begun(turn)) return;
      final channel = await _owner.open();
      final token = _owner.token();
      if (_over || turn != _turn || token == null) {
        unawaited(channel.close());
        return _dropped(turn);
      }
      _channel = channel;
      _token = token;
      _answered = false;
      _listening = channel.incoming.listen(
        (bytes) => _hear(turn, bytes),
        onError: (Object _) => _dropped(turn),
        onDone: () => _dropped(turn),
        cancelOnError: true,
      );
      final known = id;
      if (known == null) _asked = true;
      _say({
        'token': token,
        'ask': known == null
            ? {'ask': 'start', ..._ask!}
            : {'ask': 'resume', 'id': known},
      });
    } on Object {
      _dropped(turn);
    }
  }

  /// Whether a start whose connection dropped before its first answer did begin. It is looked up,
  /// never sent twice: two sign-ins to one account refuse each other.
  Future<bool> _begun(int turn) async {
    final offers = await _owner.read();
    if (_over || turn != _turn) return false;
    final taken = {for (final each in _owner._carried) each.id};
    final found = offers.underWay
        .where(
          (each) =>
              each.service == _mark.provider &&
              each.account == _mark.name &&
              (_pool == null || each.pool == _pool) &&
              !taken.contains(each.id),
        )
        .firstOrNull;
    id = found?.id;
    if (found == null) end((signIn) => signIn.fail(_owner.words.notBegun));
    return found != null;
  }

  void _hear(int turn, Uint8List bytes) {
    if (_over || turn != _turn) return;
    final SignInTold told;
    try {
      told = SignInTold.read(bytes);
    } on Object {
      return _dropped(turn);
    }
    switch (told) {
      case SignInStands(:final standing):
        _stands(standing);
      case SignInRefusal(:final code, :final message):
        // Once it runs, a gateway that cannot look, or a token renewed meanwhile, ends nothing.
        final passing =
            code == 'unavailable' ||
            code == 'unauthorized' && _token != _owner.token();
        if (id != null && passing) return _dropped(turn);
        end((signIn) => signIn.fail(message));
    }
  }

  void _stands(SignInStanding now) {
    id = now.id;
    _ends = now.ends;
    _wait = null;
    if (now.revision < _revision) return;
    _revision = now.revision;
    switch (now.stage) {
      case 'done':
        end((signIn) => signIn.done(now.account));
        // One cancelled too late has made its account all the same.
        _owner._made();
      case 'failed':
        end((signIn) => signIn.fail(now.reason));
      case 'cancelled':
        end((signIn) => signIn.cancel());
      default:
        _cancelled ? _say(const {'say': 'cancel'}) : _show(now);
    }
  }

  void _show(SignInStanding now) {
    signIn.restore(
      said: now.said,
      page: switch (now.page) {
        final page? => SignInPage(
          url: page.url,
          userCode: page.code,
          expiresAt: switch (page.ends) {
            final ends? => DateTime.fromMillisecondsSinceEpoch(
              (ends * 1000).round(),
            ),
            null => null,
          },
        ),
        null => null,
      },
    );
    final form = now.form;
    if (form == null) {
      _formNumber = _form = null;
      return;
    }
    if (form.number != _formNumber) {
      _formNumber = form.number;
      _answered = false;
      final fields = form.schema['properties'];
      _form = fields is Map && fields.values.any(_marksSecret)
          ? UnsealedSignInAsk(
              title: form.title,
              schema: form.schema,
              destination: _owner.words.destination,
            )
          : SignInFormAsk(title: form.title, schema: form.schema);
    }
    if (_answered) return;
    switch (_form) {
      case final UnsealedSignInAsk ask:
        unawaited(
          signIn.ask(ask).then((reply) {
            if (reply != null) _answer(form.number, reply.plain, reply.secret);
          }),
        );
      case final SignInFormAsk ask:
        unawaited(
          signIn.ask(ask).then((values) {
            if (values != null) _answer(form.number, values, const {});
          }),
        );
      default:
    }
  }

  void _answer(
    int form,
    Map<String, Object?> values,
    Map<String, String> secrets,
  ) {
    _answered = true;
    _say({'say': 'answer', 'form': form, 'values': values, 'secrets': secrets});
  }

  void _say(Map<String, Object?> message) {
    try {
      _channel?.send(signInBytes(message));
    } on Object {
      _dropped(_turn);
    }
  }

  void _dropped(int turn) {
    if (_over || turn != _turn) return;
    ++_turn;
    _hangUp();
    signIn.lost();
    if (_owner.token() == null || _cancelled && !_worthEnding) {
      return end((signIn) => signIn.fail(_owner.words.signedOut));
    }
    final wait = _wait ?? _owner.retryDelay();
    final longest = _owner.retryMaxDelay();
    _wait = wait * 2 > longest ? longest : wait * 2;
    _retry = Timer(wait, () => unawaited(connect()));
  }

  /// Whether a cancelled one is still to be told so: it may have begun, and has not run out.
  bool get _worthEnding => switch (_ends) {
    final ends? => ooClock().millisecondsSinceEpoch / 1000 < ends,
    null => id != null || _asked,
  };

  void _cancel() {
    if (_over) return;
    _cancelled = true;
    if (id == null && !_asked) return end((_) {});
    // With no ID yet, the first state brings one and is answered with the cancel.
    if (id != null) _say(const {'say': 'cancel'});
  }

  /// Ends it here, [how] telling the screens.
  void end(void Function(SignIn signIn) how) {
    if (_over) return;
    _over = true;
    ++_turn;
    _retry?.cancel();
    _hangUp();
    _owner._carried.remove(this);
    how(signIn);
  }

  void _hangUp() {
    final (channel, listening) = (_channel, _listening);
    _channel = _listening = null;
    if (listening != null) unawaited(listening.cancel());
    if (channel != null) unawaited(channel.close());
  }
}
