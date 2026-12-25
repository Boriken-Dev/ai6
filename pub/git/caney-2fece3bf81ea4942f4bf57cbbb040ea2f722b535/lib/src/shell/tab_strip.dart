import 'dart:async';
import 'dart:math' as math;

import 'package:flutter/foundation.dart' show listEquals;
import 'package:flutter/gestures.dart' show PointerDeviceKind;
import 'package:flutter/semantics.dart' show SemanticsRole, SemanticsService;
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../../look.dart';
import '../web/browser_menu.dart' show NoBrowserMenu;
import 'count_pill.dart';
import 'focus_ring.dart';
import 'shell_words.dart';
import 'shortcuts.dart' show chord;
import 'tool_button.dart';

/// The state of what a tab shows, drawn as a dot or an icon: working, failed, needs the person.
@immutable
class TabMark {
  const TabMark({required this.label, this.color, this.icon, this.urgency = 0});

  /// What a screen reader says of it.
  final String label;

  /// [LookTokens.accent] when null.
  final Color? color;

  /// Drawn in place of the dot.
  final IconData? icon;

  /// Of the marks of the tabs there is no room for, the menu's button shows the one with the highest.
  final int urgency;

  @override
  bool operator ==(Object other) =>
      other is TabMark &&
      other.label == label &&
      other.color == color &&
      other.icon == icon &&
      other.urgency == urgency;

  @override
  int get hashCode => Object.hash(label, color, icon, urgency);
}

/// One tab of a [TabStrip].
@immutable
class ShellTab {
  const ShellTab({
    required this.id,
    required this.label,
    this.icon,
    this.symbol,
    this.tooltip,
    this.badge = 0,
    this.mark,
    this.closable = true,
  });

  /// What it is known by; no two of a strip have the same.
  final String id;

  final String label;

  /// Where room is short a tab whose icon no other tab has is drawn as its icon alone.
  final IconData? icon;

  /// Drawn in place of [icon]. Such a tab keeps a label.
  final Widget? symbol;

  /// More than [label] says; the label is the tooltip where it is not drawn whole.
  final String? tooltip;

  /// How many things in it are new; none is drawn for 0.
  final int badge;

  final TabMark? mark;

  /// Whether the person may close it, where the strip closes tabs.
  final bool closable;
}

/// Tabs on one line that never scroll: 35 logical pixels high for a pointer and 44 for a finger, by
/// [LookTokens.density].
///
/// The selected tab is always there with its label. Where not all fit, the others have shorter labels, then
/// their icons alone (those that share an icon keep a label), and the rest are in a menu at the end. The strip
/// holds no list: closing, moving and renaming ask the app, and what it draws is what the app gives next. The line under
/// a strip that is not in a panel's bar is the host's to draw.
class TabStrip extends StatefulWidget {
  const TabStrip({
    super.key,
    required this.label,
    required this.tabs,
    required this.selected,
    required this.onSelect,
    this.onClose,
    this.onMove,
    this.onRename,
    this.menu,
    this.onAdd,
    this.addItems,
    this.addTooltip,
    this.leading,
    this.trailing = const [],
  }) : assert(onAdd == null || addItems == null, 'one of them');

  /// What a screen reader calls the tabs together.
  final String label;

  final List<ShellTab> tabs;

  /// The id of the tab that is shown; null for none.
  final String? selected;

  final ValueChanged<String> onSelect;

  /// The person asks to close a tab: its button, the middle button, Delete or its menu.
  final ValueChanged<String>? onClose;

  /// The person moved a tab: [index] is its place in the list once it is taken out of it.
  final void Function(String id, int index)? onMove;

  /// The person gave a tab another name, neither empty nor the one it had. F2 or its menu begin it.
  final void Function(String id, String label)? onRename;

  /// The app's own entries of a tab's menu (the right button, a held press, the menu key), before the strip's.
  final FutureOr<List<ShellMenuItem>> Function(String id)? menu;

  /// What the button after the tabs does, or the entries of the menu it opens.
  final VoidCallback? onAdd;
  final ShellMenuItems? addItems;

  /// [ShellWords.tabAdd] when null.
  final String? addTooltip;

  /// At the start, a button that goes back for one; and at the end, a panel's controls.
  final Widget? leading;
  final List<Widget> trailing;

  /// Its height where [context] is; larger as the person enlarges text.
  static double heightOf(BuildContext context) => math.max(
    44 - 9 * compactnessOf(context),
    MediaQuery.textScalerOf(context).scale(12) * 1.35 + 14,
  );

  @override
  State<TabStrip> createState() => _TabStripState();
}

