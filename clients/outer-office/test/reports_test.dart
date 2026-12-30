import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:http/testing.dart';
import 'package:material_ui/material_ui.dart';
import 'package:outer_office/main.dart';
import 'package:outer_office/reports/reports_model.dart';
import 'package:outer_office/routes/oo_route.dart';
import 'package:outer_office/shell/operation_names.dart';
import 'package:outer_office/shell/runs_page.dart';
import 'package:outer_office/wire/vocabularies.dart';
import 'package:shared_preferences/shared_preferences.dart';

import 'reader_support.dart';
import 'surface_support.dart';
import 'work_views_test.dart' show openAt;

Map<String, Object?> report(
  String id,
  String title, {
  String scope = 'operation:G',
  String state = 'open',
  String priority = 'normal',
  Map<String, Object?>? filer,
  List<Map<String, String>> links = const [],
  Map<String, Object?>? assessment,
  Map<String, Object?>? resolution,
  String kind = 'finding',
  String? handling,
  String? text,
}) => {
  'id': id,
  'scope': scope,
  'sight': 'content',
  'kind': kind,
  'severity': 'warning',
  'state': state,
  'priority': priority,
  'untrusted': filer?['type'] != 'person',
  'title': title,
  'text': text ?? 'Body of $title',
  'filer':
      filer ?? {'type': 'agent', 'agent': '007', 'run': 'r1', 'mission': 'm9'},
  'source': filer?['type'] == 'source' ? 'github:o/r#1' : 'agent:007',
  'reliability': 'F',
  'links': links,
  'created': 1_700_000_000.0,
  'updated': 1_700_000_100.0,
  'assessment': ?assessment,
  'resolution': ?resolution,
  'handling': ?handling,
};

/// The Reports the gateway holds, by scope, and what was asked of it.
class Gateway {
  Gateway(
    this.byScope, {
    this.actions = const ['mission.read', 'mission.control'],
    this.mActions = const [],
    this.searchable = const [],
    this.pageSize,
  });

  final Map<String, List<Map<String, Object?>>> byScope;

  /// Reports one read of a scope answers, as the gateway's page limit does; all when null.
  final int? pageSize;

  /// What a search of every scope finds, by kind (the shipped guides, and what a compartment
  /// gives): each as the search lists it.
  final List<Map<String, Object?>> searchable;
  final List<String> actions;

  /// What the profile says the person holds on M's own Reports.
  final List<String> mActions;
  final seen = <http.Request>[];

  /// What a PUT assessment answers: a status and a body.
  (int, Object) assessed = (200, const {});

