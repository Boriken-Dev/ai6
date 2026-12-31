import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:outer_office/main.dart';
import 'package:outer_office/shell/oo_freshness.dart';

import 'record_editor_harness.dart';

const _sonnet = {'handler': 'claude', 'model': 'sonnet'};
const _codex = {'handler': 'codex', 'model': 'gpt-5.6'};

Future<void> _press(WidgetTester tester, String key) async {
  final button = find.byKey(Key(key));
  await tester.ensureVisible(button);
  await tester.pumpAndSettle();
  await tester.tap(button);
  await tester.pumpAndSettle();
}

/// Picks the service and types the model in the open entry dialog.
Future<void> _entry(
  WidgetTester tester, {
  String? service,
  String? model,
}) async {
  if (service != null) {
    await tester.tap(
      find.byWidgetPredicate(
        (widget) => widget.key.toString().contains('entry-service-'),
      ),
    );
    await tester.pumpAndSettle();
    await tester.tap(find.text(service).last);
    await tester.pumpAndSettle();
  }
  if (model != null) {
    await tester.enterText(
      find.descendant(
        of: find.byKey(const Key('entry-model')),
        matching: find.byType(EditableText),
      ),
      model,
    );
    await tester.pumpAndSettle();
  }
}

Future<Map<String, dynamic>> _save(WidgetTester tester, Roster roster) async {
  await tester.tap(find.text('Save'));
  await tester.pumpAndSettle();
  return roster.records['agents/k']!;
}

Finder _in(int at, String text) => find.descendant(
  of: find.byKey(ValueKey('model-$at')),
  matching: find.textContaining(text),
);

