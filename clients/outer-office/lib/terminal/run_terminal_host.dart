import 'dart:async';

import 'package:material_ui/material_ui.dart';

import '../assistant/chat_layout.dart' show isChatChord;
import '../main.dart';
import '../shell/oo_freshness.dart' show shortRunId;
import '../theme/oo_code.dart';
import '../widgets/oo_inline.dart';
import 'open_runs.dart';
import 'run_connection.dart';
import 'run_terminal.dart' deferred as terminal;

/// Whether the terminal's library and font are here, so that a view made again takes its Run's
/// terminal in the frame it is made.
var _loaded = false;

/// Loads what draws a terminal; on the web, with the first one opened.
Future<void> loadRunTerminal() async {
  await terminal.loadLibrary();
  await loadCodeFont();
  _loaded = true;
}

/// A Run's live terminal under its write lease.
class LiveRunTerminal extends StatefulWidget {
  const LiveRunTerminal({required this.run, required this.board, super.key});

  final RunSummary run;
  final MissionBoard board;

  @override
  State<LiveRunTerminal> createState() => _LiveRunTerminalState();
}

class _LiveRunTerminalState extends State<LiveRunTerminal> {
  /// Under what the board holds this view's terminal: a window of the Run has one of its own.
  Object? _key;
  OpenRuns? _runs;
  OpenRun? _open;
  bool _loadFailed = false;

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    if (_key == null) _take();
  }

  @override
  void didUpdateWidget(LiveRunTerminal oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.run.runId != widget.run.runId ||
        oldWidget.board != widget.board) {
      _leave();
      _take();
    }
  }

  void _take() {
    _key = (View.of(context).viewId, widget.run.runId);
    if (_loaded) {
      _hold();
    } else {
      unawaited(_load());
    }
  }

  Future<void> _load() async {
    final key = _key;
    try {
      await loadRunTerminal();
    } on Object {
      if (mounted) setState(() => _loadFailed = true);
      return;
    }
    if (mounted && identical(key, _key) && _open == null) setState(_hold);
  }

  void _hold() {
    final board = widget.board;
    final run = widget.run;
    _runs = board.openRuns;
    var opened = false;
    final open = _runs!.open(_key!, () {
      opened = true;
      final connection = RunConnection(board: board, run: run);
      return OpenRun(
        connection,
        terminal.openRunTerminal(
          connection,
          scrollback: board.limits.terminal.scrollbackLines,
        ),
      );
    });
    _open = open;
    open.connection.addListener(_changed);
    if (opened) open.connection.start();
  }

  void _leave() {
    if (_open case final open?) {
      open.connection.removeListener(_changed);
      _runs!.close(_key!);
    }
    _open = null;
    _key = null;
    _loadFailed = false;
  }

  @override
  void dispose() {
    _leave();
    super.dispose();
  }

  void _changed() {
    if (mounted) setState(() {});
  }

  @override
  Widget build(BuildContext context) {
    final connection = _open?.connection;
    return Card(
      clipBehavior: Clip.antiAlias,
      child: connection == null
          ? Center(
              child: _loadFailed
                  ? Column(
                      mainAxisSize: MainAxisSize.min,
                      children: [
                        const Text('The terminal could not be loaded.'),
                        TextButton(
                          onPressed: () => setState(() {
                            _loadFailed = false;
                            unawaited(_load());
                          }),
                          child: const Text('Try again'),
                        ),
                      ],
                    )
                  : const CircularProgressIndicator(),
            )
          : Column(
              children: [
                Padding(
                  padding: const EdgeInsets.symmetric(
                    horizontal: 12,
                    vertical: 6,
                  ),
                  child: Wrap(
                    crossAxisAlignment: WrapCrossAlignment.center,
                    spacing: 8,
                    children: [
                      Text(connection.status),
                      TextButton.icon(
                        onPressed: connection.isConnected
                            ? () => connection.setWriteLease(
                                !connection.writeLeaseRequested,
                              )
                            : null,
                        icon: Icon(
                          connection.writeLeaseRequested
                              ? Icons.lock_open
                              : Icons.lock_outline,
                        ),
                        label: Text(
                          connection.writeLeaseRequested
                              ? 'Release input lease'
                              : 'Request input lease',
                        ),
                      ),
                    ],
                  ),
                ),
                const Divider(height: 1),
                Expanded(
                  child: connection.runtimeError == null
                      ? ListenableBuilder(
                          listenable: widget.board,
                          builder: (context, _) => _view(context),
                        )
                      : Center(
                          child: Padding(
                            padding: const EdgeInsets.all(24),
                            child: OoInline(connection.runtimeError!),
                          ),
                        ),
                ),
              ],
            ),
    );
  }

  Widget _view(BuildContext context) {
    final board = widget.board;
    final run = widget.run;
    return terminal.runTerminal(
      _open!.terminal,
      label:
          'Terminal of Mission ${board.handleOf(run.operationId, run.missionId)}, '
          'Run ${shortRunId(run.runId)}',
      windowsHost: windowsHostOf(board, run),
      fontSize: board.terminalFontSize,
      onFontSize: board.setTerminalFontSize,
      leaves: isChatChord,
    );
  }
}
