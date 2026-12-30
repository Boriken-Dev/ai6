import 'dart:async';
import 'dart:convert';
import 'dart:typed_data';

import 'package:guatiao/wire.dart' show dartToWire, wireToDartStrict;
import 'package:http/http.dart' as http;
import 'package:http/testing.dart';
import 'package:outer_office/main.dart';
import 'package:outer_office/routes/browser_link.dart';

import 'pools_test.dart' show account;

const signInUrl = 'https://claude.example/authorize?of=page-0451';
const signInCode = 'ABCD-0451';

/// What a gateway with two Stations offers: Claude at one of them, Codex at both, an API key, and
/// a service no Station can sign in to from here.
Map<String, Object?> offered({
  bool keys = true,
  bool everywhere = false,
  List<Map<String, Object?>> underWay = const [],
  bool mayAdd = true,
}) => {
  'services': [
    {
      'id': 'claude',
      'title': 'Claude',
      'handlers': ['claude'],
      'methods': [
        {
          'id': 'subscription',
          'title': 'Claude subscription',
          'description': 'Sign in on a page and paste the code it shows.',
          'steps': ['open_url', 'paste_code'],
          'inputs': <String, Object?>{},
          'keeps': 'login',
          'stations': ['station-a'],
        },
      ],
      'unavailable': [
        {
          'station': 'station-b',
          'method': 'subscription',
          'why': 'the program `claude` is not there',
        },
      ],
    },
    {
      'id': 'codex',
      'title': 'Codex',
      'handlers': ['codex'],
      'methods': [
        {
          'id': 'device',
          'title': 'Device code',
          'description': 'Confirm a code on a page.',
          'steps': ['open_url', 'user_code'],
          'inputs': <String, Object?>{},
          'keeps': 'login',
          'stations': ['station-a', 'station-b'],
        },
      ],
      'unavailable': <Object?>[],
    },
    {
      'id': 'anthropic',
      'title': 'Anthropic API',
      'handlers': ['claude'],
      'methods': [
        {
          'id': 'api-key',
          'title': 'API key',
          'steps': <String>[],
          'inputs': <String, Object?>{},
          'keeps': 'secret',
          'stations': ['station-a', 'station-b'],
        },
      ],
      'unavailable': <Object?>[],
    },
    {
      'id': 'litellm',
      'title': 'LiteLLM',
      'handlers': ['claude', 'codex'],
      'methods': [
        {
          'id': 'sso',
          'title': 'Single sign-on',
          'steps': ['open_url'],
          'inputs': <String, Object?>{},
          'keeps': 'sign_in',
          'stations': <String>[],
        },
      ],
      'unavailable': [
        for (final station in ['station-a', 'station-b'])
          {
            'station': station,
            'method': 'sso',
            'why': 'it needs a browser on that server',
          },
      ],
    },
  ],
  'pools': [
    {
      'id': 'team',
      'handler': 'claude',
      'operations': ['G'],
      'accounts': ['alpha', 'beta'],
      'may_add': mayAdd,
    },
    {
      'id': 'elsewhere',
      'handler': 'claude',
      'operations': <String>[],
      'accounts': <String>[],
      'may_add': false,
    },
  ],
  'operations': ['G', 'L'],
  'everywhere': everywhere,
  'may_keep_secrets': keys,
  'under_way': underWay,
};

/// The form that takes what the page shows.
const codeForm = {
  'type': 'object',
  'properties': {
    'code': {
      'type': 'string',
      'title': 'Code',
      'writeOnly': true,
      'x-sensitive': true,
    },
  },
  'required': ['code'],
};

/// One connection of a sign-in, as the gateway holds it.
class FakeSignInStream implements BrowserStream {
  final _told = StreamController<Uint8List>();
  final heard = <Map<String, Object?>>[];
  bool closed = false;

  @override
  Stream<Uint8List> get incoming => _told.stream;

  @override
  void send(Uint8List bytes) =>
      heard.add(wireToDartStrict(bytes)! as Map<String, Object?>);

  @override
  Future<void> close() async => closed = true;

  Map<String, Object?> get ask => heard.first['ask']! as Map<String, Object?>;

  void drop() => unawaited(_told.close());

  void refuse(String code, String message) =>
      tell({'told': 'refused', 'code': code, 'message': message});

  void stands(
    int revision, {
    String id = 's-1',
    String pool = 'claude',
    String account = 'claude',
    List<String> said = const [],
    bool page = false,
    String? code,
    ({int number, String title, Map<String, Object?> schema})? form,
    String stage = 'running',
    String? reason,
  }) => tell({
    'told': 'state',
    'id': id,
    'revision': revision,
    'station': 'station-a',
    'service': 'claude',
    'method': 'subscription',
    'pool': pool,
    'account': account,
    'ends': 4000000000.0,
    'said': said,
    if (page) 'page': {'url': signInUrl, 'code': ?code},
    if (form case (:final number, :final title, :final schema))
      'form': {'number': number, 'title': title, 'schema': schema},
    'stage': {'stage': stage, 'reason': ?reason},
  });

  void tell(Map<String, Object?> message) {
    if (!closed) _told.add(dartToWire(message));
  }
}

/// A gateway with a pool `team`, whose second account needs a person, and what it was asked.
class FakeAccounts {
  FakeAccounts({
    this.actions = const ['mission.read', 'pool.read', 'pool.manage'],
    Map<String, Object?>? offers,
  }) : offers = offers ?? offered();

  final List<String> actions;
  Map<String, Object?> offers;
  final streams = <FakeSignInStream>[];
  int offersRead = 0;

  late final accounts = <Map<String, Object?>>[
    account('alpha'),
    {
      ...account('beta'),
      'kind': 'harness-login',
      'login': {
        'stations': ['station-a'],
        'needs_person': 'the login was refused as expired',
        'needs_person_command':
            'ai6 pools add-login team beta --handler claude --replace',
        'failures': 3,
        'requests': <Object?>[],
      },
    },
  ];

  Future<MissionBoard> signedIn() async {
    final board = MissionBoard(
      apiOrigin: Uri.parse('https://oo.example'),
      pollInterval: null,
      signInSocket: () async {
        streams.add(FakeSignInStream());
        return streams.last;
      },
      client: MockClient((request) async {
        final path = request.url.path;
        if (path == '/v1/auth/login') {
          return http.Response(jsonEncode({'token': 'user-token'}), 201);
        }
        if (path == '/v1/user/sign-in/services') {
          offersRead++;
          return http.Response.bytes(dartToWire(offers), 200);
        }
        if (path.endsWith('/pools')) {
          final operation = request.url.pathSegments[3];
          return http.Response(
            jsonEncode({
              'operation_id': operation,
              'accounts': operation == 'G' ? accounts : <Object?>[],
            }),
            200,
          );
        }
        return http.Response(switch (path) {
          '/v1/board' || '/v1/missions' || '/v1/user/audit' => '[]',
          '/v1/stations' => jsonEncode({
            'headquarters_station': null,
            'stations': <Object?>[],
          }),
          '/v1/user/profile' => jsonEncode({
            'person_id': 'operator-007',
            'name': 'operator',
            'display_name': null,
            'groups': <Object?>[],
            'expires_at': 1_900_000_000,
            'operations': [
              for (final id in ['G', 'L'])
                {'operation_id': id, 'actions': actions},
            ],
            'roster': <Object?>[],
            'stations': <Object?>[],
          }),
          _ => throw StateError('unexpected request to $path'),
        }, 200);
      }),
    );
    await board.login('operator', 'secret');
    return board;
  }
}