  Future<MissionBoard> board() async {
    final board = MissionBoard(
      apiOrigin: Uri.parse('https://oo.example'),
      pollInterval: null,
      client: MockClient((request) async {
        seen.add(request);
        http.Response json(Object body, [int status = 200]) => http.Response(
          jsonEncode(body),
          status,
          headers: {'content-type': 'application/json'},
        );
        final path = request.url.path;
        if (path == '/v1/reports' && request.method == 'POST') {
          final body = jsonDecode(request.body) as Map<String, dynamic>;
          return json({
            ...body,
            'id': 'new-entry',
            'sight': 'content',
            'state': 'standing',
            'revision': 1,
          }, 201);
        }
        if (path == '/v1/reports' && request.method == 'GET') {
          final scope = request.url.queryParameters['scope'];
          final mission = request.url.queryParameters['mission'];
          if (request.url.queryParameters['words'] != null) {
            final kind = request.url.queryParameters['kind'];
            final found = [
              for (final one in searchable)
                if (kind == null || one['kind'] == kind) one,
            ];
            return json({'reports': found, 'total': found.length});
          }
          final all = [for (final list in byScope.values) ...list];
          final shown = scope != null
              ? byScope[scope] ?? const []
              : [
                  for (final one in all)
                    if ((one['links'] as List).any(
                      (link) => (link as Map)['id'] == mission,
                    ))
                      one,
                ];
          final skip =
              int.tryParse(request.url.queryParameters['offset'] ?? '') ?? 0;
          final page = pageSize == null
              ? shown
              : shown.skip(skip).take(pageSize!).toList();
          return json({
            'reports': page,
            'more': pageSize != null && page.length >= pageSize!,
            'priorities': ['critical', 'high', 'normal', 'low'],
            'classifications': ['unclassified', 'restricted'],
            'handlings': ['operation', 'compartments', 'peers'],
          });
        }
        if (path.startsWith('/v1/reports/sources/')) {
          return json({
            'source': Uri.decodeComponent(
              path.substring('/v1/reports/sources/'.length),
            ),
            'reliability': 'B',
            'rated': true,
            'counted': 6,
            'confirmed': 5,
            'rule': {
              'min_reports': 5,
              'counts': ['mission_done'],
              'confirms': ['mission_done'],
              'bands': [90, 75, 50, 25],
            },
            'reports': [
              report(
                'r-old',
                'An older finding',
                state: 'closed',
                resolution: {'by': 'm', 'at': 1.0, 'outcome': 'mission_done'},
              ),
            ],
          });
        }
        if (path.startsWith('/v1/reports/')) {
          final id = Uri.decodeComponent(path.split('/')[3]);
          if (path.endsWith('/document')) {
            return json({
              'markdown': '---\nid: "$id"\n---\n\nThe text of $id',
              'references': <Object>[],
              'trackers': <Object>[],
            });
          }
          if (request.method == 'DELETE') return json({'forgotten': id});
          if (request.method == 'PUT' && !path.endsWith('/assessment')) {
            final body = jsonDecode(request.body) as Map<String, dynamic>;
            return json({
              'id': id,
              'sight': 'content',
              'scope': 'global',
              ...body,
              'state': 'standing',
            });
          }
          if (request.method == 'PUT') {
            return json(assessed.$2, assessed.$1);
          }
          if (request.method == 'POST') {
            return json(report(id, 'Reopened', state: 'open'));
          }
          for (final list in [...byScope.values, searchable]) {
            for (final one in list) {
              if (one['id'] == id) return json(one);
            }
          }
          return json({'error': 'No such report.'}, 404);
        }
        return switch (path) {
          '/v1/auth/login' => json({'token': 'user-token'}, 201),
          '/v1/board' => json([
            {
              'operation_id': 'G',
              'mission_id': 'm1',
              'run_id': 'run-1',
              'state': 'working',
              'sequence': 1,
              'updated_at': 100.0,
            },
          ]),
          '/v1/stations' => json({
            'headquarters_station': null,
            'stations': <Object>[],
          }),
          '/v1/user/profile' => json({
            'person_id': 'operator-007',
            'name': 'operator',
            'display_name': null,
            'groups': [],
            'expires_at': 1_900_000_000,
            'operations': [
              {'operation_id': 'G', 'name': 'Guatiao', 'actions': actions},
              {'operation_id': 'L', 'name': 'LineupMux', 'actions': actions},
            ],
            'stations': [],
            'reports': mActions,
          }),
          _ => json(const <Object>[]),
        };
      }),
    );
    await board.login('operator', 'secret');
    addTearDown(board.dispose);
    return board;
  }

  /// The PUT assessments sent, decoded.
  List<Map<String, dynamic>> get puts => [
    for (final request in seen)
      if (request.method == 'PUT' && request.url.path.endsWith('/assessment'))
        jsonDecode(request.body) as Map<String, dynamic>,
  ];
}

Gateway twoOperations() => Gateway({
  'operation:G': [
    report('r1', 'The release notes name 0.3', priority: 'high'),
    report(
      'r2',
      'Rotate the deploy key',
      state: 'assessed',
      filer: {'type': 'person', 'person': 'ana'},
      assessment: {
        'verdict': 'mission',
        'by': 'person:ana',
        'at': 1_700_000_050.0,
        'comment': 'Worth a Mission',
        'judgement': {'likelihood': 'likely', 'confidence': 'moderate'},
      },
    ),
  ],
  'operation:L': [
    report(
      'r3',
      'Issue gh#12 changed',
      scope: 'operation:L',
      priority: 'low',
      kind: 'source-item',
      filer: {'type': 'source', 'source': 'github', 'item': 'o/r#12'},
    ),
  ],
});

