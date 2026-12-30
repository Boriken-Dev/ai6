import 'package:coqui_acp_chat_ui/accounts.dart';
import 'package:flutter/widgets.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:guatiao/wire.dart' show dartToWire;
import 'package:outer_office/pools/account_sign_ins.dart';
import 'package:outer_office/pools/account_words.dart';
import 'package:outer_office/pools/add_account.dart';
import 'package:outer_office/pools/sign_in_messages.dart';

import 'account_sign_in_fake.dart';

const _retry = Duration(seconds: 2);
const _form = (number: 1, title: 'Paste the code', schema: codeForm);

class _Rig {
  _Rig() {
    signIns = AccountSignIns(
      read: () async {
        if (unreachable) throw StateError('down');
        return AccountOffers.read(dartToWire(offers));
      },
      open: () async {
        if (unreachable) throw StateError('down');
        streams.add(FakeSignInStream());
        return streams.last;
      },
      token: () => token,
      retryDelay: () => _retry,
      retryMaxDelay: () => _retry * 4,
    )..addListener(() => made++);
    addTearDown(signIns.dispose);
  }

  late final AccountSignIns signIns;
  final streams = <FakeSignInStream>[];
  Map<String, Object?> offers = offered();
  bool unreachable = false;
  String? token = 'first';
  int made = 0;

  SignIn start({String? pool}) => signIns.start(
    provider: 'claude',
    name: 'work',
    method: 'subscription',
    pool: pool,
    ask: {'service': 'claude', 'method': 'subscription', 'account': 'work'},
  );
}

