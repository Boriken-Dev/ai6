import 'dart:async';

import 'package:clock/clock.dart';
import 'package:flutter/foundation.dart';
import 'package:flutter/widgets.dart';

import '../windows/app_end.dart';
import '../windows/app_life.dart';
import '../windows/main_window.dart' show quitApp;
import 'platform_stub.dart' if (dart.library.io) 'platform_io.dart' as platform;
import 'tray_system.dart';

/// Whether the person has the icon.
enum TrayState {
  shown,

  /// This desktop has no tray, such as GNOME without an extension, or none now.
  noTray,

  /// No such thing here: a page, a phone, `flutter test` without a `TestTray`.
  notHere,
}

/// How the icon looks now.
@immutable
class TrayLook {
  const TrayLook({required this.tooltip, required this.paint});

  /// What the icon says when it is pointed at, and to a screen reader: the app's name, and what it is doing. Not every Linux panel shows it.
  final String tooltip;

  /// Draws the icon in a square of the given size, in pixels; [bar] is what the bar behind it is like, light or dark. It is called again for each
  /// size the system wants, and as the bar changes.
  final void Function(Canvas canvas, Size size, Brightness bar) paint;
}

/// A line of the icon's menu.
@immutable
class TrayItem {
  const TrayItem(
    this.label, {
    this.onPressed,
    this.checked,
    this.enabled = true,
    this.children,
  }) : assert(
         label != '' || onPressed == null,
         'A line that does something needs a label.',
       );

  const TrayItem.divider()
    : label = '',
      onPressed = null,
      checked = null,
      enabled = false,
      children = null;

  final String label;

  /// Of a Quit line it is [quitApp] itself, so that it is known: every other line is off while the app does its last work. Without one, and without
  /// [children], the line says something and is drawn as off.
  final VoidCallback? onPressed;

  /// With a tick, or with the room for one; null for a line that has none.
  final bool? checked;

  final bool enabled;

  /// A menu beside this line; [onPressed] is not called then.
  final List<TrayItem>? children;

  bool get isDivider => label.isEmpty && children == null;
}

/// Stands in for the system in a test.
TraySystem? traySystemForTesting;

/// The app's icon in the tray. One at a time.
final class AppTray implements TrayHost {
  AppTray._(this._menu, this._onOpen);

  static AppTray? _there;

  /// Puts the icon there, and completes once it is known whether the person has it: [state] says so, and follows a tray that comes or goes.
  ///
  /// [menu] is asked each time the menu opens, so it is always of now. [onOpen] is a click on the icon, or Enter on it: it opens the app. With none
  /// a click opens the menu where the system does that by itself. Not every Linux panel tells a click, so the menu has a line that opens the app
  /// as well.
  static Future<AppTray> show({
    required TrayLook look,
    required List<TrayItem> Function() menu,
    VoidCallback? onOpen,
  }) async {
    if (_there != null) throw StateError('The app has its tray icon already.');
    final tray = AppTray._(menu, onOpen);
    final system = traySystemForTesting ?? platform.createTraySystem();
    // There is nothing to take away, and the next test has its own.
    if (system == null) {
      tray._state.value = TrayState.notHere;
      appLife.reachable.value = false;
      return tray;
    }
    _there = tray
      .._system = system
      .._look = look;
    appLife.leaving.add(tray._leave);
    appLife.stage.addListener(tray._ends);
    appEnd.add(tray._nothing, atOnce: system.stopAtOnce);
    TrayState first;
    try {
      first = await system.start(tray, look);
    } on Object catch (error, stack) {
      _report(error, stack, 'while putting an icon in the tray');
      first = TrayState.noTray;
    }
    if (tray._system != null && !tray._told) tray._tell(first);
    return tray;
  }

  /// How long a tray that went may take to come back before it is said to be gone: a panel that starts again.
  static const patience = Duration(seconds: 2);

  // A menu that was open as it changed is forgotten after this.
  static const _menuKept = Duration(minutes: 5);

  final List<TrayItem> Function() _menu;
  final VoidCallback? _onOpen;
  TraySystem? _system;
  TrayLook? _look;
  final _state = ValueNotifier(TrayState.noTray);
  final _menus = <_Menu>[];
  Timer? _going;
  bool _told = false;
  Future<void>? _removed;
  int _lastId = 0;

  ValueListenable<TrayState> get state => _state;

  /// Gives the icon another look, and has a menu that a panel keeps asked again. An open menu stays as it is, and does what it says.
  void update(TrayLook look) => _system?.update(_look = look);

