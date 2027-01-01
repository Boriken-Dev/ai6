# A picture that fills the window

`PictureFrame` (`package:caney/shell.dart`, also in `caney.dart`): one picture, edge to edge, with the app's controls and lists over it: a film, a live channel, a book, a photo. It is in the shell
because the picture is any widget; a film's is a `PictureSurface` ([../playback/AGENTS.md](../playback/AGENTS.md)).

```dart
class PictureFrame extends StatefulWidget {
  const PictureFrame({required PictureLayers layers, required Widget? picture, WidgetBuilder? ground,
      ValueListenable<bool>? mayHide, Duration hideAfter = const Duration(seconds: 4), bool hideWhileFocused = false, Widget? top, bottom,
      Map<String, PictureList> lists = const {}, FocusOnKeyEventCallback? onKey, Set<LogicalKeyboardKey>? opens,
      Widget? child, Rect Function(Size size)? tapArea, PictureStart? start, WebPointer webPointer = WebPointer.flutter});
}
class PictureLayers extends ChangeNotifier {       // the app keeps one, one frame at a time, and disposes it
  bool get controlsShown;                          // true at first
  void showControls();  void hideControls();       // shown: its time is counted anew; hideControls does nothing while held
  void holdControls([bool hold = true]);           // shows them, and no tap or time takes them off: words with a button
  String? get openList;
  void open(String id);  void close();             // one list at a time
  bool back();                                     // what Back does here; false where it had nothing to do
  ValueListenable<EdgeInsets> get covered;         // how far the controls, their fade and the open list reach in from each edge
}
class PictureList {
  const PictureList({required PictureEdge edge, required WidgetBuilder builder, bool Function()? onBack, bool walk = true,
      bool takesKeys = true, PictureSide side = PictureSide.overPicture, bool fillsNarrow = false, bool scrolls = true});
}
enum PictureEdge { start, end, top, bottom, all }
enum PictureStart { picture, controls }
enum PictureSide { overPicture, viewer }
enum WebPointer { flutter, frame, picture }
```

## The picture and the ground

- `picture` fills the frame. No layer builds, moves or resizes it: give it no padding for the controls, and put captions clear of them by `layers.covered`.
- `ground` is what stands where `picture` is null. Under a picture it is kept built, not drawn, out of reach of touch, keys and a screen reader, and has its focus again as the picture goes.
- **Where there is no picture, the controls the app gives are always shown.** No time, tap or `hideControls()` takes them off, and Back leaves them; an app that wants none over its ground gives
  null. `controlsShown`, `showControls()` and `hideControls()` are about the controls over a picture: a picture that comes has them as `controlsShown` says.
- **What `picture` holds is no stop of the walk**, by arrows or Tab, a platform view's own node neither. Given the focus (a click into the view, `requestFocus`) it has it and its keys. A button
  in `picture` is for a finger or a mouse alone: one that a keyboard or a remote is to reach goes in `child` or a bar.
- `child` is the app's own over the picture and under the controls (a banner, captions). A press goes through it to the picture, which hears it too; its buttons take their own.

## The controls

`top` and `bottom` come and go together, at once with reduced motion. Each lies on a ground of the theme's `raised` that reaches the window's edges, keeps clear of the safe area and of a
keyboard on the screen, and scrolls where there is no room for it: `top` has half the height at most, `bottom` what that leaves.

**Over a picture a dark ground lets it through.** Where the bar's theme is dark (an `AppLook`'s dark side, or a dark theme), the ground is `raised` at 0.89 and fades to nothing over 48 more
pixels beyond the bar's inner edge. The fade takes no press, is no part of the bar's size, and is counted in `covered`, where there is one. 0.89 is the least at which `onSurface`, `muted` and `accent` of every one of
`BasicLooks` read at 4.5:1 over white; `checkLook` checks a look of the app's own, and an accent from an `AppBrand` is moved until it reads there. The ground is solid over `ground`, with a theme that has no dark side, in high contrast (the system's or the
look's), and under a list always.

