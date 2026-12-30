import 'dart:async';
import 'dart:io';

import 'package:caney/shell.dart' show ShellWords;
import 'package:caney/testing.dart' show TestWindowOpening;
import 'package:caney/windows.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:outer_office/assistant/assistant_controller.dart';
import 'package:outer_office/assistant/chat_float.dart';
import 'package:outer_office/assistant/chat_layout.dart';
import 'package:outer_office/assistant/chat_region.dart';
import 'package:outer_office/assistant/chat_window.dart';
import 'package:outer_office/settings/oo_config.dart';

import 'chat_settings_fixture.dart';
import 'session_renewal_test.dart' show FakeChannel;

/// A window the fake opened: closing it, by the person or by the app, ends it once.
class FakeHandle implements AppWindowHandle {
  FakeHandle(this.request, this.id);

  @override
  final WindowRequest request;
  @override
  final String id;
  final _closed = Completer<void>();
  var activated = 0;

  @override
  WindowPlacement get placement => WindowPlacement.window;
  @override
  late String title = request.title;
  @override
  Size get size => isClosed ? Size.zero : request.size;
  @override
  bool get isClosed => _closed.isCompleted;
  @override
  Future<void> get closed => _closed.future;
  @override
  void setTitle(String title) => this.title = title;
  @override
  void setSize(Size size) {}
  @override
  bool setPlace(WindowPlace place) => false;
  @override
  void activate() => activated++;
  @override
  void close() {
    if (isClosed) return;
    _closed.complete();
    request.onClosed?.call();
  }
}

/// Windows in views mode: each open is a window drawing the request's builder.
class FakeWindows extends AppWindowList {
  FakeWindows({this.refuse_});

  WindowRefusal? refuse_;
  final opened = <FakeHandle>[];

  @override
  bool get available => refuse_ == null;

  @override
  AppWindowHandle? open(WindowRequest request) {
    if (refuse_ != null) return refuse(refuse_!);
    final handle = FakeHandle(request, 'w${opened.length}');
    opened.add(handle);
    return track(handle);
  }
}

MoneypennyChat _chat({
  ChatPreferences? preferences,
  bool outlives = false,
  bool disposeAfter = true,
}) {
  final chat = MoneypennyChat(
    controller: AssistantController(token: 't', connect: FakeChannel.new),
    preferences: preferences,
    windowOutlivesPage: outlives,
    openWindow: chatWindowOpener(app: (home) => MaterialApp(home: home)),
  );
  if (disposeAfter) addTearDown(chat.dispose);
  return chat;
}

/// Pumps a page over [windows] and gives its context, as the shell has it.
Future<BuildContext> _page(WidgetTester tester, AppWindows windows) async {
  late BuildContext context;
  await tester.pumpWidget(
    AppWindowsScope(
      windows: windows,
      child: MaterialApp(
        home: Builder(
          builder: (c) {
            context = c;
            return const SizedBox();
          },
        ),
      ),
    ),
  );
  return context;
}

