import 'dart:async';
import 'dart:math' as math;

import 'package:flutter/rendering.dart' show RenderAbstractViewport;
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../../look.dart';
import '../shell/shell_words.dart';
import 'plain_text.dart';
import 'terminal_look.dart';
import 'terminal_model.dart';

/// What a terminal asks or says, over its first lines: drawn over them, since a bar beside them would change the program's size.
class TerminalStrip extends StatefulWidget {
  const TerminalStrip({
    super.key,
    required this.entry,
    required this.onAnswer,
    required this.onAsksNoMore,
  });

  final StripEntry entry;

  final void Function({required bool yes, bool always}) onAnswer;

  /// The person does not want to be asked about their pastes again; null where the app keeps no such choice.
  final VoidCallback? onAsksNoMore;

  @override
  State<TerminalStrip> createState() => _TerminalStripState();
}

class _TerminalStripState extends State<TerminalStrip> {
  /// How long what the person did not just ask for is shown before a yes counts: it may come under a finger on its way down.
  static const _unread = Duration(milliseconds: 700);

  final _all = FocusNode(
    debugLabel: 'terminal strip',
    canRequestFocus: false,
    skipTraversal: true,
  );
  final _no = FocusNode(debugLabel: 'terminal strip, no');
  final _scroll = ScrollController();
  final _whole = ScrollController();
  final _list = GlobalKey();

  // Beside the text: the strip's own edges, and the list's bar.
  static const _left = 12.0, _right = 8.0, _bar = 12.0;
  static const _beside = _left + _right + _bar;

  /// What stands between the words and the list.
  static const _overList = 6.0;

  /// So many letters of a line are its least, or it cannot be read.
  static const _leastLetters = 8;

  /// The height of a line of the text.
  double _row = 0;
  Size _room = Size.zero;
  Timer? _timer;
  bool _counts = true;
  int _characters = 0;
  List<ShownRow> _rows = const [];

  @override
  void initState() {
    super.initState();
    _start(replaces: false);
  }

  @override
  void didUpdateWidget(TerminalStrip oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (!identical(oldWidget.entry, widget.entry)) _start(replaces: true);
  }

