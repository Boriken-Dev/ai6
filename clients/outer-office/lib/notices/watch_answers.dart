import '../assistant/assistant_controller.dart';
import 'away_notices.dart';

/// Tells [notices] each time Moneypenny answers in [controller]'s conversation: a turn, from the
/// moment it is busy until it is not, in which she wrote. Returns what stops it.
void Function() watchAnswers(
  AwayNotices notices,
  AssistantController controller,
) => notices.watch(
  controller,
  busy: () => controller.busy,
  entries: () => controller.entries.length,
  wrote: (since) =>
      controller.entries.skip(since).any((entry) => entry.role == 'moneypenny'),
  conversation: () => controller.conversationId,
);
