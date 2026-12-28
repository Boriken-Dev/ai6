import 'dart:async';
import 'dart:io' show Platform;

import 'package:dbus/dbus.dart';
import 'package:flutter/foundation.dart';

import '../presence/linux_person_calls.dart' show closeBus, openBus;
import 'tray.dart';
import 'tray_system.dart';

const _watcher = 'org.kde.StatusNotifierWatcher';
const _watcherPath = '/StatusNotifierWatcher';
const _itemInterface = 'org.kde.StatusNotifierItem';
const _itemPath = '/StatusNotifierItem';
const _menuInterface = 'com.canonical.dbusmenu';
const _menuPath = '/MenuBar';
const _portal = 'org.freedesktop.portal.Desktop';
const _portalPath = '/org/freedesktop/portal/desktop';
const _settings = 'org.freedesktop.portal.Settings';
const _appearance = 'org.freedesktop.appearance';

const _callPatience = Duration(seconds: 3);

/// The panel of a Linux desktop: a StatusNotifierItem and its menu (`com.canonical.dbusmenu`) on the session bus, which the panel draws.
/// There is one where something serves `org.kde.StatusNotifierWatcher` and says that a panel listens.
final class LinuxTray implements TraySystem {
  LinuxTray({
    Future<DBusClient> Function()? connect,
    this.patience = const Duration(seconds: 5),
    this.pause = _pause,
  }) : _connect = connect ?? (() => openBus(system: false));

  /// The sizes a panel picks from, in pixels.
  static const sizes = [16, 22, 24, 32, 44, 48, 64];

  final Future<DBusClient> Function() _connect;

  /// How long a panel that is not there yet is waited for, as the person signs in.
  final Duration patience;

  /// Before the next look at bus and panel: while the icon is there, and after so many tries that failed.
  final Duration Function(int failures) pause;

  late final TrayHost host;
  late TrayLook _look;
  late final _painter = TrayPainter(_painted);
  // All of one connection: another one has its own.
  DBusClient? _client;
  late _Item _item;
  late _Menu _menu;
  List<StreamSubscription<Object?>> _subscriptions = const [];
  // The watcher the icon was told to, by its own name on the bus, and whether it has answered.
  String? _joined;
  bool _answered = false;
  Future<void>? _joining;

  // Counted up with every panel: the answer of one before says nothing of this one.
  int _turn = 0;
  final _first = Completer<TrayState>();
  TrayState? _told;
  Brightness _bar = Brightness.dark;
  List<TrayPicture> _pictures = const [];
  String _tooltip = '';
  String? _token;
  Completer<void> _woken = Completer();
  bool _stopped = false;

  static Duration _pause(int failures) => switch (failures) {
    0 => const Duration(seconds: 10),
    > 6 => const Duration(minutes: 1),
    _ => Duration(milliseconds: 500 << failures),
  };

  @override
  Future<TrayState> start(TrayHost host, TrayLook look) async {
    this.host = host;
    _look = look;
    await _paint();
    unawaited(_live());
    return _first.future.timeout(
      patience,
      onTimeout: () {
        if (!_first.isCompleted) _first.complete(_told = TrayState.noTray);
        return _first.future;
      },
    );
  }

  // One way for all of it: whatever may have changed is looked at anew, by itself after a while and at once where something says so. Nothing
  // tells of a connection that ended.
  Future<void> _live() async {
    var failures = 0;
    while (!_stopped) {
      _woken = Completer();
      var there = false;
      try {
        there = await _isThere();
      } on Object {
        // Of a bus that does not answer nothing is known, and the icon went with the connection.
        unawaited(_drop());
      }
      if (_stopped) break;
      _tell(there ? TrayState.shown : TrayState.noTray);
      failures = there ? 0 : failures + 1;
      await _woken.future.timeout(pause(failures), onTimeout: () {});
    }
  }

  void _wake() {
    if (!_woken.isCompleted) _woken.complete();
  }

