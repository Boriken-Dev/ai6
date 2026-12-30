import 'dart:convert';

import 'package:caney/sign_in.dart';
// The Windows authenticator with a stand-in for the call into the system.
// ignore: implementation_imports
import 'package:caney/src/sign_in/passkey_windows.dart';
import 'package:flutter/foundation.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:http/testing.dart';
import 'package:material_ui/material_ui.dart';
import 'package:outer_office/main.dart';
import 'package:outer_office/shell/oo_freshness.dart';
import 'package:outer_office/shell/sign_in_backend.dart';
import 'package:outer_office/shell/sign_in_passkeys.dart';

import 'sign_in_test.dart' show Api, desktop, open, tryToSignIn, typed;

const _json = {'content-type': 'application/json'};

http.Response _reply(int status, Object? body) =>
    http.Response(jsonEncode(body), status, headers: _json);

/// A sign-in that waits for a code for [seconds].
http.Response _waits({int seconds = 300}) => _reply(202, {
  'pending': 'opaque-1',
  'methods': ['totp', 'recovery_code'],
  'expires_in': seconds,
});

int _methodsAsked(Api api) =>
    api.requests.where((r) => r.url.path == '/v1/auth/methods').length;

/// The password step, then the code step with [answer] for the code.
Future<MissionBoard> _toTheCode(
  WidgetTester tester,
  Api api,
  http.Response Function() answer,
) async {
  final answers = [_waits, answer];
  api.login = () => answers.removeAt(0)();
  final board = await open(tester, api, desktop);
  await tryToSignIn(tester, 'ada', 'hunter2');
  expect(board.pendingSignIn, 'opaque-1');
  await tester.enterText(find.byType(TextField).first, '000000');
  await tester.pump();
  await tester.tap(find.text('Continue'));
  await tester.pumpAndSettle();
  return board;
}

class _Clock {
  DateTime at = DateTime(2026, 12, 23, 12);
  DateTime now() => at;
}

