import 'dart:async';
import 'dart:collection';
import 'dart:convert';
import 'dart:math' as math;

import 'package:flutter/foundation.dart';
import 'package:xterm2/xterm.dart';

import 'bounded_terminal.dart';
import 'guarded_terminal.dart';
import 'plain_text.dart';
import 'terminal_find.dart';
import 'terminal_screen.dart';

/// What the strip in a terminal asks or says.
sealed class StripEntry {
  const StripEntry();
}

/// A program wants [text] on the clipboard.
final class CopyAsked extends StripEntry {
  const CopyAsked(this.text);

  final String text;
}

/// [text] has [lines] lines, each of which the program would run as it arrives.
final class PasteAsked extends StripEntry {
  const PasteAsked(this.text, this.lines, {required this.byPerson});

  /// With `\r` for each line end.
  final String text;

  final int lines;

  /// The person's own paste, about which they may say not to be asked again.
  final bool byPerson;
}

/// Something did not happen, and [why].
final class Said extends StripEntry {
  const Said(this.why);

  final TerminalNotice why;
}

enum TerminalNotice {
  takesNothing,
  nothingToPaste,
  pasteRefused,
  copyRefused,
  linkRefused,
  copiesOver,
  pasteLate,
}

/// A paste the person asked for whose text the clipboard has not given yet.
final class ComingPaste {
  ComingPaste._();

  Timer? _timer;
  bool _late = false;
  VoidCallback? _act;
}

/// What a [TerminalScreen] does; the view reads it through [modelOf].
final class TerminalModel {
  TerminalModel({
    required this.onInput,
    required this.onSize,
    required this.onChanged,
    required int scrollback,
    required this._takesInput,
    required bool windowsHost,
    required this._programCopies,
  }) {
    terminal = GuardedTerminal(
      maxLines: scrollback,
      windowsHost: windowsHost,
      onViewSize: _viewSized,
      onCopy: _copyWanted,
      onLines: (text) => onLines?.call(text),
    );
    terminal
      ..onOutput = _out
      ..onTitleChange = (title) {
        if (title == _title) return;
        _title = title;
        onChanged();
      };
    // Until a view has the keyboard.
    terminal.focusInput(false);
    // The model's, whichever view draws it: xterm2's view takes its own away with it.
    terminal
      ..onColorQuery = ((code, index) => colourOf?.call(code, index))
      ..onColorSchemeQuery = (() => switch (isDark?.call()) {
        true => TerminalColorScheme.dark,
        false => TerminalColorScheme.light,
        null => null,
      });
    controller.addListener(_selectionMayHaveChanged);
  }

  /// How many microseconds output is read before the app has its turn.
  @visibleForTesting
  static int budget = 4000;

  /// What may wait before a stream is paused, and what is left when it goes on.
  static const _tooMuch = 1024 * 1024;
  static const _little = 256 * 1024;

  /// How long a size holds still before it is told: a divider dragged gives dozens, and a program draws its screen anew for each.
  static const _settling = Duration(milliseconds: 80);

  /// The most columns and rows [fixedSize] takes: each line of the scrollback has room for a whole row.
  static const _most = 1000;

  final void Function(Uint8List bytes) onInput;
  final void Function(int columns, int rows)? onSize;
  final VoidCallback onChanged;

  late final GuardedTerminal terminal;
  final controller = TerminalController();
  late final find = TerminalFind(terminal, controller);

  /// What the strip shows.
  final strip = ValueNotifier<StripEntry?>(null);

  /// Puts a text on the clipboard of the window the terminal is drawn in, and says whether it is there; null while it is not drawn.
  Future<bool> Function(String text)? copyNow;

  /// Text a keyboard typed at once that is asked about as the person's own paste is.
  void Function(String text)? onLines;

  /// Brings the end of the text into view.
  VoidCallback? onPasted;

  /// The colours the terminal is drawn in, which a program may ask for: by xterm's code, and the index of the palette for 4.
  int? Function(int code, int? index)? colourOf;
  bool Function()? isDark;

