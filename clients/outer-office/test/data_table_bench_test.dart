import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:outer_office/routes/oo_route.dart';
import 'package:outer_office/shell/oo_shell.dart' show OoPage;
import 'package:outer_office/widgets/oo_data_table.dart';
import 'package:shared_preferences/shared_preferences.dart';

import 'table_finders.dart';

/// What the data table costs at 200, 2,000 and 10,000 rows, and how often it narrows and sorts:
/// a key press in the search, a key on the list, a scroll, and a rebuild by a poll that brought
/// the same rows. Prints the numbers; asserts how many times the rows were narrowed.
class _Row {
  const _Row(this.id, this.name, this.handler, this.done);

  final String id;
  final String name;
  final String handler;
  final int done;
}

List<_Row> _rows(int count) => [
  for (var i = 0; i < count; i++)
    _Row(
      'r$i',
      'Agent ${(i * 7919) % count}',
      ['claude', 'codex', 'acp'][i % 3],
      (i * 31) % 97,
    ),
];

class _Counts {
  int search = 0;
  int sort = 0;
  void reset() => search = sort = 0;
}

class _Bench extends StatefulWidget {
  const _Bench({required this.counts, required this.rows, super.key});

  final _Counts counts;
  final List<_Row> rows;

  @override
  State<_Bench> createState() => _BenchState();
}

class _BenchState extends State<_Bench> {
  late List<_Row> rows = widget.rows;
  OoRoute route = const OoRoute(OoPage.agents);

  /// What a poll does: the same rows, as a new list.
  void poll() => setState(() => rows = [...rows]);

  /// What a poll does when a row changed.
  void change(int at, _Row row) => setState(() => rows = [...rows]..[at] = row);

  // Methods, as a page's own are: the same function at every build.
  Comparable<Object>? _sortName(_Row row) {
    widget.counts.sort++;
    return row.name;
  }

  String _searchOf(_Row row) {
    widget.counts.search++;
    return '${row.name} ${row.handler}';
  }

  @override
  Widget build(BuildContext context) {
    return MaterialApp(
      home: Scaffold(
        body: OoDataTable<_Row>(
          rows: rows,
          rowId: (row) => row.id,
          columns: [
            OoColumn(
              id: 'name',
              label: 'Name',
              sortKey: _sortName,
              cell: (context, row) => Text(row.name),
            ),
            OoColumn(
              id: 'handler',
              label: 'Handler',
              sortKey: (row) => row.handler,
              cell: (context, row) => Text(row.handler),
            ),
            OoColumn(
              id: 'done',
              label: 'Done',
              sortKey: (row) => row.done,
              cell: (context, row) => Text('${row.done} done'),
            ),
          ],
          route: route,
          onRoute: (next) => setState(() => route = next),
          searchText: _searchOf,
          defaultSort: ('name', true),
          onOpen: (_) {},
          noun: 'agents',
        ),
      ),
    );
  }
}

Future<(int, int)> _timed(
  List<String> out,
  String what,
  _Counts counts,
  Future<void> Function() body,
) async {
  counts.reset();
  final watch = Stopwatch()..start();
  await body();
  watch.stop();
  out.add(
    '  ${what.padRight(34)} ${(watch.elapsedMicroseconds / 1000).toStringAsFixed(1).padLeft(8)} ms'
    '   searchText x${counts.search}, sortKey x${counts.sort}',
  );
  return (counts.search, counts.sort);
}

