import 'dart:convert';

import 'package:material_ui/material_ui.dart';

import 'panel_told.dart';

/// Where a layout is kept between runs: one text.
///
/// The app says where: a file, the browser's storage, a database. `read` answers null when nothing
/// was kept. Either may throw; the layout tells the app through [ShellLayout.onError].
abstract interface class LayoutStore {
  Future<String?> read();
  Future<void> write(String text);
}

/// A [LayoutStore] that can be read at once: a [ShellLayout] made with one is as it was kept from the
/// first frame, with no [ShellLayout.load] to wait for. The browser's storage is one
/// (`browserLayoutStore` in `package:caney/web.dart`), a small file another.
abstract interface class SyncLayoutStore implements LayoutStore {
  String? readNow();
}

/// A [LayoutStore] that keeps its text only while the app runs.
final class MemoryLayoutStore implements LayoutStore {
  /// What was written last.
  String? kept;

  @override
  Future<String?> read() async => kept;

  @override
  Future<void> write(String text) async => kept = text;
}

/// A panel beside or below the main view.
enum PanelSlot { right, bottom }

/// How a panel is shown.
enum PanelPlacement {
  /// Not shown.
  hidden,

  /// Beside or below the main view, with a divider.
  side,

  /// Over the main view, in a sheet.
  sheet,

  /// Over the whole window.
  fullScreen,

  /// In a window of its own.
  window,
}

/// What the shell remembers between runs: the section shown; for each section the width of its
/// side pane, whether that is collapsed, the item chosen in it and how far it scrolled; and for
/// each panel whether it is open, its size and the placement the person pinned.
///
/// Changes are written to the [LayoutStore] as one JSON text, whose form is the package's own.
/// A change made by a choice is written at once; one made while dragging (`keep` false) is held
/// and goes with the next write, so a drag is written once, at its end. Writes run one at a time
/// and the last one holds the latest state. A text that is not a layout is ignored, value by
/// value.
///
/// Call [load] before use; the first write reads the text itself if nobody did, so that it never
/// replaces what was kept. Sections may not be known then (a server's list arrives after the first
/// frame): [section] is the remembered one until [knowSections] gives the list, and the first of
/// an incomplete list shows without replacing what is remembered.
class ShellLayout extends ChangeNotifier {
  ShellLayout({this._store, this.onError}) {
    final store = _store;
    if (store is! SyncLayoutStore) return;
    try {
      if (_decode(store.readNow()) case final kept?) _apply(kept);
      _loading = Future.value();
    } on Object catch (error, stack) {
      onError?.call(error, stack);
    }
  }

  final LayoutStore? _store;

  /// Told of a store that failed to read or write, with the error. The layout never throws it.
  final void Function(Object error, StackTrace stack)? onError;

  String? _section;
  List<String> _known = const [];
  final _sections = <String, _Side>{};
  final _panels = <PanelSlot, _Panel>{};
  final _panes = <String, double>{};
  final _panesSet = <String>{};

  bool _dirty = false, _disposed = false;

  // What the person chose before the text was read: the text does not replace it.
  bool _sectionSet = false, _railSet = false, _reset = false;

  // Whether the list of sections is whole, and whether the text is still being read: until it is, a list decides nothing.
  bool _complete = false, _reading = false;
  Future<void>? _loading, _running;

  // The text was there and could not be read: it is asked for again before anything is written over it.
  bool _unread = false;

  /// The section to show: the remembered one while it is in the list the app gave (or no list was
  /// given), else the first of the list, else null.
  String? get section {
    if (_known.isEmpty || (_section != null && _known.contains(_section))) {
      return _section;
    }
    return _known.first;
  }

  /// Chooses [id], and writes it.
  void select(String id) {
    _sectionSet = true;
    if (_section == id) return;
    _section = id;
    _touch(save: true);
  }

  /// Tells the layout which sections the app has, in order. While [complete] is false more may
  /// come, and a remembered section that is not listed yet is kept. When it is true the list
  /// decides: a remembered section that is not in it is replaced by the first one, once the text
  /// has been read if [load] is still reading it.
  void knowSections(List<String> ids, {bool complete = false}) {
    final before = section;
    _known = List.unmodifiable(ids);
    _complete = complete;
    if (_settleSection()) {
      _touch(save: true);
    } else if (before != section) {
      _tell();
    }
  }

