import 'dart:async';

import 'package:caney/notify.dart';
import 'package:flutter/foundation.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:outer_office/notices/away_notices.dart';

/// A notifier that records what it is asked, as a browser or Windows would receive it.
class FakeNotifier implements AppNotifier {
  FakeNotifier({NotifyLeave leave = NotifyLeave.given})
    : leaveValue = ValueNotifier(leave);

  final ValueNotifier<NotifyLeave> leaveValue;
  final shown = <String, AppNotice>{};
  final history = <AppNotice>[];
  var asks = 0;
  var disposed = false;
  NotifyLeave answer = NotifyLeave.given;
  final _opened = StreamController<String>.broadcast(sync: true);

  @override
  ValueListenable<NotifyLeave> get leave => leaveValue;

  @override
  Future<NotifyLeave> ask() async {
    asks++;
    leaveValue.value = answer;
    return answer;
  }

  @override
  Future<bool> show(AppNotice notice) async {
    shown[notice.id] = notice;
    history.add(notice);
    return true;
  }

  @override
  void withdraw(String id) => shown.remove(id);

  @override
  Stream<String> get opened => _opened.stream;

  void click(String id) => _opened.add(id);

  @override
  String? get lastProblem => null;

  @override
  void dispose() {
    disposed = true;
    shown.clear();
  }
}

class FakeFacts extends ChangeNotifier implements AwayFacts {
  @override
  String? noticePerson = 'person-1';
  @override
  bool noticeApprovals = true;
  @override
  bool noticeAnswers = true;
  @override
  Set<String> approvalsWaiting = {};

  void change(void Function() edit) {
    edit();
    notifyListeners();
  }
}

class FakeChat extends ChangeNotifier {
  bool busy = false;
  final entries = <String>[];
  String? conversation = 'conversation-1';

  void turn(List<String> roles) {
    busy = true;
    notifyListeners();
    entries.addAll(roles);
    busy = false;
    notifyListeners();
  }
}

({
  AwayNotices notices,
  FakeNotifier notifier,
  FakeFacts facts,
  ValueNotifier<bool> attended,
  List<AwayTarget> opened,
  int Function() made,
})
away({NotifyLeave leave = NotifyLeave.given, bool looking = false}) {
  final notifier = FakeNotifier(leave: leave);
  final facts = FakeFacts();
  final attended = ValueNotifier(looking);
  var made = 0;
  final notices = AwayNotices(
    facts,
    notifier: () {
      made++;
      return notifier;
    },
  )..attach(attended);
  final opened = <AwayTarget>[];
  notices.targets.listen(opened.add);
  addTearDown(notices.dispose);
  return (
    notices: notices,
    notifier: notifier,
    facts: facts,
    attended: attended,
    opened: opened,
    made: () => made,
  );
}

