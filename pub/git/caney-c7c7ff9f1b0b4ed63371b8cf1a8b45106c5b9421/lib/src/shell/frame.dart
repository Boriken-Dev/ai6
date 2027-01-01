import 'dart:async';
import 'dart:math' as math;

import 'package:flutter/foundation.dart' show kIsWeb;
import 'package:flutter/rendering.dart' show BoxParentData, RenderShiftedBox;
import 'package:flutter/scheduler.dart';
import 'package:flutter/services.dart' show TextInput;
import 'package:material_ui/material_ui.dart';

import '../../look.dart';
import '../../windows.dart';
import '../windows/frames.dart';
import 'arrow_keys.dart';
import 'arrow_scroll.dart';
import 'back_handler.dart';
import 'breakpoints.dart';
import 'edges.dart';
import 'frame_drawer.dart';
import 'frame_panels.dart';
import 'frame_phone_bar.dart';
import 'kept_alive.dart';
import 'layout.dart';
import 'moved.dart';
import 'notice_place.dart';
import 'notices.dart';
import 'panel_told.dart';
import 'panels.dart';
import 'reach.dart';
import 'section.dart';
import 'section_rail.dart';
import 'selectable_text_area.dart';
import 'shell_look.dart';
import 'shell_words.dart';
import 'split.dart';

/// What may be asked of a [ShellFrame]: by the widgets inside it through [ShellFrame.of], from above
/// it through a [ShellFrameController].
abstract interface class ShellFrameControl {
  /// The form the frame draws: by its width and the window's height, and by the person's choice where
  /// there is a rail ([toggleRail]).
  ShellForm get form;

  /// Whether [toggleRail] does something: there is a rail, in a window high enough for its labels.
  bool get canFoldRail;

  /// Changes the rail between its labels and the narrow one, and remembers it
  /// ([ShellLayout.railLabelled]): for a button of the app's, in the rail's head for one.
  void toggleRail();

  /// The section shown, or null while there is none.
  String? get section;

  /// Chooses the section [id], as the rail does.
  void select(String id);

  /// Whether there is a drawer to open: the rail and the side pane below `compact`, the side pane
  /// on a phone.
  bool get hasNavigation;

  /// Opens the drawer, when there is one.
  void openNavigation();

  /// Closes the drawer, when it is open: for a choice made in the side pane, which the frame cannot tell from any other press.
  void closeNavigation();

  /// The part that takes the work area; [PanelFocus.none] when each is where the layout puts it.
  PanelFocus get focus;

  /// Gives the work area to [focus], or back with [PanelFocus.none]. A panel takes it only while it
  /// is beside the main view or a sheet over it; asked of any other this does nothing.
  void setFocus(PanelFocus focus);

  /// How the panel in [slot] is drawn now: null when it is not.
  PanelPlacement? placement(PanelSlot slot);

  /// The placement the person pinned for the panel in [slot], or null when the width decides.
  PanelPlacement? pinned(PanelSlot slot);

  /// Whether a panel can go out to a window: there is an [AppWindows] that has them.
  bool get canOpenWindows;

  /// Whether the panel in [slot] can: [canOpenWindows], and its [ShellPanel.windowed].
  bool canOpenWindow(PanelSlot slot);

  /// Sends the panel in [slot] out to a window of its own, through [AppWindows.open]: call it in the
  /// person's click, with nothing awaited first. Where no window opens the panel is shown where it would
  /// be without one, and a notice says why.
  void openWindow(PanelSlot slot);

  /// Pins [placement] for the panel in [slot], or with null lets the width decide; a window it was
  /// in closes.
  void place(PanelSlot slot, PanelPlacement? placement);

  /// Closes the panel in [slot], and the window it was in.
  void closePanel(PanelSlot slot);
}

/// Gives what is above a [ShellFrame] (shortcuts bound around it, a menu bar) its [ShellFrameControl].
/// One frame at a time has it.
class ShellFrameController {
  ShellFrameControl? _frame;

  /// The frame that has this controller, or null while none is built.
  ShellFrameControl? get frame => _frame;
}

/// The frame of an app's window, laid out by the width: the top bar, notices under it, the rail of
/// [sections] (or a drawer, or a bar on a phone), the section's side pane and main view, panels at
/// the right and the bottom, a dock and a status bar.
///
/// Each slot is the app's: the frame places it, sizes it and remembers what the person changed
/// through [layout], by section, and nowhere else. It never calls [ShellLayout.load]: it draws at
/// once and follows the layout when the text has been read.
///
/// Each section's main view is built when first shown and kept alive (a [KeptAlive]) while
/// another is, unless its [AppSection.keep] is false. It sits in a [Navigator] of the frame's own: a route pushed with
/// `Navigator.of(context)` from a section covers that main view only, under the bars, the rail,
/// the panels and the dock, and choosing a section takes it away; a route pushed on the app's own
/// navigator (`rootNavigator: true`, a dialog) covers the whole window.
///
/// [dock] (a player, a call) lies along the bottom of the frame, above the phone bar on a phone,
/// and keeps its state through a change of section, of width and of form. [over] is drawn over
/// everything but the frame's sheets and drawer, and takes only the pointers its own children
/// take; [ShellFrame.areaOf] tells it where the work area is.
///
/// The back key or gesture closes the drawer, a panel's sheet or full screen, then a route in the
/// frame, before the app's own routes. Safe areas (a notch, a home indicator) are padded once: by
/// the top bar or what is first at the top, by the last bar at the bottom; where nothing takes
/// one, the section's views have it in their `MediaQuery` padding.
class ShellFrame extends StatefulWidget {
  const ShellFrame({
    super.key,
    required this.sections,
    required this.layout,
    this.breakpoints = const ShellBreakpoints(),
    this.section,
    this.onSection,
    this.topBar,
    this.topBarOver = const {},
    this.strips = const [],
    this.railHead,
    this.railFoot,
    this.right,
    this.bottom,
    this.dock,
    this.statusBar,
    this.notices,
    this.over,
    this.controller,
    this.wrapWindow,
    this.phoneBarCount = 4,
    this.sideWidth = 280,
    this.dividerStep = 16,
    this.drawerIcons = false,
    this.railNames = false,
    this.selectableText = true,
  }) : assert(
         (section == null) == (onSection == null),
         'give section and onSection together, or neither',
       ),
       assert(phoneBarCount > 0, 'the phone bar holds at least one section');

  /// The app's sections, in the rail's order.
  final List<AppSection> sections;

  /// What the frame remembers.
  final ShellLayout layout;

  final ShellBreakpoints breakpoints;

  /// The section to show, when the app owns it (from the address, for one): the frame shows it and
  /// calls [onSection] when the person chooses another, and neither reads nor writes
  /// [ShellLayout.section]. Null: the layout's.
  final String? section;
  final ValueChanged<String>? onSection;

  /// Across the top. The frame pads it for the safe area at the top.
  final Widget? topBar;

  /// The forms in which [topBar] lies over the sections, which draw from the top of the frame and
  /// have its height added to their top padding in `MediaQuery`, as a body under an `AppBar`.
  final Set<ShellForm> topBarOver;

  /// Full-width notices under the top bar (offline, a session about to end).
  final List<Widget> strips;

  /// The app's slots above and below the rail's entries (an account, a bell); on a phone, in the
  /// sheet that More opens.
  final Widget? railHead, railFoot;

  /// The panels at the right (or, with [ShellPanel.atStart], beside the rail) and the bottom, for the
  /// sections that give none of their own ([AppSection.right]); [ShellLayout.panelOpen] says whether each is open.
  final ShellPanel? right, bottom;

  /// Along the bottom, above the status bar; above the phone bar on a phone. Null takes no room, and nor does one
  /// that draws nothing.
  final Widget? dock;

  /// Along the very bottom, above the phone bar.
  final Widget? statusBar;

  /// The main window's notices; the frame makes a queue of its own when null. [ShellNotices.of]
  /// finds it below the frame.
  final ShellNotices? notices;

