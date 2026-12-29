import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:outer_office/assistant/own_agent_page.dart';
import 'package:outer_office/assistant/views_catalog.dart';
import 'package:outer_office/reports/reports_model.dart';
import 'package:outer_office/shell/oo_shell.dart';
import 'package:outer_office/wire/app_routes.g.dart';
import 'package:outer_office/wire/view_catalog.g.dart';
import 'package:outer_office/wire/vocabularies.dart';

void main() {
  test('every list the app asks for is in the document it was built with', () {
    final words = Vocabularies.bundled;
    for (final (name, list) in [
      ('operation_actions', words.operationActions),
      ('board_states', words.boardStates),
      ('ended_states', words.endedStates),
      ('live_states', words.liveStates),
      ('attention_states', words.attentionStates),
      ('brief_states', words.briefStates),
      ('scorecard_judgments', words.scorecardJudgments),
      ('account_kinds', words.accountKinds),
      ('report_states', words.reportStates),
      ('report_likelihoods', words.reportLikelihoods),
      ('report_confidences', words.reportConfidences),
      ('report_verdicts', words.reportVerdicts),
      ('report_outcomes', words.reportOutcomes),
      ('report_kinds', words.reportKinds),
      ('clearances', words.clearances),
      ('record_kinds', words.recordKinds),
      ('station_record_kinds', words.stationRecordKinds),
      ('config_record_kinds', words.configRecordKinds),
      ('record_tables', words.recordTables),
      ('read_in_subjects', words.readInSubjects),
    ]) {
      expect(list.words, isNotEmpty, reason: name);
    }
    expect(words.boardStates.words, boardStates);
    expect(words.activeStates, isNot(contains('done')));
    expect(words.activeStates, contains('verifying'));
  });

  test('a word that is not in a list is shown as it came and stands last', () {
    const list = Vocabulary(['a', 'b'], {'a': 'First'});
    expect(list.label('a'), 'First');
    expect(list.label('b'), 'b');
    expect(list.label('newer_word'), 'newer_word');
    expect(list.order('newer_word'), greaterThan(list.order('b')));
    expect(list.including(['b', 'z', 'z']), ['a', 'b', 'z']);
    expect(
      const ReportJudgement(
        likelihood: 'coin_toss',
        confidence: 'absolute',
      ).words,
      'coin_toss, absolute confidence',
    );
    expect(
      const ReportJudgement(likelihood: 'likely', confidence: 'high').words,
      'likely (55-75%), high confidence',
    );
  });

  test('what declares no list is no list', () {
    for (final schema in [
      null,
      'words',
      {'type': 'string'},
      {'enum': <Object>[]},
      {
        'enum': ['a', 7],
      },
    ]) {
      expect(Vocabulary.tryParse(schema), isNull, reason: '$schema');
    }
  });

  test('the generated table of pages is the pages of the app', () {
    expect(
      routeTable.keys,
      unorderedEquals([for (final page in OoPage.values) page.id]),
    );
  });

  test('a catalog that says the same leaves the drawn views alone', () {
    var changes = 0;
    void changed() => changes++;
    ViewsCatalog.inForce.addListener(changed);
    addTearDown(() => ViewsCatalog.inForce.removeListener(changed));
    ViewsCatalog.use(ViewsCatalog.parse(jsonDecode(bundledViewCatalogJson)));
    expect(changes, 0);
    expect(() => ViewsCatalog.parse(const []), throwsFormatException);
    expect(() => ViewsCatalog.parse(const {}), throwsFormatException);
  });

  test('adapters are read as sent, and none is no error', () {
    expect(AgentAdapter.listFromJson(null), isEmpty);
    expect(AgentAdapter.listFromJson('x'), isEmpty);
    final read = AgentAdapter.listFromJson([
      {'name': 'Ours', 'command': 'ours --acp', 'note': 'Sign in first.'},
      {'name': 'Theirs', 'command': 'theirs'},
      {'name': 'no command'},
    ]);
    expect([for (final adapter in read) adapter.name], ['Ours', 'Theirs']);
    expect(read.first.note, 'Sign in first.');
    expect(read.last.note, isNull);
  });
}
