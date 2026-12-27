/// A Run's terminal, drawn with caney's shared one. On the web it is a deferred library, loaded
/// with the first terminal opened; only `run_terminal_host.dart` imports it.
library;

import 'dart:async';

import 'package:caney/terminal.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../theme/oo_tokens.dart';
import '../widgets/in_terminal.dart';
import '../widgets/oo_inline.dart';
import 'run_connection.dart';

/// The family of the bundled monospace face, which [loadTerminalFont] loads.
const terminalFontFamily = 'OoTerminalMono';

/// The bundled weights of [terminalFontFamily].
const terminalFontAssets = [
  'assets/fonts/SourceCodePro-Regular.otf',
  'assets/fonts/SourceCodePro-Bold.otf',
];

Future<void>? _font;
bool _fontPreloaded = false;

/// Loads the terminal's font: a browser has no monospace face of its own.
Future<void> loadTerminalFont() =>
    // A future of its own each time: a test's clock runs only those made under it.
    _fontPreloaded
    ? Future.value()
    : _font ??= () {
        final loader = FontLoader(terminalFontFamily);
        for (final asset in terminalFontAssets) {
          loader.addFont(rootBundle.load(asset));
        }
        // Without it the system's faces are tried, and the next terminal asks again.
        return loader.load().catchError((Object _) => _font = null);
      }();

/// For tests, which load the face before any of them: one that arrives during a test lays text
/// out again after the test's widgets are gone.
@visibleForTesting
void terminalFontIsLoaded() => _fontPreloaded = true;

/// What one open Run's terminal holds: the text, the modes and whether it may type. It is kept
/// while the Run is open, drawn or not.
class RunTerminalSession extends ChangeNotifier {
  RunTerminalSession({
    required Stream<List<int>> output,
    this.onInput,
    void Function(int columns, int rows)? onSize,
    int scrollback = 10000,
  }) {
    screen = TerminalScreen(
      onInput: (bytes) => onInput?.call(bytes),
      onSize: onSize,
      scrollback: scrollback,
      takesInput: false,
      // A Run is a program nobody at the keyboard started.
      programCopies: ProgramCopies.refused,
    )..begin();
    unawaited(_read(output));
  }

  final ValueChanged<List<int>>? onInput;
  late final TerminalScreen screen;

  /// How the output ended or broke, in the app's words; null while it goes on.
  String? get notice => _notice;
  String? _notice;
  bool _disposed = false;

  Future<void> _read(Stream<List<int>> output) async {
    try {
      // False: this screen was disposed of first.
      if (!await screen.addStream(output)) return;
      _say('Terminal stream ended.');
    } on Object {
      _say('Terminal stream disconnected.');
    }
  }

  void _say(String notice) {
    if (_disposed) return;
    screen.takesInput = false;
    _notice = notice;
    notifyListeners();
  }

  /// Whether the person holds the write lease. Without it, or with nothing to send to, what is
  /// typed goes nowhere.
  set writeLease(bool held) {
    if (_disposed) return;
    _held = held;
    screen.takesInput = held && onInput != null && _notice == null;
    _fit();
  }

  /// The size of the program's terminal, when somebody else may have set it; null when not known.
  set programSize(({int columns, int rows})? size) {
    if (_disposed) return;
    _programSize = size;
    _fit();
  }

  bool _held = false;
  ({int columns, int rows})? _programSize;

  /// Who holds the write lease sizes the program from their view; who looks on draws its size.
  void _fit() => screen.fixedSize = _held ? null : _programSize;

  /// Output was lost and the program goes on.
  void gap() => screen.gap();

  @override
  void dispose() {
    _disposed = true;
    screen.dispose();
    super.dispose();
  }
}

/// The session of [connection]'s Run, which types and sizes the program while the connection
/// holds the write lease.
RunTerminalSession openRunTerminal(
  RunConnection connection, {
  required int scrollback,
}) {
  final session = RunTerminalSession(
    output: connection.output,
    onInput: connection.sendInput,
    onSize: connection.sendResize,
    scrollback: scrollback,
  );
  connection
    ..onGap = session.gap
    ..addListener(() {
      session
        ..programSize = connection.programSize
        ..writeLease = connection.writeLeaseHeld;
    });
  return session;
}

/// The colours and font of a terminal under [tokens]: the theme's ground and text, its own
/// colours for red, green and yellow, and caney's set of its brightness for the rest.
TerminalLook terminalLook(OoTokens tokens) {
  final base = tokens.dark ? TerminalLook.dark : TerminalLook.light;
  final colors = [...base.colors];
  for (final (at, color) in [
    (1, tokens.danger),
    (2, tokens.success),
    (3, tokens.warning),
    (9, tokens.danger),
    (10, tokens.success),
    (11, tokens.warning),
  ]) {
    colors[at] = color;
  }
  return base.copyWith(
    fontFamily: terminalFontFamily,
    background: tokens.bg,
    foreground: tokens.text,
    cursor: tokens.accent,
    selection: Color.alphaBlend(
      tokens.accent.withValues(alpha: 0.3),
      tokens.bg,
    ),
    colors: colors,
  );
}

/// The view of [session], a `RunTerminalSession`.
Widget runTerminal(
  Object session, {
  required String label,
  required bool windowsHost,
  required double fontSize,
  required ValueChanged<double>? onFontSize,
  required bool Function(KeyEvent event) leaves,
}) => RunTerminal(
  session as RunTerminalSession,
  label: label,
  windowsHost: windowsHost,
  fontSize: fontSize,
  onFontSize: onFontSize,
  leaves: leaves,
);

/// Draws an open Run's terminal; it never starts or resumes a Run.
class RunTerminal extends StatefulWidget {
  const RunTerminal(
    this.session, {
    this.label,
    this.windowsHost = false,
    this.fontSize = 13,
    this.onFontSize,
    this.leaves,
    super.key,
  });

  final RunTerminalSession session;

  /// What a screen reader calls it: the Mission and the Run.
  final String? label;

  /// Whether the program runs under a Windows console; false when that is not known.
  final bool windowsHost;
  final double fontSize;
  final ValueChanged<double>? onFontSize;

  /// The app's own keys, which do not go to the program.
  final bool Function(KeyEvent event)? leaves;

  @override
  State<RunTerminal> createState() => _RunTerminalState();
}

class _RunTerminalState extends State<RunTerminal> {
  @override
  Widget build(BuildContext context) {
    widget.session.screen.windowsHost = widget.windowsHost;
    final theme = Theme.of(context);
    return Theme(
      data: theme.copyWith(
        extensions: [
          ...theme.extensions.values,
          terminalLook(OoTokens.of(context)),
        ],
      ),
      child: Stack(
        fit: StackFit.expand,
        children: [
          TerminalKeys(
            child: TerminalScreenView(
              widget.session.screen,
              label: widget.label,
              leaves: widget.leaves,
              fontSize: widget.fontSize,
              onFontSize: widget.onFontSize,
            ),
          ),
          ListenableBuilder(
            listenable: widget.session,
            builder: (context, _) => switch (widget.session.notice) {
              final notice? => Align(
                alignment: Alignment.topCenter,
                child: ColoredBox(
                  color: const Color(0xff48242b),
                  child: Padding(
                    padding: const EdgeInsets.symmetric(
                      horizontal: 12,
                      vertical: 8,
                    ),
                    child: DefaultTextStyle.merge(
                      style: const TextStyle(color: Color(0xffffffff)),
                      child: OoInline(notice),
                    ),
                  ),
                ),
              ),
              null => const SizedBox.shrink(),
            },
          ),
        ],
      ),
    );
  }
}
