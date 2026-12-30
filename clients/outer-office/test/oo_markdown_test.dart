import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:outer_office/shell/oo_markdown.dart';
import 'package:outer_office/theme/oo_code.dart';

import 'looks.dart';
import 'reader_support.dart';

Widget _app(Widget child) => MaterialApp(
  theme: ooTheme(OoSide.values.first),
  home: Scaffold(body: SingleChildScrollView(child: child)),
);

void _nowhere(String link) {}

void main() {
  group('the body, drawn by the shared chat\'s Markdown', () {
    testWidgets(
      'headings, paragraphs, lists, task boxes, quotes, code, tables and rules draw',
      (tester) async {
        await tester.pumpWidget(
          _app(
            const OoMarkdown(r'''
# Title
Line one
line two

- [x] done
- [ ] open
  - nested
1. first
2. second

> quoted **words**

```rust
let x = 1;
```

| Key | Value |
|:----|------:|
| a \| b | 2 |

---
'''),
          ),
        );
        final text = plainText(tester);
        expect(text, contains('Title'));
        expect(
          text,
          contains('Line one\nline two'),
          reason: 'a line break is kept',
        );
        expect(text, contains('done'));
        expect(text, contains('nested'));
        expect(text, contains('second'));
        expect(text, contains('quoted words'));
        expect(text, contains('let x = 1;'));
        expect(text, contains('Value'));
        expect(text, contains('a | b'));
        expect(find.byIcon(Icons.check_box_outlined), findsOneWidget);
        expect(find.byIcon(Icons.check_box_outline_blank), findsOneWidget);
      },
    );

    testWidgets('only a list from 1 ends a paragraph, as CommonMark has it', (
      tester,
    ) async {
      await tester.pumpWidget(
        _app(const OoMarkdown('Shipped in\n2026. A good year')),
      );
      expect(plainText(tester), contains('Shipped in\n2026. A good year'));
      await tester.pumpWidget(_app(const OoMarkdown('Steps\n1. one')));
      expect(plainText(tester).split('|'), containsAll(['Steps']));
      expect(plainText(tester), contains('one'));
    });

    testWidgets('an unclosed fence runs to the end', (tester) async {
      await tester.pumpWidget(_app(const OoMarkdown('```\nopen')));
      expect(plainText(tester), contains('open'));
    });

    testWidgets('marks, code and links', (tester) async {
      await tester.pumpWidget(
        _app(
          const OoMarkdown(
            'a **b** *c* ~~d~~ `e*f*` [g](https://x.test/p) <https://y.test> https://z.test/q.',
          ),
        ),
      );
      final spans = textSpans(tester);
      TextSpan span(String text) => spans.firstWhere((s) => s.text == text);
      expect(span('b').style?.fontWeight, FontWeight.bold);
      expect(span('c').style?.fontStyle, FontStyle.italic);
      expect(span('d').style?.decoration, TextDecoration.lineThrough);
      expect(span('e*f*').style?.fontFamily, ooCodeFamily);
      expect(span('g').recognizer, isNotNull);
      expect(span('https://y.test').recognizer, isNotNull);
      expect(
        span('https://z.test/q').recognizer,
        isNotNull,
        reason: 'the sentence\'s full stop is not part of the address',
      );
    });

    testWidgets('snake_case and escaped stars stay as written', (tester) async {
      await tester.pumpWidget(
        _app(const OoMarkdown(r'run_the_gate and \*not italic\*')),
      );
      expect(plainText(tester), contains('run_the_gate and *not italic*'));
      expect(
        textSpans(tester).every((s) => s.style?.fontStyle != FontStyle.italic),
        isTrue,
      );
    });

    testWidgets('an image is not fetched and HTML is not drawn', (
      tester,
    ) async {
      await tester.pumpWidget(
        _app(
          const OoMarkdown(
            '![secret](https://evil.test/?d=1) <script>alert(1)</script>',
          ),
        ),
      );
      expect(find.byType(Image), findsNothing);
      expect(plainText(tester), isNot(contains('evil.test')));
    });
  });

  group('frontmatter', () {
    test('a mapping is split from the body', () {
      final split = splitFrontmatter(
        '---\nmission: M1\ntags: [a, b]\n---\n# Body',
      );
      expect(split.frontmatter, {
        'mission': 'M1',
        'tags': ['a', 'b'],
      });
      expect(split.body, '# Body');
    });

    test('an unreadable block is kept as text and the body still renders', () {
      final split = splitFrontmatter('---\n: : [\n---\nBody');
      expect(split.frontmatter, isNull);
      expect(split.unreadable, contains(': : ['));
      expect(split.body, 'Body');
    });

    test('a rule with no frontmatter is not mistaken for one', () {
      final split = splitFrontmatter('Intro\n---\nmore');
      expect(split.frontmatter, isNull);
      expect(split.body, startsWith('Intro'));
    });

    test('anchors and aliases are refused, so nothing is expanded', () {
      final split = splitFrontmatter(
        '---\nlol: &a [x, x, x]\nlol2: &b [*a, *a, *a]\nlol3: &c [*b, *b, *b]\n---\nBody',
      );
      expect(split.frontmatter, isNull);
      expect(split.unreadable, contains('&a'));
      expect(split.body, 'Body');
      final merged = splitFrontmatter(
        '---\nbase: &b {a: 1}\nuse:\n  <<: *b\n---\nBody',
      );
      expect(merged.frontmatter, isNull);
      expect(merged.unreadable, isNotNull);
    });

    testWidgets(
      'a reference in a frontmatter value is a link, and a code span is not read for references',
      (tester) async {
        await tester.pumpWidget(
          _app(
            const OoMarkdown(
              '---\nmission: M-12\n---\nSee `M-12` and M-12.',
              references: [DocReference(text: 'M-12', route: 'app:/missions')],
              onOpen: _nowhere,
            ),
          ),
        );
        expect(linkWords(tester), [
          'M-12',
          'M-12',
        ], reason: 'the value and the sentence, not the code span');
      },
    );

    testWidgets('fields show above the body, and a bad block says so', (
      tester,
    ) async {
      await tester.pumpWidget(
        _app(const OoMarkdown('---\nagent: "007"\nstation: hq\n---\n## Why')),
      );
      expect(find.text('agent'), findsOneWidget);
      expect(find.text('Why', findRichText: true), findsOneWidget);
      await tester.pumpWidget(_app(const OoMarkdown('---\n: : [\n---\nBody')));
      expect(find.text('Frontmatter not readable'), findsOneWidget);
      expect(find.text('Body', findRichText: true), findsOneWidget);
    });
  });

  group('links', () {
    testWidgets('a tracker link opens at once', (tester) async {
      final system = fakeSystem();
      await tester.pumpWidget(
        _app(
          OoMarkdown(
            'See [the issue](https://github.com/o/r/issues/4).',
            trackers: const {'github.com'},
          ),
        ),
      );
      await tapWords(tester, 'the issue');
      expect(system.launches, ['https://github.com/o/r/issues/4']);
    });

    testWidgets('another host shows its full address first', (tester) async {
      final system = fakeSystem();
      await tester.pumpWidget(
        _app(
          OoMarkdown(
            '[the issue](https://evil.test/login)',
            trackers: const {'github.com'},
          ),
        ),
      );
      await tapWords(tester, 'the issue');
      expect(find.text('Open this address?'), findsOneWidget);
      expect(shownAddress(tester), 'https://evil.test/login');
      await tester.tap(find.text('Cancel'));
      await tester.pumpAndSettle();
      expect(system.launches, isEmpty);
      await tapWords(tester, 'the issue');
      await pressHeld(tester, 'Open');
      expect(system.launches, ['https://evil.test/login']);
    });

    testWidgets('a script link is text, and web links can be off', (
      tester,
    ) async {
      final system = fakeSystem();
      await tester.pumpWidget(
        _app(
          OoMarkdown(
            '[click](javascript:alert(1)) and https://a.test',
            webLinks: false,
          ),
        ),
      );
      await tapWords(tester, 'click');
      await tapWords(tester, 'a.test');
      expect(system.launches, isEmpty);
      expect(find.byType(AlertDialog), findsNothing);
    });

    testWidgets('an address of the app it cannot read is shown, not followed', (
      tester,
    ) async {
      final system = fakeSystem();
      final routes = <String>[];
      await tester.pumpWidget(
        _app(OoMarkdown('[Mission](app:/no_such_page)', onOpen: routes.add)),
      );
      await tapWords(tester, 'Mission');
      expect(shownAddress(tester), 'app:/no_such_page');
      expect(find.text('Open'), findsNothing);
      expect(routes, isEmpty);
      expect(system.launches, isEmpty);
    });

    testWidgets('a link to a file, a script or a named user is only shown', (
      tester,
    ) async {
      final system = fakeSystem();
      for (final address in [
        'file:///C:/secret.txt',
        'src/main.rs',
        'javascript:alert(1)',
        'https://github.com@evil.test/',
      ]) {
        await tester.pumpWidget(
          _app(
            OoMarkdown(
              '[look]($address)',
              key: UniqueKey(),
              trackers: const {'github.com', 'evil.test'},
              onOpen: _nowhere,
            ),
          ),
        );
        await tapWords(tester, 'look');
        expect(shownAddress(tester), address);
        expect(find.text('Open'), findsNothing, reason: address);
        await tester.tap(find.text('Close'));
        await tester.pumpAndSettle();
      }
      expect(system.launches, isEmpty);
    });

    testWidgets('a tracker over http shows its address first', (tester) async {
      final system = fakeSystem();
      await tester.pumpWidget(
        _app(
          const OoMarkdown(
            '[the issue](http://github.com/o/r/issues/4)',
            trackers: {'github.com'},
          ),
        ),
      );
      await tapWords(tester, 'the issue');
      expect(find.text('Open this address?'), findsOneWidget);
      expect(system.launches, isEmpty);
    });

    testWidgets('a reference the reader may open nowhere is no link', (
      tester,
    ) async {
      await tester.pumpWidget(
        _app(
          OoMarkdown(
            'Follows M-12 and ABC-7.',
            webLinks: false,
            references: [
              const DocReference(text: 'M-12', route: 'app:/missions'),
              DocReference(text: 'ABC-7', url: Uri.parse('https://t.test/7')),
            ],
          ),
        ),
      );
      expect(linkWords(tester), isEmpty);
    });

    testWidgets('references that arrive after the text are drawn', (
      tester,
    ) async {
      const text = 'Follows M-12.';
      await tester.pumpWidget(_app(const OoMarkdown(text, onOpen: _nowhere)));
      expect(linkWords(tester), isEmpty);
      await tester.pumpWidget(
        _app(
          const OoMarkdown(
            text,
            onOpen: _nowhere,
            references: [DocReference(text: 'M-12', route: 'app:/missions')],
          ),
        ),
      );
      await tester.pumpAndSettle();
      expect(linkWords(tester), ['M-12']);
    });

    testWidgets('an app link opens in the app', (tester) async {
      final routes = <String>[];
      await tester.pumpWidget(
        _app(
          OoMarkdown(
            '[Mission](app:/missions?operation_id=G&mission_id=M1)',
            onOpen: routes.add,
          ),
        ),
      );
      await tapWords(tester, 'Mission');
      expect(routes, ['app:/missions?operation_id=G&mission_id=M1']);
    });

    testWidgets(
      'a Mission reference offers its page, its issues and its boards',
      (tester) async {
        final routes = <String>[];
        final system = fakeSystem();
        await tester.pumpWidget(
          _app(
            OoMarkdown(
              'Follows M-12 and fixes ABC-7.',
              trackers: const {'github.com', 'acme.atlassian.net'},
              onOpen: routes.add,
              references: [
                DocReference(
                  text: 'M-12',
                  route: 'app:/missions?operation_id=G&mission_id=M-12',
                  issues: [
                    DocLink(
                      label: 'o/r#4 Login fails',
                      url: Uri.parse('https://github.com/o/r/issues/4'),
                    ),
                  ],
                  boards: [
                    DocLink(
                      label: 'o/r issues',
                      url: Uri.parse('https://github.com/o/r/issues'),
                    ),
                  ],
                ),
                DocReference(
                  text: 'ABC-7',
                  url: Uri.parse('https://acme.atlassian.net/browse/ABC-7'),
                ),
              ],
            ),
          ),
        );
        await tapWords(tester, 'ABC-7');
        expect(system.launches, ['https://acme.atlassian.net/browse/ABC-7']);

        await tapWords(tester, 'M-12');
        expect(find.text('Open in Outer Office'), findsOneWidget);
        expect(find.text('o/r#4 Login fails'), findsOneWidget);
        expect(find.text('o/r issues'), findsOneWidget);
        await tester.tap(find.text('o/r issues'));
        await tester.pumpAndSettle();
        expect(system.launches.last, 'https://github.com/o/r/issues');

        await tapWords(tester, 'M-12');
        await tester.tap(find.text('Open in Outer Office'));
        await tester.pumpAndSettle();
        expect(routes, ['app:/missions?operation_id=G&mission_id=M-12']);
      },
    );

    testWidgets('a reference inside a longer word is not linked', (
      tester,
    ) async {
      await tester.pumpWidget(
        _app(
          const OoMarkdown(
            'XABC-7 and ABC-70',
            references: [DocReference(text: 'ABC-7', route: 'app:/x')],
          ),
        ),
      );
      expect(linkWords(tester), isEmpty);
    });
  });

  testWidgets('a growing text with references keeps the blocks it has drawn', (
    tester,
  ) async {
    Future<List<RichText>> draw(String text) async {
      await tester.pumpWidget(
        _app(
          OoMarkdown(
            text,
            onOpen: _nowhere,
            // A new list each time, as a document read again has.
            references: [
              const DocReference(text: 'M-12', route: 'app:/missions'),
            ],
          ),
        ),
      );
      return richTexts(tester).toList();
    }

    final before = await draw('See M-12.\n\nThen more.\n\nThe work');
    final after = await draw(
      'See M-12.\n\nThen more.\n\nThe work goes on in M-12.',
    );
    expect(before.first.text.toPlainText(), 'See M-12.');
    expect(identical(after.first, before.first), isTrue);
    expect(after.last.text.toPlainText(), 'The work goes on in M-12.');
  });

  testWidgets('invisible characters are shown', (tester) async {
    await tester.pumpWidget(_app(const OoMarkdown('safe\u{E0041}text')));
    expect(
      find.byWidgetPredicate(
        (w) => w is RichText && w.text.toPlainText().contains('<tags:'),
      ),
      findsOneWidget,
    );
  });
}
