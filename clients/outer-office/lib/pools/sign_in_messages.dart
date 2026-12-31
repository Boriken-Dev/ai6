import 'dart:typed_data';

import 'package:guatiao/wire.dart' show dartToWire, wireToDartStrict;

// The messages of a sign-in to a pool account (`ai6::wire::sign_in`), read from guatiao's wire form
// into plain Dart, which needs no native module. A field of another type than the message says
// reads as if it were absent.

Map<String, Object?> _map(Object? value) =>
    value is Map<String, Object?> ? value : const {};

String _text(Object? value) => value is String ? value : '';

String? _maybe(Object? value) =>
    value is String && value.isNotEmpty ? value : null;

List<String> _texts(Object? value) => [
  if (value is List)
    for (final each in value)
      if (each is String) each,
];

List<Map<String, Object?>> _maps(Object? value) => [
  if (value is List)
    for (final each in value)
      if (each is Map<String, Object?>) each,
];

double? _seconds(Object? value) => value is num ? value.toDouble() : null;

/// A message as the bytes the gateway reads.
Uint8List signInBytes(Map<String, Object?> message) => dartToWire(message);

/// One way to sign in to a service.
class OfferedMethod {
  OfferedMethod.of(Map<String, Object?> map)
    : id = _text(map['id']),
      title = _text(map['title']),
      description = _text(map['description']),
      steps = _texts(map['steps']),
      inputs = _map(map['inputs']),
      keepsSecret = map['keeps'] == 'secret',
      keepsLogin = map['keeps'] == 'login',
      stations = _texts(map['stations']);

  final String id, title, description;
  final List<String> steps;

  /// The schema of what it asks before it runs; empty asks nothing.
  final Map<String, Object?> inputs;

  /// What it makes is stored as a secret: that takes the right to store one, and it cannot be kept
  /// to some Stations.
  final bool keepsSecret;

  /// What it gives is a harness's own login.
  final bool keepsLogin;

  /// The Stations it can be done at now.
  final List<String> stations;
}

/// Why a service, or one method of it, cannot be signed in to at a Station.
typedef NotOffered = ({String station, String? method, String why});

/// Something a person can add an account of.
class OfferedService {
  OfferedService.of(Map<String, Object?> map)
    : id = _text(map['id']),
      title = _text(map['title']),
      description = _text(map['description']),
      handlers = _texts(map['handlers']),
      methods = [
        for (final each in _maps(map['methods'])) OfferedMethod.of(each),
      ],
      unavailable = [
        for (final each in _maps(map['unavailable']))
          (
            station: _text(each['station']),
            method: _maybe(each['method']),
            why: _text(each['why']),
          ),
      ];

  final String id, title, description;

  /// The handlers a pool of its accounts may be for.
  final List<String> handlers;
  final List<OfferedMethod> methods;
  final List<NotOffered> unavailable;

  OfferedMethod? method(String? id) =>
      methods.where((each) => each.id == id).firstOrNull;

  /// Why no Station can do [method] now, in their words, each Station named where they differ.
  /// Null where one can; empty when none said why.
  String? whyNot(OfferedMethod method) => method.stations.isNotEmpty
      ? null
      : _reasons([
          for (final each in unavailable)
            if (each.method == null || each.method == method.id) each,
        ]);

  /// Why no Station can do any of its methods now; null where one can.
  String? get whyNone => methods.any((each) => each.stations.isNotEmpty)
      ? null
      : _reasons(unavailable);

  static String _reasons(List<NotOffered> all) {
    final whys = {for (final each in all) each.why};
    if (whys.length < 2) return whys.firstOrNull ?? '';
    return {for (final each in all) '${each.station}: ${each.why}'}.join('\n');
  }
}

/// A pool of an Operation the person sees.
class OfferedPool {
  OfferedPool.of(Map<String, Object?> map)
    : id = _text(map['id']),
      handler = _text(map['handler']),
      operations = _texts(map['operations']),
      outsideOperations = map['outside_operations'] == true,
      accounts = _texts(map['accounts']),
      mayAdd = map['may_add'] == true;

  final String id, handler;

  /// The Operations it is open to; none for every one.
  final List<String> operations;

  /// Whether, naming Operations, it also serves what is in none.
  final bool outsideOperations;
  final List<String> accounts;

  /// Whether the person may add an account to it, or sign one of its accounts in again.
  final bool mayAdd;
}

/// A sign-in the person started that still runs.
class OfferedUnderWay {
  OfferedUnderWay.of(Map<String, Object?> map)
    : id = _text(map['id']),
      service = _text(map['service']),
      pool = _text(map['pool']),
      account = _text(map['account']);

