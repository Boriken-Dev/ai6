import 'dart:async';

import 'package:coqui_acp_chat_ui/coqui_acp_chat_ui.dart' show Composer;
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:outer_office/assistant/assistant_controller.dart';
import 'package:outer_office/assistant/assistant_panel.dart';
import 'package:outer_office/assistant/chat_parts.dart' show DrawnFrom;
import 'package:outer_office/assistant/images.dart';
import 'package:caney/pictures.dart' show PictureRow;
import 'package:outer_office/assistant/own_agent_chat.dart';
import 'package:outer_office/assistant/own_agent_page.dart'
    show AgentAdapter, AgentLink, AgentLinkCode, OwnAgentApi;
import 'package:outer_office/assistant/waiting_messages.dart';
import 'package:outer_office/charges/attach_view.dart';
import 'package:outer_office/charges/attachment.dart';
import 'package:outer_office/charges/charge_talk.dart';
import 'package:outer_office/charges/charges_model.dart' show WakeBlocked;

import 'charges_test.dart' show FakeAttach;
import 'looks.dart';
import 'polish_test.dart' show FakeChannel;

// What is around the transcript is drawn again only when something it draws of the controller is
// another value (`DrawnFrom`), so a value left out of what it compares would stay on the screen as
// it was. Each test changes one value alone, tells the listeners and looks at what is drawn.

class _Links implements OwnAgentApi {
  bool allowed = true;

  @override
  Uri get apiOrigin => Uri.parse('https://oo.example');

  @override
  bool get canOwnAgent => allowed;

  @override
  bool get visible => true;

  @override
  Future<List<AgentLink>> loadAgentLinks() async => const [
    AgentLink(
      linkId: 'link-1',
      personId: 'ana',
      label: 'work-laptop',
      peerId: 'sha256:link-1',
      createdAt: 1_800_000_000,
      pending: false,
      confirmedAt: 1_800_000_001,
      connected: true,
      tools: true,
    ),
  ];

  @override
  List<AgentAdapter> get agentAdapters => const [];

  @override
  Future<AgentLinkCode> createAgentLinkCode() => throw UnimplementedError();

  @override
  Future<AgentLink> confirmAgentLink(String linkId) =>
      throw UnimplementedError();

  @override
  Future<void> revokeAgentLink(String linkId) => throw UnimplementedError();
}

/// What is kept of a charge's conversation, each page as the test gives it.
class _Talk implements ChargeTalk {
  TalkPage newest = const TalkPage();
  Completer<TalkPage>? older;
  bool fails = false;

  @override
  Future<TalkPage> page({int? before}) async {
    if (before != null) return (older = Completer()).future;
    if (fails) throw StateError('not read');
    return newest;
  }

  @override
  Future<({KeptMessage kept, WakeBlocked? blocked})> say(String text) =>
      throw UnimplementedError();

  @override
  List<MissionEnd> get ends => const [];

  @override
  Listenable get changes => ChangeNotifier();
}

AssistantEntry _request(String status) => AssistantEntry(
  role: 'permission',
  text: 'Run the tests',
  at: 2,
  data: {'id': 'r1', 'title': 'Run the tests', 'status': status},
);

const _said = AssistantEntry(role: 'person', text: 'Hello', at: 1);
const _onAgent = AssistantRunner.ownAgent('link-1');

/// Does [change] to [controller], tells its listeners and draws the frame.
Future<void> _change<C extends ChangeNotifier>(
  WidgetTester tester,
  C controller,
  void Function(C controller) change,
) async {
  change(controller);
  controller.notifyListeners();
  await tester.pump();
}

Composer _composer(WidgetTester tester) =>
    tester.widget<Composer>(find.byType(Composer));

Future<void> _pump(WidgetTester tester, Widget chat) async {
  tester.view.physicalSize = const Size(1000, 1100);
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.reset);
  await tester.pumpWidget(
    MaterialApp(
      theme: ooTheme(OoSide.officeDark),
      home: Scaffold(body: chat),
    ),
  );
}

/// Moneypenny's chat, connected, with nothing said.
Future<(AssistantController, FakeChannel)> _open(
  WidgetTester tester, {
  OwnAgentLinks? links,
  ComposerImages? images,
  bool takesImages = false,
}) async {
  final channel = FakeChannel();
  final controller = AssistantController(token: 't', connect: () => channel);
  addTearDown(controller.dispose);
  if (links != null) addTearDown(links.dispose);
  await _pump(
    tester,
    AssistantPanel(
      controller: controller,
      ownAgents: links,
      images: images,
      takesImages: takesImages,
      paste: (context, {alsoWithText = false}) async => const [],
    ),
  );
  channel.answer({'type': 'ready', 'conversation': 'c-1', 'entries': []});
  await tester.pump();
  await tester.pump();
  return (controller, channel);
}

