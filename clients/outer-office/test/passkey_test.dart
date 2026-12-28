import 'dart:convert';

import 'package:caney/sign_in.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:http/testing.dart';
import 'package:material_ui/material_ui.dart';
import 'package:outer_office/access/passkey_credentials.dart';
import 'package:outer_office/factors/passkeys_section.dart';
import 'package:outer_office/main.dart';
import 'package:outer_office/theme/oo_theme.dart';

import 'looks.dart';
import 'sign_in_test.dart' show Api, desktop;

const _json = {'content-type': 'application/json'};
const _options = '{"publicKey":{"challenge":"c2VlZA","rpId":"ai6.example"}}';
const _answer = '{"id":"cred-1","type":"public-key","response":{}}';

/// What the fake device signs, as the page posts it: WebAuthn's `AuthenticationResponseJSON`.
final _signed = jsonEncode(
  const PasskeyAssertion(
    id: 'cred-1',
    rawId: 'Y3JlZC0x',
    authenticatorData: 'YXV0aA',
    clientDataJson: 'Y2xpZW50',
    signature: 'c2ln',
  ).toJson(),
);

/// The device's WebAuthn, scripted: what it was asked and what it answers. It signs in as caney's
/// authenticator does, and makes passkeys as the browser's credentials do.
class FakePasskeys implements PasskeyCredentials, PasskeyAuthenticator {
  FakePasskeys({this.available = true});

  @override
  final bool available;

  final got = <PasskeyRequest>[];
  final created = <String>[];

  /// Set to make the device refuse, as a cancelled prompt does.
  String? refuse;

  @override
  Future<PasskeyAssertion> get(PasskeyRequest request) async {
    got.add(request);
    if (refuse != null) throw const PasskeyCancelled();
    return const PasskeyAssertion(
      id: 'cred-1',
      rawId: 'Y3JlZC0x',
      authenticatorData: 'YXV0aA',
      clientDataJson: 'Y2xpZW50',
      signature: 'c2ln',
    );
  }

  @override
  Future<String> create(String options) async {
    created.add(options);
    if (refuse case final reason?) throw PasskeyRefused(reason);
    return _answer;
  }
}

http.Response _reply(int status, Object? body) =>
    http.Response(jsonEncode(body), status, headers: _json);

/// The gateway's passkey routes over [Api]'s sign-in ones.
class Gateway {
  Gateway({List<String> methods = const ['password', 'passkey']})
    : api = Api(methods: methods);

  final Api api;
  final requests = <http.Request>[];
  final passkeys = <Map<String, Object?>>[
    {
      'id': 'pk-1',
      'label': 'Laptop',
      'made_unix': 1700000000,
      'used_unix': null,
      'disabled': false,
      'synced': false,
    },
    {
      'id': 'pk-2',
      'label': 'Phone',
      'made_unix': 1700000100,
      'used_unix': 1700000500,
      'disabled': false,
      'synced': true,
      'opened_this_sign_in': true,
    },
  ];

  /// Set to make the next `finish` refuse in the gateway's words.
  String? refuseFinish;

  Map<String, Object?> get _list => {
    'configured': true,
    'passkeys': passkeys,
    'may_register': true,
  };

  List<http.Request> sent(String method, String path) => [
    for (final request in requests)
      if (request.method == method && request.url.path == path) request,
  ];

  Future<http.Response> handle(http.Request request) async {
    requests.add(request);
    final path = request.url.path;
    if (path == '/v1/auth/passkey/challenge') {
      return _reply(200, {
        'challenge': 'key-1',
        'options': _options,
        'expires_in': 120,
      });
    }
    if (path == '/v1/user/passkeys' && request.method == 'GET') {
      return _reply(200, _list);
    }
    if (path == '/v1/user/passkeys/begin') {
      return _reply(200, {'options': _options});
    }
    if (path == '/v1/user/passkeys/finish') {
      if (refuseFinish case final reason?) {
        return _reply(400, {'error': reason});
      }
      final body = jsonDecode(request.body) as Map<String, dynamic>;
      passkeys.add({
        'id': 'pk-3',
        'label': body['label'],
        'made_unix': 1700000900,
        'used_unix': null,
        'disabled': false,
        'synced': false,
      });
      return _reply(200, _list);
    }
    if (path.startsWith('/v1/user/passkeys/')) {
      final id = path.split('/').last;
      if (request.method == 'DELETE') {
        passkeys.removeWhere((passkey) => passkey['id'] == id);
        return _reply(200, {
          ..._list,
          'ended': {'opened': 1, 'unknown': 1, 'this_sign_in': id == 'pk-2'},
        });
      }
      if (request.method == 'PATCH') {
        final body = jsonDecode(request.body) as Map<String, dynamic>;
        passkeys.firstWhere((passkey) => passkey['id'] == id)['label'] =
            body['label'];
      }
      return _reply(200, _list);
    }
    return api.handle(request);
  }
}

