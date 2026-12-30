// The app on Android: the gateway's address, the kept token, Back, and what is not offered.
import 'dart:convert';

import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:http/testing.dart';
import 'package:material_ui/material_ui.dart';
import 'package:outer_office/main.dart';
import 'package:outer_office/platform/oo_platform.dart';
import 'package:outer_office/settings/gateway_address.dart';
import 'package:outer_office/settings/platform_trust_io.dart';
import 'package:outer_office/settings/token_store.dart';
import 'package:outer_office/shell/gateway_app.dart';
import 'package:outer_office/shell/sign_in_page.dart';
import 'package:outer_office/shell/overview_page.dart';
import 'package:shared_preferences/shared_preferences.dart';

import 'sign_in_test.dart' show Api, phone, tryToSignIn;

class _Tokens implements TokenStore {
  _Tokens([this.token]);

  String? token;

  @override
  Future<String?> read(Uri origin) async => token;

  @override
  Future<void> write(Uri origin, String value) async => token = value;

  @override
  Future<void> delete() async => token = null;
}

const _certificateError =
    'HandshakeException: Handshake error in client (OS Error: '
    'CERTIFICATE_VERIFY_FAILED: unable to get local issuer certificate)';

void _size(WidgetTester tester) {
  tester.view.physicalSize = phone;
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.reset);
}

MissionBoard _board(
  Api api,
  TokenStore tokens, {
  VoidCallback? changeGateway,
  Future<http.Response> Function(http.Request)? handle,
}) => MissionBoard(
  apiOrigin: Uri.parse('https://ai6.example'),
  pollInterval: null,
  tokenStore: tokens,
  changeGateway: changeGateway,
  client: MockClient(handle ?? api.handle),
);

Future<void> _show(WidgetTester tester, MissionBoard board) async {
  _size(tester);
  addTearDown(board.dispose);
  await tester.pumpWidget(OuterOfficeApp(board: board, desktopWindows: false));
  await tester.pumpAndSettle();
}

const _issuer = '/C=US/O=Example/CN=Example Root CA';