  ProgramCopies _programCopies;
  ProgramCopies get programCopies => _programCopies;
  set programCopies(ProgramCopies value) {
    _programCopies = value;
    _refusals = 0;
  }

  String _title = '';
  String get title => _title;

  bool _disposed = false;

  // Input.

  bool _takesInput;
  bool get takesInput => _takesInput;
  set takesInput(bool value) {
    if (value == _takesInput) return;
    _takesInput = value;
    if (value) {
      if (strip.value is Said) strip.value = null;
      _told = null;
      _tell();
    } else {
      _settle?.cancel();
      _forgetQuestions();
      _drop();
      terminal.held.letGo();
    }
    onChanged();
  }

  bool _writing = false;

  void _write(String text) {
    _writing = true;
    try {
      terminal.write(text);
    } finally {
      _writing = false;
    }
  }

  void _out(String data) {
    if (_writing) {
      // An answer to a program that is over would be typed to the next one.
      if (_starts == 0 && BoundedTerminal.isAnswer(data)) _send(data);
    } else if (_line.isEmpty || _reports.hasMatch(data)) {
      _send(data);
    } else {
      _giveUp([
        for (final each in _line)
          if (each is ComingPaste && each._late) each,
      ]);
      _line.isEmpty ? _send(data) : _line.add(data);
    }
  }

  // What the pointer, the focus and the size tell a program that asked for it: nobody types them.
  static final _reports = RegExp(
    r'^\x1b\[(?:[IO]|M[^]{3}|<[\d;]+[Mm]|\d+(?:;\d+)*M|48;[\d;]+t|\?997;\dn)$',
  );

  void _send(String data) {
    if (!_takesInput) return;
    // The oldest form of a mouse report has a byte for each number.
    final report =
        data.length == 6 &&
        data.startsWith('\x1b[M') &&
        terminal.mouseReportMode == MouseReportMode.normal;
    onInput(report ? latin1.encode(data) : utf8.encode(data));
  }

  /// Pastes whose text the clipboard has not given yet, and what was typed after each: it goes to the program in this order.
  final _line = Queue<Object>();

  /// The person has asked for a paste, which [come] gives once the clipboard is read. What is typed until then comes after it, but waits
  /// a second at most: then, and for what is typed later, the paste is given up, so that it never stands in the middle of a typed line.
  ComingPaste coming() {
    final paste = ComingPaste._();
    paste._timer = Timer(const Duration(seconds: 1), () {
      paste._late = true;
      final after = _line.skipWhile((each) => !identical(each, paste));
      if (after.any((each) => each is String)) _giveUp([paste]);
    });
    _line.add(paste);
    return paste;
  }

  /// The clipboard was read for [paste], and [act] pastes it or says why not: in its turn, or never where another program has begun.
  void come(ComingPaste paste, VoidCallback act) {
    if (!_line.contains(paste)) return;
    paste._timer?.cancel();
    paste._act = act;
    _flush();
  }

  /// A paste whose text is there already, after those that are still read.
  void inTurn(VoidCallback act) => _line.isEmpty ? act() : come(coming(), act);

  void _flush() {
    while (_line.isNotEmpty) {
      switch (_line.first) {
        case final String typed:
          _line.removeFirst();
          _send(typed);
        case ComingPaste(_act: final act?):
          _line.removeFirst();
          act();
        default:
          return;
      }
    }
  }

  void _giveUp(Iterable<ComingPaste> late) {
    if (late.isEmpty) return;
    for (final paste in late) {
      paste._timer?.cancel();
      _line.remove(paste);
    }
    _flush();
    say(TerminalNotice.pasteLate);
  }

  void _drop() {
    for (final each in _line) {
      if (each is ComingPaste) each._timer?.cancel();
    }
    _line.clear();
  }