void main() {
  AccountOffers read([Map<String, Object?>? offers]) =>
      AccountOffers.read(dartToWire(offers ?? offered()));

  testWidgets('a sign-in goes from its start to a made account', (
    tester,
  ) async {
    final rig = _Rig();
    final signIn = rig.start();
    await tester.pump();
    final stream = rig.streams.single;
    expect(stream.heard.single, {
      'token': 'first',
      'ask': {
        'ask': 'start',
        'service': 'claude',
        'method': 'subscription',
        'account': 'work',
      },
    });
    stream.stands(1, said: ['Opening'], page: true, code: signInCode);
    await tester.pump();
    expect(signIn.said, ['Opening']);
    expect(signIn.page!.url, signInUrl);
    expect(signIn.page!.userCode, signInCode);
    expect(signIn.asking, isNull);

    stream.stands(2, said: ['Opening'], page: true, form: _form);
    await tester.pump();
    final ask = signIn.asking! as UnsealedSignInAsk;
    expect(ask.destination, contains('AI6 server'));
    stream.stands(3, said: ['Opening', 'Waiting'], page: true, form: _form);
    await tester.pump();
    expect(signIn.asking, same(ask), reason: 'what is typed stays in it');

    signIn.answer(ask, const UnsealedSignInReply(secret: {'code': 'typed'}));
    await tester.pump();
    expect(stream.heard.last, {
      'say': 'answer',
      'form': 1,
      'values': <String, Object?>{},
      'secrets': {'code': 'typed'},
    });
    stream.stands(4, form: _form);
    await tester.pump();
    expect(signIn.asking, isNull, reason: 'it was answered');

    stream.stands(5, stage: 'done', account: 'work');
    await tester.pump();
    expect(signIn.phase, SignInPhase.done);
    expect(signIn.account, 'work');
    expect(rig.made, 1);
    expect(stream.closed, isTrue);
  });

  testWidgets('a form without a secret is asked plainly', (tester) async {
    final rig = _Rig();
    final signIn = rig.start();
    await tester.pump();
    rig.streams.single.stands(
      1,
      form: (
        number: 4,
        title: 'Where',
        schema: const {
          'type': 'object',
          'properties': {
            'region': {'type': 'string'},
          },
        },
      ),
    );
    await tester.pump();
    signIn.answer(signIn.asking! as SignInFormAsk, {'region': 'eu'});
    await tester.pump();
    expect(rig.streams.single.heard.last, {
      'say': 'answer',
      'form': 4,
      'values': {'region': 'eu'},
      'secrets': <String, Object?>{},
    });
  });

  testWidgets('a dropped connection comes back to the same sign-in', (
    tester,
  ) async {
    final rig = _Rig();
    final signIn = rig.start();
    await tester.pump();
    rig.streams.single.stands(1, form: _form);
    await tester.pump();
    signIn.answer(
      signIn.asking! as UnsealedSignInAsk,
      const UnsealedSignInReply(secret: {'code': 'typed'}),
    );
    await tester.pump();
    rig.streams.single.drop();
    await tester.pump();
    expect(signIn.linked, isFalse);
    expect(signIn.running, isTrue);

    await tester.pump(_retry);
    await tester.pump();
    expect(rig.streams, hasLength(2));
    expect(rig.streams.last.ask, {'ask': 'resume', 'id': 's-1'});
    rig.streams.last.stands(1, form: _form);
    await tester.pump();
    expect(signIn.linked, isTrue);
    expect(
      signIn.asking,
      isNotNull,
      reason: 'the answer may have been lost with the connection',
    );
  });

  testWidgets('a start is never sent twice', (tester) async {
    final rig = _Rig();
    final signIn = rig.start();
    await tester.pump();
    rig.streams.single.drop();
    await tester.pump();
    rig.offers = offered(
      underWay: [
        {
          'id': 's-7',
          'station': 'station-a',
          'service': 'claude',
          'pool': 'claude',
          'account': 'work',
          'ends': 4000000000.0,
        },
      ],
    );
    await tester.pump(_retry);
    await tester.pump();
    expect(rig.streams.last.ask, {'ask': 'resume', 'id': 's-7'});
    expect(signIn.running, isTrue);
  });

  testWidgets('a start that never began says so', (tester) async {
    final rig = _Rig();
    final signIn = rig.start();
    await tester.pump();
    rig.streams.single.drop();
    await tester.pump(_retry);
    await tester.pump();
    expect(rig.streams, hasLength(1));
    expect(signIn.problem, const AccountPageWords().notBegun);
  });

  testWidgets('a start that could not be sent is sent once it can', (
    tester,
  ) async {
    final rig = _Rig()..unreachable = true;
    final signIn = rig.start();
    await tester.pump();
    expect(signIn.linked, isFalse);
    rig.unreachable = false;
    await tester.pump(_retry);
    await tester.pump();
    expect(rig.streams.single.ask['ask'], 'start');
  });

  testWidgets('a cancel said while the connection is down is told after it', (
    tester,
  ) async {
    final rig = _Rig();
    final signIn = rig.start();
    await tester.pump();
    rig.streams.single.stands(1);
    await tester.pump();
    rig.streams.single.drop();
    await tester.pump();
    signIn.cancel();
    expect(signIn.phase, SignInPhase.cancelled);
    await tester.pump(_retry);
    await tester.pump();
    rig.streams.last.stands(1);
    await tester.pump();
    expect(rig.streams.last.heard.last, {'say': 'cancel'});
    rig.streams.last.stands(2, stage: 'cancelled');
    await tester.pump();
    expect(rig.streams.last.closed, isTrue);
  });

  testWidgets('a cancel before the first answer is told with it', (
    tester,
  ) async {
    final rig = _Rig();
    final signIn = rig.start();
    await tester.pump();
    signIn.cancel();
    rig.streams.single.stands(1);
    await tester.pump();
    expect(rig.streams.single.heard.last, {'say': 'cancel'});
  });

  testWidgets('a renewed token ends no sign-in, an ended one does', (
    tester,
  ) async {
    final rig = _Rig();
    final signIn = rig.start();
    await tester.pump();
    rig.streams.single.stands(1);
    await tester.pump();
    rig.token = 'renewed';
    rig.streams.single.refuse('unauthorized', 'Your sign-in has ended.');
    await tester.pump(_retry);
    await tester.pump();
    expect(rig.streams.last.heard.single['token'], 'renewed');
    expect(signIn.running, isTrue);
    rig.streams.last.refuse('unauthorized', 'Your sign-in has ended.');
    await tester.pump();
    expect(signIn.problem, 'Your sign-in has ended.');
  });

  testWidgets('a refused start and a failure are said in the server\'s words', (
    tester,
  ) async {
    final rig = _Rig();
    final refused = rig.start();
    await tester.pump();
    rig.streams.single.refuse('taken', 'Pool team has an account "work".');
    await tester.pump();
    expect(refused.problem, 'Pool team has an account "work".');
    final failed = rig.start();
    await tester.pump();
    rig.streams.last.stands(1, stage: 'failed', reason: 'the code was wrong');
    await tester.pump();
    expect(failed.problem, 'the code was wrong');
    expect(rig.made, 0);
  });

  testWidgets('one under way elsewhere is come back to, once', (tester) async {
    final rig = _Rig();
    final offers = read(
      offered(
        underWay: [
          {
            'id': 's-9',
            'station': 'station-a',
            'service': 'claude',
            'pool': 'team',
            'account': 'beta',
            'ends': 4000000000.0,
          },
        ],
      ),
    );
    final found = rig.signIns.underWay(offers).single;
    expect(found.key, accountKey('team', 'beta'));
    expect(found.again, isTrue, reason: 'the pool has it already');
    expect(rig.signIns.underWay(offers).single, same(found));
    await tester.pump();
    expect(rig.streams.single.ask, {'ask': 'resume', 'id': 's-9'});
  });

  test('a page and its code are in no text made of a state', () {
    final told = SignInTold.read(
      dartToWire({
        'told': 'state',
        'id': 's-1',
        'page': {'url': signInUrl, 'code': signInCode},
        'stage': {'stage': 'running'},
      }),
    );
    final standing = (told as SignInStands).standing;
    expect(standing.page!.code, signInCode);
    expect('$standing', isNot(contains('0451')));
    expect(() => SignInTold.read(dartToWire({'told': 'x'})), throwsException);
  });

  group('what is offered', () {
    test(
      'a service one server can do is offered, one none can says why',
      () async {
        final rig = _Rig()..offers = offered(keys: false);
        final host = AccountSignInHost(
          rig.signIns,
          AccountChoices(),
          const AccountPageWords(),
        );
        final providers = await host.providers();
        expect(
          [for (final each in providers) (each.id, each.unavailable)],
          [
            ('claude', null),
            ('codex', null),
            ('anthropic', const AccountPageWords().noKeys),
            ('litellm', 'it needs a browser on that server'),
          ],
        );
        final claude = (await host.catalog('claude')).logins.single;
        expect(claude.unavailable, isNull);
        expect(claude.remote, isTrue);
      },
    );

    test('servers that say different things are each named', () {
      final offers = offered();
      final service = (offers['services']! as List).last as Map;
      ((service['unavailable'] as List).first as Map)['why'] = 'it is full';
      expect(
        read(offers).service('litellm')!.whyNone,
        'station-a: it is full\n'
        'station-b: it needs a browser on that server',
      );
    });

    test('only pools that take the account are offered', () {
      final choices = AccountChoices()
        ..offers = read()
        ..service = 'claude';
      expect([for (final pool in choices.pools) pool.id], ['team']);
      choices.service = 'codex';
      expect(choices.pools, isEmpty);
    });
  });

  group('what is asked', () {
    const words = AccountPageWords();
    late AccountOffers offers;
    late AccountChoices choices;
    setUp(() {
      offers = read(offered(everywhere: true));
      choices = AccountChoices(operation: 'G')
        ..offers = offers
        ..service = 'claude';
    });
    OfferedMethod method(String service) =>
        offers.service(service)!.methods.single;

    test('nothing the person left alone is sent', () {
      expect(choices.asked(method('claude')), {'operation': 'G'});
      expect(choices.operations, {'G'});
      expect(choices.problem('claude', words), isNull);
      expect(AccountChoices().asked(method('claude')), isEmpty);
    });

    test('a pool there is keeps the Operations it has', () {
      choices
        ..toggleOperation('L')
        ..choosePool('team');
      expect(choices.asked(method('claude')), {
        'pool': 'team',
        'operation': 'G',
      });
      expect(choices.taken('beta'), isTrue);
      expect(choices.problem('beta', words), words.taken('team', 'beta'));
      expect(choices.keyOf('work'), 'team/work');
    });

    test('a new pool has a name, Operations, servers and a limit', () {
      choices.chooseNewPool();
      expect(choices.problem('work', words), words.newPoolMissing);
      choices.nameNewPool('elsewhere');
      expect(choices.problem('work', words), words.poolThere('elsewhere'));
      choices
        ..nameNewPool('mine')
        ..toggleOperation('L')
        ..toggleStation('station-a')
        ..limitRuns('0');
      expect(choices.problem('work', words), words.runsWrong);
      choices.limitRuns('2');
      expect(choices.problem('work', words), isNull);
      expect(choices.asked(method('claude')), {
        'pool': 'mine',
        'operation': 'G',
        'operations': ['G', 'L'],
        'stations': ['station-a'],
        'station': 'station-a',
        'runs': 2,
      });
      choices.openToEveryOperation(true);
      expect(choices.asked(method('claude'))['operations'], ['*']);
      choices
        ..openToEveryOperation(false)
        ..toggleOperation('G')
        ..toggleOperation('L');
      expect(choices.problem('work', words), words.noOperation);
    });

    test('a key is kept to no server', () {
      choices
        ..service = 'anthropic'
        ..toggleStation('station-a');
      expect(choices.asked(method('anthropic')), {'operation': 'G'});
      choices.toggleStation('station-a');
      expect(choices.stations, isNull, reason: 'none chosen is every one');
    });
  });

  testWidgets('the words are Spanish where the app is', (tester) async {
    late AccountPageWords words;
    await tester.pumpWidget(
      Localizations(
        locale: const Locale('es'),
        delegates: const [DefaultWidgetsLocalizations.delegate],
        child: Builder(
          builder: (context) {
            words = AccountPageWords.of(context);
            return const SizedBox.shrink();
          },
        ),
      ),
    );
    expect(words.add, 'Añadir cuenta');
    expect(words.dialog, isA<SpanishAccountWords>());
  });

  test('no word names how a login is kept or carried', () {
    for (final words in const [AccountPageWords(), SpanishAccountPageWords()]) {
      final all = [
        words.destination,
        words.notBegun,
        words.nowhere,
        words.noKeys,
        words.servers,
        words.dialog.secretNotSealed,
        words.dialog.asksSecretFirst('x'),
      ].join(' ').toLowerCase();
      for (final jargon in ['seal', 'sell', 'relay', 'socket', 'acp']) {
        expect(all, isNot(contains(jargon)), reason: all);
      }
    }
  });
}
