import 'dart:async';

import 'package:flutter/foundation.dart';

import '../assistant/assistant_controller.dart' show AssistantEntry;
import '../shell/oo_freshness.dart' show ooClock;
import 'attach_entries.dart';
import 'attachment.dart';
import 'charge_talk.dart';
import 'charges_model.dart' show WakeBlocked;

/// A person's conversation with a charge: what was said before, the live Run while there is one,
/// and the messages that wait while there is none.
///
/// It keeps [attachment] trying for the charge's Run, first after `retryDelay` and twice as long
/// each time up to `retryMaxDelay`, so a person has nothing to press when a Station comes back.
class ChargeConversation extends ChangeNotifier {
  ChargeConversation({
    required this.talk,
    required this.attachment,
    required this.me,
    required this.retryDelay,
    required this.retryMaxDelay,
    this.onSeen,
  }) {
    attachment.addListener(_told);
    talk.changes.addListener(notifyListeners);
    unawaited(_load());
    _told();
  }

  final ChargeTalk talk;
  final Attachment attachment;

  /// The names the Run knows this person by.
  final Set<String> me;
  final Duration retryDelay;
  final Duration retryMaxDelay;

  /// Told the time of the newest thing said here, whenever it moves on.
  final ValueChanged<double>? onSeen;

  /// Why the gateway would not attach while the charge has no Run to attach to, or no room now.
  static const _awayCodes = {
    'no_run',
    'station_away',
    'busy',
    'full',
    'unavailable',
  };

  List<AttachFrame> _earlier = const [];
  int? _before;
  bool _loaded = false;
  bool _loadingEarlier = false;
  List<KeptMessage> _kept = const [];
  final List<KeptMessage> _sending = [];

  /// Those of [_sending] that went into the Run's socket, until the Run shows them.
  final List<KeptMessage> _typed = [];

  /// Those of [_typed] whose socket ended before the Run showed them.
  final List<KeptMessage> _lost = [];
  String? _refusal;
  Timer? _retry;
  late Duration _wait = retryDelay;
  AttachPhase? _phase;
  int _turns = 0;
  int _reads = 0;
  double _seen = 0;
  bool _disposed = false;

  /// Whether the charge has no Run this can attach to now.
  bool away = false;

  /// Why no Run may start; null when nothing stops one.
  WakeBlocked? blocked;

  /// What could not be read or sent, for the person.
  String? problem;

  /// Why the last message was not taken, and its words, for the box to hold again.
  String? unsentWhy;
  String? unsent;

  /// Whether older turns are kept than the ones shown.
  bool get hasEarlier => _before != null;
  bool get loadingEarlier => _loadingEarlier;

  /// Whether the first page came or failed.
  bool get loaded => _loaded;

  @override
  void dispose() {
    _disposed = true;
    _retry?.cancel();
    attachment.removeListener(_told);
    talk.changes.removeListener(notifyListeners);
    super.dispose();
  }

  bool get _cannotAttach => switch (attachment.phase) {
    AttachPhase.dropped || AttachPhase.ended => true,
    AttachPhase.refused => _awayCodes.contains(attachment.refusedAs),
    _ => false,
  };

  void _told() {
    _settleTyped();
    final phase = attachment.phase;
    if (phase != _phase) {
      _phase = phase;
      if (_cannotAttach) {
        away = true;
        _lost
          ..clear()
          ..addAll(_typed);
        _keepWaiting();
        _retry?.cancel();
        _retry = Timer(_wait, attachment.reconnect);
        _wait = _wait * 2 > retryMaxDelay ? retryMaxDelay : _wait * 2;
        unawaited(_load());
        notifyListeners();
      } else if (phase == AttachPhase.replaying || phase == AttachPhase.live) {
        if (phase == AttachPhase.live) _wait = retryDelay;
        if (away || (phase == AttachPhase.live && _kept.isNotEmpty)) {
          unawaited(_load());
        }
        away = false;
        notifyListeners();
      } else if (phase == AttachPhase.refused) {
        away = false;
        notifyListeners();
      }
    }
    final turns = attachment.frames
        .where((frame) => frame.kind == 'turn')
        .length;
    if (turns != _turns) {
      _turns = turns;
      if (_kept.isNotEmpty) unawaited(_load());
    }
    _look();
  }

  /// Lets go of what the person typed into the Run once the Run shows it; what it refused is the
  /// box's again.
  void _settleTyped() {
    final refused = attachment.refusal != null && _refusal == null;
    _refusal = attachment.refusal;
    if (_typed.isEmpty) return;
    for (final message in [..._typed]) {
      if (_showsAlready(attachment.frames, message)) _drop(message);
    }
    if (refused && attachment.attached && _typed.isNotEmpty) {
      final last = _typed.last;
      _drop(last);
      unsent = last.text;
      notifyListeners();
    }
  }