void main() {
  _reasonsTest();
  testWidgets('popping out opens one window whose view reads the page\'s own '
      'conversation controller', (tester) async {
    final windows = FakeWindows();
    final context = await _page(tester, windows);
    final chat = _chat();
    chat.open(focus: false);
    chat.togglePopOut();
    chat.syncWindow(context);
    chat.syncWindow(context);

    expect(windows.opened, hasLength(1));
    expect(chat.layout, ChatLayout.popped);
    final request = windows.opened.single.request;
    expect(request.kind, chatWindowKind);
    expect(request.title, chatWindowTitle);

    // What the window draws is a view of this chat: the one controller, not a copy of it.
    await tester.pumpWidget(
      MaterialApp(home: Builder(builder: request.builder)),
    );
    final view = tester.widget<ChatWindowView>(find.byType(ChatWindowView));
    expect(view.chat, same(chat));
    expect(view.chat.controller, same(chat.controller));
  });

  testWidgets('the window opens inside the click, before Pop out returns', (
    tester,
  ) async {
    final windows = FakeWindows();
    final context = await _page(tester, windows);
    final chat = _chat();
    chat.windowContext = context;
    chat.open(focus: false);
    expect(windows.opened, isEmpty);
    chat.togglePopOut();
    expect(windows.opened, hasLength(1), reason: 'opened by the click itself');
    expect(chat.layout, ChatLayout.popped);
  });

  group('where the system draws a frame while it makes a window', () {
    /// The page with [chat] in it, over the platform's own windows.
    Future<AppWindows> page(WidgetTester tester, MoneypennyChat chat) async {
      late AppWindows windows;
      await tester.pumpWidget(
        WindowsHost.wrap(
          MaterialApp(
            home: Builder(
              builder: (context) {
                windows = AppWindows.of(context);
                return ChatShell(chat: chat, child: const SizedBox());
              },
            ),
          ),
        ),
      );
      return windows;
    }

    testWidgets('that frame opens no second one', (tester) async {
      final opening = TestWindowOpening();
      addTearDown(opening.dispose);
      final chat = _chat();
      final windows = await page(tester, chat);
      chat.open(focus: false);
      await tester.pump();
      chat.togglePopOut();
      await tester.pumpAndSettle();
      expect(opening.count, 1);
      expect(windows.windows, hasLength(1));
      expect(chat.layout, ChatLayout.popped);

      chat.togglePopOut();
      await tester.pumpAndSettle();
      expect(windows.windows, isEmpty);
      expect(chat.layout, ChatLayout.docked);
      expect(opening.count, 1);
    });

    testWidgets('asked for in a frame of the page it opens once', (
      tester,
    ) async {
      final opening = TestWindowOpening();
      addTearDown(opening.dispose);
      final chat = _chat();
      final windows = await page(tester, chat);
      chat.open(focus: false);
      await tester.pump();
      WidgetsBinding.instance.addPostFrameCallback((_) => chat.togglePopOut());
      WidgetsBinding.instance.scheduleFrame();
      await tester.pumpAndSettle();
      expect(opening.count, 1);
      expect(windows.windows, hasLength(1));
      chat.togglePopOut();
      await tester.pumpAndSettle();
    });

    testWidgets('a window not wanted any more once it is made is closed', (
      tester,
    ) async {
      final chat = _chat();
      final opening = TestWindowOpening(onOpening: chat.togglePopOut);
      addTearDown(opening.dispose);
      final windows = await page(tester, chat);
      chat.open(focus: false);
      await tester.pump();
      chat.togglePopOut();
      await tester.pumpAndSettle();
      expect(opening.count, 1);
      expect(windows.windows, isEmpty);
      expect(chat.layout, ChatLayout.docked);
    });

    testWidgets('one the person closes while it is made leaves her where she '
        'was', (tester) async {
      late AppWindows windows;
      final opening = TestWindowOpening(
        onOpening: () => windows.windows.single.close(),
      );
      addTearDown(opening.dispose);
      final chat = _chat();
      windows = await page(tester, chat);
      chat.open(focus: false);
      await tester.pump();
      chat.togglePopOut();
      await tester.pumpAndSettle();
      expect(windows.windows, isEmpty);
      expect(chat.layout, ChatLayout.docked);

      // The next one is a window like any other.
      opening.onOpening = null;
      chat.togglePopOut();
      await tester.pumpAndSettle();
      expect(windows.windows, hasLength(1));
      chat.togglePopOut();
      await tester.pumpAndSettle();
    });
  });

  testWidgets('the draft survives opening and closing the window, and closing '
      'it brings the chat back where it was', (tester) async {
    final windows = FakeWindows();
    final context = await _page(tester, windows);
    final chat = _chat();
    chat.open(to: ChatLayout.expanded, focus: false);
    chat.message.text = 'half a thought';
    chat.togglePopOut();
    chat.syncWindow(context);
    expect(chat.layout, ChatLayout.popped);
    expect(chat.message.text, 'half a thought');

    windows.opened.single.close();
    expect(chat.layout, ChatLayout.expanded);
    expect(chat.message.text, 'half a thought');
    expect(windows.opened, hasLength(1));
  });

  testWidgets('bringing her back closes the window, and closing the page\'s '
      'chat closes it too', (tester) async {
    final windows = FakeWindows();
    final context = await _page(tester, windows);
    final chat = _chat(disposeAfter: false);
    chat.open(focus: false);
    chat.togglePopOut();
    chat.syncWindow(context);
    chat.togglePopOut();
    chat.syncWindow(context);
    expect(windows.opened.single.isClosed, isTrue);
    expect(chat.layout, ChatLayout.docked);

    chat.togglePopOut();
    chat.syncWindow(context);
    expect(windows.opened, hasLength(2));
    chat.dispose();
    expect(windows.opened.last.isClosed, isTrue);
  });

  testWidgets('with views off she stays where she was and says why, in '
      'caney\'s words and the page\'s reason, each time', (tester) async {
    final windows = InlineWindows(webFallback: WebWindowFallback.frame);
    final context = await _page(tester, windows);
    final chat = _chat();
    chat.open(focus: false);
    expect(chat.layout, ChatLayout.docked);
    for (var i = 0; i < 2; i++) {
      chat.togglePopOut();
      chat.syncWindow(context);
      expect(chat.layout, ChatLayout.docked);
      expect(
        chat.windowNotice,
        '${const ShellWords().windowRefused(WindowRefusal.inline)} '
        '${chatWindowUnavailable(WebWindowFallback.frame)}',
      );
      expect(chat.windowTryAgain, isNull, reason: 'nothing to try again');
      chat.dismissWindowNotice();
    }
  });

  testWidgets('a blocked window leaves her floating where she floated, and '
      'offers Try again, which asks again', (tester) async {
    final windows = FakeWindows(refuse_: WindowRefusal.blocked);
    final context = await _page(tester, windows);
    final chat = _chat();
    chat.windowContext = context;
    chat.open(to: ChatLayout.floating, focus: false);
    chat.togglePopOut();
    expect(chat.layout, ChatLayout.floating);
    expect(
      chat.windowNotice,
      const ShellWords().windowRefused(WindowRefusal.blocked),
    );
    expect(chat.windowTryAgain, const ShellWords().tryAgain);

    windows.refuse_ = null; // the person allowed pop-ups
    chat.togglePopOut();
    expect(chat.layout, ChatLayout.popped);
    expect(chat.windowNotice, isNull);
    expect(windows.opened, hasLength(1));
  });

  testWidgets('where the app has no windows at all she stays too', (
    tester,
  ) async {
    late BuildContext context;
    await tester.pumpWidget(
      MaterialApp(
        home: Builder(
          builder: (c) {
            context = c;
            return const SizedBox();
          },
        ),
      ),
    );
    final chat = _chat();
    chat.open(focus: false);
    chat.togglePopOut();
    chat.syncWindow(context);
    expect(chat.layout, ChatLayout.docked);
    expect(chat.windowNotice, contains(const ShellWords().windowRefused(null)));
    expect(chat.windowNotice, const ShellWords().windowRefused(null));
  });

  group('the floating panel\'s place', () {
    test('survives a new sign-in', () async {
      final fixture = ChatSettingsFixture();
      final first = _chat(preferences: fixture.preferences);
      await first.restore('ana', narrow: false);
      first.open(to: ChatLayout.floating, focus: false);
      first.dock(to: ChatSide.left);
      first.toggleFloating();
      first.setFloat(
        const ChatFloat(left: 120, top: 80, width: 500, height: 400),
      );
      await Future<void>.delayed(Duration.zero);

      // Signing out and in again makes a new chat over the same record.
      final second = _chat(preferences: fixture.preferences);
      await second.restore('ana', narrow: false);
      expect(second.layout, ChatLayout.floating);
      expect(second.side, ChatSide.left);
      expect(
        second.floatPlace,
        const ChatFloat(left: 120, top: 80, width: 500, height: 400),
      );
    });

    test('stays inside a window that is smaller', () {
      const settings = ChatSettings();
      const place = ChatFloat(left: 900, top: 700, width: 700, height: 900);
      final rect = place.place(const Size(800, 600), settings);
      expect(rect.left, greaterThanOrEqualTo(0));
      expect(rect.top, greaterThanOrEqualTo(0));
      expect(rect.right, lessThanOrEqualTo(800));
      expect(rect.bottom, lessThanOrEqualTo(600));
      // Never moved: the lower right, a margin off.
      final home = ChatFloat(
        width: settings.floatWidth,
        height: settings.floatHeight,
      ).place(const Size(1200, 900), settings);
      expect(home.right, 1200 - 16);
      expect(home.bottom, 900 - 16);
    });

    test('resizing keeps the size within the settings and the window', () {
      const settings = ChatSettings();
      const area = Size(1000, 800);
      const from = Rect.fromLTWH(500, 300, 400, 400);
      final wider = resizedFloat(
        from,
        const Offset(-5000, -5000),
        area: area,
        settings: settings,
        left: true,
        top: true,
      );
      expect(wider.width, settings.maxWidth);
      expect(wider.right, from.right);
      expect(wider.top, 0);
      final narrow = resizedFloat(
        from,
        const Offset(5000, 5000),
        area: area,
        settings: settings,
        left: true,
        top: true,
      );
      expect(narrow.width, settings.minWidth);
      expect(narrow.height, settings.minHeight);
      expect(narrow.bottom, from.bottom);
    });
  });

  test('no file of the second-app pop-out is left', () {
    final lib = Directory('lib');
    final test = Directory('test');
    final names = [
      for (final dir in [lib, test])
        for (final file in dir.listSync(recursive: true))
          if (file is File) file.path.replaceAll(r'\', '/'),
    ];
    expect(names.where((name) => name.contains('chat_popout')), isEmpty);
    for (final dir in [lib, Directory('web')]) {
      for (final file in dir.listSync(recursive: true).whereType<File>()) {
        // Images and the module a web build writes are not text.
        if (RegExp(r'\.(png|wasm)$').hasMatch(file.path)) continue;
        final text = file.readAsStringSync();
        expect(text.contains('oo_window'), isFalse, reason: file.path);
        expect(text.contains('BroadcastChannel'), isFalse, reason: file.path);
      }
    }
  });
}

void _reasonsTest() {
  test('every reason a page has no windows has its own plain words', () {
    final said = {
      for (final why in WebWindowFallback.values) chatWindowUnavailable(why),
    };
    // Two of them, the start and the missing windowing, are one thing to a person.
    expect(said.length, WebWindowFallback.values.length - 1);
    expect(
      chatWindowUnavailable(WebWindowFallback.app),
      contains('keeps the app in one window'),
    );
  });
}
