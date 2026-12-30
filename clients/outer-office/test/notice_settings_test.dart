import 'package:caney/notify.dart';
import 'package:flutter/foundation.dart'
    show TargetPlatform, debugDefaultTargetPlatformOverride;
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:outer_office/notices/away_notices.dart';
import 'package:outer_office/settings/oo_config.dart';
import 'package:outer_office/settings/oo_schema.dart';
import 'package:outer_office/settings/oo_settings_section.dart';

import 'away_notices_test.dart' show FakeFacts, FakeNotifier;

void main() {
  const approvals = 'A step waits for my approval';
  const answers = 'Moneypenny has answered';

  Future<
    ({FakeNotifier notifier, Map<String, Object?> saved, AwayNotices away})
  >
  open(
    WidgetTester tester, {
    NotifyLeave leave = NotifyLeave.notAsked,
    NotifyLeave answer = NotifyLeave.given,
    Map<String, Object?> record = const {},
  }) async {
    final notifier = FakeNotifier(leave: leave)..answer = answer;
    final away = AwayNotices(FakeFacts(), notifier: () => notifier);
    addTearDown(away.dispose);
    final saved = <String, Object?>{};
    tester.view.physicalSize = const Size(800, 2400);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: SingleChildScrollView(
            child: OoSettingsSection(
              load: () async => record,
              save: (settings) async => saved
                ..clear()
                ..addAll(settings),
              away: away,
            ),
          ),
        ),
      ),
    );
    await tester.tap(find.text('Outer Office settings'));
    await tester.pumpAndSettle();
    return (notifier: notifier, saved: saved, away: away);
  }

  Future<void> save(WidgetTester tester) async {
    await tester.ensureVisible(find.text('Save settings'));
    await tester.tap(find.text('Save settings'));
    await tester.pumpAndSettle();
  }

  testWidgets('both kinds are off in the settings until the person turns '
      'one on, and nothing is asked by opening them', (tester) async {
    final world = await open(tester);
    expect(find.text(approvals), findsOneWidget);
    expect(find.text(answers), findsOneWidget);
    expect(world.notifier.asks, 0);
    await save(tester);
    expect(world.notifier.asks, 0, reason: 'nothing on, nothing asked');
    final read = OoConfig.fromDocument({'oo': world.saved});
    expect(read.notices.approvals, isFalse);
    expect(read.notices.answers, isFalse);
  });

  testWidgets('turning a kind on and saving asks the device once, in that '
      'click, and keeps the choice in the [oo] record', (tester) async {
    final world = await open(tester);
    await tester.ensureVisible(find.text(approvals));
    await tester.tap(find.text(approvals));
    await tester.pumpAndSettle();
    expect(world.notifier.asks, 0, reason: 'the switch alone asks nothing');
    await save(tester);
    expect(world.notifier.asks, 1);
    final read = OoConfig.fromDocument({'oo': world.saved});
    expect(read.notices.approvals, isTrue);
    expect(read.notices.answers, isFalse);
    expect(find.textContaining('Allow notices'), findsNothing);
    expect(
      find.textContaining('Sign in again'),
      findsNothing,
      reason: 'it works at once',
    );

    await save(tester);
    expect(world.notifier.asks, 1, reason: 'a device asked is not asked again');

    await tester.ensureVisible(find.text('Find ai6ctl on PATH'));
    await tester.tap(find.text('Find ai6ctl on PATH'));
    await tester.pumpAndSettle();
    await save(tester);
    expect(find.text('Sign in again to apply all settings.'), findsOneWidget);
  });

  testWidgets('a device that refuses says so beside the switch, with what to '
      'do, and the choice is kept', (tester) async {
    final world = await open(tester, answer: NotifyLeave.refused);
    await tester.ensureVisible(find.text(answers));
    await tester.tap(find.text(answers));
    await tester.pumpAndSettle();
    await save(tester);
    expect(world.notifier.asks, 1);
    expect(find.textContaining('Allow notices for'), findsOneWidget);
    expect(find.textContaining('then save again'), findsOneWidget);
    expect(
      find.textContaining('On for you, not on this device.'),
      findsOneWidget,
      reason:
          'the switch stays on: the choice is the person\'s for every device',
    );
    expect(OoConfig.fromDocument({'oo': world.saved}).notices.answers, isTrue);
  });

  testWidgets('a device that cannot show notices says so beside the switch', (
    tester,
  ) async {
    final world = await open(
      tester,
      leave: NotifyLeave.unavailable,
      record: {
        'notices': {'approvals': true},
      },
    );
    await save(tester);
    expect(world.notifier.asks, 0);
    expect(find.textContaining('Your choice is kept'), findsOneWidget);
    expect(
      find.textContaining('On for you, not on this device.'),
      findsOneWidget,
    );
  });

  test('a desktop is told where its own notification settings are', () {
    for (final (platform, where) in [
      (TargetPlatform.linux, 'the desktop\'s notification settings'),
      (TargetPlatform.macOS, 'System Settings, Notifications'),
      (TargetPlatform.windows, 'Windows Settings, System, Notifications'),
    ]) {
      debugDefaultTargetPlatformOverride = platform;
      addTearDown(() => debugDefaultTargetPlatformOverride = null);
      expect(deviceSaid(NotifyLeave.refused, null), contains(where));
    }
  });

  test('the declaration has the two kinds, off', () {
    expect(OoSchema.keysOf('notices'), {'approvals', 'answers'});
    expect(OoSchema.defaultOf('notices', 'approvals'), false);
    expect(OoSchema.defaultOf('notices', 'answers'), false);
    expect(OoConfig.none.notices, const NoticeChoices());
  });
}
