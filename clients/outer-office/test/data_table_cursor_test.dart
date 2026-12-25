import 'package:caney/shell.dart' show ItemTable;
import 'package:flutter/gestures.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:outer_office/routes/oo_route.dart';
import 'package:outer_office/shell/oo_shell.dart' show OoPage;
import 'package:outer_office/widgets/oo_data_table.dart';
import 'package:shared_preferences/shared_preferences.dart';
import 'package:url_launcher_platform_interface/url_launcher_platform_interface.dart';

import 'link_open_test.dart' show FakeLauncher;
import 'table_finders.dart';

/// The keyboard's place in the table is a row, not a number: it goes with its row when a poll
/// brings another above it, Enter opens that row, and the keys show it.
class _Item {
  const _Item(this.id, this.name);

  final String id;
  final String name;
}

List<_Item> _items(int count, {int from = 0}) => [
  for (var i = from; i < from + count; i++) _Item('i$i', 'Item $i'),
];

class _Polled extends StatefulWidget {
  const _Polled({
    required this.rows,
    required this.opened,
    this.address,

    super.key,
  });

  final List<_Item> rows;
  final List<String> opened;
  final Uri? Function(_Item row)? address;

  @override
  State<_Polled> createState() => _PolledState();
}

class _PolledState extends State<_Polled> {
  late List<_Item> rows = widget.rows;

  /// What a poll does: another list, a row more above the first.
  void poll(List<_Item> next) => setState(() => rows = next);

  @override
  Widget build(BuildContext context) => MaterialApp(
    home: Scaffold(
      body: OoDataTable<_Item>(
        rows: rows,
        rowId: (row) => row.id,
        narrowed: true,
        columns: [
          OoColumn(
            id: 'name',
            label: 'Name',
            cell: (context, row) => Text(row.name),
          ),
        ],
        route: const OoRoute(OoPage.agents),
        onRoute: (_) {},
        searchText: (row) => row.name,

        address: widget.address,
        onOpen: (row) => widget.opened.add(row.id),
        noun: 'items',
      ),
    ),
  );
}

Future<void> _show(WidgetTester tester, Widget table) async {
  SharedPreferences.setMockInitialValues({});
  tester.view
    ..physicalSize = const Size(1400, 900)
    ..devicePixelRatio = 1;
  addTearDown(tester.view.reset);
  OoTablePreferences.density.value = OoDensity.comfortable;
  await tester.pumpWidget(table);
  await tester.pumpAndSettle();
}

