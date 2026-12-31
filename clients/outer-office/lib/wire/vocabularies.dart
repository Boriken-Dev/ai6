import 'dart:convert';

import 'package:flutter/foundation.dart' show immutable;

import 'vocabularies.g.dart';

/// One list of words the gateway declares, in its order, with what a person reads for each.
///
/// The list is open: the gateway may be newer than the app, so a word that is not in it is
/// shown as it came and stands last.
@immutable
class Vocabulary {
  const Vocabulary(this.words, [this.labels = const {}]);

  /// The list an enum schema declares, or `null` when [schema] declares none.
  static Vocabulary? tryParse(Object? schema) {
    if (schema is! Map) return null;
    final words = schema['enum'];
    if (words is! List || words.isEmpty) return null;
    if (words.any((word) => word is! String)) return null;
    final labels = schema['x-enum-labels'];
    return Vocabulary(List.unmodifiable(words.cast<String>()), {
      if (labels is Map)
        for (final MapEntry(:key, :value) in labels.entries)
          if (key is String && value is String) key: value,
    });
  }

  final List<String> words;

  /// The words whose label is not the word itself.
  final Map<String, String> labels;

  bool contains(String? word) => words.contains(word);

  /// What a person reads for [word].
  String label(String word) => labels[word] ?? word;

  /// Where [word] stands in the list, for sorting: a word not in it stands after all that are.
  int order(String word) {
    final at = words.indexOf(word);
    return at < 0 ? words.length : at;
  }

  /// The words, then those of [found] that are not among them.
  List<String> including(Iterable<String> found) => [
    ...words,
    ...{
      for (final word in found)
        if (!words.contains(word)) word,
    },
  ];
}

/// The word lists of `GET /v1/user/schemas`: what the app offers, orders and names, declared by
/// the gateway and never written again here.
///
/// Until a gateway serves them, in demo mode, and for a gateway that does not have the route or
/// one of the lists, they are the lists of the version the app was built with.
@immutable
class Vocabularies {
  const Vocabularies._(this._lists);

  /// The lists [document] declares, each one it does not declare from [fallback].
  factory Vocabularies.parse(Object? document, {Vocabularies? fallback}) {
    final properties = document is Map ? document['properties'] : null;
    return Vocabularies._({
      ...?fallback?._lists,
      if (properties is Map)
        for (final MapEntry(:key, :value) in properties.entries)
          if (Vocabulary.tryParse(value) case final list? when key is String)
            key: list,
    });
  }

  /// The lists of the version the app was built with.
  static final bundled = Vocabularies.parse(
    jsonDecode(bundledVocabulariesJson),
  );

  /// The lists in force: the board's gateway's while a person is signed in to it.
  static Vocabularies current = bundled;

  final Map<String, Vocabulary> _lists;

  Vocabulary _list(String name) => _lists[name] ?? const Vocabulary([]);

  /// The actions a role bound at an Operation, or an Operation's own role, can hold.
  Vocabulary get operationActions => _list('operation_actions');

  /// The states of a Mission or Run on the board, in the board's order.
  Vocabulary get boardStates => _list('board_states');

  /// The states in which a Mission is over.
  Vocabulary get endedStates => _list('ended_states');

  /// The states in which a Mission may have a live Run to attach to.
  Vocabulary get liveStates => _list('live_states');

  /// The states in which a Mission has not ended and is for a person to look at.
  Vocabulary get attentionStates => _list('attention_states');

  /// The board's states in which a Mission has not ended.
  List<String> get activeStates => [
    for (final state in boardStates.words)
      if (!endedStates.contains(state)) state,
  ];

  /// The states from which a retry queues a Mission's next Run.
  Vocabulary get retryStates => _list('retry_states');

  /// The states in which a Mission's Run can be resumed.
  Vocabulary get resumeStates => _list('resume_states');

  /// The states in which a Mission's Run can be interrupted.
  Vocabulary get interruptStates => _list('interrupt_states');

  /// The states of a Run with an outcome to check and to give a verdict on.
  Vocabulary get verdictStates => _list('verdict_states');

  /// The states of a filed brief whose work has not ended.
  Vocabulary get openBriefStates => _list('open_brief_states');

  /// The states of a filed brief, which the search of Missions takes.
  Vocabulary get briefStates => _list('brief_states');

  /// What a scorecard says a run came to, in the order a row lists them.
  Vocabulary get scorecardJudgments => _list('scorecard_judgments');

  /// The kinds of account a harness keeps itself, which take no provider and no settings.
  Vocabulary get accountKinds => _list('account_kinds');

  /// What a person can ask of a Station's host, in order.
  Vocabulary get stationRepairVerbs => _list('station_repair_verbs');

  /// Who or what can file a Report.
  Vocabulary get reportFilers => _list('report_filers');

  /// Where a Report stands, in the order it moves through them.
  Vocabulary get reportStates => _list('report_states');

  /// The probability yardstick, least to most likely, each labelled with its band.
  Vocabulary get reportLikelihoods => _list('report_likelihoods');

  /// How sure an assessor is of its own judgement.
  Vocabulary get reportConfidences => _list('report_confidences');

  /// What a Report can be assessed as.
  Vocabulary get reportVerdicts => _list('report_verdicts');

  /// How a Report closes.
  Vocabulary get reportOutcomes => _list('report_outcomes');

  /// The kinds of Report that hold what AI6 knows, told apart from observations by kind.
  Vocabulary get reportKinds => _list('report_kinds');

  /// How far an Agent may act, lowest first.
  Vocabulary get clearances => _list('clearances');

  /// The kinds of record the record routes serve, and what one is called.
  Vocabulary get recordKinds => _list('record_kinds');

  /// The kinds a Station may have records of its own for, on top of the global ones every
  /// Station reads: a Station's own record wins for that Station.
  Vocabulary get stationRecordKinds => _list('station_record_kinds');

  /// The kinds gated by `config.read` and `config.manage` on `config:<family>` rather than by
  /// the roster's actions.
  Vocabulary get configRecordKinds => _list('config_record_kinds');

  /// The kinds a configuration file has a table for, each labelled with that table's name.
  Vocabulary get recordTables => _list('record_tables');

  /// The kinds of subject a compartment reads in.
  Vocabulary get readInSubjects => _list('read_in_subjects');
}
