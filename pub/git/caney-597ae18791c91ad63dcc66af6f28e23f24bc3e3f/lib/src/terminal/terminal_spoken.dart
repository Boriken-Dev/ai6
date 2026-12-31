import 'dart:async';
import 'dart:math' as math;
import 'dart:ui' show SemanticsHitTestBehavior;

import 'package:flutter/foundation.dart';
import 'package:flutter/semantics.dart';
import 'package:material_ui/material_ui.dart';
import 'package:xterm2/xterm.dart';

import '../shell/shell_words.dart';
import 'guarded_terminal.dart';

/// Tells a screen reader of a terminal, of which xterm2 tells nothing: a text field whose value is the line of the cursor, the lines in
/// view one by one, and what is printed, once it has stopped. In a browser with semantics on, text is typed into that field and
/// nowhere else.
class TerminalSpoken extends StatefulWidget {
  const TerminalSpoken({
    super.key,
    required this.terminal,
    required this.node,
    required this.scroll,
    required this.view,
    required this.label,
    required this.readOnly,
    required this.child,
  });

  final GuardedTerminal terminal;
  final FocusNode node;
  final ScrollController scroll;

  /// Where the terminal is drawn; null before it is.
  final TerminalViewState? Function() view;
  final String label;
  final bool readOnly;
  final Widget child;

  @override
  State<TerminalSpoken> createState() => _TerminalSpokenState();
}

class _TerminalSpokenState extends State<TerminalSpoken> {
  /// How long printing has stopped before it is told, and how long it is waited for while it goes on.
  static const _still = Duration(milliseconds: 500);
  static const _longest = Duration(seconds: 3);
  static const _mostLines = 20;
  static const _mostLetters = 500;

  bool _on = false;
  Timer? _soon;
  final _since = Stopwatch();
  String _value = '';
  List<(Rect, String)> _lines = const [];

  /// The line the cursor was on when the last was told: what is typed changes that one, and is not told.
  CellAnchor? _told;
  int _cleared = 0;

  @override
  void initState() {
    super.initState();
    SemanticsBinding.instance.addSemanticsEnabledListener(_switched);
    widget.node.addListener(_focused);
    _switched();
  }

  @override
  void didUpdateWidget(TerminalSpoken old) {
    super.didUpdateWidget(old);
    if (old.node != widget.node) {
      old.node.removeListener(_focused);
      widget.node.addListener(_focused);
    }
    if (old.terminal != widget.terminal) {
      if (_on) old.terminal.removeListener(_changed);
      _on = false;
      _switched();
    }
  }

  @override
  void dispose() {
    SemanticsBinding.instance.removeSemanticsEnabledListener(_switched);
    widget.node.removeListener(_focused);
    if (_on) widget.terminal.removeListener(_changed);
    widget.scroll.removeListener(_changed);
    _soon?.cancel();
    _told?.dispose();
    super.dispose();
  }

  void _switched() {
    final on = SemanticsBinding.instance.semanticsEnabled;
    if (on == _on) return;
    _on = on;
    _soon?.cancel();
    _soon = null;
    if (on) {
      widget.terminal.addListener(_changed);
      widget.scroll.addListener(_changed);
      _mark();
      _changed();
    } else {
      widget.terminal.removeListener(_changed);
      widget.scroll.removeListener(_changed);
    }
  }

  void _focused() {
    if (_on && widget.node.hasPrimaryFocus) _mark();
  }

  void _mark() {
    _told?.dispose();
    _cleared = widget.terminal.cleared;
    final buffer = widget.terminal.buffer;
    _told = widget.terminal.isUsingAltBuffer
        ? null
        : buffer.createAnchor(0, buffer.absoluteCursorY);
  }

  void _changed() {
    if (_soon == null) {
      _since
        ..reset()
        ..start();
    } else if (_since.elapsed >= _longest) {
      return;
    }
    _soon?.cancel();
    _soon = Timer(_still, _tell);
  }

  String _lineOf(int y) {
    final text = widget.terminal.buffer.lines[y].getText().trimRight();
    return text.length <= _mostLetters ? text : text.substring(0, _mostLetters);
  }