  final String id, service, pool, account;
}

/// What the person can sign in to, and what they may do with it.
class AccountOffers {
  AccountOffers._(Map<String, Object?> map)
    : services = [
        for (final each in _maps(map['services'])) OfferedService.of(each),
      ],
      pools = [for (final each in _maps(map['pools'])) OfferedPool.of(each)],
      operations = _texts(map['operations']),
      everywhere = map['everywhere'] == true,
      mayKeepSecrets = map['may_keep_secrets'] == true,
      underWay = [
        for (final each in _maps(map['under_way'])) OfferedUnderWay.of(each),
      ];

  /// The offers a body of `application/vnd.ai6.guatiao` holds; throws for bytes that are no value.
  factory AccountOffers.read(Uint8List bytes) =>
      AccountOffers._(_map(wireToDartStrict(bytes)));

  static final none = AccountOffers._(const {});

  final List<OfferedService> services;
  final List<OfferedPool> pools;

  /// The Operations a new pool may be open to.
  final List<String> operations;

  /// Whether a new pool may be open to every Operation.
  final bool everywhere;

  /// Whether the person may store a secret.
  final bool mayKeepSecrets;
  final List<OfferedUnderWay> underWay;

  OfferedService? service(String? id) =>
      services.where((each) => each.id == id).firstOrNull;

  /// The service an account is signed in to: its [provider]'s, else the one that gives its
  /// [handler] a login.
  OfferedService? serviceFor(String? provider, String handler) =>
      service(provider ?? handler) ??
      (provider != null
          ? null
          : services
                .where(
                  (each) =>
                      each.handlers.contains(handler) &&
                      each.methods.any((method) => method.keepsLogin),
                )
                .firstOrNull);

  OfferedPool? pool(String? id) =>
      pools.where((each) => each.id == id).firstOrNull;

  /// Every Station that said something of a service, by name.
  List<String> get stations => {
    for (final service in services) ...[
      for (final method in service.methods) ...method.stations,
      for (final each in service.unavailable) each.station,
    ],
  }.toList()..sort();
}

/// How a sign-in stands, whole.
class SignInStanding {
  SignInStanding._(Map<String, Object?> map)
    : id = _text(map['id']),
      revision = map['revision'] is int ? map['revision']! as int : 0,
      account = _text(map['account']),
      ends = _seconds(map['ends']),
      said = _texts(map['said']),
      page = _pageOf(_map(map['page'])),
      form = _formOf(_map(map['form'])),
      stage = _text(_map(map['stage'])['stage']),
      reason = _text(_map(map['stage'])['reason']);

  final String id, account;
  final int revision;

  /// When it ends at the latest, as Unix seconds.
  final double? ends;
  final List<String> said;

  /// The page to open, its one-time code, and when both stop working as Unix seconds.
  final ({String url, String? code, double? ends})? page;
  final ({int number, String title, Map<String, Object?> schema})? form;

  /// `running`, `done`, `failed` (for [reason]) or `cancelled`.
  final String stage, reason;

  static ({String url, String? code, double? ends})? _pageOf(
    Map<String, Object?> map,
  ) => switch (_maybe(map['url'])) {
    final url? => (
      url: url,
      code: _maybe(map['code']),
      ends: _seconds(map['ends']),
    ),
    null => null,
  };

  static ({int number, String title, Map<String, Object?> schema})? _formOf(
    Map<String, Object?> map,
  ) => switch (map['number']) {
    final int number => (
      number: number,
      title: _text(map['title']),
      schema: _map(map['schema']),
    ),
    _ => null,
  };

  /// Names neither the page nor its code, which are not for a log.
  @override
  String toString() => 'SignInStanding($id, $stage)';
}

/// What the gateway tells a person's connection.
sealed class SignInTold {
  const SignInTold();

  /// Throws for bytes that are no such message.
  factory SignInTold.read(Uint8List bytes) {
    final map = _map(wireToDartStrict(bytes));
    return switch (map['told']) {
      'state' => SignInStands(SignInStanding._(map)),
      'refused' => SignInRefusal(_text(map['code']), _text(map['message'])),
      _ => throw const FormatException('not a word about a sign-in'),
    };
  }
}

class SignInStands extends SignInTold {
  const SignInStands(this.standing);
  final SignInStanding standing;
}

/// The gateway will not do what was asked, and closes the connection.
class SignInRefusal extends SignInTold {
  const SignInRefusal(this.code, this.message);

  /// A word for a program, such as `unauthorized` or `unavailable`.
  final String code;
  final String message;
}