/// The measures of a strip for a pointer or a finger, and the text it is measured with.
class _Measures {
  _Measures(BuildContext context)
    : compactness = compactnessOf(context),
      scaler = MediaQuery.textScalerOf(context),
      direction = Directionality.of(context),
      base = DefaultTextStyle.of(context).style,
      style = DefaultTextStyle.of(context).style
          .merge(Theme.of(context).textTheme.labelMedium);

  final double compactness;
  final TextScaler scaler;
  final TextDirection direction;
  final TextStyle base, style;

  double get icon => 18 - 3 * compactness;
  double get pad => 10 - 2 * compactness;
  double get close => 36 - 16 * compactness;
  double get alone => 44 - 12 * compactness;
  double get gap => 6;
  double get mark => 8;

  final _widths = <String, double>{};

  double text(String text, [TextStyle? over]) =>
      _widths.putIfAbsent('${over == null}$text', () {
        final painter = TextPainter(
          text: TextSpan(text: text, style: over ?? style),
          textDirection: direction,
          textScaler: scaler,
          maxLines: 1,
        )..layout();
        final width = painter.width.ceilToDouble();
        painter.dispose();
        return width;
      });

  double pill(int count) =>
      text(CountPill.textOf(count), base.merge(CountPill.style)) +
      2 * CountPill.side;

  double markOf(TabMark mark) => mark.icon == null ? this.mark : icon;

  bool same(_Measures other) =>
      compactness == other.compactness &&
      scaler == other.scaler &&
      direction == other.direction &&
      style == other.style;

  /// What a tab holds beside its label and its close button.
  double around(ShellTab tab) =>
      pad +
      (tab.icon == null && tab.symbol == null ? 0 : icon + gap) +
      (tab.badge > 0 ? gap + pill(tab.badge) : 0) +
      (tab.mark == null ? 0 : gap + markOf(tab.mark!));

  double tab(ShellTab tab, {required double most, required bool closes}) =>
      around(tab) + math.min(text(tab.label), most) + (closes ? close : pad);
}

/// How the tabs were laid out last.
class _Laid {
  _Laid(this.room, this.selected, this.ids, this.level, this.widths, this.at);

  final double room;
  final String? selected;
  final List<String> ids;
  final int level;

  /// The width of each tab that is drawn; the others are in the menu.
  final Map<String, double> widths;
  final _Measures at;
}

class _TabStripState extends State<TabStrip> {
  /// A label's most: whole, where room is short, and where it is shorter yet.
  static const _long = 200.0, _short = 76.0, _least = 44.0;

  /// How the tabs are drawn: whole, with short labels, with icons alone, with the shortest labels, and with the
  /// rest in the menu.
  static const _icons = 2, _shortest = 3, _menued = 4;

  final _nodes = <String, FocusNode>{};
  final _menu = GlobalKey<MenuAtState>();
  final _area = GlobalKey();

  _Laid? _laid;
  bool _hover = false;

  /// A tab was closed under the pointer: the others take the room it left once the pointer has gone.
  bool _loose = false;

  /// The tab that is being dragged, how far toward the end, and where it would go among those drawn.
  ({String id, double by, int to})? _drag;

  String? _renaming;

  @override
  void initState() {
    super.initState();
    _syncNodes();
  }

  @override
  void didUpdateWidget(TabStrip old) {
    super.didUpdateWidget(old);
    _syncNodes();
    final ids = {for (final tab in widget.tabs) tab.id};
    if (!ids.contains(_renaming)) _renaming = null;
    if (!ids.contains(_drag?.id)) _drag = null;
  }

  @override
  void dispose() {
    for (final node in _nodes.values) {
      node.dispose();
    }
    super.dispose();
  }

  void _syncNodes() {
    final ids = {for (final tab in widget.tabs) tab.id};
    assert(ids.length == widget.tabs.length, 'two tabs have one id');
    final had = _nodes.entries
        .where((each) => !ids.contains(each.key) && each.value.hasFocus)
        .isNotEmpty;
    for (final id in _nodes.keys.where((id) => !ids.contains(id)).toList()) {
      _nodes.remove(id)!.dispose();
    }
    for (final id in ids) {
      _nodes.putIfAbsent(id, () => FocusNode(debugLabel: 'tab $id'));
    }
    // The keyboard was at a tab that is gone: it goes to the one shown now.
    if (had) _focusLater(widget.selected);
  }

