import 'package:intl/intl.dart';

import 'app_words.dart';
import 'measure_words.dart';
import 'word_pack.dart';

/// [time] as a player's clock: `1:02:03`, or `2:05` under an hour. What is left of a second is dropped.
String clockText(Duration time) {
  final seconds = time.inSeconds.abs();
  String two(int n) => n.toString().padLeft(2, '0');
  final hours = seconds ~/ 3600, minutes = seconds ~/ 60 % 60;
  return '${time.inSeconds < 0 ? '-' : ''}'
      '${hours > 0 ? '$hours:${two(minutes)}' : '$minutes'}:${two(seconds % 60)}';
}

/// The units of a [Measures.span], the smallest first.
enum SpanUnit { seconds, minutes, hours, days }

/// Ages, spans, sizes, rates and counts in words. Each word is the app's where the app or the look has its key (`measure.`), else
/// caney's in English or Spanish. No time is read from a clock: it is given.
extension Measures on AppWords {
  /// How long before [now] [then] was, in one unit and floored: `3 min ago`, `2 h ago`, `4 days ago`; `in 5 min` for one
  /// ahead. Within [justNow] either way it is `just now`, or `in a moment` for one ahead.
  String ago(
    DateTime then, {
    required DateTime now,
    Duration justNow = const Duration(minutes: 1),
  }) {
    final words = _measures(this);
    final since = now.difference(then);
    if (since.abs() < justNow) {
      return words(since.isNegative ? 'measure.soon' : 'measure.justNow');
    }
    return words(since.isNegative ? 'measure.ahead' : 'measure.ago', {
      'time': span(since.abs(), units: 1),
    });
  }

  /// A length of time in its largest unit and the [units] - 1 after it that are not nothing, floored: `1 h 20 min`,
  /// `3 days 4 h`, `45 s`. No unit is larger than [largest]: with hours, `30 h` and not `1 day 6 h`. A negative one
  /// is `0 s`. Throws [ArgumentError] where [units] is under 1.
  String span(
    Duration time, {
    int units = 2,
    SpanUnit largest = SpanUnit.days,
  }) {
    if (units < 1) {
      throw ArgumentError.value(units, 'units', 'must be 1 or more');
    }
    final words = _measures(this);
    final seconds = time.isNegative ? 0 : time.inSeconds;
    var left = seconds;
    final parts = <(String, int)>[];
    for (final (unit, size) in const [
      (SpanUnit.days, 86400),
      (SpanUnit.hours, 3600),
      (SpanUnit.minutes, 60),
      (SpanUnit.seconds, 1),
    ]) {
      if (unit.index > largest.index) continue;
      parts.add(('measure.${unit.name}', left ~/ size));
      left %= size;
    }
    var first = parts.indexWhere((part) => part.$2 > 0);
    if (first < 0) first = parts.length - 1;
    final said = [
      for (final (key, count) in parts.skip(first).take(units))
        if (count > 0 || seconds == 0) words.count(key, count),
    ];
    return said.reduce(
      (all, next) => words('measure.pair', {'first': all, 'second': next}),
    );
  }

  /// [at] by its day and its minute, as seen from [now] and in the zone [now] is written in: `today at 12:02`,
  /// `tomorrow at 09:05`, `yesterday at 23:59`, else `2026-03-01 at 12:02`. [writeDate] and [writeTime] write the day and
  /// the time of day another way, from [at] in that zone.
  String dayTime(
    DateTime at, {
    required DateTime now,
    String Function(DateTime at)? writeDate,
    String Function(DateTime at)? writeTime,
  }) {
    final there = now.isUtc ? at.toUtc() : at.toLocal();
    // In UTC, where every day has 24 hours.
    final days = DateTime.utc(
      there.year,
      there.month,
      there.day,
    ).difference(DateTime.utc(now.year, now.month, now.day)).inDays;
    String two(int n) => n.toString().padLeft(2, '0');
    final key = switch (days) {
      0 => 'measure.today',
      1 => 'measure.tomorrow',
      -1 => 'measure.yesterday',
      _ => 'measure.date',
    };
    return _measures(this)(key, {
      'date':
          writeDate?.call(there) ??
          '${there.year}-${two(there.month)}-${two(there.day)}',
      'time':
          writeTime?.call(there) ?? '${two(there.hour)}:${two(there.minute)}',
    });
  }