MissionBoard _board(Gateway gateway, FakePasskeys device) {
  final board = MissionBoard(
    apiOrigin: Uri.parse('https://ai6.example'),
    pollInterval: null,
    client: MockClient(gateway.handle),
    passkeyCredentials: device,
    passkeyAuthenticator: device,
  );
  addTearDown(board.dispose);
  return board;
}

/// The app at the sign-in page.
Future<MissionBoard> _signIn(
  WidgetTester tester,
  Gateway gateway,
  FakePasskeys device,
) async {
  tester.view.physicalSize = desktop;
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.reset);
  final board = _board(gateway, device);
  await tester.pumpWidget(OuterOfficeApp(board: board, desktopWindows: false));
  await tester.pumpAndSettle();
  return board;
}

List<Map<String, dynamic>> _logins(Gateway gateway) => [
  for (final request in gateway.sent('POST', '/v1/auth/login'))
    jsonDecode(request.body) as Map<String, dynamic>,
];

/// The profile page's section, signed in as a person.
Future<MissionBoard> _account(
  WidgetTester tester,
  Gateway gateway,
  FakePasskeys device,
) async {
  final board = _board(gateway, device)
    ..accessToken = 'token'
    ..loading = false;
  tester.view.physicalSize = const Size(800, 1600);
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.reset);
  await tester.pumpWidget(
    OoMaterialApp(
      appearance: ooAppearance(OoSide.officeLight, wallpaper: false),
      title: 'test',
      home: Scaffold(
        body: SingleChildScrollView(child: PasskeysSection(board: board)),
      ),
    ),
  );
  await tester.pumpAndSettle();
  return board;
}