  void _focusLater(String? id) =>
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (mounted) _nodes[id]?.requestFocus();
      });

  // ---- Room

  /// Whether no other tab has the icon of [tab], so that it says which one it is.
  bool _own(ShellTab tab) =>
      tab.icon != null &&
      tab.symbol == null &&
      widget.tabs
              .where((each) => each.symbol == null && each.icon == tab.icon)
              .length ==
          1;

  bool _keeps(ShellTab tab) => tab.id == widget.selected || tab.id == _renaming;

  double _natural(ShellTab tab, _Measures at, int level) {
    if (tab.id == _renaming) {
      return math.max(160, at.tab(tab, most: _long, closes: false));
    }
    if (tab.id == widget.selected) {
      return at.tab(tab, most: _long, closes: _closes(tab));
    }
    if (level >= _icons && _own(tab)) return at.alone;
    final most = level == 0
        ? _long
        : level >= _shortest
        ? _least
        : _short;
    return at.tab(tab, most: most, closes: false);
  }

  bool _closes(ShellTab tab) => tab.closable && widget.onClose != null;

  /// The most the button of the menu takes, whichever tabs are in it. In little [room] it is an arrow alone.
  double _moreWidth(double room, _Measures at) {
    final others = widget.tabs.where((tab) => !_keeps(tab));
    final sum = others.fold(0, (sum, tab) => sum + tab.badge);
    final mark = _mostUrgent(others);
    final arrow = 2 * at.pad + at.icon;
    final whole =
        arrow +
        at.text('+${others.length}') +
        (sum > 0 ? at.gap + at.pill(sum) : 0) +
        (mark == null ? 0 : at.gap + at.markOf(mark));
    return whole + 80 <= room ? whole : math.min(arrow, room / 2);
  }

  static TabMark? _mostUrgent(Iterable<ShellTab> tabs) => tabs
      .map((tab) => tab.mark)
      .nonNulls
      .fold(null, (a, b) => a == null || b.urgency > a.urgency ? b : a);

  static double _sum(Map<String, double> widths) =>
      widths.values.fold(0, (a, b) => a + b);

  /// The widths of the tabs in [room], beginning with how much is left out at [from].
  _Laid _fresh(double room, _Measures at, {int from = 0}) {
    final ids = [for (final tab in widget.tabs) tab.id];
    _Laid laid(int level, Map<String, double> widths) =>
        _Laid(room, widget.selected, ids, level, widths, at);
    for (var level = from; level < _menued; level++) {
      final widths = {
        for (final tab in widget.tabs) tab.id: _natural(tab, at, level),
      };
      if (_sum(widths) <= room) return laid(level, widths);
    }
    var left = math.max(0.0, room - _moreWidth(room, at));
    final kept = {
      for (final tab in widget.tabs)
        if (_keeps(tab)) tab.id: _natural(tab, at, _menued),
    };
    if (_sum(kept) > left) {
      final each = left / kept.length;
      kept.updateAll((_, width) => math.min(width, each));
    }
    left -= _sum(kept);
    var full = false;
    return laid(_menued, {
      for (final tab in widget.tabs)
        if (kept[tab.id] case final width?)
          tab.id: width
        else if (_natural(tab, at, _menued) case final width
            when !full && !(full = width > left))
          tab.id: () {
            left -= width;
            return width;
          }(),
    });
  }

  /// The layout for [room]: as it was while only titles, counts and marks changed, but for what lies after the
  /// selected tab, so that this one never moves by itself; and nothing grows under the pointer.
  _Laid _layout(double room, _Measures at) {
    final last = _laid;
    if (last == null || last.room != room || !last.at.same(at)) {
      return _fresh(room, at);
    }
    final ids = [for (final tab in widget.tabs) tab.id];
    if (last.selected == widget.selected &&
        listEquals(last.ids, ids) &&
        _renaming == null) {
      if (_hover) return last;
      final shown = ids.indexOf(widget.selected ?? '');
      final widths = {
        for (final (index, tab) in widget.tabs.indexed)
          if (last.widths[tab.id] case final width?)
            tab.id: index < shown ? width : _natural(tab, at, last.level),
      };
      final most = last.level < _menued ? room : room - _moreWidth(room, at);
      if (_sum(widths) > most) return last;
      return _Laid(room, last.selected, ids, last.level, widths, at);
    }
    if (_hover && last.ids.length > ids.length) {
      _loose = true;
      final laid = _fresh(room, at, from: last.level);
      final widths = {
        for (final MapEntry(key: id, value: width) in laid.widths.entries)
          id: id == widget.selected ? width : last.widths[id] ?? width,
      };
      if (_sum(widths) <= (laid.level < _menued ? room : _sum(laid.widths))) {
        return _Laid(room, laid.selected, ids, laid.level, widths, at);
      }
      return laid;
    }
    return _fresh(room, at);
  }

  void _left() {
    setState(() {
      _hover = false;
      if (_loose) _laid = null;
      _loose = false;
    });
  }

  // ---- What the person does

  List<String> get _drawn => [
    for (final tab in widget.tabs)
      if (_laid?.widths.containsKey(tab.id) ?? false) tab.id,
  ];

  KeyEventResult _key(FocusNode _, KeyEvent event) {
    if (event is KeyUpEvent) return KeyEventResult.ignored;
    final drawn = _drawn;
    final at = drawn.indexWhere((id) => _nodes[id]!.hasPrimaryFocus);
    if (at < 0) return KeyEventResult.ignored;
    final id = drawn[at];
    final rtl = Directionality.of(context) == TextDirection.rtl;
    final toward = rtl
        ? LogicalKeyboardKey.arrowLeft
        : LogicalKeyboardKey.arrowRight;
    final back = rtl
        ? LogicalKeyboardKey.arrowRight
        : LogicalKeyboardKey.arrowLeft;
    final keyboard = HardwareKeyboard.instance;
    for (final (key, by) in [(toward, 1), (back, -1)]) {
      if (chord(key, shift: true).accepts(event, keyboard)) {
        _moveBy(id, by);
        return KeyEventResult.handled;
      }
    }
    if (keyboard.isControlPressed ||
        keyboard.isMetaPressed ||
        keyboard.isAltPressed) {
      return KeyEventResult.ignored;
    }
    final key = event.logicalKey;
    if (key == LogicalKeyboardKey.contextMenu ||
        (key == LogicalKeyboardKey.f10 && keyboard.isShiftPressed)) {
      _openMenu(id);
      return KeyEventResult.handled;
    }
    if (key == LogicalKeyboardKey.f2 && widget.onRename != null) {
      setState(() => _renaming = id);
      return KeyEventResult.handled;
    }
    if (key == LogicalKeyboardKey.delete && _closes(_tab(id))) {
      if (event is KeyDownEvent) widget.onClose!(id);
      return KeyEventResult.handled;
    }
    final to = key == toward
        ? math.min(at + 1, drawn.length - 1)
        : key == back
        ? math.max(at - 1, 0)
        : key == LogicalKeyboardKey.home
        ? 0
        : key == LogicalKeyboardKey.end
        ? drawn.length - 1
        : null;
    if (to == null) return KeyEventResult.ignored;
    _nodes[drawn[to]]!.requestFocus();
    return KeyEventResult.handled;
  }

  ShellTab _tab(String id) => widget.tabs.firstWhere((tab) => tab.id == id);

  int _place(String id) => widget.tabs.indexWhere((tab) => tab.id == id);

  void _moveBy(String id, int by) {
    final to = _place(id) + by;
    if (widget.onMove == null || to < 0 || to >= widget.tabs.length) return;
    _moveTo(id, to);
  }

  void _moveTo(String id, int to) {
    if (to == _place(id)) return;
    final words = ShellWords.of(context);
    unawaited(
      SemanticsService.sendAnnouncement(
        View.of(context),
        words.tabMoved(_tab(id).label, to + 1, widget.tabs.length),
        Directionality.of(context),
      ),
    );
    widget.onMove!(id, to);
  }

  /// The tabs drawn in their order while the dragged one is elsewhere among them.
  List<String> _order(List<String> drawn) {
    final drag = _drag;
    if (drag == null || !drawn.contains(drag.id)) return drawn;
    final others = [
      for (final id in drawn)
        if (id != drag.id) id,
    ];
    return others..insert(math.min(drag.to, others.length), drag.id);
  }

  /// Where the tab [id] begins among those drawn, before it was dragged.
  double _startOf(String id) => _drawn
      .takeWhile((each) => each != id)
      .fold(0, (sum, each) => sum + _laid!.widths[each]!);

  void _dragBy(String id, double delta) {
    final drag = _drag;
    if (drag == null || !_drawn.contains(id)) return;
    final by = drag.by + delta;
    final start = _startOf(id) + by;
    // It takes the place of a neighbour once its edge has passed that one's middle.
    var to = 0, edge = 0.0;
    for (final each in _drawn) {
      if (each == id) continue;
      final width = _laid!.widths[each]!;
      if (edge + width / 2 < start) to++;
      edge += width;
    }
    setState(() => _drag = (id: id, by: by, to: to));
  }

  void _dropped(String id) {
    final drag = _drag;
    if (drag == null) return;
    final from = _drawn.indexOf(id);
    final others = _drawn..remove(id);
    setState(() => _drag = null);
    if (drag.to == from || others.isEmpty) return;
    final rest = [
      for (final tab in widget.tabs)
        if (tab.id != id) tab.id,
    ];
    _moveTo(
      id,
      drag.to < others.length
          ? rest.indexOf(others[drag.to])
          : rest.indexOf(others.last) + 1,
    );
  }

  bool _hasMenu(ShellTab tab) =>
      widget.menu != null ||
      widget.onRename != null ||
      widget.onMove != null ||
      _closes(tab);

  /// The menu of the tab [id], at a point of the screen or under the tab.
  void _openMenu(String id, [Offset? global]) {
    if (!_hasMenu(_tab(id))) return;
    final area = _area.currentContext!.findRenderObject()! as RenderBox;
    final tab = _nodes[id]!.context!.findRenderObject()! as RenderBox;
    final position = global == null
        ? tab.localToGlobal(Offset(0, tab.size.height), ancestor: area)
        : area.globalToLocal(global);
    final app = widget.menu?.call(id);
    _menu.currentState!.open(
      () => app is Future<List<ShellMenuItem>>
          ? app.then((items) => _entries(id, items))
          : _entries(id, app ?? const []),
      position: position,
    );
  }

  List<ShellMenuItem> _entries(String id, List<ShellMenuItem> app) {
    final at = _place(id);
    if (!mounted || at < 0) return app;
    final words = ShellWords.of(context);
    final rtl = Directionality.of(context) == TextDirection.rtl;
    final own = [
      if (widget.onRename != null)
        ShellMenuItem(
          label: words.tabRename,
          icon: Icons.edit_outlined,
          keys: 'F2',
          onPressed: () => setState(() => _renaming = id),
        ),
      if (widget.onMove != null && widget.tabs.length > 1)
        for (final (by, right) in [(-1, rtl), (1, !rtl)])
          ShellMenuItem(
            label: words.tabMove(right: right),
            icon: right ? Icons.arrow_forward : Icons.arrow_back,
            onPressed: at + by < 0 || at + by >= widget.tabs.length
                ? null
                : () => _moveBy(id, by),
          ),
      if (_closes(_tab(id)))
        ShellMenuItem(
          label: words.tabClose,
          icon: Icons.close,
          onPressed: () => widget.onClose!(id),
        ),
    ];
    return [
      ...app,
      if (app.isNotEmpty && own.isNotEmpty) const ShellMenuItem.divider(),
      ...own,
    ];
  }

  void _renamed(String id, String? name) {
    if (_renaming != id) return;
    final given = name?.trim() ?? '';
    setState(() => _renaming = null);
    if (given.isNotEmpty && given != _tab(id).label) {
      widget.onRename?.call(id, given);
    }
    _focusLater(id);
  }

  // ---- Drawing

  /// What a screen reader says of a tab, in the strip and in the menu.
  String _said(ShellWords words, ShellTab tab) => [
    tab.label,
    if (tab.badge > 0) words.badge(tab.badge),
    ?tab.mark?.label,
    words.tabPlace(_place(tab.id) + 1, widget.tabs.length),
  ].join(', ');

  Widget _more(
    BuildContext context,
    List<ShellTab> hidden,
    double room,
    _Measures at,
  ) {
    final words = ShellWords.of(context);
    final look = LookTokens.of(context);
    final sum = hidden.fold(0, (sum, tab) => sum + tab.badge);
    final mark = _mostUrgent(hidden);
    final radius = BorderRadius.circular(look.controlRadius * .75);
    final tip = words.tabsMore(hidden.length);
    final width = _moreWidth(room, at);
    final whole = width > 2 * at.pad + at.icon;
    return MenuAt(
      builder: (context, menu, node) {
        void press() => menu.toggle(
          () => [
            for (final tab in hidden)
              ShellMenuItem(
                label: tab.label,
                icon: tab.icon,
                semanticsLabel: _said(words, tab),
                trailing: tab.badge == 0 && tab.mark == null
                    ? null
                    : Row(
                        mainAxisSize: MainAxisSize.min,
                        spacing: 6,
                        children: [
                          if (tab.badge > 0) CountPill(tab.badge),
                          if (tab.mark case final mark?) _Mark(mark),
                        ],
                      ),
                onPressed: () => widget.onSelect(tab.id),
              ),
          ],
        );
        return Semantics(
          container: true,
          button: true,
          label: [tip, if (sum > 0) words.badge(sum), ?mark?.label].join(', '),
          onTap: press,
          child: Tooltip(
            message: tip,
            excludeFromSemantics: true,
            child: FocusRing(
              radius: radius,
              child: InkWell(
                focusNode: node,
                borderRadius: radius,
                excludeFromSemantics: true,
                onTap: press,
                child: ExcludeSemantics(
                  child: SizedBox(
                    height: ToolButton.sizeOf(context),
                    width: width,
                    child: FittedBox(
                      fit: BoxFit.scaleDown,
                      child: Row(
                        mainAxisSize: MainAxisSize.min,
                        spacing: at.gap,
                        children: [
                          if (mark != null && whole) _Mark(mark),
                          if (sum > 0 && whole) CountPill(sum),
                          Row(
                            mainAxisSize: MainAxisSize.min,
                            children: [
                              if (whole)
                                Text(
                                  '+${hidden.length}',
                                  style: at.style.copyWith(color: look.muted),
                                ),
                              Stack(
                                children: [
                                  Icon(
                                    Icons.expand_more,
                                    size: at.icon,
                                    color: look.muted,
                                  ),
                                  // In little room too, what waits under the menu is seen.
                                  if (mark != null && !whole)
                                    PositionedDirectional(
                                      top: 0,
                                      end: 0,
                                      child: _Dot(mark, side: 6),
                                    ),
                                ],
                              ),
                            ],
                          ),
                        ],
                      ),
                    ),
                  ),
                ),
              ),
            ),
          ),
        );
      },
    );
  }

  Widget _tabs(BuildContext context, double room, _Measures at) {
    final laid = _laid = _layout(room, at);
    final words = ShellWords.of(context);
    final height = TabStrip.heightOf(context);
    final hidden = [
      for (final tab in widget.tabs)
        if (!laid.widths.containsKey(tab.id)) tab,
    ];
    final drawn = _drawn;
    for (final MapEntry(key: id, value: node) in _nodes.entries) {
      node.skipTraversal = drawn.contains(widget.selected)
          ? id != widget.selected
          : id != drawn.firstOrNull;
    }
    final starts = <String, double>{};
    var edge = 0.0;
    for (final id in _order(drawn)) {
      starts[id] = edge;
      edge += laid.widths[id]!;
    }
    if (_drag case final drag? when drawn.contains(drag.id)) {
      starts[drag.id] = (_startOf(drag.id) + drag.by).clamp(
        0.0,
        edge - laid.widths[drag.id]!,
      );
    }
    final still = MediaQuery.disableAnimationsOf(context);
    Widget place(String id) {
      final tab = _tab(id);
      return AnimatedPositionedDirectional(
        key: ValueKey(id),
        duration: _drag == null || _drag!.id == id || still
            ? Duration.zero
            : const Duration(milliseconds: 120),
        start: starts[id],
        width: laid.widths[id],
        top: 0,
        bottom: 0,
        child: _TabView(
          tab: tab,
          at: at,
          width: laid.widths[id]!,
          selected: id == widget.selected,
          alone: laid.level >= _icons && !_keeps(tab) && _own(tab),
          node: _nodes[id]!,
          said: _said(words, tab),
          onTap: () => widget.onSelect(id),
          onClose: _closes(tab) ? () => widget.onClose!(id) : null,
          renamed: _renaming == id ? (name) => _renamed(id, name) : null,
          onMenu: _hasMenu(tab) ? (at) => _openMenu(id, at) : null,
          onDrag: widget.onMove == null
              ? null
              : (
                  begin: () => setState(
                    () => _drag = (id: id, by: 0, to: _drawn.indexOf(id)),
                  ),
                  move: (by) =>
                      _dragBy(id, at.direction == TextDirection.rtl ? -by : by),
                  end: () => _dropped(id),
                  cancel: () => setState(() => _drag = null),
                ),
        ),
      );
    }

    return Row(
      children: [
        MouseRegion(
          onEnter: (_) => _hover = true,
          onExit: (_) => _left(),
          child: SizedBox(
            width: edge,
            height: height,
            child: Semantics(
              container: true,
              explicitChildNodes: true,
              role: drawn.isEmpty ? null : SemanticsRole.tabBar,
              label: widget.label,
              child: Focus(
                canRequestFocus: false,
                skipTraversal: true,
                includeSemantics: false,
                onKeyEvent: _key,
                child: Stack(
                  // The dragged one lies over the others.
                  children: [
                    for (final id in drawn)
                      if (id != _drag?.id) place(id),
                    if (_drag case final drag? when drawn.contains(drag.id))
                      place(drag.id),
                  ],
                ),
              ),
            ),
          ),
        ),
        if (hidden.isNotEmpty) _more(context, hidden, room, at),
      ],
    );
  }

  @override
  Widget build(BuildContext context) {
    final words = ShellWords.of(context);
    final at = _Measures(context);
    final add = widget.addTooltip ?? words.tabAdd;
    final Widget? adds = widget.onAdd != null
        ? ToolButton(icon: Icons.add, tooltip: add, onPressed: widget.onAdd)
        : widget.addItems != null
        ? ToolMenu(icon: Icons.add, tooltip: add, items: widget.addItems!)
        : null;
    final tool = adds == null ? 0.0 : ToolButton.sizeOf(context);
    return SizedBox(
      height: TabStrip.heightOf(context),
      child: Row(
        children: [
          ?widget.leading,
          Expanded(
            child: MenuAt(
              key: _menu,
              builder: (context, _, _) => LayoutBuilder(
                key: _area,
                builder: (context, box) => Row(
                  children: [
                    _tabs(context, math.max(0, box.maxWidth - tool), at),
                    ?adds,
                  ],
                ),
              ),
            ),
          ),
          ...widget.trailing,
        ],
      ),
    );
  }
}

