import 'package:flutter/rendering.dart';
import 'package:material_ui/material_ui.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:outer_office/pools/add_account.dart';

import 'account_sign_in_fake.dart';
import 'pools_test.dart' show account;
import 'work_views_test.dart' show openAt;

Finder _key(String key) => find.byKey(Key(key));

/// The page's Add account: its words where it floats, its name where the bar draws the icon.
Finder _add() => find.byTooltip('Add account').evaluate().isNotEmpty
    ? find.byTooltip('Add account')
    : find.text('Add account');

void main() {
  Future<FakeAccounts> open(
    WidgetTester tester, {
    FakeAccounts? gateway,
    String at = '/pools',
    Size size = const Size(1280, 900),
  }) async {
    final fake = gateway ?? FakeAccounts();
    final board = await fake.signedIn();
    addTearDown(board.dispose);
    await openAt(tester, board, at, size: size);
    return fake;
  }

  Future<void> press(WidgetTester tester, Finder what) async {
    // A dialog that waits turns a ring: nothing settles there.
    await tester.ensureVisible(what);
    await tester.pump(const Duration(milliseconds: 400));
    await tester.tap(what);
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 400));
  }

  for (final (name, size) in [
    ('desktop', const Size(1280, 900)),
    ('phone', const Size(360, 740)),
  ]) {
    testWidgets('an account is added from the page at $name width', (
      tester,
    ) async {
      final gateway = await open(tester, size: size);
      expect(find.text('claude'), findsNothing);
      await press(tester, _add());
      await tester.pumpAndSettle();
      await press(tester, _key('login-method subscription'));
      await press(tester, _key('account-start'));

      final stream = gateway.streams.single;
      expect(stream.ask, {
        'ask': 'start',
        'service': 'claude',
        'method': 'subscription',
        'inputs': <String, Object?>{},
        'account': 'claude',
      });
      stream.stands(
        1,
        page: true,
        form: (number: 1, title: 'Paste the code', schema: codeForm),
      );
      await tester.pump();
      await tester.pump();
      expect(find.text(signInUrl), findsOneWidget);
      expect(find.textContaining('goes to the AI6 server'), findsOneWidget);
      await tester.enterText(_key('secret-code'), 'typed-0451');
      await tester.pump();
      stream.stands(
        2,
        said: ['Waiting for the code'],
        page: true,
        form: (number: 1, title: 'Paste the code', schema: codeForm),
      );
      await tester.pump();
      await tester.pump();
      expect(find.text('Waiting for the code'), findsOneWidget);
      await press(tester, _key('sign-in-form-send'));
      expect(stream.heard.last['secrets'], {'code': 'typed-0451'});

      gateway.accounts.add({...account('claude'), 'pool': 'claude'});
      stream.stands(3, stage: 'done');
      await tester.pumpAndSettle();
      await press(tester, _key('account-done'));
      await tester.pumpAndSettle();
      expect(find.text('claude'), findsWidgets);
      expect(find.textContaining('0451'), findsNothing);
      expect(tester.takeException(), isNull);
    });
  }

  testWidgets('More sends what was chosen, from the Operation shown', (
    tester,
  ) async {
    final gateway = await open(tester, at: '/pools?operation_id=G');
    await press(tester, _add());
    await tester.pumpAndSettle();
    await press(tester, _key('login-method subscription'));
    await press(tester, find.text('More'));
    await tester.pumpAndSettle();
    await press(tester, find.text('L'));
    await press(tester, find.text('station-a').last);
    await press(tester, find.text('Also M and the Stations\' charges'));
    await tester.ensureVisible(_key('account-runs'));
    await tester.enterText(_key('account-runs'), '2');
    await tester.pump();
    await press(tester, _key('account-start'));
    expect(gateway.streams.single.ask, {
      'ask': 'start',
      'service': 'claude',
      'method': 'subscription',
      'inputs': <String, Object?>{},
      'account': 'claude',
      'operation': 'G',
      'operations': ['G', 'L'],
      'outside_operations': true,
      'stations': ['station-a'],
      'station': 'station-a',
      'runs': 2,
    });
  });

  testWidgets('an account that needs a person is signed in again', (
    tester,
  ) async {
    final gateway = await open(tester);
    expect(find.textContaining('Run this on a host'), findsNothing);
    await press(tester, find.text('Sign in again'));
    await tester.pumpAndSettle();
    expect(find.text('Sign in to beta'), findsOneWidget);
    expect(find.text('More'), findsNothing);
    await press(tester, _key('account-start'));
    expect(gateway.streams.single.ask, {
      'ask': 'start',
      'service': 'claude',
      'method': 'subscription',
      'inputs': <String, Object?>{},
      'account': 'beta',
      'pool': 'team',
      'again': true,
    });
    gateway.accounts
      ..removeLast()
      ..add(account('beta'));
    gateway.streams.single.stands(
      1,
      pool: 'team',
      account: 'beta',
      stage: 'done',
    );
    await tester.pumpAndSettle();
    await press(tester, _key('account-done'));
    await tester.pumpAndSettle();
    expect(find.text('Sign in again'), findsNothing);
    expect(find.textContaining('Needs you to sign in'), findsNothing);
  });

  testWidgets('a provider\'s refusal of an account needs a person too', (
    tester,
  ) async {
    final gateway = FakeAccounts();
    gateway.accounts
      ..clear()
      ..add({
        ...account('alpha'),
        'kind': 'anthropic-api-key',
        'provider': 'anthropic',
        'sign_in_needed': 'the key was refused',
      });
    await open(tester, gateway: gateway);
    expect(find.text('Needs you to sign in'), findsOneWidget);
    expect(find.text('the key was refused'), findsOneWidget);
    expect(find.text('Sign in again'), findsOneWidget);
  });

  testWidgets('one whose pool is open to more than the person manages is not '
      'offered', (tester) async {
    await open(tester, gateway: FakeAccounts(offers: offered(mayAdd: false)));
    expect(find.text('Sign in again'), findsNothing);
    expect(find.textContaining('Run this on a host'), findsOneWidget);
    expect(_add(), findsOneWidget);
  });

  testWidgets('there is no button without pool.manage', (tester) async {
    final gateway = await open(
      tester,
      gateway: FakeAccounts(actions: const ['mission.read', 'pool.read']),
    );
    expect(find.byType(AccountDialogButton), findsNothing);
    expect(gateway.offersRead, 0);
  });

  testWidgets('one left for later is found again under way', (tester) async {
    final gateway = await open(tester);
    await press(tester, _add());
    await tester.pump(const Duration(milliseconds: 400));
    await press(tester, _key('login-method subscription'));
    await press(tester, _key('account-start'));
    gateway.streams.single.stands(1, page: true);
    await tester.pump();
    await press(tester, _key('account-later'));
    await tester.pump(const Duration(milliseconds: 400));
    expect(gateway.streams.single.closed, isFalse);
    await press(tester, _add());
    await tester.pump(const Duration(milliseconds: 400));
    expect(_key('under-way claude'), findsOneWidget);
    expect(gateway.streams, hasLength(1));
  });

  testWidgets('the services stand in the gateway\'s order, one no Station '
      'can offer greyed with why', (tester) async {
    final offers = offered();
    final claude = (offers['services']! as List).first as Map<String, Object?>;
    ((claude['methods']! as List).single as Map)['stations'] = <String>[];
    claude['unavailable'] = [
      for (final station in ['station-a', 'station-b'])
        {
          'station': station,
          'method': 'subscription',
          'why': 'Claude is not installed on any Station',
        },
    ];
    await open(
      tester,
      gateway: FakeAccounts(offers: offers),
      size: const Size(390, 800),
    );
    await press(tester, _add());
    await tester.pumpAndSettle();
    expect(
      tester
          .widget<DropdownButtonFormField<String>>(_key('account-provider'))
          .initialValue,
      'codex',
      reason: 'the first that can be chosen',
    );
    await press(tester, _key('account-provider'));
    await tester.pumpAndSettle();
    expect(find.text('Claude is not installed on any Station'), findsOneWidget);
    expect(
      tester.getTopLeft(find.text('Claude').last).dy,
      lessThan(tester.getTopLeft(find.text('Codex').last).dy),
    );
  });

  testWidgets('a single way to sign in is chosen, has no button and waits to '
      'be pressed', (tester) async {
    final gateway = await open(tester);
    await press(tester, _add());
    await tester.pumpAndSettle();
    expect(find.byType(RadioListTile<String>), findsNothing);
    expect(find.text('Claude subscription'), findsOneWidget);
    expect(gateway.streams, isEmpty);
    await press(tester, _key('account-start'));
    expect(gateway.streams.single.ask['method'], 'subscription');
  });

  testWidgets('a question that may be left out stands under More, with no step '
      'of its own', (tester) async {
    final offers = offered();
    final claude = (offers['services']! as List).first as Map<String, Object?>;
    ((claude['methods']! as List).single as Map)['inputs'] = {
      'type': 'object',
      'properties': {
        'email': {
          'type': ['string', 'null'],
          'format': 'email',
          'title': 'Email',
          'description': 'Filled in for you on the sign-in page.',
        },
      },
    };
    final gateway = await open(tester, gateway: FakeAccounts(offers: offers));
    await press(tester, _add());
    await tester.pumpAndSettle();
    expect(_key('question-email').hitTestable(), findsNothing);
    await press(tester, find.text('More'));
    await tester.pumpAndSettle();
    expect(find.textContaining('cannot show'), findsNothing);
    await tester.ensureVisible(find.byKey(const ValueKey('question-email')));
    await tester.enterText(
      find.byKey(const ValueKey('question-email')),
      'a@b.example',
    );
    await tester.pump();
    await press(tester, _key('account-start'));
    expect(gateway.streams.single.ask['inputs'], {'email': 'a@b.example'});
  });

  testWidgets('the code form says nothing is missing before it is asked, and '
      'shows its help whole', (tester) async {
    const help =
        'The code is long and has a # in the middle. A short number that '
        'Claude emails you is entered on the claude.ai page, not here.';
    final gateway = await open(tester, size: const Size(390, 800));
    await press(tester, _add());
    await tester.pumpAndSettle();
    await press(tester, _key('account-start'));
    gateway.streams.single.stands(
      1,
      page: true,
      form: (
        number: 1,
        title: 'Paste the code',
        schema: {
          'type': 'object',
          'properties': {
            'code': {
              'type': 'string',
              'title': 'Code',
              'description': help,
              'writeOnly': true,
            },
          },
          'required': ['code'],
        },
      ),
    );
    await tester.pump();
    await tester.pump();
    expect(find.text('Code is required.'), findsNothing);
    // A phone pastes by a button: its long press offers no sure way.
    for (final key in ['paste-code', 'reveal-code']) {
      expect(_key(key).hitTestable(), findsOneWidget);
    }
    final shown = tester.renderObject<RenderParagraph>(
      find.byWidgetPredicate(
        (w) => w is RichText && w.text.toPlainText() == help,
      ),
    );
    expect(shown.didExceedMaxLines, isFalse);
    expect(shown.size.height, greaterThan(30));
    await press(tester, _key('sign-in-form-send'));
    expect(find.text('Code is required.'), findsOneWidget);
    expect(gateway.streams.single.heard, hasLength(1));
  });
}