  /// Over the frame, under its sheets and drawer (a floating panel of the app's own). As large as the frame, or where its
  /// [Positioned] says when that is the widget given here; one further down needs a [Stack] of its own.
  final Widget? over;

  /// Reaches the frame from above it.
  final ShellFrameController? controller;

  /// Puts the app's own inherited widgets around what a panel's window shows, under the window's own
  /// `Overlay`: a window is not below them. Given the frame's context, where they can be read; it is asked again
  /// when what it read there changes. The theme, the words, the localizations and the direction are
  /// there already.
  final Widget Function(BuildContext context, Widget child)? wrapWindow;

  /// How many sections the phone bar shows before More.
  final int phoneBarCount;

  /// The side pane's width before the person changes it.
  final double sideWidth;

  /// How far an arrow key moves a divider of the frame's, in logical pixels; four times as far with
  /// Shift.
  final double dividerStep;

  /// Whether the drawer of a section that has a side pane holds the icon rail beside the pane, which
  /// then has the whole height, rather than the labelled rail above it.
  final bool drawerIcons;

  /// Whether the narrow rail has each section's name under its icon ([SectionRail.named]).
  final bool railNames;

  /// Whether text in the frame can be selected and copied: nowhere in it where false. Where true, in every section and
  /// panel that does not say otherwise ([AppSection.selectableText], [ShellPanel.selectableText]) and in the bars.
  final bool selectableText;

  /// The keys of the frame's [ResizeDivider]s: beside the side pane, and beside the panel in [slot].
  static const Key sideDividerKey = ValueKey('side divider');
  static Key panelDividerKey(PanelSlot slot) =>
      ValueKey('${slot.name} panel divider');

  /// The key of the bar shown on a phone, for a test to find it and its entries; the selected one says so in its semantics.
  static const Key phoneBarKey = ValueKey('shell phone bar');

  /// What the frame above [context] does.
  static ShellFrameControl of(BuildContext context) {
    final scope = InheritedModel.inheritFrom<_FrameScope>(
      context,
      aspect: _Reads.control,
    );
    assert(scope != null, 'no ShellFrame above this widget');
    return scope!.state;
  }

  /// The work area of the frame above [context] (right of the rail, between the bars), in the
  /// coordinates of the frame's [over] slot.
  static Rect areaOf(BuildContext context) {
    final scope = context.dependOnInheritedWidgetOfExactType<_AreaScope>();
    assert(scope != null, 'no ShellFrame above this widget');
    return scope!.area;
  }

  @override
  State<ShellFrame> createState() => _ShellFrameState();
}

/// A panel: the section that gives it, or null for the frame's own, and its slot.
typedef _PanelId = ({String? section, PanelSlot slot});

/// A window asked inside a frame, and what the layout had been told about its slot by then.
final class _Waiting {
  _Waiting(this.told);
  final int told;
}