  void _tell() {
    _soon = null;
    if (!mounted) return;
    final buffer = widget.terminal.buffer;
    final cursor = buffer.absoluteCursorY;
    if (widget.node.hasPrimaryFocus && !widget.terminal.isUsingAltBuffer) {
      final told = _told;
      final from = _cleared != widget.terminal.cleared
          ? buffer.scrollBack
          : told == null
          ? cursor
          : told.attached
          ? told.y + 1
          : 0;
      final printed = [
        for (var y = from; y <= cursor && y < buffer.lines.length; y++)
          _lineOf(y),
      ].where((line) => line.isNotEmpty).toList();
      if (printed.isNotEmpty) {
        final left = printed.length - _mostLines;
        SemanticsService.sendAnnouncement(
          View.of(context),
          [
            if (left > 0) ShellWords.of(context).terminalLinesBefore(left),
            ...printed.skip(math.max(0, left)),
          ].join('\n'),
          TextDirection.ltr,
        );
      }
    }
    _mark();
    setState(() {
      _value = cursor < buffer.lines.length ? _lineOf(cursor) : '';
      _lines = _inView();
    });
  }

  List<(Rect, String)> _inView() {
    final render = widget.view()?.renderTerminal;
    final here = context.findRenderObject();
    if (render == null || here is! RenderBox) return const [];
    if (!render.hasSize || !here.hasSize || !render.attached) return const [];
    final all = Offset.zero & here.size;
    final height = render.lineHeight;
    final first = render.getCellOffset(Offset.zero).y;
    final lines = widget.terminal.buffer.lines;
    final seen = <(Rect, String)>[];
    for (var y = math.max(0, first); y < lines.length; y++) {
      final top = render
          .localToGlobal(render.getOffset(CellOffset(0, y)), ancestor: here)
          .dy;
      if (top >= all.bottom) break;
      final text = _lineOf(y);
      final rect = Rect.fromLTWH(0, top, all.width, height).intersect(all);
      if (text.isEmpty || rect.height <= 0) continue;
      seen.add((rect, text));
    }
    return seen;
  }

  @override
  Widget build(BuildContext context) => Stack(
    fit: StackFit.expand,
    children: [
      ListenableBuilder(
        listenable: widget.node,
        child: ExcludeSemantics(child: widget.child),
        builder: (context, child) => Semantics(
          container: true,
          textField: true,
          // Said, or the browser's field is a disabled one, which takes no text.
          enabled: true,
          readOnly: widget.readOnly,
          focusable: true,
          focused: widget.node.hasPrimaryFocus,
          label: widget.label,
          value: _value,
          hint: switch (defaultTargetPlatform) {
            TargetPlatform.android || TargetPlatform.iOS => null,
            _ => ShellWords.of(context).terminalLeave,
          },
          onFocus: widget.node.requestFocus,
          onTap: widget.node.requestFocus,
          child: child,
        ),
      ),
      if (_on && _lines.isNotEmpty)
        IgnorePointer(child: CustomPaint(painter: _Lines(_lines))),
    ],
  );
}

/// Draws nothing: each line in view as text of its own, to be read where it stands.
class _Lines extends CustomPainter {
  const _Lines(this.lines);

  final List<(Rect, String)> lines;

  @override
  void paint(Canvas canvas, Size size) {}

  @override
  SemanticsBuilderCallback get semanticsBuilder =>
      (_) => [
        for (final (rect, line) in lines)
          CustomPainterSemantics(
            rect: rect,
            properties: SemanticsProperties(
              label: line,
              // Or a click in a browser lands on the line, and not in the field under it, which then loses the keyboard.
              hitTestBehavior: SemanticsHitTestBehavior.transparent,
              textDirection: TextDirection.ltr,
            ),
          ),
      ];

  @override
  bool shouldRepaint(_Lines oldDelegate) => false;

  @override
  bool shouldRebuildSemantics(_Lines oldDelegate) =>
      !listEquals(lines, oldDelegate.lines);
}
