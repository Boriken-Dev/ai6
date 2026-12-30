import 'dart:async' show unawaited;

import 'package:coqui_acp/coqui_acp.dart' show AcpPermissionOption;
import 'package:coqui_acp_chat_ui/coqui_acp_chat_ui.dart'
    show
        ChatEntryData,
        ChatLookOf,
        ChatRenderers,
        ChatTranscript,
        ChatTranscriptState,
        Composer,
        MessageBox,
        PermissionCard;
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../assistant/assistant_controller.dart' show AssistantEntry;
import '../assistant/browser_paste.dart';
import '../assistant/chat_entries.dart';
import '../assistant/chat_look.dart';
import '../assistant/chat_parts.dart';
import '../assistant/chat_talk.dart' show ChatDoing, ChatMark;
import '../assistant/surface_text.dart';
import '../assistant/transcript_scroll.dart';
import '../held/held_briefs_page.dart' show revealInvisible;
import '../assistant/turns.dart' show SourcesChecked;
import '../assistant/waiting_messages.dart';
import '../settings/oo_config.dart' show ChatSettings;
import '../shell/oo_freshness.dart' show ooMoment;
import '../shell/oo_markdown.dart';
import '../theme/oo_tokens.dart';
import 'attach_entries.dart';
import 'attachment.dart';
import 'charge_conversation.dart';
import 'charge_talk.dart';

/// A live view of a Run a person is attached to, drawn as Moneypenny's chat is: its history,
/// then what it shows as it shows it, with a box to type to it, the answers to what it
/// asks and, when [canInterrupt], Interrupt where the chat has Stop. Leaving the view
/// detaches; the Run goes on. Enter sends; Shift+Enter starts a new line.
///
/// Whoever shows this holds the right to attach (`charge.converse` on a charge's scope,
/// `mission.control` on a Mission's Operation); a person without it is never given the view.
///
/// With a [conversation] (a charge's) it is a chat that does not end with the Run: what was said
/// before is there, the box always takes a message, and the view attaches again by itself.
class AttachView extends StatefulWidget {
  const AttachView({
    required this.token,
    required this.target,
    required this.connect,
    required this.canInterrupt,
    this.agent,
    this.me = const {},
    this.textWidth,
    this.name = 'the Agent',
    this.conversation,
    this.retryDelay = ChatSettings.defaultRetryDelay,
    this.retryMaxDelay = ChatSettings.defaultRetryMaxDelay,
    this.onSeen,
    this.onOpen,
    this.onDoing,
    super.key,
  });

  final String token;
  final AttachTarget target;

  /// Opens the socket; tests give a fake one.
  final AttachChannel Function() connect;

  /// Whether the person holds the action that interrupts a turn here.
  final bool canInterrupt;

  /// The codename of the Agent on the Run, which labels its messages; "Agent" without one.
  final String? agent;

  /// The names the Run knows this person by, so their own prompts read as theirs.
  final Set<String> me;

  /// Where set, messages and the box keep to a centred column this wide.
  final double? textWidth;

  /// What the person calls who they talk to.
  final String name;

  /// What is kept of the conversation while no Run is live; null for a Mission's Run.
  final ChargeTalk? conversation;

  /// How soon a [conversation] looks for the Run again, and how far apart its looks get.
  final Duration retryDelay;
  final Duration retryMaxDelay;

  /// Told how far the person has read, as Unix seconds.
  final ValueChanged<double>? onSeen;

  /// Opens the app link of a Mission's line.
  final ValueChanged<String>? onOpen;

  /// Told what it does now, by who draws it in the head of the chat; without it this says it over
  /// the messages.
  final ValueChanged<ChatDoing>? onDoing;

  @override
  State<AttachView> createState() => _AttachViewState();
}

/// What the view around the transcript draws of its attachment: it is drawn again when one of
/// these is another value, and not at each frame of the Run.
typedef _Chrome = ({
  AttachPhase phase,
  bool attached,
  bool busy,
  bool requestWaits,
  String? refusal,
  OoVersion waiting,
  bool away,
  String? blocked,
  String? problem,
  bool canRetry,
  bool earlier,
  bool loadingEarlier,
});

class _AttachViewState extends State<AttachView> {
  late final Attachment _attachment = Attachment(
    token: widget.token,
    target: widget.target,
    connect: widget.connect,
  )..connect();
  late final ChargeConversation? _talk = switch (widget.conversation) {
    final talk? => ChargeConversation(
      talk: talk,
      attachment: _attachment,
      me: widget.me,
      retryDelay: widget.retryDelay,
      retryMaxDelay: widget.retryMaxDelay,
      onSeen: widget.onSeen,
    ),
    null => null,
  };
  late final Listenable _source = switch (_talk) {
    final talk? => Listenable.merge([_attachment, talk]),
    null => _attachment,
  };
  final _message = TextEditingController();
  final _composer = FocusNode();
  final _transcript = GlobalKey<ChatTranscriptState>();