void main() {
  for (final count in [200, 2000, 10000]) {
    testWidgets('data table at $count rows', (tester) async {
      SharedPreferences.setMockInitialValues({});
      tester.view
        ..physicalSize = const Size(1400, 900)
        ..devicePixelRatio = 1;
      addTearDown(tester.view.reset);
      OoTablePreferences.density.value = OoDensity.comfortable;
      final out = <String>['rows: $count'];
      final counts = _Counts();
      final key = GlobalKey<_BenchState>();
      final first = await _timed(out, 'first build', counts, () async {
        await tester.pumpWidget(
          _Bench(key: key, counts: counts, rows: _rows(count)),
        );
        await tester.pump();
      });
      final poll = await _timed(
        out,
        'a poll with the same rows (x5)',
        counts,
        () async {
          for (var i = 0; i < 5; i++) {
            key.currentState!.poll();
            await tester.pump();
          }
        },
      );
      final typed = await _timed(
        out,
        'a key press in the search (x1)',
        counts,
        () async {
          await tester.enterText(
            find.byKey(const ValueKey('table-search')),
            'agent 1',
          );
          await tester.pump(const Duration(milliseconds: 400));
          await tester.pump();
        },
      );
      final scrolled = await _timed(
        out,
        'a scroll (x10 drags)',
        counts,
        () async {
          for (var i = 0; i < 10; i++) {
            await tester.drag(
              find.byType(CustomScrollView),
              const Offset(0, -300),
            );
            await tester.pump();
          }
        },
      );
      await tester.tap(
        listedRows(tester)
            .map(rowOf)
            .firstWhere((row) => row.hitTestable().evaluate().isNotEmpty)
            .hitTestable(),
      );
      final keys = await _timed(
        out,
        'a key on the list (x10)',
        counts,
        () async {
          for (var i = 0; i < 10; i++) {
            await tester.sendKeyEvent(LogicalKeyboardKey.arrowDown);
            await tester.pump();
          }
        },
      );
      // ignore: avoid_print
      print(out.join('\n'));
      // Each row is read once to be sorted, and a search reads each row's text once.
      // A built row is also named for a screen reader from its search text, so it adds a read;
      // what is never read again is the whole list. Built are the rows in view and those of the
      // framework's cache extent, 0.8 of the view's height beyond it: 33 here at the top.
      const built = 35;
      expect(first.$1, lessThanOrEqualTo(built));
      expect(first.$2, count);
      expect(poll.$2, 0, reason: 'the same rows sort nothing again');
      expect(poll.$1, lessThanOrEqualTo(built * 5), reason: 'only built rows');
      expect(typed.$1, inInclusiveRange(count, count + 60));
      expect(scrolled.$2, 0, reason: 'a scroll sorts nothing');
      expect(scrolled.$1, lessThanOrEqualTo(built * 11));
      expect(keys.$2, 0, reason: 'a key on the list sorts nothing');
      expect(keys.$1, lessThanOrEqualTo(built * 11));
    });
  }

  testWidgets('a row that changed, or one more, is narrowed and sorted again', (
    tester,
  ) async {
    SharedPreferences.setMockInitialValues({});
    tester.view
      ..physicalSize = const Size(1400, 900)
      ..devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    final counts = _Counts();
    final key = GlobalKey<_BenchState>();
    final rows = [
      const _Row('a', 'Bravo', 'claude', 1),
      const _Row('b', 'Alpha', 'codex', 2),
    ];
    await tester.pumpWidget(_Bench(key: key, counts: counts, rows: rows));
    String first() => listedRows(tester).first;
    expect(first(), 'b');
    key.currentState!.change(1, const _Row('b', 'Zulu', 'codex', 2));
    await tester.pump();
    expect(first(), 'a', reason: 'b now sorts after a');
    key.currentState!.change(0, const _Row('c', 'Aardvark', 'acp', 3));
    await tester.pump();
    expect(first(), 'c');
  });

  testWidgets('at 10000 rows End, Home, a held arrow and the scroll bar', (
    tester,
  ) async {
    SharedPreferences.setMockInitialValues({});
    tester.view
      ..physicalSize = const Size(1400, 900)
      ..devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    OoTablePreferences.density.value = OoDensity.comfortable;
    final out = <String>['rows: 10000 (names sort as the rows are given)'];
    await tester.pumpWidget(
      _Bench(
        counts: _Counts(),
        rows: _rows(10000),
        key: GlobalKey<_BenchState>(),
      ),
    );
    await tester.pump();
    await tester.tap(find.text('Agent 0'));
    await tester.pumpAndSettle();
    Future<void> timed(String what, Future<void> Function() body) async {
      final watch = Stopwatch()..start();
      await body();
      out.add('  ${what.padRight(34)} ${watch.elapsedMilliseconds} ms');
    }

    final names = [for (final row in _rows(10000)) row.name]..sort();
    await timed('End', () async {
      await tester.sendKeyEvent(LogicalKeyboardKey.end);
      await tester.pumpAndSettle();
    });
    expect(find.text(names.last), findsOneWidget, reason: 'the last row shows');
    await timed('Home', () async {
      await tester.sendKeyEvent(LogicalKeyboardKey.home);
      await tester.pumpAndSettle();
    });
    expect(find.text(names.first), findsOneWidget);
    await timed('an arrow held for 100 rows', () async {
      await tester.sendKeyDownEvent(LogicalKeyboardKey.arrowDown);
      for (var i = 0; i < 100; i++) {
        await tester.sendKeyRepeatEvent(LogicalKeyboardKey.arrowDown);
        await tester.pump();
      }
      await tester.sendKeyUpEvent(LogicalKeyboardKey.arrowDown);
      await tester.pumpAndSettle();
    });
    expect(find.text(names[100]), findsOneWidget, reason: 'row 100 shows');
    // ignore: avoid_print
    print(out.join('\n'));
  });
}