typedef _Dragged = ({
  VoidCallback begin,
  ValueChanged<double> move,
  VoidCallback end,
  VoidCallback cancel,
});

class _Mark extends StatelessWidget {
  const _Mark(this.mark);

  final TabMark mark;

  @override
  Widget build(BuildContext context) {
    return mark.icon == null
        ? _Dot(mark)
        : Icon(
            mark.icon,
            size: 18 - 3 * compactnessOf(context),
            color: mark.color ?? LookTokens.of(context).accent,
          );
  }
}

class _Dot extends StatelessWidget {
  const _Dot(this.mark, {this.side = 8});

  final TabMark mark;
  final double side;

  @override
  Widget build(BuildContext context) => SizedBox.square(
    dimension: side,
    child: DecoratedBox(
      decoration: BoxDecoration(
        color: mark.color ?? LookTokens.of(context).accent,
        shape: BoxShape.circle,
      ),
    ),
  );
}

class _TabView extends StatefulWidget {
  const _TabView({
    required this.tab,
    required this.at,
    required this.width,
    required this.selected,
    required this.alone,
    required this.node,
    required this.said,
    required this.onTap,
    required this.onClose,
    required this.renamed,
    required this.onMenu,
    required this.onDrag,
  });

  final ShellTab tab;
  final _Measures at;
  final double width;
  final bool selected, alone;
  final FocusNode node;
  final String said;
  final VoidCallback onTap;
  final VoidCallback? onClose;