void main() {
  testWidgets('an Agent with one model stores the plain form', (tester) async {
    final roster = await openRecord(tester, 'agents', {});
    await _press(tester, 'model-add');
    await _entry(tester, service: 'Claude Code', model: 'sonnet');
    await _press(tester, 'entry-done');
    expect(_in(0, '1. Claude Code · sonnet'), findsOneWidget);
    expect(await _save(tester, roster), _sonnet);
  });

  testWidgets('adding a second makes routes and keeps env and secrets', (
    tester,
  ) async {
    final roster = await openRecord(tester, 'agents', {
      'route': [
        {
          ..._sonnet,
          'env': {'LANG': 'C'},
          'secrets': ['gateway-key'],
        },
      ],
      'env': {'TZ': 'UTC'},
    });
    await _press(tester, 'model-add');
    await _entry(tester, service: 'Codex', model: 'gpt-5.6');
    await _press(tester, 'entry-done');
    expect(await _save(tester, roster), {
      'route': [
        {
          ..._sonnet,
          'env': {'LANG': 'C'},
          'secrets': ['gateway-key'],
        },
        _codex,
      ],
      'env': {'TZ': 'UTC'},
    });
  });

  testWidgets('turning one model into two moves its address to the first', (
    tester,
  ) async {
    final roster = await openRecord(tester, 'agents', {
      ..._sonnet,
      'env': {'ANTHROPIC_BASE_URL': 'https://models.example', 'TZ': 'UTC'},
    });
    await _press(tester, 'model-add');
    await _entry(tester, service: 'Codex', model: 'gpt-5.6');
    await _press(tester, 'entry-done');
    expect(await _save(tester, roster), {
      'route': [
        {
          ..._sonnet,
          'env': {'ANTHROPIC_BASE_URL': 'https://models.example'},
        },
        _codex,
      ],
      'env': {'TZ': 'UTC'},
    });
  });

  testWidgets('removing back to one stores the plain form', (tester) async {
    final roster = await openRecord(tester, 'agents', {
      'route': [_sonnet, _codex],
      'env': {'TZ': 'UTC'},
    });
    await _press(tester, 'model-remove-1');
    expect(find.byKey(const Key('balance-priority')), findsNothing);
    expect(await _save(tester, roster), {
      ..._sonnet,
      'env': {'TZ': 'UTC'},
    });
  });

  testWidgets('entries reorder and how a Run picks is stored', (tester) async {
    final roster = await openRecord(tester, 'agents', {
      'route': [_sonnet, _codex],
    });
    expect(find.text('Which one a Run takes'), findsOneWidget);
    await _press(tester, 'model-up-1');
    expect(_in(0, '1. Codex · gpt-5.6'), findsOneWidget);
    await _press(tester, 'balance-priority');
    expect(await _save(tester, roster), {
      'route': [_codex, _sonnet],
      'balance': 'priority',
    });
  });

  testWidgets('another stored balance is shown and kept', (tester) async {
    final roster = await openRecord(tester, 'agents', {
      'route': [_sonnet, _codex],
      'balance': 'round_robin',
    });
    expect(find.text('As stored: round_robin'), findsOneWidget);
    await _press(tester, 'model-up-1');
    expect(await _save(tester, roster), {
      'route': [_codex, _sonnet],
      'balance': 'round_robin',
    });
  });

  testWidgets('what the list does not show survives an edit', (tester) async {
    const hidden = {
      'env': {'LANG': 'C'},
      'token_cap': 1000,
      'trains_on_input': true,
      'priority': 3,
    };
    final roster = await openRecord(tester, 'agents', {
      'route': [
        {..._sonnet, ...hidden},
        _codex,
      ],
    });
    await _press(tester, 'model-edit-0');
    await _entry(tester, model: 'opus');
    await _press(tester, 'entry-more');
    await tester.tap(find.text('Done').last);
    await tester.pumpAndSettle();
    await _press(tester, 'entry-done');
    expect(await _save(tester, roster), {
      'route': [
        {..._sonnet, ...hidden, 'model': 'opus'},
        _codex,
      ],
    });
  });

  testWidgets('a list nobody touched is saved as it was', (tester) async {
    const stored = {
      'handler': 'claude',
      'models': ['sonnet', 'opus'],
      'effort': 'high',
    };
    final roster = await openRecord(tester, 'agents', stored);
    expect(_in(1, '2. Claude Code · opus · effort high'), findsOneWidget);
    expect(await _save(tester, roster), stored);
  });

  testWidgets('a used-up account\'s entry says when it is back', (
    tester,
  ) async {
    final now = DateTime(2026, 12, 31, 9);
    final back = DateTime(2026, 12, 31, 17, 30);
    ooClock = () => now;
    addTearDown(() => ooClock = DateTime.now);
    final seconds = back.millisecondsSinceEpoch / 1000;
    await openRecord(
      tester,
      'agents',
      {
        'route': [
          {..._sonnet, 'pool': 'team'},
          {..._codex, 'handler': 'acp'},
        ],
      },
      operations: const [
        UserOperationAccess(operationId: 'G', actions: ['agent.read']),
      ],
      replies: {
        '/v1/user/operations/G/pools': {
          'accounts': [
            {
              'pool': 'team',
              'account': 'alpha',
              'handler': 'claude',
              'kind': 'claude-oauth-token',
              'active': <Object?>[],
              'windows': <Object?>[],
              'limited_until': seconds,
              'tokens_today': 0,
            },
          ],
        },
      },
    );
    expect(
      _in(0, 'Used up, back ${ooDayTime(seconds, now: now)}'),
      findsOneWidget,
    );
    expect(_in(0, 'Pool team'), findsOneWidget);
    expect(_in(1, 'Not installed on any Station'), findsOneWidget);
  });

  testWidgets('the list and its dialog fit a phone 360 wide', (tester) async {
    await openRecord(tester, 'agents', {
      'route': [
        {
          'handler': 'claude',
          'model': 'a-model-with-a-very-long-name-that-goes-on-and-on-20261231',
          'effort': 'high',
          'pool': 'a-pool-with-a-long-name-too',
        },
        _codex,
      ],
    }, size: const Size(360, 780));
    expect(tester.takeException(), isNull);
    final list = find.byKey(const Key('agent-models'));
    await tester.ensureVisible(list);
    await tester.pumpAndSettle();
    expect(tester.getRect(list).left, greaterThanOrEqualTo(0));
    expect(tester.getRect(list).right, lessThanOrEqualTo(360));
    for (final key in ['model-remove-0', 'balance-priority', 'model-add']) {
      await tester.ensureVisible(find.byKey(Key(key)));
      await tester.pumpAndSettle();
      expect(
        tester.getRect(find.byKey(Key(key))).right,
        lessThanOrEqualTo(360),
        reason: key,
      );
    }
    await _press(tester, 'model-edit-0');
    expect(tester.takeException(), isNull);
    expect(find.byKey(const Key('entry-done')), findsOneWidget);
  });
}
