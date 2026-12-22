import 'dart:async';
import 'dart:convert';
import 'dart:typed_data';

// ignore: deprecated_member_use
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:outer_office/assistant/assistant_controller.dart';
import 'package:outer_office/assistant/assistant_panel.dart';
import 'package:outer_office/assistant/images.dart';

import 'assistant_test.dart' show FakeChannel;

import 'package:outer_office/forms/form_host.dart'
    show flutterMaterialLocalizations;

/// A 1x1 transparent PNG.
final Uint8List png = base64Decode(
  'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==',
);

/// Images the test pastes, and files it offers to pick. A [document] is any object that stands
/// for a browser window's document: a paste goes to the listeners of that one only.
class FakeImages implements ImageInput {
  final _pasted = <Object?, StreamController<OutgoingImage>>{};
  List<OutgoingImage> picked = const [];

  /// The documents a file dialog was asked in, in order.
  final picks = <Object?>[];

  StreamController<OutgoingImage> _in(Object? document) => _pasted.putIfAbsent(
    document,
    () => StreamController<OutgoingImage>.broadcast(),
  );

  void paste(Uint8List bytes, {Object? document}) =>
      _in(document).add(OutgoingImage.sniff(bytes)!);

  /// How many listeners [document] has.
  bool listening(Object? document) => _in(document).hasListener;

  @override
  bool get canPick => true;

  @override
  Future<List<OutgoingImage>> pick({Object? document}) async {
    picks.add(document);
    return picked;
  }

  @override
  Stream<OutgoingImage> pasted({Object? document}) => _in(document).stream;
}

/// The document the views of a test show, which a test changes to move a chat to another window.
class DocumentScope extends InheritedWidget {
  const DocumentScope(this.document, {required super.child, super.key});

  final Object? document;

  static Object? of(BuildContext context) =>
      context.dependOnInheritedWidgetOfExactType<DocumentScope>()?.document;

  @override
  bool updateShouldNotify(DocumentScope old) => old.document != document;
}

Future<(FakeChannel, FakeImages)> showPanel(
  WidgetTester tester, {
  ImageLoader? loader,
}) async {
  tester.view.physicalSize = const Size(800, 1600);
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.resetPhysicalSize);
  addTearDown(tester.view.resetDevicePixelRatio);
  final channel = FakeChannel();
  final images = FakeImages();
  final controller = AssistantController(
    token: 'user-token',
    connect: () => channel,
  );
  addTearDown(controller.dispose);
  await tester.pumpWidget(
    MaterialApp(
      localizationsDelegates: const [flutterMaterialLocalizations],
      home: Scaffold(
        body: AssistantPanel(
          controller: controller,
          imageInput: images,
          imageLoader: loader,
        ),
      ),
    ),
  );
  channel.answer({'type': 'ready', 'conversation': 'c-1', 'entries': []});
  await tester.pumpAndSettle();
  return (channel, images);
}

