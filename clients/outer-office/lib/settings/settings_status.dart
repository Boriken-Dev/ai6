import 'package:material_ui/material_ui.dart';

import '../theme/oo_tokens.dart';
import '../wire/station.g.dart';
import '../widgets/oo_inline.dart';

/// What a rule of the policy in force expects of a value.
class SettingRule {
  const SettingRule({
    required this.expect,
    this.value,
    this.values = const [],
    this.rank,
  });

  final String expect;
  final String? value;
  final List<String> values;

  /// Which way the setting's values rank, for `at_least` and `at_most`: `ascending` when a larger
  /// value ranks higher, `descending` when a smaller one does.
  final String? rank;

  factory SettingRule.fromJson(Map<String, dynamic> json) => SettingRule(
    expect: json['expect'] as String? ?? '',
    value: json['value'] as String?,
    values: ((json['values'] as List<dynamic>?) ?? const []).cast<String>(),
    rank: json['rank'] as String?,
  );

  /// What the rule expects, in a clause that follows "the policy expects": `none`, `one of a, b
  /// or c`, `at most 24h`. [expect] is the policy's operator, spelled as the Station reports it;
  /// one along a [rank] is worded by the size of the value. The Station words it the same
  /// (`RuleView::expectation` of `ai6-diptel`), and `rule_sentences.txt` there holds both.
  String get expectation {
    final operand = value ?? '';
    // A list rule names its entries in `values`; one that names a single entry may send it as
    // the value.
    final entries = values.isNotEmpty
        ? values
        : [if (value != null && value!.isNotEmpty) value!];
    switch (expect) {
      case 'equal' || 'equal_to':
        return operand.isEmpty ? 'an empty value' : _ruleWords(operand);
      case 'within':
        final ends = operand.split('..');
        final low = ends.first;
        final high = ends.length > 1 ? ends[1] : '';
        if (low.isNotEmpty && high.isNotEmpty) {
          return 'a value from $low to $high';
        }
        if (low.isNotEmpty) return _atLeast(low);
        if (high.isNotEmpty) return _atMost(high);
        return 'any value';
      case 'one_of':
        return switch (entries) {
          [] => 'no value',
          [final only] => only,
          _ => 'one of ${_either(entries)}',
        };
      case 'at_least':
        return switch (rank) {
          'ascending' => _atLeast(operand),
          'descending' => _atMost(operand),
          _ => '$operand or what ranks above it',
        };
      case 'at_most':
        return switch (rank) {
          'ascending' => '${_atMost(operand)}, or nothing set',
          'descending' => '${_atLeast(operand)}, or nothing set',
          _ => '$operand or what ranks below it',
        };
      case 'subset_of':
        return entries.isEmpty
            ? 'an empty list'
            : 'only entries from ${_either(entries)}';
      case 'items_equal':
        return entries.isEmpty
            ? 'an empty list'
            : 'exactly these entries: ${entries.join(', ')}';
      case 'required':
        return 'a value to be set';
      case 'absent':
        return 'no value to be set';
      case 'arms':
        return switch (entries) {
          [] => 'no form',
          [final only] => 'the form to be $only',
          _ => 'the form to be one of ${_either(entries)}',
        };
      default:
        // An operator a newer Station has: its own name, as words.
        final words = expect.replaceAll('_', ' ');
        final shown = operand.isNotEmpty ? operand : values.join(', ');
        return shown.isEmpty ? words : '$words $shown';
    }
  }

  /// Whether the rule takes any value: nothing is expected, so nothing is outside it.
  bool get acceptsAny => expect == 'any';
}

/// `at most 24h`; a bound that is the largest a number can be asks for a limit and not for its size.
String _atMost(String bound) => bound.startsWith('18446744073709551615')
    ? 'a limit of any size'
    : 'at most $bound';

/// `at least 8`; the smallest step above nothing (a nanosecond, a millionth) is `more than 0`.
String _atLeast(String bound) =>
    bound == '1ns' || bound == '0.000001' ? 'more than 0' : 'at least $bound';

/// `a`, `a or b`, `a, b or c`.
/// A rule's value that is a name of the code, in words.
String _ruleWords(String value) => switch (value) {
  'none_or_verified' => 'a verified database connection, or none',
  'compartments' => 'Compartments to decide what crosses an Operation',
  _ => value,
};

String _either(List<String> values) => values.length < 2
    ? values.join()
    : '${values.take(values.length - 1).join(', ')} or ${values.last}';

/// What a person reads of a rule: "The policy default expects none. Set in the install layer."
/// The sentence of every operator the policy has; `policy` and `layer` are named as the Station
/// reports them (`layer` is `install`, `system` or `record`), and either may be empty.
String ruleSentence(SettingRule rule, {String policy = '', String layer = ''}) {
  final whose = policy.isEmpty ? 'The policy' : 'The policy $policy';
  final head = rule.acceptsAny
      ? '$whose accepts any value.'
      : '$whose expects ${rule.expectation}.';
  return layer.isEmpty ? head : '$head Set in the $layer layer.';
}

/// One value outside the policy in force, as the Station reports it.
class SettingFinding {
  const SettingFinding({
    required this.policy,
    required this.layer,
    required this.section,
    required this.key,
    required this.value,
    this.written = '',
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

  /// [value] as a person writes it; empty from a Station that does not send it.
  final String written;
  final SettingRule rule;
  final String? note;
  final String reason;

  /// `report` or `refuse`.
  final String response;

  bool get refuses => response == 'refuse';

  /// What the policy expects and where that was set, as a sentence ([ruleSentence]).
  String get sentence => ruleSentence(rule, policy: policy, layer: layer);

  /// `section key`, the way the setting is named.
  String get name => '$section $key';

  /// [written], or [value] when a Station sent none.
  String get shown => written.isEmpty ? value : written;

  factory SettingFinding.fromJson(Map<String, dynamic> json) => SettingFinding(
    policy: json['policy'] as String? ?? '',
    layer: json['layer'] as String? ?? '',
    section: json['section'] as String? ?? '',
    key: json['key'] as String? ?? '',
    value: json['value'] as String? ?? '',
    written: json['written'] as String? ?? '',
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
    written: wire.written ?? '',
    rule: SettingRule(
      expect: wire.rule.expect,
      value: wire.rule.value,
      values: wire.rule.values,
      rank: wire.rule.rank,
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
            Text('= ${finding.shown}'),
            Chip(
              label: Text(finding.refuses ? 'refuse' : 'report'),
              visualDensity: VisualDensity.compact,
              side: BorderSide(
                color: finding.refuses ? tokens.danger : tokens.muted,
              ),
            ),
          ],
        ),
        Text(finding.sentence, style: small?.copyWith(color: tokens.muted)),
        if (finding.note case final note? when note.isNotEmpty)
          OoInline(note, style: small),
      ],
    );
  }
}