  /// Takes the name typed, or null for none; given while it is renamed.
  final ValueChanged<String?>? renamed;
  final ValueChanged<Offset>? onMenu;
  final _Dragged? onDrag;

  @override
  State<_TabView> createState() => _TabViewState();
}

class _TabViewState extends State<_TabView> {
  bool _over = false;

  @override
  Widget build(BuildContext context) {
    final _TabView(:tab, :at, :selected) = widget;
    final look = LookTokens.of(context);
    final color = selected ? look.text : look.muted;
    final icon = tab.symbol == null && tab.icon == null
        ? null
        : IconTheme.merge(
            data: IconThemeData(
              color: selected ? look.accent : color,
              size: at.icon,
            ),
            child: SizedBox.square(
              dimension: at.icon,
              child: Center(child: tab.symbol ?? Icon(tab.icon)),
            ),
          );
    final renamed = widget.renamed;
    // Below this a label says nothing.
    final least = at.around(tab) + 16;
    final alone =
        renamed == null &&
        icon != null &&
        (widget.alone || widget.width < least + at.pad);
    final closes =
        renamed == null &&
        !alone &&
        widget.onClose != null &&
        (selected || _over) &&
        widget.width >= least + at.close;
    // By the room left beside the close button, there or not: the tooltip must not come and go with the pointer,
    // since what is under it is built anew then and a drag that began is lost.
    final whole =
        !alone &&
        at.around(tab) +
                at.text(tab.label) +
                (widget.onClose != null ? at.close : at.pad) <=
            widget.width;
    final Widget content = alone
        ? Stack(
            alignment: Alignment.center,
            children: [
              icon,
              if (tab.badge > 0)
                PositionedDirectional(
                  top: 2,
                  end: 0,
                  child: CountPill(tab.badge),
                ),
              if (tab.mark case final mark?)
                PositionedDirectional(bottom: 6, end: 5, child: _Mark(mark)),
            ],
          )
        : Padding(
            padding: EdgeInsetsDirectional.only(
              start: at.pad,
              end: closes ? 0 : at.pad,
            ),
            child: ClipRect(
              child: Row(
                children: [
                  if (icon != null) ...[icon, SizedBox(width: at.gap)],
                  Expanded(
                    child: renamed != null
                        ? _Name(
                            label: tab.label,
                            style: at.style.copyWith(color: look.text),
                            done: renamed,
                          )
                        : Text(
                            tab.label,
                            maxLines: 1,
                            softWrap: false,
                            overflow: TextOverflow.ellipsis,
                            style: at.style.copyWith(color: color),
                          ),
                  ),
                  if (tab.badge > 0) ...[
                    SizedBox(width: at.gap),
                    CountPill(tab.badge),
                  ],
                  if (tab.mark case final mark?) ...[
                    SizedBox(width: at.gap),
                    _Mark(mark),
                  ],
                  if (closes)
                    SizedBox(
                      width: at.close,
                      child: Center(
                        child: InkResponse(
                          radius: at.close / 2,
                          canRequestFocus: false,
                          onTap: widget.onClose,
                          child: Padding(
                            padding: const EdgeInsets.all(3),
                            child: Icon(
                              Icons.close,
                              size: at.icon - 2,
                              color: color,
                            ),
                          ),
                        ),
                      ),
                    ),
                ],
              ),
            ),
          );
    final radius = BorderRadius.circular(look.controlRadius * .5);
    final drag = widget.onDrag;
    Widget view = FocusRing(
      radius: radius,
      child: InkWell(
        focusNode: widget.node,
        borderRadius: radius,
        onTap: widget.onTap,
        onHover: (over) => setState(() => _over = over),
        onTertiaryTapUp: (_) => widget.onClose?.call(),
        onSecondaryTapUp: (at) => widget.onMenu?.call(at.globalPosition),
        excludeFromSemantics: true,
        child: DecoratedBox(
          decoration: BoxDecoration(
            border: Border(
              bottom: BorderSide(
                width: 2,
                color: selected ? look.accent : Colors.transparent,
              ),
            ),
          ),
          child: SizedBox.expand(
            child: renamed == null ? ExcludeSemantics(child: content) : content,
          ),
        ),
      ),
    );
    final tip = tab.tooltip ?? (whole || renamed != null ? null : tab.label);
    if (tip != null) {
      view = Tooltip(
        message: tip,
        triggerMode: TooltipTriggerMode.manual,
        excludeFromSemantics: true,
        child: view,
      );
    }
    if (drag != null && renamed == null) {
      view = GestureDetector(
        excludeFromSemantics: true,
        onHorizontalDragStart: (_) => drag.begin(),
        onHorizontalDragUpdate: (at) => drag.move(at.delta.dx),
        onHorizontalDragEnd: (_) => drag.end(),
        onHorizontalDragCancel: drag.cancel,
        child: view,
      );
    }
    if (widget.onMenu case final menu?) {
      view = GestureDetector(
        excludeFromSemantics: true,
        supportedDevices: const {
          PointerDeviceKind.touch,
          PointerDeviceKind.stylus,
          PointerDeviceKind.invertedStylus,
        },
        onLongPressStart: (at) => menu(at.globalPosition),
        child: NoBrowserMenu(child: view),
      );
    }
    return Semantics(
      container: true,
      explicitChildNodes: renamed != null,
      role: SemanticsRole.tab,
      selected: selected,
      label: widget.said,
      onTap: widget.onTap,
      child: view,
    );
  }
}

