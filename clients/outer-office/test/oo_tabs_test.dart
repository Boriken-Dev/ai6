import 'package:caney/shell.dart' show TabStrip;
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:outer_office/main.dart' show MissionBoard;
import 'package:outer_office/routes/oo_filters.dart';
import 'package:outer_office/shell/missions_board.dart' show RunDetailPane;
import 'package:outer_office/theme/oo_theme.dart';

import 'looks.dart';
import 'tab_finders.dart';

/// Counts how often its state was made, as a live terminal's connection would be.
class _Made extends StatefulWidget {
  const _Made(this.label, this.log);

  final String label;
  final List<String> log;

  @override
  State<_Made> createState() => _MadeState();
}

class _MadeState extends State<_Made> {
  @override
  void initState() {
    super.initState();
    widget.log.add(widget.label);
  }

  @override
  Widget build(BuildContext context) => Text('body ${widget.label}');
}

void main() {
  Widget app(Widget child, {double width = 800}) => OoMaterialApp(
    appearance: ooAppearance(OoSide.officeLight, wallpaper: false),
    title: 't',
    home: Scaffold(
      body: Center(
        child: SizedBox(width: width, height: 300, child: child),
      ),
    ),
  );

  testWidgets('the strip is caney\'s TabStrip and a pick shows that tab', (
    tester,
  ) async {
    final picked = <String>[];
    await tester.pumpWidget(
      app(
        OoTabs(
          empty: 'none',
          onSelect: picked.add,
          tabs: const [
            ('a', 'Alpha', Text('body a')),
            ('b', 'Beta', Text('body b')),
          ],
        ),
      ),
    );
    expect(find.byType(TabStrip), findsOneWidget);
    expect(find.byType(TabBar), findsNothing);
    expect(find.text('body a'), findsOneWidget);
    expect(find.text('body b'), findsNothing);
    await tester.tap(tabOf('Beta'));
    await tester.pumpAndSettle();
    expect(picked, ['b']);
    // The page holds the choice (its route does), and gave none: it is the first again.
    expect(shownTab(tester), 'Alpha');
  });

  testWidgets('without a page that hears the pick, the strip keeps it', (
    tester,
  ) async {
    await tester.pumpWidget(
      app(
        const OoTabs(
          empty: 'none',
          tabs: [
            ('a', 'Alpha', Text('body a')),
            ('b', 'Beta', Text('body b')),
            ('c', 'Gamma', Text('body c')),
          ],
        ),
      ),
    );
    await tester.tap(tabOf('Beta'));
    await tester.pumpAndSettle();
    expect(find.text('body b'), findsOneWidget);
    await tester.tap(tabOf('Gamma'));
    await tester.pumpAndSettle();
    expect(shownTab(tester), 'Gamma');
    expect(find.text('body c'), findsOneWidget);
  });

  testWidgets('what does not fit goes to a menu, the strip never scrolls', (
    tester,
  ) async {
    await tester.pumpWidget(
      app(
        OoTabs(
          empty: 'none',
          tabs: [
            for (var i = 0; i < 8; i++)
              ('t$i', 'Section number $i', Text('body $i')),
          ],
        ),
        width: 300,
      ),
    );
    expect(find.byType(Scrollable), findsNothing);
    expect(
      find.textContaining('+'),
      findsWidgets,
      reason: 'the rest, in a menu',
    );
  });

  testWidgets('keep builds a body once and keeps it while another shows', (
    tester,
  ) async {
    final kept = <String>[];
    final dropped = <String>[];
    Widget tabs({required bool keep}) => app(
      OoTabs(
        empty: 'none',
        keep: keep,
        tabs: [
          ('a', 'Alpha', _Made('a', keep ? kept : dropped)),
          ('b', 'Beta', _Made('b', keep ? kept : dropped)),
        ],
      ),
    );
    for (final keep in [true, false]) {
      await tester.pumpWidget(tabs(keep: keep));
      for (final label in ['Beta', 'Alpha', 'Beta', 'Alpha']) {
        await tester.tap(tabOf(label));
        await tester.pumpAndSettle();
      }
    }
    expect(kept, ['a', 'b'], reason: 'each built once');
    expect(dropped.length, greaterThan(2), reason: 'built again at each pick');
  });

  testWidgets('one tab has no strip and none says why', (tester) async {
    await tester.pumpWidget(
      app(const OoTabs(empty: 'none', tabs: [('a', 'Alpha', Text('only'))])),
    );
    expect(find.byType(TabStrip), findsNothing);
    expect(find.text('only'), findsOneWidget);
    await tester.pumpWidget(app(const OoTabs(empty: 'Nothing here', tabs: [])));
    expect(find.text('Nothing here'), findsOneWidget);
  });

  testWidgets('a Run\'s Terminal and Context are the strip\'s tabs', (
    tester,
  ) async {
    tester.view.physicalSize = const Size(900, 900);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    final board = MissionBoard(
      apiOrigin: Uri.parse('https://oo.example'),
      demo: true,
      pollInterval: null,
    );
    addTearDown(board.dispose);
    await tester.pumpWidget(
      OoMaterialApp(
        appearance: ooAppearance(OoSide.officeLight, wallpaper: false),
        title: 't',
        home: Scaffold(
          body: RunDetailPane(
            run: board.runs.first,
            board: board,
            onClose: () {},
          ),
        ),
      ),
    );
    await tester.pumpAndSettle();
    expect(find.byType(TabBar), findsNothing);
    expect(shownTab(tester), 'Terminal');
    await tester.tap(tabOf('Context'));
    await tester.pumpAndSettle();
    expect(shownTab(tester), 'Context');
  });
}