void main() {
  test('a person who turned nothing on is never asked and nothing is made', () {
    final world = away();
    world.facts.change(() {
      world.facts.noticeApprovals = false;
      world.facts.noticeAnswers = false;
      world.facts.approvalsWaiting = {'op/r1'};
    });
    final chat = FakeChat();
    world.notices.watch(
      chat,
      busy: () => chat.busy,
      entries: () => chat.entries.length,
      wrote: (since) => chat.entries.skip(since).contains('moneypenny'),
      conversation: () => chat.conversation,
    );
    chat.turn(['moneypenny']);
    expect(world.made(), 0, reason: 'the platform notifier is not even made');
    expect(world.notifier.asks, 0);
    expect(world.notifier.history, isEmpty);
  });

  test('a step that waits is one notice with a count, replaced, never '
      'stacked, and it names nothing of the request', () async {
    final world = away();
    world.facts.change(() => world.facts.approvalsWaiting = {'secret-op/r1'});
    await pumpEventQueue();
    expect(world.notifier.shown.keys, ['approvals:person-1']);
    expect(world.notifier.shown.values.single.title, contains('waits'));

    world.facts.change(
      () => world.facts.approvalsWaiting = {'secret-op/r1', 'secret-op/r2'},
    );
    await pumpEventQueue();
    expect(world.notifier.shown.length, 1, reason: 'replaced, not stacked');
    expect(
      world.notifier.shown.values.single.title,
      '2 steps wait for your approval',
    );
    for (final notice in world.notifier.history) {
      expect('${notice.title} ${notice.body}', isNot(contains('secret-op')));
      expect(notice.body, isNull);
    }
  });

  test('nothing is shown while a window is looked at, and the notice is '
      'withdrawn when the person is back', () async {
    final world = away(looking: true);
    world.facts.change(() => world.facts.approvalsWaiting = {'op/r1'});
    await pumpEventQueue();
    expect(world.notifier.history, isEmpty);

    world.attended.value = false;
    world.facts.change(() => world.facts.approvalsWaiting = {'op/r1', 'op/r2'});
    await pumpEventQueue();
    expect(world.notifier.shown, isNotEmpty);

    world.attended.value = true;
    await pumpEventQueue();
    expect(world.notifier.shown, isEmpty, reason: 'the person is back');

    // What they saw on return is not announced again when they leave.
    world.attended.value = false;
    await pumpEventQueue();
    expect(world.notifier.shown, isEmpty);
  });

  test('a request settled elsewhere withdraws the notice; a turned-off kind '
      'withdraws its own', () async {
    final world = away();
    world.facts.change(() => world.facts.approvalsWaiting = {'op/r1', 'op/r2'});
    await pumpEventQueue();
    world.facts.change(() => world.facts.approvalsWaiting = {'op/r1'});
    await pumpEventQueue();
    expect(
      world.notifier.shown.values.single.title,
      startsWith('A step waits'),
    );
    world.facts.change(() => world.facts.approvalsWaiting = {});
    await pumpEventQueue();
    expect(world.notifier.shown, isEmpty);

    world.facts.change(() => world.facts.approvalsWaiting = {'op/r3'});
    await pumpEventQueue();
    expect(world.notifier.shown, isNotEmpty);
    world.facts.change(() => world.facts.noticeApprovals = false);
    expect(world.notifier.shown, isEmpty);
  });

  test('a device that does not allow notices shows none and is not '
      'asked by the notices themselves', () async {
    final world = away(leave: NotifyLeave.refused);
    world.facts.change(() => world.facts.approvalsWaiting = {'op/r1'});
    await pumpEventQueue();
    expect(world.notifier.history, isEmpty);
    expect(world.notifier.asks, 0);

    final notAsked = away(leave: NotifyLeave.notAsked);
    notAsked.facts.change(() => notAsked.facts.approvalsWaiting = {'op/r1'});
    await pumpEventQueue();
    expect(notAsked.notifier.history, isEmpty);
    expect(notAsked.notifier.asks, 0, reason: 'only the click asks');
    await notAsked.notices.ask();
    expect(notAsked.notifier.asks, 1);
  });

  test('Moneypenny answering is one notice naming no message; a turn in '
      'which she wrote nothing is none', () async {
    final world = away();
    final chat = FakeChat();
    world.notices.watch(
      chat,
      busy: () => chat.busy,
      entries: () => chat.entries.length,
      wrote: (since) => chat.entries.skip(since).contains('moneypenny'),
      conversation: () => chat.conversation,
    );
    chat.turn(['tools']);
    await pumpEventQueue();
    expect(world.notifier.history, isEmpty);

    chat.turn(['moneypenny']);
    await pumpEventQueue();
    expect(world.notifier.shown.keys, ['answers:person-1']);
    expect(world.notifier.shown.values.single.title, 'Moneypenny has answered');
    chat.turn(['moneypenny']);
    await pumpEventQueue();
    expect(world.notifier.shown.length, 1);
    expect(
      world.notifier.shown.values.single.title,
      'Moneypenny has answered 2 times',
    );
    world.attended.value = true;
    await pumpEventQueue();
    expect(world.notifier.shown, isEmpty);
  });

  test('a click opens what the notice is about; an id the notices did not '
      'show, or one of a person who signed out, opens nothing', () async {
    final world = away();
    final chat = FakeChat();
    world.notices.watch(
      chat,
      busy: () => chat.busy,
      entries: () => chat.entries.length,
      wrote: (since) => chat.entries.skip(since).contains('moneypenny'),
      conversation: () => chat.conversation,
    );
    world.facts.change(() => world.facts.approvalsWaiting = {'op/r1'});
    chat.turn(['moneypenny']);
    await pumpEventQueue();

    world.notifier.click('approvals:person-1');
    world.notifier.click('answers:person-1');
    expect(world.opened.length, 2);
    expect(world.opened[0], isA<ApprovalsTarget>());
    expect((world.opened[1] as ConversationTarget).id, 'conversation-1');

    world.opened.clear();
    world.notifier.click('approvals:someone-else');
    world.notifier.click('answers:someone-else');
    world.notifier.click('../../etc');
    world.notifier.click('');
    expect(world.opened, isEmpty);

    world.facts.change(() => world.facts.noticePerson = null);
    expect(world.notifier.shown, isEmpty, reason: 'sign-out withdraws all');
    world.notifier.click('approvals:person-1');
    world.notifier.click('answers:person-1');
    expect(world.opened, isEmpty);
  });

  test('a click told after the window came up opens what it was on, once, '
      'and not after a sign-out', () async {
    final world = away();
    world.facts.change(() => world.facts.approvalsWaiting = {'op/r1'});
    await pumpEventQueue();
    world.attended.value = true;
    world.notifier.click('approvals:person-1');
    world.notifier.click('approvals:person-1');
    expect(world.opened, hasLength(1));

    world.opened.clear();
    world.attended.value = false;
    world.facts.change(() => world.facts.approvalsWaiting = {'op/r1', 'op/r2'});
    await pumpEventQueue();
    world.attended.value = true;
    world.facts.change(() => world.facts.noticePerson = null);
    world.notifier.click('approvals:person-1');
    expect(world.opened, isEmpty);
  });

  test('another person signing in is not told of the first person\'s '
      'requests', () async {
    final world = away();
    world.facts.change(() => world.facts.approvalsWaiting = {'op/r1'});
    await pumpEventQueue();
    world.facts.change(() {
      world.facts.noticePerson = 'person-2';
      world.facts.approvalsWaiting = {'op/r1'};
    });
    await pumpEventQueue();
    expect(world.notifier.shown, isEmpty, reason: 'seen, not new, for them');
    world.notifier.click('approvals:person-1');
    expect(world.opened, isEmpty);
  });

  test(
    'disposing withdraws what is shown and lets go of the notifier',
    () async {
      final world = away();
      world.facts.change(() => world.facts.approvalsWaiting = {'op/r1'});
      await pumpEventQueue();
      expect(world.notifier.shown, isNotEmpty);
      world.notices.dispose();
      expect(world.notifier.shown, isEmpty);
      expect(world.notifier.disposed, isTrue);
    },
  );
}