  /// Pastes [text]; with [asks], a line that would run is asked about first.
  TerminalPaste paste(String text, {required bool byPerson, bool asks = true}) {
    if (_disposed) return TerminalPaste.refused;
    if (!_takesInput) {
      if (text.isNotEmpty) say(TerminalNotice.takesNothing);
      return TerminalPaste.refused;
    }
    var plain = pasteOf(text);
    if (asks && !_marksPastes) {
      final first = plain.indexOf('\r');
      if (first >= 0 && first == plain.length - 1) {
        // Only its Enter would run it, and that is the person's.
        plain = plain.substring(0, first);
      } else if (first >= 0) {
        final lines = '\r'.allMatches(plain).length;
        strip.value = PasteAsked(
          plain,
          plain.endsWith('\r') ? lines : lines + 1,
          byPerson: byPerson,
        );
        // An Enter typed after it would run what the program has already, and answer nothing.
        _drop();
        return TerminalPaste.asked;
      }
    }
    if (plain.isEmpty) return TerminalPaste.nothing;
    _paste(plain);
    return TerminalPaste.sent;
  }

  /// Whether the program takes a paste as one, and runs no line of it. One that has only begun does not yet, whatever was read last.
  bool get _marksPastes => _starts == 0 && terminal.bracketedPasteMode;

  void _paste(String plain) {
    _send(_marksPastes ? '\x1b[200~$plain\x1b[201~' : plain);
    controller.clearSelection();
    onPasted?.call();
  }

  /// Says [why] where no question waits for its answer.
  void say(TerminalNotice why) {
    if (_disposed || strip.value is CopyAsked || strip.value is PasteAsked) {
      return;
    }
    strip.value = Said(why);
  }

  /// The person's answer to what the strip shows; [always] is for this screen and a [CopyAsked].
  void answer(StripEntry entry, {required bool yes, bool always = false}) {
    if (!identical(strip.value, entry)) return;
    strip.value = switch (entry) {
      CopyAsked() => null,
      _ => _copyWaiting,
    };
    _copyWaiting = null;
    if (!yes) {
      if (entry is CopyAsked && ++_refusals == _patience) {
        say(TerminalNotice.copiesOver);
      }
      return;
    }
    switch (entry) {
      case CopyAsked(:final text):
        _refusals = 0;
        if (always) programCopies = ProgramCopies.allowed;
        unawaited(copy(text));
      case PasteAsked(:final text):
        _paste(text);
      case Said():
    }
  }

  // A program's wish that waits behind what the person is asked about their own paste, which it must not replace under their finger.
  CopyAsked? _copyWaiting;

  /// How often in a row the person said no to this program's wishes, and after how many it is not asked any more.
  int _refusals = 0;
  static const _patience = 2;

  void _copyWanted(String text) {
    if (!_takesInput || _starts > 0) return;
    switch (programCopies) {
      case ProgramCopies.refused:
        return;
      case ProgramCopies.allowed:
        // A browser may want a press for it after all.
        unawaited(
          copyNow?.call(text).then((there) {
            if (!there) _ask(text);
          }),
        );
      case ProgramCopies.asked:
        _ask(text);
    }
  }

  void _ask(String text) {
    if (_disposed || !_takesInput || _refusals >= _patience) return;
    final asked = CopyAsked(text);
    if (strip.value is PasteAsked) {
      _copyWaiting = asked;
    } else {
      strip.value = asked;
    }
  }

  /// Copies [text] from a press or a key of the person, and says where that was refused.
  Future<void> copy(String text) async {
    final there = await copyNow?.call(text) ?? false;
    if (!there) say(TerminalNotice.copyRefused);
  }

  void _forgetQuestions() {
    _copyWaiting = null;
    strip.value = null;
  }

  // Output.

  // Strings, and what is to happen between them; of the first, [_readOfFirst] is read.
  final _waiting = Queue<Object>();
  int _readOfFirst = 0;
  int _waitingLength = 0;
  int get unread => _waitingLength;
  int _starts = 0;
  bool _reading = false;
  Timer? _next;
  final _clock = Stopwatch()..start();
  int _turnEnds = 0;
  int _spent = 0;

