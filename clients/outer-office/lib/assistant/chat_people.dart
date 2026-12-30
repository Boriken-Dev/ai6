import 'package:material_ui/material_ui.dart';

import '../held/held_briefs_page.dart' show revealInvisible;
import '../shell/oo_freshness.dart' show OoTime;
import '../theme/oo_theme.dart' show ooDisplayFamily;
import '../theme/oo_tokens.dart';
import 'assistant_panel.dart' show MoneypennyAvatar, moneypennyDoing;
import 'chat_layout.dart';
import 'chat_parts.dart';
import 'chat_talk.dart';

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

/// Who the chat is with and, as a small mark, what they do now: all of its head but the buttons.
/// A press opens [ChatPeople], where [MoneypennyChat.mayList].
class ChatWho extends StatelessWidget {
  const ChatWho({required this.chat, this.size = 28, super.key});

  final MoneypennyChat chat;

  /// How high it is, enough for a finger.
  static const double height = 48;

  /// The side of the picture; none at 0.
  final double size;

  ({
    String name,
    String? agent,
    bool hers,
    bool lists,
    bool news,
    ChatDoing? doing,
  })
  _read() {
    final run = chat.talk?.token == null ? null : chat.talking;
    final hers = run == null && !chat.listing;
    return (
      name: chat.listing ? 'Chats' : run?.label ?? 'Moneypenny',
      agent: run?.agent,
      hers: hers,
      lists: chat.talk?.token != null && chat.mayList,
      news: chat.newsElsewhere,
      doing: chat.listing
          ? null
          : hers
          ? moneypennyDoing(chat.controller)
          : chat.doing.value,
    );
  }

  @override
  Widget build(BuildContext context) => DrawnFrom(
    source: Listenable.merge([chat, chat.controller, chat.doing]),
    read: _read,
    builder: (context, now) {
      final tokens = OoTokens.of(context);
      final head = Row(
        children: [
          if (size > 0)
            Padding(
              padding: const EdgeInsetsDirectional.only(end: 10),
              child: ExcludeSemantics(
                child: chat.listing
                    ? Icon(Icons.forum_outlined, size: size - 4)
                    : now.hers
                    ? MoneypennyAvatar(size: size)
                    : ChatAvatar(label: now.agent ?? 'Agent', size: size),
              ),
            ),
          Flexible(
            child: Semantics(
              header: true,
              child: Text(
                now.name,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                style: Theme.of(context).textTheme.titleMedium?.copyWith(
                  fontFamily: now.hers ? ooDisplayFamily : null,
                  fontWeight: FontWeight.w700,
                  letterSpacing: now.hers ? 1.4 : null,
                  color: now.hers ? tokens.accent : tokens.text,
                ),
              ),
            ),
          ),
          if (now.doing case final doing?)
            Padding(
              padding: const EdgeInsetsDirectional.only(start: 8),
              child: Tooltip(
                message: doing.words,
                child: Icon(
                  key: const ValueKey('doing'),
                  // A shape of its own each, for whoever cannot tell the colours.
                  switch (doing.mark) {
                    ChatMark.ready => Icons.circle,
                    ChatMark.working => Icons.more_horiz,
                    ChatMark.away => Icons.circle_outlined,
                  },
                  size: doing.mark == ChatMark.working ? 18 : 10,
                  color: switch (doing.mark) {
                    ChatMark.ready => tokens.success,
                    ChatMark.working => tokens.accent,
                    ChatMark.away => tokens.muted,
                  },
                ),
              ),
            ),
          if (now.lists)
            Badge(
              isLabelVisible: now.news,
              smallSize: 9,
              child: Icon(Icons.arrow_drop_down, color: tokens.muted),
            ),
        ],
      );
      if (!now.lists) return SizedBox(height: height, child: head);
      return Semantics(
        button: true,
        hint: 'All chats',
        value: now.news ? 'Somebody else said something' : null,
        child: InkWell(
          key: const ValueKey('chats'),
          borderRadius: BorderRadius.circular(8),
          onTap: chat.showPeople,
          child: SizedBox(height: height, child: head),
        ),
      );
    },
  );
}