void main() {
  setUp(() {
    final asked = certificateIssuer;
    certificateIssuer = (_) async => _issuer;
    addTearDown(() => certificateIssuer = asked);
  });

  test('a refused certificate names its issuer and where to add it', () {
    OoPlatform.current = OoPlatform.android;
    addTearDown(() => OoPlatform.current = OoPlatform.desktop);
    final words = certificateRefusedWords(_issuer);
    expect(words, contains('issued by "Example Root CA"'));
    expect(words, contains('CA certificate'));
    expect(certificateRefusedWords(), isNot(contains('issued by')));
  });

  test('the trust store is given to the connections, one at a time', () async {
    TestWidgetsFlutterBinding.ensureInitialized();
    final messenger =
        TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger;
    Object? Function() answer = () => [
      Uint8List.fromList([1, 2, 3]),
      'not a certificate',
      Uint8List.fromList(List.filled(100, 7)),
    ];
    messenger.setMockMethodCallHandler(trustChannel, (_) async => answer());
    addTearDown(() => messenger.setMockMethodCallHandler(trustChannel, null));
    final taken = <String>[];
    await trustPlatformCertificates(
      add: (pem) => taken.add(String.fromCharCodes(pem)),
    );
    expect(taken, hasLength(2));
    expect(
      taken.first,
      '-----BEGIN CERTIFICATE-----\nAQID\n-----END CERTIFICATE-----\n',
    );
    expect(taken.last.split('\n')[1], hasLength(64));
    // The real context refuses these, and that is left out rather than thrown.
    await trustPlatformCertificates();
    answer = () => throw PlatformException(code: 'trust');
    await trustPlatformCertificates();
  });

  test('an address is taken as an origin, https unless it says otherwise', () {
    for (final (typed, origin) in [
      ('gateway.example.org', 'https://gateway.example.org'),
      (' https://gateway.example.org/ ', 'https://gateway.example.org'),
      ('10.0.0.5:7082', 'https://10.0.0.5:7082'),
      ('http://10.0.0.5:7082', 'http://10.0.0.5:7082'),
    ]) {
      expect(parseGatewayAddress(typed).origin.toString(), origin);
    }
    for (final typed in [
      '',
      'ftp://gateway.example.org',
      'https://person@gateway.example.org',
      'https://gateway.example.org/ui',
      'https://gateway.example.org?a=1',
      'two words',
    ]) {
      final answer = parseGatewayAddress(typed);
      expect(answer.origin, isNull, reason: typed);
      expect(answer.problem, isNotNull, reason: typed);
    }
  });

  test(
    'the keystore gives a token only to the gateway it was kept for',
    () async {
      TestWidgetsFlutterBinding.ensureInitialized();
      String? kept;
      final messenger =
          TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger;
      messenger.setMockMethodCallHandler(KeystoreTokenStore.channel, (
        call,
      ) async {
        if (call.method == 'write') kept = call.arguments as String;
        if (call.method == 'delete') kept = null;
        return call.method == 'read' ? kept : null;
      });
      addTearDown(
        () => messenger.setMockMethodCallHandler(
          KeystoreTokenStore.channel,
          null,
        ),
      );
      const store = KeystoreTokenStore();
      final origin = Uri.parse('https://ai6.example');
      await store.write(origin, 'a-token');
      expect(await store.read(origin), 'a-token');
      expect(await store.read(Uri.parse('https://other.example')), isNull);
      await store.delete();
      expect(await store.read(origin), isNull);
    },
  );

  testWidgets('a sign-in keeps its token, and signing out forgets it', (
    tester,
  ) async {
    final tokens = _Tokens();
    final board = _board(Api(), tokens);
    await _show(tester, board);
    await tryToSignIn(tester, 'operator', 'hunter2');
    expect(tokens.token, 'user-token');
    await board.logout();
    await tester.pumpAndSettle();
    expect(tokens.token, isNull);
  });

  testWidgets('a kept token is renewed and signs in without a password', (
    tester,
  ) async {
    final api = Api();
    final tokens = _Tokens('kept-token');
    final board = _board(
      api,
      tokens,
      handle: (request) async {
        final answer = await api.handle(request);
        return request.url.path == '/v1/auth/renew'
            ? http.Response('{}', 200)
            : answer;
      },
    );
    await board.restoreSignIn();
    await _show(tester, board);
    expect(
      api.sent('/v1/auth/renew')!.headers['authorization'],
      'Bearer kept-token',
    );
    expect(board.accessToken, 'kept-token');
    expect(find.byType(SignInPage), findsNothing);
  });

  testWidgets('only a 401 forgets a kept token', (tester) async {
    for (final (status, left) in [(401, null), (503, 'kept-token')]) {
      final tokens = _Tokens('kept-token');
      final board = _board(
        Api(),
        tokens,
        handle: (_) async => http.Response('', status),
      );
      addTearDown(board.dispose);
      await board.restoreSignIn();
      expect(board.accessToken, isNull);
      expect(tokens.token, left, reason: '$status');
    }
  });

  testWidgets('a certificate the device does not trust is said as that', (
    tester,
  ) async {
    final board = _board(
      Api(),
      _Tokens(),
      handle: (_) async => throw Exception(_certificateError),
    );
    await _show(tester, board);
    expect(find.text(certificateRefusedWords(_issuer)), findsOneWidget);
  });

  testWidgets('the sign-in page offers to change the gateway', (tester) async {
    var changed = 0;
    final board = _board(Api(), _Tokens(), changeGateway: () => changed++);
    await _show(tester, board);
    await tester.tap(find.byKey(const ValueKey('change-gateway')));
    expect(changed, 1);
    expect(tester.takeException(), isNull);
  });

  testWidgets('the address is asked once, tried, and kept', (tester) async {
    _size(tester);
    SharedPreferences.setMockInitialValues({});
    final preferences = await SharedPreferences.getInstance();
    final opened = <Uri>[];
    Widget app() => GatewayApp(
      key: UniqueKey(),
      preferences: preferences,
      tokens: _Tokens(),
      client: () => MockClient((request) async {
        if (request.url.host == 'bad.example') {
          throw Exception(_certificateError);
        }
        return http.Response(jsonEncode({'methods': <String>[]}), 200);
      }),
      board: (origin, tokens, change) async {
        opened.add(origin);
        return MissionBoard(
          apiOrigin: origin,
          pollInterval: null,
          tokenStore: tokens,
          changeGateway: change,
          client: MockClient(Api().handle),
        );
      },
    );
    await tester.pumpWidget(app());
    await tester.pumpAndSettle();
    final field = find.byKey(const ValueKey('gateway-address'));

    await tester.enterText(field, 'bad.example');
    await tester.tap(find.text('Continue'));
    await tester.pumpAndSettle();
    expect(find.text(certificateRefusedWords(_issuer)), findsOneWidget);
    expect(opened, isEmpty);

    // Not encrypted: said once, then taken.
    await tester.enterText(field, 'http://ai6.example');
    await tester.tap(find.text('Continue'));
    await tester.pumpAndSettle();
    expect(find.textContaining('not encrypted'), findsOneWidget);
    expect(opened, isEmpty);
    await tester.tap(find.text('Continue'));
    await tester.pumpAndSettle();
    expect(opened, [Uri.parse('http://ai6.example')]);
    expect(find.byType(SignInPage), findsOneWidget);

    await tester.pumpWidget(app());
    await tester.pumpAndSettle();
    expect(opened.length, 2);
    expect(field, findsNothing);

    await tester.tap(find.byKey(const ValueKey('change-gateway')));
    await tester.pumpAndSettle();
    expect(field, findsOneWidget);
    expect(preferences.getString(GatewayApp.addressKey), isNull);
    expect(tester.takeException(), isNull);
  });

  testWidgets('Back returns to the page before, and then leaves the app', (
    tester,
  ) async {
    final board = _board(Api(), _Tokens());
    await _show(tester, board);
    await tryToSignIn(tester, 'operator', 'hunter2');
    Future<bool> back() async {
      final handled = await tester.binding.handlePopRoute();
      await tester.pumpAndSettle();
      return handled;
    }

    expect(find.byType(OverviewPage), findsOneWidget);
    await tester.tap(find.text('Missions').last);
    await tester.pumpAndSettle();
    expect(find.byType(OverviewPage), findsNothing);
    await back();
    expect(find.byType(OverviewPage), findsOneWidget);
    expect(tester.takeException(), isNull);
  });
}
