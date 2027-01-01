import 'dart:async';
import 'dart:math' as math;

import 'package:flutter/foundation.dart';
import 'package:flutter/gestures.dart' show PointerDeviceKind;
import 'package:flutter/scheduler.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';
import 'package:xterm2/xterm.dart';

import '../../look.dart' show LookTokens;
import '../../window_files.dart'
    show
        PasteRefused,
        PasteUnanswered,
        PastedText,
        clipboardText,
        copyText,
        openLink;
import '../files/listen_io.dart'
    if (dart.library.js_interop) '../files/listen_web.dart'
    show listenTextPastes, pastesByEvent;
import '../font_changes.dart';
import '../input/way_out.dart';
import '../page_face.dart';
import '../shell/arrow_keys.dart';
import '../shell/focus_ring.dart';
import '../shell/reach.dart';
import '../shell/shell_words.dart';
import '../shell/tool_button.dart';
import '../text_marks.dart';
import '../web/browser_menu.dart' show NoBrowserMenu;
import 'composing_io.dart'
    if (dart.library.js_interop) 'composing_web.dart'
    show holdCompositions;
import 'plain_text.dart';
import 'terminal_find_bar.dart';
import 'terminal_key_row.dart';
import 'terminal_links.dart';
import 'terminal_look.dart';
import 'terminal_model.dart';
import 'terminal_screen.dart';
import 'terminal_spoken.dart';
import 'terminal_strip.dart';

/// Draws a [TerminalScreen] and takes the person's keys for it. One view draws a screen at a time.
///
/// Every key is the program's, but for those that copy, paste, select all and scroll, those [leaves] names, and Ctrl+Alt+Shift+Escape,
/// which moves the focus out of the terminal.
class TerminalScreenView extends StatefulWidget {
  const TerminalScreenView(
    this.screen, {
    super.key,
    this.label,
    this.focusNode,
    this.autofocus = false,
    this.leaves,
    this.controlVPastes = true,
    this.asksBeforeLines = true,
    this.onAsksNoMore,
    this.fontSize = normalFontSize,
    this.onFontSize,
    this.menu,
    this.keyRow,
  });

  static const normalFontSize = 13.0;

  final TerminalScreen screen;

  /// Its name for a screen reader; the screen's title when null.
  final String? label;

  final FocusNode? focusNode;
  final bool autofocus;

  /// The app's own keys, which go to the widgets above and not to the program: `(event) => shortcuts.specOf(event) != null`.
  final bool Function(KeyEvent event)? leaves;

  /// Whether Ctrl+V pastes; false gives it to the program, and Ctrl+Shift+V still pastes. On a Mac Cmd+V pastes.
  final bool controlVPastes;

  /// Whether the person is asked before a paste of their own whose lines the program would run as they arrive.
  final bool asksBeforeLines;

  /// The person chose not to be asked: the app sets [asksBeforeLines] to false, and keeps it. Null, that choice is not offered.
  final VoidCallback? onAsksNoMore;

  final double fontSize;

  /// The person wants another size, from 6 to 40: the app sets [fontSize] to it, and keeps it. Null, there are no keys and no entries for it.
  final ValueChanged<double>? onFontSize;

  /// The app's entries of the right button's menu, after the terminal's own.
  final ShellMenuItems? menu;

  /// Whether Esc, Tab, Ctrl, Alt, the arrows and Paste stand under the terminal; null, while a phone's keyboard is up.
  final bool? keyRow;

  @override
  State<TerminalScreenView> createState() => _TerminalScreenViewState();
}

/// Who had a key as it went down, and so has it as it comes up.
enum _Taker { terminal, app, program }

