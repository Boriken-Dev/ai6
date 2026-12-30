import 'package:material_ui/material_ui.dart';

import '../charges/attachment.dart';
import '../charges/charge_talk.dart';

/// How the head of a chat marks who one talks to.
enum ChatMark { ready, working, away }

/// What the one talked to does now, in a word or two, and its mark.
typedef ChatDoing = ({String words, ChatMark mark});

/// Somebody the chat may talk to instead of Moneypenny: a charge, or a Mission's live Run.
@immutable
class TalkOption {
  const TalkOption({
    required this.id,
    required this.label,
    required this.group,
    required this.target,
    this.agent,
    this.canInterrupt = false,
    this.canTalk = true,
    this.about = '',
    this.last,
    this.lastAt,
  });

  /// Tells it from the others in a list: `charge:operation:G`, `mission:G/m1`.
  final String id;

  /// What the person calls it, as the Charges page and the Missions board do.
  final String label;

  /// The heading it is listed under.
  final String group;

  final AttachTarget target;

  /// The codename of the Agent on the Run, which labels its messages.
  final String? agent;

  /// Whether the person holds the action that interrupts a turn on it.
  final bool canInterrupt;

  /// Whether the person may talk to it; one they only see is listed without a way in.
  final bool canTalk;

  /// What it does now, in a few words.
  final String about;

  /// The last thing it answered this person and when, as Unix seconds.
  final String? last;
  final double? lastAt;

  @override
  bool operator ==(Object other) => other is TalkOption && other.id == id;

  @override
  int get hashCode => id.hashCode;
}

/// What the chat reads to offer who to talk to, and to talk to one of them.
abstract interface class TalkSource {
  /// Who there is to talk to, in the order they are listed.
  Future<List<TalkOption>> options();

  /// How often [options] is read again while somebody is signed in; null, never by itself.
  Duration? get refreshEvery;

  /// The conversation of this person with [option], kept while no Run of it is live; null for one
  /// that has none, a Mission's Run.
  ChargeTalk? conversation(TalkOption option);

  /// The person's access token; null while there is none, when nothing can be attached.
  String? get token;

  /// Opens the attach socket.
  AttachChannel Function() get connect;

  /// The names the Run knows this person by.
  Set<String> get me;
}

/// Lets a page open the chat on a Run: the Charges page's Live tab and a Mission's Live Run.
/// Without a scope above it (no chat) [maybeOf] is null and a page offers nothing.
class RunTalkScope extends InheritedWidget {
  const RunTalkScope({required this.open, required super.child, super.key});

  /// Shows the chat talking to [option].
  final void Function(TalkOption option) open;

  static void Function(TalkOption option)? maybeOf(BuildContext context) =>
      context.dependOnInheritedWidgetOfExactType<RunTalkScope>()?.open;

  @override
  bool updateShouldNotify(RunTalkScope old) => old.open != open;
}
