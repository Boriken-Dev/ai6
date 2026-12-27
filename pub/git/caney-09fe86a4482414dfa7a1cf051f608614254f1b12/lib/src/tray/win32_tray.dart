import 'dart:async';
import 'dart:ffi';
import 'dart:ui' show Brightness;

import 'tray.dart';
import 'tray_system.dart';
import 'win32_tray_thread.dart';

typedef _Handle = Pointer<Void>;

// ICONINFO.
final class _IconInfo extends Struct {
  @Int32()
  external int isIcon;
  @Uint32()
  external int x;
  @Uint32()
  external int y;
  external _Handle mask;
  external _Handle colour;
}

final _user32 = DynamicLibrary.open('user32.dll');
final _kernel32 = DynamicLibrary.open('kernel32.dll');
final _gdi32 = DynamicLibrary.open('gdi32.dll');
final _advapi32 = DynamicLibrary.open('advapi32.dll');
final _shcore = DynamicLibrary.open('shcore.dll');

final _allocate = _kernel32
    .lookupFunction<
      _Handle Function(Uint32, UintPtr),
      _Handle Function(int, int)
    >('GlobalAlloc');
final _free = _kernel32
    .lookupFunction<_Handle Function(_Handle), _Handle Function(_Handle)>(
      'GlobalFree',
    );
final _createBitmap = _gdi32
    .lookupFunction<
      _Handle Function(Int32, Int32, Uint32, Uint32, Pointer<Uint8>),
      _Handle Function(int, int, int, int, Pointer<Uint8>)
    >('CreateBitmap');
final _deleteObject = _gdi32
    .lookupFunction<Int32 Function(_Handle), int Function(_Handle)>(
      'DeleteObject',
    );
final _createIcon = _user32
    .lookupFunction<
      _Handle Function(Pointer<_IconInfo>),
      _Handle Function(Pointer<_IconInfo>)
    >('CreateIconIndirect');
final _createMenu = _user32
    .lookupFunction<_Handle Function(), _Handle Function()>('CreatePopupMenu');
final _append = _user32
    .lookupFunction<
      Int32 Function(_Handle, Uint32, UintPtr, Pointer<Uint16>),
      int Function(_Handle, int, int, Pointer<Uint16>)
    >('AppendMenuW');
// The point is two 32-bit numbers in one register.
final _monitorAt = _user32
    .lookupFunction<
      _Handle Function(Int64, Uint32),
      _Handle Function(int, int)
    >('MonitorFromPoint');
final _dpiOf = _shcore
    .lookupFunction<
      Int32 Function(_Handle, Int32, Pointer<Uint32>, Pointer<Uint32>),
      int Function(_Handle, int, Pointer<Uint32>, Pointer<Uint32>)
    >('GetDpiForMonitor');
final _metricAt = _user32
    .lookupFunction<Int32 Function(Int32, Uint32), int Function(int, int)>(
      'GetSystemMetricsForDpi',
    );
final _parameters = _user32
    .lookupFunction<
      Int32 Function(Uint32, Uint32, Pointer<Uint32>, Uint32),
      int Function(int, int, Pointer<Uint32>, int)
    >('SystemParametersInfoW');
final _systemColour = _user32
    .lookupFunction<Uint32 Function(Int32), int Function(int)>('GetSysColor');
final _registryValue = _advapi32
    .lookupFunction<
      Int32 Function(
        IntPtr,
        Pointer<Uint16>,
        Pointer<Uint16>,
        Uint32,
        _Handle,
        Pointer<Uint32>,
        Pointer<Uint32>,
      ),
      int Function(
        int,
        Pointer<Uint16>,
        Pointer<Uint16>,
        int,
        _Handle,
        Pointer<Uint32>,
        Pointer<Uint32>,
      )
    >('RegGetValueW');

T _withFixed<T>(int bytes, T Function(_Handle memory) use) {
  final memory = _allocate(0x40, bytes);
  if (memory == nullptr) throw StateError('Out of memory.');
  try {
    return use(memory);
  } finally {
    _free(memory);
  }
}

T _withText<T>(String text, T Function(Pointer<Uint16> text) use) =>
    _withFixed((text.length + 1) * 2, (memory) {
      memory.cast<Uint16>().asTypedList(text.length).setAll(0, text.codeUnits);
      return use(memory.cast());
    });

/// How large the taskbar's icons are, on the first screen.
int trayIconSize() => _withFixed(8, (memory) {
  final dpi = memory.cast<Uint32>();
  // MONITOR_DEFAULTTOPRIMARY, MDT_EFFECTIVE_DPI.
  final read = _dpiOf(_monitorAt(0, 1), 0, dpi, dpi + 1) == 0;
  // SM_CXSMICON.
  final size = _metricAt(49, read && dpi.value > 0 ? dpi.value : 96);
  return size > 0 ? size : 16;
});

/// What the taskbar is like: dark, where nothing says otherwise.
Brightness trayBar() => _withFixed(24, (memory) {
  final words = memory.cast<Uint32>();
  // SPI_GETHIGHCONTRAST and HCF_HIGHCONTRASTON: such a theme colours the taskbar as its windows (COLOR_WINDOW).
  words[0] = 16;
  if (_parameters(0x42, 16, words, 0) != 0 && words[1] & 1 != 0) {
    final colour = _systemColour(5);
    final light =
        (colour & 0xFF) * 299 +
        (colour >> 8 & 0xFF) * 587 +
        (colour >> 16 & 0xFF) * 114;
    return light > 127000 ? Brightness.light : Brightness.dark;
  }
  words[0] = 0;
  words[1] = 4;
  // HKEY_CURRENT_USER, RRF_RT_REG_DWORD.
  _withText(
    r'Software\Microsoft\Windows\CurrentVersion\Themes\Personalize',
    (key) => _withText(
      'SystemUsesLightTheme',
      (name) => _registryValue(
        0x80000001.toSigned(32),
        key,
        name,
        0x10,
        nullptr,
        words,
        words + 1,
      ),
    ),
  );
  return words[0] == 1 ? Brightness.light : Brightness.dark;
});

