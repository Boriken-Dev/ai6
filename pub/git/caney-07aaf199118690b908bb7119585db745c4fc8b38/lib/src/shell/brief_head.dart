// The head of a brief row and what unfolds under it, for an ItemTable's row and a BriefCard alike. caney's own: no
// library exports it.
import 'dart:math' as math;

import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../../look.dart';
import 'button_line.dart';
import 'item_brief.dart';
import 'line_end.dart';
import 'shell_look.dart';
import 'shell_words.dart';
import 'tool_button.dart';

/// The room inside a brief card: [own], else the theme's.
EdgeInsets briefPaddingOf(BuildContext context, [EdgeInsetsGeometry? own]) =>
    (own ??
            ShellLook.of(context).briefPadding ??
            const EdgeInsetsDirectional.fromSTEB(12, 6, 4, 6))
        .resolve(Directionality.of(context));

/// What [key] asks of a brief head, as in a tree: true to unfold for the arrow to the line's end, false to fold for
/// the one to its start, null for another key.
bool? briefKey(BuildContext context, LogicalKeyboardKey key) {
  final rtl = Directionality.of(context) == TextDirection.rtl;
  return switch (key) {
    LogicalKeyboardKey.arrowRight => !rtl,
    LogicalKeyboardKey.arrowLeft => rtl,
    _ => null,
  };
}

/// What [brief] says, with the arrow that unfolds it.
class BriefHead extends StatelessWidget {
  const BriefHead({
    super.key,
    required this.brief,
    required this.padding,
    required this.minHeight,
    required this.open,
    required this.onUnfold,
    this.lead,
  });

  final ItemBrief brief;
  final EdgeInsets padding;
  final double minHeight;
  final bool open;

  /// The arrow's press; null draws no arrow.
  final VoidCallback? onUnfold;

  /// Before the lines, with its own room at the start: a row's checkbox.
  final Widget? lead;

  @override
  Widget build(BuildContext context) {
    final look = LookTokens.of(context);
    final theme = Theme.of(context).textTheme;
    final muted = theme.bodySmall?.copyWith(color: look.muted);
    final rtl = Directionality.of(context) == TextDirection.rtl;
    final rest = [
      for (final part in brief.rest)
        if (part != null && part.trim().isNotEmpty) part,
    ].join(' · ');
    final lines = Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      mainAxisSize: MainAxisSize.min,
      children: [
        Row(
          // By a name of several lines, the sign and the end stay beside the first.
          crossAxisAlignment: brief.nameLines > 1
              ? CrossAxisAlignment.start
              : CrossAxisAlignment.center,
          children: [
            if (brief.sign case final sign?) ...[
              sign,
              const SizedBox(width: 6),
            ],
            // The card says it already.
            Expanded(
              child: ExcludeSemantics(
                child: Text(
                  brief.name,
                  maxLines: brief.nameLines,
                  overflow: TextOverflow.ellipsis,
                  style: theme.titleSmall,
                ),
              ),
            ),
            if (brief.end case final end?) ...[
              const SizedBox(width: 8),
              Padding(
                padding: EdgeInsets.only(top: brief.nameLines > 1 ? 2 : 0),
                child: Text(end, style: muted),
              ),
            ],
          ],
        ),
        if (brief.wrong case final wrong?)
          Text(
            wrong,
            maxLines: 2,
            overflow: TextOverflow.ellipsis,
            style: theme.bodySmall?.copyWith(
              color: switch (brief.tone) {
                ItemTone.warning => look.warning,
                ItemTone.danger => look.danger,
                ItemTone.muted => look.muted,
              },
              fontWeight: FontWeight.w600,
            ),
          ),
        if (rest.isNotEmpty)
          Text(
            rest,
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
            style: muted,
          ),
      ],
    );
    final arrow = onUnfold == null
        ? null
        : MergeSemantics(
            child: Semantics(
              expanded: open,
              child: ToolButton(
                icon: open ? Icons.expand_less : Icons.expand_more,
                tooltip: ShellWords.of(context)
                    .briefArrow(brief.name, open: open),
                onPressed: onUnfold,
              ),
            ),
          );
    // A finger's 48 reaches into the room at the end, where there is enough: the arrow is then laid over that room,
    // so nothing is drawn elsewhere for it.
    final side = ToolButton.sizeOf(context);
    final over = (kMinInteractiveDimension - side) / 2;
    final atEnd = rtl ? padding.left : padding.right;
    final roomy = arrow != null && side >= 40 && over > 0 && atEnd >= over;
    final row = Padding(
      padding: EdgeInsets.fromLTRB(
        rtl
            ? padding.left + (roomy ? side : 0)
            : (lead != null ? 0 : padding.left),
        padding.top,
        rtl
            ? (lead != null ? 0 : padding.right)
            : padding.right + (roomy ? side : 0),
        padding.bottom,
      ),
      child: Row(
        children: [
          ?lead,
          Expanded(child: lines),
          if (!roomy) ?arrow,
        ],
      ),
    );
    return ConstrainedBox(
      constraints: BoxConstraints(
        minHeight: roomy
            ? math.max(minHeight, side + padding.vertical)
            : minHeight,
      ),
      child: !roomy
          ? row
          : Stack(
              fit: StackFit.passthrough,
              children: [
                row,
                PositionedDirectional(
                  end: atEnd - over,
                  top: math.max(0, padding.top - padding.bottom),
                  bottom: math.max(0, padding.bottom - padding.top),
                  child: Center(child: FingerTargets(child: arrow)),
                ),
              ],
            ),
    );
  }
}

/// What unfolds under a [BriefHead]: [content] between the sides of [padding], then a line of buttons, [footer] at its
/// start and [end] at its end. A text button at the start of [footer] has its words on the content's line.
class BriefBody extends StatelessWidget {
  const BriefBody({
    super.key,
    required this.padding,
    required this.content,
    this.footer,
    this.end,
  });

  final EdgeInsets padding;
  final List<Widget> content;
  final Widget? footer, end;

  @override
  Widget build(BuildContext context) {
    final rtl = Directionality.of(context) == TextDirection.rtl;
    final start = rtl ? padding.right : padding.left;
    // The line of buttons reaches as far as the arrow, and starts early enough for a button's own side.
    final room = math.min(ButtonLine.side, start);
    final edge = math.min(rtl ? padding.left : padding.right, start);
    final line = switch ((footer, end)) {
      (null, null) => null,
      (null, final end?) => Align(
        alignment: AlignmentDirectional.centerEnd,
        child: ButtonLine.buttons(context, end),
      ),
      (final footer?, final end) => LineEnd(
        main: ButtonLine(
          start: room,
          end: end == null ? start - edge : 0,
          child: footer,
        ),
        end: end == null ? null : ButtonLine.buttons(context, end),
      ),
    };
    return Padding(
      padding: EdgeInsets.only(bottom: padding.bottom),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        mainAxisSize: MainAxisSize.min,
        children: [
          if (content.isNotEmpty)
            Padding(
              padding: EdgeInsets.symmetric(horizontal: start),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                mainAxisSize: MainAxisSize.min,
                children: content,
              ),
            ),
          if (line != null)
            Padding(
              padding: EdgeInsetsDirectional.only(
                start: start - room,
                top: 6,
                end: edge,
              ),
              child: line,
            ),
        ],
      ),
    );
  }
}
