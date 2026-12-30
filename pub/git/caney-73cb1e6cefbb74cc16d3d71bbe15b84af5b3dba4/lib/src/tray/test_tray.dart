import 'tray.dart';
import 'tray_system.dart';

/// Stands in for the system's tray in a widget test, from when it is made until [dispose]; one at a time. Make it before the app calls
/// `AppTray.show`. Without it `flutter test` has no tray, and nothing is ever put in the tray of whoever runs the test.
final class TestTray {
  /// With [state] the desktop has a tray, or none.
  TestTray({this._state = TrayState.shown}) {
    if (traySystemForTesting != null) {
      throw StateError('A TestTray is in place already.');
    }
    traySystemForTesting = _TestSystem(this);
  }

  TrayState _state;
  TrayHost? _host;
  TrayLook? _look;

  /// Whether the app has its icon there.
  bool get there => _host != null;

  /// How the icon looks now; null when it is not there. It is not painted.
  TrayLook? get look => _look;

  /// The tray comes or goes. One that goes is told to the app after `AppTray.patience`.
  set state(TrayState state) {
    _state = state;
    _host?.changed(state);
  }

  TrayHost get _icon =>
      _host ?? (throw StateError('The app has no icon in the tray.'));

  /// The person clicks the icon.
  void click() => _icon.opened();

  /// The person opens the menu, which stays open for as long as the test likes.
  TestTrayMenu openMenu() {
    final host = _icon;
    return TestTrayMenu._(host, host.menu());
  }

  /// The person signs out, or the computer goes off.
  Future<void> endSession() => _icon.sessionEnds();

  /// The app's icon goes with it, so that the next test may show its own.
  void dispose() {
    traySystemForTesting = null;
    AppTray.forgetForTesting();
  }
}

/// A menu as it was opened.
final class TestTrayMenu {
  TestTrayMenu._(this._host, this._lines);

  final TrayHost _host;
  final List<TrayLine> _lines;

  /// Every line's label; `-` for a divider, `[x] ` or `[ ] ` before one that can be ticked, `(...)` around one that is off. The lines of a menu
  /// beside another are behind its label and ` > `.
  List<String> get lines => [
    for (final (path, line) in _walk(_lines, ''))
      if (line.divider)
        '-'
      else if (line.enabled)
        '${_tick(line)}$path'
      else
        '(${_tick(line)}$path)',
  ];

  static String _tick(TrayLine line) => switch (line.checked) {
    null => '',
    true => '[x] ',
    false => '[ ] ',
  };

  static Iterable<(String, TrayLine)> _walk(
    List<TrayLine> lines,
    String before,
  ) sync* {
    for (final line in lines) {
      yield ('$before${line.label}', line);
      yield* _walk(line.children ?? const [], '$before${line.label} > ');
    }
  }

  /// The person clicks the line [label] (`More > About` in a menu beside another).
  void choose(String label) {
    for (final (path, line) in _walk(_lines, '')) {
      if (path != label || line.divider) continue;
      if (!line.enabled) throw StateError('"$label" is off.');
      return _host.chosen(line.id);
    }
    throw StateError('No line "$label" in $lines.');
  }
}

final class _TestSystem implements TraySystem {
  _TestSystem(this._test);

  final TestTray _test;

  @override
  Future<TrayState> start(TrayHost host, TrayLook look) async {
    _test
      .._host = host
      .._look = look;
    return _test._state;
  }

  @override
  void update(TrayLook look) => _test._look = look;

  @override
  Future<void> stop() async => stopAtOnce();

  @override
  void stopAtOnce() => _test
    .._host = null
    .._look = null;
}