class _ShellFrameState extends State<ShellFrame>
    implements ShellFrameControl, ArrowFrame {
  final _scaffold = GlobalKey<ScaffoldState>();
  final _navigator = GlobalKey<NavigatorState>();
  final _mainKey = GlobalKey(debugLabel: 'main');
  final _sideKey = GlobalKey(debugLabel: 'side');
  final _dockKey = GlobalKey(debugLabel: 'dock');
  // Whether a dock alone at the bottom has any height: as shown, and as last laid out.
  bool _dockDraws = true, _dockDrew = true;
  final _stackKey = GlobalKey(debugLabel: 'frame');
  final _workKey = GlobalKey(debugLabel: 'work');
  final _overBarKey = GlobalKey(debugLabel: 'bar over');
  final _noticeKey = GlobalKey(debugLabel: 'notice');
  final _bodyKeys = <_PanelId, GlobalKey>{};
  // A panel's bar and buttons keep their state and the focus from one placement to another.
  final _viewKeys = <_PanelId, GlobalKey>{};
  // Takes the focus nothing else has at start, so that shortcuts bound above the frame work at once.
  final _rootNode = FocusNode(debugLabel: 'frame', skipTraversal: true);
  final _railKey = GlobalKey(debugLabel: 'rail');
  late final _routes = FocusingRoutes(_routesChanged);
  // Tells what is drawn elsewhere (a panel's window, a sheet, a dialog) that the frame was built again.
  final _changes = ValueNotifier(0);

  ShellNotices? _ownNotices;
  ShellNotices get _notices =>
      widget.notices ?? (_ownNotices ??= ShellNotices());

  final _shown = <String>{};
  String? _lastShown;
  ShellForm _form = ShellForm.labelledRail;
  double _width = 0, _height = 0;
  bool _sized = false;
  PanelFocus _focus = PanelFocus.none;
  (String?, PanelFocus, PanelPlacement?, PanelPlacement?)? _arranged;
  bool _measuring = false;
  Rect _area = Rect.zero;
  double? _overHeight;

  // Panels out in a window, and the placement each had before it went.
  final _out = <_PanelId, AppWindowHandle>{};
  // Those whose window is being made.
  final _opening = <_PanelId>{};
  final _openAfterFrame = <_PanelId, _Waiting>{};
  final _before = <_PanelId, PanelPlacement?>{};
  // Panels whose window is open and whose body is still in the frame, for the one frame in which what
  // a field of it has in the frame's overlay goes.
  final _leaving = <_PanelId>{};
  // Panels that were shown and stay built.
  final _keptPanels = <_PanelId>{};
  final _wasOpen = <PanelSlot, bool>{};
  // Panels remembered as open that this frame keeps from covering a narrow window.
  final _held = <PanelSlot>{};

  @override
  void initState() {
    super.initState();
    widget.controller?._frame = this;
    _noteOpen();
    widget.layout.addListener(_layoutChanged);
    FocusManager.instance.addListener(_focusMoved);
    // Every Navigator autofocuses its own node, so the frame's would hold the focus at start and the
    // first Tab would land in the main view. Autofocus is applied in a microtask after the frame.
    SchedulerBinding.instance.addPostFrameCallback((_) {
      scheduleMicrotask(() {
        final node = _navigator.currentState?.focusNode;
        if (mounted && node != null && node.hasPrimaryFocus) {
          _rootNode.requestFocus();
        }
      });
    });
  }

  @override
  void didUpdateWidget(ShellFrame old) {
    super.didUpdateWidget(old);
    if (old.controller != widget.controller) {
      if (old.controller?._frame == this) old.controller?._frame = null;
      widget.controller?._frame = this;
    }
    if (old.layout != widget.layout) {
      old.layout.removeListener(_layoutChanged);
      _held
        ..forEach(old.layout.leaveHeld)
        ..clear();
      widget.layout.addListener(_layoutChanged);
      _noteOpen();
    }
    if (old.sections != widget.sections) {
      final ids = {for (final each in widget.sections) each.id};
      _lastIn.removeWhere((id, _) => !ids.contains(id));
    }
    if (old.notices != widget.notices && widget.notices != null) {
      _ownNotices?.dispose();
      _ownNotices = null;
    }
  }

  bool get _scaffoldOpen => _scaffold.currentState?.isDrawerOpen ?? false;
  bool get _drawerOpen => hasNavigation && _scaffoldOpen;

  /// An empty drawer in place of one that is open and has nothing to hold any more (a wider window,
  /// a section with no side pane), closed after the frame: a drawer taken away while open leaves its
  /// step for the back key behind.
  Widget? _leavingDrawer() {
    if (!_scaffoldOpen) return null;
    SchedulerBinding.instance.addPostFrameCallback((_) {
      if (mounted && !hasNavigation) _scaffold.currentState?.closeDrawer();
    });
    return FrameDrawer(width: drawerWidth(_width));
  }

  /// Whether [context] may be asked for what is above it. A frame leaving the tree is still [mounted] for the rest of that turn, while
  /// what it carries elsewhere (a dialog, a panel's window) may be built again.
  bool _placed = true;

  @override
  void deactivate() {
    _placed = false;
    super.deactivate();
  }

  @override
  void activate() {
    super.activate();
    _placed = true;
  }

  @override
  void dispose() {
    if (widget.controller?._frame == this) widget.controller?._frame = null;
    widget.layout.removeListener(_layoutChanged);
    _held.forEach(widget.layout.leaveHeld);
    final out = [..._out.values];
    _out.clear();
    for (final window in out) {
      window.close();
    }
    _ownNotices?.dispose();
    _changes.dispose();
    _keys?.frames.remove(this);
    _inRail.dispose();
    FocusManager.instance.removeListener(_focusMoved);
    _sectionTakesBack.dispose();
    _rootNode.dispose();
    super.dispose();
  }

  /// [child], drawn elsewhere than in the frame, with what [ShellFrame.of] finds.
  Widget _carry(Widget child) => ListenableBuilder(
    listenable: _changes,
    builder: (_, child) {
      if (_placed) _carried = _said;
      return _FrameScope(state: this, said: _carried, child: child!);
    },
    child: child,
  );
  Object _carried = 0;

  ShellLayout get _layout => widget.layout;

  /// Whether a panel opened or closed since the last time.
  bool _noteOpen() {
    var changed = false;
    for (final slot in PanelSlot.values) {
      final open = _layout.panelOpen(slot);
      if (_wasOpen[slot] != open) changed = true;
      _wasOpen[slot] = open;
    }
    return changed;
  }

  /// Keeps back a panel that would cover a window without having been opened on it: one remembered as open, and one beside
  /// the main view as the window narrows. One the person is in stays, and so does one whose body is not kept.
  void _holdBack({required double? widthBefore}) {
    final covers = widget.breakpoints.placementFor;
    final narrow = covers(_width) == PanelPlacement.fullScreen;
    final narrowed =
        narrow &&
        widthBefore != null &&
        covers(widthBefore) != PanelPlacement.fullScreen;
    var changed = false;
    for (final slot in PanelSlot.values) {
      if (_out.keys.any((id) => id.slot == slot)) continue;
      final fresh = _layout.takeFresh(slot);
      if (!narrow) {
        if (!_held.remove(slot)) continue;
        _layout.holdBack(slot, false);
      } else {
        if (!_layout.panelOpen(slot)) continue;
        final over = switch (_layout.panelPlacement(slot)) {
          PanelPlacement.side || PanelPlacement.hidden => false,
          _ => true,
        };
        final was = slot == PanelSlot.right ? _arranged?.$3 : _arranged?.$4;
        final left =
            narrowed &&
            was == PanelPlacement.side &&
            _slotOf(_focus) != slot &&
            (_panel(slot)?.keep ?? true) &&
            !_isIn(slot);
        if (!over || !(fresh || left)) continue;
        _held.add(slot);
        _layout.holdBack(slot, true);
      }
      changed = true;
    }
    if (!changed) return;
    // The person opened or closed nothing.
    _noteOpen();
    SchedulerBinding.instance.addPostFrameCallback((_) {
      if (mounted) _layout.tellHeld();
    });
  }

  /// Whether the focus is in the panel [slot] shows.
  bool _isIn(PanelSlot slot) {
    final panel = _viewKeys[_idOf(slot)]?.currentContext;
    var inside = false;
    FocusManager.instance.primaryFocus?.context?.visitAncestorElements((each) {
      inside = identical(each, panel);
      return !inside;
    });
    return inside;
  }

  bool _dragging = false;

  /// A step of a divider's drag: the split holds the size and the layout tells it to the app; nothing else
  /// of the frame depends on it, so the frame is not built for it.
  void _step(VoidCallback set) {
    _dragging = true;
    set();
    _dragging = false;
    _measureLater();
  }

  /// The end of a drag: the frame is built once with the size it ended at, so that a size given later, the
  /// one before the drag too, is another one to the split.
  void _stepsEnd(VoidCallback set) {
    set();
    if (mounted) setState(() {});
  }

  void _layoutChanged() {
    if (_dragging) return;
    for (final MapEntry(key: id, value: window) in [..._out.entries]) {
      final open = _layout.panelOpen(id.slot);
      final pinned = _layout.panelPlacement(id.slot);
      if (open && pinned == PanelPlacement.window) continue;
      _out.remove(id);
      _leaving.remove(id);
      _letGo(id);
      final before = _before.remove(id);
      window.close();
      if (!open && pinned == PanelPlacement.window) {
        _layout.setPanelPlacement(id.slot, before);
      }
    }
    // A panel opened while another part is alone was asked for; one closed is gone.
    if (_noteOpen()) _focus = PanelFocus.none;
    if (mounted) setState(() {});
  }

  void _routesChanged() {
    if (!mounted) return;
    if (SchedulerBinding.instance.schedulerPhase ==
        SchedulerPhase.persistentCallbacks) {
      SchedulerBinding.instance.addPostFrameCallback((_) {
        if (mounted) setState(() {});
      });
    } else {
      setState(() {});
    }
  }

  // The control.

  @override
  ShellForm get form => _form;

  List<AppSection> get _sections => widget.sections;

  /// The sections with an entry in the rail or the phone bar.
  List<AppSection> get _listed => [
    for (final each in _sections)
      if (each.listed) each,
  ];

  @override
  String? get section {
    final want = widget.section ?? _layout.section;
    for (final each in _sections) {
      if (each.id == want) return want;
    }
    return (_listed.firstOrNull ?? _sections.firstOrNull)?.id;
  }

  AppSection? get _current {
    final id = section;
    for (final each in _sections) {
      if (each.id == id) return each;
    }
    return null;
  }

  @override
  void select(String id) {
    final chosen = _sections.where((s) => s.id == id).firstOrNull;
    if (chosen != null && id != section) {
      _openAfterFrame.removeWhere((panel, _) => panel.section != null);
    }
    final onSection = widget.onSection;
    if (onSection != null) {
      onSection(id);
    } else {
      _layout.select(id);
    }
    if (_form == ShellForm.drawer && chosen?.side == null) closeNavigation();
  }

  /// All a widget can read of the frame by [ShellFrame.of]: those that did are built again as it changes.
  Object get _said => (
    _saidOf(PanelSlot.right),
    _saidOf(PanelSlot.bottom),
    form,
    section,
    canFoldRail,
    hasNavigation,
    focus,
    canOpenWindows,
  );

  Object _saidOf(PanelSlot slot) =>
      (placement(slot), pinned(slot), canOpenWindow(slot));

  bool get _hasRail =>
      _sections.where((each) => each.listed).skip(1).isNotEmpty ||
      widget.railHead != null ||
      widget.railFoot != null;

  @override
  bool get hasNavigation => switch (_form) {
    ShellForm.drawer => _hasRail || _current?.side != null,
    ShellForm.phone => _current?.side != null,
    _ => false,
  };

  @override
  void openNavigation() {
    if (hasNavigation) _scaffold.currentState?.openDrawer();
  }

  @override
  void closeNavigation() {
    if (_drawerOpen) _scaffold.currentState?.closeDrawer();
  }

  static PanelSlot? _slotOf(PanelFocus focus) => switch (focus) {
    PanelFocus.right => PanelSlot.right,
    PanelFocus.bottom => PanelSlot.bottom,
    _ => null,
  };

  bool _canTake(PanelFocus focus) {
    final slot = _slotOf(focus);
    return slot == null ||
        switch (placement(slot)) {
          PanelPlacement.side || PanelPlacement.sheet => true,
          _ => false,
        };
  }

  @override
  PanelFocus get focus => _canTake(_focus) ? _focus : PanelFocus.none;

  @override
  void setFocus(PanelFocus focus) {
    if (_focus != focus && _canTake(focus)) setState(() => _focus = focus);
  }

  ShellPanel? _panelOf(_PanelId id) {
    final right = id.slot == PanelSlot.right;
    if (id.section == null) return right ? widget.right : widget.bottom;
    for (final each in _sections) {
      if (each.id == id.section) return right ? each.right : each.bottom;
    }
    return null;
  }

  /// Which panel [slot] shows: the section's own, else the frame's.
  _PanelId _idOf(PanelSlot slot) {
    final own = (section: section, slot: slot);
    return _panelOf(own) == null ? (section: null, slot: slot) : own;
  }

  ShellPanel? _panel(PanelSlot slot) => _panelOf(_idOf(slot));

  /// Whether nothing of the panel [id] stays: the app gives it no more, or it is the panel of a
  /// section that is neither shown nor kept.
  bool _gone(_PanelId id) =>
      _panelOf(id) == null ||
      (id.section != null &&
          id.section != section &&
          !_sections.any((each) => each.id == id.section && each.keep));

  @override
  PanelPlacement? placement(PanelSlot slot) {
    if (_panel(slot) == null || !_layout.panelOpen(slot)) return null;
    if (_out.containsKey(_idOf(slot))) return PanelPlacement.window;
    final pinned = _layout.panelPlacement(slot);
    if (pinned == PanelPlacement.hidden) return null;
    // A panel remembered in a window opens none until the person asks: a browser wants a click.
    if (pinned != null && pinned != PanelPlacement.window) return pinned;
    return widget.breakpoints.placementFor(_width);
  }

  @override
  PanelPlacement? pinned(PanelSlot slot) => _layout.panelPlacement(slot);

  @override
  bool get canOpenWindows =>
      _placed && (AppWindows.maybeOf(context)?.available ?? false);

  @override
  bool canOpenWindow(PanelSlot slot) =>
      canOpenWindows && (_panel(slot)?.windowed ?? false);

  @override
  void openWindow(PanelSlot slot) => _openWindow(_idOf(slot));

  /// [openWindow] of the panel [id], which a request that waited may ask for while another section is shown.
  void _openWindow(_PanelId id) {
    if (!_placed) return;
    final slot = id.slot;
    final panel = _panelOf(id);
    final windows = AppWindows.maybeOf(context);
    if (panel == null || !panel.windowed) return;
    if (windows == null || _out.containsKey(id) || _opening.contains(id)) {
      return;
    }
    // Asked from inside a frame a desktop's window is made after it, and the body would leave this one before the window
    // is there to take it: so the whole of this waits. A browser is asked in a click, outside any frame.
    if (!kIsWeb && inFrame) {
      final told = panelTold(_layout, slot);
      if (_openAfterFrame[id]?.told == told) return;
      final request = _openAfterFrame[id] = _Waiting(told);
      afterFrame(() {
        if (!mounted || !identical(_openAfterFrame[id], request)) return;
        _openAfterFrame.remove(id);
        // Closed or placed since, or a section's own panel whose section is not the one shown.
        if (panelTold(_layout, slot) == told &&
            (id.section == null || id.section == section)) {
          _openWindow(id);
        }
      });
      return;
    }
    _openAfterFrame.remove(id);
    final pinned = _layout.panelPlacement(slot);
    AppWindowHandle? opened;
    // Making the window draws a frame, in which this may be asked again, or the window closed.
    _opening.add(id);
    try {
      opened = windows.open(
        WindowRequest(
          kind: 'panel',
          title: panel.windowTitle ?? panel.title,
          size: panel.windowSize,
          builder: (_) => PanelWindow(
            selectable: widget.selectableText,
            panel: () => mounted ? _panelOf(id) : null,
            app: () => _placed ? context : null,
            changes: _changes,
            wrap: () => widget.wrapWindow,
            carry: _carry,
            notices: () => _notices,
            bodyKey: () => _leaving.contains(id) ? null : _bodyKey(id),
            onBack: () => _out[id]?.close(),
          ),
          onClosed: () => _windowGone(id, opened),
        ),
      );
    } finally {
      _opening.remove(id);
    }
    // The shell went meanwhile, or the window was closed as it was made: the panel stays where it is.
    if (!mounted) opened?.close();
    if (!mounted || (opened?.isClosed ?? false)) return;
    if (opened == null) {
      // Shown where it was: a refusal is no choice of the person's to remember.
      if (pinned == PanelPlacement.hidden) {
        _layout.setPanelPlacement(slot, null);
      }
      _layout.setPanelOpen(slot, true);
      _sayRefused(slot, windows.lastRefusal);
      return;
    }
    if (_focus != PanelFocus.none) _focus = PanelFocus.none;
    // The layout first: a window listed while the layout has not both is closed (_layoutChanged).
    _layout
      ..setPanelPlacement(slot, PanelPlacement.window)
      ..setPanelOpen(slot, true);
    _out[id] = opened;
    _leaving.add(id);
    _letGo(id);
    SchedulerBinding.instance.addPostFrameCallback((_) {
      if (!_leaving.remove(id) || !mounted) return;
      setState(() {});
      _changes.value++;
    });
    // With another section's panel of this slot out already, what was pinned before that one.
    _before[id] = pinned == PanelPlacement.window ? _beforeOf(slot) : pinned;
    setState(() {});
  }

  void _sayRefused(PanelSlot slot, WindowRefusal? why) {
    final words = ShellWords.of(context);
    final notices = _notices;
    notices.show(
      words.windowRefused(why),
      kind: NoticeKind.warning,
      action: why == WindowRefusal.blocked
          ? NoticeAction(
              label: words.tryAgain,
              onPressed: () {
                // First, or a second refusal is the same notice as this one, and goes with it.
                notices.dismiss();
                if (mounted) openWindow(slot);
              },
            )
          : null,
    );
  }

  /// Takes the focus from the body of the panel [id] before it moves to another view: the handles and the
  /// menu a field of it has in this one's overlay are tied to where the field is, and go with the focus.
  void _letGo(_PanelId id) {
    final body = _bodyKeys[id]?.currentContext;
    final focused = FocusManager.instance.primaryFocus;
    if (body == null || focused?.context == null) return;
    var inside = false;
    focused!.context!.visitAncestorElements((each) {
      inside = identical(each, body);
      return !inside;
    });
    if (inside) focused.unfocus();
    if (!kIsWeb) return;
    // A browser's engine keeps the form it made for a field, by the field, in the page of the window it
    // was first typed in, and gives it back there: typing would go to that window. Forgotten, one is
    // made in the new window.
    SchedulerBinding.instance.addPostFrameCallback((_) {
      TextInput.finishAutofillContext(shouldSave: false);
    });
  }

  PanelPlacement? _beforeOf(PanelSlot slot) {
    for (final MapEntry(key: id, value: before) in _before.entries) {
      if (id.slot == slot) return before;
    }
    return null;
  }

  void _windowGone(_PanelId id, AppWindowHandle? window) {
    if (window == null || !identical(_out[id], window)) return;
    _out.remove(id);
    _leaving.remove(id);
    if (mounted) _letGo(id);
    final before = _before.remove(id);
    if (!mounted) return;
    // The placement is the slot's: it stays `window` while another section's panel is out.
    if (!_out.keys.any((each) => each.slot == id.slot)) {
      _layout.setPanelPlacement(id.slot, before);
    }
    setState(() {});
  }

  @override
  void place(PanelSlot slot, PanelPlacement? placement) {
    final id = _idOf(slot);
    final window = _out.remove(id);
    _leaving.remove(id);
    if (window != null) _letGo(id);
    _before.remove(id);
    window?.close();
    _layout.setPanelPlacement(slot, placement);
    setState(() {});
  }

  @override
  void closePanel(PanelSlot slot) => _layout.setPanelOpen(slot, false);

  // Back: the drawer, a sheet or a full-screen panel, then a route in the frame.

  List<PanelSlot> get _overlaid => [
    for (final slot in PanelSlot.values)
      if (slot != _slotOf(focus))
        if (placement(slot)
            case PanelPlacement.sheet || PanelPlacement.fullScreen)
          slot,
  ];

  // Whether something in the section shown takes back itself (a `PopScope`, a `BackHandler`, an open menu): the navigator
  // tells of it, and only the frame's own taking is built again for it.
  final _sectionTakesBack = ValueNotifier(false);

  bool get _nestedCanPop =>
      _sectionTakesBack.value || (_navigator.currentState?.canPop() ?? false);

  bool _navigationTold(NavigationNotification told) {
    _sectionTakesBack.value = told.canHandlePop;
    return false;
  }

  // Whether Back here does more than go a step in the section shown, which the browser's Back goes past by the address.
  bool _holdsBack() {
    final navigator = _navigator.currentState;
    if (_drawerOpen || _overlaid.isNotEmpty || (navigator?.canPop() ?? false)) {
      return true;
    }
    final top = topRoute(navigator);
    return top != null && holdsBack(top);
  }

  void _back() {
    if (_drawerOpen) {
      closeNavigation();
    } else if (_overlaid case [..., final top]) {
      closePanel(top);
    } else if (_nestedCanPop) {
      unawaited(_navigator.currentState?.maybePop());
    }
  }

  // Measuring: the work area for `over`, and the height of a bar that lies over the sections.

  void _measureLater() {
    if (_measuring) return;
    _measuring = true;
    SchedulerBinding.instance.addPostFrameCallback((_) {
      _measuring = false;
      if (!mounted) return;
      final stack = _stackKey.currentContext?.findRenderObject();
      final work = _workKey.currentContext?.findRenderObject();
      var area = _area;
      if (stack is RenderBox &&
          work is RenderBox &&
          stack.hasSize &&
          work.hasSize &&
          work.attached) {
        area = work.localToGlobal(Offset.zero, ancestor: stack) & work.size;
      }
      final bar = _overBarKey.currentContext?.findRenderObject();
      final over = bar is RenderBox && bar.hasSize ? bar.size.height : null;
      if (area != _area || (over != null && over != _overHeight)) {
        setState(() {
          _area = area;
          _overHeight = over ?? _overHeight;
        });
      }
    });
  }

  /// Gives the focus back to what had it when a part moves (to the whole work area, to a sheet) and
  /// is shown on: the place it leaves is closed to the focus before it is in the new one.
  void _holdFocus() {
    final before = _arranged;
    final now = _arranged = (
      section,
      focus,
      placement(PanelSlot.right),
      placement(PanelSlot.bottom),
    );
    if (before == null || before == now || before.$1 != now.$1) return;
    // A panel that opens or closes may take the focus, or lose it, for good.
    if ((before.$3 == null) != (now.$3 == null) ||
        (before.$4 == null) != (now.$4 == null)) {
      return;
    }
    final node = FocusManager.instance.primaryFocus;
    if (node == null || !_rootNode.descendants.contains(node)) return;
    // What the frame's build takes the focus from is told in a microtask after it.
    SchedulerBinding.instance.addPostFrameCallback((_) {
      scheduleMicrotask(() {
        if (!mounted || node.hasPrimaryFocus || !node.canRequestFocus) return;
        if (_rootNode.descendants.contains(node)) node.requestFocus();
      });
    });
  }

  // Arrows: into the section, and out of its scope to what is around it.

  ArrowKeysState? _keys;

  /// What had the focus last in each section, where arrows are all there is.
  final _lastIn = <String, WeakReference<FocusNode>>{};

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    final keys = ArrowKeys.of(context);
    if (keys == _keys) return;
    _keys?.frames.remove(this);
    _keys = keys;
    keys?.frames.add(this);
  }

  Iterable<FocusNode> _under(GlobalKey key) {
    final part = key.currentContext;
    return _rootNode.traversalDescendants.where(
      (node) => part != null && _isBelow(node.context, part),
    );
  }

  static bool _isBelow(BuildContext? context, BuildContext above) {
    var below = false;
    context?.visitAncestorElements((each) {
      below = identical(each, above);
      return !below;
    });
    return below;
  }

  void _focusMoved() {
    if (!(_keys?.arrows ?? false)) return;
    final node = FocusManager.instance.primaryFocus;
    final work = _workKey.currentContext;
    if (section case final shown? when node != null && work != null) {
      if (node is! FocusScopeNode && _isBelow(node.context, work)) {
        _lastIn[shown] = WeakReference(node);
      }
    }
  }

  bool get _covered => _drawerOpen || _overlaid.isNotEmpty;

  @override
  bool begins(FocusNode from) =>
      (from == _rootNode ||
          from is FocusScopeNode && _rootNode.ancestors.contains(from) ||
          // Something of its own that is hidden, or closed.
          !from.canRequestFocus && from.ancestors.contains(_rootNode)) &&
      isInFront(context) &&
      (_covered ? _enterOver() : _enter() || lost());

  @override
  bool lost() {
    // Under a page over the whole app nothing here is seen.
    if (!isInFront(context)) return false;
    if (_covered) return _enterOver();
    final entry =
        entryOf(_under(_railKey)) ?? entryOf(_rootNode.traversalDescendants);
    entry?.requestFocus();
    return entry != null;
  }

  static bool _isInDrawer(FocusNode node) {
    final drawer = node.context?.findAncestorWidgetOfExactType<FrameDrawer>();
    return drawer != null;
  }

  /// Into the drawer, or the panel that lies over the others.
  bool _enterOver() {
    final entry = entryOf(
      _drawerOpen
          ? _rootNode.traversalDescendants.where(_isInDrawer)
          : _under(_viewKeys[_idOf(_overlaid.last)]!),
    );
    entry?.requestFocus();
    return entry != null;
  }

  /// Into the section: where it was left, else what is in front in the main view, else what is beside that. Text alone takes the focus where
  /// it can be scrolled.
  bool _enter() {
    final scope = _front;
    final entry =
        entryOf(_under(_workKey), last: _lastIn[section]?.target, only: true) ??
        entryOf(scope?.traversalDescendants ?? const []) ??
        entryOf(_under(_mainKey)) ??
        entryOf(_under(_workKey)) ??
        (scope != null && scrolls(scope.context!) ? scope : null);
    entry?.requestFocus();
    return entry != null;
  }

  /// The innermost scope of the main view that had the focus last: a sheet over the section, a detail over its list.
  FocusScopeNode? get _front {
    FocusScopeNode? front;
    for (final node in _rootNode.descendants) {
      if (node is! FocusScopeNode || node.context == null) continue;
      final route = ModalRoute.of(node.context!);
      if (route?.navigator != _navigator.currentState || !route!.isCurrent) {
        continue;
      }
      // What is around another comes after it.
      front = node;
    }
    for (;;) {
      final within = front?.focusedChild;
      if (within is! FocusScopeNode) return front;
      front = within;
    }
  }

  /// Off the rail's end, unless more of the rail lies there. Up and down stay in the rail, then go to the bars: a rail that
  /// opened lies over the section.
  bool _offRail(TraversalDirection direction) {
    if (_covered) return false;
    if (direction == TraversalDirection.up ||
        direction == TraversalDirection.down) {
      final from = FocusManager.instance.primaryFocus!;
      final work = _under(_workKey).toSet();
      final beside = _rootNode.traversalDescendants.where(
        (node) => node != from && !work.contains(node),
      );
      final to =
          nearestSeen(
            from,
            _under(_railKey).where((node) => node != from),
            direction,
          ) ??
          nearestSeen(from, beside, direction) ??
          nearestScrolledAway(from, beside, direction);
      to?.requestFocus();
      return to != null;
    }
    if (alongOf(context, direction) != 1) return false;
    final from = FocusManager.instance.primaryFocus!.rect;
    final more = _under(_railKey).any((node) {
      final at = node.rect;
      final beyond = direction == TraversalDirection.right
          ? at.left >= from.right
          : at.right <= from.left;
      return beyond && at.top < from.bottom && at.bottom > from.top;
    });
    return !more && _enter();
  }

  /// The keys are in the rail.
  final _inRail = ValueNotifier(false);

  /// Whether the rail of icons says its names while the keys are in it, over the section, which stays as wide as it is. Not one
  /// the person folded.
  bool _railOpens(BuildContext context) =>
      _form == ShellForm.iconRail &&
      !widget.railNames &&
      _layout.railLabelled == null &&
      ShellReach.of(context).steering == Steering.arrows;

  bool _outOf(TraversalDirection direction) =>
      !_covered && _keys!.goOut(direction, within: _rootNode);

  bool _low = false;

  /// [byWidth], or the rail the person chose in its place. A low window keeps the narrow one, and the
  /// choice comes back with the height.
  ShellForm _formOf(ShellForm byWidth) {
    final labelled = _layout.railLabelled;
    if (labelled == null || !_railIn(byWidth)) return byWidth;
    if (labelled) return _low ? byWidth : ShellForm.labelledRail;
    return ShellForm.iconRail;
  }

  static bool _railIn(ShellForm form) =>
      form == ShellForm.iconRail || form == ShellForm.labelledRail;

  @override
  bool get canFoldRail => _hasRail && _railIn(_form) && !_low;

  @override
  void toggleRail() {
    if (canFoldRail) {
      _layout.setRailLabelled(_form != ShellForm.labelledRail);
    }
  }

  // Building.

  Widget _region(double order, Widget child) => FocusTraversalOrder(
    order: NumericFocusOrder(order),
    child: FocusTraversalGroup(child: ArrowEdge(child: child)),
  );

  Widget _rail({required bool labelled}) => SectionRail(
    sections: _listed,
    selected: section ?? '',
    onSelect: select,
    labelled: labelled,
    named: widget.railNames,
    head: widget.railHead,
    foot: widget.railFoot,
  );

  Widget? _sideView() {
    final current = _current;
    final side = current?.side;
    if (current == null || side == null) return null;
    return KeyedSubtree(
      key: _sideKey,
      child: KeyedSubtree(
        key: ValueKey(current.id),
        child: PartText(
          selectable: current.selectableText,
          child: Builder(builder: side),
        ),
      ),
    );
  }

  // A route's barrier hides from a screen reader what was painted before it, up to the nearest
  // container: without one of its own the main view would silence the bars, the rail and the side pane.
  Widget _mainView() => Semantics(
    key: _mainKey,
    container: true,
    explicitChildNodes: true,
    child: NotificationListener<NavigationNotification>(
      onNotification: _navigationTold,
      child: Navigator(
        key: _navigator,
        // The first route would take the focus from the top bar at start; a route pushed later takes
        // it (_Routes).
        requestFocus: false,
        observers: [_routes],
        onGenerateRoute: (settings) => PageRouteBuilder<void>(
          settings: settings,
          transitionDuration: Duration.zero,
          reverseTransitionDuration: Duration.zero,
          pageBuilder: (_, _, _) => const _Sections(),
        ),
      ),
    ),
  );

  GlobalKey _bodyKey(_PanelId id) => _bodyKeys.putIfAbsent(
    id,
    () => GlobalKey(debugLabel: '${id.section ?? ''} ${id.slot.name} panel'),
  );

  Widget _panelView(PanelSlot slot) {
    final id = _idOf(slot);
    return PanelView(
      // Another section's panel in the same slot is another panel.
      key: _viewKeys.putIfAbsent(
        id,
        () => GlobalKey(debugLabel: '${id.section ?? ''} ${id.slot.name} view'),
      ),
      panel: _panelOf(id)!,
      bodyKey: _bodyKey(id),
      controls: LayoutControls(
        slot: slot,
        items: _panelOf(id)!.menu,
        shortcuts: _panelOf(id)!.shortcuts,
      ),
    );
  }

  /// The bodies of the panels that were shown and are not now, at their size, out of sight.
  List<Widget> _keptBodies() {
    final drawn = <_PanelId>{};
    for (final slot in PanelSlot.values) {
      if (placement(slot) case final at? when at != PanelPlacement.window) {
        drawn.add(_idOf(slot));
      }
    }
    _keptPanels
      ..addAll(drawn)
      ..removeWhere(
        (id) =>
            _gone(id) ||
            (_out.containsKey(id) && !_leaving.contains(id)) ||
            (!drawn.contains(id) &&
                !_leaving.contains(id) &&
                !_panelOf(id)!.keep),
      );
    _bodyKeys.removeWhere(
      (id, _) => !_keptPanels.contains(id) && !_out.containsKey(id),
    );
    _viewKeys.removeWhere((id, _) => !drawn.contains(id));
    return [
      for (final id in _keptPanels)
        if (!drawn.contains(id)) _keptBody(id, _panelOf(id)!),
    ];
  }

  /// The size a panel out of sight is laid out at: what it would have if it were shown now.
  double _keptSize(_PanelId id, ShellPanel panel) {
    final size = _layout.panelSize(id.slot) ?? panel.size;
    final right = id.slot == PanelSlot.right;
    final frame = right ? _width : _height;
    final most = math.min(panel.maxSize, panel.maxShare * frame);
    final at = switch (_layout.panelPlacement(id.slot)) {
      final pinned?
          when pinned != PanelPlacement.window &&
              pinned != PanelPlacement.hidden =>
        pinned,
      _ => widget.breakpoints.placementFor(_width),
    };
    return switch (at) {
      PanelPlacement.fullScreen => frame,
      PanelPlacement.sheet => sheetSize(id.slot, size, frame),
      _ => size.clamp(math.min(panel.minSize, most), most),
    };
  }

  Widget _keptBody(_PanelId id, ShellPanel panel) {
    final size = _keptSize(id, panel);
    final right = id.slot == PanelSlot.right;
    return PositionedDirectional(
      key: ValueKey(id),
      start: right ? null : 0,
      end: 0,
      top: right ? 0 : null,
      bottom: 0,
      width: right ? size : null,
      height: right ? null : size,
      child: InFront(
        shown: false,
        child: KeyedSubtree(
          key: _bodyKey(id),
          child: Moved(child: panelBody(panel)),
        ),
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    // A panel's window takes these from the frame: read here so that a change builds the frame, and
    // tell what is elsewhere after the frame (they are not below it, so not during its build).
    Theme.of(context);
    Directionality.of(context);
    ShellWords.of(context);
    SchedulerBinding.instance.addPostFrameCallback((_) {
      if (!mounted) return;
      for (final MapEntry(key: id, value: window) in [..._out.entries]) {
        if (_gone(id)) window.close();
      }
      _changes.value++;
    });
    return _build(context);
  }

  Widget _build(BuildContext context) =>
      PartsOff(off: !widget.selectableText, child: _noticed(context));

  Widget _noticed(BuildContext context) => ShellNoticesScope(
    notices: _notices,
    child: Focus(
      focusNode: _rootNode,
      includeSemantics: false,
      child: LayoutBuilder(
        builder: (context, box) {
          // GTK draws a window's first frame at 1x1, before the window has its size: no bar fits, and
          // the form would be a phone's for that frame.
          if (!_sized && (box.maxWidth <= 1 || box.maxHeight <= 1)) {
            return const SizedBox.expand();
          }
          final widthBefore = _sized ? _width : null;
          _sized = true;
          _width = box.maxWidth;
          _height = box.maxHeight;
          _holdBack(widthBefore: widthBefore);
          _low = MediaQuery.sizeOf(context).height < widget.breakpoints.short;
          _form = _formOf(
            widget.breakpoints.formFor(
              box.maxWidth,
              MediaQuery.sizeOf(context).height,
            ),
          );
          final shown = section;
          if (shown != null) _shown.add(shown);
          for (final each in _sections) {
            if (!each.keep && each.id != shown) _shown.remove(each.id);
          }
          if (shown != _lastShown) {
            if (_lastShown != null) {
              SchedulerBinding.instance.addPostFrameCallback((_) {
                _navigator.currentState?.popUntil((route) => route.isFirst);
              });
            }
            _lastShown = shown;
          }
          _measureLater();
          _holdFocus();
          return _FrameScope(
            state: this,
            said: _said,
            child: _FrameCarrier(
              state: this,
              child: ValueListenableBuilder(
                valueListenable: _sectionTakesBack,
                builder: (_, _, child) => BackTaker(
                  takes: _drawerOpen || _overlaid.isNotEmpty || _nestedCanPop,
                  holdsUnder: _holdsBack,
                  onBack: _back,
                  child: child!,
                ),
                child: FocusTraversalGroup(
                  policy: OrderedTraversalPolicy(),
                  child: _AreaScope(
                    area: _area,
                    // A bar or a strip may grow without the frame being built.
                    child: NotificationListener<SizeChangedLayoutNotification>(
                      onNotification: (_) {
                        _measureLater();
                        return false;
                      },
                      child: ArrowEdge(
                        after: _outOf,
                        child: _scaffoldFor(context),
                      ),
                    ),
                  ),
                ),
              ),
            ),
          );
        },
      ),
    ),
  );

  Widget _scaffoldFor(BuildContext context) {
    final tokens = LookTokens.of(context);
    final side = _sideView();
    final icons = widget.drawerIcons && side != null;
    final drawer = hasNavigation
        ? FrameDrawer(
            width: drawerWidth(_width, beside: icons),
            rail: _form == ShellForm.drawer && _hasRail
                ? _rail(labelled: !icons)
                : null,
            side: side,
            beside: icons,
          )
        : _leavingDrawer();
    final overlaid = _overlaid;
    final fullScreen = overlaid.any(
      (slot) => placement(slot) == PanelPlacement.fullScreen,
    );
    // What lies under a sheet keeps its place but takes no focus; under a full-screen panel it is
    // not drawn either. The rest stays built, so nothing of it starts again.
    final under = [
      _body(context, side),
      if (widget.over case final over?)
        _region(4.5, Stack(fit: StackFit.expand, children: [over])),
    ];
    return Scaffold(
      key: _scaffold,
      backgroundColor: tokens.bg,
      drawer: drawer,
      onDrawerChanged: (_) => setState(() {}),
      body: SafeArea(
        top: false,
        bottom: false,
        child: Stack(
          key: _stackKey,
          fit: StackFit.expand,
          children: [
            for (final part in under)
              InFront(
                shown: !fullScreen,
                focusable: overlaid.isEmpty,
                child: part,
              ),
            for (final slot in overlaid)
              _region(
                slot == PanelSlot.right ? 5 : 6,
                placement(slot) == PanelPlacement.sheet
                    ? PanelSheet(
                        slot: slot,
                        atStart: _atStart(slot),
                        size: _layout.panelSize(slot) ?? _panel(slot)!.size,
                        onClose: () => closePanel(slot),
                        child: _panelView(slot),
                      )
                    : PanelFullScreen(
                        onClose: () => closePanel(slot),
                        child: _panelView(slot),
                      ),
              ),
          ],
        ),
      ),
    );
  }

  Widget _body(BuildContext context, Widget? side) {
    final form = _form;
    final over = widget.topBarOver.contains(form) && widget.topBar != null;
    final bottoms = _bottoms(context);
    final top = [
      if (widget.topBar case final bar?)
        _region(1, SafeArea(bottom: false, child: PartText(child: bar))),
      if (widget.strips.isNotEmpty)
        _region(
          1.5,
          _Unpad(
            top: widget.topBar != null,
            child: SafeArea(
              bottom: false,
              child: PartText(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: widget.strips,
                ),
              ),
            ),
          ),
        ),
    ];
    final middle = _Unpad(
      top: top.isNotEmpty && !over,
      bottom:
          bottoms.isNotEmpty &&
          (bottoms.length > 1 || widget.dock == null || _dockDraws),
      child: _middle(context, side),
    );
    if (!over) {
      return Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          ...top,
          Expanded(child: middle),
          ...bottoms,
        ],
      );
    }
    final height =
        _overHeight ??
        MediaQuery.paddingOf(context).top + ShellLook.of(context).barHeight;
    return Stack(
      fit: StackFit.expand,
      children: [
        Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Expanded(
              child: _UnderBar(height: height, child: middle),
            ),
            ...bottoms,
          ],
        ),
        Positioned(
          top: 0,
          left: 0,
          right: 0,
          child: SizeChangedLayoutNotifier(
            child: Column(
              key: _overBarKey,
              mainAxisSize: MainAxisSize.min,
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: top,
            ),
          ),
        ),
      ],
    );
  }

  List<Widget> _bottoms(BuildContext context) {
    final bar = _phoneBar(context);
    final parts = [
      if (widget.dock case final dock?)
        _region(
          8,
          KeyedSubtree(
            key: _dockKey,
            child: PartText(child: dock),
          ),
        ),
      if (widget.statusBar case final status?)
        _region(9, PartText(child: status)),
      ?bar,
    ];
    // A dock alone at the bottom that draws nothing leaves the edge to the sections.
    final alone = widget.dock != null && parts.length == 1;
    return [
      for (final (index, part) in parts.indexed)
        _Unpad(
          top: true,
          bottom: index < parts.length - 1,
          child: index < parts.length - 1
              ? part
              : alone
              ? SafeArea(
                  top: false,
                  bottom: false,
                  child: Builder(
                    builder: (context) => _ClearBelow(
                      room: MediaQuery.paddingOf(context).bottom,
                      laid: _dockLaid,
                      child: _Unpad(top: false, bottom: true, child: part),
                    ),
                  ),
                )
              : SafeArea(top: false, child: part),
        ),
    ];
  }

  void _dockLaid(bool draws) {
    _dockDrew = draws;
    if (draws == _dockDraws) return;
    // Told during layout: the sections are padded anew in the next frame.
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted && _dockDrew != _dockDraws) {
        setState(() => _dockDraws = _dockDrew);
      }
    });
  }

  Widget? _phoneBar(BuildContext context) {
    if (_form != ShellForm.phone || !_hasRail) return null;
    final extra = widget.railHead != null || widget.railFoot != null;
    final (:bar, :rest) = phoneBarSplit(
      _listed,
      widget.phoneBarCount,
      extra: extra,
    );
    final more = rest.isNotEmpty || extra;
    final shown = section;
    return _region(
      10,
      PhoneBar(
        key: ShellFrame.phoneBarKey,
        sections: bar,
        selected: shown,
        onSelect: select,
        moreSelected: rest.any((s) => s.id == shown),
        moreBadges: [for (final s in rest) ?s.badge],
        onMore: more
            ? () => showMoreSheet(
                context,
                rest: rest,
                selected: shown,
                onSelect: select,
                carry: _carry,
                head: widget.railHead,
                foot: widget.railFoot,
              )
            : null,
      ),
    );
  }

  Widget _middle(BuildContext context, Widget? side) {
    final form = _form;
    final tokens = LookTokens.of(context);
    final beside = form == ShellForm.iconRail || form == ShellForm.labelledRail;
    final railShown = _hasRail && beside;
    final opens = railShown && _railOpens(context);
    Widget rail({required bool labelled}) => _region(
      2,
      SafeArea(
        left: false,
        right: false,
        child: ArrowEdge(
          key: _railKey,
          before: _offRail,
          child: Focus(
            canRequestFocus: false,
            skipTraversal: true,
            includeSemantics: false,
            onFocusChange: (has) => _inRail.value = has,
            child: _rail(labelled: labelled),
          ),
        ),
      ),
    );
    final divider = VerticalDivider(
      width: 1,
      thickness: 1,
      color: tokens.border,
    );
    return Stack(
      fit: StackFit.expand,
      children: [
        Row(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            if (opens)
              SizedBox(width: ShellLook.of(context).iconRailWidth + 1)
            else if (railShown) ...[
              rail(labelled: form == ShellForm.labelledRail),
              divider,
            ],
            Expanded(
              child: SizeChangedLayoutNotifier(
                child: KeyedSubtree(
                  key: _workKey,
                  child: _work(context, beside ? side : null),
                ),
              ),
            ),
          ],
        ),
        if (opens)
          PositionedDirectional(
            start: 0,
            top: 0,
            bottom: 0,
            child: Row(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                ValueListenableBuilder(
                  valueListenable: _inRail,
                  builder: (_, inRail, _) => rail(labelled: inRail),
                ),
                divider,
              ],
            ),
          ),
        if (!_bottomBeside) _noticeView(),
      ],
    );
  }

  /// Whether the bottom panel lies under the main view, where a notice would cover it.
  bool get _bottomBeside =>
      placement(PanelSlot.bottom) == PanelPlacement.side &&
      focus == PanelFocus.none;

  Widget _noticeView() => Positioned(
    left: 0,
    right: 0,
    bottom: 0,
    child: _region(
      7,
      NoticePlace(
        key: _noticeKey,
        notices: _notices,
        below: widget.over != null,
        under: _overlaid.isNotEmpty || _drawerOpen,
      ),
    ),
  );

  bool _atStart(PanelSlot slot) =>
      slot == PanelSlot.right && (_panel(slot)?.atStart ?? false);

  Widget _work(BuildContext context, Widget? side) {
    final words = ShellWords.of(context);
    final current = _current;
    final focus = this.focus;
    final main = _mainView();
    const placeholder = SizedBox.expand();
    final showSide =
        side != null && current != null && !_layout.sideCollapsed(current.id);
    final rightSide = placement(PanelSlot.right) == PanelPlacement.side;
    final bottomSide = placement(PanelSlot.bottom) == PanelPlacement.side;

    Widget split(PanelSlot slot, Widget first) {
      final panel = _panel(slot)!;
      final mine = slot == PanelSlot.right
          ? PanelFocus.right
          : PanelFocus.bottom;
      final vertical = slot == PanelSlot.bottom;
      final atStart = _atStart(slot);
      final beside = _region(
        vertical
            ? 6
            : atStart
            ? 2.5
            : 5,
        focus == mine
            ? placeholder
            : vertical
            ? _Unpad(top: true, child: _panelView(slot))
            : _panelView(slot),
      );
      final rest = vertical ? _Unpad(bottom: true, child: first) : first;
      return SplitPane(
        axis: vertical ? Axis.vertical : Axis.horizontal,
        sized: atStart ? SplitPart.first : SplitPart.second,
        first: atStart ? beside : rest,
        second: atStart ? rest : beside,
        size: _layout.panelSize(slot) ?? panel.size,
        defaultSize: panel.size,
        minSize: panel.minSize,
        maxSize: math.min(
          panel.maxSize,
          panel.maxShare * (vertical ? _height : _width),
        ),
        otherMin: 120,
        label: words.resizePanel(panel.title),
        dividerKey: ShellFrame.panelDividerKey(slot),
        step: widget.dividerStep,
        onReset: () => _layout.setPanelSize(slot, null),
        onChanged: (size) => _step(() => _layout.setPanelSize(slot, size)),
        onEnd: (size) =>
            _stepsEnd(() => _layout.setPanelSize(slot, size, keep: true)),
      );
    }

    // The notice lies over what the bottom panel lies under.
    Widget overBottom(Widget first) => !bottomSide
        ? first
        : split(
            PanelSlot.bottom,
            _bottomBeside
                ? Stack(fit: StackFit.expand, children: [first, _noticeView()])
                : first,
          );
    final underMain = _panel(PanelSlot.bottom)?.underMain ?? false;
    Widget mainPart = _region(4, focus == PanelFocus.main ? placeholder : main);
    if (underMain) mainPart = overBottom(mainPart);
    Widget center = mainPart;
    if (showSide) {
      final id = current.id;
      center = SplitPane(
        first: _region(3, side),
        second: mainPart,
        size: _layout.sideWidth(id) ?? widget.sideWidth,
        defaultSize: widget.sideWidth,
        minSize: current.sideMin,
        maxSize: current.sideMax,
        otherMin: 240,
        label: words.resizeSide,
        dividerKey: ShellFrame.sideDividerKey,
        step: widget.dividerStep,
        onReset: () => _layout.setSideWidth(id, null),
        onChanged: (width) => _step(() => _layout.setSideWidth(id, width)),
        onEnd: (width) =>
            _stepsEnd(() => _layout.setSideWidth(id, width, keep: true)),
      );
    }
    var normal = underMain ? center : overBottom(center);
    if (rightSide) normal = split(PanelSlot.right, normal);
    final Widget? taken = switch (focus) {
      PanelFocus.none => null,
      PanelFocus.main => _region(4, main),
      PanelFocus.right => _region(5, _panelView(PanelSlot.right)),
      PanelFocus.bottom => _region(6, _panelView(PanelSlot.bottom)),
    };
    return Stack(
      fit: StackFit.expand,
      children: [
        ..._keptBodies(),
        InFront(shown: taken == null, child: normal),
        ?taken,
      ],
    );
  }
}

