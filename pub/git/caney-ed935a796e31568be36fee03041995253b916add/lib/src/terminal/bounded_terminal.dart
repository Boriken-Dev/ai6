import 'dart:math' as math;

import 'package:xterm2/core.dart';

import 'plain_text.dart';

/// xterm2's terminal without what output must not do here: type for the person, stop the keys, take all time or memory, throw. Output
/// is not trusted: a file shown with `cat` can hold any sequence.
///
/// Nothing of Flutter is in it, so that `tool/terminal_sweep.dart` can try it under a limit of memory.
class BoundedTerminal extends Terminal {
  BoundedTerminal({
    required super.maxLines,
    required void Function(String text) onCopy,
    super.platform,
  }) : super(
         // All three are set: xterm2's view puts in one of its own, which obeys, where there is none.
         onClipboardStore: (selector, text) {
           if (selector == 'c' && text.isNotEmpty) onCopy(text);
         },
         onClipboardQuery: (_) => null,
         clipboardDecoder: null,
         // Two more ways to the clipboard, of up to 10 MB.
         allowITerm2ClipboardCapture: false,
         allowKittyClipboard: false,
       );

  /// What xterm2 sends while it reads output is an answer to it, and output may ask for anything: these alone go out. Each is a frame
  /// and in it numbers, of a bound length, and letters that are always the same; none has a line end or a word of the program's.
  static final _answers = RegExp(
    '^(?:'
    // What the terminal is and does, where the cursor is, whether a mode is on, the size, the focus.
    r'\x1b\[(?:\?\d{1,3}(?:;\d{1,3}){0,8}c|>\d;\d{1,8};\dc|0n|\?\d{1,3}(?:;\d){0,3}n|\d{1,4};\d{1,4}R|\?\d{1,4};\d{1,4};1R'
    r'|\??\d{1,5};\d\$y|\?\d{1,3}u|[468];\d{1,6};\d{1,6}t|48(?:;\d{1,6}){4}t|[IO])'
    r'|\x1bP(?:!\|0{8}|>\|xterm2 [\d.]{1,12}|0\$r|1\$r>?[\d:;]{0,120}[ "'
    "'"
    r'$*,]?[a-z|}~]|1\+r[\dA-F]{2,40}(?:=[\dA-F]{0,400})?)\x1b\\'
    // Colours.
    r'|\x1b\](?:[45];\d{1,3}|1\d);rgb:[\da-f]{4}/[\da-f]{4}/[\da-f]{4}\x1b\\'
    r'|\x1b\]1337;ReportCellSize=\d{1,5};\d{1,5}\x1b\\'
    r')$',
  );

  static bool isAnswer(String text) => _answers.hasMatch(text);

  static const _piece = 4096;

  /// How many cells a piece may touch, which takes some milliseconds, and some tens where the screen has to scroll for them.
  static const _work = 100000;

  /// The end of what of [text] is read at once: less where it may cost much, since three letters can fill a screen, and a line end one
  /// row of it.
  int endOfPiece(String text, int from) {
    final end = math.min(text.length, from + _piece);
    var left = _work;
    for (var at = from; at < end; at++) {
      left -= switch (text.codeUnitAt(at)) {
        0x1b => _cellsOf(text, at + 1),
        >= 0x80 && < 0xa0 => viewWidth * viewHeight,
        >= 0x0a && <= 0x0c => viewWidth,
        _ => 1,
      };
      if (left < 0 && at > from) return at;
    }
    return end;
  }

  /// How many cells the sequence at [at], after its ESC, may touch: colours none, most a row, and one that is not known the screen.
  int _cellsOf(String text, int at) {
    final end = math.min(text.length, at + 40);
    if (at < end && text.codeUnitAt(at) == 0x5b) {
      for (at++; at < end; at++) {
        final each = text.codeUnitAt(at);
        if (each >= 0x30 && each <= 0x3b) continue;
        switch (String.fromCharCode(each)) {
          case 'm':
            return 1;
          case 'A' || 'B' || 'C' || 'D' || 'G' || 'H' || 'K' || 'd':
            return viewWidth;
        }
        break;
      }
    }
    return viewWidth * viewHeight;
  }

  /// The last character given to xterm2 was an ESC, or only controls came after it.
  bool _escaped = false;

  /// What came after an ESC of a sequence whose end has not come, without the controls in it, and the first character of it, or 0.
  final _begun = StringBuffer();
  int _kind = 0;
  static const _csi = 0x5b, _osc = 0x5d;

  /// A longer one is none, `ESC ]` with a text to copy the longest: it goes on as it is, and xterm2 leaves it out up to its end.
  int get _longest => _kind == _osc ? 140000 : 257;

  void _begin(int kind) {
    _kind = kind;
    _begun.writeCharCode(kind);
  }

  void _endInto(StringBuffer? out) {
    if (out != null) {
      out.write(_begun);
      _escaped = false;
    }
    _begun.clear();
    _kind = 0;
  }

