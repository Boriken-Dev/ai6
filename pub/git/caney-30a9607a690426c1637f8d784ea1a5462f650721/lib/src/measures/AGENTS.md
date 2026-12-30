# Ages, spans, sizes, rates and counts in words

`package:caney/measures.dart` (also in `caney.dart`). It has the reckoning and the words of `package:caney_core/measures.dart`
(`clockText`, and `ago`, `span`, `dayTime`, `byteSize`, `bitRate`, `compactCount` on `AppWords`: `packages/caney_core/AGENTS.md`), and texts
that count on.

```dart
String dayTimeOf(BuildContext context, DateTime at, {DateTime? now});   // today at 5:05 PM, Mar 1, 2026 at 17:05
CountingText(String Function(DateTime now) text, {bool counting = true, String Function(DateTime now)? tooltip,
    String Function(DateTime now)? semanticsLabel, TextStyle? style, TextAlign? textAlign, int? maxLines,
    TextOverflow? overflow, bool? softWrap});
AgeText(DateTime then, {Duration justNow = const Duration(minutes: 1), bool exact = true,
    TextStyle? style, TextAlign? textAlign, int? maxLines, TextOverflow? overflow, bool? softWrap});
ElapsedText(DateTime since, {DateTime? until, bool asClock = false, int units = 2,
    TextStyle? style, TextAlign? textAlign, int? maxLines, TextOverflow? overflow, bool? softWrap});
```

```dart
AgeText(run.finished)                              // 3 min ago; the day and time in a tooltip
ElapsedText(run.started, until: run.finished)      // 1 h 20 min, counting while `finished` is null
ElapsedText(track.started, asClock: true)          // 1:02:03
CountingText((now) => 'Closes in ${AppWords.of(context).span(closing.difference(now))}')
Text(AppWords.of(context).bitRate(link.bitsPerSecond))            // 4.2 Mbit/s
Text(AppWords.of(context).span(uptime, largest: SpanUnit.hours))  // 30 h 5 min
```

- `ago` says no date. For a day and a time (`yesterday at 17:05`, `2026-03-01 at 17:05`) use `dayTime`, or `dayTimeOf` in a widget.

- **One timer, a second long, for all of them**, and none while nothing counts: a text with `counting` false, one that
  `TickerMode` hides (a page covered by another, a section not shown) and every one while the app has no window on the screen.
  Shown again, they say the time at once.
- A text is drawn again only when its words, tooltip or label changed. One whose words throw is reported to
  `FlutterError`, and the others count on.
- The time is the `clock` package's, so a widget test's `pump(duration)` moves it.
- `dayTimeOf` is `dayTime` on the person's own clock and in their order of a date: the system's 24 hours, else the language's
  clock (`MediaQuery`, `MaterialLocalizations`). An app without localizations for its language (`AppearanceBuilder` gives them)
  gets `2026-03-01 at 17:05`. Called in a `build`, not by a timer.
- `AgeText` with `exact` puts `dayTimeOf` in a tooltip and after the age for a screen reader. A change is not announced.
- `ElapsedText`: a time not begun is nothing (`0 s`, `0:00`); `until` makes it stand still; a clock has figures of one width.
- `find.byTooltip` of `flutter_test` does not find the tooltip: look for a `material_ui` `Tooltip` by its `message`.