/// [child] without the top or bottom padding of the `MediaQuery` where it is.
class _Unpad extends StatelessWidget {
  const _Unpad({this.top = false, this.bottom = false, required this.child});

  final bool top, bottom;
  final Widget child;

  @override
  Widget build(BuildContext context) => MediaQuery.removePadding(
    context: context,
    removeTop: top,
    removeBottom: bottom,
    child: child,
  );
}

/// [child] under a bar [height] high, with that height as its top padding, as a body under an
/// `AppBar` has.
class _UnderBar extends StatelessWidget {
  const _UnderBar({required this.height, required this.child});

  final double height;
  final Widget child;

  @override
  Widget build(BuildContext context) {
    final media = MediaQuery.of(context);
    return MediaQuery(
      data: media.copyWith(
        padding: media.padding.copyWith(top: height),
        viewPadding: media.viewPadding.copyWith(
          top: media.viewPadding.top > height ? media.viewPadding.top : height,
        ),
      ),
      child: child,
    );
  }
}

/// Gives the dialogs, sheets and menus asked for in the frame, which the app's navigator draws, their
/// [ShellFrame.of].
class _FrameCarrier extends InheritedTheme {
  const _FrameCarrier({required this.state, required super.child});

  final _ShellFrameState state;

  @override
  Widget wrap(BuildContext context, Widget child) => state._carry(child);

