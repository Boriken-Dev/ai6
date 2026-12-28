// Signing in with the computer's ticket, on the sign-in page: when it is tried by itself, what a
// try comes to, and what the button does.
import 'dart:async';
import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:http/testing.dart';
import 'package:material_ui/material_ui.dart';
import 'package:outer_office/main.dart';
import 'package:outer_office/settings/oo_config.dart';
import 'package:outer_office/shell/sign_in_page.dart';
import 'package:outer_office/sso/negotiator.dart';
import 'package:outer_office/sso/single_sign_on.dart';
import 'package:shared_preferences/shared_preferences.dart';

import 'sign_in_test.dart' show Api, desktop, phone, tryToSignIn;

const _json = {'content-type': 'application/json'};
const _button = "Use this computer's account";
const _both = ['password', 'negotiate'];

http.Response _reply(
  int status,
  Object? body, [
  Map<String, String> more = const {},
]) => http.Response(jsonEncode(body), status, headers: {..._json, ...more});

http.Response _token() => _reply(201, {'token': 'ticket-token'});
http.Response _refused() => _reply(401, {'reason': 'failed'});

/// The gateway's own challenge, as a browser that does not trust the site leaves it.
http.Response _challenge() =>
    _reply(401, {'error': 'x'}, {'www-authenticate': 'Negotiate'});

/// A computer whose tries come to [answers], one after another, the last again and again.
class _Computer extends Negotiator {
  _Computer(this.answers, {this.mayPrompt = false, this.sends = true});

  final List<FutureOr<http.Response> Function()> answers;
  final bool sends;
  final pending = <String?>[];

  int get tries => pending.length;

  @override
  final bool mayPrompt;

  @override
  bool usable(Uri api) => sends;

  @override
  Future<http.Response> signIn(
    http.Client client,
    Uri api, {
    String? pending,
  }) async {
    this.pending.add(pending);
    return await (answers.length > 1 ? answers.removeAt(0) : answers.first)();
  }
}

Future<MissionBoard> _open(
  WidgetTester tester,
  Api api,
  _Computer computer, {
  SignInByTicket when = SignInByTicket.auto,
  SignOutMark? mark,
  http.Client? client,
  Size size = desktop,
  bool resume = false,
}) async {
  tester.view.physicalSize = size;
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.reset);
  final board = MissionBoard(
    apiOrigin: Uri.parse('https://ai6.example'),
    pollInterval: null,
    client: client ?? MockClient(api.handle),
    singleSignOn: SingleSignOn(
      negotiator: computer,
      when: when,
      mark: mark ?? MemoryMark(),
    ),
  );
  addTearDown(board.dispose);
  if (resume) unawaited(board.resumeSignIn());
  await tester.pumpWidget(
    OuterOfficeApp(key: UniqueKey(), board: board, desktopWindows: false),
  );
  await tester.pumpAndSettle();
  return board;
}

/// Presses the button, on its tab where there are several ways.
Future<void> _press(WidgetTester tester) async {
  final tab = find.byKey(const ValueKey('sign-in-tab-proxy'));
  if (tab.evaluate().isNotEmpty) {
    await tester.tap(tab);
    await tester.pumpAndSettle();
  }
  await tester.tap(find.text(_button));
  await tester.pumpAndSettle();
}

