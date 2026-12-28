// The Run page's prompts: claim, takeover and release; a string, a number and base64 sealed to
// the Station that asked and opened by it; and a chain that fails drawn as a refusal with no form.
import 'dart:convert';

import 'package:coqui_acp/secret.dart';
import 'package:coqui_acp_chat_ui/coqui_acp_chat_ui.dart';
import 'package:material_ui/material_ui.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:outer_office/secret_prompts/prompt_panel.dart';
import 'package:outer_office/theme/oo_theme.dart';

import '../looks.dart';
import 'prompt_harness.dart';

const schema =
    '{"type":"object","title":"Registry login","properties":{'
    '"user":{"type":"string","title":"User name"},'
    '"password":{"type":"string","title":"Password","writeOnly":true,"minLength":4},'
    '"pin":{"type":"integer","title":"PIN","writeOnly":true,"minimum":0,"maximum":99999},'
    '"blob":{"type":"string","title":"Key file","writeOnly":true,"contentEncoding":"base64"}},'
    '"required":["user","password"]}';

Future<void> settle(WidgetTester tester) async {
  for (var i = 0; i < 8; i++) {
    await tester.runAsync(
      () => Future<void>.delayed(const Duration(milliseconds: 40)),
    );
    await tester.pump();
  }
}

Future<void> type(WidgetTester tester, String key, String text) async {
  await tester.enterText(find.byKey(ValueKey(key)), text);
  await tester.pump();
}

Future<void> open(
  WidgetTester tester,
  FakeGateway gateway, {
  double? at,
}) async {
  tester.view.physicalSize = const Size(1000, 2400);
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.reset);
  final service = serviceOver(gateway, MemoryDevice(), roots: [root], at: at);
  await tester.pumpWidget(
    OoMaterialApp(
      appearance: ooAppearance(OoSide.officeLight, wallpaper: false),
      title: 'test',
      home: Scaffold(
        body: SingleChildScrollView(
          child: RunPromptsPanel(service: service, run: 'r1', poll: null),
        ),
      ),
    ),
  );
  await settle(tester);
}

