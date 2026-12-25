import 'package:material_ui/material_ui.dart';

import '../theme/oo_tokens.dart';
import '../wire/station.g.dart';
import '../widgets/oo_inline.dart';

/// What a rule of the policy in force expects of a value.
class SettingRule {
  const SettingRule({required this.expect, this.value, this.values = const []});

  final String expect;
  final String? value;
  final List<String> values;

  factory SettingRule.fromJson(Map<String, dynamic> json) => SettingRule(
    expect: json['expect'] as String? ?? '',
    value: json['value'] as String?,
    values: ((json['values'] as List<dynamic>?) ?? const []).cast<String>(),
  );

  /// The rule in words: `expects equal to 1`, `expects one of a, b`.
  String get text {
    final words = expect.replaceAll('_', ' ');
    final operand = value ?? (values.isEmpty ? null : values.join(', '));
    return operand == null ? 'expects $words' : 'expects $words $operand';
  }
}

/// One value outside the policy in force, as the Station reports it.
class SettingFinding {
  const SettingFinding({
    required this.policy,
    required this.layer,
    required this.section,
    required this.key,
    required this.value,
    required this.rule,
    this.note,
    this.reason = '',
    this.response = 'report',
  });

  /// The policy the value was judged against.
  final String policy;

  /// Where the rule came from: `install`, `system` or `record`.
  final String layer;

  /// The part of the settings the value belongs to (`station`, `operation:G`, `pool:p`).
  final String section;
  final String key;
  final String value;
  final SettingRule rule;
  final String? note;
  final String reason;

  /// `report` or `refuse`.
  final String response;

  bool get refuses => response == 'refuse';

  /// `section key`, the way the setting is named.
  String get name => '$section $key';

  factory SettingFinding.fromJson(Map<String, dynamic> json) => SettingFinding(
    policy: json['policy'] as String? ?? '',
    layer: json['layer'] as String? ?? '',
    section: json['section'] as String? ?? '',
    key: json['key'] as String? ?? '',
    value: json['value'] as String? ?? '',
    rule: SettingRule.fromJson(
      (json['rule'] as Map<String, dynamic>?) ?? const {},
    ),
    note: json['note'] as String?,
    reason: json['reason'] as String? ?? '',
    response: json['response'] as String? ?? 'report',
  );

  factory SettingFinding.fromWire(
    WireStationBoardStationsTheatersFindings wire,
  ) => SettingFinding(
    policy: wire.policy,
    layer: wire.layer,
    section: wire.section,
    key: wire.key,
    value: wire.value,
    rule: SettingRule(
      expect: wire.rule.expect,
      value: wire.rule.value,
      values: wire.rule.values,
    ),
    note: wire.note,
    reason: wire.reason,
    response: wire.response,
  );

  /// The findings of a JSON answer's `findings` list.
  static List<SettingFinding> listFromJson(Object? json) => [
    for (final item in (json as List<dynamic>?) ?? const [])
      SettingFinding.fromJson(item as Map<String, dynamic>),
  ];

  /// The same finding for a Theater, its section naming the Theater first.
  SettingFinding inTheater(String theater) => SettingFinding(
    policy: policy,
    layer: layer,
    section: section.contains(theater) ? section : '$theater: $section',
    key: key,
    value: value,
    rule: rule,
    note: note,
    reason: reason,
    response: response,
  );
}

/// One fact about a setting a Station reports: its class and kind, the setting, its value and its
/// default. A person reads [line], which is made from those fields and never read back.
class SettingNotice {
  const SettingNotice({
    required this.kind,
    required this.path,
    this.settingClass = 'fallback',
    this.value,
    this.defaultValue,
    this.detail,
    this.scope,
  });

  /// `configured`, `risk_status` or `fallback`.
  final String settingClass;

  /// What the notice states: `non_default`, `not_applied`, `unavailable`, or a kind a newer
  /// Station names.
  final String kind;

  /// The setting the notice is about, or the thing it names when it is not one setting.
  final String path;
  final String? value;
  final String? defaultValue;

  /// Why it matters, or what went wrong.
  final String? detail;

  /// The Run, Theater or file the notice is scoped to, when it is one.
  final String? scope;