  void _drop(KeptMessage message) {
    _sending.remove(message);
    _typed.remove(message);
    _lost.remove(message);
  }

  /// Once the Run is back: what was lost on the way, and is neither shown nor kept, never arrived.
  void _settleLost() {
    for (final message in [..._lost]) {
      if (_kept.any((kept) => kept.text == message.text)) {
        _drop(message);
      } else if (attachment.phase == AttachPhase.live) {
        _drop(message);
        unsentWhy = 'Not sent: the connection was lost.';
        unsent = message.text;
      }
    }
  }

  /// Says how far the person has read: this is drawn while they look at it.
  void _look() {
    final frames = attachment.frames.isEmpty ? _earlier : attachment.frames;
    if (frames.isEmpty || frames.last.at <= _seen) return;
    _seen = frames.last.at;
    onSeen?.call(_seen);
  }

  /// What the person wrote while a request waited, and the Run went before it could be sent: the
  /// gateway keeps it instead.
  void _keepWaiting() {
    final waiting = attachment.waiting;
    if (waiting.held != null && attachment.phase != AttachPhase.ended) return;
    for (final message in waiting.takeAll()) {
      unawaited(say(message.text));
    }
  }

  /// Reads the newest page into what is shown.
  Future<void> _load() async {
    final read = ++_reads;
    try {
      final page = await talk.page();
      if (_disposed || read != _reads) return;
      _kept = page.waiting;
      blocked = page.blocked;
      problem = null;
      _settleLost();
      final first = page.frames.firstOrNull?.seq;
      if (!_loaded || _earlier.isEmpty) {
        _earlier = page.frames;
        _before = page.before;
      } else if (first != null) {
        final kept = _earlier.where((frame) => frame.seq < first).toList();
        // More was said since than a page holds: what is between is read by asking for earlier.
        if (page.before != null && kept.length == _earlier.length) {
          kept.clear();
          _before = page.before;
        }
        _earlier = [...kept, ...page.frames];
      }
    } on Object catch (error) {
      if (_disposed || read != _reads) return;
      problem = 'Earlier messages could not be read: $error';
    }
    _loaded = true;
    _look();
    notifyListeners();
  }

  /// Reads the first page again after it failed.
  void retry() => unawaited(_load());

  /// Reads the page before the oldest turn shown.
  Future<void> loadEarlier() async {
    final before = _before;
    if (before == null || _loadingEarlier) return;
    _loadingEarlier = true;
    notifyListeners();
    try {
      final page = await talk.page(before: before);
      if (_disposed) return;
      if (_before == before) {
        _earlier = [...page.frames, ..._earlier];
        _before = page.before;
      }
      problem = null;
    } on Object catch (error) {
      if (_disposed) return;
      problem = 'Earlier messages could not be read: $error';
    }
    _loadingEarlier = false;
    notifyListeners();
  }

  /// Sends [text]: into the Run while there is one, else to the gateway, which keeps it for the
  /// Station that runs the charge next.
  Future<void> say(String text) async {
    if (text.trim().isEmpty) return;
    final sending = KeptMessage(
      id: '',
      at: ooClock().millisecondsSinceEpoch / 1000,
      text: text,
    );
    if (attachment.attached) {
      final waiting = attachment.waiting.all.length;
      _shown[sending] = attachment.frames.length;
      attachment.prompt(text);
      // One written while a request waits is drawn above the box, and is not on its way yet.
      if (attachment.waiting.all.length == waiting) {
        _sending.add(sending);
        _typed.add(sending);
      }
      unsentWhy = null;
      notifyListeners();
      return;
    }
    _sending.add(sending);
    unsentWhy = null;
    notifyListeners();
    try {
      final taken = await talk.say(text);
      if (_disposed) return;
      _sending.remove(sending);
      _kept = [..._kept, taken.kept];
      blocked = taken.blocked;
      notifyListeners();
      await _load();
    } on Object catch (error) {
      if (_disposed) return;
      _sending.remove(sending);
      unsentWhy = 'Not sent: $error';
      unsent = text;
      notifyListeners();
    }
  }

  /// How many frames the Run had shown when each message was typed into it: only a later one can
  /// be its echo, whatever the clocks say.
  final _shown = Expando<int>();

  /// Takes [unsent], once.
  String? takeUnsent() {
    final text = unsent;
    unsent = null;
    return text;
  }