  /// Whether a panel has the icon now, once all is done for that. Throws where the bus is not to be reached.
  Future<bool> _isThere() async {
    if (_pictures.isEmpty) return false;
    final client = _client ?? await _open();
    if (client == null) return false;
    final owner = await client.getNameOwner(_watcher).timeout(_callPatience);
    if (owner != _joined) {
      _forget();
      _joined = owner;
    }
    if (owner == null) return false;
    if (!_answered) {
      // A slow one is not told a second time: its answer is waited for on.
      final joining = _joining ??= _join(client, owner);
      try {
        await joining.timeout(_callPatience);
      } on TimeoutException {
        return false;
      }
    }
    return _answered && await _listens(client);
  }

  Future<DBusClient?> _open() async {
    final client = await _connect();
    if (_stopped) {
      unawaited(closeBus(client));
      return null;
    }
    _client = client;
    _item = _Item(this);
    _menu = _Menu(this);
    void ignored(Object _, StackTrace _) {}
    await client.registerObject(_item);
    await client.registerObject(_menu);
    if (_client != client) return null;
    _subscriptions = [
      client.nameOwnerChanged.where((event) => event.name == _watcher).listen((
        _,
      ) {
        // The same connection may let the name go and take it again, and knows no icon then.
        _forget();
        _wake();
      }, onError: ignored),
      for (final name in const [
        'StatusNotifierHostRegistered',
        'StatusNotifierHostUnregistered',
      ])
        // Of whoever sends it: it only has the tray look anew.
        DBusSignalStream(
          client,
          interface: _watcher,
          name: name,
          path: DBusObjectPath(_watcherPath),
        ).listen((_) => _wake(), onError: ignored),
      DBusSignalStream(
        client,
        sender: _portal,
        interface: _settings,
        name: 'SettingChanged',
        path: DBusObjectPath(_portalPath),
      ).listen((signal) {
        if (signal.values case [
          DBusString(value: _appearance),
          DBusString(value: 'color-scheme'),
          final value,
        ]) {
          _barIs(value);
        }
      }, onError: ignored),
    ];
    // The bus has the rules once it answers this.
    await client.ping().timeout(_callPatience);
    unawaited(_readBar(client));
    return client;
  }

  /// Gives the connection up, and the icon with it.
  Future<void> _drop() async {
    final client = _client;
    _client = null;
    _forget();
    for (final subscription in _subscriptions) {
      unawaited(subscription.cancel().catchError((Object _) {}));
    }
    _subscriptions = const [];
    if (client != null) await closeBus(client);
  }

  void _forget() {
    _joined = null;
    _joining = null;
    _answered = false;
    _turn++;
  }

  // Every new watcher has to be told of the icon.
  Future<void> _join(DBusClient client, String owner) async {
    final turn = _turn;
    var taken = false;
    try {
      await client.callMethod(
        destination: owner,
        path: DBusObjectPath(_watcherPath),
        interface: _watcher,
        name: 'RegisterStatusNotifierItem',
        values: [DBusString(client.uniqueName)],
        replySignature: DBusSignature(''),
        noAutoStart: true,
      );
      taken = true;
    } on Object {
      // Refused, or gone.
    }
    if (turn != _turn) return;
    _answered = taken;
    _joining = null;
    if (taken) _wake();
  }

  /// Whether the watcher has a panel that draws the icons.
  Future<bool> _listens(DBusClient client) async {
    try {
      final answer =
          await DBusRemoteObject(
                client,
                name: _watcher,
                path: DBusObjectPath(_watcherPath),
              )
              .getProperty(
                _watcher,
                'IsStatusNotifierHostRegistered',
                signature: DBusSignature('b'),
              )
              .timeout(_callPatience);
      return answer.asBoolean();
    } on DBusServiceUnknownException {
      return false;
    } on TimeoutException {
      return false;
    } on DBusClosedException {
      rethrow;
    } on Object {
      // One that cannot say is taken for a panel.
      return true;
    }
  }

  void _tell(TrayState state) {
    if (_stopped) return;
    if (!_first.isCompleted) {
      // With no bus or no picture nothing is worth the wait.
      if (state == TrayState.shown || _client == null) {
        _first.complete(_told = state);
      }
    } else if (_told != state) {
      host.changed(_told = state);
    }
  }