void main() {
  testWidgets('a row a poll brings above the marked one leaves it marked', (
    tester,
  ) async {
    final opened = <String>[];
    final key = GlobalKey<_PolledState>();
    await _show(
      tester,
      _Polled(key: key, rows: _items(5, from: 1), opened: opened),
    );
    await tester.tap(find.text('Item 2'));
    await tester.pumpAndSettle();
    expect(opened, ['i2']);

    key.currentState!.poll([
      const _Item('i0', 'Item 0'),
      ..._items(5, from: 1),
    ]);
    await tester.pumpAndSettle();
    await tester.sendKeyEvent(LogicalKeyboardKey.enter);
    await tester.pumpAndSettle();
    expect(opened, ['i2', 'i2'], reason: 'Enter opens the row that was marked');

    await tester.sendKeyEvent(LogicalKeyboardKey.arrowDown);
    await tester.sendKeyEvent(LogicalKeyboardKey.enter);
    await tester.pumpAndSettle();
    expect(opened.last, 'i3', reason: 'Down goes to the row after it');
  });

  testWidgets('the keys scroll the marked row into view', (tester) async {
    final opened = <String>[];
    await _show(tester, _Polled(rows: _items(100), opened: opened));
    expect(find.text('Item 40'), findsNothing);
    await tester.tap(find.text('Item 0'));
    await tester.pumpAndSettle();
    for (var i = 0; i < 40; i++) {
      await tester.sendKeyEvent(LogicalKeyboardKey.arrowDown);
    }
    await tester.pumpAndSettle();
    expect(find.text('Item 40'), findsOneWidget);
    final at = tester.getRect(find.text('Item 40'));
    expect(at.top, greaterThanOrEqualTo(0));
    expect(at.bottom, lessThanOrEqualTo(900));
    await tester.sendKeyEvent(LogicalKeyboardKey.enter);
    expect(opened.last, 'i40');
  });

  testWidgets(
    'Ctrl and the middle button open the row\'s address from the click',
    (tester) async {
      final system = FakeLauncher();
      UrlLauncherPlatform.instance = system;
      final opened = <String>[];
      await _show(
        tester,
        _Polled(
          rows: _items(3),
          opened: opened,
          address: (row) => row.id == 'i2'
              ? null
              : Uri.parse('https://example.test/#/items/${row.id}'),
        ),
      );
      // The call is the click's own: nothing has been awaited when the launcher has been asked.
      final table = tester.widget<ItemTable<_Item>>(
        find.byType(ItemTable<_Item>),
      );
      table.onOpenAside!(_items(3)[1]);
      expect(system.launches, ['https://example.test/#/items/i1']);
      system.launches.clear();

      await tester.sendKeyDownEvent(LogicalKeyboardKey.controlLeft);
      await tester.tap(find.text('Item 0'));
      await tester.sendKeyUpEvent(LogicalKeyboardKey.controlLeft);
      await tester.pumpAndSettle();
      expect(system.launches, ['https://example.test/#/items/i0']);
      expect(opened, isEmpty, reason: 'it opens beside, not here');

      final middle = await tester.startGesture(
        tester.getCenter(find.text('Item 1')),
        kind: PointerDeviceKind.mouse,
        buttons: kMiddleMouseButton,
      );
      await middle.up();
      await tester.pumpAndSettle();
      expect(system.launches.last, 'https://example.test/#/items/i1');
      expect(opened, isEmpty);

      system.launches.clear();
      await tester.sendKeyDownEvent(LogicalKeyboardKey.controlLeft);
      await tester.tap(find.text('Item 2'));
      await tester.sendKeyUpEvent(LogicalKeyboardKey.controlLeft);
      await tester.pumpAndSettle();
      expect(
        system.launches,
        isEmpty,
        reason: 'a row with no address has none',
      );
    },
  );

  testWidgets('a cell with nothing is null and a card draws no label for it', (
    tester,
  ) async {
    tester.view
      ..physicalSize = const Size(420, 900)
      ..devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    SharedPreferences.setMockInitialValues({});
    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: OoDataTable<_Item>(
            rows: _items(3),
            rowId: (row) => row.id,
            narrowed: true,
            columns: [
              OoColumn(
                id: 'name',
                label: 'Name',
                cell: (context, row) => Text(row.name),
              ),
              OoColumn(
                id: 'note',
                label: 'Note',
                cell: (context, row) => row.id == 'i1' ? null : const Text('n'),
              ),
            ],
            route: const OoRoute(OoPage.agents),
            onRoute: (_) {},
            searchText: (row) => row.name,
            noun: 'items',
          ),
        ),
      ),
    );
    await tester.pumpAndSettle();
    expect(
      find.descendant(of: rowOf('i0'), matching: find.text('Note')),
      findsOneWidget,
    );
    expect(
      find.descendant(of: rowOf('i1'), matching: find.text('Note')),
      findsNothing,
    );
  });

  testWidgets(
    'what is typed in a cell is kept by the page, not by the row built',
    (tester) async {
      final typed = <String, TextEditingController>{};
      addTearDown(() {
        for (final each in typed.values) {
          each.dispose();
        }
      });
      await _show(
        tester,
        MaterialApp(
          home: Scaffold(
            body: OoDataTable<_Item>(
              rows: _items(100),
              rowId: (row) => row.id,
              narrowed: true,
              columns: [
                OoColumn(
                  id: 'name',
                  label: 'Name',
                  cell: (context, row) => SizedBox(
                    width: 200,
                    child: TextField(
                      key: ValueKey('note-${row.id}'),
                      controller: typed.putIfAbsent(
                        row.id,
                        TextEditingController.new,
                      ),
                    ),
                  ),
                ),
              ],
              route: const OoRoute(OoPage.agents),
              onRoute: (_) {},
              searchText: (row) => row.name,
              noun: 'items',
            ),
          ),
        ),
      );
      await tester.enterText(find.byKey(const ValueKey('note-i0')), 'kept');
      FocusManager.instance.primaryFocus?.unfocus();
      await tester.pumpAndSettle();
      await tester.drag(find.byType(CustomScrollView), const Offset(0, -6000));
      await tester.pumpAndSettle();
      expect(find.byKey(const ValueKey('note-i0')), findsNothing);
      await tester.drag(find.byType(CustomScrollView), const Offset(0, 9000));
      await tester.pumpAndSettle();
      expect(
        tester
            .widget<TextField>(find.byKey(const ValueKey('note-i0')))
            .controller!
            .text,
        'kept',
      );
    },
  );
}