  /// Gives a section that a whole list does not have its first one; false when there is nothing to change.
  bool _settleSection() {
    if (_reading || !_complete || _known.isEmpty || _known.contains(_section)) {
      return false;
    }
    _section = _known.first;
    return true;
  }

  _Side? _side(String id) => _sections[id];
  _Side _sideFor(String id) => _sections.putIfAbsent(id, _Side.new);

  /// The width the person gave [id]'s side pane, or null before they did.
  double? sideWidth(String id) => _side(id)?.width;

  /// Sets or, with null, clears the width of [id]'s side pane; [keep] writes it, as at the end of
  /// a drag. Anything that is not a size is ignored.
  void setSideWidth(String id, double? width, {bool keep = false}) {
    if (width != null && !_isSize(width)) return;
    final side = _sideFor(id)..set.add('width');
    if (side.width != width) {
      side.width = width;
      _touch(save: keep || width == null);
    } else if (keep) {
      _save();
    }
  }

  /// Whether [id]'s side pane is collapsed.
  bool sideCollapsed(String id) => _side(id)?.collapsed ?? false;

  void setSideCollapsed(String id, bool collapsed) {
    final side = _sideFor(id)..set.add('collapsed');
    if (side.collapsed == collapsed) return;
    side.collapsed = collapsed;
    _touch(save: true);
  }

  void toggleSide(String id) => setSideCollapsed(id, !sideCollapsed(id));

  /// The item chosen in [id]'s side pane.
  String? item(String id) => _side(id)?.item;

  void setItem(String id, String? item) {
    final side = _sideFor(id)..set.add('item');
    if (side.item == item) return;
    side.item = item;
    _touch(save: true);
  }

  /// How far [id]'s side pane is scrolled, 0 before it was.
  double scroll(String id) => _side(id)?.scroll ?? 0;

  /// Records the scroll of [id]'s side pane. It is not written until the next write, or [flush],
  /// or [keep]; it never notifies.
  void setScroll(String id, double offset, {bool keep = false}) {
    if (!_isSize(offset)) return;
    final side = _sideFor(id)..set.add('scroll');
    if (side.scroll != offset) {
      side.scroll = offset;
      _dirty = true;
    }
    if (keep) _save();
  }

  /// The size the person gave the pane [id] of the app's own (a `ListDetail`'s), or null before they did.
  double? paneSize(String id) => _panes[id];

  /// Sets or, with null, clears the size of the pane [id], as [setSideWidth] does a side pane's.
  void setPaneSize(String id, double? size, {bool keep = false}) {
    if (size != null && !_isSize(size)) return;
    _panesSet.add(id);
    if (_panes[id] != size) {
      size == null ? _panes.remove(id) : _panes[id] = size;
      _touch(save: keep || size == null);
    } else if (keep) {
      _save();
    }
  }

  bool? _railLabelled;

  /// Whether the person chose the rail with its labels (true) or the narrow one (false); null: the
  /// window's width decides.
  bool? get railLabelled => _railLabelled;

  void setRailLabelled(bool? labelled) {
    _railSet = true;
    if (_railLabelled == labelled) return;
    _railLabelled = labelled;
    _touch(save: true);
  }

  _Panel? _panel(PanelSlot slot) => _panels[slot];
  _Panel _panelFor(PanelSlot slot) => _panels.putIfAbsent(slot, _Panel.new);

  /// Whether the panel is open. One that is remembered as open and that a `ShellFrame` keeps from covering a narrow
  /// window is not, until it is opened there or there is room for it.
  bool panelOpen(PanelSlot slot) => switch (_panel(slot)) {
    final panel? => panel.open && !panel.held,
    null => false,
  };

  void setPanelOpen(PanelSlot slot, bool open) {
    if (!open) tellPanel(this, slot);
    final panel = _panelFor(slot)..set.add('open');
    final wasHeld = panel.held;
    panel.held = panel.fresh = false;
    if (panel.open != open) {
      panel.open = open;
      _touch(save: true);
    } else if (wasHeld) {
      _tell();
    }
  }

  void togglePanel(PanelSlot slot) => setPanelOpen(slot, !panelOpen(slot));

