import 'dart:math' as math;

import 'package:material_ui/material_ui.dart';

import '../../look.dart';
import 'edges.dart';
import 'focus_mark.dart';
import 'focus_ring.dart';
import 'reach.dart';
import 'selectable_text_area.dart';
import 'tool_button.dart';

/// Rows that belong together, in a card with a line between two, under a title.
class SettingsGroup extends StatelessWidget {
  const SettingsGroup({
    super.key,
    this.title,
    this.description,
    this.trailing,
    required this.children,
  });

  final String? title;
  final String? description;

  /// At the end of the title's line.
  final Widget? trailing;

  final List<Widget> children;

  @override
  Widget build(BuildContext context) {
    final look = LookTokens.of(context);
    final text = Theme.of(context).textTheme;
    final corner = BorderRadius.circular(look.radius);
    final group = Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      mainAxisSize: MainAxisSize.min,
      children: [
        if (title != null || description != null || trailing != null)
          Padding(
            padding: const EdgeInsetsDirectional.fromSTEB(4, 0, 4, 8),
            child: Row(
              children: [
                Expanded(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      if (title case final title?)
                        Semantics(
                          header: true,
                          child: Text(
                            title,
                            style: text.titleSmall?.copyWith(color: look.text),
                          ),
                        ),
                      if (description case final description?)
                        Text(
                          description,
                          style: text.bodySmall?.copyWith(color: look.muted),
                        ),
                    ],
                  ),
                ),
                ?trailing,
              ],
            ),
          ),
        DecoratedBox(
          position: DecorationPosition.foreground,
          decoration: BoxDecoration(
            border: Border.all(color: look.border),
            borderRadius: corner,
          ),
          child: Material(
            color: look.surface,
            borderRadius: corner,
            clipBehavior: Clip.antiAlias,
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              mainAxisSize: MainAxisSize.min,
              children: [
                for (final (index, child) in children.indexed) ...[
                  if (index > 0)
                    Divider(height: 1, thickness: 1, color: look.border),
                  child,
                ],
              ],
            ),
          ),
        ),
      ],
    );
    return PartText(child: group);
  }
}

/// One setting: a title and what it does at the start, its control at the end, or under them where the row is narrow.
/// With [onTap] the row is one button, pressed anywhere on it.
class SettingsRow extends StatelessWidget {
  const SettingsRow({
    super.key,
    required this.title,
    this.description,
    this.content,
    this.leading,
    this.note,
    this.control,
    this.below,
    this.indented = false,
    this.enabled = true,
    this.controlEnabled = true,
    this.controlSaysTitle = false,
    this.value,
    this.onTap,
    this.autofocus = false,
    this.after = const [],
  }) : _merged = false,
       assert(onTap == null || control == null),
       assert(!autofocus || onTap != null);

  const SettingsRow._switch({
    required this.title,
    this.description,
    this.leading,
    this.note,
    this.control,
    this.indented = false,
    this.enabled = true,
    this.onTap,
  }) : content = null,
       below = null,
       value = null,
       autofocus = false,
       after = const [],
       controlEnabled = true,
       controlSaysTitle = false,
       _merged = true;

  final String title;
  final String? description;

  /// Drawn in place of [description]: prose with a link in it, or a line in a style of its own.
  final Widget? content;

  final Widget? leading;

  /// Beside the title: that the value is kept on this computer only, or who fixed it.
  final Widget? note;

  /// It gets at most 6 tenths of the row, so a `SegmentedChoice` is a menu where it is too wide for that.
  final Widget? control;

  /// In the whole width under the title and the control.
  final Widget? below;

  /// A setting of the one above it.
  final bool indented;

  /// False: all of it is faint, and nothing in it can be used.
  final bool enabled;

  /// False: the control alone is, as for a value that is fixed elsewhere.
  final bool controlEnabled;

  /// The control says the title to a screen reader itself, as a `SegmentedChoice` with this title as its label does.
  final bool controlSaysTitle;

  /// A word or a mark at the end of the row, there at every width: at most half of it. Heard with the title.
  final Widget? value;

  /// The row is pressed: anywhere on it, by Enter and by a remote's OK. What is in it is then part of the press, so a row
  /// with this has no [control], and its buttons and links are in [after].
  final VoidCallback? onTap;

  /// The row has the focus as it comes up. Only with [onTap].
  final bool autofocus;

  /// Buttons at the end of the row, each pressed for itself.
  final List<Widget> after;

  final bool _merged;

  /// The least height of a row where arrows may steer.
  static const _leastByArrows = 56.0;

  static Widget _off(Widget child, double opacity) => Opacity(
    opacity: opacity,
    child: IgnorePointer(child: ExcludeFocus(child: child)),
  );