void main() {
  group('a sign-in that is gone', () {
    testWidgets(
      'ended goes back to the start with a notice, the token dropped',
      (tester) async {
        final api = Api();
        final board = await _toTheCode(
          tester,
          api,
          () => _reply(401, {'reason': 'ended'}),
        );
        expect(board.pendingSignIn, isNull);
        expect(find.text('Password'), findsOneWidget);
        expect(
          find.text('This sign in has ended. Start again.'),
          findsOneWidget,
        );
        // The start asked the gateway for its methods again.
        expect(_methodsAsked(api), 2);
        expect(board.accessToken, isNull);
      },
    );

    testWidgets(
      'a wrong code that says so is told from one that says nothing',
      (tester) async {
        final api = Api();
        final board = await _toTheCode(
          tester,
          api,
          () => _reply(401, {'reason': 'failed'}),
        );
        expect(board.pendingSignIn, 'opaque-1');
        expect(find.text('That code did not work.'), findsOneWidget);
        expect(find.textContaining('or the sign-in ran out'), findsNothing);
        expect(find.byType(TextField), findsOneWidget);
      },
    );

    testWidgets(
      'a refusal with no reason keeps today\'s sentence and the step',
      (tester) async {
        final api = Api();
        final board = await _toTheCode(
          tester,
          api,
          () => http.Response('', 401),
        );
        expect(board.pendingSignIn, 'opaque-1');
        expect(
          find.text(
            'That code did not work, or the sign-in ran out. Try again, or start again.',
          ),
          findsOneWidget,
        );
      },
    );

    testWidgets('the time that runs out goes back to the start and says so', (
      tester,
    ) async {
      final clock = _Clock();
      ooClock = clock.now;
      addTearDown(() => ooClock = DateTime.now);
      final api = Api()..login = () => _waits(seconds: 30);
      final board = await open(tester, api, desktop);
      await tryToSignIn(tester, 'ada', 'hunter2');
      expect(board.pendingSignIn, 'opaque-1');
      expect(find.text('Password'), findsNothing);

      clock.at = clock.at.add(const Duration(seconds: 31));
      await tester.pump(const Duration(seconds: 31));
      await tester.pumpAndSettle();

      expect(board.pendingSignIn, isNull);
      expect(find.text('Password'), findsOneWidget);
      expect(
        find.text('The time to finish signing in ran out. Start again.'),
        findsOneWidget,
      );
      expect(typed(tester, 1), isEmpty);
      expect(api.sent('/v1/auth/logout'), isNull);
    });

    testWidgets('a page loaded in the middle of a step takes it back', (
      tester,
    ) async {
      final api = Api();
      final board =
          MissionBoard(
              apiOrigin: Uri.parse('https://ai6.example'),
              pollInterval: null,
              client: MockClient(api.handle),
            )
            ..pendingSignIn = 'opaque-1'
            ..pendingMethods = const ['totp']
            ..pendingEnds = ooClock().add(const Duration(minutes: 5));
      addTearDown(board.dispose);
      tester.view.physicalSize = desktop;
      tester.view.devicePixelRatio = 1;
      addTearDown(tester.view.reset);
      await tester.pumpWidget(
        OuterOfficeApp(board: board, desktopWindows: false),
      );
      await tester.pumpAndSettle();
      expect(find.byKey(const ValueKey('sign-in-secret-totp')), findsOneWidget);
      expect(find.text('Password'), findsNothing);
      expect(_methodsAsked(api), 0);
    });
  });

  group('a gateway that cannot be reached', () {
    testWidgets('at the start says so and asks again on Try again', (
      tester,
    ) async {
      final api = Api();
      var up = false;
      tester.view.physicalSize = desktop;
      tester.view.devicePixelRatio = 1;
      addTearDown(tester.view.reset);
      final board = MissionBoard(
        apiOrigin: Uri.parse('https://ai6.example'),
        pollInterval: null,
        client: MockClient((request) async {
          if (!up) throw http.ClientException('connection refused');
          return api.handle(request);
        }),
      );
      addTearDown(board.dispose);
      await tester.pumpWidget(
        OuterOfficeApp(board: board, desktopWindows: false),
      );
      await tester.pumpAndSettle();
      expect(
        find.text('Could not connect to Universal Exports.'),
        findsOneWidget,
      );
      expect(find.byType(TextField), findsNothing);

      up = true;
      await tester.tap(find.text('Try again'));
      await tester.pumpAndSettle();
      expect(find.byType(TextField), findsNWidgets(2));
    });

    testWidgets('during a try keeps the account, drops the secret, and a retry '
        'goes through', (tester) async {
      final api = Api();
      var calls = 0;
      api.login = () {
        calls++;
        if (calls == 1) throw http.ClientException('connection refused');
        return _reply(201, {'token': 'user-token'});
      };
      final board = await open(tester, api, desktop);
      await tryToSignIn(tester, 'ada', 'hunter2');
      expect(
        find.text('Could not connect to Universal Exports.'),
        findsOneWidget,
      );
      expect(typed(tester, 0), 'ada');
      expect(typed(tester, 1), isEmpty);
      expect(board.accessToken, isNull);

      await tester.enterText(find.byType(TextField).at(1), 'hunter2');
      await tester.pump();
      await tester.tap(find.text('Continue'));
      await tester.pumpAndSettle();
      expect(board.accessToken, 'user-token');
    });

    testWidgets('a gateway that errors says who to ask and keeps the account', (
      tester,
    ) async {
      final api = Api()..login = () => http.Response('', 503);
      await open(tester, api, desktop);
      await tryToSignIn(tester, 'ada', 'hunter2');
      expect(
        find.textContaining('could not check the sign-in'),
        findsOneWidget,
      );
      expect(typed(tester, 0), 'ada');
      expect(typed(tester, 1), isEmpty);
    });
  });

  group('the methods', () {
    testWidgets(
      'a gateway that names only a method this app does not know says '
      'so',
      (tester) async {
        await open(tester, Api(methods: const ['saml']), desktop);
        expect(find.byType(TextField), findsNothing);
        expect(
          find.textContaining('cannot use the way of signing in'),
          findsOneWidget,
        );
        expect(find.textContaining('no sign-in set up'), findsNothing);
      },
    );

    testWidgets('a method it does not know beside one it does is dropped', (
      tester,
    ) async {
      await open(tester, Api(methods: const ['saml', 'password']), desktop);
      expect(find.byType(TextField), findsNWidgets(2));
      expect(
        find.byKey(const ValueKey('sign-in-tab-password')),
        findsNothing,
        reason: 'one method is no choice of tabs',
      );
    });

    testWidgets('the proxy is its own tab beside a certificate, each with its '
        'own call', (tester) async {
      final api = Api(methods: const ['proxy', 'certificate']);
      final board = await open(tester, api, desktop);
      expect(find.byKey(const ValueKey('sign-in-tab-proxy')), findsOneWidget);
      expect(
        find.byKey(const ValueKey('sign-in-tab-certificate')),
        findsOneWidget,
      );

      await tester.tap(find.byKey(const ValueKey('sign-in-tab-certificate')));
      await tester.pumpAndSettle();
      await tester.tap(find.text('Continue with organization sign-in'));
      await tester.pumpAndSettle();
      expect(
        api.sent('/v1/auth/login'),
        isNull,
        reason: 'the gateway has no certificate method of its own',
      );
      expect(
        find.text('This way of signing in is not offered here.'),
        findsOneWidget,
      );

      await tester.tap(find.byKey(const ValueKey('sign-in-tab-proxy')));
      await tester.pumpAndSettle();
      await tester.tap(find.text('Continue with organization sign-in'));
      await tester.pumpAndSettle();
      expect(jsonDecode(api.sent('/v1/auth/login')!.body), isEmpty);
      expect(board.accessToken, 'user-token');
    });

    testWidgets('a refused proxy sign-in of any status points at the proxy', (
      tester,
    ) async {
      final api = Api(methods: const ['proxy'])
        ..login = () => http.Response('no', 404);
      await open(tester, api, desktop);
      await tester.tap(find.text('Continue with organization sign-in'));
      await tester.pumpAndSettle();
      expect(
        find.textContaining('authenticated organization proxy'),
        findsOneWidget,
      );
    });
  });

  group('what the page keeps', () {
    testWidgets('no password, code or token is in the page after a try, a step '
        'or a sign-in', (tester) async {
      String dump() => tester.binding.rootElement!.toStringDeep();
      final api = Api();
      final answers = [
        http.Response('', 401),
        _waits,
        () => _reply(401, {'reason': 'failed'}),
        () => _reply(201, {'token': 'user-token'}),
      ];
      api.login = () {
        final next = answers.removeAt(0);
        return next is http.Response
            ? next
            : (next as http.Response Function())();
      };
      final board = await open(tester, api, desktop);
      await tryToSignIn(tester, 'ada', 'hunter2');
      expect(dump(), isNot(contains('hunter2')));
      await tryToSignIn(tester, 'ada', 'hunter3');
      expect(dump(), isNot(contains('hunter3')));
      expect(dump(), isNot(contains('opaque-1')));
      await tester.enterText(find.byType(TextField).first, '424242');
      await tester.pump();
      await tester.tap(find.text('Continue'));
      await tester.pumpAndSettle();
      expect(dump(), isNot(contains('424242')));
      expect(dump(), isNot(contains('opaque-1')));
      await tester.enterText(find.byType(TextField).first, '515151');
      await tester.pump();
      await tester.tap(find.text('Continue'));
      await tester.pumpAndSettle();
      expect(board.accessToken, 'user-token');
      expect(dump(), isNot(contains('515151')));
      expect(dump(), isNot(contains('user-token')));
    });
  });

  group('the passkey on a desktop', () {
    PasskeyRequest request({String? rpId = 'ai6.example'}) =>
        PasskeyRequest(challenge: 'c2VlZA', rpId: rpId);

    GatewayPasskeys passkeys(
      Uri origin, {
      bool web = false,
      TargetPlatform platform = TargetPlatform.windows,
      _Device? device,
    }) => GatewayPasskeys(
      device ?? _Device(),
      origin,
      web: web,
      platform: platform,
    );

    /// What the sign-in says of a gateway at [origin] that asks for a passkey of [rpId], and what
    /// Windows was asked.
    Future<(SignInAnswer, List<WebAuthnGetRequest>)> signIn(
      String origin,
      String rpId,
    ) async {
      final windows = <WebAuthnGetRequest>[];
      final board = MissionBoard(
        apiOrigin: Uri.parse(origin),
        client: MockClient(
          (asked) async => asked.url.path == '/v1/auth/passkey/challenge'
              ? _reply(200, {
                  'challenge': 'key-1',
                  'options': jsonEncode({'challenge': 'c2VlZA', 'rpId': rpId}),
                })
              : _reply(401, <String, Object?>{}),
        ),
      );
      addTearDown(board.dispose);
      final answer = await OoSignInBackend(board).passkey(
        GatewayPasskeys(
          WindowsPasskeys(
            available: true,
            call: (request) async {
              windows.add(request);
              return WebAuthnAssertion(
                credentialId: Uint8List(1),
                authenticatorData: Uint8List(1),
                signature: Uint8List(1),
              );
            },
          ),
          Uri.parse(origin),
          web: false,
          platform: TargetPlatform.windows,
        ),
      );
      return (answer, windows);
    }

    test('Windows signs the gateway\'s own origin, the port and a parent '
        'domain included', () async {
      final (_, windows) = await signIn(
        'https://oo.example.org:8443',
        'example.org',
      );
      final signed = jsonDecode(utf8.decode(windows.single.clientDataJson));
      expect((signed as Map)['origin'], 'https://oo.example.org:8443');
      expect(windows.single.rpId, 'example.org');
    });

    test('a gateway that asks for a passkey of another site is refused, and '
        'nobody is asked', () async {
      for (final (origin, rpId) in [
        ('https://oo.example.org', 'bank.example'),
        ('https://oo.example.org', 'other.example.org'),
        ('https://oo.example.org', 'my.oo.example.org'),
        ('https://badexample.org', 'example.org'),
        ('https://oo.example.org', 'org'),
        ('https://oo.example.org', ''),
        ('https://oo.example.org', '.example.org'),
        ('https://192.0.2.11', '2.11'),
      ]) {
        final (answer, windows) = await signIn(origin, rpId);
        expect(windows, isEmpty, reason: '$rpId, $origin');
        expect(
          answer,
          isA<SignInDenied>().having((d) => d.reason, 'why', 'passkey_site'),
          reason: '$rpId, $origin',
        );
      }
      for (final (origin, rpId) in [
        ('https://oo.example.org', 'oo.example.org'),
        ('https://gateway', 'gateway'),
      ]) {
        expect((await signIn(origin, rpId)).$2, hasLength(1), reason: rpId);
      }
    });

    test(
      'macOS states its own, so a gateway at another origin is refused before '
      'the person is asked',
      () async {
        final device = _Device();
        final mac = passkeys(
          Uri.parse('https://oo.example.org'),
          platform: TargetPlatform.macOS,
          device: device,
        );
        expect(
          () => mac.get(request(rpId: 'example.org')),
          throwsA(isA<PasskeyOriginRefused>()),
        );
        expect(device.asked, isEmpty);
        await passkeys(
          Uri.parse('https://example.org'),
          platform: TargetPlatform.macOS,
          device: device,
        ).get(request(rpId: 'example.org'));
        expect(device.asked, hasLength(1));
      },
    );

    test('a desktop is offered no passkey over http, a browser decides for '
        'itself', () {
      expect(passkeys(Uri.parse('http://gateway.example')).available, isFalse);
      expect(passkeys(Uri.parse('https://gateway.example')).available, isTrue);
      expect(
        passkeys(Uri.parse('http://gateway.example'), web: true).available,
        isTrue,
      );
    });

    test('a browser\'s request goes on as it came', () async {
      final device = _Device();
      await passkeys(
        Uri.parse('https://gateway.example'),
        web: true,
        device: device,
      ).get(request());
      expect(device.asked.single.origin, isNull);
    });
  });
}

class _Device implements PasskeyAuthenticator {
  final asked = <PasskeyRequest>[];

  @override
  bool get available => true;

  @override
  Future<PasskeyAssertion> get(PasskeyRequest request) async {
    asked.add(request);
    return const PasskeyAssertion(
      id: 'a',
      rawId: 'a',
      authenticatorData: 'a',
      clientDataJson: 'a',
      signature: 'a',
    );
  }
}
