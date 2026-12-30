import 'dart:async';

import 'package:material_ui/material_ui.dart';

import '../../look.dart';
import '../files/calls.dart' show copyText;
import '../text_marks.dart';
import 'dialog.dart';
import 'focus_ring.dart';
import 'notices.dart';
import 'shell_words.dart';
import 'tool_button.dart';

// None of this is for a secret: what it could not copy stays on the screen to be read. `copySecret` is for those.

const _saidFor = Duration(seconds: 2);

/// Copies [text] for an entry of a menu or a shortcut and says so in a notice, or where the system refused shows the text in
/// a dialog, selected, to be copied by hand. Answers whether it is on the clipboard.
///
/// Call it from the click or key, awaiting nothing before it. [done] names what was copied in place of
/// [ShellWords.copied]; it must not hold the text, which goes in no notice.
Future<bool> copyAndSay(
  BuildContext context,
  String text, {
  String? done,
}) async {
  // Taken now: the menu that asked may be gone by the time the answer comes.
  final notices = ShellNotices.maybeOf(context);
  final says = done ?? ShellWords.of(context).copied;
  final refused = _shownWhenRefused(context, text);
  final copied = await copyText(context, text);
  if (copied) {
    // Only the last copy is on the clipboard: it takes the place of what is shown.
    notices?.show(says, kind: NoticeKind.success, replace: true);
  } else {
    refused();
  }
  return copied;
}

/// Shows [text] to be copied by hand, from where [context] is or was.
VoidCallback _shownWhenRefused(BuildContext context, String text) {
  final navigator = Navigator.of(context, rootNavigator: true);
  return () {
    if (!navigator.mounted) return;
    final from = context.mounted ? context : navigator.context;
    final words = ShellWords.of(from);
    unawaited(
      showShellDialog<void>(
        from,
        builder: (context) => ShellDialog(
          title: words.notCopied,
          body: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              Text(words.copyRefused),
              const SizedBox(height: 12),
              _ByHand(text, outlined: true),
            ],
          ),
          actions: [
            TextButton(
              onPressed: () => Navigator.of(context).pop(),
              child: Text(words.closeDialog),
            ),
          ],
        ),
      ),
    );
  };
}

/// A button that copies [text] from the window it is pressed in and says that it did: its icon is a check for two seconds,
/// which a screen reader is told. Where the system refuses, a dialog shows the text, selected, to be copied by hand.
///
/// Not for a secret: `SecretText` and `copySecret` are.
class CopyButton extends StatelessWidget {
  const CopyButton(
    this.text, {
    super.key,
    this.tooltip,
    this.label,
    this.icon = Icons.copy,
    this.focusNode,
    this.autofocus = false,
    this.onCopied,
  });

  final String text;

  /// What it does, for a pointer and a screen reader: [ShellWords.copy] when null. Of a button with a [label], shown only
  /// when given.
  final String? tooltip;

  /// Words on the button, beside the icon.
  final String? label;

  final IconData icon;
  final FocusNode? focusNode;
  final bool autofocus;

  /// Told after a press whether the text is on the clipboard, while the button is there and says the same text.
  final ValueChanged<bool>? onCopied;

  @override
  Widget build(BuildContext context) => _Copying(
    text,
    tooltip: tooltip,
    label: label,
    icon: icon,
    focusNode: focusNode,
    autofocus: autofocus,
    onCopied: onCopied,
  );
}

/// A value the person is to take elsewhere, with a button that copies it. Where the system refuses, the value is selected
/// where it stands, with the keys on it, and a line under it says so.
///
/// Not for a secret: `SecretText` is.
class CopyableText extends StatefulWidget {
  const CopyableText(this.text, {super.key, this.tooltip, this.style});

  final String text;

  /// Of the button, as [CopyButton.tooltip]: name the value where there are several.
  final String? tooltip;

  /// Over the theme's `bodyMedium`.
  final TextStyle? style;

  @override
  State<CopyableText> createState() => _CopyableTextState();
}

class _CopyableTextState extends State<CopyableText> {
  /// How many copies were refused in a row: each selects the value again.
  int _refused = 0;

  @override
  void didUpdateWidget(CopyableText old) {
    super.didUpdateWidget(old);
    if (old.text != widget.text) _refused = 0;
  }

  @override
  Widget build(BuildContext context) {
    final look = LookTokens.of(context);
    final theme = Theme.of(context).textTheme;
    final style = (theme.bodyMedium ?? const TextStyle())
        .copyWith(color: look.text)
        .merge(widget.style);
    return Column(
      mainAxisSize: MainAxisSize.min,
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Row(
          mainAxisSize: MainAxisSize.min,
          children: [
            Flexible(
              child: _refused > 0
                  ? _ByHand(widget.text, key: ValueKey(_refused), style: style)
                  : MetaData(
                      metaData: TextMark.area,
                      child: SelectableText(widget.text, style: style),
                    ),
            ),
            const SizedBox(width: 8),
            _Copying(
              widget.text,
              tooltip: widget.tooltip,
              onCopied: (copied) =>
                  setState(() => _refused = copied ? 0 : _refused + 1),
              saysRefusal: false,
            ),
          ],
        ),
        if (_refused > 0)
          Padding(
            padding: const EdgeInsets.only(top: 4),
            child: Semantics(
              liveRegion: true,
              child: Text(
                ShellWords.of(context).copyRefused,
                style: theme.bodySmall?.copyWith(color: look.danger),
              ),
            ),
          ),
      ],
    );
  }
}