  /// A size in bytes: `512 bytes`, `4.2 MiB`, in units of 1024, or of 1000 with [thousands] (`4.4 MB`). One decimal under
  /// 100 of a unit, none from there on.
  String byteSize(int bytes, {bool thousands = false}) {
    final words = _measures(this);
    final step = thousands ? 1000 : 1024;
    if (bytes.abs() < step) return words.count('measure.bytes', bytes);
    final units = thousands
        ? const ['kB', 'MB', 'GB', 'TB', 'PB']
        : const ['KiB', 'MiB', 'GiB', 'TiB', 'PiB'];
    final (number, unit) = _scaled(bytes / step, step, units.length);
    return words('measure.${units[unit]}', {'n': _number(number)});
  }

  /// A rate in bits a second: `800 bit/s`, `4.2 Mbit/s`, in units of 1000. One decimal under 100 of a unit, none
  /// from there on. What is no number is an [ArgumentError].
  String bitRate(num bitsPerSecond) {
    if (!bitsPerSecond.isFinite) {
      throw ArgumentError.value(bitsPerSecond, 'bitsPerSecond');
    }
    final words = _measures(this);
    if (bitsPerSecond.abs() < 999.5) {
      return words('measure.bps', {
        'n': _number(bitsPerSecond.roundToDouble() + 0.0),
      });
    }
    const units = ['kbps', 'Mbps', 'Gbps', 'Tbps'];
    final (number, unit) = _scaled(bitsPerSecond / 1000, 1000, units.length);
    return words('measure.${units[unit]}', {'n': _number(number)});
  }

  /// A count in a few characters: `950`, `1.5k`, `120k`, `2.4M`. What is no number is an [ArgumentError].
  String compactCount(num count) {
    if (!count.isFinite) throw ArgumentError.value(count, 'count');
    // A zero with a sign, what rounds up to none, is written without it.
    if (count.abs() < 999.5) return _number(count.roundToDouble() + 0.0);
    const units = ['thousand', 'million', 'billion', 'trillion'];
    final (number, unit) = _scaled(count / 1000, 1000, units.length);
    return _measures(this)('measure.${units[unit]}', {'n': _number(number)});
  }

  /// [value] in units of [step] at the last of [count] units it fits in, rounded as it is shown.
  (double, int) _scaled(double value, int step, int count) {
    var unit = 0;
    while (true) {
      final magnitude = value.abs();
      final shown = magnitude < 99.95
          ? (magnitude * 10).round() / 10
          : magnitude.roundToDouble();
      // What rounds to a whole step is one of the next unit.
      if (shown < step || unit == count - 1) {
        return (value.isNegative ? -shown : shown, unit);
      }
      value /= step;
      unit++;
    }
  }

  String _number(double value) =>
      NumberFormat('0.#', _numberLocale(language)).format(value);
}

// CLDR writes these with a point, and `intl` knows Spanish with one for Latin America as a whole.
final _pointed = RegExp(r'^es-(CU|DO|GT|HN|NI|PA|PE|PR|SV)$');

String _numberLocale(String language) => Intl.verifiedLocale(
  _pointed.hasMatch(language) ? 'es_419' : language,
  NumberFormat.localeExists,
  onFailure: (_) => 'en',
)!;

final _with = Expando<AppWords>();

/// [words] with caney's words of measures under all it has, key by key.
AppWords _measures(AppWords words) => _with[words] ??= AppWords(
  words.language,
  look: words.look,
  app: words.app,
  base: _under(words.base),
  brand: words.brand,
);

WordPack _under(WordPack? base) {
  if (base == null) return measureWords;
  return WordPack(
    defaultLanguage: base.defaultLanguage,
    strings: {
      for (final language in {...measureWords.tables.keys, ...base.tables.keys})
        language: {
          ...?measureWords.tables[language],
          ...?base.tables[language],
        },
    },
    symbols: base.symbols,
  );
}
