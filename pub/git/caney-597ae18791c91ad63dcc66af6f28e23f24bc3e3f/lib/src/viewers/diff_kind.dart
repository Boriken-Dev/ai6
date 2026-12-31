// A unified diff as a FileView shows it.
import 'dart:async';

import 'package:caney_core/diff.dart';
import 'package:material_ui/material_ui.dart';

import '../diff/diff_view.dart';
import '../shell/copy.dart';
import '../shell/shell_words.dart';
import '../shell/tool_button.dart';
import 'file.dart';
import 'find.dart';

final _part = RegExp(r'^(diff --git |@@ -\d)', multiLine: true);

/// Whether [file] reads as a unified diff with something in it.
bool isDiff(ViewedFile file) {
  final text = file.text;
  if (file.type != 'text/x-diff' || text == null) return false;
  return _part.hasMatch(text.length > 65536 ? text.substring(0, 65536) : text);
}

/// The changes of [text], with a button for wrapping and one that copies the text.
class DiffKindView extends StatefulWidget {
  const DiffKindView({
    super.key,
    required this.text,
    required this.find,
    required this.tools,
  });

  final String text;
  final FindController find;
  final ValueNotifier<List<Widget>> tools;

  @override
  State<DiffKindView> createState() => _DiffKindViewState();
}

class _DiffKindViewState extends State<DiffKindView> {
  late TextDiff _diff = readDiff(widget.text);
  final _wrap = ValueNotifier(true);

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted) _offer();
    });
  }

  @override
  void didUpdateWidget(DiffKindView old) {
    super.didUpdateWidget(old);
    if (old.text != widget.text) _diff = readDiff(widget.text);
  }

  @override
  void dispose() {
    _wrap.dispose();
    super.dispose();
  }

  void _offer() {
    final wrap = _wrap;
    widget.tools.value = [
      ValueListenableBuilder(
        valueListenable: wrap,
        builder: (context, on, _) => ToolButton(
          icon: Icons.wrap_text,
          tooltip: ShellWords.of(context).viewWrap,
          selected: on,
          onPressed: () => wrap.value = !on,
        ),
      ),
      Builder(
        builder: (context) => ToolButton(
          icon: Icons.copy,
          tooltip: ShellWords.of(context).viewCopyAll,
          onPressed: () => unawaited(copyAndSay(context, widget.text)),
        ),
      ),
    ];
  }

  @override
  Widget build(BuildContext context) => ValueListenableBuilder(
    valueListenable: _wrap,
    builder: (context, wrap, _) =>
        DiffView(diff: _diff, wrap: wrap, find: widget.find),
  );
}