void main() {
  testWidgets(
    'a Run an Agent waits on is badged, and claiming draws its prompts',
    (tester) async {
      final gateway = FakeGateway()..wanted = true;
      final request = await tester.runAsync(() => asked(schema));
      gateway.post('p1', request!.wire);
      await open(tester, gateway);
      expect(find.byKey(const ValueKey('wanted-badge')), findsOneWidget);
      expect(find.byType(SecretRequestCard), findsNothing);
      await tester.tap(find.byKey(const ValueKey('claim-prompts')));
      await settle(tester);
      expect(
        gateway.bodies['POST /v1/user/runs/r1/secret-prompts/claim'],
        contains('"generation":0'),
      );
      expect(find.byType(SecretRequestCard), findsOneWidget);
      expect(find.textContaining('Checked: station:alpha'), findsOneWidget);
      expect(find.byKey(const ValueKey('release-prompts')), findsOneWidget);
      await tester.tap(find.byKey(const ValueKey('release-prompts')));
      await settle(tester);
      expect(find.byType(SecretRequestCard), findsNothing);
      expect(find.byKey(const ValueKey('claim-prompts')), findsOneWidget);
    },
  );

  testWidgets(
    'a string, a number and base64 are sealed to the Station, which opens them',
    (tester) async {
      final gateway = FakeGateway()..holder = 'device';
      final request = await tester.runAsync(() => asked(schema));
      gateway.post('p1', request!.wire);
      await open(tester, gateway);
      await type(tester, 'question-user', 'ana');
      await type(tester, 'secret-password', 'correct-horse');
      await type(tester, 'secret-pin', '4321');
      // Base64 that is not canonical does not fit; canonical base64 does.
      await type(tester, 'secret-blob', 'AQID=');
      expect(
        find.text('Key file does not fit what was asked.'),
        findsOneWidget,
      );
      await type(tester, 'secret-blob', 'AQID');
      await tester.tap(find.widgetWithText(FilledButton, 'Send sealed'));
      await settle(tester);
      final body = jsonDecode(
        gateway.bodies['POST /v1/user/runs/r1/secret-prompts/p1/answer']!,
      ) as Map;
      final text = jsonEncode(body['answer']);
      for (final typed in ['correct-horse', '4321', 'AQID']) {
        expect(
          text,
          isNot(contains(typed)),
          reason: 'only sealed values travel',
        );
      }
      expect(body['signature'], isNotEmpty);
      final reply = AcpSecretRequestReply.fromJson(
        body['answer'],
        (name) => name != 'user',
      );
      expect(reply, isA<AcpSecretAccepted>());
      final accepted = reply as AcpSecretAccepted;
      final opened = await tester.runAsync(
        () => request.receiver.openValues(
          stationChecks(),
          deviceId,
          accepted.plain,
          accepted.sealed,
          accepted.auth,
          now.toInt(),
        ),
      );
      expect(opened!.plain['user'], 'ana');
      expect(opened.secrets['password']!.text, 'correct-horse');
      expect(opened.secrets['pin']!.text, '4321');
      expect(opened.secrets['blob']!.text, 'AQID');
      expect(gateway.answers(), hasLength(1));
    },
  );

  testWidgets(
    'a chain that fails is refused with its reason, with no form to fill',
    (tester) async {
      final gateway = FakeGateway()..holder = 'device';
      final request = await tester.runAsync(() => asked(schema));
      gateway.post('p1', request!.wire);
      await open(tester, gateway, at: now + 86400 + 500);
      expect(find.byType(SecretRequestCard), findsNothing);
      expect(find.byKey(const ValueKey('refused-p1')), findsOneWidget);
      expect(find.textContaining('expired'), findsOneWidget);
      expect(gateway.answers(), isEmpty);
    },
  );

  testWidgets('a revoked Station is refused', (tester) async {
    final gateway = FakeGateway(station: 'station certificate revoked')
      ..holder = 'device';
    final request = await tester.runAsync(() => asked(schema));
    gateway.post('p1', request!.wire);
    await open(tester, gateway);
    expect(find.byType(SecretRequestCard), findsNothing);
    expect(find.textContaining('revoked'), findsOneWidget);
  });

  testWidgets(
    'a root the person has not pinned is asked, with only this key first',
    (tester) async {
      final gateway = FakeGateway()..holder = 'device';
      final request = await tester.runAsync(() => asked(schema));
      gateway.post('p1', request!.wire);
      tester.view.physicalSize = const Size(1000, 2400);
      tester.view.devicePixelRatio = 1;
      addTearDown(tester.view.reset);
      final device = MemoryDevice();
      await tester.pumpWidget(
        OoMaterialApp(
          appearance: ooAppearance(OoSide.officeLight, wallpaper: false),
          title: 'test',
          home: Scaffold(
            body: SingleChildScrollView(
              child: RunPromptsPanel(
                service: serviceOver(gateway, device),
                run: 'r1',
                poll: null,
              ),
            ),
          ),
        ),
      );
      await settle(tester);
      expect(find.byKey(const ValueKey('trust-dialog')), findsOneWidget);
      expect(find.byKey(const ValueKey('trust-only')), findsOneWidget);
      await tester.tap(find.byKey(const ValueKey('trust-only')));
      await settle(tester);
      expect(find.byType(SecretRequestCard), findsOneWidget);
      expect(device.trust, contains('only-this-key'));
    },
  );

  testWidgets(
    'a takeover asks first, and carries the generation the person saw',
    (tester) async {
      final gateway = FakeGateway()
        ..holder = 'bob'
        ..generation = 4;
      await open(tester, gateway);
      expect(find.textContaining('bob holds the prompts'), findsOneWidget);
      await tester.tap(find.byKey(const ValueKey('claim-prompts')));
      await tester.pump();
      await tester.pump(const Duration(milliseconds: 300));
      expect(find.byKey(const ValueKey('takeover-dialog')), findsOneWidget);
      expect(gateway.calls.where((call) => call.endsWith('/claim')), isEmpty);
      await tester.tap(find.byKey(const ValueKey('takeover-confirm')));
      await settle(tester);
      expect(
        gateway.bodies['POST /v1/user/runs/r1/secret-prompts/claim'],
        contains('"generation":4'),
      );
      expect(
        find.textContaining('This device holds the prompts'),
        findsOneWidget,
      );
    },
  );

  testWidgets('a Run with no prompts and no claim draws nothing', (
    tester,
  ) async {
    await open(tester, FakeGateway());
    expect(find.byKey(const ValueKey('run-prompts')), findsNothing);
  });

  testWidgets(
    'a show is asked before anything is shown, and Show answers with the card\'s own key',
    (tester) async {
      final gateway = FakeGateway()..holder = 'device';
      gateway.post('s1', {
        'sessionId': 's1',
        'requestId': 'show-1',
        'message': 'The deploy made a token',
        'schema': '{"type":"object","title":"Token","properties":{"token":{"type":"string","title":"Token","writeOnly":true}}}',
        'values': '{}',
      }, kind: 'show_open');
      await open(tester, gateway);
      expect(find.byType(SecretShowCard), findsOneWidget);
      expect(find.byKey(const ValueKey('shown-token')), findsNothing);
      await tester.tap(find.widgetWithText(FilledButton, 'Show'));
      await settle(tester);
      final body = jsonDecode(
        gateway.bodies['POST /v1/user/runs/r1/secret-prompts/s1/answer']!,
      ) as Map;
      final opened = AcpSecretShowOpened.fromJson(body['answer']);
      expect(opened.action, 'ready');
      expect(opened.recipient, isNotNull);
    },
  );
}
