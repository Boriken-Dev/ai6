import 'dart:async';

import 'package:caney/shell.dart' show ShellMenuItem;
import 'package:material_ui/material_ui.dart';

import '../shell/oo_notices.dart';
import 'assistant_controller.dart';
import 'export.dart' as exporting;
import 'pages.dart';
import 'transcripts.dart';
import '../platform/oo_platform.dart';

/// Saves [controller]'s conversation as Markdown with [saveText] and says where it went, in
/// the notices of the window of [context].
Future<void> exportConversation(
  BuildContext context,
  AssistantController controller,
  exporting.SaveText saveText,
) async {
  final notices = OoNotice.of(context);
  final text = exporting.conversationMarkdown(
    conversationId: controller.conversationId,
    entries: controller.entries,
    exportedAt: DateTime.now(),
  );
  try {
    final where = await saveText(
      context,
      exporting.exportFileName(controller.conversationId),
      text,
    );
    notices.show(where == null ? 'Conversation exported.' : 'Saved to $where');
  } on Object catch (error) {
    notices.error('The conversation was not exported: $error');
  }
}

/// The entries of Moneypenny's menu, in caney's [ShellMenuItem]: where she sits ([host]), then
/// what the conversation can do. The one list behind her panel's bar in the frame and behind the
/// bar of her floating chat and her window.
///
/// [context] is a place the pages she opens are pushed from. With [talking] the conversation
/// is a Run's, and only [host] is offered: the rest acts on hers.
List<ShellMenuItem> assistantMenu(
  BuildContext context, {
  required AssistantController controller,
  required exporting.SaveText saveText,
  List<ShellMenuItem> host = const [],
  bool talking = false,
  bool startOver = true,
  TranscriptReads? transcripts,
  VoidCallback? onMemory,
  VoidCallback? onOwnAgent,
  PageActions? pageActions,
  bool followAtOnce = false,
  ValueChanged<bool>? onFollowAtOnce,
}) {
  void push(Widget page) => unawaited(
    Navigator.of(context).push(MaterialPageRoute<void>(builder: (_) => page)),
  );
  final conversation = controller.conversationId;
  return [
    ...host,
    if (!talking) ...[
      if (host.isNotEmpty) const ShellMenuItem.divider(),
      if (startOver)
        ShellMenuItem(
          label: 'New conversation',
          icon: Icons.add_comment_outlined,
          onPressed: controller.connected ? controller.startOver : null,
        ),
      if (OoPlatform.current.savesFiles)
        ShellMenuItem(
          label: 'Export conversation',
          icon: Icons.download_outlined,
          onPressed: controller.entries.isEmpty
              ? null
              : () => unawaited(
                  exportConversation(context, controller, saveText),
                ),
        ),
      if (transcripts != null && conversation != null)
        ShellMenuItem(
          label: 'Conversation log',
          icon: Icons.receipt_long_outlined,
          onPressed: () => push(
            ConversationLogPage(reads: transcripts, conversation: conversation),
          ),
        ),
      if (transcripts != null)
        ShellMenuItem(
          label: 'Logged conversations',
          icon: Icons.forum_outlined,
          onPressed: () => push(ConversationsPage(reads: transcripts)),
        ),
      if (onMemory != null)
        ShellMenuItem(
          label: 'Her memory of you',
          icon: Icons.psychology_outlined,
          onPressed: onMemory,
        ),
      if (pageActions != null)
        ShellMenuItem(
          label: 'Her pages',
          icon: Icons.web_outlined,
          onPressed: () => push(HerPagesPage(actions: pageActions)),
        ),
      if (onOwnAgent != null)
        ShellMenuItem(
          label: 'Your agents',
          icon: Icons.hub_outlined,
          onPressed: onOwnAgent,
        ),
      if (onFollowAtOnce != null)
        ShellMenuItem(
          label: "Open Moneypenny's links at once",
          checked: followAtOnce,
          onPressed: () => onFollowAtOnce(!followAtOnce),
        ),
    ],
  ];
}