  late ByteConversionSink _decoder = _newDecoder();
  ByteConversionSink _newDecoder() =>
      const Utf8Decoder(allowMalformed: true)
          .startChunkedConversion(_Printed(_printed));

  void _printed(String text) {
    if (text.isEmpty) return;
    _waiting.add(text);
    _waitingLength += text.length;
  }

  void add(List<int> bytes) {
    if (_disposed) return;
    _decoder.add(bytes);
    _read();
    final from = _from;
    if (from != null && !from.isPaused && _waitingLength > _tooMuch) {
      from.pause();
    }
  }

  void _then(VoidCallback act) {
    _waiting.add(act);
    _read();
  }

  /// Reads what waits, for [budget] microseconds, and goes on in a later turn: keys, among them the one that stops the program, are
  /// heard and frames drawn in between. What is added within 8 milliseconds is one turn, however many calls bring it.
  void _read() {
    if (_reading || _disposed) return;
    _reading = true;
    final now = _clock.elapsedMicroseconds;
    if (now >= _turnEnds) {
      _turnEnds = now + 2 * budget;
      _spent = 0;
    }
    try {
      while (_waiting.isNotEmpty && !_disposed) {
        final head = _waiting.first;
        if (head is VoidCallback) {
          _waiting.removeFirst();
          head();
          continue;
        }
        if (_spent >= budget) break;
        final text = head as String;
        final from = _readOfFirst;
        var to = terminal.endOfPiece(text, from);
        // Not between the halves of a letter of two.
        if (to < text.length && text.codeUnitAt(to) & 0xfc00 == 0xdc00) to++;
        if (to == text.length) {
          _waiting.removeFirst();
          _readOfFirst = 0;
        } else {
          _readOfFirst = to;
        }
        _waitingLength -= to - from;
        final start = _clock.elapsedMicroseconds;
        _write(text.substring(from, to));
        _spent += _clock.elapsedMicroseconds - start;
      }
    } finally {
      _reading = false;
      if (_waiting.isNotEmpty && !_disposed) {
        _next ??= Timer(Duration.zero, () {
          _next = null;
          _turnEnds = 0;
          _read();
        });
      }
    }
    if (_waitingLength < _little && (_from?.isPaused ?? false)) _from!.resume();
  }

  StreamSubscription<List<int>>? _from;
  Completer<bool>? _ended;

  Future<bool> addStream(Stream<List<int>> bytes) {
    _leaveStream();
    final ended = Completer<bool>();
    if (_disposed) return Future.value(false);
    _ended = ended;
    void end(VoidCallback act) {
      if (!identical(_ended, ended)) return;
      _from = null;
      // After what waits has been read, so that words about the end come below it.
      _then(() {
        if (ended.isCompleted) return;
        _ended = null;
        act();
      });
    }

    _from = bytes.listen(
      add,
      onError: (Object error, StackTrace trace) =>
          end(() => ended.completeError(error, trace)),
      onDone: () => end(() => ended.complete(true)),
      cancelOnError: true,
    );
    return ended.future;
  }

  void _leaveStream() {
    unawaited(_from?.cancel());
    _from = null;
    final ended = _ended;
    _ended = null;
    if (ended != null && !ended.isCompleted) ended.complete(false);
  }

  void begin() {
    if (_disposed) return;
    _leaveStream();
    _decoder = _newDecoder();
    _forgetQuestions();
    terminal.held.letGo();
    _drop();
    _refusals = 0;
    _starts++;
    _then(() {
      _write(_fresh);
      _starts--;
      terminal.setTitle('');
      if (terminal.buffer.cursorX > 0) _write('\r\n');
    });
    _told = null;
    _tell();
  }