  void _start({required bool replaces}) {
    final entry = widget.entry;
    final text = switch (entry) {
      CopyAsked(:final text) || PasteAsked(:final text) => text,
      Said() => '',
    };
    _characters = text.characters.length;
    _rows = shownRows(text);
    for (final each in [_scroll, _whole]) {
      if (each.hasClients) each.jumpTo(0);
    }

    final byPerson = entry is PasteAsked && entry.byPerson;
    _timer?.cancel();
    _counts = entry is Said || byPerson && !replaces;
    if (!_counts) {
      _timer = Timer(_unread, () => _counts = true);
    } else if (entry is Said) {
      _timer = Timer(const Duration(seconds: 8), _dismiss);
    }
    // The person asked for their paste with a key and answers with one; what a program asks never takes the keyboard. Where the
    // keyboard was on an answer to the one before, it goes to the one that does nothing.
    if (byPerson || replaces && _all.hasFocus) {
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (mounted) _no.requestFocus();
      });
    }
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (!mounted) return;
      FocusManager.instance.applyFocusChangesIfNeeded();
      _reveal();
    });
  }

  @override
  void dispose() {
    _timer?.cancel();
    _all.dispose();
    _no.dispose();
    _scroll.dispose();
    _whole.dispose();
    super.dispose();
  }

  void _dismiss() => widget.onAnswer(yes: false);

  void _yes({bool always = false}) {
    if (_counts) widget.onAnswer(yes: true, always: always);
  }

  /// The text first, brought into view where the pane has no room for all of the strip; at its end the strip itself.
  void _scrollBy(double lines) {
    if (_scroll.hasClients && _canGo(_scroll.position, lines)) {
      if (!_reveal(all: true)) _go(_scroll, lines);
    } else if (_whole.hasClients) {
      _go(_whole, lines);
    }
  }

  static bool _canGo(ScrollPosition at, double lines) =>
      lines < 0 ? at.extentBefore > 0 : at.extentAfter > 0;

  void _go(ScrollController which, double lines) {
    final at = which.position;
    final by = lines.abs() == 1
        ? lines * _row
        : lines.sign * at.viewportDimension;
    which.jumpTo((at.pixels + by).clamp(0, at.maxScrollExtent).toDouble());
  }

  /// Scrolls the strip as little as it takes until the first line of the text is in view, or with [all] every one that its list shows,
  /// and the answer that has the keyboard where there is room for both; false where it was.
  bool _reveal({bool all = false}) {
    final box = _list.currentContext?.findRenderObject();
    if (box is! RenderBox || !_whole.hasClients) return false;
    final at = _whole.position;
    final top =
        RenderAbstractViewport.of(box).getOffsetToReveal(box, 0).offset +
        _overList;
    final bottom = top + (all ? box.size.height - _overList : _row);
    final no = _no.hasFocus ? _no.context?.findRenderObject() : null;
    final answer = no == null
        ? 0.0
        : RenderAbstractViewport.of(no).getOffsetToReveal(no, 1).offset;
    final to = math
        .min(
          [at.pixels, bottom - at.viewportDimension, answer].reduce(math.max),
          top,
        )
        .clamp(0, at.maxScrollExtent)
        .toDouble();
    if ((to - at.pixels).abs() < 1) return false;
    _whole.jumpTo(to);
    return true;
  }

  String _words(ShellWords words) => switch (widget.entry) {
    CopyAsked() => words.terminalCopyAsked(
      _characters,
      lines: _rows.where((row) => row.number != null).length,
    ),
    PasteAsked(:final lines) => words.terminalPasteAsked(lines),
    Said(:final why) => switch (why) {
      TerminalNotice.takesNothing => words.terminalTakesNothing,
      TerminalNotice.nothingToPaste => words.terminalNothingToPaste,
      TerminalNotice.pasteRefused => words.terminalPasteRefused,
      TerminalNotice.copyRefused => words.terminalCopyRefused,
      TerminalNotice.linkRefused => words.terminalLinkRefused,
      TerminalNotice.copiesOver => words.terminalCopiesOver,
      TerminalNotice.pasteLate => words.terminalPasteLate,
    },
  };

  @override
  Widget build(BuildContext context) {
    final words = ShellWords.of(context);
    final look = LookTokens.of(context);
    final font = TerminalLook.of(context);
    final small = Theme.of(context).textTheme.bodySmall
        ?.copyWith(color: look.text);
    final code = small?.copyWith(
      fontFamily: font.fontFamily,
      fontFamilyFallback: font.fontFamilyFallback,
    );
    return Semantics(
      container: true,
      explicitChildNodes: true,
      child: Material(
        color: look.raised,
        shape: Border(bottom: BorderSide(color: look.border)),
        child: CallbackShortcuts(
          bindings: {
            const SingleActivator(LogicalKeyboardKey.escape): _dismiss,
            if (_rows.isNotEmpty) ...{
              const SingleActivator(LogicalKeyboardKey.arrowUp): () =>
                  _scrollBy(-1),
              const SingleActivator(LogicalKeyboardKey.arrowDown): () =>
                  _scrollBy(1),
              const SingleActivator(LogicalKeyboardKey.pageUp): () =>
                  _scrollBy(-2),
              const SingleActivator(LogicalKeyboardKey.pageDown): () =>
                  _scrollBy(2),
            },
          },
          child: Focus(
            focusNode: _all,
            child: LayoutBuilder(
              builder: (context, room) {
                final letter = _letterOf(code);
                final row = _row = letter.height;
                if (_room != room.biggest) {
                  _room = room.biggest;
                  WidgetsBinding.instance.addPostFrameCallback((_) {
                    if (mounted) _reveal();
                  });
                }
                final wide = room.maxWidth - _beside;
                final least = _leastLetters * letter.width;
                final numbers = _digits == 0 ? 0 : _digits + 2;
                final numbered = wide - numbers * letter.width >= least;
                final fits =
                    _rows.isEmpty || room.maxHeight >= 2 * row && wide >= least;
                return Scrollbar(
                  controller: _whole,
                  thumbVisibility: true,
                  child: SingleChildScrollView(
                    controller: _whole,
                    primary: false,
                    padding: const EdgeInsetsDirectional.fromSTEB(
                      _left,
                      8,
                      _right,
                      8,
                    ),
                    child: Column(
                      mainAxisSize: MainAxisSize.min,
                      crossAxisAlignment: CrossAxisAlignment.stretch,
                      children: [
                        Semantics(
                          liveRegion: true,
                          child: Text(_words(words), style: small),
                        ),
                        if (_rows.isNotEmpty)
                          _text(
                            code,
                            look.muted,
                            numbered: numbered,
                            // Less than the pane, so that a finger beside it scrolls the strip.
                            math.max(row, math.min(180, room.maxHeight * .6)),
                          ),
                        Align(
                          alignment: AlignmentDirectional.centerEnd,
                          child: Wrap(
                            alignment: WrapAlignment.end,
                            children: _answers(words, canSay: fits),
                          ),
                        ),
                      ],
                    ),
                  ),
                );
              },
            ),
          ),
        ),
      ),
    );
  }

  Size _letterOf(TextStyle? style) {
    final painter = TextPainter(
      text: TextSpan(text: 'x', style: style),
      textDirection: TextDirection.ltr,
      textScaler: MediaQuery.textScalerOf(context),
    )..layout();
    final size = painter.size;
    painter.dispose();
    return size;
  }

  /// Of the number of the last line; 0 for a single one, which has none.
  int get _digits =>
      _rows.isEmpty || _rows.last.line == 1 ? 0 : '${_rows.last.line}'.length;

  /// All of it, each line with its number, so that where one is drawn over several rows it is not taken for more.
  Widget _text(
    TextStyle? style,
    Color muted,
    double height, {
    required bool numbered,
  }) {
    final digits = _digits;
    return Container(
      key: _list,
      constraints: BoxConstraints(maxHeight: height + _overList),
      padding: const EdgeInsets.only(top: _overList),
      child: Directionality(
        textDirection: TextDirection.ltr,
        child: ScrollConfiguration(
          behavior: ScrollConfiguration.of(context).copyWith(scrollbars: false),
          child: Scrollbar(
            controller: _scroll,
            thumbVisibility: true,
            child: ListView.builder(
              controller: _scroll,
              primary: false,
              shrinkWrap: true,
              padding: const EdgeInsets.only(right: _bar),
              itemCount: _rows.length,
              itemBuilder: (context, index) {
                final row = _rows[index];
                return Row(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    if (numbered && digits > 0)
                      ExcludeSemantics(
                        child: Text(
                          '${row.number ?? ''}'
                              .padLeft(digits)
                              .padRight(digits + 2),
                          style: style?.copyWith(color: muted),
                        ),
                      ),
                    Expanded(child: _line(shownPlainly(row.text), style)),
                  ],
                );
              },
            ),
          ),
        ),
      ),
    );
  }

  Widget _line(String shown, TextStyle? style) =>
      Text(inTypedOrder(shown), semanticsLabel: shown, style: style);

  /// With [canSay] false there is a no alone: nobody says yes to what they have no room to read.
  List<Widget> _answers(ShellWords words, {required bool canSay}) {
    // A yes is a button of its own for each question: a press begun on the one before does not end on it.
    Widget button(String label, VoidCallback onPressed) => TextButton(
      key: ValueKey((widget.entry, label)),
      onPressed: canSay ? onPressed : null,
      child: Text(label),
    );
    // Counts at once: at worst it refuses what the person had no time to read.
    Widget no(String label) =>
        TextButton(focusNode: _no, onPressed: _dismiss, child: Text(label));
    return switch (widget.entry) {
      CopyAsked() => [
        button(words.terminalAlways, () => _yes(always: true)),
        no(words.terminalDont),
        button(words.terminalCopy, _yes),
      ],
      PasteAsked(:final byPerson) => [
        if (byPerson && widget.onAsksNoMore != null)
          button(words.terminalPasteUnasked, () {
            if (!_counts) return;
            widget.onAsksNoMore!();
            _yes();
          }),
        no(words.terminalDont),
        button(words.terminalPaste, _yes),
      ],
      Said() => [no(words.dismissNotice)],
    };
  }
}
