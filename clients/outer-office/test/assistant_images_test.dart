import 'dart:convert';
import 'dart:ui' as ui;

// ignore: deprecated_member_use
import 'package:caney/pictures.dart' show PictureUnfit;
// ignore: deprecated_member_use
import 'package:caney/window_files.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:outer_office/assistant/assistant_controller.dart';
import 'package:outer_office/assistant/assistant_panel.dart';
import 'package:outer_office/assistant/images.dart';

import 'assistant_test.dart' show FakeChannel;

/// A 1x1 transparent PNG.
final Uint8List png = base64Decode(
  'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==',
);

/// A file the person gave: its bytes, read when asked.
class FakeFile implements WindowFile {
  FakeFile(this.name, this.bytes, {this.fails = false});

  @override
  final String name;
  final Uint8List bytes;
  final bool fails;

  @override
  String? get mimeType => null;

  @override
  int? get size => bytes.length;

  @override
  String? get path => null;

  @override
  Future<Uint8List> readAsBytes() async =>
      fails ? throw StateError('unreadable') : bytes;
}

/// What the person's file chooser answers, and the window each time it was asked in.
class FakePicker {
  PickAnswer answer = const PickCancelled();
  final contexts = <BuildContext>[];
  final accepts = <List<String>>[];

  Future<PickAnswer> call(
    BuildContext context, {
    bool multiple = true,
    List<String> accept = const [],
  }) async {
    contexts.add(context);
    accepts.add(accept);
    return answer;
  }
}

/// What the clipboard gives when the Paste entry reads it.
class FakeClipboard {
  List<WindowFile> files = const [];
  final contexts = <BuildContext>[];
  final withText = <bool>[];

  Future<List<WindowFile>> call(
    BuildContext context, {
    bool alsoWithText = false,
  }) async {
    contexts.add(context);
    withText.add(alsoWithText);
    return files;
  }
}

/// What the views of a test show; a test changes it to move a chat to another window.
class WindowScope extends InheritedWidget {
  const WindowScope(this.name, {required super.child, super.key});

  final String name;

  @override
  bool updateShouldNotify(WindowScope old) => old.name != name;
}

AssistantController _controller(WidgetTester tester, FakeChannel channel) {
  tester.view.physicalSize = const Size(800, 1600);
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.resetPhysicalSize);
  addTearDown(tester.view.resetDevicePixelRatio);
  final controller = AssistantController(
    token: 'user-token',
    connect: () => channel,
  );
  addTearDown(controller.dispose);
  return controller;
}

Widget _app(Widget panel) => MaterialApp(home: Scaffold(body: panel));

/// The thumbnail of the [n]th picture of the message being written.
Finder thumbnail(int n) => find.bySemanticsLabel('Show Image $n larger');

/// Pasted into the chat, as caney's paste area gives it.
void paste(WidgetTester tester, List<WindowFile> files) =>
    tester.widget<FilePasteArea>(find.byType(FilePasteArea)).onFiles(files);

/// Dropped on the message box, as caney's drop area gives it.
void drop(WidgetTester tester, List<WindowFile> files) =>
    tester.widget<FileDropArea>(find.byType(FileDropArea)).onFiles(files);

FakeClipboard clipboard = FakeClipboard();

Future<(FakeChannel, FakePicker)> showPanel(
  WidgetTester tester, {
  ImageLoader? loader,
  bool takesImages = true,
  bool inBrowser = false,
  ComposerImages? images,
}) async {
  final channel = FakeChannel();
  final picker = FakePicker();
  clipboard = FakeClipboard();
  await tester.pumpWidget(
    _app(
      AssistantPanel(
        controller: _controller(tester, channel),
        takesImages: takesImages,
        inBrowser: inBrowser,
        pick: picker.call,
        paste: clipboard.call,
        images: images,
        imageLoader: loader,
      ),
    ),
  );
  channel.answer({'type': 'ready', 'conversation': 'c-1', 'entries': []});
  await tester.pumpAndSettle();
  return (channel, picker);
}