  /// A sequence goes on when it is whole, and the controls in it, which are carried out before it, at once: each is done once and read
  /// once, wherever output is cut. What is held back shows nothing, and is no text.
  @override
  void write(String data) {
    final out = StringBuffer();
    var from = 0;
    for (var at = 0; at < data.length; at++) {
      final each = data.codeUnitAt(at);
      if (_kind != 0) {
        final ends =
            each == 0x18 ||
            each == 0x1a ||
            each == 0x1b ||
            each >= 0x80 && each < 0xa0 ||
            _kind == _osc && each == 0x07;
        if (ends) {
          // Read below as what it is anywhere; a sequence of numbers is over without a word.
          _endInto(_kind == _osc ? out : null);
          from = at;
        } else {
          from = at + 1;
          if (each < 0x20) {
            if (_kind != _osc) out.writeCharCode(each);
          } else if (each != 0x7f) {
            _begun.writeCharCode(each);
            final whole = switch (_kind) {
              _csi => each >= 0x40 && each < 0x7f,
              _osc => false,
              _ => true,
            };
            if (whole || _begun.length > _longest) _endInto(out);
          }
          continue;
        }
      }
      switch (each) {
        case 0x9b || 0x9d:
          // The same as ESC and [ or ].
          out
            ..write(data.substring(from, at))
            ..write('\x1b');
          from = at + 1;
          _escaped = true;
          _begin(each - 0x40);
        case 0x1b:
          _escaped = true;
        case _csi || _osc || 0x23 || >= 0x28 && <= 0x2b when _escaped:
          out.write(data.substring(from, at));
          from = at + 1;
          _begin(each);
        case 0x18 || 0x1a || >= 0x20 && != 0x7f:
          _escaped = false;
      }
    }
    out.write(data.substring(from));
    super.write(out.toString());
  }

  /// The view gives the size of a cell too; output, which may ask for any size, does not.
  @override
  void resize(
    int newWidth,
    int newHeight, [
    int? pixelWidth,
    int? pixelHeight,
  ]) {
    if (pixelWidth == null || pixelHeight == null) return;
    super.resize(newWidth, newHeight, pixelWidth, pixelHeight);
  }

  /// A size that is not the view's.
  void sizeTo(int columns, int rows) => super.resize(columns, rows);

  /// How often the whole screen was cleared: what is printed then is new, wherever the cursor was before.
  int cleared = 0;

  @override
  void eraseDisplay() {
    cleared++;
    super.eraseDisplay();
  }

  @override
  void eraseDisplayScrollComplete() {
    cleared++;
    super.eraseDisplayScrollComplete();
  }

  @override
  void eraseDisplayBelow() {
    if (buffer.cursorX == 0 && buffer.cursorY == 0) cleared++;
    super.eraseDisplayBelow();
  }

  @override
  void clear() {
    cleared++;
    super.clear();
  }

  // What output asks for as often as it likes: more than there is room for shows nothing more, takes minutes, and a number that does
  // not fit comes here as less than nothing.

  static int _most(int asked, int most) =>
      asked < 0 || asked > most ? most : asked;
  int _columns(int asked) => _most(asked, viewWidth);
  int _rows(int asked) => _most(asked, viewHeight);

  @override
  void repeatPreviousCharacter(int count) =>
      super.repeatPreviousCharacter(_most(count, viewWidth * viewHeight));
  @override
  void insertLines(int amount) => super.insertLines(_rows(amount));
  @override
  void deleteLines(int amount) => super.deleteLines(_rows(amount));
  @override
  void scrollUp(int amount) => super.scrollUp(_rows(amount));
  @override
  void scrollDown(int amount) => super.scrollDown(_rows(amount));
  @override
  void cursorNextLine(int amount) => super.cursorNextLine(_rows(amount));
  @override
  void cursorPrecedingLine(int amount) =>
      super.cursorPrecedingLine(_rows(amount));
  @override
  void insertBlankChars(int amount) => super.insertBlankChars(_columns(amount));
  @override
  void deleteChars(int amount) => super.deleteChars(_columns(amount));
  @override
  void eraseChars(int amount) => super.eraseChars(_columns(amount));
  @override
  void insertColumns(int amount) => super.insertColumns(_columns(amount));
  @override
  void deleteColumns(int amount) => super.deleteColumns(_columns(amount));
  @override
  void moveForwardTabs(int count) => super.moveForwardTabs(_columns(count));
  @override
  void moveBackwardTabs(int count) => super.moveBackwardTabs(_columns(count));

  /// While it is on the screen is not drawn, 150 ms at most; said again before they are over it would begin them anew, without end.
  @override
  void setSynchronizedUpdateMode(bool enabled) {
    if (enabled && synchronizedUpdateMode) return;
    super.setSynchronizedUpdateMode(enabled);
  }

  /// It would leave the keyboard dead without a word.
  @override
  void setKeyboardActionMode(bool enabled) {}

  /// Not among the answers that go out, so there is nothing to keep for it.
  @override
  void assignUserPreferredSupplementalSet(int size, String charsetFinal) {}
  @override
  void sendUserPreferredSupplementalSet() {}

  /// What is on the screen is nobody's to ask for.
  @override
  void sendRectChecksum(
    int id,
    int page,
    int? top,
    int? left,
    int? bottom,
    int? right,
  ) {}

  @override
  void setTitle(String name) => super.setTitle(plainLine(name));

  /// Not among the answers that go out.
  @override
  void reportTitle() {}

  @override
  void reportITerm2Variable(String data) {}
}