  factory SettingNotice.fromWire(
    WireStationBoardStationsTheatersNotices wire,
  ) => SettingNotice(
    settingClass: wire.classValue,
    kind: wire.kind,
    path: wire.path,
    value: wire.value,
    defaultValue: wire.defaultValue,
    detail: wire.detail,
    scope: wire.scope,
  );

  factory SettingNotice.fromJson(Map<String, dynamic> json) =>
      SettingNotice.fromWire(
        WireStationBoardStationsTheatersNotices.fromJson(json),
      );

  /// `SCOPE: PATH = VALUE (default: DEFAULT): DETAIL`, each part only when the notice has it.
  String get line {
    final text = StringBuffer();
    if (scope != null) text.write('$scope: ');
    text.write(path);
    if (value != null) text.write(' = $value');
    if (defaultValue != null) text.write(' (default: $defaultValue)');
    if (detail != null) text.write(': $detail');
    return text.toString();
  }

  /// The same notice for a Theater, its scope naming the Theater first.
  SettingNotice inTheater(String theater) => SettingNotice(
    settingClass: settingClass,
    kind: kind,
    path: path,
    value: value,
    defaultValue: defaultValue,
    detail: detail,
    scope: scope == null ? theater : '$theater: $scope',
  );
}

/// The policy in force, the values outside it and the runtime notices.
class SettingsStatus {
  const SettingsStatus({
    required this.policy,
    this.findings = const [],
    this.notices = const [],
  });

  final String policy;
  final List<SettingFinding> findings;

  /// Runtime notices; they are not judged against the policy.
  final List<SettingNotice> notices;

  bool get isEmpty => findings.isEmpty && notices.isEmpty;

  factory SettingsStatus.fromWire(WireStationBoardStationsSettings wire) =>
      SettingsStatus(
        policy: wire.policy,
        findings: wire.findings.map(SettingFinding.fromWire).toList(),
        notices: wire.notices.map(SettingNotice.fromWire).toList(),
      );

  /// The findings of one Operation: those of the section named `operation:` and its ID.
  SettingsStatus ofOperation(String id) => SettingsStatus(
    policy: policy,
    findings: [
      for (final finding in findings)
        if (finding.section == 'operation:$id') finding,
    ],
  );
}

/// "Outside policy" and its name: one row per finding, then the runtime notices as plain text.
class SettingsFindings extends StatelessWidget {
  const SettingsFindings({
    required this.policy,
    this.findings = const [],
    this.notices = const [],
    super.key,
  });

  SettingsFindings.status(SettingsStatus status, {Key? key})
    : this(
        policy: status.policy,
        findings: status.findings,
        notices: status.notices,
        key: key,
      );

  final String policy;
  final List<SettingFinding> findings;
  final List<SettingNotice> notices;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      spacing: 6,
      children: [
        if (findings.isNotEmpty) ...[
          Text('Outside policy $policy', style: theme.textTheme.titleSmall),
          for (final finding in findings) SettingFindingRow(finding),
        ],
        for (final notice in notices) OoInline(notice.line),
      ],
    );
  }
}

/// One finding: the setting, its value, what the rule expects, the note, the response and the
/// layer the rule came from.
class SettingFindingRow extends StatelessWidget {
  const SettingFindingRow(this.finding, {super.key});

  final SettingFinding finding;

  @override
  Widget build(BuildContext context) {
    final tokens = OoTokens.of(context);
    final small = Theme.of(context).textTheme.bodySmall;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Wrap(
          spacing: 8,
          crossAxisAlignment: WrapCrossAlignment.center,
          children: [
            Text(finding.name),
            Text('= ${finding.value}'),
            Chip(
              label: Text(finding.refuses ? 'refuse' : 'report'),
              visualDensity: VisualDensity.compact,
              side: BorderSide(
                color: finding.refuses ? tokens.danger : tokens.muted,
              ),
            ),
          ],
        ),
        Text(
          '${finding.rule.text} (${finding.layer} layer, policy ${finding.policy})',
          style: small?.copyWith(color: tokens.muted),
        ),
        if (finding.note case final note? when note.isNotEmpty)
          OoInline(note, style: small),
      ],
    );
  }
}
