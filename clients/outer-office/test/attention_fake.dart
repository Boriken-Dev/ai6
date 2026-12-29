/// The gateway's attention summary as a fake serves it: [items] and [coverage] in the wire
/// shape of `GET /v1/user/attention`.
Map<String, Object?> attentionBody({
  List<Map<String, Object?>> items = const [],
  List<Map<String, Object?>> coverage = const [],
  double checkedAt = 1_900_000_000,
  int omitted = 0,
  int? current,
}) => {
  'checked_at': checkedAt,
  'scope': {'kind': 'all', 'label': 'All accessible Operations'},
  'items': items,
  'omitted': omitted,
  'current': ?current,
  'coverage': coverage,
  'complete': !coverage.any((read) => (read['unavailable'] as List).isNotEmpty),
  'headline': '',
};

/// The kinds the gateway says need a person (`attention_of` in `attention.rs`); every other kind is
/// worth a look.
const needsPersonKinds = {
  'green_ink',
  'secret_prompt',
  'held_brief',
  'mission_proposal',
  'assistant_proposal',
  'login_needs_person',
  'environment_unreviewed',
  'destination_unreviewed',
};

/// One item of the summary; its `attention` is the gateway's for its kind unless [attention] says.
Map<String, Object?> attentionEntry({
  required String id,
  required String kind,
  required String title,
  required Map<String, Object?> route,
  String condition = 'current',
  String scope = 'operation:operation-alpha',
  String? detail,
  double? since,
  String? attention,
  double checkedAt = 1_900_000_000,
}) => {
  'id': id,
  'kind': kind,
  'attention':
      attention ??
      (needsPersonKinds.contains(kind) ? 'needs_person' : 'worth_a_look'),
  'condition': condition,
  'title': title,
  'detail': ?detail,
  'entity': {'kind': 'brief', 'id': id},
  'route': route,
  'scope': scope,
  'checked_at': checkedAt,
  'since': ?since,
};

/// A source read as [status] (`checked`, `not_permitted` or `unavailable`) for one scope.
Map<String, Object?> attentionRead(
  String source,
  String label,
  String status, {
  String scope = 'operation:operation-alpha',
}) => {
  'source': source,
  'label': label,
  'status': status,
  'checked': status == 'checked' ? [scope] : <String>[],
  'not_permitted': status == 'not_permitted' ? [scope] : <String>[],
  'unavailable': status == 'unavailable' ? [scope] : <String>[],
  'checked_at': 1_900_000_000.0,
};
