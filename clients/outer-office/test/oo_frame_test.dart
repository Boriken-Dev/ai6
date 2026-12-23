import 'package:caney/shell.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:outer_office/shell/oo_shell.dart';
import 'package:outer_office/shell/page_section.dart';
import 'package:outer_office/theme/oo_theme.dart';
import 'package:shared_preferences/shared_preferences.dart';

/// A page that holds what was typed in it, as a form does.
class _Typed extends StatefulWidget {
  const _Typed(this.name, this.builds);

  final String name;
  final Map<String, int> builds;

  @override
  State<_Typed> createState() => _TypedState();
}

class _TypedState extends State<_Typed> {
  final _text = TextEditingController();

  @override
  void dispose() {
    _text.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    widget.builds[widget.name] = (widget.builds[widget.name] ?? 0) + 1;
    return TextField(
      key: ValueKey('field-${widget.name}'),
      controller: _text,
      obscureText: true,
    );
  }
}

class _Harness extends StatefulWidget {
  const _Harness(this.builds, this.tick);

  final Map<String, int> builds;
  final ValueNotifier<int> tick;

  @override
  State<_Harness> createState() => _HarnessState();
}

class _HarnessState extends State<_Harness> {
  OoPage _page = OoPage.secrets;
  final _layout = ShellLayout();

  void go(OoPage page) => setState(() => _page = page);

  @override
  void dispose() {
    _layout.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => ValueListenableBuilder<int>(
    valueListenable: widget.tick,
    builder: (context, _, _) => OoShell(
      pages: const [
        OoPage.overview,
        OoPage.secrets,
        OoPage.agents,
        OoPage.newMission,
      ],
      page: _page,
      layout: _layout,
      onSelect: go,
      main: (context, page) =>
          PageSection(builder: (_) => _Typed(page.id, widget.builds)),
    ),
  );
}

void main() {
  keptPageTests();
  unlistedPageTests();
  setUp(() => SharedPreferences.setMockInitialValues({}));

  Future<void> pump(
    WidgetTester tester,
    Map<String, int> builds,
    ValueNotifier<int> tick,
  ) async {
    tester.view.physicalSize = const Size(1400, 900);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    await tester.pumpWidget(
      MaterialApp(
        theme: ooTheme(OoThemeId.classic),
        home: _Harness(builds, tick),
      ),
    );
    await tester.pumpAndSettle();
  }

  Future<void> open(WidgetTester tester, OoPage page) async {
    tester.state<_HarnessState>(find.byType(_Harness)).go(page);
    await tester.pumpAndSettle();
  }

  Finder field(OoPage page, {bool skipOffstage = true}) =>
      find.byKey(ValueKey('field-${page.id}'), skipOffstage: skipOffstage);

  testWidgets('what was typed on a page is gone once the person leaves it, and '
      'the brief of a new Mission is kept', (tester) async {
    final builds = <String, int>{};
    await pump(tester, builds, ValueNotifier(0));
    for (final page in [OoPage.secrets, OoPage.agents]) {
      await open(tester, page);
      await tester.enterText(field(page), 'hunter2');
      await open(tester, OoPage.newMission);
      expect(field(page, skipOffstage: false), findsNothing);
      await open(tester, page);
      expect(
        tester.widget<TextField>(field(page)).controller!.text,
        isEmpty,
        reason: 'a revealed or typed secret does not outlive the visit',
      );
    }
    await open(tester, OoPage.newMission);
    await tester.enterText(field(OoPage.newMission), 'a brief');
    await open(tester, OoPage.overview);
    await open(tester, OoPage.newMission);
    expect(
      tester.widget<TextField>(field(OoPage.newMission)).controller!.text,
      'a brief',
    );
  });

  testWidgets('a page out of sight is not built again for what changes', (
    tester,
  ) async {
    final builds = <String, int>{};
    final tick = ValueNotifier(0);
    addTearDown(tick.dispose);
    await pump(tester, builds, tick);
    await open(tester, OoPage.newMission);
    await open(tester, OoPage.overview);
    final before = builds['new_mission']!;
    for (var i = 0; i < 3; i++) {
      tick.value++;
      await tester.pump();
    }
    expect(
      builds['new_mission'],
      before,
      reason: 'a hidden page refreshes nothing',
    );
    expect(builds['overview'], greaterThan(1), reason: 'the shown one does');
  });
}

void keptPageTests() {
  test('only the brief of a new Mission stays built out of sight', () {
    expect(
      [
        for (final page in OoPage.values)
          if (page.keep) page,
      ],
      [OoPage.newMission],
    );
  });
}

void unlistedPageTests() {
  testWidgets('a page without an entry is its own section: it shows, no entry '
      'is selected, and the rail still leads on', (tester) async {
    tester.view.physicalSize = const Size(1400, 900);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    final layout = ShellLayout();
    addTearDown(layout.dispose);
    var page = OoPage.profile;
    await tester.pumpWidget(
      MaterialApp(
        theme: ooTheme(OoThemeId.classic),
        home: StatefulBuilder(
          builder: (context, setState) => OoShell(
            pages: const [OoPage.overview, OoPage.agents, OoPage.profile],
            page: page,
            layout: layout,
            onSelect: (next) => setState(() => page = next),
            main: (context, each) => Text('page ${each.id}'),
          ),
        ),
      ),
    );
    await tester.pumpAndSettle();
    expect(find.text('page profile'), findsOneWidget);
    expect(
      find.descendant(
        of: find.byType(SectionRail),
        matching: find.text('Account'),
      ),
      findsNothing,
      reason: 'no entry for the account',
    );
    final selected = find.descendant(
      of: find.byType(SectionRail),
      matching: find.byWidgetPredicate(
        (widget) => widget is Semantics && widget.properties.selected == true,
      ),
    );
    expect(selected, findsNothing, reason: 'no entry is selected');
    await tester.tap(
      find.descendant(
        of: find.byType(SectionRail),
        matching: find.text('Agents'),
      ),
    );
    await tester.pumpAndSettle();
    expect(find.text('page agents'), findsOneWidget);
  });
}