/// The button of the two, which keeps what it has to say.
class _Copying extends StatefulWidget {
  const _Copying(
    this.text, {
    this.tooltip,
    this.label,
    this.icon = Icons.copy,
    this.focusNode,
    this.autofocus = false,
    this.onCopied,
    this.saysRefusal = true,
  });

  final String text;
  final String? tooltip;
  final String? label;
  final IconData icon;
  final FocusNode? focusNode;
  final bool autofocus;
  final ValueChanged<bool>? onCopied;

  /// False where what holds the button shows the refusal itself.
  final bool saysRefusal;

  @override
  State<_Copying> createState() => _CopyingState();
}

class _CopyingState extends State<_Copying> {
  bool _done = false;
  Timer? _over;

  @override
  void didUpdateWidget(_Copying old) {
    super.didUpdateWidget(old);
    if (old.text != widget.text) {
      _over?.cancel();
      _done = false;
    }
  }

  @override
  void dispose() {
    _over?.cancel();
    super.dispose();
  }

  Future<void> _copy() async {
    final text = widget.text;
    final refused = widget.saysRefusal
        ? _shownWhenRefused(context, text)
        : null;
    final copied = await copyText(context, text);
    if (!copied) refused?.call();
    if (!mounted || text != widget.text) return;
    _over?.cancel();
    setState(() => _done = copied);
    if (copied) {
      _over = Timer(_saidFor, () => setState(() => _done = false));
    }
    widget.onCopied?.call(copied);
  }

  @override
  Widget build(BuildContext context) {
    final look = LookTokens.of(context);
    final words = ShellWords.of(context);
    final icon = _done ? Icons.check : widget.icon;
    final color = _done ? look.success : null;
    final label = widget.label;
    if (label != null) {
      final button = TextButton.icon(
        focusNode: widget.focusNode,
        autofocus: widget.autofocus,
        style: ButtonStyle(
          side: ringSide(
            context,
            themed: Theme.of(context).textButtonTheme.style,
          ),
        ),
        onPressed: _copy,
        icon: Icon(icon, size: ToolButton.iconSizeOf(context), color: color),
        label: Semantics(
          liveRegion: _done,
          child: Text(_done ? words.copied : label),
        ),
      );
      final tooltip = widget.tooltip;
      return tooltip == null
          ? button
          : Tooltip(message: tooltip, child: button);
    }
    final says = _done ? words.copied : widget.tooltip ?? words.copy;
    final side = ToolButton.sizeOf(context);
    final radius = BorderRadius.circular(look.controlRadius * .75);
    return FocusRing(
      radius: radius,
      child: Tooltip(
        message: says,
        excludeFromSemantics: true,
        child: IconButton(
          focusNode: widget.focusNode,
          autofocus: widget.autofocus,
          onPressed: _copy,
          style: ButtonStyle(
            side: const WidgetStatePropertyAll(BorderSide.none),
            fixedSize: WidgetStatePropertyAll(Size.square(side)),
            minimumSize: WidgetStatePropertyAll(Size.square(side)),
            padding: const WidgetStatePropertyAll(EdgeInsets.zero),
            visualDensity: VisualDensity.standard,
            tapTargetSize: MaterialTapTargetSize.shrinkWrap,
            shape: WidgetStatePropertyAll(
              RoundedRectangleBorder(borderRadius: radius),
            ),
          ),
          icon: Semantics(
            liveRegion: _done,
            child: Icon(
              icon,
              semanticLabel: says,
              size: ToolButton.iconSizeOf(context),
              color: color ?? look.muted,
            ),
          ),
        ),
      ),
    );
  }
}

/// A text to be copied by hand: whole, selected, with the keys on it, so that Ctrl+C or a held finger takes it.
class _ByHand extends StatefulWidget {
  const _ByHand(this.text, {super.key, this.style, this.outlined = false});

  final String text;
  final TextStyle? style;
  final bool outlined;

  @override
  State<_ByHand> createState() => _ByHandState();
}

class _ByHandState extends State<_ByHand> {
  late final _text = TextEditingController.fromValue(
    TextEditingValue(
      text: widget.text,
      selection: TextSelection(baseOffset: 0, extentOffset: widget.text.length),
    ),
  );

  @override
  void dispose() {
    _text.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => TextField(
    controller: _text,
    autofocus: true,
    readOnly: true,
    minLines: 1,
    maxLines: widget.outlined ? 8 : null,
    // With hints, even none, a browser keeps the field and its text in the page after it closes.
    autofillHints: null,
    style: widget.style,
    decoration: widget.outlined
        ? const InputDecoration(isDense: true, border: OutlineInputBorder())
        : const InputDecoration.collapsed(hintText: null),
  );
}
