/// One `SettingFinding` as the gateway answers it.
Map<String, Object?> settingFinding({
  String policy = 'default',
  String layer = 'record',
  String section = 'station',
  required String key,
  required String value,
  String expect = 'equal',
  String? ruleValue,
  String? rank,
  String? note,
  String response = 'report',
}) => {
  'policy': policy,
  'layer': layer,
  'section': section,
  'key': key,
  'value': value,
  'rule': {
    'expect': expect,
    'value': ?ruleValue,
    'values': <String>[],
    'rank': ?rank,
  },
  'note': ?note,
  'reason': 'differs',
  'response': response,
};

/// The finding of `station peers.pin = true` against the default policy.
final peersPinFinding = settingFinding(
  key: 'peers.pin',
  value: 'true',
  ruleValue: 'false',
);