  /// The size the person gave the panel, or null before they did.
  double? panelSize(PanelSlot slot) => _panel(slot)?.size;

  /// Sets or, with null, clears a panel's size, as [setSideWidth] does a side pane's.
  void setPanelSize(PanelSlot slot, double? size, {bool keep = false}) {
    if (size != null && !_isSize(size)) return;
    final panel = _panelFor(slot)..set.add('size');
    if (panel.size != size) {
      panel.size = size;
      _touch(save: keep || size == null);
    } else if (keep) {
      _save();
    }
  }

  /// The placement the person pinned for the panel, or null to let the window's width decide.
  PanelPlacement? panelPlacement(PanelSlot slot) => _panel(slot)?.placement;

  void setPanelPlacement(PanelSlot slot, PanelPlacement? placement) {
    tellPanel(this, slot);
    final panel = _panelFor(slot)..set.add('placement');
    if (panel.placement == placement) return;
    panel.placement = placement;
    _touch(save: true);
  }

  /// Puts the arrangement back as it was before the person changed it: every side pane shown at its
  /// own width, the rail by the window's width, both panels closed, at their own sizes, placed by the
  /// window's width. The section
  /// shown, and each one's item and scroll, stay.
  void reset() {
    _reset = true;
    _railLabelled = null;
    _panes.clear();
    for (final side in _sections.values) {
      side
        ..width = null
        ..collapsed = false;
    }
    for (final slot in PanelSlot.values) {
      tellPanel(this, slot);
    }
    for (final panel in _panels.values) {
      panel
        ..open = false
        ..held = false
        ..size = null
        ..placement = null;
    }
    _touch(save: true);
  }

  static bool _isSize(double value) => value.isFinite && value >= 0;

  /// Marks the state changed and tells the listeners; [save] writes it.
  void _touch({bool save = false}) {
    _dirty = true;
    _tell();
    if (save) _save();
  }

  void _tell() {
    if (!_disposed) notifyListeners();
  }

  /// Reads what an earlier run kept. Values that are not readable are skipped; a value set, or
  /// cleared, before the read finishes is the person's and is not replaced.
  Future<void> load() {
    if (_unread) {
      _unread = false;
      _loading = null;
    }
    return _loading ??= _read();
  }

  Future<void> _read() async {
    final store = _store;
    if (store == null) return;
    _reading = true;
    String? text;
    try {
      text = await store.read();
    } on Object catch (error, stack) {
      _unread = true;
      onError?.call(error, stack);
    }
    _reading = false;
    final kept = _decode(text);
    if (kept != null) _apply(kept);
    if (_settleSection()) {
      _touch(save: true);
    } else if (kept != null) {
      _tell();
    }
    // What was chosen meanwhile is written over what was kept, a value cleared too.
    if (kept != null && _chosen) {
      _dirty = true;
      _save();
    }
  }

  bool get _chosen =>
      _sectionSet ||
      _railSet ||
      _panesSet.isNotEmpty ||
      _reset ||
      _sections.values.any((side) => side.set.isNotEmpty) ||
      _panels.values.any((panel) => panel.set.isNotEmpty);

  static Map<Object?, Object?>? _decode(String? text) {
    if (text == null) return null;
    try {
      final json = jsonDecode(text);
      return json is Map ? json : null;
    } on FormatException {
      return null;
    }
  }

  void _apply(Map<Object?, Object?> json) {
    if (json['section'] case final String id when !_sectionSet) _section = id;
    if (json['rail'] case final String rail when !_railSet && !_reset) {
      _railLabelled = switch (rail) {
        'labels' => true,
        'narrow' => false,
        _ => null,
      };
    }
    if (json['panes'] case final Map<Object?, Object?> panes when !_reset) {
      for (final MapEntry(:key, :value) in panes.entries) {
        if (key is String &&
            value is num &&
            !_panesSet.contains(key) &&
            _isSize(value.toDouble())) {
          _panes[key] = value.toDouble();
        }
      }
    }
    if (json['sections'] case final Map<Object?, Object?> sections) {
      for (final MapEntry(:key, :value) in sections.entries) {
        if (key is String && value is Map) {
          _sideFor(key)._read(value, arrangement: !_reset);
        }
      }
    }
    if (json['panels'] case final Map<Object?, Object?> panels when !_reset) {
      for (final slot in PanelSlot.values) {
        if (panels[slot.name] case final Map<Object?, Object?> panel) {
          _panelFor(slot)._read(panel);
        }
      }
    }
  }