/// The view of an attached Run, live; each time it connects it gets a socket of its own.
Future<(Attachment, FakeAttach)> _attach(WidgetTester tester) async {
  final sockets = <FakeAttach>[];
  await _pump(
    tester,
    AttachView(
      token: 't',
      target: const ChargeTarget('operation:G'),
      connect: () => (sockets..add(FakeAttach())).last,
      canInterrupt: true,
      agent: '007',
      me: const {'ana'},
    ),
  );
  final socket = sockets.single
    ..attached()
    ..frame(1, 'ready', {'busy': false});
  await tester.pump();
  await tester.pump();
  final drawn = tester.widget<DrawnFrom<Object?>>(
    find.byWidgetPredicate((widget) => widget is DrawnFrom),
  );
  return (drawn.source as Attachment, socket);
}

void main() {
  group("Moneypenny's panel draws again when it changes:", () {
    testWidgets('connected', (tester) async {
      final (controller, channel) = await _open(tester);
      // With the socket gone it is not connecting either, so nothing else changes with it.
      await channel.close();
      await tester.pump();
      await _change(tester, controller, (c) => c.stopRetrying());
      expect(controller.connecting, isFalse);
      expect(_composer(tester).enabled, isFalse);
      expect(find.text(moneypennyPrompts.first), findsNothing);
      await _change(tester, controller, (c) => c.connected = true);
      expect(_composer(tester).enabled, isTrue);
      expect(find.text(moneypennyPrompts.first), findsOneWidget);
    });

    testWidgets('connecting, as it tries again by itself', (tester) async {
      final channels = <FakeChannel>[];
      final controller = AssistantController(
        token: 't',
        connect: () => (channels..add(FakeChannel())).last,
        retryDelay: const Duration(seconds: 1),
      );
      await _pump(tester, AssistantPanel(controller: controller));
      await tester.pump();
      await channels.single.close();
      await tester.pump();
      await tester.pump();
      expect(controller.connecting, isFalse);
      expect(find.text('Try again'), findsOneWidget);
      await tester.pump(const Duration(milliseconds: 1100));
      await tester.pump();
      expect(controller.connecting, isTrue);
      expect(find.text('Try again'), findsNothing);
      expect(find.text('Reconnecting…'), findsOneWidget);
      await tester.pumpWidget(const SizedBox.shrink());
      controller.dispose();
    });

    testWidgets('reconnecting', (tester) async {
      final (controller, _) = await _open(tester);
      await _change(tester, controller, (c) => c.problem = 'It closed.');
      expect(find.text('Stop trying'), findsNothing);
      await _change(tester, controller, (c) => c.reconnecting = true);
      expect(find.text('Reconnecting…'), findsOneWidget);
      expect(find.text('Stop trying'), findsOneWidget);
    });

    testWidgets('busy', (tester) async {
      final (controller, _) = await _open(tester);
      expect(_composer(tester).working, isFalse);
      expect(find.text(moneypennyPrompts.first), findsOneWidget);
      await _change(tester, controller, (c) => c.busy = true);
      expect(find.text('Answering…'), findsOneWidget);
      expect(_composer(tester).working, isTrue);
      expect(find.text(moneypennyPrompts.first), findsNothing);
      await _change(tester, controller, (c) => c.busy = false);
      expect(find.text('Answering…'), findsNothing);
      expect(_composer(tester).working, isFalse);
    });

    testWidgets('stopping', (tester) async {
      final (controller, _) = await _open(tester);
      await _change(tester, controller, (c) => c.busy = true);
      expect(_composer(tester).onStop, isNotNull);
      await _change(tester, controller, (c) => c.stopping = true);
      expect(find.text('Stopping…'), findsOneWidget);
      expect(_composer(tester).onStop, isNull);
    });

    testWidgets('whether anything was said', (tester) async {
      final (controller, _) = await _open(tester);
      expect(find.text(moneypennyPrompts.first), findsOneWidget);
      await _change(tester, controller, (c) => c.entries = const [_said]);
      expect(find.text(moneypennyPrompts.first), findsNothing);
    });

    testWidgets('whether a request waits', (tester) async {
      final (controller, _) = await _open(tester);
      await _change(tester, controller, (c) {
        c
          ..busy = true
          ..entries = [_said, _request('pending')];
      });
      expect(_composer(tester).canQueue, isTrue);
      expect(_composer(tester).hint, 'Message for after this turn');
      await _change(
        tester,
        controller,
        (c) => c.entries = [_said, _request('allowed')],
      );
      expect(_composer(tester).canQueue, isFalse);
      expect(_composer(tester).hint, 'Ask Moneypenny…');
    });

    testWidgets('the problem', (tester) async {
      final (controller, _) = await _open(tester);
      await _change(tester, controller, (c) => c.problem = 'Refused once.');
      expect(find.text('Refused once.'), findsOneWidget);
      await _change(tester, controller, (c) => c.problem = 'Refused twice.');
      expect(find.text('Refused twice.'), findsOneWidget);
      await _change(tester, controller, (c) => c.problem = null);
      expect(find.text('Refused twice.'), findsNothing);
    });

    testWidgets('the cost', (tester) async {
      final (controller, _) = await _open(tester);
      expect(find.textContaining('in this conversation'), findsNothing);
      await _change(tester, controller, (c) => c.costMicroUsd = 1_250_000);
      expect(find.text(r'Used $1.25 in this conversation'), findsOneWidget);
      await _change(tester, controller, (c) => c.costMicroUsd = 1_500_000);
      expect(find.text(r'Used $1.50 in this conversation'), findsOneWidget);
    });

    testWidgets('where it runs', (tester) async {
      final (controller, _) = await _open(
        tester,
        links: OwnAgentLinks(_Links()),
      );
      await _change(tester, controller, (c) => c.entries = const [_said]);
      expect(find.byType(OwnAgentStrip), findsNothing);
      await _change(tester, controller, (c) => c.runner = _onAgent);
      expect(find.textContaining('work-laptop'), findsOneWidget);
      await _change(
        tester,
        controller,
        (c) => c.runner = const AssistantRunner.ownAgent('another'),
      );
      expect(find.textContaining('a linked agent'), findsOneWidget);
    });

    testWidgets('whether its agent is lost', (tester) async {
      final (controller, _) = await _open(
        tester,
        links: OwnAgentLinks(_Links()),
      );
      await _change(tester, controller, (c) => c.runner = _onAgent);
      expect(_composer(tester).enabled, isTrue);
      await _change(tester, controller, (c) => c.link = LinkStatus.lost);
      expect(find.byType(LostLinkBar), findsOneWidget);
      expect(_composer(tester).enabled, isFalse);
      await _change(tester, controller, (c) => c.link = LinkStatus.connected);
      expect(find.byType(LostLinkBar), findsNothing);
      expect(_composer(tester).enabled, isTrue);
    });

    testWidgets('the conversation a new one is made from', (tester) async {
      final (controller, _) = await _open(
        tester,
        links: OwnAgentLinks(_Links()),
      );
      bool offered() => tester
          .widget<PopupMenuButton<AssistantRunner>>(
            find.byType(PopupMenuButton<AssistantRunner>),
          )
          .enabled;
      await _change(tester, controller, (c) {
        c
          ..runner = _onAgent
          ..link = LinkStatus.lost
          ..conversationId = null;
      });
      expect(offered(), isFalse);
      await _change(tester, controller, (c) => c.conversationId = 'c-2');
      expect(offered(), isTrue);
    });

    testWidgets('the permission mode', (tester) async {
      final (controller, _) = await _open(tester);
      await _change(tester, controller, (c) => c.runner = _onAgent);
      expect(
        find.text(permissionModeMeaning(PermissionMode.manual)),
        findsOneWidget,
      );
      await _change(
        tester,
        controller,
        (c) => c.permissionMode = PermissionMode.plan,
      );
      expect(
        find.text(permissionModeMeaning(PermissionMode.plan)),
        findsOneWidget,
      );
    });

    testWidgets("the agent's options", (tester) async {
      final (controller, _) = await _open(tester);
      await _change(tester, controller, (c) => c.runner = _onAgent);
      expect(find.text('Model: deep'), findsNothing);
      await _change(
        tester,
        controller,
        (c) => c.agentOptions = const AgentOptions(model: 'deep'),
      );
      expect(find.text('Model: deep'), findsOneWidget);
    });

    testWidgets('the messages that wait, their words and why they are held', (
      tester,
    ) async {
      final (controller, _) = await _open(tester);
      final message = WaitingMessage('Later');
      controller.sayAfterTurn(message);
      await tester.pump();
      expect(find.text('Later'), findsOneWidget);
      controller.waiting.edit(message, 'Later, please');
      await tester.pump();
      expect(find.text('Later, please'), findsOneWidget);
      expect(find.textContaining('the turn failed'), findsNothing);
      await _change(
        tester,
        controller,
        (c) => c.waiting.hold('the turn failed'),
      );
      expect(find.textContaining('the turn failed'), findsOneWidget);
      controller.waiting.remove(message);
      await tester.pump();
      expect(find.text('Later, please'), findsNothing);
    });

    testWidgets('whether the person may use agents of their own', (
      tester,
    ) async {
      final api = _Links();
      final (controller, _) = await _open(tester, links: OwnAgentLinks(api));
      expect(find.byType(RunnerChoice), findsOneWidget);
      api.allowed = false;
      await _change(tester, controller, (_) {});
      expect(find.byType(RunnerChoice), findsNothing);
    });

    testWidgets('the notice above the composer, which sending takes away', (
      tester,
    ) async {
      final (_, channel) = await _open(tester, takesImages: true);
      _composer(tester).plusItems.whereType<MenuItemButton>().last.onPressed!();
      await tester.pump();
      await tester.pump();
      expect(find.byKey(const ValueKey('images-notice')), findsOneWidget);
      _composer(tester).controller.text = 'Hello';
      _composer(tester).onSend();
      await tester.pump();
      expect(channel.sent.last['text'], 'Hello');
      expect(find.byKey(const ValueKey('images-notice')), findsNothing);
    });

    testWidgets('the pictures of the message being written', (tester) async {
      final images = ComposerImages();
      addTearDown(images.dispose);
      await _open(tester, images: images, takesImages: true);
      expect(find.byType(PictureRow), findsNothing);
      final picture = await rootBundle.load(MoneypennyAvatar.asset);
      images.addAll([
        OutgoingImage('image/png', Uint8List.sublistView(picture)),
      ]);
      await tester.pump();
      expect(find.byType(PictureRow), findsOneWidget);
      images.clear();
      await tester.pump();
      expect(find.byType(PictureRow), findsNothing);
    });
  });

  group("a Run's view draws again when it changes:", () {
    testWidgets('its phase', (tester) async {
      final (attachment, _) = await _attach(tester);
      expect(find.text('Ready'), findsOneWidget);
      await _change(tester, attachment, (a) => a.phase = AttachPhase.replaying);
      expect(find.text('Reading what it said'), findsOneWidget);
      await _change(tester, attachment, (a) => a.phase = AttachPhase.live);
      expect(find.text('Ready'), findsOneWidget);
    });

    testWidgets('whether it is attached', (tester) async {
      final (attachment, socket) = await _attach(tester);
      expect(_composer(tester).enabled, isTrue);
      await socket.drop();
      await tester.pump();
      await tester.pump();
      expect(find.byKey(const ValueKey('attach-reconnect')), findsOneWidget);
      expect(_composer(tester).enabled, isFalse);
      await _change(tester, attachment, (a) => a.connect());
      await _change(tester, attachment, (a) => a.phase = AttachPhase.live);
      expect(find.byKey(const ValueKey('attach-reconnect')), findsNothing);
      expect(_composer(tester).enabled, isTrue);
    });

    testWidgets('whether a turn runs', (tester) async {
      final (attachment, _) = await _attach(tester);
      expect(_composer(tester).working, isFalse);
      await _change(tester, attachment, (a) => a.busy = true);
      expect(find.text('Answering…'), findsOneWidget);
      expect(_composer(tester).working, isTrue);
      await _change(tester, attachment, (a) => a.busy = false);
      expect(find.text('Ready'), findsOneWidget);
      expect(_composer(tester).working, isFalse);
    });

    testWidgets('whether a request waits', (tester) async {
      final (_, socket) = await _attach(tester);
      expect(_composer(tester).hint, 'Message the Agent');
      socket.frame(2, 'permission', {'request': 1, 'tool': 'Run a command'});
      await tester.pump();
      await tester.pump();
      expect(_composer(tester).canQueue, isTrue);
      expect(_composer(tester).hint, 'Message for after this turn');
      socket.frame(3, 'answered', {'request': 1, 'by': 'bo', 'option': 'deny'});
      await tester.pump();
      await tester.pump();
      expect(_composer(tester).canQueue, isFalse);
      expect(_composer(tester).hint, 'Message the Agent');
    });

    testWidgets('what was refused', (tester) async {
      final (attachment, _) = await _attach(tester);
      await _change(tester, attachment, (a) => a.refusal = 'Not now.');
      expect(find.text('Not now.'), findsOneWidget);
      await _change(tester, attachment, (a) => a.refusal = null);
      expect(find.text('Not now.'), findsNothing);
    });

    testWidgets('the messages that wait and why they are held', (tester) async {
      final (attachment, _) = await _attach(tester);
      final message = WaitingMessage('Later');
      attachment.waiting.add(message);
      await tester.pump();
      expect(find.text('Later'), findsOneWidget);
      attachment.waiting.edit(message, 'Later, please');
      await tester.pump();
      expect(find.text('Later, please'), findsOneWidget);
      await _change(
        tester,
        attachment,
        (a) => a.waiting.hold('the turn was interrupted'),
      );
      expect(find.textContaining('the turn was interrupted'), findsOneWidget);
    });
  });

  group("a charge's chat draws again when it changes:", () {
    /// The chat of a charge, whose Run is live unless [refused].
    Future<List<FakeAttach>> open(
      WidgetTester tester,
      _Talk talk, {
      bool refused = false,
    }) async {
      final sockets = <FakeAttach>[];
      await _pump(
        tester,
        AttachView(
          token: 't',
          target: const ChargeTarget('operation:G'),
          connect: () => (sockets..add(FakeAttach())).last,
          canInterrupt: true,
          agent: '007',
          name: 'Operation G',
          me: const {'ana'},
          conversation: talk,
          retryDelay: const Duration(seconds: 1),
        ),
      );
      if (refused) {
        sockets.last.receive({'type': 'error', 'code': 'no_run'});
      } else {
        sockets.last
          ..attached()
          ..frame(1, 'ready', {'busy': false});
      }
      for (var i = 0; i < 4; i++) {
        await tester.pump();
      }
      return sockets;
    }

    /// Lets go of the view, whose wait for the Run is a timer.
    Future<void> close(WidgetTester tester) =>
        tester.pumpWidget(const SizedBox.shrink());

    testWidgets('whether it is away and why', (tester) async {
      final talk = _Talk();
      final sockets = await open(tester, talk, refused: true);
      expect(find.text('Away'), findsOneWidget);
      expect(find.textContaining('Your message starts one.'), findsOneWidget);
      expect(_composer(tester).enabled, isTrue);
      // It tries again by itself, and now nothing may start a Run.
      talk.newest = TalkPage(
        blocked: WakeBlocked.fromJson(const {'reason': 'no_station'}),
      );
      await tester.pump(const Duration(seconds: 1));
      expect(sockets, hasLength(2));
      sockets.last.receive({'type': 'error', 'code': 'no_run'});
      for (var i = 0; i < 4; i++) {
        await tester.pump();
      }
      expect(find.textContaining('No Run may start now'), findsOneWidget);
      await tester.pump(const Duration(seconds: 2));
      sockets.last
        ..attached()
        ..frame(1, 'ready', {'busy': false});
      for (var i = 0; i < 4; i++) {
        await tester.pump();
      }
      expect(find.byKey(const ValueKey('away-why')), findsNothing);
      expect(find.text('Ready'), findsOneWidget);
      await close(tester);
    });

    testWidgets('the problem and that it can be tried again', (tester) async {
      final talk = _Talk()..fails = true;
      await open(tester, talk);
      expect(find.text('Try again'), findsOneWidget);
      talk.fails = false;
      await tester.tap(find.text('Try again'));
      for (var i = 0; i < 4; i++) {
        await tester.pump();
      }
      expect(find.text('Try again'), findsNothing);
      await close(tester);
    });

    testWidgets('whether there is more to read, and that it is read', (
      tester,
    ) async {
      final talk = _Talk()..newest = const TalkPage(before: 40);
      await open(tester, talk);
      await tester.tap(find.text('Show earlier messages'));
      await tester.pump();
      expect(find.text('Reading earlier messages…'), findsOneWidget);
      talk.older!.complete(const TalkPage());
      for (var i = 0; i < 4; i++) {
        await tester.pump();
      }
      expect(find.byKey(const ValueKey('earlier-messages')), findsNothing);
      await close(tester);
    });
  });
}
