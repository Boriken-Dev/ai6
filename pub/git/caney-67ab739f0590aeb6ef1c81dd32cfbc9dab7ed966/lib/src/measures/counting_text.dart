import 'dart:async';

import 'package:caney_core/measures.dart';
import 'package:clock/clock.dart';
import 'package:material_ui/material_ui.dart';

import '../appearance/words.dart';
import '../windows/app_life.dart';
import 'day_time.dart';

/// A text about the time, said again each second while it is shown: a length that grows, a countdown, an age.
///
/// All of them share one timer, which runs only while one of them counts, is shown (`TickerMode`) and the app has a window
/// on the screen. Only one whose words changed is drawn again. A screen reader is not told of each change.
class CountingText extends StatefulWidget {
  const CountingText(
    this.text, {
    super.key,
    this.counting = true,
    this.tooltip,
    this.semanticsLabel,
    this.style,
    this.textAlign,
    this.maxLines,
    this.overflow,
    this.softWrap,
  });

  /// What it says at [now]. Words of the app's are taken from the context this widget is made in, not from a timer's.
  final String Function(DateTime now) text;

  /// False: said as it is, with no timer, until the widget is built again.
  final bool counting;

  /// Shown over the text under a pointer, or after a held finger.
  final String Function(DateTime now)? tooltip;

  /// What a screen reader hears in place of the text.
  final String Function(DateTime now)? semanticsLabel;

  final TextStyle? style;
  final TextAlign? textAlign;
  final int? maxLines;
  final TextOverflow? overflow;
  final bool? softWrap;

  @override
  State<CountingText> createState() => _CountingTextState();
}

typedef _Said = (String text, String? tooltip, String? label);

class _CountingTextState extends State<CountingText> {
  late _Said _said;
  bool _shown = true;

  _Said _say() {
    final now = clock.now();
    return (
      widget.text(now),
      widget.tooltip?.call(now),
      widget.semanticsLabel?.call(now),
    );
  }

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    // Off under a page that covers this one, and in a section that is not shown.
    _shown = TickerMode.valuesOf(context).enabled;
    _follow();
  }

  @override
  void didUpdateWidget(CountingText old) {
    super.didUpdateWidget(old);
    _follow();
  }

  @override
  void dispose() {
    _seconds.remove(_tick);
    super.dispose();
  }

  void _follow() =>
      widget.counting && _shown ? _seconds.add(_tick) : _seconds.remove(_tick);

  void _tick() {
    if (_say() != _said) setState(() {});
  }

  @override
  Widget build(BuildContext context) {
    final (says, tooltip, label) = _said = _say();
    final text = Text(
      says,
      semanticsLabel: label,
      style: widget.style,
      textAlign: widget.textAlign,
      maxLines: widget.maxLines,
      overflow: widget.overflow,
      softWrap: widget.softWrap,
    );
    if (tooltip == null) return text;
    return Tooltip(message: tooltip, excludeFromSemantics: true, child: text);
  }
}

/// The one timer of all the texts that count.
final _seconds = _Seconds();

final class _Seconds with WidgetsBindingObserver {
  final _texts = <VoidCallback>{};
  Timer? _timer;

  void add(VoidCallback text) {
    if (_texts.isEmpty) {
      WidgetsBinding.instance.addObserver(this);
      appLife.unseen.addListener(_changed);
    }
    _texts.add(text);
    _watch();
  }

  void remove(VoidCallback text) {
    if (!_texts.remove(text)) return;
    if (_texts.isEmpty) {
      WidgetsBinding.instance.removeObserver(this);
      appLife.unseen.removeListener(_changed);
    }
    _watch();
  }

  bool get _hidden =>
      appLife.unseen.value ||
      switch (WidgetsBinding.instance.lifecycleState) {
        AppLifecycleState.hidden ||
        AppLifecycleState.paused ||
        AppLifecycleState.detached => true,
        _ => false,
      };

  void _watch() {
    if (_texts.isEmpty || _hidden) {
      _timer?.cancel();
      _timer = null;
    } else {
      _timer ??= Timer.periodic(const Duration(seconds: 1), (_) => _tell());
    }
  }

  void _tell() {
    for (final text in _texts.toList()) {
      // One that throws does not stop the others.
      try {
        text();
      } catch (error, stack) {
        FlutterError.reportError(
          FlutterErrorDetails(
            exception: error,
            stack: stack,
            library: 'caney',
            context: ErrorDescription('while saying a text that counts'),
          ),
        );
      }
    }
  }

  // Shown again: what is on the screen is as old as the hiding.
  void _changed() {
    final stopped = _timer == null;
    _watch();
    if (stopped && _timer != null) _tell();
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) => _changed();
}

/// How long ago [then] was, counting on: `3 min ago`, in the words of the app ([Measures.ago]).
class AgeText extends StatelessWidget {
  const AgeText(
    this.then, {
    super.key,
    this.justNow = const Duration(minutes: 1),
    this.exact = true,
    this.style,
    this.textAlign,
    this.maxLines,
    this.overflow,
    this.softWrap,
  });

  final DateTime then;

  /// As [Measures.ago] takes it.
  final Duration justNow;

  /// Whether the day and the time are in a tooltip and heard by a screen reader after the age ([dayTimeOf]).
  final bool exact;

  final TextStyle? style;
  final TextAlign? textAlign;
  final int? maxLines;
  final TextOverflow? overflow;
  final bool? softWrap;

  @override
  Widget build(BuildContext context) {
    final words = AppWords.of(context);
    String age(DateTime now) => words.ago(then, now: now, justNow: justNow);
    final dayTime = dayTimeIn(context);
    String at(DateTime now) => dayTime(then, now);
    return CountingText(
      age,
      tooltip: exact ? at : null,
      semanticsLabel: exact ? (now) => '${age(now)}, ${at(now)}' : null,
      style: style,
      textAlign: textAlign,
      maxLines: maxLines,
      overflow: overflow,
      softWrap: softWrap,
    );
  }
}

/// How long it is since [since], counting on; or how long it took, standing still, once [until] is given. A time not
/// begun is nothing.
class ElapsedText extends StatelessWidget {
  const ElapsedText(
    this.since, {
    super.key,
    this.until,
    this.asClock = false,
    this.units = 2,
    this.style,
    this.textAlign,
    this.maxLines,
    this.overflow,
    this.softWrap,
  });

  final DateTime since;
  final DateTime? until;

  /// A player's clock, `1:02:03` ([clockText]), in figures of one width; else in words ([Measures.span]), `1 h 2 min`.
  final bool asClock;

  /// How many units the words have, as [Measures.span] takes it.
  final int units;

  final TextStyle? style;
  final TextAlign? textAlign;
  final int? maxLines;
  final TextOverflow? overflow;
  final bool? softWrap;

  @override
  Widget build(BuildContext context) {
    final words = AppWords.of(context);
    return CountingText(
      (now) {
        var time = (until ?? now).difference(since);
        if (time.isNegative) time = Duration.zero;
        return asClock ? clockText(time) : words.span(time, units: units);
      },
      counting: until == null,
      style: asClock
          ? const TextStyle(fontFeatures: [FontFeature.tabularFigures()])
                .merge(style)
          : style,
      textAlign: textAlign,
      maxLines: maxLines,
      overflow: overflow,
      softWrap: softWrap,
    );
  }
}