/// The field a tab's name is typed in: Enter or leaving it takes the name, Escape leaves the one there was.
class _Name extends StatefulWidget {
  const _Name({required this.label, required this.style, required this.done});

  final String label;
  final TextStyle style;
  final ValueChanged<String?> done;

  @override
  State<_Name> createState() => _NameState();
}

class _NameState extends State<_Name> {
  late final _text = TextEditingController(text: widget.label)
    ..selection = TextSelection(
      baseOffset: 0,
      extentOffset: widget.label.length,
    );
  final _node = FocusNode(debugLabel: 'tab name');

  @override
  void initState() {
    super.initState();
    _node.addListener(_changed);
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted) _node.requestFocus();
    });
  }

  bool _had = false;

  void _changed() {
    if (_node.hasFocus) {
      _had = true;
    } else if (_had) {
      _had = false;
      widget.done(_text.text);
    }
  }

  @override
  void dispose() {
    _node
      ..removeListener(_changed)
      ..dispose();
    _text.dispose();
    super.dispose();
  }

  void _end(String? name) {
    _had = false;
    widget.done(name);
  }

  @override
  Widget build(BuildContext context) => CallbackShortcuts(
    bindings: {
      const SingleActivator(LogicalKeyboardKey.escape): () => _end(null),
    },
    child: Semantics(
      label: ShellWords.of(context).tabName,
      child: TextField(
        controller: _text,
        focusNode: _node,
        style: widget.style,
        maxLines: 1,
        decoration: const InputDecoration.collapsed(hintText: null),
        onSubmitted: _end,
      ),
    ),
  );
}