  @override
  bool updateShouldNotify(_FrameCarrier old) => false;
}

class _FrameScope extends InheritedModel<_Reads> {
  const _FrameScope({
    required this.state,
    required this.said,
    required super.child,
  });

  final _ShellFrameState state;

  /// What [ShellFrameControl] answers.
  final Object said;

  @override
  bool updateShouldNotify(_FrameScope old) => true;

  @override
  bool updateShouldNotifyDependent(_FrameScope old, Set<_Reads> reads) =>
      reads.contains(_Reads.sections) || said != old.said;
}

enum _Reads { control, sections }

class _AreaScope extends InheritedWidget {
  const _AreaScope({required this.area, required super.child});

  final Rect area;

  @override
  bool updateShouldNotify(_AreaScope old) => area != old.area;
}

/// The sections' main views, each built when first shown and kept alive after.
class _Sections extends StatelessWidget {
  const _Sections();

  @override
  Widget build(BuildContext context) {
    final frame = InheritedModel.inheritFrom<_FrameScope>(
      context,
      aspect: _Reads.sections,
    )!.state;
    final shown = frame.section;
    return Stack(
      fit: StackFit.expand,
      children: [
        for (final each in frame._sections)
          if (frame._shown.contains(each.id))
            KeptAlive(
              key: ValueKey(each.id),
              shown: each.id == shown,
              child: PartText(
                selectable: each.selectableText,
                child: Builder(builder: each.main),
              ),
            ),
      ],
    );
  }
}

/// Keeps [room] under a child that draws something; one of no height takes none.
class _ClearBelow extends SingleChildRenderObjectWidget {
  const _ClearBelow({
    required this.room,
    required this.laid,
    required super.child,
  });

  final double room;

  /// Told at each layout whether the child has any height.
  final ValueChanged<bool> laid;

  @override
  RenderObject createRenderObject(BuildContext context) =>
      _RenderClearBelow(room, laid);

  @override
  void updateRenderObject(BuildContext context, _RenderClearBelow render) =>
      render
        ..laid = laid
        ..room = room;
}

class _RenderClearBelow extends RenderShiftedBox {
  _RenderClearBelow(this._room, this.laid) : super(null);

  ValueChanged<bool> laid;

  double _room;
  set room(double value) {
    if (value == _room) return;
    _room = value;
    markNeedsLayout();
  }

  @override
  void performLayout() {
    final below = child!;
    below.layout(
      constraints.deflate(EdgeInsets.only(bottom: _room)),
      parentUsesSize: true,
    );
    final draws = below.size.height > 0;
    size = constraints.constrain(
      Size(below.size.width, below.size.height + (draws ? _room : 0)),
    );
    (below.parentData! as BoxParentData).offset = Offset.zero;
    laid(draws);
  }
}