- After `hideAfter` they go by themselves, and the time is counted anew at each key, tap, move of the mouse and change of the focus. They stay:
  - while `mayHide` is false (give the player's "playing"); as it turns false they come back;
  - while held, while a list is open, under a dialog or a menu, and while a screen reader is on, which also brings them back. A menu is caney's anywhere over the frame, or Flutter's own
    (`MenuAnchor`, `DropdownMenu`) in the controls or a list, with the focus in it or not; one of Flutter's own on `picture` or `child` is not seen;
  - while a mouse is over them or a finger down on them;
  - while the focus of a keyboard or a remote is in them, unless `hideWhileFocused` is true. A focused text field always keeps them shown.
- When the controls time out with focus in them, focus goes to the picture. The next key of `opens` shows the controls and gives focus to the one with `autofocus`, else to the one used last.
- A tap on the picture shows or hides them, a move of the mouse shows them. A tap, drag or double tap that the picture has a use for (its own button, a page turned at its edge) is the picture's
  and does nothing here. `tapArea` gives the part of the frame whose tap counts.
- A tap or `hideControls()` takes them off at any time, unless held.
- For a screen reader the picture is a button, "Show the controls" (`ShellWords.showControls`), while they are away.

## Keys and the focus

- `start` is where the focus begins each time a picture appears: `controls` (shown) where arrows steer (`ShellReach.steering`), else `picture`. Controls shown by the start or a key give the focus
  to the one with `autofocus`, else to the one used last, else to the first at the bottom, else at the top.
  With a remote the controls then stay until Back, unless `hideWhileFocused` lets them time out. **A picture that is to begin bare** takes `start: PictureStart.picture` and `layers.hideControls()` before the frame
  is built.
- While the picture has the focus, the keys of `opens` show the controls and put the focus in them: OK (Enter, the remote's, a pad's A) and the four arrows where `opens` is null, none for `{}`.
  The rest of that press is nobody's: a held OK presses nothing.
- `onKey` is asked before that, and hears the other keys wherever the focus is in the frame. A focused control or a list that walks has the arrows, OK, Space and Tab before it.
- As everywhere in caney, under `Steering.arrows` the focus is marked from the start and the first arrow or OK acts; after a touch, and under `Steering.automatic` before it has turned, the first
  arrow or OK on a control only marks it ([ARROWS.md](ARROWS.md)).
- **A text field** that has the focus keeps the keys that type and edit (letters, digits, Space, Backspace, Delete, Home, End), and Left and Right while it has any text: neither `onKey` nor the
  frame hears them. Up, Down, OK and the other keys go on as above. While it composes text (an input method) it keeps every key, Escape too.
- **The focus does not leave the frame for nowhere.** Where what had it goes (a control the app removes or disables, a tab that is hidden and comes back), it goes to the open list, else with a
  remote to the controls, else to the picture. A `start` that a dialog over the frame or a hidden tab kept from happening is made as the frame is in front again.

## Lists

`layers.open(id)` shows `lists[id]`. It has the focus (at its `autofocus`, scrolled into sight, else its first stop), which does not leave it; closed, the focus is where it was. A tap outside closes it, the rest is
out of a screen reader's reach, and it is built again whenever the frame is, so a list whose rows change is drawn anew. An `id` not in `lists` yet is kept until it is; one that leaves `lists` while
open closes.

- **Where.** `start` and `end`: 360 wide, the whole height, mirrored right to left; with `fillsNarrow` the whole width below `ShellBreakpoints.compact` (900). `top` and `bottom`: the whole width,
  as high as what they hold up to seven tenths. `all`: the whole window. Below `ShellBreakpoints.phone` (600) every one but `all` comes from the bottom and is closed by a drag down too.
- Its ground is the theme's `raised` and reaches the edges it comes from; what it holds keeps clear of the safe area, and finds none left in its `MediaQuery`.
- `scrolls`: the frame scrolls what `builder` gives. False for a body that scrolls itself (a `ListView`, a grid), which then has the height that there is.
- `onBack`: asked first by Back; true where the list took a step of its own.
- `walk: false`: the list's arrows and OK are its own, from the first press under `Steering.automatic` too. No arrow is moved by the walk, and what the list leaves goes to `onKey`.
- `takesKeys: false`: a panel that stands while the keys go on to the app. No focus, by Tab and arrows neither (a mouse or a finger still presses its buttons), a tap outside goes to the
  picture, and it goes by Back or `close()`.
- A long list on a phone closes by the handle at its top: a pull on a row scrolls it. A list that is `all` has no outside to tap: where there is no Back (by touch, in a browser) give it a close
  button of its own.
- `side`: `overPicture` is drawn in the look's dark side over a picture and the viewer's own over the ground, as the controls are; `viewer` in the viewer's own always. A theme that is not an
  `AppLook`'s has no other side, and is drawn as it is ([LookSideOf](../appearance/AGENTS.md)).

## Back

The system's Back, a remote's key and Escape do one thing each press: the open list (its `onBack` first); else the controls, if shown and not held, where arrows steer, or under
`Steering.automatic` not yet turned once a key of `opens` put the focus in them; else the app's or the route's turn, as anywhere. With a pointer or touch the controls are not taken off first. A dialog or a menu over the frame closes before any of it, and so does a menu of Flutter's own in the
controls or a list, where arrows steer or a list is open; else the system's Back passes such a menu by, as Flutter's does anywhere, and `layers.back()` closes it.

- **A `BackHandler` or a `ListDetail` in the frame** (in `child`, a bar or a list) goes before all of this while it has somewhere to go back to.
- **Android's Back key** (`goBack`, given to an app only where predictive back is off) is followed by the system's Back, and that is the one the frame takes. Where the frame has a use for it nothing
  above the frame is given the key, and where it has none the key goes on. `onKey` is not asked for it. A handler of the app's that takes this key takes its release too, or Android runs its own
  Back as well; `ShortcutTable`'s do.
- Of two frames on one route each Back serves one, in no order to count on: a list of one may wait while Back takes the controls of the other.
- A route's `PopScope` hears the Back that the frame leaves. In an app not started by `WindowsHost.run`, it is also told of one the frame takes (`didPop` false), as for caney's menus.
- **An arrow in a title bar leaves by itself and does not ask the frame**: call `Navigator.pop`. `maybePop` is a Back, and would close the list or hide the controls first.
- In a browser's full screen Escape is the browser's. The browser's own Back follows its history: Flutter can deliver it as a route pop with single-entry history, or read the new address with a router.

## A platform view in a browser

A platform view may keep taps and moves from Flutter. `webPointer` says which kind the picture is; elsewhere it changes nothing.

- `flutter` (the default): the picture hands them on, as Flutter's widgets do and a `PictureSurface` does.
- `frame`: a platform view that would keep them and has no use for them (an `HtmlElementView` or an `<iframe>` that only shows). The frame lays an element of its own over it, which takes them.
  Nothing under that element is pressed, the picture's own Flutter widgets neither.
- `picture`: a platform view with a use of its own (a document viewer). It keeps the pointer, so nothing could bring the controls back: they do not go by themselves. Buttons in the controls and
  lists are pressed; those of `child` over the view need something under them of the app's own.

A press in the controls reaches `onPressed` in the same event, as a browser needs for full screen or a window.

## A live channel on a television, with a guide

```dart
final layers = PictureLayers()..hideControls();        // a channel comes up bare

PictureFrame(
  layers: layers,
  picture: PictureSurface(host: player.picture),
  mayHide: player.playing,
  hideWhileFocused: true,
  start: PictureStart.picture,
  opens: const {LogicalKeyboardKey.select, LogicalKeyboardKey.enter, LogicalKeyboardKey.gameButtonA},   // OK alone
  onKey: (node, event) {
    if (event is! KeyDownEvent) return KeyEventResult.ignored;
    switch (event.logicalKey) {
      case LogicalKeyboardKey.arrowUp || LogicalKeyboardKey.channelUp: channels.next();
      case LogicalKeyboardKey.arrowDown || LogicalKeyboardKey.channelDown: channels.previous();
      case LogicalKeyboardKey.arrowLeft: layers.open('channels');
      case LogicalKeyboardKey.guide: layers.open('guide');
      default: return KeyEventResult.ignored;
    }
    return KeyEventResult.handled;
  },
  bottom: NowAndNext(onGuide: () => layers.open('guide')),
  lists: {
    'channels': PictureList(edge: PictureEdge.start, builder: (context) => ChannelRows(onChoose: (channel) {
      channels.play(channel);
      layers.close();
    })),
    'guide': PictureList(edge: PictureEdge.all, scrolls: false, onBack: guide.back, builder: (context) => Guide(guide)),
  },
)
```

## A book, with pages turned by taps at its edges

```dart
PictureFrame(
  layers: layers,
  // The detectors at the edges are the picture's own, and win over the frame's tap.
  picture: BookPage(page: book.page, onStartEdge: book.previous, onEndEdge: book.next),
  start: PictureStart.picture,
  onKey: (node, event) {                                 // the arrows turn pages; Enter still shows the controls
    if (event is! KeyDownEvent) return KeyEventResult.ignored;
    switch (event.logicalKey) {
      case LogicalKeyboardKey.arrowRight || LogicalKeyboardKey.pageDown: book.next();
      case LogicalKeyboardKey.arrowLeft || LogicalKeyboardKey.pageUp: book.previous();
      default: return KeyEventResult.ignored;
    }
    return KeyEventResult.handled;
  },
  top: BookTitle(book, onLeave: () => Navigator.pop(context)),
  bottom: PageSlider(book, onContents: () => layers.open('contents')),
  lists: {'contents': PictureList(edge: PictureEdge.start, fillsNarrow: true, side: PictureSide.viewer, builder: (context) => Contents(book))},
)
```

A document viewer that is a platform view adds `webPointer: WebPointer.picture`.