void main() {
  group('the sign-in page', () {
    testWidgets('the_sign_in_page_offers_a_passkey_when_the_gateway_does', (
      tester,
    ) async {
      final gateway = Gateway();
      final device = FakePasskeys();
      final board = await _signIn(tester, gateway, device);
      // A tab beside the password, whose button is the passkey's.
      await tester.tap(find.byKey(const ValueKey('sign-in-tab-passkey')));
      await tester.pumpAndSettle();
      expect(find.text('Use a passkey'), findsOneWidget);

      await tester.tap(find.text('Use a passkey'));
      await tester.pumpAndSettle();

      // The gateway's options reached the device as a request, which states the gateway's own
      // origin (a desktop build writes it itself), and its answer went back as WebAuthn's JSON.
      expect(device.got.single.challenge, 'c2VlZA');
      expect(device.got.single.rpId, 'ai6.example');
      expect(device.got.single.origin, 'https://ai6.example');
      expect(_logins(gateway), [
        {'method': 'passkey', 'challenge': 'key-1', 'secret': _signed},
      ]);
      expect(board.accessToken, 'user-token');
    });

    testWidgets('a gateway that lists no passkey shows no button', (
      tester,
    ) async {
      await _signIn(tester, Gateway(methods: ['password']), FakePasskeys());
      expect(find.text('Use a passkey'), findsNothing);
    });

    testWidgets('a desktop build shows no passkey button, and says why when it '
        'is the only way in', (tester) async {
      final gateway = Gateway(methods: ['passkey']);
      await _signIn(tester, gateway, FakePasskeys(available: false));
      expect(
        tester
            .widget<FilledButton>(find.byKey(const ValueKey('sign-in-submit')))
            .onPressed,
        isNull,
      );
      expect(find.textContaining('which a browser can use'), findsOneWidget);
      expect(find.textContaining('no sign-in set up'), findsNothing);
      expect(gateway.sent('POST', '/v1/auth/passkey/challenge'), isEmpty);
    });

    testWidgets('a passkey alone is the page when nothing else signs in', (
      tester,
    ) async {
      await _signIn(tester, Gateway(methods: ['passkey']), FakePasskeys());
      expect(find.text('Use a passkey'), findsOneWidget);
      expect(find.byType(TextField), findsNothing);
      expect(find.textContaining('no sign-in set up'), findsNothing);
    });

    testWidgets('a password then a passkey as the next step', (tester) async {
      final gateway = Gateway();
      gateway.api.login = () => _reply(202, {
        'pending': 'opaque-1',
        'methods': ['passkey'],
        'expires_in': 300,
      });
      final device = FakePasskeys();
      final board = await _signIn(tester, gateway, device);
      await tester.enterText(find.byType(TextField).at(0), 'ada');
      await tester.enterText(find.byType(TextField).at(1), 'hunter2');
      await tester.pump();
      await tester.tap(find.text('Continue'));
      await tester.pumpAndSettle();
      expect(board.pendingSignIn, 'opaque-1');
      expect(find.text('Use a passkey'), findsOneWidget);
      expect(find.byType(TextField), findsNothing);

      gateway.api.login = () => _reply(201, {'token': 'user-token'});
      await tester.tap(find.text('Use a passkey'));
      await tester.pumpAndSettle();

      final challenge = gateway.sent('POST', '/v1/auth/passkey/challenge');
      expect(jsonDecode(challenge.single.body), {'pending': 'opaque-1'});
      expect(_logins(gateway).last, {
        'pending': 'opaque-1',
        'method': 'passkey',
        'challenge': 'key-1',
        'secret': _signed,
      });
      expect(board.accessToken, 'user-token');
    });

    testWidgets('a cancelled prompt says so and sends no sign-in', (
      tester,
    ) async {
      final gateway = Gateway();
      final device = FakePasskeys()
        ..refuse = 'The passkey prompt was cancelled.';
      final board = await _signIn(tester, gateway, device);
      await tester.tap(find.byKey(const ValueKey('sign-in-tab-passkey')));
      await tester.pumpAndSettle();
      await tester.tap(find.text('Use a passkey'));
      await tester.pumpAndSettle();
      expect(find.text('The passkey was not used.'), findsOneWidget);
      expect(board.accessToken, isNull);
      expect(_logins(gateway), isEmpty);
    });
  });

  group('the account page', () {
    testWidgets('the_account_page_lists_and_removes_passkeys', (tester) async {
      final gateway = Gateway();
      await _account(tester, gateway, FakePasskeys());
      expect(find.text('Laptop'), findsOneWidget);
      expect(find.text('Phone'), findsOneWidget);
      expect(find.text('Synced'), findsOneWidget);
      expect(find.text('Last used: never used'), findsOneWidget);
      expect(find.textContaining('Last used '), findsOneWidget);

      await tester.tap(find.byTooltip('Remove Laptop'));
      await tester.pumpAndSettle();
      await tester.tap(find.widgetWithText(FilledButton, 'Remove'));
      await tester.pumpAndSettle();

      expect(gateway.sent('DELETE', '/v1/user/passkeys/pk-1'), hasLength(1));
      expect(find.text('Laptop'), findsNothing);
      expect(find.byKey(const ValueKey('passkeys-ended')), findsOneWidget);
      expect(find.textContaining('2 sign-ins ended'), findsOneWidget);
      expect(find.textContaining('could not tell apart'), findsOneWidget);
      expect(find.textContaining('This sign-in ended'), findsNothing);
      expect(find.text('Phone'), findsOneWidget);
    });

    testWidgets(
      'removing_the_passkey_that_opened_this_sign_in_says_so_before_and_after',
      (tester) async {
        final gateway = Gateway();
        await _account(tester, gateway, FakePasskeys());
        await tester.tap(find.byTooltip('Remove Phone'));
        await tester.pumpAndSettle();
        expect(find.textContaining('this one included'), findsOneWidget);
        expect(find.textContaining('API keys you made, stay'), findsOneWidget);
        await tester.tap(find.widgetWithText(FilledButton, 'Remove'));
        await tester.pumpAndSettle();
        expect(find.textContaining('This sign-in ended'), findsOneWidget);
      },
    );

    testWidgets('renaming sends the new label', (tester) async {
      final gateway = Gateway();
      await _account(tester, gateway, FakePasskeys());
      await tester.tap(find.byTooltip('Rename Phone'));
      await tester.pumpAndSettle();
      await tester.enterText(find.byType(TextField), 'Work phone');
      await tester.tap(find.widgetWithText(FilledButton, 'Rename'));
      await tester.pumpAndSettle();
      final patch = gateway.sent('PATCH', '/v1/user/passkeys/pk-2').single;
      expect(jsonDecode(patch.body), {'label': 'Work phone'});
      expect(find.text('Work phone'), findsOneWidget);
    });

    testWidgets(
      'adding a passkey makes it on the device and sends its answer',
      (tester) async {
        final gateway = Gateway();
        final device = FakePasskeys();
        await _account(tester, gateway, device);
        await tester.tap(find.text('Add a passkey'));
        await tester.pumpAndSettle();
        await tester.enterText(find.byType(TextField), 'Security key');
        await tester.tap(find.widgetWithText(FilledButton, 'Add'));
        await tester.pumpAndSettle();
        expect(device.created, [_options]);
        final finish = gateway.sent('POST', '/v1/user/passkeys/finish').single;
        expect(jsonDecode(finish.body), {
          'answer': _answer,
          'label': 'Security key',
        });
        expect(find.text('Security key'), findsOneWidget);
      },
    );

    testWidgets('the gateway refusing a new passkey shows its reason', (
      tester,
    ) async {
      final gateway = Gateway()..refuseFinish = 'That device is already added.';
      await _account(tester, gateway, FakePasskeys());
      await tester.tap(find.text('Add a passkey'));
      await tester.pumpAndSettle();
      await tester.tap(find.widgetWithText(FilledButton, 'Add'));
      await tester.pumpAndSettle();
      expect(find.text('That device is already added.'), findsOneWidget);
      expect(find.text('Laptop'), findsOneWidget);
    });

    testWidgets('a desktop build says passkeys are a web sign-in and asks '
        'nothing', (tester) async {
      final gateway = Gateway();
      await _account(tester, gateway, FakePasskeys(available: false));
      expect(find.byKey(const ValueKey('passkeys-web-only')), findsOneWidget);
      expect(find.text('Add a passkey'), findsNothing);
      expect(gateway.requests, isEmpty);
    });
  });
}