  @override
  void initState() {
    super.initState();
    _composer.onKeyEvent = _key;
    _talk?.addListener(_giveBack);
    _source.addListener(_tell);
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (!mounted) return;
      _tell();
      // Opened to write in.
      if (_talk != null) _composer.requestFocus();
    });
  }

  void _tell() => widget.onDoing?.call(_doing(_readChrome()));

  /// Puts the words of a message that was not taken back into the box, unless more was written.
  void _giveBack() {
    if (_message.text.isNotEmpty) return;
    if (_talk?.takeUnsent() case final words?) _message.text = words;
  }

  @override
  void dispose() {
    _source.removeListener(_tell);
    _composer.onKeyEvent = null;
    _composer.dispose();
    _talk?.dispose();
    _attachment.dispose();
    _message.dispose();
    super.dispose();
  }

  void _send() {
    final text = _message.text;
    if (text.trim().isEmpty) return;
    if (_talk case final talk?) {
      if (_attachment.phase == AttachPhase.refused && !talk.away) return;
      unawaited(talk.say(text));
    } else {
      _attachment.prompt(text);
    }
    _message.clear();
  }

  /// Enter sends; with Shift it is left to the field, which starts a new line.
  KeyEventResult _key(FocusNode _, KeyEvent event) {
    if (isBrowserPaste(event)) return KeyEventResult.skipRemainingHandlers;
    if (event is! KeyDownEvent ||
        (event.logicalKey != LogicalKeyboardKey.enter &&
            event.logicalKey != LogicalKeyboardKey.numpadEnter) ||
        HardwareKeyboard.instance.isShiftPressed) {
      return KeyEventResult.ignored;
    }
    _send();
    return KeyEventResult.handled;
  }

  _Chrome _readChrome() => (
    phase: _attachment.phase,
    attached: _attachment.attached,
    busy: _attachment.busy,
    requestWaits: _attachment.requestWaits,
    refusal: _attachment.refusal,
    waiting: OoVersion(_attachment.waiting.drawn),
    away: _talk?.away ?? false,
    blocked: _talk?.blocked?.words(ooMoment),
    problem: _talk?.unsentWhy ?? _talk?.problem,
    canRetry: _talk?.unsentWhy == null && _talk?.problem != null,
    earlier: _talk?.hasEarlier ?? false,
    loadingEarlier: _talk?.loadingEarlier ?? false,
  );

  /// The conversation, which alone is built at each frame of the Run.
  Widget _conversation(String label) => SteadyTranscript(
    transcript: _transcript,
    builder: (scroll) => ListenableBuilder(
      listenable: _source,
      builder: (context, _) {
        final entries =
            _talk?.entries() ?? attachEntries(_attachment, me: widget.me);
        if (entries.isEmpty && (_talk?.loaded ?? false)) {
          return Center(
            child: Padding(
              padding: const EdgeInsets.all(24),
              child: Text(
                'Ask what it is doing, or tell it what you need.',
                textAlign: TextAlign.center,
                style: TextStyle(color: OoTokens.of(context).muted),
              ),
            ),
          );
        }
        return ChatTranscript(
          key: _transcript,
          controller: scroll,
          entries: ooChatEntries(
            entries,
            busy: _attachment.busy,
            byReads: false,
          ),
          working: _attachment.busy,
          agentName: label,
          narrow: true,
          renderers: _renderersFor(label, _attachment),
        );
      },
    ),
  );

  @override
  Widget build(BuildContext context) => DrawnFrom(
    source: _source,
    read: _readChrome,
    builder: (context, now) {
      final attachment = _attachment;
      final tokens = OoTokens.of(context);
      final label = widget.agent ?? 'Agent';
      final talk = _talk;
      final dropped = now.phase == AttachPhase.dropped && talk == null;
      // Not being able to attach is no trouble of a conversation's: the line under it says so.
      final problem =
          (now.away ? null : now.refusal) ??
          now.problem ??
          (dropped ? 'The connection to this Run was lost.' : null);
      final shut =
          talk != null && now.phase == AttachPhase.refused && !now.away;
      return OoChatTheme(
        look: ooChatLook(
          tokens,
          width: widget.textWidth,
          centred: widget.textWidth != null,
        ),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            if (widget.onDoing == null) ...[
              Padding(
                padding: const EdgeInsets.symmetric(
                  horizontal: 12,
                  vertical: 6,
                ),
                child: Text(
                  _doing(now).words,
                  key: const ValueKey('attach-status'),
                  style: Theme.of(context).textTheme.bodySmall
                      ?.copyWith(color: tokens.muted),
                ),
              ),
              const Divider(height: 1),
            ],
            if (now.earlier)
              Center(
                child: TextButton(
                  key: const ValueKey('earlier-messages'),
                  onPressed: now.loadingEarlier ? null : talk?.loadEarlier,
                  child: Text(
                    now.loadingEarlier
                        ? 'Reading earlier messages…'
                        : 'Show earlier messages',
                  ),
                ),
              ),
            Expanded(child: _conversation(label)),
            if (problem != null)
              ChatProblemLine(
                text: problem,
                actions: [
                  if (dropped)
                    TextButton(
                      key: const ValueKey('attach-reconnect'),
                      onPressed: attachment.reconnect,
                      child: const Text('Reconnect'),
                    ),
                  if (now.canRetry && now.refusal == null)
                    TextButton(
                      onPressed: talk?.retry,
                      child: const Text('Try again'),
                    ),
                ],
              ),
            if (now.away)
              chatColumn(
                widget.textWidth,
                Padding(
                  key: const ValueKey('away-why'),
                  padding: const EdgeInsets.fromLTRB(16, 4, 16, 0),
                  child: Semantics(
                    liveRegion: true,
                    child: Text(
                      now.blocked == null
                          ? 'It has no Run now. Your message starts one.'
                          : 'No Run may start now: ${now.blocked}. Your '
                                'message is kept and goes with the next Run.',
                      style: Theme.of(context).textTheme.bodySmall
                          ?.copyWith(color: tokens.muted),
                    ),
                  ),
                ),
              ),
            chatColumn(widget.textWidth, _waiting(attachment, now)),
            chatColumn(
              widget.textWidth,
              Padding(
                padding: const EdgeInsets.all(12),
                child: Composer(
                  controller: _message,
                  focusNode: _composer,
                  enabled: talk == null ? now.attached : !shut,
                  // Interrupt is the only thing to do while a turn runs, where the person holds
                  // it; without it the box stays a box.
                  working: now.busy && widget.canInterrupt,
                  canQueue: now.requestWaits || (talk != null && now.busy),
                  queueTooltip: now.requestWaits
                      ? queueWhileRequestWaits
                      : 'Send: it is next, after this turn (Enter)',
                  onStop: widget.canInterrupt ? attachment.interrupt : null,
                  onSend: _send,
                  hint: !now.requestWaits
                      ? 'Message ${widget.name}'
                      : attachment.tellsTurns
                      ? 'Message for after this turn'
                      : 'Message for after the request',
                ),
              ),
            ),
          ],
        ),
      );
    },
  );

  /// What the person wrote while a request waited, and when it goes.
  Widget _waiting(Attachment attachment, _Chrome now) {
    final asked = now.requestWaits;
    final closed = now.phase == AttachPhase.ended;
    final held = attachment.waiting.held;
    return WaitingPanel(
      messages: attachment.waiting,
      why: closed
          ? 'It was not sent. Edit opens a message, to copy its words.'
          : now.phase == AttachPhase.dropped
          ? 'It is kept here until you reconnect.'
          : !asked
          ? null
          : !attachment.tellsTurns
          ? 'The Run waits for an answer to its request. What you wrote goes to '
                'it once the request is answered.'
          : 'The Run waits for an answer to its request. What you wrote goes '
                'when its turn has ended.',
      onSendNext:
          held != null &&
              now.attached &&
              !(now.busy && attachment.tellsTurns) &&
              !asked
          ? attachment.sendNextWaiting
          : null,
    );
  }

  ChatRenderers? _renderers;
  Object? _renderersRead;

  /// The renderers of the transcript, the same object while what [_entry] reads beside the entry
  /// is the same: the agent's name, the attachment it answers through and whether that is
  /// attached (a request's card has its buttons only then). When one is another value everything
  /// is drawn again, once.
  ChatRenderers _renderersFor(String agent, Attachment attachment) {
    final read = (agent, attachment, attachment.attached);
    if (_renderers == null || _renderersRead != read) {
      _renderersRead = read;
      _renderers = ChatRenderers(
        entry: [(context, entry) => _entry(context, agent, attachment, entry)],
      );
    }
    return _renderers!;
  }

  /// The Run's own kinds of entry; null leaves the person's own words and a plain notice to the
  /// package.
  Widget? _entry(
    BuildContext context,
    String agent,
    Attachment attachment,
    ChatEntryData data,
  ) {
    if (data is OoSources) return SourcesChecked(item: data.item);
    if (data is! OoEntry) return null;
    final entry = data.entry;
    final look = context.chatLook;
    return switch (entry.role) {
      'person' => MessageBox(
        color: look.user,
        copy: data.text,
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.end,
          mainAxisSize: MainAxisSize.min,
          spacing: 8,
          children: [
            Text(
              entry.data?['mine'] == true
                  ? 'You'
                  : revealInvisible('${entry.data?['from'] ?? ''}'),
              style: TextStyle(color: look.muted, fontSize: look.bodySize - 3),
            ),
            Text(data.text),
            if (entry.data?['note'] case final String note)
              Text(
                note,
                style: TextStyle(
                  color: look.muted,
                  fontSize: look.bodySize - 3,
                ),
              ),
          ],
        ),
      ),
      'mission' => TextButton.icon(
        key: ValueKey(entry.id),
        onPressed: () => widget.onOpen?.call('${entry.data?['link']}'),
        icon: const Icon(Icons.flag_outlined, size: 18),
        label: Text(data.text),
      ),
      'agent' => Row(
        crossAxisAlignment: CrossAxisAlignment.start,
        spacing: 8,
        children: [
          ChatAvatar(label: agent),
          Expanded(
            child: MessageBox(
              color: look.agent,
              copy: entry.text,
              child: SurfaceText(
                entry.text,
                words: (words) => OoMarkdown(words, webLinks: false),
              ),
            ),
          ),
        ],
      ),
      'permission' => _permission(context, agent, attachment, entry, data),
      'notice' => null,
      _ => Text(data.text, style: TextStyle(color: look.danger)),
    };
  }

  /// A request to be answered: its card while it waits and the Run can be answered, the answer
  /// once there is one.
  Widget _permission(
    BuildContext context,
    String agent,
    Attachment attachment,
    AssistantEntry entry,
    OoEntry data,
  ) {
    final look = context.chatLook;
    final request = '${entry.data?['request']}';
    final options =
        entry.data?['options'] as List<PermissionOption>? ??
        const <PermissionOption>[];
    final answered = entry.data?['answered'] as String?;
    final detail = entry.data?['detail'] as String?;
    if (answered == null && attachment.attached) {
      return KeyedSubtree(
        key: ValueKey('permission-$request'),
        child: PermissionCard(
          agent: agent,
          title: data.text,
          detail: detail == null ? null : revealInvisible(detail),
          options: [
            for (final option in options)
              AcpPermissionOption(
                optionId: option.id,
                name: option.label,
                kind: _kindOf(option),
              ),
          ],
          onChoose: (option) => attachment.answer(request, option.optionId),
          host: 'Outer Office',
        ),
      );
    }
    return MessageBox(
      color: look.notice,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        spacing: 4,
        children: [
          Text('Asks permission: ${data.text}'),
          if (detail != null && detail.isNotEmpty)
            Text(
              revealInvisible(detail),
              style: TextStyle(color: look.muted, fontSize: look.bodySize - 2),
            ),
          if (answered != null)
            Text(
              answered,
              key: ValueKey('permission-$request-answered'),
              style: TextStyle(color: look.muted, fontSize: look.bodySize - 2),
            ),
        ],
      ),
    );
  }

  /// The kind ACP gives an answer, from what the Run called it.
  static String _kindOf(PermissionOption option) {
    final words = '${option.id} ${option.label}'.toLowerCase();
    if (words.contains('reject') ||
        words.contains('deny') ||
        words.contains('refuse')) {
      return words.contains('always') ? 'reject_always' : 'reject_once';
    }
    return words.contains('always') ? 'allow_always' : 'allow_once';
  }

  /// What it does now, for the head of the chat or the line over the messages.
  ChatDoing _doing(_Chrome now) => (
    words: _talk == null ? _runStatus(now) : _chargeStatus(now),
    mark: now.away || now.phase != AttachPhase.live
        ? ChatMark.away
        : now.busy
        ? ChatMark.working
        : ChatMark.ready,
  );

  String _chargeStatus(_Chrome now) => now.away
      ? 'Away'
      : switch (now.phase) {
          AttachPhase.live => now.busy ? 'Answering…' : 'Ready',
          AttachPhase.refused => 'You cannot talk to it now',
          _ => 'Connecting…',
        };

  String _runStatus(_Chrome now) => switch (now.phase) {
    AttachPhase.connecting => 'Connecting…',
    AttachPhase.replaying => 'Reading what it said',
    AttachPhase.live => now.busy ? 'Answering…' : 'Ready',
    AttachPhase.ended => 'This Run has closed',
    AttachPhase.dropped => 'Disconnected',
    AttachPhase.refused => 'Not attached',
    AttachPhase.detached => 'Detached',
  };
}
