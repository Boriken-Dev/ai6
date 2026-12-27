import 'package:flutter/foundation.dart';

import '../main.dart' show MissionBoard, RunSummary;
import 'run_connection.dart';

/// One open Run: its connection and its terminal, which hold the text printed so far.
class OpenRun {
  OpenRun(this.connection, this.terminal);

  final RunConnection connection;

  /// The deferred library's `RunTerminalSession`.
  final ChangeNotifier terminal;

  void _dispose() {
    terminal.dispose();
    connection.dispose();
  }
}

/// The Runs some view has open, each kept until the last view of it is closed. A view that moves
/// (a narrower window, the Run's own page) is made again before the one before it goes, and finds
/// what that one showed.
class OpenRuns {
  final _open = <Object, (OpenRun, int)>{};

  /// The Run behind [key], which [make] opens when no view holds it. Each call is paired with
  /// [close].
  OpenRun open(Object key, OpenRun Function() make) {
    final (run, views) = _open[key] ?? (make(), 0);
    _open[key] = (run, views + 1);
    return run;
  }

  void close(Object key) {
    final held = _open[key];
    if (held == null) return;
    final (run, views) = held;
    if (views > 1) {
      _open[key] = (run, views - 1);
    } else {
      _open.remove(key);
      run._dispose();
    }
  }

  @visibleForTesting
  int get length => _open.length;

  void dispose() {
    for (final (run, _) in _open.values) {
      run._dispose();
    }
    _open.clear();
  }
}

/// Whether [run]'s program is known to run under a Windows console. Under remote hands it runs on
/// the Station's host, else on the Theater; false while either is not known.
bool windowsHostOf(MissionBoard board, RunSummary run) {
  final brief = board.missionBriefs
      .where(
        (brief) =>
            brief.operationId == run.operationId &&
            brief.missionId == run.missionId,
      )
      .firstOrNull;
  if (brief == null) return false;
  final station = run.stationId ?? brief.stationId;
  final theaters = board.stationBoard.stations
      .where((each) => each.stationId == station)
      .firstOrNull
      ?.theaters;
  final theater = theaters
      ?.where(
        (each) => brief.mode == 'remote-hands'
            ? each.access == 'local'
            : each.id == brief.theaterId,
      )
      .firstOrNull;
  return theater?.capabilities?.os == 'windows';
}