  Future<void> _readBar(DBusClient client) async {
    try {
      final answer = await client
          .callMethod(
            destination: _portal,
            path: DBusObjectPath(_portalPath),
            interface: _settings,
            name: 'Read',
            values: const [DBusString(_appearance), DBusString('color-scheme')],
          )
          .timeout(_callPatience);
      _barIs(answer.values.first);
    } on Object {
      // No portal, or one that does not know: a dark panel is the usual one.
    }
  }

  // 2: light is preferred. GNOME says it of nobody's desktop by itself, and its bar is dark then too.
  void _barIs(DBusValue value) {
    var inner = value;
    while (inner is DBusVariant) {
      inner = inner.value;
    }
    final bar = inner is DBusUint32 && inner.value == 2
        ? Brightness.light
        : Brightness.dark;
    if (bar == _bar || _stopped) return;
    _bar = bar;
    unawaited(_paint());
  }

  Future<void> _paint() => _painter.paint(_look, sizes, _bar);

  void _painted(TrayLook look, List<TrayPicture> pictures) {
    if (_stopped) return;
    final first = _pictures.isEmpty;
    _pictures = [
      for (final (:size, :pixels) in pictures)
        (size: size, pixels: argbPixels(pixels)),
    ];
    final renamed = _tooltip != look.tooltip;
    _tooltip = look.tooltip;
    if (_client == null) return first ? _wake() : null;
    _signal(_item, _itemInterface, 'NewIcon');
    if (renamed) {
      _signal(_item, _itemInterface, 'NewToolTip');
      _signal(_item, _itemInterface, 'NewTitle');
    }
  }

  void _signal(
    DBusObject object,
    String interface,
    String name, [
    List<DBusValue> values = const [],
  ]) {
    if (_stopped || object.client == null) return;
    unawaited(
      object
          .emitSignal(interface, name, values)
          .catchError((Object _) => _wake()),
    );
  }

  @override
  void update(TrayLook look) {
    _look = look;
    unawaited(_paint());
    if (_client != null && _menu.given && _menu.refresh()) _menuChanged();
  }

  void _menuChanged() => _signal(_menu, _menuInterface, 'LayoutUpdated', [
    DBusUint32(_menu.revision),
    const DBusInt32(0),
  ]);

  // Wayland's token comes in a call of its own before the click it is for.
  String? _taken() {
    final token = _token;
    _token = null;
    return token;
  }

  // Once the panel has its answer: what the app does then may take a while.
  void _opened() {
    final token = _taken();
    Timer.run(() => host.opened(token: token));
  }

  void _chosen(int id) {
    final token = _taken();
    Timer.run(() => host.chosen(id, token: token));
  }

  @override
  Future<void> stop() async {
    _stopped = true;
    _wake();
    // The icon goes with its connection.
    await _drop();
  }

  @override
  void stopAtOnce() {}
}

/// [rgba] as a StatusNotifierItem has its pictures: opacity, red, green and blue.
Uint8List argbPixels(Uint8List rgba) {
  final to = Uint8List(rgba.length);
  for (var at = 0; at + 3 < rgba.length; at += 4) {
    to[at] = rgba[at + 3];
    to[at + 1] = rgba[at];
    to[at + 2] = rgba[at + 1];
    to[at + 3] = rgba[at + 2];
  }
  return to;
}

DBusMethodResponse _done([List<DBusValue> values = const []]) =>
    DBusMethodSuccessResponse(values);

final class _Item extends DBusObject {
  _Item(this._tray) : super(DBusObjectPath(_itemPath));

  final LinuxTray _tray;