class _TerminalScreenViewState extends State<TerminalScreenView>
    with WidgetsBindingObserver, FontChanges {
  static const _padding = 6.0;

  /// The smallest text that a size of somebody else's makes, before the view scrolls sideways.
  static const _smallest = 7.0;

  final _scroll = ScrollController();
  final _sideways = ScrollController();
  final _menu = GlobalKey<MenuAtState>();
  final _taken = <PhysicalKeyboardKey, _Taker>{};
  FocusNode? _ownNode;
  FocusNode? _heard;
  VoidCallback? _stopPastes;
  VoidCallback? _stopHolding;
  bool _composing = false;

  /// The link under the pointer.
  final _pointed = ValueNotifier<TerminalLink?>(null);
  CellOffset? _pointedAt;
  int? _viewId;
  bool _wayOut = false;
  bool _stripHadFocus = false;

  TerminalModel get _model => modelOf(widget.screen);
  FocusNode get _node =>
      widget.focusNode ??
      (_ownNode ??= FocusNode(debugLabel: 'TerminalScreenView'));

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);
    _attach();
    _hearFocus();
  }

  @override
  void didUpdateWidget(TerminalScreenView oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.screen != widget.screen) {
      _detach(oldWidget.screen);
      _attach();
    }
    _hearFocus();
  }

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    _look = TerminalLook.of(context);
    _keyboard = View.of(context).viewInsets.bottom > 0;
    // A paste comes to the document of the window the view is drawn in, which changes as the view goes out to a window.
    final view = View.maybeOf(context)?.viewId;
    if (_stopPastes != null && view == _viewId) return;
    _stopPastes?.call();
    _viewId = view;
    _stopPastes = listenTextPastes(
      view,
      focused: () => _node.hasPrimaryFocus,
      onText: _pasted,
    );
    _stopHolding?.call();
    _stopHolding = holdCompositions(
      view,
      focused: () => _node.hasPrimaryFocus,
      onComposing: (composing) => _composing = composing,
    );
  }

  void _attach() {
    _model
      ..copyNow = _copyNow
      ..onPasted = _toEnd
      ..onLines = _pasted
      ..colourOf = _colourOf
      ..isDark = () => _look.background.computeLuminance() < .5;
    _model.find
      ..lastShownLine = _lastShownLine
      ..onFound = _bringIn;
    _pointed.value = _pointedAt = null;
    // xterm2 tells a program only of a change it sees.
    if (_node.hasFocus) _model.terminal.focusInput(true);
  }

  void _detach(TerminalScreen screen) {
    final model = modelOf(screen);
    // Another view may have the screen by now.
    if (model.copyNow != _copyNow) return;
    if (_node.hasFocus) model.terminal.focusInput(false);
    model
      ..copyNow = null
      ..onPasted = null
      ..onLines = null
      ..colourOf = null
      ..isDark = null;
    model.find
      ..lastShownLine = null
      ..onFound = null;
  }

  void _hearFocus() {
    if (identical(_heard, _node)) return;
    _heard?.removeListener(_focusChanged);
    _heard = _node..addListener(_focusChanged);
    _focusChanged();
  }

  void _focusChanged() {
    final has = _node.hasFocus;
    if (!has) _taken.clear();
    if (has == _wayOut) return;
    if (has) _keysMayBeHeld();
    _wayOut = has;
    has ? WayOut.addListener(_leave) : WayOut.removeListener(_leave);
  }

  /// Runs while a key may still be down that was pressed elsewhere: on a button or in the search, which gave the keyboard back.
  Timer? _heldElsewhere;

  void _keysMayBeHeld() {
    _heldElsewhere?.cancel();
    _heldElsewhere = Timer(const Duration(seconds: 1), () {});
  }

  void _leave() {
    if (!mounted || !_node.hasFocus) return;
    _node.nextFocus();
    FocusManager.instance.applyFocusChangesIfNeeded();
    if (_node.hasFocus) _node.unfocus();
  }

  @override
  void dispose() {
    WidgetsBinding.instance.removeObserver(this);
    _detach(widget.screen);
    _stopPastes?.call();
    _stopHolding?.call();
    _heard?.removeListener(_focusChanged);
    if (_wayOut) WayOut.removeListener(_leave);
    _heldElsewhere?.cancel();
    _ownNode?.dispose();
    _pointed.dispose();
    _scroll.dispose();
    _sideways.dispose();
    super.dispose();
  }

  // The clipboard.

  Future<bool> _copyNow(String text) =>
      mounted ? copyText(context, text) : Future.value(false);

  void _copy({bool clear = false}) {
    final text = widget.screen.selection;
    if (text == null) return;
    if (clear) _model.controller.clearSelection();
    unawaited(_model.copy(text));
  }

  Future<void> _paste() async {
    final model = _model;
    if (!model.takesInput) return model.say(TerminalNotice.takesNothing);
    final paste = model.coming();
    final answer = await clipboardText(context);
    model.come(paste, () {
      if (!mounted || !identical(model, _model)) return;
      switch (answer) {
        case PastedText(:final text):
          _give(text);
        case PasteRefused() || PasteUnanswered():
          model.say(TerminalNotice.pasteRefused);
      }
    });
  }

  void _pasted(String text) => _model.inTurn(() => _give(text));

  void _give(String text) {
    if (text.isEmpty) return _model.say(TerminalNotice.nothingToPaste);
    _model.paste(text, byPerson: true, asks: widget.asksBeforeLines);
  }

  void _toEnd() => SchedulerBinding.instance.addPostFrameCallback((_) {
    if (_scroll.hasClients) _scroll.jumpTo(_scroll.position.maxScrollExtent);
  });

  // The search.

  void _find() => widget.screen.find();

  void _findEnds() {
    _model.find.close();
    _node.requestFocus();
  }

  int? _lastShownLine() {
    if (!_scroll.hasClients) return null;
    final render = _xterm.currentState?.renderTerminal;
    if (render == null || !render.hasSize) return null;
    return ((_scroll.offset + _scroll.position.viewportDimension) ~/
            render.lineHeight) -
        1;
  }

  /// Scrolls to the cells from [begin] to [end], into the middle, where the search's own field is not over them.
  void _bringIn(CellOffset begin, CellOffset end) {
    final render = _xterm.currentState?.renderTerminal;
    if (render == null || !render.hasSize || !_scroll.hasClients) return;
    final at = _scroll.position;
    final line = render.lineHeight;
    final top = begin.y * line;
    if (top < at.pixels + 3 * line ||
        top + line > at.pixels + at.viewportDimension) {
      _scroll.jumpTo(
        (top - at.viewportDimension / 2)
            .clamp(at.minScrollExtent, at.maxScrollExtent)
            .toDouble(),
      );
    }
    if (_sideways.hasClients) {
      final across = _sideways.position;
      final from = render.getOffset(begin).dx;
      if (from < across.pixels ||
          from > across.pixels + across.viewportDimension - 80) {
        across.jumpTo(
          (from - across.viewportDimension / 2)
              .clamp(across.minScrollExtent, across.maxScrollExtent)
              .toDouble(),
        );
      }
    }
  }

  // Links.

  void _hover(PointerHoverEvent _, CellOffset at) {
    if (at == _pointedAt) return;
    _pointedAt = at;
    final link = linkAt(_model.terminal, at);
    if (link?.address != _pointed.value?.address) _pointed.value = link;
  }

  void _pressed(TapUpDetails press, CellOffset at) {
    final keys = HardwareKeyboard.instance;
    if (!(_apple ? keys.isMetaPressed : keys.isControlPressed)) return;
    final link = linkAt(_model.terminal, at);
    if (link == null) return;
    if (press.kind == PointerDeviceKind.mouse &&
        link.address != _pointed.value?.address) {
      // The program put another one under the pointer: it is shown before a press opens it.
      _pointed.value = link;
      return;
    }
    _openLink(link);
  }

  void _openLink(TerminalLink link) {
    final uri = link.uri;
    if (uri == null) return;
    final model = _model;
    unawaited(
      openLink(context, uri).then((asked) {
        if (!asked) model.say(TerminalNotice.linkRefused);
      }),
    );
  }

  // The size of the text.

  static bool get _apple =>
      defaultTargetPlatform == TargetPlatform.macOS ||
      defaultTargetPlatform == TargetPlatform.iOS;

  // The size there is may be asked for: a key can come before the frame that draws the last one.
  void _sized(double size) => widget.onFontSize?.call(size.clamp(6.0, 40.0));

  /// What a key of the size asks for; null for another key.
  double? _sizeOf(LogicalKeyboardKey key) {
    if (key == LogicalKeyboardKey.equal ||
        key == LogicalKeyboardKey.add ||
        key == LogicalKeyboardKey.numpadAdd) {
      return widget.fontSize + 1;
    }
    if (key == LogicalKeyboardKey.minus ||
        key == LogicalKeyboardKey.numpadSubtract) {
      return widget.fontSize - 1;
    }
    if (key == LogicalKeyboardKey.digit0 || key == LogicalKeyboardKey.numpad0) {
      return TerminalScreenView.normalFontSize;
    }
    return null;
  }

  // Keys.

  KeyEventResult _key(FocusNode node, KeyEvent event) {
    // An input method's own: its Enter chooses a word.
    if (_composing) return KeyEventResult.skipRemainingHandlers;
    if (event is KeyUpEvent) {
      return switch (_taken.remove(event.physicalKey)) {
        _Taker.terminal => KeyEventResult.handled,
        _Taker.program when _model.takesInput => KeyEventResult.ignored,
        _ => _giveUp(event),
      };
    }
    if (event is KeyRepeatEvent) {
      switch (_taken[event.physicalKey]) {
        case _Taker.program:
          break;
        case _Taker.app:
          return _toApp(event);
        case _Taker.terminal:
          _ours(event);
          return KeyEventResult.handled;
        case null:
          if (_heldElsewhere?.isActive ?? false) {
            _keysMayBeHeld();
            return KeyEventResult.handled;
          }
          // Released in another program's window, of which Linux tells nothing: its next press comes as a repeat.
          event = KeyDownEvent(
            physicalKey: event.physicalKey,
            logicalKey: event.logicalKey,
            character: event.character,
            timeStamp: event.timeStamp,
          );
      }
    }
    if (widget.leaves?.call(event) ?? false) return _toApp(event);
    if (_byArrows(event) case final result?) return result;
    if (_ours(event) case final result?) {
      if (result == KeyEventResult.handled) {
        _taken[event.physicalKey] = _Taker.terminal;
      }
      return result;
    }
    if (!_model.takesInput) return _toApp(event);
    _taken[event.physicalKey] = _Taker.program;
    return KeyEventResult.ignored;
  }

  /// Where arrows are all there is, the program has them, and any other key, once OK took hold of the terminal.
  KeyEventResult? _byArrows(KeyEvent event) {
    final keys = ArrowKeys.of(context);
    if (keys == null || !_model.takesInput) return null;
    switch (keys.keyAt(_node, event, enterIsIts: true)) {
      case null:
        return null;
      case KeyEventResult.handled:
        _taken[event.physicalKey] = _Taker.terminal;
        if (!keys.restsAt(_node)) _xterm.currentState?.requestKeyboard();
        return KeyEventResult.handled;
      default:
        return _toApp(event);
    }
  }

  KeyEventResult _toApp(KeyEvent event) {
    _taken[event.physicalKey] = _Taker.app;
    return _giveUp(event);
  }

  /// Gives [event] to the widgets above, as the focus tree does with a key nobody took. xterm2 would encode one that is only ignored.
  KeyEventResult _giveUp(KeyEvent event) {
    for (final each in _node.ancestors) {
      final result = each.onKeyEvent?.call(each, event);
      if (result != null && result != KeyEventResult.ignored) return result;
    }
    return KeyEventResult.skipRemainingHandlers;
  }

  /// What the terminal itself does with a key; null for one that is not its own.
  KeyEventResult? _ours(KeyEvent event) {
    final keys = HardwareKeyboard.instance;
    final (ctrl, shift, alt, meta) = (
      keys.isControlPressed,
      keys.isShiftPressed,
      keys.isAltPressed,
      keys.isMetaPressed,
    );
    if (alt) return null;
    final key = event.logicalKey;
    final once = event is KeyDownEvent;
    final apple = _apple;
    if (key == LogicalKeyboardKey.contextMenu && !ctrl && !meta) {
      if (once) _openMenu();
      return KeyEventResult.handled;
    }
    final plain = ctrl && !shift && !meta;
    // The chord of the clipboard: Cmd on a Mac, where Ctrl is the program's, Ctrl+Shift elsewhere.
    final chord = apple ? meta && !ctrl && !shift : ctrl && shift && !meta;
    final insert = !apple && key == LogicalKeyboardKey.insert;
    if (key == LogicalKeyboardKey.keyC && !apple && plain) {
      if (widget.screen.selection?.trim().isEmpty ?? true) {
        _model.controller.clearSelection();
        return null;
      }
      if (defaultTargetPlatform == TargetPlatform.windows) {
        // As Windows' own terminal has it; the next one interrupts.
        if (once) _copy(clear: true);
      } else if (_model.takesInput) {
        // xterm2 would copy it.
        _model.terminal.keyInput(TerminalKey.keyC, ctrl: true);
        _toEnd();
      }
      return KeyEventResult.handled;
    }
    if (chord && key == LogicalKeyboardKey.keyC || insert && plain) {
      if (once) _copy();
      return KeyEventResult.handled;
    }
    if (chord && key == LogicalKeyboardKey.keyA) {
      if (once) widget.screen.selectAll();
      return KeyEventResult.handled;
    }
    if (chord && key == LogicalKeyboardKey.keyV ||
        !apple &&
            plain &&
            key == LogicalKeyboardKey.keyV &&
            widget.controlVPastes ||
        insert && shift && !ctrl && !meta) {
      if (pastesByEvent) return KeyEventResult.skipRemainingHandlers;
      if (once) unawaited(_paste());
      return KeyEventResult.handled;
    }
    if (chord && key == LogicalKeyboardKey.keyF) {
      if (once) _find();
      return KeyEventResult.handled;
    }
    if (widget.onFontSize != null && (apple ? meta && !ctrl : ctrl && !meta)) {
      if (_sizeOf(key) case final size?) {
        _sized(size);
        return KeyEventResult.handled;
      }
    }
    if (shift && !ctrl && !meta && _scrolls(key)) return KeyEventResult.handled;
    return null;
  }

  /// Scrolls what was printed; a full-screen program has nothing to scroll, and gets the key.
  bool _scrolls(LogicalKeyboardKey key) {
    if (_model.terminal.isUsingAltBuffer || !_scroll.hasClients) return false;
    final at = _scroll.position;
    final double to;
    if (key == LogicalKeyboardKey.pageUp) {
      to = at.pixels - at.viewportDimension;
    } else if (key == LogicalKeyboardKey.pageDown) {
      to = at.pixels + at.viewportDimension;
    } else if (key == LogicalKeyboardKey.home) {
      to = at.minScrollExtent;
    } else if (key == LogicalKeyboardKey.end) {
      to = at.maxScrollExtent;
    } else {
      return false;
    }
    at.jumpTo(to.clamp(at.minScrollExtent, at.maxScrollExtent));
    return true;
  }

  // The menu.

  void _openMenu([Offset? at]) {
    final menu = _menu.currentState;
    final xterm = _xterm.currentState;
    if (menu == null || xterm == null) return;
    // By the key it is the link of what is selected, which the search leaves on what it found.
    final cell = at != null
        ? xterm.renderTerminal.getCellOffset(
            xterm.renderTerminal.globalToLocal(at),
          )
        : _model.controller.selection?.normalized.begin;
    final link = cell == null ? null : linkAt(_model.terminal, cell);
    List<ShellMenuItem> or(List<ShellMenuItem> own) => [
      ..._linkItems(link),
      ...own,
    ];
    FutureOr<List<ShellMenuItem>> items() => switch (_items()) {
      final Future<List<ShellMenuItem>> later => later.then(or),
      final List<ShellMenuItem> now => or(now),
    };
    if (at != null) return menu.openAt(items, at);
    menu.openUnder(items, xterm.globalCursorRect);
  }

  List<ShellMenuItem> _linkItems(TerminalLink? link) {
    if (link == null) return const [];
    final words = ShellWords.of(context);
    return [
      if (link.uri case final uri?)
        ShellMenuItem(
          label: words.terminalOpenLink(uri.host),
          icon: Icons.open_in_new,
          onPressed: () => _openLink(link),
        ),
      ShellMenuItem(
        label: words.terminalCopyLink,
        icon: Icons.link,
        onPressed: () => unawaited(_model.copy(link.address)),
      ),
      const ShellMenuItem.divider(),
    ];
  }

  FutureOr<List<ShellMenuItem>> _items() {
    final words = ShellWords.of(context);
    final apple = defaultTargetPlatform == TargetPlatform.macOS;
    String keys(String letter) => apple ? '⌘$letter' : 'Ctrl+Shift+$letter';
    final own = [
      ShellMenuItem(
        label: words.terminalCopy,
        icon: Icons.copy,
        keys: keys('C'),
        onPressed: widget.screen.selection == null ? null : _copy,
      ),
      ShellMenuItem(
        label: words.terminalPaste,
        icon: Icons.paste,
        keys: keys('V'),
        onPressed: _model.takesInput ? () => unawaited(_paste()) : null,
      ),
      ShellMenuItem(
        label: words.terminalSelectAll,
        icon: Icons.select_all,
        keys: keys('A'),
        onPressed: widget.screen.selectAll,
      ),
      ShellMenuItem(
        label: words.terminalFind,
        icon: Icons.search,
        keys: keys('F'),
        onPressed: _find,
      ),
      ShellMenuItem(
        label: words.terminalReset,
        icon: Icons.restart_alt,
        onPressed: _model.reset,
      ),
      if (widget.onFontSize != null) ...[
        const ShellMenuItem.divider(),
        ShellMenuItem(
          label: words.terminalBigger,
          icon: Icons.text_increase,
          keys: apple ? '⌘+' : 'Ctrl++',
          onPressed: () => _sized(widget.fontSize + 1),
        ),
        ShellMenuItem(
          label: words.terminalSmaller,
          icon: Icons.text_decrease,
          keys: apple ? '⌘-' : 'Ctrl+-',
          onPressed: () => _sized(widget.fontSize - 1),
        ),
        ShellMenuItem(
          label: words.terminalNormalSize,
          icon: Icons.format_size,
          keys: apple ? '⌘0' : 'Ctrl+0',
          onPressed: () => _sized(TerminalScreenView.normalFontSize),
        ),
      ],
    ];
    List<ShellMenuItem> all(List<ShellMenuItem> more) => [
      ...own,
      if (more.isNotEmpty) const ShellMenuItem.divider(),
      ...more,
    ];
    return switch (widget.menu?.call()) {
      null => own,
      final Future<List<ShellMenuItem>> more => more.then(all),
      final List<ShellMenuItem> more => all(more),
    };
  }

  // Drawing.

  final _xterm = GlobalKey<TerminalViewState>();
  TerminalLook _look = TerminalLook.dark;

  int? _colourOf(int code, int? index) {
    final colour = switch (code) {
      4 when index != null => _paletteColour(index),
      10 || 13 || 15 || 19 => _look.foreground,
      11 || 14 || 16 => _look.background,
      12 || 18 => _look.cursor,
      17 => _look.selection,
      _ => null,
    };
    return colour == null ? null : colour.toARGB32() & 0xffffff;
  }

  /// The 256 colours: the look's 16, a cube of 6 by 6 by 6, and 24 greys.
  Color? _paletteColour(int index) {
    if (index < 0 || index > 255) return null;
    if (index < 16) return _look.colors[index];
    if (index >= 232) {
      final grey = 8 + (index - 232) * 10;
      return Color.fromARGB(255, grey, grey, grey);
    }
    int part(int step) => step == 0 ? 0 : 55 + step * 40;
    final at = index - 16;
    return Color.fromARGB(255, part(at ~/ 36), part(at ~/ 6 % 6), part(at % 6));
  }

  TerminalStyle _style(double size) => TerminalStyle(
    fontSize: size,
    fontFamily: _look.fontFamily,
    fontFamilyFallback: _look.fontFamilyFallback,
  );

  (Object, Size)? _measured;
  @override
  void forgetMeasures() => _measured = null;
  Size _cell(double size, TextScaler scaler) {
    final asked = (
      size,
      _look.fontFamily,
      Object.hashAll(_look.fontFamilyFallback),
      scaler,
    );
    if (_measured case (final had, final cell) when had == asked) return cell;
    final cell = _style(size).measureCellSize(textScaler: scaler);
    _measured = (asked, cell);
    return cell;
  }

  static final _checked = <String>{};

  /// Says once, in a debug build, that letters of the look's font are not of one width.
  bool _saysOfFont() {
    // Not before the page's face is here: there is a build again as it comes.
    if (_look.fontFamily == 'monospace' && pageFaceComing) return true;
    if (!_checked.add(_look.fontFamily)) return true;
    double widthOf(String letter) {
      final painter = TextPainter(
        text: TextSpan(
          text: letter * 10,
          style: TextStyle(
            fontSize: 20,
            fontFamily: _look.fontFamily,
            fontFamilyFallback: _look.fontFamilyFallback,
          ),
        ),
        textDirection: TextDirection.ltr,
      )..layout();
      final width = painter.width;
      painter.dispose();
      return width;
    }

    if ((widthOf('i') - widthOf('m')).abs() > 1) {
      debugPrint(
        'caney: the font "${_look.fontFamily}" of the terminal is not here, or its letters are not of one width, so they stand in cells '
        'of the widest. In a browser: `dart run caney:fonts` and caneyStart({ monospace: true }). Or bundle a monospace font '
        'and name it in TerminalLook.fontFamily.',
      );
    }
    return true;
  }

  void _answer(StripEntry entry, {required bool yes, bool always = false}) {
    _model.answer(entry, yes: yes, always: always);
    if (_stripHadFocus) _node.requestFocus();
  }

  /// It had the keyboard, and goes without an answer: the terminal has it again, unless somebody else took it.
  void _stripWent() {
    _stripHadFocus = false;
    SchedulerBinding.instance.addPostFrameCallback((_) {
      if (mounted && FocusManager.instance.primaryFocus is FocusScopeNode) {
        _node.requestFocus();
      }
    });
  }

  @override
  Widget build(BuildContext context) => NotSelectable(child: _built(context));

  Widget _built(BuildContext context) => ListenableBuilder(
    listenable: Listenable.merge([widget.screen, _model.strip, _model.find]),
    builder: (context, _) {
      assert(_saysOfFont());
      final entry = _model.strip.value;
      if (entry == null && _stripHadFocus) _stripWent();
      return MenuAt(
        key: _menu,
        builder: (context, _, _) => Stack(
          fit: StackFit.expand,
          children: [
            // An area of selectable text around it stays out: the terminal selects its own cells.
            SelectionContainer.disabled(
              child: Column(
                children: [
                  Expanded(child: _terminal(context)),
                  _keyRow(),
                ],
              ),
            ),
            _LinkLabel(_pointed),
            Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                if (entry != null)
                  Flexible(
                    child: Focus(
                      canRequestFocus: false,
                      skipTraversal: true,
                      onFocusChange: (has) => _stripHadFocus = has,
                      child: TerminalStrip(
                        entry: entry,
                        onAnswer: ({required yes, always = false}) =>
                            _answer(entry, yes: yes, always: always),
                        onAsksNoMore: widget.onAsksNoMore,
                      ),
                    ),
                  ),
                if (_model.find.isOpen)
                  Padding(
                    padding: const EdgeInsets.all(8),
                    child: Align(
                      alignment: AlignmentDirectional.topEnd,
                      child: TerminalFindBar(
                        key: ObjectKey(_model.find),
                        find: _model.find,
                        onClose: _findEnds,
                      ),
                    ),
                  ),
              ],
            ),
          ],
        ),
      );
    },
  );

  Widget _terminal(BuildContext context) => LayoutBuilder(
    builder: (context, room) {
      final scaler = MediaQuery.textScalerOf(context);
      final fixed = widget.screen.fixedSize;
      var size = widget.fontSize;
      var width = room.maxWidth;
      if (fixed != null) {
        final cell = _cell(size, scaler);
        final inside = math.max(0.0, room.maxWidth - 2 * _padding);
        // Kept for when the size is the view's again.
        _model.terminal.resize(
          inside ~/ cell.width,
          math.max(0.0, room.maxHeight - 2 * _padding) ~/ cell.height,
          cell.width.round(),
          cell.height.round(),
        );
        size = math.min(
          size,
          math.max(_smallest, size * inside / (fixed.columns * cell.width)),
        );
        width = math.max(
          width,
          fixed.columns * _cell(size, scaler).width + 2 * _padding,
        );
      }
      return SingleChildScrollView(
        controller: _sideways,
        scrollDirection: Axis.horizontal,
        physics: width > room.maxWidth
            ? null
            : const NeverScrollableScrollPhysics(),
        child: SizedBox(
          width: width,
          height: room.maxHeight,
          // The window's own edges are the app's to keep free: xterm2 would leave them out of the middle of a page too.
          child: MediaQuery.removePadding(
            context: context,
            removeLeft: true,
            removeTop: true,
            removeRight: true,
            removeBottom: true,
            child: _spoken(
              NoBrowserMenu(
                child: Listener(
                  behavior: HitTestBehavior.translucent,
                  onPointerDown: _pointerDown,
                  onPointerUp: _fingerUp,
                  onPointerCancel: (_) => _beforeFinger = _none,
                  child: _ringed(_xtermView(size, fixed == null)),
                ),
              ),
            ),
          ),
        ),
      );
    },
  );

  Widget _spoken(Widget child) => TerminalSpoken(
    terminal: _model.terminal,
    node: _node,
    scroll: _scroll,
    view: () => _xterm.currentState,
    label:
        widget.label ??
        (widget.screen.title.isEmpty
            ? ShellWords.of(context).terminal
            : widget.screen.title),
    readOnly: !_model.takesInput,
    child: child,
  );

  // A finger.

  /// What was selected as the finger that is down came; [_none] while none is.
  Object? _beforeFinger = _none;
  static const _none = Object();

  void _pointerDown(PointerDownEvent event) =>
      _beforeFinger = event.kind == PointerDeviceKind.touch
      ? _model.controller.selection
      : _none;

  /// A finger held selects, and as it lifts the menu says what to do with it.
  void _fingerUp(PointerUpEvent event) {
    final before = _beforeFinger;
    _beforeFinger = _none;
    final selection = _model.controller.selection;
    if (before == _none || selection == null || selection == before) return;
    _openMenu(event.position);
  }

  bool _keyboard = false;

  /// The window's own word: a scaffold around has taken the room of the keyboard, and says there is none.
  @override
  void didChangeMetrics() {
    if (!mounted) return;
    final up = View.of(context).viewInsets.bottom > 0;
    if (up == _keyboard) return;
    setState(() => _keyboard = up);
    if (!up && _node.hasPrimaryFocus) ArrowKeys.of(context)?.letGo(_node);
  }

  /// Whether a keyboard on the screen is up for this terminal.
  bool get _typesOnScreen =>
      switch (defaultTargetPlatform) {
        TargetPlatform.android || TargetPlatform.iOS => true,
        _ => false,
      } &&
      _keyboard &&
      _node.hasFocus;

  Widget _keyRow() => ListenableBuilder(
    listenable: _node,
    builder: (context, _) {
      final shown = widget.keyRow ?? _typesOnScreen;
      if (!shown || !_model.takesInput) return const SizedBox.shrink();
      return TerminalKeyRow(
        held: _model.terminal.held,
        onKey: (key) {
          _model.terminal.keyInput(key);
          _toEnd();
        },
        onPaste: () => unawaited(_paste()),
      );
    },
  );

  /// Nothing else says that a terminal has the focus while it rests.
  Widget _ringed(Widget terminal) {
    final arrows = byArrows(context);
    return arrows || steeringTurns(context)
        ? FocusRing(radius: BorderRadius.zero, shown: arrows, child: terminal)
        : terminal;
  }

  Widget _xtermView(double size, bool sizes) => TerminalView(
    _model.terminal,
    key: _xterm,
    controller: _model.controller,
    scrollController: _scroll,
    focusNode: _node,
    autofocus: widget.autofocus,
    padding: const EdgeInsets.all(_padding),
    theme: _theme,
    textStyle: _style(size),
    autoResize: sizes,
    readOnly: !_model.takesInput,
    keyboardAppearance: _look.background.computeLuminance() < .5
        ? Brightness.dark
        : Brightness.light,
    // An on-screen keyboard may tell of a deletion alone, and not of the key.
    deleteDetection: switch (defaultTargetPlatform) {
      TargetPlatform.android || TargetPlatform.iOS => true,
      _ => false,
    },
    shortcuts: const {},
    onKeyEvent: _key,
    onHover: _hover,
    onExit: (_) => _pointed.value = _pointedAt = null,
    onTapUp: _pressed,
    // Or a program that takes the mouse gets the press on a link too.
    onHyperlinkTap: (_) {},
    onSecondaryTapDown: (at, _) {
      _node.requestFocus();
      FocusManager.instance.applyFocusChangesIfNeeded();
      _openMenu(at.globalPosition);
    },
  );

  TerminalTheme get _theme {
    final colors = _look.colors;
    assert(colors.length == 16, 'a terminal has 16 colours');
    return TerminalTheme(
      cursor: _look.cursor,
      selection: _look.selection,
      foreground: _look.foreground,
      background: _look.background,
      black: colors[0],
      red: colors[1],
      green: colors[2],
      yellow: colors[3],
      blue: colors[4],
      magenta: colors[5],
      cyan: colors[6],
      white: colors[7],
      brightBlack: colors[8],
      brightRed: colors[9],
      brightGreen: colors[10],
      brightYellow: colors[11],
      brightBlue: colors[12],
      brightMagenta: colors[13],
      brightCyan: colors[14],
      brightWhite: colors[15],
      searchHitBackground: const Color(0xffffe08a),
      searchHitBackgroundCurrent: const Color(0xffff9632),
      searchHitForeground: const Color(0xff000000),
    );
  }
}

