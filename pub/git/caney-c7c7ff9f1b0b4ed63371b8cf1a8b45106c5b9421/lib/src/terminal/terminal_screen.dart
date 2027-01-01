import 'dart:async';

import 'package:flutter/foundation.dart';

import 'terminal_model.dart';

/// What happens when a program asks to put a text on the clipboard. It can never read it.
enum ProgramCopies {
  /// The person is asked, with the text; nothing reaches the clipboard without their press.
  asked,

  /// It is put there, while the terminal is drawn and takes input.
  allowed,

  /// Nothing happens and nothing is said.
  refused,
}

/// What became of a [TerminalScreen.paste].
enum TerminalPaste {
  /// It went to the program.
  sent,

  /// The person is asked first; what they answer is not told.
  asked,

  /// There was nothing in the text, or a line end alone, whose Enter is the person's.
  nothing,

  /// The screen takes no input, and nothing was pasted.
  refused,
}

/// What a terminal shows and holds: the text a program printed, the modes it set, the selection. The app keeps it as long as the
/// terminal, drawn or not; a `TerminalScreenView` draws it.
///
/// It tells its listeners when [title], [takesInput] or [fixedSize] changes and when a selection is made or gone, not of each output.
///
/// What a program prints is not trusted: it cannot read the clipboard, change the size, have its title typed back, or open anything.
class TerminalScreen extends ChangeNotifier {
  TerminalScreen({
    required void Function(Uint8List bytes) onInput,
    void Function(int columns, int rows)? onSize,
    int scrollback = 10000,
    bool takesInput = true,
    bool windowsHost = false,
    ProgramCopies programCopies = ProgramCopies.asked,
  }) {
    _model = TerminalModel(
      onInput: onInput,
      onSize: onSize,
      onChanged: notifyListeners,
      scrollback: scrollback,
      takesInput: takesInput,
      windowsHost: windowsHost,
      programCopies: programCopies,
    );
  }

  late final TerminalModel _model;

  /// A program starts: what was printed stays, and the modes, colours and title of the one before are gone, with what was left of
  /// a sequence or a letter it did not finish. It ends an [addStream] that still runs, and tells the size.
  ///
  /// After a stream was cut while the same program goes on, call [gap].
  void begin() => _model.begin();

  /// Some output was lost and the program goes on: half a sequence or a letter is dropped, everything else stays.
  void gap() => _model.gap();

  /// What the program printed: UTF-8, cut anywhere. Much at once is read in parts, a few milliseconds at a time.
  ///
  /// It keeps all it is given, however much [unread] is: an app that uses it bounds that itself, or uses [addStream].
  void add(List<int> bytes) => _model.add(bytes);

  /// How many characters of the output wait to be read.
  int get unread => _model.unread;

  /// [add]s all of [bytes], and pauses it while more than about a million characters wait to be read.
  ///
  /// Answers when the last of it is on the screen: true when the stream ended, false when [begin], another [addStream] or [dispose]
  /// came first. It fails as the stream does.
  Future<bool> addStream(Stream<List<int>> bytes) => _model.addStream(bytes);

  /// Whether what is typed or pasted, and the terminal's own answers, go to `onInput`. False before a program runs, after it ended, and
  /// for a person who may only look: then nothing goes out, no program may copy, and no size is told.
  ///
  /// Turning it on tells the size.
  bool get takesInput => _model.takesInput;
  set takesInput(bool value) => _model.takesInput = value;

  /// The size where somebody else decides it, for one who only looks on; null, the size is what the view has room for and `onSize` is told
  /// once it has settled. At most 1000 columns and 1000 rows.
  ({int columns, int rows})? get fixedSize => _model.fixedSize;
  set fixedSize(({int columns, int rows})? value) => _model.fixedSize = value;

  int get columns => _model.terminal.viewWidth;
  int get rows => _model.terminal.viewHeight;

  /// Whether the program runs under a Windows console, which fills its lines with blanks. False when that is not known: then lines
  /// that fill the width there are copied as one.
  bool get windowsHost => _model.terminal.windowsHost;
  set windowsHost(bool value) => _model.terminal.windowsHost = value;

  /// What happens when a program asks to copy. The person's "always" sets it to [ProgramCopies.allowed], for each program after this one
  /// too; it is kept nowhere else.
  ProgramCopies get programCopies => _model.programCopies;
  set programCopies(ProgramCopies value) => _model.programCopies = value;

  /// The title the program gave, on one line, at most 200 characters; empty for none. It is the program's word, and a program can call
  /// itself anything: an app shows it beside a name of its own, never alone as a window's or a tab's.
  String get title => _model.title;

  /// The selected text, without the blanks that end its lines; null for none.
  String? get selection => _model.selection;

  /// What was printed, the scrollback with it, without the blanks that end it; while a full-screen program runs, its screen.
  String text({int? lastLines}) => _model.text(lastLines: lastLines);

  /// Pastes [text] as if the person had: a command an app offers. It never runs a line the person has not agreed to: where the program
  /// would run each line as it arrives, the terminal asks, and an Enter at the end of a single line is left out.
  ///
  /// While the screen takes no input nothing is pasted, and the terminal says so.
  TerminalPaste paste(String text) => _model.paste(text, byPerson: false);

  void selectAll() => _model.selectAll();

  /// Opens the field of the search in the view, with the selected text in it where that is on one line.
  void find() => _model.find.open();

  /// Drops what was printed, all but the line of the cursor.
  void clear() => _model.clear();

  @override
  void dispose() {
    _model.dispose();
    super.dispose();
  }
}

/// The inside of [screen], for the view alone.
TerminalModel modelOf(TerminalScreen screen) => screen._model;
