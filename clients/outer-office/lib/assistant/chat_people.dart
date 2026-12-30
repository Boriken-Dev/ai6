import 'package:caney/shell.dart' show ToolButton;
import 'package:material_ui/material_ui.dart';

import '../held/held_briefs_page.dart' show revealInvisible;
import '../shell/oo_freshness.dart' show OoTime;
import '../theme/oo_tokens.dart';
import 'assistant_panel.dart' show MoneypennyAvatar;
import 'chat_layout.dart';
import 'chat_parts.dart';

/// Who the person can talk to: Moneypenny, then each charge under its heading, with what it does
/// now, the last thing it said to them and a mark for what they have not read. A tap opens the
/// chat.
class ChatPeople extends StatefulWidget {
  const ChatPeople({required this.chat, super.key});

  final MoneypennyChat chat;

  @override
  State<ChatPeople> createState() => _ChatPeopleState();
}

class _ChatPeopleState extends State<ChatPeople> {
  @override
  void initState() {
    super.initState();
    widget.chat.readPeople();
  }

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: widget.chat,
    builder: (context, _) => DrawnFrom(
      source: widget.chat.controller,
      read: () => (widget.chat.controller.busy, widget.chat.herLast),
      builder: (context, now) => _list(context, busy: now.$1, last: now.$2),
    ),
  );

  Widget _list(
    BuildContext context, {
    required bool busy,
    required ({String text, double at})? last,
  }) {
    final chat = widget.chat;
    final people = chat.people;
    final tokens = OoTokens.of(context);
    final muted = Theme.of(context).textTheme.bodySmall
        ?.copyWith(color: tokens.muted);
    final groups = <String>[];
    for (final one in people) {
      if (!groups.contains(one.group)) groups.add(one.group);
    }
    return ListView(
      key: const ValueKey('chat-people'),
      padding: const EdgeInsets.symmetric(vertical: 8),
      children: [
        _Row(
          key: const ValueKey('talk-moneypenny'),
          avatar: const MoneypennyAvatar(size: 40),
          name: 'Moneypenny',
          about: busy ? 'Answering…' : 'Ask her anything about AI6',
          last: last?.text,
          lastAt: last?.at,
          unread: chat.unseen,
          onTap: () => chat.choose(null),
        ),
        for (final group in groups) ...[
          Padding(
            padding: const EdgeInsets.fromLTRB(16, 12, 16, 4),
            child: Semantics(header: true, child: Text(group, style: muted)),
          ),
          for (final one in people.where((one) => one.group == group))
            _Row(
              key: ValueKey('talk-${one.id}'),
              avatar: ChatAvatar(label: one.agent ?? 'Agent', size: 40),
              name: one.label,
              about: one.about,
              last: one.last,
              lastAt: one.lastAt,
              unread: chat.unread(one),
              onTap: one.canTalk ? () => chat.choose(one) : null,
            ),
        ],
        if (chat.peopleProblem case final problem?)
          ChatProblemLine(
            text: problem,
            actions: [
              TextButton(
                onPressed: chat.readPeople,
                child: const Text('Try again'),
              ),
            ],
          )
        else if (!chat.peopleRead)
          Padding(
            padding: const EdgeInsets.all(16),
            child: Text('Looking for who else you can talk to…', style: muted),
          ),
      ],
    );
  }
}

/// What Markdown writes around words, and the line ends, which one line of preview leaves out.
final _marks = RegExp(r'\*\*|`+');
final _space = RegExp(r'\s+');

class _Row extends StatelessWidget {
  const _Row({
    required this.avatar,
    required this.name,
    required this.about,
    required this.last,
    required this.lastAt,
    required this.unread,
    required this.onTap,
    super.key,
  });

  final Widget avatar;
  final String name;
  final String about;
  final String? last;
  final double? lastAt;
  final bool unread;
  final VoidCallback? onTap;

  @override
  Widget build(BuildContext context) {
    final tokens = OoTokens.of(context);
    final text = Theme.of(context).textTheme;
    final muted = text.bodySmall?.copyWith(color: tokens.muted);
    final said = last;
    return Semantics(
      value: unread ? 'Not read' : null,
      child: ListTile(
        enabled: onTap != null,
        onTap: onTap,
        leading: ExcludeSemantics(child: avatar),
        title: Row(
          spacing: 8,
          children: [
            Expanded(
              child: Text(
                name,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                style: text.titleSmall?.copyWith(
                  fontWeight: unread ? FontWeight.w700 : null,
                ),
              ),
            ),
            if (lastAt case final at?) OoTime(at, bare: true),
            if (unread)
              Badge(
                key: const ValueKey('unread'),
                smallSize: 10,
                backgroundColor: tokens.accent,
              ),
          ],
        ),
        subtitle: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Text(
              revealInvisible(about),
              maxLines: 2,
              overflow: TextOverflow.ellipsis,
              style: muted,
            ),
            if (said != null && said.isNotEmpty)
              Text(
                revealInvisible(
                  said.replaceAll(_marks, '').replaceAll(_space, ' ').trim(),
                ),
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                style: text.bodySmall?.copyWith(
                  color: unread ? tokens.text : tokens.muted,
                ),
              ),
          ],
        ),
      ),
    );
  }
}

/// The way back to [ChatPeople] from a chat, with a mark when somebody else said something. It is
/// drawn where [MoneypennyChat.mayList], and again whenever the chat changes.
class ChatPeopleButton extends StatelessWidget {
  const ChatPeopleButton({required this.chat, this.compact = false, super.key});

  final MoneypennyChat chat;

  /// Whether the bar it is in has room for the icon only.
  final bool compact;

  @override
  Widget build(BuildContext context) => Badge(
    isLabelVisible: chat.newsElsewhere,
    smallSize: 9,
    child: compact
        ? ToolButton(
            key: const ValueKey('chats'),
            icon: Icons.forum_outlined,
            tooltip: 'All chats',
            onPressed: chat.showPeople,
          )
        : TextButton.icon(
            key: const ValueKey('chats'),
            onPressed: chat.showPeople,
            icon: const Icon(Icons.arrow_back, size: 18),
            label: const Text('Chats'),
          ),
  );
}
