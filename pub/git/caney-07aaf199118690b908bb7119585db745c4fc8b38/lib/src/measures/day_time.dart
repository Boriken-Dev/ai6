import 'package:caney_core/measures.dart';
import 'package:clock/clock.dart';
import 'package:material_ui/material_ui.dart';

import '../appearance/words.dart';

/// [at] by its day and its minute, as [Measures.dayTime] says it, on the person's own clock and in their order of a date:
/// `today at 5:05 PM`, `Mar 1, 2026 at 17:05`. In the zone of [now], which is this moment where none is given.
///
/// The clock is the system's ([MediaQueryData.alwaysUse24HourFormat]), else the language's; the order is the language's
/// ([MaterialLocalizations]). An app that has no localizations for its language gets `2026-03-01 at 17:05`.
String dayTimeOf(BuildContext context, DateTime at, {DateTime? now}) =>
    dayTimeIn(context)(at, now ?? clock.now());

/// [dayTimeOf] with what it takes from [context] taken now, for a text said again by a timer.
String Function(DateTime at, DateTime now) dayTimeIn(BuildContext context) {
  final words = AppWords.of(context);
  final written = Localizations.of<MaterialLocalizations>(
    context,
    MaterialLocalizations,
  );
  final always = MediaQuery.maybeAlwaysUse24HourFormatOf(context) ?? false;
  // Flutter's stand-in writes English whatever the app speaks.
  if (written == null ||
      written is DefaultMaterialLocalizations &&
          words.language.split(RegExp('[-_]')).first != 'en') {
    return (at, now) => words.dayTime(at, now: now);
  }
  return (at, now) => words.dayTime(
    at,
    now: now,
    writeDate: written.formatShortDate,
    writeTime: (time) => written.formatTimeOfDay(
      TimeOfDay.fromDateTime(time),
      alwaysUse24HourFormat: always,
    ),
  );
}