/// The address of the link the pointer is on, at the foot of the terminal as in a browser: the text of a link can say another.
class _LinkLabel extends StatelessWidget {
  const _LinkLabel(this.link);

  final ValueListenable<TerminalLink?> link;

  @override
  Widget build(BuildContext context) => ValueListenableBuilder(
    valueListenable: link,
    builder: (context, link, _) {
      if (link == null) return const SizedBox.shrink();
      final look = LookTokens.of(context);
      final small = Theme.of(context).textTheme.bodySmall;
      return IgnorePointer(
        child: ExcludeSemantics(
          child: Align(
            alignment: AlignmentDirectional.bottomStart,
            child: Material(
              color: look.raised,
              shape: Border.all(color: look.border),
              child: Padding(
                padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 4),
                child: Column(
                  mainAxisSize: MainAxisSize.min,
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text(
                      inTypedOrder(shownPlainly(link.address, most: 2000)),
                      maxLines: 6,
                      overflow: TextOverflow.ellipsis,
                      textDirection: TextDirection.ltr,
                      style: small?.copyWith(color: look.text),
                    ),
                    if (link.uri != null)
                      Text(
                        ShellWords.of(context).terminalLinkKeys(
                          apple: defaultTargetPlatform == TargetPlatform.macOS,
                        ),
                        style: small?.copyWith(color: look.muted),
                      ),
                  ],
                ),
              ),
            ),
          ),
        ),
      );
    },
  );
}