void main() {
  test(
    'a picture is sent without its text chunks, and only pictures are',
    () async {
      // A chunk naming where the picture was taken, before the end chunk.
      final chunk = [
        0,
        0,
        0,
        7,
        ...ascii.encode('tEXt'),
        ...ascii.encode('GPS\u0000lat'),
        0,
        0,
        0,
        0,
      ];
      final tagged = Uint8List.fromList([
        ...png.sublist(0, png.length - 12),
        ...chunk,
        ...png.sublist(png.length - 12),
      ]);
      final found = await imagesToSend([
        FakeFile('20261231_home.png', tagged),
        FakeFile('plan.pdf', ascii.encode('%PDF-1.7')),
      ]);
      expect(found.images.single.mediaType, 'image/png');
      expect(found.images.single.bytes, png);
      expect(found.refused, [
        (name: 'plan.pdf', why: PictureUnfit.notAPicture),
      ]);
    },
  );

  testWidgets('a picture over the edge is scaled down before it is sent', (
    tester,
  ) async {
    final found = await tester.runAsync(() async {
      final recorder = ui.PictureRecorder();
      ui.Canvas(recorder).drawRect(
        const ui.Rect.fromLTWH(0, 0, 3000, 100),
        ui.Paint()..color = const ui.Color(0xff336699),
      );
      final drawn = await recorder.endRecording().toImage(3000, 100);
      final data = await drawn.toByteData(format: ui.ImageByteFormat.png);
      drawn.dispose();
      return imagesToSend([FakeFile('wide.png', data!.buffer.asUint8List())]);
    });
    final sent = ByteData.sublistView(found!.images.single.bytes);
    // The width in a PNG's header.
    expect(sent.getUint32(16), 2048);
  });

  testWidgets(
    'a pasted image shows as a thumbnail, enlarges and goes with the message',
    (tester) async {
      final (channel, _) = await showPanel(tester);
      paste(tester, [FakeFile('shot.png', png)]);
      await tester.pumpAndSettle();
      expect(thumbnail(1), findsOneWidget);

      await tester.tap(thumbnail(1));
      await tester.pumpAndSettle();
      final large = find.text('Image 1');
      expect(large, findsOneWidget);
      await tester.tap(find.byTooltip('Close'));
      await tester.pumpAndSettle();
      expect(large, findsNothing);

      await tester.enterText(find.byType(TextField), 'What is wrong here?');
      await tester.tap(find.byTooltip('Send'));
      await tester.pumpAndSettle();
      final sent = channel.sent.last;
      expect(sent['type'], 'message');
      expect(sent['images'], [
        {'media_type': 'image/png', 'data': base64Encode(png)},
      ]);
      expect(thumbnail(1), findsNothing, reason: 'sent');
    },
  );

  for (final inBrowser in [true, false]) {
    testWidgets(
      inBrowser
          ? 'in a web page Ctrl+V is the browser\'s, which brings the pictures with it'
          : 'on a desktop Ctrl+V pastes the clipboard\'s text',
      (tester) async {
        final reads = <String>[];
        tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(
          SystemChannels.platform,
          (call) async {
            if (!call.method.startsWith('Clipboard.')) return null;
            reads.add(call.method);
            return call.method == 'Clipboard.hasStrings'
                ? {'value': true}
                : {'text': 'pasted'};
          },
        );
        addTearDown(
          () => tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(
            SystemChannels.platform,
            null,
          ),
        );
        await showPanel(tester, inBrowser: inBrowser);
        await tester.tap(find.byType(TextField));
        await tester.pump();
        reads.clear();
        await tester.sendKeyDownEvent(LogicalKeyboardKey.controlLeft);
        final taken = await tester.sendKeyDownEvent(LogicalKeyboardKey.keyV);
        await tester.sendKeyUpEvent(LogicalKeyboardKey.keyV);
        await tester.sendKeyUpEvent(LogicalKeyboardKey.controlLeft);
        await tester.pumpAndSettle();
        expect(taken, !inBrowser, reason: 'who takes the key');
        expect(reads.contains('Clipboard.getData'), !inBrowser);
      },
    );
  }

  testWidgets(
    'on a desktop Ctrl+V asks for the pictures of the clipboard first, and '
    'the field pastes when there are none',
    (tester) async {
      await showPanel(tester);
      final area = Focus.of(
        tester.element(
          find
              .descendant(
                of: find.byType(FilePasteArea),
                matching: find.byType(Focus),
              )
              .at(1),
        ),
        createDependency: false,
        scopeOk: true,
      );
      final asked = <KeyEvent>[];
      var pictures = true;
      area.onKeyEvent = (_, event) {
        if (event is! KeyDownEvent ||
            event.logicalKey != LogicalKeyboardKey.keyV) {
          return KeyEventResult.ignored;
        }
        asked.add(event);
        return pictures ? KeyEventResult.handled : KeyEventResult.ignored;
      };
      final reads = <String>[];
      tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(
        SystemChannels.platform,
        (call) async {
          if (call.method != 'Clipboard.getData') return null;
          reads.add(call.method);
          return {'text': 'pasted'};
        },
      );
      addTearDown(
        () => tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(
          SystemChannels.platform,
          null,
        ),
      );
      await tester.tap(find.byType(TextField));
      await tester.pump();
      Future<void> paste() async {
        reads.clear();
        await tester.sendKeyDownEvent(LogicalKeyboardKey.controlLeft);
        await tester.sendKeyDownEvent(LogicalKeyboardKey.keyV);
        await tester.sendKeyUpEvent(LogicalKeyboardKey.keyV);
        await tester.sendKeyUpEvent(LogicalKeyboardKey.controlLeft);
        await tester.pumpAndSettle();
      }

      await paste();
      expect(asked, isNotEmpty, reason: 'the area was asked');
      expect(reads, isEmpty, reason: 'its pictures are not text for the field');
      pictures = false;
      await paste();
      expect(reads, isNotEmpty);
      expect(find.text('pasted'), findsOneWidget);
    },
  );

  testWidgets(
    'a chat that moves to another window keeps hearing the composer\'s keys',
    (tester) async {
      final channel = FakeChannel();
      final controller = _controller(tester, channel);
      final composer = FocusNode();
      addTearDown(composer.dispose);
      Widget panel(String window) => _app(
        AssistantPanel(
          key: ValueKey(window),
          controller: controller,
          composerFocus: composer,
          inBrowser: true,
        ),
      );
      await tester.pumpWidget(panel('the page'));
      channel.answer({'type': 'ready', 'conversation': 'c-1', 'entries': []});
      await tester.pumpAndSettle();
      await tester.pumpWidget(panel('her own'));
      await tester.pumpAndSettle();
      await tester.tap(find.byType(TextField));
      await tester.pump();
      await tester.sendKeyDownEvent(LogicalKeyboardKey.controlLeft);
      final taken = await tester.sendKeyDownEvent(LogicalKeyboardKey.keyV);
      await tester.sendKeyUpEvent(LogicalKeyboardKey.keyV);
      await tester.sendKeyUpEvent(LogicalKeyboardKey.controlLeft);
      expect(taken, isFalse, reason: 'the paste is still the browser\'s');
    },
  );

  testWidgets('a picked image can be removed before sending', (tester) async {
    final (channel, picker) = await showPanel(tester);
    picker.answer = PickedFiles([FakeFile('shot.png', png)]);
    await tester.tap(find.byKey(const Key('composer-plus')));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Add an image'));
    await tester.pumpAndSettle();
    await tester.tap(find.byTooltip('Remove Image 1'));
    await tester.pumpAndSettle();
    await tester.enterText(find.byType(TextField), 'Never mind.');
    await tester.tap(find.byTooltip('Send'));
    await tester.pumpAndSettle();
    expect(channel.sent.last.containsKey('images'), isFalse);
  });

  testWidgets(
    'a message of the conversation shows its stored images, which enlarge',
    (tester) async {
      final asked = <String>[];
      final (channel, _) = await showPanel(
        tester,
        loader: (sha256) async {
          asked.add(sha256);
          return png;
        },
      );
      channel.answer({
        'type': 'entry',
        'entry': {
          'role': 'person',
          'text': 'This one.',
          'at': 1,
          'data': {
            'images': [
              {'sha256': 'abc', 'media_type': 'image/png', 'bytes': png.length},
            ],
          },
        },
      });
      await tester.pumpAndSettle();
      expect(asked, ['abc']);
      final stored = find.bySemanticsLabel('Show Your image 1 larger');
      expect(stored, findsOneWidget);
      await tester.tap(stored);
      await tester.pumpAndSettle();
      expect(find.byTooltip('Close'), findsOneWidget);
    },
  );

  group('what is given', () {
    final pdf = FakeFile('plan.pdf', ascii.encode('%PDF-1.7'));

    testWidgets(
      'a paste keeps its text in the field and attaches the picture',
      (tester) async {
        await showPanel(tester);
        final area = tester.widget<FilePasteArea>(find.byType(FilePasteArea));
        expect(area.enabled, isTrue);
        expect(
          area.alsoWithText,
          isTrue,
          reason: 'the picture beside the text',
        );
      },
    );

    testWidgets(
      'a file that is no picture is named, never dropped in silence',
      (tester) async {
        await showPanel(tester);
        paste(tester, [pdf, FakeFile('shot.png', png)]);
        await tester.pumpAndSettle();
        expect(
          find.text(
            'plan.pdf is not a picture that can be read, so it was not added.',
          ),
          findsOneWidget,
        );
        expect(thumbnail(1), findsOneWidget);
        expect(thumbnail(2), findsNothing);
        // Shown in the panel itself, which needs no scaffold, until it is dismissed.
        expect(find.byKey(const ValueKey('images-notice')), findsOneWidget);
        await tester.tap(find.byTooltip('Dismiss'));
        await tester.pumpAndSettle();
        expect(find.byKey(const ValueKey('images-notice')), findsNothing);
      },
    );

    testWidgets('a file that cannot be read is named too', (tester) async {
      await showPanel(tester);
      paste(tester, [FakeFile('broken.png', png, fails: true)]);
      await tester.pumpAndSettle();
      expect(find.textContaining('broken.png is not'), findsOneWidget);
      expect(thumbnail(1), findsNothing);
    });

    testWidgets('several refused files are named in one note', (tester) async {
      await showPanel(tester);
      paste(tester, [
        for (final n in ['a', 'b', 'c', 'd', 'e']) FakeFile(n, png.sublist(1)),
      ]);
      await tester.pumpAndSettle();
      expect(
        find.text(
          'a, b, c and 2 more are not pictures that can be read, so they were not added.',
        ),
        findsOneWidget,
      );
    });

    testWidgets('a picture dropped on the message box is attached', (
      tester,
    ) async {
      final (channel, _) = await showPanel(tester);
      drop(tester, [FakeFile('shot.png', png)]);
      await tester.pumpAndSettle();
      expect(thumbnail(1), findsOneWidget);
      await tester.enterText(find.byType(TextField), 'Look.');
      await tester.tap(find.byTooltip('Send'));
      await tester.pumpAndSettle();
      expect((channel.sent.last['images'] as List), hasLength(1));
    });

    testWidgets(
      'a file over the box shows a sign, and none shows when it is not',
      (tester) async {
        await showPanel(tester);
        final area = tester.widget<FileDropArea>(find.byType(FileDropArea));
        expect(area.enabled, isTrue);
        // Nothing is over the box: the box is drawn as it is.
        expect(find.byKey(const ValueKey('drop-pictures')), findsNothing);
        expect(find.text('Drop pictures to add them'), findsNothing);
        await tester.pumpWidget(
          _app(
            Builder(
              builder: (context) =>
                  area.builder!(context, true, const SizedBox(height: 60)),
            ),
          ),
        );
        expect(find.byKey(const ValueKey('drop-pictures')), findsOneWidget);
        expect(find.text('Drop pictures to add them'), findsOneWidget);
      },
    );

    testWidgets(
      'where pictures are not taken, nothing is listened for or offered',
      (tester) async {
        await showPanel(tester, takesImages: false);
        expect(
          tester.widget<FilePasteArea>(find.byType(FilePasteArea)).enabled,
          isFalse,
        );
        expect(
          tester.widget<FileDropArea>(find.byType(FileDropArea)).enabled,
          isFalse,
        );
        await tester.tap(find.byKey(const Key('composer-plus')));
        await tester.pumpAndSettle();
        expect(find.text('Add an image'), findsNothing);
      },
    );

    testWidgets(
      'the chooser is asked for pictures from the window of the click',
      (tester) async {
        final (_, picker) = await showPanel(tester);
        picker.answer = PickedFiles([FakeFile('shot.png', png)]);
        await tester.tap(find.byKey(const Key('composer-plus')));
        await tester.pumpAndSettle();
        await tester.tap(find.text('Add an image'));
        await tester.pumpAndSettle();
        expect(picker.contexts, hasLength(1));
        expect(picker.contexts.single.mounted, isTrue);
        expect(
          picker.accepts.single,
          containsAll(['image/png', '.jpg', '.webp']),
        );
        expect(thumbnail(1), findsOneWidget);
      },
    );

    testWidgets(
      'Paste adds the picture the clipboard holds, read in the click',
      (tester) async {
        await showPanel(tester);
        clipboard.files = [FakeFile('shot.png', png)];
        await tester.tap(find.byKey(const Key('composer-plus')));
        await tester.pumpAndSettle();
        await tester.tap(find.text('Paste'));
        await tester.pumpAndSettle();
        expect(clipboard.contexts, hasLength(1));
        expect(clipboard.contexts.single.mounted, isTrue);
        expect(
          clipboard.withText.single,
          isTrue,
          reason: 'as the paste key reads it',
        );
        expect(thumbnail(1), findsOneWidget);
      },
    );

    testWidgets('Paste says so when the clipboard holds no picture', (
      tester,
    ) async {
      await showPanel(tester);
      await tester.tap(find.byKey(const Key('composer-plus')));
      await tester.pumpAndSettle();
      await tester.tap(find.text('Paste'));
      await tester.pumpAndSettle();
      expect(
        find.text('The clipboard holds no picture to add.'),
        findsOneWidget,
      );
      expect(thumbnail(1), findsNothing);
    });

    testWidgets('a chat that takes no images offers no Paste', (tester) async {
      await showPanel(tester, takesImages: false);
      await tester.tap(find.byKey(const Key('composer-plus')));
      await tester.pumpAndSettle();
      expect(find.text('Paste'), findsNothing);
    });

    testWidgets('a chooser the browser would not open says so', (tester) async {
      final (_, picker) = await showPanel(tester);
      picker.answer = const PickRefused();
      await tester.tap(find.byKey(const Key('composer-plus')));
      await tester.pumpAndSettle();
      await tester.tap(find.text('Add an image'));
      await tester.pumpAndSettle();
      expect(
        find.textContaining('did not open the file chooser'),
        findsOneWidget,
      );
      expect(thumbnail(1), findsNothing);
    });

    testWidgets('a chooser closed with nothing chosen says nothing', (
      tester,
    ) async {
      await showPanel(tester);
      await tester.tap(find.byKey(const Key('composer-plus')));
      await tester.pumpAndSettle();
      await tester.tap(find.text('Add an image'));
      await tester.pumpAndSettle();
      expect(find.byType(SnackBar), findsNothing);
    });
  });

  group('when the chat moves between the page and its window', () {
    Future<void> showIn(
      WidgetTester tester,
      String window,
      AssistantController controller,
      ComposerImages images,
    ) => tester.pumpWidget(
      _app(
        WindowScope(
          window,
          child: AssistantPanel(
            controller: controller,
            takesImages: true,
            images: images,
          ),
        ),
      ),
    );

    testWidgets('pictures added in one window are the other\'s too', (
      tester,
    ) async {
      final channel = FakeChannel();
      final controller = _controller(tester, channel);
      final images = ComposerImages();
      addTearDown(images.dispose);
      await showIn(tester, 'page', controller, images);
      channel.answer({'type': 'ready', 'conversation': 'c-1', 'entries': []});
      await tester.pumpAndSettle();
      paste(tester, [FakeFile('shot.png', png)]);
      await tester.pumpAndSettle();
      expect(thumbnail(1), findsOneWidget);

      // The chat moves into its window: a new panel over the same draft.
      await tester.pumpWidget(const SizedBox());
      await showIn(tester, 'window', controller, images);
      await tester.pumpAndSettle();
      expect(thumbnail(1), findsOneWidget);
      paste(tester, [FakeFile('second.png', png)]);
      await tester.pumpAndSettle();
      expect(thumbnail(2), findsOneWidget);

      // And back: both are still there, and sending takes them.
      await tester.pumpWidget(const SizedBox());
      await showIn(tester, 'page', controller, images);
      await tester.pumpAndSettle();
      expect(thumbnail(2), findsOneWidget);
      await tester.enterText(find.byType(TextField), 'Both.');
      await tester.tap(find.byTooltip('Send'));
      await tester.pumpAndSettle();
      expect((channel.sent.last['images'] as List), hasLength(2));
      expect(images.images, isEmpty);
    });

    testWidgets('two panels over one draft show a picture at once', (
      tester,
    ) async {
      final channel = FakeChannel();
      final controller = _controller(tester, channel);
      final images = ComposerImages();
      addTearDown(images.dispose);
      await tester.pumpWidget(
        _app(
          Column(
            children: [
              Expanded(
                child: AssistantPanel(
                  controller: controller,
                  takesImages: true,
                  images: images,
                ),
              ),
              Expanded(
                child: AssistantPanel(
                  controller: controller,
                  takesImages: true,
                  images: images,
                ),
              ),
            ],
          ),
        ),
      );
      images.addAll([OutgoingImage('image/png', png)]);
      await tester.pumpAndSettle();
      expect(thumbnail(1), findsNWidgets(2));
      await tester.tap(find.byTooltip('Remove Image 1').first);
      await tester.pumpAndSettle();
      expect(thumbnail(1), findsNothing);
    });
  });

  group('when the gateway refuses a message', () {
    testWidgets('its words and its pictures are back in the composer, and a '
        'picture added meanwhile stays', (tester) async {
      final (channel, _) = await showPanel(tester);
      paste(tester, [FakeFile('shot.png', png)]);
      await tester.pumpAndSettle();
      await tester.enterText(find.byType(TextField), 'Look at this.');
      await tester.tap(find.byTooltip('Send'));
      await tester.pumpAndSettle();
      expect(thumbnail(1), findsNothing);

      paste(tester, [FakeFile('later.png', png)]);
      await tester.pumpAndSettle();
      channel.answer({
        'type': 'error',
        'code': 'bad_request',
        'message': 'Not sent: an image may hold 64 bytes.',
      });
      await tester.pumpAndSettle();

      expect(find.text('Look at this.'), findsOneWidget);
      expect(thumbnail(1), findsOneWidget);
      expect(thumbnail(2), findsOneWidget);
      expect(find.textContaining('Not sent'), findsOneWidget);
    });

    testWidgets('a refusal after the chat moved gives the message back in the '
        'new place', (tester) async {
      final channel = FakeChannel();
      final controller = _controller(tester, channel);
      final images = ComposerImages();
      addTearDown(images.dispose);
      Widget panel(String window) => _app(
        WindowScope(
          window,
          child: AssistantPanel(
            key: ValueKey(window),
            controller: controller,
            takesImages: true,
            images: images,
          ),
        ),
      );
      await tester.pumpWidget(panel('page'));
      channel.answer({'type': 'ready', 'conversation': 'c-1', 'entries': []});
      await tester.pumpAndSettle();
      paste(tester, [FakeFile('shot.png', png)]);
      await tester.pumpAndSettle();
      await tester.enterText(find.byType(TextField), 'Look at this.');
      await tester.tap(find.byTooltip('Send'));
      await tester.pumpAndSettle();
      expect((channel.sent.last['images'] as List), hasLength(1));

      // The chat moves into its window before the gateway answers.
      await tester.pumpWidget(const SizedBox());
      await tester.pumpWidget(panel('window'));
      await tester.pumpAndSettle();
      expect(thumbnail(1), findsNothing);
      channel.answer({'type': 'error', 'message': 'Not sent: too large.'});
      await tester.pumpAndSettle();
      expect(find.text('Look at this.'), findsOneWidget);
      expect(thumbnail(1), findsOneWidget);
    });

    testWidgets('a message the gateway took is not given back by a later '
        'error', (tester) async {
      final (channel, _) = await showPanel(tester);
      paste(tester, [FakeFile('shot.png', png)]);
      await tester.pumpAndSettle();
      await tester.enterText(find.byType(TextField), 'Look at this.');
      await tester.tap(find.byTooltip('Send'));
      await tester.pumpAndSettle();
      channel.answer({
        'type': 'entry',
        'entry': {
          'id': 'e-1',
          'role': 'person',
          'text': 'Look at this.',
          'at': 1.0,
        },
      });
      channel.answer({'type': 'error', 'message': 'Station busy.'});
      await tester.pumpAndSettle();
      expect(thumbnail(1), findsNothing);
      expect(
        find.text('Look at this.'),
        findsOneWidget,
        reason: 'in the transcript',
      );
    });

    testWidgets('a message the harness cannot take, answered with an error '
        'entry, comes back with its pictures; an answered one does not', (
      tester,
    ) async {
      final (channel, _) = await showPanel(tester);
      paste(tester, [FakeFile('shot.png', png)]);
      await tester.pumpAndSettle();
      await tester.enterText(find.byType(TextField), 'Look at this.');
      await tester.tap(find.byTooltip('Send'));
      await tester.pumpAndSettle();
      channel.answer({
        'type': 'entry',
        'entry': {
          'id': 'e-1',
          'role': 'person',
          'text': 'Look at this.',
          'at': 1.0,
        },
      });
      await tester.pumpAndSettle();
      expect(thumbnail(1), findsNothing);
      channel.answer({
        'type': 'entry',
        'entry': {
          'id': 'e-2',
          'role': 'error',
          'text':
              'No Station can run Moneypenny now: the message carries images, '
              "and the assistant's harness cannot be shown them.",
          'at': 2.0,
        },
      });
      await tester.pumpAndSettle();
      expect(thumbnail(1), findsOneWidget);
      expect(
        find.descendant(
          of: find.byType(TextField),
          matching: find.text('Look at this.'),
        ),
        findsOneWidget,
        reason: 'the words are back in the composer',
      );

      // A message that was answered is not given back by an error after the answer.
      await tester.tap(find.byTooltip('Send'));
      await tester.pumpAndSettle();
      channel.answer({
        'type': 'entry',
        'entry': {
          'id': 'e-3',
          'role': 'person',
          'text': 'Look at this.',
          'at': 3.0,
        },
      });
      channel.answer({
        'type': 'entry',
        'entry': {
          'id': 'e-4',
          'role': 'moneypenny',
          'text': 'Seen.',
          'at': 4.0,
        },
      });
      channel.answer({
        'type': 'entry',
        'entry': {'id': 'e-5', 'role': 'error', 'text': 'Later.', 'at': 5.0},
      });
      await tester.pumpAndSettle();
      expect(thumbnail(1), findsNothing);
    });
  });
}