/// An HICON of [picture], as an address; 0 when Windows makes none.
int makeTrayIcon(TrayPicture picture) {
  final (:size, :pixels) = picture;
  final bytes = size * size * 4;
  return _withFixed(bytes, (memory) {
    final to = memory.cast<Uint8>().asTypedList(bytes);
    for (var at = 0; at < bytes; at += 4) {
      to[at] = pixels[at + 2];
      to[at + 1] = pixels[at + 1];
      to[at + 2] = pixels[at];
      to[at + 3] = pixels[at + 3];
    }
    final colour = _createBitmap(size, size, 1, 32, memory.cast());
    memory.cast<Uint8>().asTypedList(bytes).fillRange(0, bytes, 0);
    final mask = _createBitmap(size, size, 1, 1, memory.cast());
    try {
      return _withFixed(sizeOf<_IconInfo>(), (memory) {
        final info = memory.cast<_IconInfo>();
        info.ref
          ..isIcon = 1
          ..mask = mask
          ..colour = colour;
        return _createIcon(info).address;
      });
    } finally {
      _deleteObject(colour);
      _deleteObject(mask);
    }
  });
}

/// An HMENU of [lines], as an address, and the number of the line behind each of its own.
(int, List<int>) makeTrayMenu(List<TrayLine> lines) {
  // Windows gives the answer in 16 bits in places: the numbers are the menu's own, from 1.
  final ids = <int>[];
  _Handle make(List<TrayLine> lines) {
    final menu = _createMenu();
    for (final line in lines) {
      if (line.divider) {
        _append(menu, 0x800, 0, nullptr);
        continue;
      }
      // MF_GRAYED, MF_CHECKED, MF_POPUP.
      final flags =
          (line.enabled ? 0 : 1) |
          (line.checked == true ? 8 : 0) |
          (line.children == null ? 0 : 0x10);
      final int target;
      if (line.children case final children?) {
        target = make(children).address;
      } else {
        ids.add(line.id);
        target = ids.length;
      }
      _withText(
        trayLabel(line.label),
        (text) => _append(menu, flags, target, text),
      );
    }
    return menu;
  }

  return (make(lines).address, ids);
}

/// [label] as a Windows menu shows it unchanged: `&` marks a key there, a tab begins a second column.
String trayLabel(String label) =>
    label.replaceAll(RegExp(r'[\t\r\n\x00]+'), ' ').replaceAll('&', '&&');

/// The taskbar of Windows.
final class Win32Tray implements TraySystem {
  Win32Tray({this.shell = realTrayShell});

  final TrayShell shell;
  late final TrayHost _host;
  late TrayLook _look;
  late final _painter = TrayPainter(_painted);
  TrayThread? _thread;
  bool _stopped = false;
  (int, String)? _waiting;
  (int, Brightness)? _bar;
  final _first = Completer<TrayState>();
  final _open = <int, List<int>>{};

  @override
  Future<TrayState> start(TrayHost host, TrayLook look) async {
    _host = host;
    _look = look;
    await _paint();
    if (_stopped) return TrayState.noTray;
    final thread = await startTrayThread(
      _heard,
      opens: host.opens,
      shell: shell,
    );
    if (thread == null) return TrayState.noTray;
    if (_stopped) {
      await thread.end();
      return TrayState.noTray;
    }
    _thread = thread;
    final painted = _waiting;
    // The painter failed, which is reported: the next look may do.
    if (painted == null) {
      _first.complete(TrayState.noTray);
      return TrayState.noTray;
    }
    _waiting = null;
    thread.look(painted.$1, painted.$2);
    return _first.future;
  }

  Future<void> _paint() {
    final (size, bar) = _bar = (trayIconSize(), trayBar());
    return _painter.paint(_look, [size], bar);
  }

  void _painted(TrayLook look, List<TrayPicture> pictures) {
    if (_stopped) return;
    final icon = makeTrayIcon(pictures.single);
    if (icon == 0) return;
    if (_thread case final thread?) {
      thread.look(icon, look.tooltip);
    } else {
      _waiting = (icon, look.tooltip);
    }
  }

  @override
  void update(TrayLook look) {
    _look = look;
    unawaited(_paint());
  }

  void _heard(TrayEvent event) {
    if (_stopped) return;
    switch (event) {
      case TrayThere(:final there):
        final state = there ? TrayState.shown : TrayState.noTray;
        _first.isCompleted ? _host.changed(state) : _first.complete(state);
      case TrayOpened():
        _host.opened();
      case TrayMenuWanted(:final serial):
        final lines = _host.menu();
        if (lines.isEmpty) {
          _thread?.menu(serial, 0);
        } else {
          final (menu, ids) = makeTrayMenu(lines);
          _open[serial] = ids;
          _thread?.menu(serial, menu);
        }
      case TrayMenuClosed(:final serial, :final line):
        final ids = _open.remove(serial);
        if (ids != null && line > 0 && line <= ids.length) {
          _host.chosen(ids[line - 1]);
        }
      case TrayBarChanged():
        if (_bar != (trayIconSize(), trayBar())) unawaited(_paint());
      case TraySessionEnds():
        final thread = _thread;
        unawaited(
          Future.sync(_host.sessionEnds).whenComplete(() => thread?.settled()),
        );
    }
  }

  @override
  Future<void> stop() async {
    _stopped = true;
    await _thread?.end();
  }

  @override
  void stopAtOnce() => _thread?.endAtOnce(shell: shell);
}
