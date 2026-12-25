import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:outer_office/settings/settings_status.dart';
import 'package:outer_office/wire/station.g.dart';

import 'setting_findings.dart';

Future<void> _show(WidgetTester tester, Widget body) => tester.pumpWidget(
  MaterialApp(
    home: Scaffold(body: SingleChildScrollView(child: body)),
  ),
);

void main() {
  testWidgets('a finding shows its policy, rule, layer and note', (
    tester,
  ) async {
    final status = SettingsStatus(
      policy: 'lab',
      findings: [
        SettingFinding.fromJson(
          settingFinding(
            policy: 'lab',
            layer: 'install',
            section: 'operation:G',
            key: 'issues.create',
            value: 'direct',
            expect: 'one_of',
            ruleValue: 'propose',
            note: 'issues are proposed first',
          ),
        ),
      ],
      notices: const [
        SettingNotice(
          kind: 'unavailable',
          path: 'a file',
          detail: 'could not be read',
        ),
      ],
    );
    await _show(tester, SettingsFindings.status(status));
    expect(find.text('Outside policy lab'), findsOneWidget);
    expect(find.text('operation:G issues.create'), findsOneWidget);
    expect(find.text('= direct'), findsOneWidget);
    expect(
      find.text(
        'The policy lab expects one of propose. Set in the install layer.',
      ),
      findsOneWidget,
    );
    expect(find.text('issues are proposed first'), findsOneWidget);
    expect(find.widgetWithText(Chip, 'report'), findsOneWidget);
    expect(find.widgetWithText(Chip, 'refuse'), findsNothing);
    expect(find.text('a file: could not be read'), findsOneWidget);
  });

  testWidgets('a refuse finding is marked', (tester) async {
    final finding = SettingFinding.fromJson(
      settingFinding(
        key: 'peers.pin',
        value: 'true',
        ruleValue: 'false',
        response: 'refuse',
      ),
    );
    expect(finding.refuses, isTrue);
    await _show(
      tester,
      SettingsFindings(policy: 'default', findings: [finding]),
    );
    expect(find.widgetWithText(Chip, 'refuse'), findsOneWidget);
    expect(find.widgetWithText(Chip, 'report'), findsNothing);
  });

  testWidgets('notices alone show as plain text without a policy heading', (
    tester,
  ) async {
    await _show(
      tester,
      const SettingsFindings(
        policy: 'default',
        notices: [SettingNotice(kind: 'unavailable', path: 'ambient login')],
      ),
    );
    expect(find.text('ambient login'), findsOneWidget);
    expect(find.textContaining('Outside policy'), findsNothing);
  });

  test('the board reads the settings of a Station from the wire', () {
    final wire = WireStationBoardStationsSettings.fromJson({
      'policy': 'open',
      'findings': [peersPinFinding],
      'notices': [
        {'class': 'fallback', 'kind': 'unavailable', 'path': 'n'},
      ],
    });
    final status = SettingsStatus.fromWire(wire);
    expect(status.policy, 'open');
    expect(status.findings.single.name, 'station peers.pin');
    expect(status.findings.single.rule.expectation, 'false');
    expect(status.notices.single.line, 'n');
    expect(
      status.ofOperation('G').findings,
      isEmpty,
      reason: 'only the findings of section operation:G',
    );
  });
}
