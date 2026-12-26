import 'dart:async';

import 'package:caney/window_files.dart' show copyText;
import 'package:flutter/foundation.dart' show defaultTargetPlatform;
import 'package:material_ui/material_ui.dart';

import '../shell/oo_notices.dart';
import '../theme/oo_tokens.dart';

/// Where a value the person is to copy stays on screen, so that a copy that did not happen still
/// leaves it there to take: [copy] asks the clipboard, and when it says no the value is selected
/// and says so ([OoShownValue] draws it, and [OoNotCopied] draws the line under it).
///
/// A target belongs to one value that is on screen: a dialog's state makes it, disposes it, and
/// gives it to the value and to the button that copies it.
class OoCopyTarget extends ChangeNotifier {
  /// Whether the last copy of this value did not reach the clipboard.
  bool get notCopied => _notCopied;
  bool _notCopied = false;

  void _fail() {
    _notCopied = true;
    notifyListeners();
  }

  void _reset() {
    if (!_notCopied) return;
    _notCopied = false;
    notifyListeners();
  }
}

/// How a person takes a value by hand: a phone or a tablet, in the app or in its browser, has no
/// keyboard to copy with.
String _byHand({required bool selected}) {
  final touch = switch (defaultTargetPlatform) {
    TargetPlatform.android || TargetPlatform.iOS => true,
    _ => false,
  };
  if (selected) {
    return touch
        ? 'It is selected: press and hold it, then choose Copy.'
        : 'It is selected: copy it with the keyboard.';
  }
  return touch
      ? 'Press and hold it on the page, then choose Copy.'
      : 'Select it on the page and copy it with the keyboard.';
}

/// Puts [text] on the clipboard through caney's `copyText`, which answers whether it is there,
/// and tells the person either way.
///
/// [done] is what the notice says when it is copied and [what] names the thing for the one that
/// says it was not ("Not copied: the key"): neither may hold [text] unless [textInNotice], which
/// is for a value that is no secret (an ID, a link to a page). A value that is shown once is
/// never put in a notice, a log or the semantics of one: give it a [target] and the value stays
/// on screen, selected, where the person copies it by hand.
Future<bool> copyToClipboard(
  BuildContext context,
  String text, {
  required String done,
  required String what,
  OoCopyTarget? target,
  bool textInNotice = false,
}) async {
  // Taken now: the clipboard may take as long as the person takes to answer a browser.
  final notices = OoNotice.of(context);
  target?._reset();
  final refused = textInNotice
      ? 'Not copied: $what. It is $text'
      : 'Not copied: $what. ${_byHand(selected: target != null)}';
  final copied = await copyText(context, text);
  if (copied) {
    notices
      ..passed(refused)
      ..show(done);
    return true;
  }
  target?._fail();
  notices.error(refused);
  return false;
}

/// A value shown to be copied: selectable text, which becomes a selected, read-only field
/// holding [text] (the focus in it, so Ctrl+C copies it) when the copy of its [target] did not
/// reach the clipboard.
class OoShownValue extends StatefulWidget {
  const OoShownValue({
    required this.text,
    required this.target,
    this.display,
    this.style,
    this.normal,
    super.key,
  });

  /// What a copy puts on the clipboard, and what is selected.
  final String text;

  /// What is drawn when it differs from [text] (an address with its invisible characters
  /// revealed); selecting then takes this.
  final String? display;

  final OoCopyTarget target;
  final TextStyle? style;

  /// What is drawn while nothing failed, when it is more than one selectable text (a list of
  /// codes, each in a line of its own).
  final Widget? normal;

  @override
  State<OoShownValue> createState() => _OoShownValueState();
}

class _OoShownValueState extends State<OoShownValue> {
  late final TextEditingController _controller = TextEditingController();
  final _focus = FocusNode();

  String get _shown => widget.display ?? widget.text;

  @override
  void initState() {
    super.initState();
    widget.target.addListener(_changed);
  }

  @override
  void didUpdateWidget(OoShownValue old) {
    super.didUpdateWidget(old);
    if (old.target != widget.target) {
      old.target.removeListener(_changed);
      widget.target.addListener(_changed);
    }
  }

  @override
  void dispose() {
    widget.target.removeListener(_changed);
    _controller.dispose();
    _focus.dispose();
    super.dispose();
  }

  void _changed() {
    if (!mounted) return;
    setState(() {});
    if (!widget.target.notCopied) return;
    _controller.value = TextEditingValue(
      text: _shown,
      selection: TextSelection(baseOffset: 0, extentOffset: _shown.length),
    );
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted) _focus.requestFocus();
    });
  }

  @override
  Widget build(BuildContext context) {
    if (!widget.target.notCopied) {
      return widget.normal ?? SelectableText(_shown, style: widget.style);
    }
    return TextField(
      key: const ValueKey('selected-value'),
      controller: _controller,
      focusNode: _focus,
      readOnly: true,
      // With hints, even none, a browser keeps the field and its text in the page after it closes.
      autofillHints: null,
      minLines: 1,
      maxLines: null,
      style: widget.style,
      decoration: const InputDecoration(
        isDense: true,
        border: OutlineInputBorder(),
      ),
    );
  }
}

/// The line under a value that was not copied; nothing while it was.
class OoNotCopied extends StatelessWidget {
  const OoNotCopied({required this.target, super.key});

  final OoCopyTarget target;

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: target,
    builder: (context, _) {
      if (!target.notCopied) return const SizedBox.shrink();
      return Padding(
        padding: const EdgeInsets.only(top: 6),
        child: Semantics(
          liveRegion: true,
          child: Text(
            'Not copied. ${_byHand(selected: true)}',
            style: TextStyle(color: OoTokens.of(context).danger),
          ),
        ),
      );
    },
  );
}

/// A dialog that shows a secret once, with a Copy button that keeps it on screen when the
/// copy does not happen. Closing the dialog drops the secret.
class OoShownOnceDialog extends StatefulWidget {
  const OoShownOnceDialog({
    required this.title,
    required this.note,
    required this.secret,
    required this.what,
    super.key,
  });

  final String title;
  final String note;
  final String secret;

  /// Names the secret for the notices ("the key"); never holds it.
  final String what;

  @override
  State<OoShownOnceDialog> createState() => _OoShownOnceDialogState();
}

class _OoShownOnceDialogState extends State<OoShownOnceDialog> {
  final _target = OoCopyTarget();

  @override
  void dispose() {
    _target.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => AlertDialog(
    title: Text(widget.title),
    content: Column(
      mainAxisSize: MainAxisSize.min,
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Text(widget.note),
        const SizedBox(height: 12),
        OoShownValue(text: widget.secret, target: _target),
        OoNotCopied(target: _target),
      ],
    ),
    actions: [
      TextButton(
        onPressed: () => unawaited(
          copyToClipboard(
            context,
            widget.secret,
            done: 'Copied ${widget.what}',
            what: widget.what,
            target: _target,
          ),
        ),
        child: const Text('Copy'),
      ),
      FilledButton(
        onPressed: () => Navigator.pop(context),
        child: const Text('Done'),
      ),
    ],
  );
}