  // A panel that keeps the menu asks for it again. An app may go on after all.
  void _ends() => update(_look!);

  static bool _acts(VoidCallback? action) =>
      !appLife.isEnding || identical(action, quitApp);

  /// Takes the icon away for good. A window that is hidden comes back, minimised.
  Future<void> remove() => _removed ??= _remove();

  Future<void> _remove() async {
    appLife.leaving.remove(_leave);
    final had = _system != null;
    await _leave();
    if (had) _tell(TrayState.noTray);
    if (_there == this) _there = null;
  }

  /// For `TestTray`: the next test begins with none.
  static void forgetForTesting() {
    final tray = _there;
    _there = null;
    if (tray != null) {
      appLife.leaving.remove(tray._leave);
      unawaited(tray._leave());
    }
    appLife.reachable.value = null;
  }

  // The icon alone: as the app ends no window is to come back.
  Future<void> _leave() async {
    final system = _system;
    _system = null;
    _going?.cancel();
    appLife.stage.removeListener(_ends);
    appEnd.remove(_nothing);
    if (system == null) return;
    await system.stop();
    _state.value = TrayState.noTray;
  }

  // The icon goes last, and only once the app is certain to end.
  Future<void> _nothing() async {}

  void _tell(TrayState state) {
    _told = true;
    _going?.cancel();
    _going = null;
    _state.value = state;
    if (_there == this) appLife.reachable.value = state == TrayState.shown;
  }

  @override
  bool get opens => _onOpen != null;

  @override
  void changed(TrayState state) {
    if (_system == null) return;
    if (state == TrayState.shown || _state.value != TrayState.shown) {
      return _tell(state);
    }
    _going ??= Timer(patience, () => _tell(state));
  }

  @override
  void opened({String? token}) => _pressed(_onOpen, token);

  @override
  List<TrayLine> menu() {
    List<TrayItem> items;
    try {
      items = _menu();
    } catch (error, stack) {
      _report(error, stack, 'while making the menu of the tray icon');
      items = const [];
    }
    final now = clock.now();
    _menus.removeWhere(
      (menu) =>
          menu != _menus.last && now.difference(menu.replacedAt!) > _menuKept,
    );
    final actions = <int, VoidCallback?>{};
    final before = _menus.lastOrNull;
    var id = _lastId;
    List<TrayLine> lines(List<TrayItem> items) => [
      for (final item in items)
        () {
          final own = ++id;
          final enabled =
              item.enabled &&
              !item.isDivider &&
              (item.children != null ||
                  item.onPressed != null && _acts(item.onPressed));
          actions[own] = enabled && item.children == null
              ? item.onPressed
              : null;
          return TrayLine(
            id: own,
            label: item.label,
            divider: item.isDivider,
            checked: item.checked,
            enabled: enabled,
            children: item.children == null ? null : lines(item.children!),
          );
        }(),
    ];
    // The same lines keep their numbers, and do what they do now.
    if (before != null) {
      id = before.first;
      final again = lines(items);
      if (listEquals(again, before.lines)) {
        before.actions = actions;
        return before.lines;
      }
      id = _lastId;
      actions.clear();
    }
    before?.replacedAt = now;
    final made = _Menu(_lastId, lines(items), actions);
    _lastId = id;
    _menus.add(made);
    return made.lines;
  }

  @override
  void chosen(int id, {String? token}) {
    for (final menu in _menus) {
      if (menu.actions.containsKey(id)) {
        final action = menu.actions[id];
        return _acts(action) ? _pressed(action, token) : null;
      }
    }
  }

  void _pressed(VoidCallback? action, String? token) {
    if (action == null) return;
    appLife.clicked(token);
    try {
      action();
    } catch (error, stack) {
      _report(error, stack, 'while answering a click on the tray icon');
    }
  }

  @override
  Future<void> sessionEnds() =>
      appLife.lastWork == null ? appLife.settle() : appLife.sessionEnds();
}

/// A menu as it was given to the system.
final class _Menu {
  _Menu(this.first, this.lines, this.actions);

  /// The number before its first line's.
  final int first;
  final List<TrayLine> lines;
  Map<int, VoidCallback?> actions;
  DateTime? replacedAt;
}

void _report(Object error, StackTrace stack, String doing) =>
    FlutterError.reportError(
      FlutterErrorDetails(
        exception: error,
        stack: stack,
        library: 'caney',
        context: ErrorDescription(doing),
      ),
    );
