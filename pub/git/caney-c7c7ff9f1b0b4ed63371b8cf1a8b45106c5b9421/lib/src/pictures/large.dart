// A picture shown large over the page: its name, the viewer's own zoom and pan, and a button that closes it.
import 'package:caney_core/text.dart';
import 'package:material_ui/material_ui.dart';

import '../shell/dialog.dart';
import '../shell/shell_words.dart';
import '../shell/tool_button.dart';
import '../viewers/file.dart';
import '../viewers/picture_kind.dart';
import 'fit.dart';
import 'limits.dart';

/// Shows [picture] over the window of [context] until Escape, Back, the button or a press beside it.
Future<void> showPictureLarge(
  BuildContext context,
  NamedPicture picture,
  PictureLimits limits,
) => showShellDialog<void>(
  context,
  maxWidth: double.infinity,
  sheetBelow: 0,
  selectableText: false,
  label: oneLine(picture.name, keepEnd: true),
  builder: (context) => _Large(picture: picture, limits: limits),
);

class _Large extends StatefulWidget {
  const _Large({required this.picture, required this.limits});

  final NamedPicture picture;
  final PictureLimits limits;

  @override
  State<_Large> createState() => _LargeState();
}

class _LargeState extends State<_Large> {
  late final _file = ViewedFile(
    widget.picture.name,
    bytes: widget.picture.bytes,
  );

  /// The zoom buttons, offered by the picture once it knows its size.
  final _tools = ValueNotifier<List<Widget>>(const []);

  @override
  void dispose() {
    _tools.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => SizedBox.expand(
    child: Column(
      children: [
        Padding(
          padding: const EdgeInsetsDirectional.fromSTEB(16, 4, 4, 4),
          child: Row(
            children: [
              Expanded(
                child: Text(
                  oneLine(_file.name, keepEnd: true),
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                ),
              ),
              ValueListenableBuilder(
                valueListenable: _tools,
                builder: (context, tools, _) =>
                    Row(mainAxisSize: MainAxisSize.min, children: tools),
              ),
              ToolButton(
                icon: Icons.close,
                tooltip: ShellWords.of(context).closeDialog,
                onPressed: () => Navigator.of(context).pop(),
              ),
            ],
          ),
        ),
        Expanded(
          child: PictureKindView(
            file: _file,
            tools: _tools,
            actions: const [],
            limits: widget.limits,
            autofocus: true,
          ),
        ),
      ],
    ),
  );
}