  @override
  Widget build(BuildContext context) {
    final look = LookTokens.of(context);
    final text = Theme.of(context).textTheme;
    final compact = compactnessOf(context);
    Widget held(Widget child) =>
        controlEnabled || !enabled ? child : _off(child, 0.55);
    final said =
        content ??
        switch (description) {
          final words? => Text(
            words,
            style: text.bodySmall?.copyWith(color: look.muted),
          ),
          null => null,
        };
    Widget words = Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      mainAxisSize: MainAxisSize.min,
      children: [
        Wrap(
          crossAxisAlignment: WrapCrossAlignment.center,
          spacing: 8,
          runSpacing: 2,
          children: [
            Text(
              title,
              style: (compact > 0.5 ? text.bodyMedium : text.bodyLarge)
                  ?.copyWith(color: look.text),
            ),
            if (note case final note?)
              DefaultTextStyle.merge(
                style: text.bodySmall?.copyWith(color: look.muted),
                child: note,
              ),
          ],
        ),
        if (said != null)
          Padding(padding: const EdgeInsets.only(top: 2), child: said),
      ],
    );
    if (controlSaysTitle) words = ExcludeSemantics(child: words);
    if (value case final value?) {
      final beside = words;
      words = LayoutBuilder(
        builder: (context, room) => Row(
          children: [
            Expanded(child: beside),
            const SizedBox(width: 12),
            ConstrainedBox(
              constraints: BoxConstraints(maxWidth: room.maxWidth / 2),
              child: DefaultTextStyle.merge(
                style: text.bodyMedium?.copyWith(color: look.muted),
                textAlign: TextAlign.end,
                child: IconTheme.merge(
                  data: IconThemeData(color: look.muted),
                  child: value,
                ),
              ),
            ),
          ],
        ),
      );
    }
    if (content != null || value != null || after.isNotEmpty) {
      // What the row says is heard as one; a button or a link there stays its own.
      words = Semantics(container: true, child: words);
    }
    if (leading case final leading?) {
      words = Row(
        children: [
          leading,
          const SizedBox(width: 12),
          Expanded(child: words),
        ],
      );
    }
    // Where a remote steers. Where it may take turns with a pointer, by either, so that nothing moves as they change over.
    final tall = byArrows(context) || steeringTurns(context);
    Widget row = ConstrainedBox(
      constraints: BoxConstraints(minHeight: tall ? _leastByArrows : 0),
      child: Padding(
        padding: EdgeInsetsDirectional.fromSTEB(
          indented ? 40 : 16,
          12 - 3 * compact,
          16,
          12 - 3 * compact,
        ),
        child: Column(
          mainAxisAlignment: MainAxisAlignment.center,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          mainAxisSize: MainAxisSize.min,
          children: [
            if (control case final control?)
              LayoutBuilder(
                builder: (context, room) {
                  final narrow =
                      !_merged &&
                      room.maxWidth <
                          MediaQuery.textScalerOf(context).scale(1) * 380;
                  // One shape for both, so that a field in the control keeps its state as the row gets narrow.
                  return Flex(
                    direction: narrow ? Axis.vertical : Axis.horizontal,
                    mainAxisSize: MainAxisSize.min,
                    crossAxisAlignment: narrow
                        ? CrossAxisAlignment.start
                        : CrossAxisAlignment.center,
                    children: [
                      Flexible(
                        flex: narrow ? 0 : 1,
                        fit: narrow ? FlexFit.loose : FlexFit.tight,
                        child: words,
                      ),
                      SizedBox(width: narrow ? 0 : 16, height: narrow ? 8 : 0),
                      ConstrainedBox(
                        constraints: BoxConstraints(
                          maxWidth: narrow
                              ? room.maxWidth
                              : math.max(0, room.maxWidth * 0.6),
                        ),
                        child: held(control),
                      ),
                    ],
                  );
                },
              )
            else
              words,
            if (below case final below?)
              Padding(
                padding: const EdgeInsets.only(top: 8),
                child: held(below),
              ),
          ],
        ),
      ),
    );
    if (_merged) row = MergeSemantics(child: row);
    if (onTap case final onTap?) {
      // A switch has the focus itself, and its row only takes the press.
      row = InkWell(
        onTap: onTap,
        canRequestFocus: !_merged,
        autofocus: autofocus,
        child: row,
      );
      if (!_merged) {
        row = MergeSemantics(
          child: Semantics(
            button: true,
            enabled: enabled,
            child: FocusRing(
              radius: BorderRadius.circular(look.radius),
              child: row,
            ),
          ),
        );
      }
    }
    if (after.isNotEmpty) {
      row = Row(
        children: [
          Expanded(child: row),
          ...after,
          const SizedBox(width: 8),
        ],
      );
    }
    return ArrowRow(child: enabled ? row : _off(row, 0.45));
  }
}

/// A [SettingsRow] that is on or off: a press anywhere on it changes it, and a screen reader hears one switch.
class SettingsSwitch extends StatelessWidget {
  const SettingsSwitch({
    super.key,
    required this.title,
    this.description,
    this.leading,
    this.note,
    required this.value,
    required this.onChanged,
    this.indented = false,
  });

  final String title;
  final String? description;
  final Widget? leading, note;
  final bool value;

  /// Null: the row is faint and cannot be changed.
  final ValueChanged<bool>? onChanged;

  final bool indented;

  /// The outline of the switch while it has the focus and keys are in use.
  Widget _switch(BuildContext context) {
    final look = LookTokens.of(context), width = ShellReach.of(context).ring;
    BorderSide? ring(Set<WidgetState> states) =>
        focusSide(states, focusOnAccent(look), width);
    return Switch(
      value: value,
      onChanged: onChanged,
      // The whole row takes the press, so the switch needs no room around it for a finger.
      materialTapTargetSize: MaterialTapTargetSize.shrinkWrap,
      trackOutlineColor: WidgetStateProperty.resolveWith(
        (states) => ring(states)?.color,
      ),
      trackOutlineWidth: WidgetStateProperty.resolveWith(
        (states) => ring(states)?.width,
      ),
    );
  }

  @override
  Widget build(BuildContext context) => SettingsRow._switch(
    title: title,
    description: description,
    leading: leading,
    note: note,
    indented: indented,
    enabled: onChanged != null,
    onTap: onChanged == null ? null : () => onChanged!(!value),
    control: Builder(builder: _switch),
  );
}