void main() {
  setUp(() {
    SharedPreferences.setMockInitialValues({});
    OperationNames.use(const {'G': 'Guatiao', 'L': 'LineupMux'});
  });

  testWidgets('the page lists the Reports of every Operation, by Operation and '
      'state', (tester) async {
    final gateway = twoOperations();
    await openAt(
      tester,
      await gateway.board(),
      '/reports',
      size: const Size(1400, 2000),
    );
    expect(find.text('The release notes name 0.3'), findsOneWidget);
    expect(find.text('Rotate the deploy key'), findsOneWidget);
    expect(find.text('Issue gh#12 changed'), findsOneWidget);
    expect(find.text('Guatiao'), findsWidgets);
    expect(find.text('LineupMux'), findsWidgets);
    expect(find.text('open'), findsNWidgets(2));
    expect(find.text('assessed'), findsOneWidget);
    expect(find.text('Reports'), findsWidgets, reason: 'the rail has the page');
    final scopes = [
      for (final request in gateway.seen)
        if (request.url.path == '/v1/reports')
          request.url.queryParameters['scope'],
    ];
    expect(
      scopes.whereType<String>(),
      unorderedEquals([
        'operation:G',
        'operation:L',
        'global',
        'person:operator-007',
      ]),
      reason: 'each Operation, and what everyone and this person know',
    );
  });

  testWidgets('a scope with more Reports than one page holds is read page by '
      'page until the last, so none past the cap is missing', (tester) async {
    final gateway = Gateway({
      'operation:G': [
        for (var index = 0; index < 5; index++)
          report('p$index', 'Notice number $index'),
      ],
    }, pageSize: 2);
    await openAt(tester, await gateway.board(), '/reports');
    final offsets = [
      for (final request in gateway.seen)
        if (request.url.path == '/v1/reports' &&
            request.url.queryParameters['scope'] == 'operation:G')
          request.url.queryParameters['offset'],
    ];
    expect(offsets, [null, '2', '4']);
  });

  testWidgets('the state and Operation filters narrow the list', (
    tester,
  ) async {
    await openAt(tester, await twoOperations().board(), '/reports?state=open');
    expect(find.text('Rotate the deploy key'), findsNothing);
    expect(find.text('The release notes name 0.3'), findsOneWidget);
    expect(find.text('Issue gh#12 changed'), findsOneWidget);
  });

  testWidgets('the Operation filter keeps only that Operation', (tester) async {
    await openAt(
      tester,
      await twoOperations().board(),
      '/reports?operation=L&state=open',
    );
    expect(find.text('The release notes name 0.3'), findsNothing);
    expect(find.text('Issue gh#12 changed'), findsOneWidget);
  });

  testWidgets('a Report opens beside the list with its assessment and filer', (
    tester,
  ) async {
    await openAt(
      tester,
      await twoOperations().board(),
      '/reports?report_id=r2',
    );
    expect(find.text('Rotate the deploy key'), findsWidgets);
    expect(find.text('ASSESSMENT'), findsOneWidget);
    expect(find.text('Mission'), findsOneWidget);
    expect(find.text('Worth a Mission'), findsOneWidget);
    expect(
      find.text('Judged likely (55-75%), moderate confidence'),
      findsOneWidget,
    );
    expect(find.text('Reopen this Report'), findsOneWidget);
    expect(find.text('Assess this Report'), findsNothing);
  });

  testWidgets('a Report whose question its charge referred says what was '
      'recommended and what the expiry does', (tester) async {
    final gateway = Gateway({
      'operation:G': [
        {
          ...report(
            'r1',
            'Drop the old API',
            state: 'assessed',
            assessment: {
              'verdict': 'decision',
              'by': 'charge:operation:G',
              'at': 1_700_000_050.0,
              'waits_for': 'May we drop it?',
            },
          ),
          'referred': {
            'by': 'charge:operation:G',
            'recommended': 'reject',
            'reason': 'clients still call it',
            'on_expiry': 'enact_recommendation',
          },
        },
      ],
    });
    await openAt(tester, await gateway.board(), '/reports?report_id=r1');
    expect(find.text('Asked: May we drop it?'), findsOneWidget);
    expect(find.text('Reject'), findsOneWidget);
    expect(find.text('clients still call it'), findsOneWidget);
    expect(
      find.text('settled as recommended (reject), with no person'),
      findsOneWidget,
    );
  });

  testWidgets('a Report says who rejected the last question about it', (
    tester,
  ) async {
    final gateway = Gateway({
      'operation:G': [
        {
          ...report('r1', 'Drop the old API'),
          'rejected': {
            'request': 'gi-0',
            'by': 'ana',
            'at': 1_700_000_050.0,
            'note': 'keep it',
          },
        },
      ],
    });
    await openAt(tester, await gateway.board(), '/reports?report_id=r1');
    expect(find.text('Rejected before by'), findsOneWidget);
    expect(find.text('keep it'), findsOneWidget);
  });

  testWidgets(
    'a Report whose text carries a surface draws it beside the text',
    (tester) async {
      final gateway = Gateway({
        'operation:G': [
          report(
            'r1',
            'A view',
            text: 'Before.\n${fenced(validSurface())}\nAfter.',
          ),
        ],
      });
      await openAt(tester, await gateway.board(), '/reports?report_id=r1');
      expect(drawnSurface, findsOneWidget);
      expect(surfaceWords, findsOneWidget);
      final text = find.byKey(const ValueKey('report-text'));
      expect(
        find.descendant(
          of: text,
          matching: find.textContaining('Before.', findRichText: true),
        ),
        findsOneWidget,
      );
      expect(
        find.descendant(
          of: text,
          matching: find.textContaining('After.', findRichText: true),
        ),
        findsOneWidget,
      );
      expect(surfaceNotice, findsNothing);
    },
  );

  testWidgets('a Report whose surface is not valid shows its text and a '
      'notice', (tester) async {
    final gateway = Gateway({
      'operation:G': [
        report(
          'r1',
          'A view',
          text: 'Before.\n${fenced(brokenSurface())}\nAfter.',
        ),
      ],
    });
    await openAt(tester, await gateway.board(), '/reports?report_id=r1');
    expect(drawnSurface, findsNothing);
    expect(surfaceNotice, findsOneWidget);
    expect(find.textContaining('Before.', findRichText: true), findsOneWidget);
    expect(find.textContaining('After.', findRichText: true), findsOneWidget);
  });

  testWidgets('a Report is drawn as Markdown: a page of the app opens, an '
      'address outside is shown first', (tester) async {
    final system = fakeSystem();
    final gateway = Gateway({
      'operation:G': [
        report(
          'r1',
          'Nightly',
          text:
              '# Findings\n\nThe gate is **slow**: read '
              '[the log](https://ci.test/7) or [the Runs](app:/runs).',
        ),
      ],
    });
    await openAt(tester, await gateway.board(), '/reports?report_id=r1');
    final drawn = plainText(tester);
    expect(drawn, contains('The gate is slow: read the log or the Runs.'));
    expect(drawn, isNot(contains('# Findings')));

    await tapWords(tester, 'the log');
    expect(shownAddress(tester), 'https://ci.test/7');
    expect(system.launches, isEmpty);
    await tester.pump(const Duration(milliseconds: 600));
    await tester.tap(find.text('Cancel'));
    await tester.pumpAndSettle();

    await tapWords(tester, 'the Runs');
    expect(find.byType(RunsPage), findsOneWidget);
    expect(system.launches, isEmpty);
  });

  testWidgets('a Report whose surface calls a function draws nothing of it', (
    tester,
  ) async {
    final gateway = Gateway({
      'operation:G': [
        report('r1', 'Calls', text: 'Words.\n${fenced(functionSurface())}'),
      ],
    });
    await openAt(tester, await gateway.board(), '/reports?report_id=r1');
    expect(drawnSurface, findsNothing);
    expect(surfaceNotice, findsOneWidget);
    expect(find.textContaining('Words.', findRichText: true), findsOneWidget);
  });

  testWidgets('a person assesses an open Report and the Report shows it', (
    tester,
  ) async {
    final gateway = twoOperations();
    gateway.assessed = (
      200,
      report(
        'r1',
        'The release notes name 0.3',
        state: 'assessed',
        priority: 'high',
        assessment: {
          'verdict': 'mission',
          'by': 'person:operator-007',
          'at': 1_700_000_200.0,
          'comment': 'The notes are wrong',
          'judgement': {'likelihood': 'highly_likely', 'confidence': 'high'},
        },
      ),
    );
    await openAt(tester, await gateway.board(), '/reports?report_id=r1');
    expect(find.text('Assess this Report'), findsOneWidget);

    await tester.tap(find.text('Assess this Report'));
    await tester.pumpAndSettle();
    // A Report that is not a Source item must name its Mission.
    await tester.enterText(
      find.byKey(const ValueKey('reason')),
      'The notes are wrong',
    );
    await tester.tap(find.text('Save the assessment'));
    await tester.pumpAndSettle();
    expect(find.text('Name the Mission this Report is about.'), findsOneWidget);
    expect(
      gateway.puts,
      isEmpty,
      reason: 'nothing sent that cannot be accepted',
    );

    await tester.enterText(find.byKey(const ValueKey('mission')), 'm1');
    await tester.tap(find.byKey(const ValueKey('pick-Likelihood')));
    await tester.pumpAndSettle();
    await tester.tap(find.text('highly likely (80-90%)').last);
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(const ValueKey('pick-Confidence')));
    await tester.pumpAndSettle();
    await tester.tap(find.text('high').last);
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(const ValueKey('pick-Priority')));
    await tester.pumpAndSettle();
    await tester.tap(find.text('critical').last);
    await tester.pumpAndSettle();
    await tester.tap(find.text('Save the assessment'));
    await tester.pumpAndSettle();

    expect(gateway.puts, [
      {
        'assessment': 'mission',
        'reason': 'The notes are wrong',
        'mission': 'm1',
        'priority': 'critical',
        'likelihood': 'highly_likely',
        'confidence': 'high',
      },
    ]);
    expect(find.text('ASSESSMENT'), findsOneWidget);
    expect(find.text('The notes are wrong'), findsOneWidget);
    expect(find.text('Reopen this Report'), findsOneWidget);
  });

  testWidgets(
    'a Report is assessed with the verdicts of the gateway, one the app '
    'does not know among them',
    (tester) async {
      addTearDown(() => Vocabularies.current = Vocabularies.bundled);
      final gateway = twoOperations();
      await openAt(tester, await gateway.board(), '/reports?report_id=r1');
      Vocabularies.current = Vocabularies.parse({
        'properties': {
          'report_verdicts': {
            'enum': ['accepted', 'set_aside'],
            'x-enum-labels': {'set_aside': 'Set aside for the next review'},
          },
        },
      }, fallback: Vocabularies.bundled);
      await tester.tap(find.text('Assess this Report'));
      await tester.pumpAndSettle();
      expect(tester.takeException(), isNull);
      expect(find.text('Set aside for the next review'), findsOneWidget);
      await tester.enterText(
        find.byKey(const ValueKey('reason')),
        'Next month',
      );
      await tester.tap(find.text('Save the assessment'));
      await tester.pumpAndSettle();
      final put = gateway.seen.lastWhere((request) => request.method == 'PUT');
      expect(jsonDecode(put.body), {
        'assessment': 'set_aside',
        'reason': 'Next month',
      });
    },
  );

  testWidgets('a Source item is queued with no Mission named', (tester) async {
    final gateway = twoOperations();
    gateway.assessed = (
      200,
      report(
        'r3',
        'Issue gh#12 changed',
        scope: 'operation:L',
        state: 'assessed',
      ),
    );
    await openAt(tester, await gateway.board(), '/reports?report_id=r3');
    await tester.tap(find.text('Assess this Report'));
    await tester.pumpAndSettle();
    expect(
      find.textContaining('Leave empty to queue this Source item'),
      findsOneWidget,
    );
    await tester.enterText(find.byKey(const ValueKey('reason')), 'Queue it');
    await tester.tap(find.text('Save the assessment'));
    await tester.pumpAndSettle();
    expect(gateway.puts, [
      {'assessment': 'mission', 'reason': 'Queue it'},
    ]);
  });

  testWidgets('awaiting takes a question and a deadline, and the refusal text '
      'shows', (tester) async {
    final gateway = twoOperations();
    gateway.assessed = (
      403,
      {'error': 'Assessing a report needs mission.control on its Operation.'},
    );
    await openAt(tester, await gateway.board(), '/reports?report_id=r1');
    await tester.tap(find.text('Assess this Report'));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(const ValueKey('assessment')));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Awaiting an answer').last);
    await tester.pumpAndSettle();
    await tester.enterText(
      find.byKey(const ValueKey('question')),
      'Is it deployed?',
    );
    await tester.enterText(find.byKey(const ValueKey('wait')), '2');
    await tester.enterText(find.byKey(const ValueKey('reason')), 'Ask first');
    await tester.tap(find.text('Save the assessment'));
    await tester.pumpAndSettle();
    expect(gateway.puts, [
      {
        'assessment': 'awaiting',
        'reason': 'Ask first',
        'question': 'Is it deployed?',
        'wait_seconds': 7200,
      },
    ]);
    expect(
      find.text('Assessing a report needs mission.control on its Operation.'),
      findsOneWidget,
      reason: 'the gateway\'s own words',
    );
    expect(
      find.text('Save the assessment'),
      findsOneWidget,
      reason: 'still open',
    );
  });

  testWidgets('without mission.control the action is disabled and says what it '
      'needs', (tester) async {
    final gateway = Gateway(
      {
        'operation:G': [report('r1', 'The release notes name 0.3')],
      },
      actions: const ['mission.read'],
    );
    await openAt(tester, await gateway.board(), '/reports?report_id=r1');
    final button = tester.widget<FilledButton>(
      find.widgetWithText(FilledButton, 'Assess this Report'),
    );
    expect(button.onPressed, isNull);
    expect(find.textContaining('needs mission.control'), findsOneWidget);
  });

  testWidgets('a source\'s standing opens from the Report', (tester) async {
    await openAt(
      tester,
      await twoOperations().board(),
      '/reports?report_id=r3',
    );
    await tester.tap(find.text('Source standing'));
    await tester.pumpAndSettle();
    expect(find.text('Reliability B'), findsOneWidget);
    expect(find.text('5 of 6 counted Reports confirmed.'), findsOneWidget);
    expect(find.text('An older finding'), findsOneWidget);
    expect(find.text('Mission done'), findsOneWidget);
  });

  testWidgets('reopening asks why and sends it', (tester) async {
    final gateway = twoOperations();
    await openAt(tester, await gateway.board(), '/reports?report_id=r2');
    await tester.tap(find.text('Reopen this Report'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Reopen'));
    await tester.pumpAndSettle();
    expect(find.text('Say why it comes back.'), findsOneWidget);
    await tester.enterText(
      find.byKey(const ValueKey('reopen-reason')),
      'The answer came',
    );
    await tester.tap(find.text('Reopen'));
    await tester.pumpAndSettle();
    final posts = [
      for (final request in gateway.seen)
        if (request.method == 'POST' && request.url.path.contains('/reports/'))
          request,
    ];
    expect(posts.single.url.path, '/v1/reports/r2/reopen');
    expect(jsonDecode(posts.single.body), {'reason': 'The answer came'});
  });

  testWidgets('a Mission page shows the Reports it resolves and those filed '
      'during it', (tester) async {
    final gateway = Gateway({
      'operation:G': [
        report(
          'r-spawn',
          'The notes are stale',
          state: 'assessed',
          filer: {'type': 'person', 'person': 'ana'},
          links: [
            {'kind': 'mission', 'id': 'm1'},
          ],
        ),
        report(
          'r-during',
          'A flaky test turned up',
          filer: {
            'type': 'agent',
            'agent': '007',
            'run': 'r1',
            'mission': 'm1',
          },
          links: [
            {'kind': 'mission', 'id': 'm1'},
          ],
        ),
        report('r-other', 'Unrelated'),
      ],
    });
    await openAt(
      tester,
      await gateway.board(),
      '/missions?operation_id=G&mission_id=m1&tab=review',
      size: const Size(1400, 1800),
    );
    expect(find.text('REPORTS'), findsOneWidget);
    expect(find.text('It was begun for, or resolves'), findsOneWidget);
    expect(find.textContaining('The notes are stale'), findsOneWidget);
    expect(find.text('Filed while it ran'), findsOneWidget);
    expect(find.textContaining('A flaky test turned up'), findsOneWidget);
    expect(find.textContaining('Unrelated'), findsNothing);
    final asked = [
      for (final request in gateway.seen)
        if (request.url.path == '/v1/reports') request.url.queryParameters,
    ];
    expect(asked.any((query) => query['mission'] == 'm1'), isTrue);

    await tester.tap(find.textContaining('The notes are stale'));
    await tester.pumpAndSettle();
    expect(
      find.text('Body of The notes are stale', findRichText: true),
      findsOneWidget,
    );
  });

  test('a Reports route keeps its filters in the link', () {
    final route = OoRoute.parseUri(
      'app:/reports?operation=G&state=open,assessed&report_id=r1',
    );
    expect(route.listOf('state'), ['open', 'assessed']);
    expect(
      route.toUri(),
      'app:/reports?report_id=r1&operation=G&state=open,assessed',
    );
  });

  test('the likelihood reads in the yardstick\'s words with its band', () {
    const judgement = ReportJudgement(
      likelihood: 'realistic_possibility',
      confidence: 'low',
    );
    expect(judgement.words, 'realistic possibility (40-50%), low confidence');
  });
  for (final (name, size) in [
    ('desktop', const Size(1400, 1000)),
    ('phone', const Size(390, 1600)),
  ]) {
    testWidgets('a question may go only as far as the Report\'s handling mark, '
        'at $name width', (tester) async {
      final gateway = Gateway({
        'operation:G': [
          report('r1', 'Marked for compartments', handling: 'compartments'),
        ],
      });
      await openAt(
        tester,
        await gateway.board(),
        '/reports?report_id=r1',
        size: size,
      );
      await tester.tap(find.text('Assess this Report'));
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(const ValueKey('assessment')));
      await tester.pumpAndSettle();
      await tester.tap(find.text('Awaiting an answer').last);
      await tester.pumpAndSettle();
      await tester.enterText(find.byKey(const ValueKey('question')), 'Who?');
      await tester.enterText(find.byKey(const ValueKey('wait')), '1');
      await tester.enterText(find.byKey(const ValueKey('reason')), 'Ask');
      await tester.ensureVisible(find.byKey(const ValueKey('via')));
      await tester.tap(find.byKey(const ValueKey('via')));
      await tester.pumpAndSettle();
      expect(find.text('peers'), findsNothing, reason: 'wider than its mark');
      expect(find.text('operation'), findsWidgets);
      await tester.tap(find.text('compartments').last);
      await tester.pumpAndSettle();
      await tester.tap(find.text('Save the assessment'));
      await tester.pumpAndSettle();
      expect(gateway.puts, [
        {
          'assessment': 'awaiting',
          'reason': 'Ask',
          'question': 'Who?',
          'wait_seconds': 3600,
          'via': 'compartments',
        },
      ]);
    });

    testWidgets("M's own Reports are listed for who holds config:reports, at "
        '$name width', (tester) async {
      final gateway = Gateway(
        {
          'operation:G': [report('r1', 'In Guatiao')],
          'm': [report('rm', 'Upstream advisory', scope: 'm')],
        },
        mActions: const ['station.read'],
      );
      await openAt(tester, await gateway.board(), '/reports', size: size);
      expect(find.text('Upstream advisory'), findsOneWidget);
      final scopes = [
        for (final request in gateway.seen)
          if (request.url.path == '/v1/reports')
            request.url.queryParameters['scope'],
      ];
      expect(
        scopes.whereType<String>(),
        unorderedEquals([
          'operation:G',
          'operation:L',
          'm',
          'global',
          'person:operator-007',
        ]),
      );

      // Reading M's Reports is not assessing them: that is station.configure.
      await tester.tap(find.text('Upstream advisory'));
      await tester.pumpAndSettle();
      final button = tester.widget<FilledButton>(
        find.widgetWithText(FilledButton, 'Assess this Report'),
      );
      expect(button.onPressed, isNull);
    });
  }

  testWidgets('a person without config:reports is not shown M and does not '
      'ask for it', (tester) async {
    final gateway = Gateway({
      'operation:G': [report('r1', 'In Guatiao')],
    });
    await openAt(tester, await gateway.board(), '/reports');
    final scopes = [
      for (final request in gateway.seen)
        if (request.url.path == '/v1/reports')
          request.url.queryParameters['scope'],
    ];
    expect(
      scopes.whereType<String>(),
      unorderedEquals([
        'operation:G',
        'operation:L',
        'global',
        'person:operator-007',
      ]),
    );
  });
}