void main() {
  setUp(() => SharedPreferences.setMockInitialValues({}));

  testWidgets(
    'a ticket the gateway takes shows the board with nothing pressed',
    (tester) async {
      final computer = _Computer([_token]);
      final api = Api(methods: _both);
      final board = await _open(tester, api, computer);
      expect(board.accessToken, 'ticket-token');
      expect(find.byType(SignInPage), findsNothing);
      expect(find.text('Command overview'), findsWidgets);
      expect(computer.tries, 1);
      expect(api.sent('/v1/auth/login'), isNull);
    },
  );

  for (final (what, answer) in [
    ('refuses', _refused),
    ('does not judge', () => _reply(503, {'error': 'x'})),
    ('does not answer', () => throw http.ClientException('down')),
    ('cannot be sent', () => throw NegotiateFailure.noTicket),
  ]) {
    testWidgets('a ticket the gateway $what leaves the ordinary form, says '
        'nothing and is not tried again', (tester) async {
      final computer = _Computer([answer]);
      final board = await _open(tester, Api(methods: _both), computer);
      expect(find.byType(TextField), findsNWidgets(2));
      final notice = find.descendant(
        of: find.byKey(const ValueKey('sign-in-notice')),
        matching: find.byType(Text),
      );
      expect([
        for (final text in tester.widgetList<Text>(notice)) text.data ?? '',
      ], everyElement(isEmpty));
      board.notifyListeners();
      await tester.pumpAndSettle();
      expect(computer.tries, 1);
      expect(board.accessToken, isNull);
    });
  }

  testWidgets('the button says why its try failed, and a later one signs in', (
    tester,
  ) async {
    final computer = _Computer([_refused, _refused, _token]);
    final board = await _open(tester, Api(methods: _both), computer);
    await _press(tester);
    expect(
      find.textContaining("did not accept this computer's account"),
      findsOneWidget,
    );
    await _press(tester);
    expect(board.accessToken, 'ticket-token');
    expect(computer.tries, 3);
  });

  for (final (answer, says) in [
    (_challenge, 'only for sites it is told to trust'),
    (() => throw NegotiateFailure.noTicket, "your organization's domain"),
    (() => throw NegotiateFailure.unproven, 'did not prove that it is'),
    (
      () => _reply(403, {'error': 'x', 'reason': 'not_offered'}),
      'not offered here',
    ),
  ]) {
    testWidgets('a pressed try that fails says "$says"', (tester) async {
      await _open(tester, Api(methods: _both), _Computer([answer]));
      await _press(tester);
      expect(find.textContaining(says), findsOneWidget);
    });
  }

  testWidgets('a session that resumes comes before a ticket', (tester) async {
    tester.view.physicalSize = desktop;
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    final api = Api(methods: _both);
    final computer = _Computer([_token]);
    final resumed = Completer<http.Response>();
    final board = MissionBoard(
      apiOrigin: Uri.parse('https://ai6.example'),
      pollInterval: null,
      client: MockClient(
        (request) => request.url.path == '/v1/auth/resume'
            ? resumed.future
            : api.handle(request),
      ),
      singleSignOn: SingleSignOn(negotiator: computer, mark: MemoryMark()),
    );
    addTearDown(board.dispose);
    unawaited(board.resumeSignIn());
    await tester.pumpWidget(
      OuterOfficeApp(board: board, desktopWindows: false),
    );
    for (var i = 0; i < 5; i++) {
      await tester.pump(const Duration(milliseconds: 100));
    }
    expect(computer.tries, 0, reason: 'the gateway has not answered yet');
    resumed.complete(_reply(201, {'token': 'resumed-token'}));
    await tester.pumpAndSettle();
    expect(board.accessToken, 'resumed-token');
    expect(computer.tries, 0);
  });

  testWidgets('a session there is none of leaves the ticket to be tried', (
    tester,
  ) async {
    final api = Api(methods: _both);
    final computer = _Computer([_token]);
    final board = await _open(
      tester,
      api,
      computer,
      resume: true,
      client: MockClient(
        (request) async => request.url.path == '/v1/auth/resume'
            ? http.Response('', 401)
            : api.handle(request),
      ),
    );
    expect(board.accessToken, 'ticket-token');
    expect(computer.tries, 1);
  });

  testWidgets(
    'after a sign-out nothing is tried by itself, a page loaded again '
    'included, until the button is pressed',
    (tester) async {
      final api = Api(methods: _both);
      final computer = _Computer([_token]);
      final mark = MemoryMark();
      final board = await _open(tester, api, computer, mark: mark);
      await board.logout();
      await tester.pumpAndSettle();
      expect(find.byType(SignInPage), findsOneWidget);
      expect(computer.tries, 1);

      final again = await _open(tester, api, computer, mark: mark);
      expect(find.byType(SignInPage), findsOneWidget);
      expect(computer.tries, 1, reason: 'the tab still knows of the sign-out');

      await _press(tester);
      expect(again.accessToken, 'ticket-token');
      expect(computer.tries, 2);
      expect(mark.isSet, isFalse);
    },
  );

  testWidgets('a sign-in the gateway ended is not made again by itself', (
    tester,
  ) async {
    final api = Api(methods: _both)..boardStatus = 401;
    final computer = _Computer([_token]);
    final board = await _open(tester, api, computer);
    expect(board.accessToken, isNull);
    expect(find.textContaining('Your sign-in ended'), findsOneWidget);
    expect(computer.tries, 1);
  });

  testWidgets('off never tries and has no button', (tester) async {
    final computer = _Computer([_token]);
    await _open(
      tester,
      Api(methods: _both),
      computer,
      when: SignInByTicket.off,
    );
    expect(computer.tries, 0);
    expect(find.byType(TextField), findsNWidgets(2));
    expect(find.byKey(const ValueKey('sign-in-tab-proxy')), findsNothing);
  });

  testWidgets('after_success tries only where the button has worked', (
    tester,
  ) async {
    final api = Api(methods: _both);
    final computer = _Computer([_token]);
    const when = SignInByTicket.afterSuccess;
    await _open(tester, api, computer, when: when);
    expect(computer.tries, 0);
    await _press(tester);
    expect(computer.tries, 1);
    final board = await _open(tester, api, computer, when: when);
    expect(computer.tries, 2);
    expect(board.accessToken, 'ticket-token');
  });

  testWidgets('a browser that may have asked for a password is not tried again '
      'on the next load, until the button has worked', (tester) async {
    final api = Api(methods: _both);
    final computer = _Computer([_challenge, _token], mayPrompt: true);
    await _open(tester, api, computer);
    expect(computer.tries, 1);
    await _open(tester, api, computer);
    expect(computer.tries, 1);
    await _press(tester);
    expect(computer.tries, 2);
    await _open(tester, api, computer);
    expect(computer.tries, 3);
  });

  testWidgets('a build that can send no ticket has no button, and says so when '
      'there is no other way', (tester) async {
    final computer = _Computer([_token], sends: false);
    await _open(tester, Api(methods: _both), computer);
    expect(find.byKey(const ValueKey('sign-in-tab-proxy')), findsNothing);
    await _open(tester, Api(methods: const ['negotiate']), computer);
    expect(
      find.textContaining('cannot use the way of signing in'),
      findsOneWidget,
    );
    expect(computer.tries, 0);
  });

  testWidgets(
    'beside the organization\'s proxy each button makes its own call',
    (tester) async {
      final api = Api(methods: const ['proxy', 'negotiate']);
      final computer = _Computer([_refused]);
      await _open(tester, api, computer);
      await tester.tap(find.byKey(const ValueKey('sign-in-tab-certificate')));
      await tester.pumpAndSettle();
      await tester.tap(find.text(_button));
      await tester.pumpAndSettle();
      expect(computer.tries, 2);
      expect(api.sent('/v1/auth/login'), isNull);
      await tester.tap(find.byKey(const ValueKey('sign-in-tab-proxy')));
      await tester.pumpAndSettle();
      await tester.tap(find.text('Continue with organization sign-in'));
      await tester.pumpAndSettle();
      expect(computer.tries, 2);
      expect(api.sent('/v1/auth/login'), isNotNull);
    },
  );

  group('a step after the ticket', () {
    http.Response waits(List<String> methods) => _reply(202, {
      'pending': 'waiting-1',
      'methods': methods,
      'expires_in': 300,
    });

    testWidgets('a password names the account again', (tester) async {
      final api = Api(methods: _both);
      final computer = _Computer([
        () => waits(['password']),
      ]);
      final board = await _open(tester, api, computer);
      expect(find.textContaining('asks for your password too'), findsOneWidget);
      expect(find.byType(TextField), findsNWidgets(2));
      await tryToSignIn(tester, 'alice', 'pw');
      expect(jsonDecode(api.sent('/v1/auth/login')!.body), {
        'pending': 'waiting-1',
        'method': 'password',
        'name': 'alice',
        'secret': 'pw',
      });
      expect(board.accessToken, 'user-token');
    });

    testWidgets('a code is asked for as after a password', (tester) async {
      final api = Api(methods: _both);
      final computer = _Computer([
        () => waits(['totp']),
      ]);
      await _open(tester, api, computer);
      expect(find.byType(TextField), findsOneWidget);
      await tester.enterText(find.byType(TextField), '123456');
      await tester.pump();
      await tester.tap(find.text('Continue'));
      await tester.pumpAndSettle();
      expect(jsonDecode(api.sent('/v1/auth/login')!.body), {
        'pending': 'waiting-1',
        'method': 'totp',
        'secret': '123456',
      });
    });

    testWidgets('starting again does not send another ticket by itself', (
      tester,
    ) async {
      final computer = _Computer([
        () => waits(['totp']),
      ]);
      final board = await _open(tester, Api(methods: _both), computer);
      await tester.tap(find.text('Start again'));
      await tester.pumpAndSettle();
      expect(board.pendingSignIn, isNull);
      expect(find.text('Password'), findsWidgets);
      expect(computer.tries, 1);
    });

    testWidgets('a ticket after a password belongs to the sign-in that waits', (
      tester,
    ) async {
      final api = Api()..login = () => waits(['negotiate']);
      final computer = _Computer([_token]);
      final board = await _open(tester, api, computer);
      expect(computer.tries, 0, reason: 'the first step does not offer it');
      await tryToSignIn(tester, 'alice', 'pw');
      await _press(tester);
      expect(computer.pending, ['waiting-1']);
      expect(board.accessToken, 'ticket-token');
    });
  });

  testWidgets('a phone shows the button and its words', (tester) async {
    await _open(
      tester,
      Api(methods: _both),
      _Computer([_refused]),
      size: phone,
    );
    await tester.tap(find.byKey(const ValueKey('sign-in-picker')));
    await tester.pumpAndSettle();
    await tester.tap(find.text('This computer').last);
    await tester.pumpAndSettle();
    expect(find.text(_button), findsOneWidget);
    expect(find.textContaining('signed in to this computer'), findsOneWidget);
    expect(tester.takeException(), isNull);
  });

  test('the settings are read, and another word is refused', () {
    OoConfig read(Map<String, Object?> unex) =>
        OoConfig.fromDocument({'unex': unex});
    expect(read({}).negotiate, SignInByTicket.auto);
    expect(read({}).spn, isNull);
    final set = read({'negotiate': 'after_success', 'spn': 'HTTP/a.example'});
    expect(set.negotiate, SignInByTicket.afterSuccess);
    expect(set.spn, 'HTTP/a.example');
    expect(read({'negotiate': 'off'}).negotiate, SignInByTicket.off);
    expect(
      () => read({'negotiate': 'after-success'}),
      throwsA(
        isFormatException.having(
          (error) => error.message,
          'message',
          contains('unex.negotiate'),
        ),
      ),
    );
  });

  test(
    'a browser sends an empty body, or the sign-in that waits, and only over '
    'https',
    () async {
      final sent = <http.Request>[];
      final client = MockClient((request) async {
        sent.add(request);
        return _challenge();
      });
      const browser = BrowserNegotiator();
      final api = Uri.parse('https://ai6.example');
      await browser.signIn(client, api);
      await browser.signIn(client, api, pending: 'waiting-1');
      expect(sent.first.url.path, '/v1/auth/negotiate');
      expect(sent.first.method, 'POST');
      expect(sent.map((one) => jsonDecode(one.body)), [
        isEmpty,
        {'pending': 'waiting-1'},
      ]);
      expect(browser.usable(api), isTrue);
      expect(browser.usable(Uri.parse('http://ai6.example')), isFalse);
    },
  );
}