  Map<String, DBusValue> get _properties {
    final pictures = DBusArray(DBusSignature('(iiay)'), [
      for (final (:size, :pixels) in _tray._pictures)
        DBusStruct([DBusInt32(size), DBusInt32(size), DBusArray.byte(pixels)]),
    ]);
    final none = DBusArray(DBusSignature('(iiay)'));
    final program = Platform.resolvedExecutable.split(RegExp(r'[/\\]')).last;
    return {
      'Category': const DBusString('ApplicationStatus'),
      'Id': DBusString(program),
      'Title': DBusString(_tray._tooltip),
      'Status': const DBusString('Active'),
      'WindowId': const DBusInt32(0),
      'IconName': const DBusString(''),
      'IconThemePath': const DBusString(''),
      'IconPixmap': pictures,
      'OverlayIconName': const DBusString(''),
      'OverlayIconPixmap': none,
      'AttentionIconName': const DBusString(''),
      'AttentionIconPixmap': none,
      'AttentionMovieName': const DBusString(''),
      'ToolTip': DBusStruct([
        const DBusString(''),
        none,
        DBusString(_tray._tooltip),
        const DBusString(''),
      ]),
      'ItemIsMenu': DBusBoolean(!_tray.host.opens),
      'Menu': DBusObjectPath(_menuPath),
    };
  }

  @override
  Future<DBusMethodResponse> handleMethodCall(DBusMethodCall call) async {
    if (call.interface != _itemInterface) {
      return DBusMethodErrorResponse.unknownInterface();
    }
    switch (call.name) {
      // Refused, a panel opens the menu instead.
      case 'Activate' || 'SecondaryActivate' when _tray.host.opens:
        _tray._opened();
      case 'ProvideXdgActivationToken':
        if (call.values case [DBusString(:final value)]) _tray._token = value;
      case 'ContextMenu' || 'Scroll':
        break;
      default:
        return DBusMethodErrorResponse.unknownMethod();
    }
    return _done();
  }

  @override
  Future<DBusMethodResponse> getProperty(String interface, String name) async {
    final value = interface == _itemInterface ? _properties[name] : null;
    return value == null
        ? DBusMethodErrorResponse.unknownProperty()
        : DBusGetPropertyResponse(value);
  }

  @override
  Future<DBusMethodResponse> getAllProperties(String interface) async =>
      DBusGetAllPropertiesResponse(
        interface == _itemInterface ? _properties : const {},
      );
}

final class _Menu extends DBusObject {
  _Menu(this._tray) : super(DBusObjectPath(_menuPath));

  final LinuxTray _tray;
  List<TrayLine> _lines = const [];

  /// Whether a panel has had the menu, and may keep it.
  bool given = false;
  int revision = 1;

  /// Asks the app for the menu of now; true when it is another one.
  bool refresh() {
    final lines = _tray.host.menu();
    if (listEquals(lines, _lines)) return false;
    _lines = lines;
    revision++;
    return true;
  }

  // The one that opens, as some panels tell it: with no question before.
  bool _about(int id) {
    if (id != 0) return false;
    final changed = refresh() || !given;
    if (changed) _tray._menuChanged();
    return changed;
  }

  TrayLine? _find(int id, [List<TrayLine>? among]) {
    for (final line in among ?? _lines) {
      if (line.id == id) return line;
      final children = line.children;
      if (children != null) {
        if (_find(id, children) case final found?) return found;
      }
    }
    return null;
  }

  static Iterable<int> _menuIds(List<TrayLine> lines) sync* {
    for (final line in lines) {
      yield line.id;
      yield* _menuIds(line.children ?? const []);
    }
  }

  static Map<String, DBusValue> _describe(TrayLine? line, Set<String> wanted) {
    final all = <String, DBusValue>{
      if (line == null || line.children != null)
        'children-display': const DBusString('submenu'),
      if (line != null)
        if (line.divider)
          'type': const DBusString('separator')
        else ...{
          'label': DBusString(menuLabel(line.label)),
          if (!line.enabled) 'enabled': const DBusBoolean(false),
          if (line.checked case final checked?) ...{
            'toggle-type': const DBusString('checkmark'),
            'toggle-state': DBusInt32(checked ? 1 : 0),
          },
        },
    };
    if (wanted.isNotEmpty) all.removeWhere((name, _) => !wanted.contains(name));
    return all;
  }

