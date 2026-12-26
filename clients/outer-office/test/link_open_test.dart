import 'dart:async';

import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:outer_office/assistant/pages.dart';
import 'package:plugin_platform_interface/plugin_platform_interface.dart';
import 'package:url_launcher_platform_interface/link.dart';
import 'package:url_launcher_platform_interface/url_launcher_platform_interface.dart';

final link = Uri.parse('https://example.test/page');

/// What the system was asked to open, as caney's `openLink` asks it off the web.
class FakeLauncher extends UrlLauncherPlatform with MockPlatformInterfaceMixin {
  final launches = <String>[];
  var answer = true;

  @override
  LinkDelegate? get linkDelegate => null;

  @override
  Future<bool> canLaunch(String url) async => true;

  @override
  Future<bool> launchUrl(String url, LaunchOptions options) async {
    launches.add(url);
    return answer;
  }
}

void main() {
  late FakeLauncher system;
  late BuildContext context;

  Future<void> show(WidgetTester tester) async {
    system = FakeLauncher();
    UrlLauncherPlatform.instance = system;
    await tester.pumpWidget(
      MaterialApp(
        home: Builder(
          builder: (c) {
            context = c;
            return const SizedBox();
          },
        ),
      ),
    );
  }

  testWidgets('only a web address opens: no other kind reaches the platform', (
    tester,
  ) async {
    await show(tester);
    for (final address in [
      'javascript:alert(1)',
      'data:text/html,x',
      'file:///etc/passwd',
      'mailto:a@example.test',
      'x:y',
    ]) {
      expect(
        await launchPage(context, Uri.parse(address)),
        isFalse,
        reason: address,
      );
    }
    expect(system.launches, isEmpty);
    expect(await launchPage(context, link), isTrue);
    expect(
      await launchPage(context, Uri.parse('HTTP://example.test/')),
      isTrue,
    );
    expect(system.launches, ['$link', 'http://example.test/']);
  });

  testWidgets('an address that is not a web one shows the address, not a tab', (
    tester,
  ) async {
    await show(tester);
    unawaited(openLink(context, Uri.parse('javascript:alert(1)')));
    await tester.pumpAndSettle();
    expect(find.text('The browser did not open the link'), findsOneWidget);
    expect(find.text('javascript:alert(1)'), findsOneWidget);
    expect(system.launches, isEmpty);
  });

  testWidgets('a refused tab shows the address with a copy button', (
    tester,
  ) async {
    await show(tester);
    system.answer = false;
    final copied = <String>[];
    tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(
      SystemChannels.platform,
      (call) async {
        if (call.method == 'Clipboard.setData') {
          copied.add((call.arguments as Map)['text'] as String);
        }
        return null;
      },
    );
    addTearDown(
      () => tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(
        SystemChannels.platform,
        null,
      ),
    );
    unawaited(openLink(context, link));
    await tester.pumpAndSettle();
    expect(find.text('The browser did not open the link'), findsOneWidget);
    expect(find.text('$link'), findsOneWidget);
    await tester.tap(find.text('Copy address'));
    await tester.pump();
    expect(copied, ['$link']);
    await tester.tap(find.text('Close'));
    await tester.pumpAndSettle();
    expect(find.text('Copy address'), findsNothing);
  });

  testWidgets('an opened tab says nothing', (tester) async {
    await show(tester);
    await openLink(context, link);
    await tester.pump();
    expect(find.text('Copy address'), findsNothing);
    expect(system.launches, ['$link']);
  });

  group('an address made after the click', () {
    testWidgets('opens when it comes', (tester) async {
      await show(tester);
      final address = Completer<Uri>();
      final done = openLinkWhen(context, address.future);
      await tester.pump();
      expect(system.launches, isEmpty, reason: 'nothing is known yet');
      address.complete(link);
      await done;
      expect(system.launches, ['$link']);
      expect(find.text('Copy address'), findsNothing);
    });

    testWidgets('a web address is the only kind that opens, here too', (
      tester,
    ) async {
      await show(tester);
      unawaited(
        openLinkWhen(context, Future.value(Uri.parse('javascript:alert(1)'))),
      );
      await tester.pumpAndSettle();
      expect(system.launches, isEmpty);
      expect(find.text('javascript:alert(1)'), findsOneWidget);
    });

    testWidgets('a refusal shows the address that came', (tester) async {
      await show(tester);
      system.answer = false;
      unawaited(openLinkWhen(context, Future.value(link)));
      await tester.pumpAndSettle();
      expect(find.text('The browser did not open the link'), findsOneWidget);
      expect(find.text('$link'), findsOneWidget);
    });

    testWidgets('a failure to make the address is the caller\'s', (
      tester,
    ) async {
      await show(tester);
      await expectLater(
        openLinkWhen(context, Future<Uri>.error(StateError('no hand-off'))),
        throwsA(isA<StateError>()),
      );
      expect(system.launches, isEmpty);
    });

    testWidgets('a launcher of its own is given the address when it is known', (
      tester,
    ) async {
      await show(tester);
      final seen = <Uri>[];
      await openLinkWhen(
        context,
        Future.value(link),
        launcher: (context, url) async {
          seen.add(url);
          return true;
        },
      );
      expect(seen, [link]);
      expect(system.launches, isEmpty);
    });
  });
  testWidgets(
    'an address with a user name before its host is shown, never opened',
    (tester) async {
      await show(tester);
      final address = Uri.parse('https://bank.example@elsewhere.test/login');
      unawaited(openLink(context, address));
      await tester.pumpAndSettle();
      expect(system.launches, isEmpty);
      expect(
        find.text(
          'This address was not opened: it names a user before its host',
        ),
        findsOneWidget,
      );
      expect(find.textContaining('bank.example@elsewhere.test'), findsWidgets);
    },
  );
}