  /// The live Run's frames that follow what [_earlier] holds, and when the first turn among them
  /// began. A Run's own history is cut from its front, maybe inside a turn: that turn is read
  /// whole from the kept conversation instead.
  (List<AttachFrame>, double) _live() {
    final frames = attachment.frames;
    final turn = frames.indexWhere((frame) => frame.kind == 'turn');
    if (turn < 0) return (frames, double.infinity);
    final whole = frames[turn].data['state'] == 'begun';
    final live = whole
        ? frames
        : [
            ...frames.take(turn).where((frame) => frame.kind == 'prompt'),
            ...frames.skip(turn + 1),
          ];
    for (final frame in live) {
      if (frame.kind == 'turn' && frame.data['state'] == 'begun') {
        // The kept conversation has whole seconds.
        return (live, frame.at.floorToDouble());
      }
    }
    return (live, double.infinity);
  }

  /// Where each of the person's prompts in [live] is: in the turn that runs, or still to come
  /// while another does. One the Station tells again after it came back stands in place of the
  /// first.
  ({Map<AttachFrame, String> notes, Set<AttachFrame> repeated}) _pending(
    List<AttachFrame> live,
  ) {
    final next = <AttachFrame>[];
    final repeated = <AttachFrame>{};
    final before = <AttachFrame>{};
    final waiting = <AttachFrame>{};
    final read = <AttachFrame>{};
    for (final frame in live) {
      switch (frame.kind) {
        case 'ready':
          before.addAll(next);
        case 'prompt' when me.contains(frame.text('from')):
          final told = next
              .where(
                (one) =>
                    before.contains(one) &&
                    one.text('text') == frame.text('text'),
              )
              .firstOrNull;
          if (told != null) {
            next.remove(told);
            repeated.add(told);
          }
          next.add(frame);
        case 'event' when marksMessage(frame):
          final one = next
              .where((one) => one.text('text') == frame.text('text'))
              .firstOrNull;
          if (one == null) break;
          if (frame.text('kind') == 'message.read') {
            next.remove(one);
            read.add(one);
          } else {
            waiting.add(one);
          }
        case 'turn' when frame.data['state'] == 'ended':
          // What that turn did not read is a turn of its own now.
          waiting.clear();
        case 'turn'
            when frame.data['state'] == 'begun' &&
                me.contains(frame.text('by')) &&
                next.isNotEmpty:
          next.removeAt(0);
      }
    }
    return (
      notes: {
        for (final one in read) one: 'Read',
        if (attachment.busy)
          for (final one in next)
            one: waiting.contains(one)
                ? 'Waiting for this step to end'
                : 'Next, after this turn',
      },
      repeated: repeated,
    );
  }

  /// The conversation as the chat draws it, oldest first.
  List<AssistantEntry> entries() {
    final (live, since) = _live();
    final pending = _pending(live);
    var shown = true;
    final said = attachEntries(
      attachment,
      me: me,
      charge: true,
      notes: pending.notes,
      frames: [
        for (final frame in _earlier)
          if (frame.kind == 'prompt'
              ? (shown = frame.at.floorToDouble() < since)
              : shown)
            frame,
        for (final frame in live)
          if (!pending.repeated.contains(frame)) frame,
      ],
    );
    final from = said.firstOrNull?.at ?? 0;
    final ends = [
      for (final end in talk.ends)
        if (!hasEarlier || end.at >= from)
          AssistantEntry(
            role: 'mission',
            text: end.text,
            at: end.at,
            data: {'id': end.id, 'link': end.link},
          ),
    ];
    final entries = <AssistantEntry>[];
    var placed = 0;
    for (final entry in said) {
      while (placed < ends.length && ends[placed].at < entry.at) {
        entries.add(ends[placed++]);
      }
      entries.add(entry);
    }
    entries.addAll(ends.skip(placed));
    return [
      ...entries,
      for (final message in [..._kept, ..._sending])
        if (!_showsAlready(live, message))
          AssistantEntry(
            role: 'person',
            text: message.text,
            at: message.at,
            data: {
              if (message.id.isNotEmpty) 'id': message.id,
              'mine': true,
              'note': message.id.isEmpty
                  ? 'Sending…'
                  : attachment.attached
                  ? 'Next, in a moment'
                  : 'Kept: it goes with the next Run',
            },
          ),
    ];
  }

  /// Whether the Run already shows [message]; a second is left for clocks that differ.
  bool _showsAlready(List<AttachFrame> live, KeptMessage message) {
    final typed = _shown[message];
    return (typed == null ? live : attachment.frames.skip(typed)).any(
      (frame) =>
          frame.kind == 'prompt' &&
          me.contains(frame.text('from')) &&
          frame.text('text') == message.text &&
          (typed != null || frame.at + 1 >= message.at),
    );
  }
}
