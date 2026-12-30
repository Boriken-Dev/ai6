// A growing text is read at once while that is quick, and less often the more there is to read each time, so that what
// reading it costs in all stays in step with its length, and the longer a step takes, so that the app is not busy with
// nothing else.
import 'dart:async';
import 'dart:math' as math;

import 'package:clock/clock.dart';
import 'package:flutter/scheduler.dart';

import 'growing.dart';

/// Where a read took more characters than this, the next one of a text that goes on waits.
const _quick = 4096;

/// Where reading and drawing a step took more than this, the next one waits [_few] times as long, up to [_longest].
const _slow = Duration(milliseconds: 50);
const _few = 3;
const _longest = Duration(seconds: 5);

/// A [document] given each form of a text as it comes, which it reads in its own time: the last one always.
class PacedDocument {
  PacedDocument(this.onRead);

  /// Called when [document] has read a text after the [update] that gave it.
  final void Function() onRead;

  final document = GrowingDocument();
  String _latest = '';

  /// How long the last read makes the next one wait, the wait, and what reads a held link reference when no more comes.
  Duration _wait = Duration.zero;
  Timer? _cooling, _quiet;

  /// What the last read of a text that goes on took, until it is drawn.
  Duration? _step;
  bool _disposed = false;

  /// Takes the next form of the text. One that does not begin with the one before is read at once.
  void update(String text) {
    // A text that grows can stop in the middle of a character: its first half waits for the second.
    if (text.isNotEmpty &&
        (text.codeUnitAt(text.length - 1) & 0xFC00) == 0xD800) {
      text = text.substring(0, text.length - 1);
    }
    if (text == _latest) return;
    final appended = _latest.isNotEmpty && text.startsWith(_latest);
    _latest = text;
    _quiet?.cancel();
    if (!appended) {
      _cooling?.cancel();
      _cooling = null;
      _read(growing: false);
    } else if (_cooling == null) {
      _read(growing: true);
    }
  }

  void _read({required bool growing}) {
    final watch = clock.stopwatch()..start();
    document.update(_latest, growing: growing);
    _step = growing ? watch.elapsed : null;
    // Some work of each read is for the whole text, however little of it is new.
    final read = math.max(document.lastRead, document.text.length ~/ 8);
    _wait = Duration(milliseconds: read > _quick ? read ~/ 100 : 0);
    if (_wait > Duration.zero) _cooling = Timer(_wait, _cooled);
    _quiet?.cancel();
    if (document.holding) {
      final pause = _wait * 2;
      _quiet = Timer(
        pause > const Duration(milliseconds: 500)
            ? pause
            : const Duration(milliseconds: 500),
        () {
          _cooling?.cancel();
          _cooling = null;
          _read(growing: false);
          onRead();
        },
      );
    }
  }

  /// Called in the build that draws what was read: what the step took is the read and the frame from here on.
  void drawing() {
    final read = _step;
    if (read == null) return;
    _step = null;
    final watch = clock.stopwatch()..start();
    SchedulerBinding.instance.addPostFrameCallback(
      (_) => _took(read + watch.elapsed),
    );
  }

  void _took(Duration step) {
    if (_disposed || step <= _slow) return;
    var wait = step * _few;
    if (wait > _longest) wait = _longest;
    if (wait <= _wait) return;
    _wait = wait;
    _cooling?.cancel();
    _cooling = Timer(wait, _cooled);
  }

  void _cooled() {
    _cooling = null;
    if (document.text == _latest) return;
    _read(growing: true);
    onRead();
  }

  void dispose() {
    _disposed = true;
    _cooling?.cancel();
    _quiet?.cancel();
  }
}