  DBusStruct _layout(TrayLine? line, int depth, Set<String> wanted) =>
      DBusStruct([
        DBusInt32(line?.id ?? 0),
        DBusDict.stringVariant(_describe(line, wanted)),
        DBusArray.variant([
          if (depth != 0)
            for (final child
                in line == null ? _lines : line.children ?? const <TrayLine>[])
              _layout(child, depth - 1, wanted),
        ]),
      ]);

  static Set<String> _names(DBusValue value) => {
    for (final name in value.asStringArray()) name,
  };

  void _event(DBusValue id, DBusValue kind) {
    switch (kind.asString()) {
      case 'clicked':
        _tray._chosen(id.asInt32());
      case 'opened':
        _about(id.asInt32());
    }
  }

  @override
  Future<DBusMethodResponse> handleMethodCall(DBusMethodCall call) async {
    if (call.interface != _menuInterface) {
      return DBusMethodErrorResponse.unknownInterface();
    }
    final values = call.values;
    switch ((call.name, call.signature.value)) {
      case ('GetLayout', 'iias'):
        final id = values[0].asInt32();
        if (id == 0) refresh();
        given = true;
        final line = id == 0 ? null : _find(id);
        if (id != 0 && line == null) {
          return DBusMethodErrorResponse.invalidArgs();
        }
        return _done([
          DBusUint32(revision),
          _layout(line, values[1].asInt32(), _names(values[2])),
        ]);
      case ('GetGroupProperties', 'aias'):
        final ids = [for (final id in values[0].asArray()) id.asInt32()];
        final wanted = _names(values[1]);
        return _done([
          DBusArray(DBusSignature('(ia{sv})'), [
            // None is all of them.
            for (final id in ids.isEmpty ? _menuIds(_lines) : ids)
              if (id == 0 || _find(id) != null)
                DBusStruct([
                  DBusInt32(id),
                  DBusDict.stringVariant(
                    _describe(id == 0 ? null : _find(id), wanted),
                  ),
                ]),
          ]),
        ]);
      case ('GetProperty', 'is'):
        final id = values[0].asInt32();
        final line = _find(id);
        final value = id != 0 && line == null
            ? null
            : _describe(line, const {})[values[1].asString()];
        return value == null
            ? DBusMethodErrorResponse.invalidArgs()
            : _done([DBusVariant(value)]);
      case ('Event', 'isvu'):
        _event(values[0], values[1]);
        return _done();
      case ('EventGroup', 'a(isvu)'):
        for (final event in values[0].asArray()) {
          final parts = event.asStruct();
          _event(parts[0], parts[1]);
        }
        return _done([DBusArray.int32(const [])]);
      case ('AboutToShow', 'i'):
        return _done([DBusBoolean(_about(values[0].asInt32()))]);
      case ('AboutToShowGroup', 'ai'):
        return _done([
          DBusArray.int32([
            for (final id in values[0].asArray())
              if (_about(id.asInt32())) id.asInt32(),
          ]),
          DBusArray.int32(const []),
        ]);
      default:
        return DBusMethodErrorResponse.unknownMethod();
    }
  }

  static final _properties = <String, DBusValue>{
    'Version': const DBusUint32(3),
    'TextDirection': const DBusString('ltr'),
    'Status': const DBusString('normal'),
    'IconThemePath': DBusArray.string(const []),
  };

  @override
  Future<DBusMethodResponse> getProperty(String interface, String name) async {
    final value = interface == _menuInterface ? _properties[name] : null;
    return value == null
        ? DBusMethodErrorResponse.unknownProperty()
        : DBusGetPropertyResponse(value);
  }

  @override
  Future<DBusMethodResponse> getAllProperties(String interface) async =>
      DBusGetAllPropertiesResponse(
        interface == _menuInterface ? _properties : const {},
      );
}

/// [label] as a panel shows it unchanged: `_` marks a key there.
String menuLabel(String label) =>
    label.replaceAll(RegExp(r'[\t\r\n\x00]+'), ' ').replaceAll('_', '__');