void main() {
  test('only the four formats are taken, by their bytes', () {
    expect(mediaTypeOf(png), 'image/png');
    expect(
      mediaTypeOf(Uint8List.fromList([0xFF, 0xD8, 0xFF, 0xE0])),
      'image/jpeg',
    );
    expect(mediaTypeOf(ascii.encode('GIF89a')), 'image/gif');
    expect(
      mediaTypeOf(ascii.encode('RIFF\x00\x00\x00\x00WEBPVP8 ')),
      'image/webp',
    );
    expect(
      mediaTypeOf(ascii.encode('<svg xmlns="http://www.w3.org/2000/svg"/>')),
      isNull,
    );
    expect(mediaTypeOf(ascii.encode('%PDF-1.7')), isNull);
  });

  testWidgets(
    'a pasted image shows as a thumbnail, enlarges and goes with the message',
    (tester) async {
      final (channel, images) = await showPanel(tester);
      images.paste(png);
      await tester.pumpAndSettle();
      expect(find.bySemanticsLabel('Image 1, enlarge'), findsOneWidget);

      await tester.tap(find.byKey(const ValueKey('composer-image-0')));
      await tester.pumpAndSettle();
      final viewer = find.byKey(const ValueKey('image-viewer'));
      expect(viewer, findsOneWidget);
      final zoom = tester.widget<InteractiveViewer>(viewer);
      expect(zoom.scaleEnabled && zoom.panEnabled && zoom.maxScale > 1, isTrue);
      expect(find.bySemanticsLabel('Image 1, enlarged'), findsOneWidget);
      await tester.tap(find.byTooltip('Close'));
      await tester.pumpAndSettle();
      expect(viewer, findsNothing);

      await tester.enterText(find.byType(TextField), 'What is wrong here?');
      await tester.tap(find.byTooltip('Send'));
      await tester.pumpAndSettle();
      final sent = channel.sent.last;
      expect(sent['type'], 'message');
      expect(sent['images'], [
        {'media_type': 'image/png', 'data': base64Encode(png)},
      ]);
      expect(
        find.bySemanticsLabel('Image 1, enlarge'),
        findsNothing,
        reason: 'sent',
      );
    },
  );

  testWidgets('a picked image can be removed before sending', (tester) async {
    final (channel, images) = await showPanel(tester);
    images.picked = [OutgoingImage.sniff(png)!];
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
      expect(find.byType(ImageThumbnail), findsOneWidget);
      await tester.tap(find.byType(ImageThumbnail));
      await tester.pumpAndSettle();
      expect(find.byKey(const ValueKey('image-viewer')), findsOneWidget);
    },
  );

  group('in a window of its own', () {
    const page = 'page';
    const window = 'window';

    Widget panelIn(
      Object? document,
      AssistantController controller,
      FakeImages images,
    ) => MaterialApp(
      localizationsDelegates: const [flutterMaterialLocalizations],
      home: DocumentScope(
        document,
        child: Scaffold(
          body: AssistantPanel(
            controller: controller,
            imageInput: images,
            documentOf: DocumentScope.of,
          ),
        ),
      ),
    );

    Future<(AssistantController, FakeImages)> show(
      WidgetTester tester,
      Object? document,
    ) async {
      tester.view.physicalSize = const Size(800, 1600);
      tester.view.devicePixelRatio = 1;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);
      final channel = FakeChannel();
      final images = FakeImages();
      final controller = AssistantController(
        token: 'user-token',
        connect: () => channel,
      );
      addTearDown(controller.dispose);
      await tester.pumpWidget(panelIn(document, controller, images));
      channel.answer({'type': 'ready', 'conversation': 'c-1', 'entries': []});
      await tester.pumpAndSettle();
      return (controller, images);
    }

    testWidgets('a paste in the view\'s own document arrives once', (
      tester,
    ) async {
      final (_, images) = await show(tester, window);
      expect(images.listening(window), isTrue);
      // The page's document is not the one this chat is in.
      expect(images.listening(page), isFalse);
      images.paste(png, document: window);
      await tester.pumpAndSettle();
      expect(find.byKey(const ValueKey('composer-image-0')), findsOneWidget);
      expect(find.byKey(const ValueKey('composer-image-1')), findsNothing);
    });

    testWidgets('a chat that moves to another view listens there only', (
      tester,
    ) async {
      final (controller, images) = await show(tester, page);
      expect(images.listening(page), isTrue);

      // The same state, now in the window.
      await tester.pumpWidget(panelIn(window, controller, images));
      await tester.pumpAndSettle();
      expect(images.listening(page), isFalse);
      expect(images.listening(window), isTrue);
      images.paste(png, document: page);
      images.paste(png, document: window);
      await tester.pumpAndSettle();
      expect(find.byKey(const ValueKey('composer-image-0')), findsOneWidget);
      expect(find.byKey(const ValueKey('composer-image-1')), findsNothing);

      // And back to the page: the window's listener is gone.
      await tester.pumpWidget(panelIn(page, controller, images));
      await tester.pumpAndSettle();
      expect(images.listening(window), isFalse);
      expect(images.listening(page), isTrue);
      images.paste(png, document: window);
      images.paste(png, document: page);
      await tester.pumpAndSettle();
      expect(find.byKey(const ValueKey('composer-image-1')), findsOneWidget);
      expect(find.byKey(const ValueKey('composer-image-2')), findsNothing);
    });

    testWidgets('a rebuild in the same view does not listen twice', (
      tester,
    ) async {
      final (controller, images) = await show(tester, window);
      await tester.pumpWidget(panelIn(window, controller, images));
      await tester.pumpAndSettle();
      images.paste(png, document: window);
      await tester.pumpAndSettle();
      expect(find.byKey(const ValueKey('composer-image-0')), findsOneWidget);
      expect(find.byKey(const ValueKey('composer-image-1')), findsNothing);
    });

    testWidgets('a closed window leaves no listener behind', (tester) async {
      final (_, images) = await show(tester, window);
      await tester.pumpWidget(const SizedBox());
      expect(images.listening(window), isFalse);
      expect(images.listening(page), isFalse);
    });

    testWidgets('the file dialog opens in the view the person is in', (
      tester,
    ) async {
      final (controller, images) = await show(tester, page);
      images.picked = [OutgoingImage.sniff(png)!];
      await tester.pumpWidget(panelIn(window, controller, images));
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(const Key('composer-plus')));
      await tester.pumpAndSettle();
      await tester.tap(find.text('Add an image'));
      await tester.pumpAndSettle();
      expect(images.picks, [window]);
      expect(find.byKey(const ValueKey('composer-image-0')), findsOneWidget);
    });
  });
}
