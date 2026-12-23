import 'package:caney/shell.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:outer_office/shell/oo_shell.dart';
import 'package:outer_office/shell/page_section.dart';
import 'package:outer_office/theme/oo_theme.dart';
import 'package:shared_preferences/shared_preferences.dart';

import 'shell_navigation.dart';
import 'shell_test.dart' show demoAt;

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

  @override
  void dispose() {
    _layout.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => ValueListenableBuilder<int>(
    valueListenable: widget.tick,
    builder: (context, _, _) => OoShell(
      pages: const [OoPage.overview, OoPage.secrets, OoPage.agents],
      page: _page,
      layout: _layout,
      onSelect: (page) => setState(() => _page = page),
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

  Future<void> open(WidgetTester tester, String label) async {
    await tester.tap(
      find.descendant(of: find.byType(SectionRail), matching: find.text(label)),
    );
    await tester.pumpAndSettle();
  }

  testWidgets('what was typed on a page that can hold a secret is gone once '
      'the person leaves it, and a page that holds none keeps it', (
    tester,
  ) async {
    final builds = <String, int>{};
    await pump(tester, builds, ValueNotifier(0));
    await tester.enterText(
      find.byKey(const ValueKey('field-secrets')),
      'hunter2',
    );
    await open(tester, 'Agents');
    await tester.enterText(
      find.byKey(const ValueKey('field-agents')),
      'a note',
    );

    // Secrets is not kept: its field is not built, and not in memory, while hidden.
    expect(find.byKey(const ValueKey('field-secrets')), findsNothing);
    expect(
      find.byKey(const ValueKey('field-secrets'), skipOffstage: false),
      findsNothing,
    );
    await open(tester, 'Overview');
    await open(tester, 'Secrets');
    expect(
      tester
          .widget<TextField>(find.byKey(const ValueKey('field-secrets')))
          .controller!
          .text,
      isEmpty,
      reason: 'a revealed or typed secret does not outlive the visit',
    );
    // Agents is kept: its draft is still there.
    await open(tester, 'Agents');
    expect(
      tester
          .widget<TextField>(find.byKey(const ValueKey('field-agents')))
          .controller!
          .text,
      'a note',
    );
  });

  testWidgets('a page out of sight is not built again for what changes', (
    tester,
  ) async {
    final builds = <String, int>{};
    final tick = ValueNotifier(0);
    addTearDown(tick.dispose);
    await pump(tester, builds, tick);
    await open(tester, 'Agents');
    await open(tester, 'Overview');
    final before = builds['agents']!;
    for (var i = 0; i < 3; i++) {
      tick.value++;
      await tester.pump();
    }
    expect(builds['agents'], before, reason: 'a hidden page refreshes nothing');
    expect(builds['overview'], greaterThan(1), reason: 'the shown one does');
  });
}

void keptPageTests() {
  testWidgets('on a real page: what was typed in a kept page is still there '
      'after a visit elsewhere, and a dropped page starts empty as every page '
      'did before', (tester) async {
    await demoAt(tester, const Size(1400, 1550));
    String typed() => tester
        .widget<TextField>(find.byType(TextField).hitTestable().first)
        .controller!
        .text;

    await openPage(tester, 'Agents');
    await tester.enterText(find.byType(TextField).hitTestable().first, 'half');
    await openPage(tester, 'Overview');
    await openPage(tester, 'Agents');
    expect(typed(), 'half', reason: 'Agents is kept');

    await openPage(tester, 'Runs');
    await tester.enterText(find.byType(TextField).hitTestable().first, 'half');
    await openPage(tester, 'Overview');
    await openPage(tester, 'Runs');
    expect(typed(), isEmpty, reason: 'Runs is dropped, as every page was');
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