  // Half a sequence is dropped, the first screen shown, and modes, colours and the cursor's style put back.
  static final _fresh =
      '\x18\x1b[?1047l\x1b[!p\x1b[0m\x1b]104\x07\x1b]105\x07'
      '${[for (var each = 110; each <= 119; each++) '\x1b]$each\x07'].join()}';

  /// Puts back the modes a program that ended left on; the text stays.
  void reset() {
    if (_disposed) return;
    terminal.held.letGo();
    _then(() => _write(_fresh));
  }

  void gap() {
    if (_disposed) return;
    // The old decoder is not closed: it would print a mark for the letter it has half of.
    _decoder = _newDecoder();
    _then(() => _write('\x18'));
  }

  // Size.

  (int, int)? _viewSize;
  (int, int)? _told;
  Timer? _settle;

  ({int columns, int rows})? _fixedSize;
  ({int columns, int rows})? get fixedSize => _fixedSize;
  set fixedSize(({int columns, int rows})? value) {
    final fixed = value == null
        ? null
        : (
            columns: value.columns.clamp(1, _most),
            rows: value.rows.clamp(1, _most),
          );
    if (fixed == _fixedSize) return;
    _fixedSize = fixed;
    if (fixed != null) {
      _settle?.cancel();
      terminal.sizeTo(fixed.columns, fixed.rows);
    } else {
      _told = null;
      if (_viewSize case (final columns, final rows)) {
        terminal.sizeTo(columns, rows);
      }
      _tell();
    }
    onChanged();
  }

  bool _viewSized(int columns, int rows) {
    final size = (math.max(columns, 1), math.max(rows, 1));
    if (size != _viewSize) {
      _viewSize = size;
      _tellSoon(size);
    }
    return _fixedSize == null;
  }

  void _tellSoon((int, int) size) {
    if (_told == null) {
      // In the middle of a layout, where the app must not be called.
      scheduleMicrotask(_tell);
      return;
    }
    _settle?.cancel();
    if (size != _told) _settle = Timer(_settling, _tell);
  }

  void _tell() {
    _settle?.cancel();
    final size = _viewSize;
    if (_disposed || !_takesInput || _fixedSize != null) return;
    if (size == null || size == _told) return;
    _told = size;
    onSize?.call(size.$1, size.$2);
  }

  // Text.

  bool _hadSelection = false;
  void _selectionMayHaveChanged() {
    final has = controller.selection != null;
    if (has == _hadSelection) return;
    _hadSelection = has;
    onChanged();
  }

  String? get selection {
    final range = controller.selectionFor(terminal.buffer);
    if (range == null) return null;
    final text = terminal.buffer.getText(range, true);
    return text.isEmpty ? null : text;
  }

  String text({int? lastLines}) {
    final lines = terminal.buffer.getText().split('\n');
    while (lines.isNotEmpty && lines.last.trimRight().isEmpty) {
      lines.removeLast();
    }
    final from = lastLines == null ? 0 : math.max(0, lines.length - lastLines);
    return lines.skip(from).map((line) => line.trimRight()).join('\n');
  }

  /// All that was printed, without the empty lines below it.
  void selectAll() {
    final buffer = terminal.buffer;
    var last = buffer.height - 1;
    while (last > 0 && buffer.lines[last].getText().trimRight().isEmpty) {
      last--;
    }
    controller.setSelection(
      buffer.createAnchor(0, 0),
      buffer.createAnchor(terminal.viewWidth, last),
      mode: SelectionMode.line,
    );
  }

  void clear() {
    controller.clearSelection();
    terminal.clear();
  }

  void dispose() {
    _disposed = true;
    _next?.cancel();
    _settle?.cancel();
    _drop();
    _leaveStream();
    _waiting.clear();
    find.dispose();
    controller.dispose();
    terminal.held.dispose();
    terminal.dispose();
    strip.dispose();
  }
}

final class _Printed implements Sink<String> {
  _Printed(this.onText);

  final void Function(String text) onText;

  @override
  void add(String data) => onText(data);

  @override
  void close() {}
}
