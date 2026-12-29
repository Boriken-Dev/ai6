import 'package:coqui_acp_chat_ui/coqui_acp_chat_ui.dart'
    show ChatLookOf, QueuePanel, QueuedLine;
import 'package:material_ui/material_ui.dart';

import '../routes/oo_route.dart';
import '../shell/oo_notices.dart';
import 'images.dart' show OutgoingImage;

/// What the Queue button says while a request waits.
const queueWhileRequestWaits =
    'Queue: goes when the turn has ended. The request still waits for an answer '
    '(Enter)';

/// A message written while a permission request waited, until it goes.
class WaitingMessage {
  WaitingMessage(this.text, {this.route, this.images = const [], this.notice});

  String text;

  /// The page the person was on when they wrote it.
  final OoRoute? route;
  final List<OutgoingImage> images;

  /// What to say after it, once it is in the conversation.
  final String? notice;
}

/// The messages that wait for a turn to end, in the order they go. They are kept in the page,
/// so nothing has been sent yet and each can be changed or taken back.
class WaitingMessages {
  WaitingMessages(this._changed);

  final VoidCallback _changed;
  final _messages = <WaitingMessage>[];

  /// Why none goes until the person says so; null while they go by themselves.
  String? get held => _held;
  String? _held;

  List<WaitingMessage> get all => List.unmodifiable(_messages);

  /// Everything [WaitingPanel] draws of these, to compare with what it drew before: a message is
  /// changed in place, so the list alone does not tell.
  List<Object?> get drawn => [
    _held,
    for (final message in _messages) ...[
      message,
      message.text,
      message.images.length,
    ],
  ];

  bool get isEmpty => _messages.isEmpty;
  bool get isNotEmpty => _messages.isNotEmpty;

  void add(WaitingMessage message) {
    _messages.add(message);
    _changed();
  }

  /// Puts [message], which did not arrive, back where it was.
  void putBack(WaitingMessage message) => _messages.insert(0, message);

  /// Keeps what waits from going, for the reason [why].
  void hold(String why) {
    if (_messages.isNotEmpty) _held = why;
  }

  /// Lets what waits go again.
  void release() => _held = null;

  /// Takes the next one to send it.
  WaitingMessage takeNext() {
    final next = _messages.removeAt(0);
    if (_messages.isEmpty) _held = null;
    return next;
  }

  /// Takes all of them.
  List<WaitingMessage> takeAll() {
    final all = [..._messages];
    _messages.clear();
    _held = null;
    return all;
  }

  /// Changes [message]; false when it went before the change was made. One left with no words
  /// is taken back.
  bool edit(WaitingMessage message, String text) {
    if (!_messages.contains(message)) return false;
    if (text.trim().isEmpty) return remove(message);
    message.text = text;
    _changed();
    return true;
  }

  /// Takes [message] back; false when it went before.
  bool remove(WaitingMessage message) {
    if (!_messages.remove(message)) return false;
    if (_messages.isEmpty) _held = null;
    _changed();
    return true;
  }

  void clear() {
    takeAll();
    _changed();
  }
}

/// What waits, above the message box: each message with Edit and Remove, and [why] it waits.
class WaitingPanel extends StatelessWidget {
  const WaitingPanel({
    required this.messages,
    this.why,
    this.onSendNext,
    super.key,
  });

  final WaitingMessages messages;
  final String? why;

  /// Sends the next of a held queue; null while it cannot be sent.
  final VoidCallback? onSendNext;

  @override
  Widget build(BuildContext context) {
    if (messages.isEmpty) return const SizedBox.shrink();
    // What each row stands for as it is drawn: the queue may move on under an open dialog.
    final shown = messages.all;
    void unless(bool done) {
      if (!done) {
        OoNotice.of(context).show('That message had already gone, as it was.');
      }
    }

    return Column(
      mainAxisSize: MainAxisSize.min,
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        QueuePanel(
          lines: [
            for (final message in shown)
              QueuedLine(
                message,
                message.text,
                attachments: [
                  if (message.images.isNotEmpty)
                    message.images.length == 1
                        ? '1 picture'
                        : '${message.images.length} pictures',
                ],
              ),
          ],
          held: messages.held,
          onEdit: (index, text) => unless(messages.edit(shown[index], text)),
          onRemove: (index) => unless(messages.remove(shown[index])),
          onClear: messages.clear,
          onSendNext: onSendNext,
        ),
        if (why case final why?)
          Padding(
            key: const ValueKey('waiting-why'),
            padding: const EdgeInsets.fromLTRB(16, 4, 16, 0),
            child: Semantics(
              liveRegion: true,
              child: Text(
                why,
                style: TextStyle(color: context.chatLook.muted, fontSize: 12),
              ),
            ),
          ),
      ],
    );
  }
}
