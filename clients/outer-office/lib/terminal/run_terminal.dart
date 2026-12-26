import 'dart:async';

import 'dart:convert';

import 'package:material_ui/material_ui.dart';
import 'package:xterm2/xterm.dart';

import '../widgets/oo_inline.dart';

/// Decodes a terminal's UTF-8 byte stream without losing split characters.
Stream<String> decodeTerminalOutput(Stream<List<int>> bytes) =>
    const Utf8Decoder(allowMalformed: true).bind(bytes);

/// The model of a Run's terminal, whose handlers are the app's own: the size is the view's, and
/// what a Run prints is drawn.
class RunTerminalModel extends Terminal {
  RunTerminalModel({
    super.maxLines,
    void Function(String text)? onOutput,
    super.onResize,
  }) : super(
         onClipboardQuery: (_) => null,
         onClipboardStore: (_, _) {},
         allowKittyClipboard: false,
         allowITerm2ClipboardCapture: false,
       ) {
    this.onOutput = (text) {
      if (_writing && !_report.hasMatch(text)) return;
      onOutput?.call(text);
    };
  }

  /// What is passed on while the output is drawn: a report in numbers of what the terminal is and
  /// where its cursor stands, which full-screen programs read when they start.
  static final _report = RegExp(
    r'^\x1b(?:'
    r'\[[?>=]?\d+(?:;\d+)*[cnRtu]'
    r'|\[\??\d+;\d\$y'
    r'|\](?:[45];)?\d+;rgb:[\da-f]{4}/[\da-f]{4}/[\da-f]{4}(?:\x1b\\|\x07)'
    r')$',
  );

  /// The most columns and rows of a view: beyond any screen's, and small enough to hold.
  static const mostCells = 1000;

  bool _writing = false;

  @override
  void write(String data) {
    _writing = true;
    try {
      super.write(data);
    } finally {
      _writing = false;
    }
  }

  @override
  void resize(
    int newWidth,
    int newHeight, [
    int? pixelWidth,
    int? pixelHeight,
  ]) {
    if (_writing) return;
    super.resize(
      newWidth.clamp(1, mostCells),
      newHeight.clamp(1, mostCells),
      pixelWidth,
      pixelHeight,
    );
  }

  /// At most a screen of [count] repeats: what is past it scrolls the same characters.
  @override
  void repeatPreviousCharacter(int count) =>
      super.repeatPreviousCharacter(count.clamp(0, viewWidth * viewHeight));

  /// The keyboard is the person's to use.
  @override
  void setKeyboardActionMode(bool enabled) {}

  @override
  void reportTitle() {}

  @override
  void reportITerm2Variable(String data) {}
}

/// Renders one existing Run; it never starts or resumes a Run.
class RunTerminal extends StatefulWidget {
  const RunTerminal({
    required this.output,
    this.onInput,
    this.onResize,
    this.writeLeaseHeld = false,
    this.maxLines = 10000,
    super.key,
  });

  final Stream<List<int>> output;
  final ValueChanged<List<int>>? onInput;
  final void Function(int columns, int rows)? onResize;
  final bool writeLeaseHeld;
  final int maxLines;

  @override
  State<RunTerminal> createState() => _RunTerminalState();
}

class _RunTerminalState extends State<RunTerminal> {
  late final Terminal _terminal;
  StreamSubscription<String>? _output;
  String? _streamNotice;

  bool get _canWrite => widget.writeLeaseHeld && widget.onInput != null;

  @override
  void initState() {
    super.initState();
    _terminal = RunTerminalModel(
      maxLines: widget.maxLines,
      onOutput: (text) {
        if (_canWrite) widget.onInput!(utf8.encode(text));
      },
      onResize: (columns, rows, _, _) {
        if (_canWrite) widget.onResize?.call(columns, rows);
      },
    );
    _listen();
  }

  @override
  void didUpdateWidget(RunTerminal oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.output != widget.output) {
      unawaited(_output?.cancel());
      _streamNotice = null;
      _listen();
    }
  }

  void _listen() {
    _output = decodeTerminalOutput(widget.output).listen(
      _draw,
      onError: (Object _, StackTrace _) =>
          _showStreamNotice('Terminal stream disconnected.'),
      onDone: () {
        if (_streamNotice == null || _streamNotice == _notDrawn) {
          _showStreamNotice('Terminal stream ended.');
        }
      },
    );
  }

  static const _notDrawn = 'Some of the output could not be drawn.';

  void _draw(String text) {
    try {
      _terminal.write(text);
    } on Object {
      _showStreamNotice(_notDrawn);
    }
  }

  void _showStreamNotice(String notice) {
    if (mounted && _streamNotice != notice) {
      setState(() => _streamNotice = notice);
    }
  }

  @override
  void dispose() {
    unawaited(_output?.cancel());
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => Stack(
    fit: StackFit.expand,
    children: [
      TerminalView(
        _terminal,
        readOnly: !_canWrite,
        autofocus: false,
        textStyle: const TerminalStyle(fontFamily: 'monospace', fontSize: 14),
      ),
      if (_streamNotice case final notice?)
        Align(
          alignment: Alignment.topCenter,
          child: ColoredBox(
            color: Color(0xff48242b),
            child: Padding(
              padding: EdgeInsets.symmetric(horizontal: 12, vertical: 8),
              child: OoInline(notice),
            ),
          ),
        ),
    ],
  );
}