  Map<String, Object?> _toJson() => {
    'section': ?_section,
    'rail': ?switch (_railLabelled) {
      true => 'labels',
      false => 'narrow',
      null => null,
    },
    if (_panes.isNotEmpty) 'panes': _panes,
    'sections': {
      for (final MapEntry(:key, :value) in _sections.entries)
        if (value.isSet) key: value._toJson(),
    },
    'panels': {
      for (final MapEntry(:key, :value) in _panels.entries)
        if (value.isSet) key.name: value._toJson(),
    },
  };

  void _save() {
    _running ??= _drain();
  }

  Future<void> _drain() async {
    try {
      await load();
      // Once more; a text that cannot be read twice in a row is lost, and what the person chose now is kept.
      if (_unread) await load();
      _unread = false;
      final store = _store;
      while (_dirty) {
        _dirty = false;
        if (store == null) continue;
        try {
          await store.write(jsonEncode(_toJson()));
        } on Object catch (error, stack) {
          onError?.call(error, stack);
        }
      }
    } finally {
      _running = null;
    }
  }

  /// Writes what is held and has not been written, and completes when the writes are done.
  Future<void> flush() async {
    _save();
    await _running;
  }

  @override
  void dispose() {
    _disposed = true;
    super.dispose();
  }
}

/// For a frame: a panel that is remembered as open and not shown, since it would cover the window.
extension PanelsHeldBack on ShellLayout {
  /// Whether the panel is open as an earlier run left it, and no frame has shown it yet; asked once.
  bool takeFresh(PanelSlot slot) {
    final panel = _panel(slot);
    final fresh = panel != null && panel.fresh && panel.open;
    panel?.fresh = false;
    return fresh;
  }

  /// Keeps the panel back, or lets it be. [tellHeld] says so to the listeners, which a build must not.
  void holdBack(PanelSlot slot, bool held) => _panelFor(slot).held = held;

  /// As [holdBack] with false, by a frame that goes: the next one finds it as at the start.
  void leaveHeld(PanelSlot slot) => _panelFor(slot)
    ..fresh = _panelFor(slot).held
    ..held = false;

  void tellHeld() => _tell();
}

class _Side {
  /// The names of the values the person set: a text read later does not replace them.
  final set = <String>{};
  double? width;
  bool collapsed = false;
  String? item;
  double scroll = 0;

  bool get isSet => width != null || collapsed || item != null || scroll > 0;

  Map<String, Object?> _toJson() => {
    'width': ?width,
    if (collapsed) 'collapsed': true,
    'item': ?item,
    if (scroll > 0) 'scroll': scroll,
  };

  void _read(Map<Object?, Object?> json, {required bool arrangement}) {
    if (json['width'] case final num value
        when arrangement &&
            !set.contains('width') &&
            ShellLayout._isSize(value.toDouble())) {
      width = value.toDouble();
    }
    if (arrangement &&
        !set.contains('collapsed') &&
        json['collapsed'] == true) {
      collapsed = true;
    }
    if (json['item'] case final String value when !set.contains('item')) {
      item = value;
    }
    if (json['scroll'] case final num value
        when !set.contains('scroll') && ShellLayout._isSize(value.toDouble())) {
      scroll = value.toDouble();
    }
  }
}

class _Panel {
  final set = <String>{};
  bool open = false;

  /// What [PanelsHeldBack] is about; neither is written.
  bool held = false, fresh = false;
  double? size;
  PanelPlacement? placement;

  bool get isSet => open || size != null || placement != null;

  Map<String, Object?> _toJson() => {
    if (open) 'open': true,
    'size': ?size,
    'placement': ?placement?.name,
  };

  void _read(Map<Object?, Object?> json) {
    if (!set.contains('open') && json['open'] == true) open = fresh = true;
    if (json['size'] case final num value
        when !set.contains('size') && ShellLayout._isSize(value.toDouble())) {
      size = value.toDouble();
    }
    if (json['placement'] case final String name
        when !set.contains('placement')) {
      for (final candidate in PanelPlacement.values) {
        if (candidate.name == name) placement = candidate;
      }
    }
  }
}
