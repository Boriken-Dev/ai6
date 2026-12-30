# A player's picture in any window, and what surrounds a player

`package:caney/playback.dart` (also in `caney.dart`): [the picture](#playback), [what the system shows of what plays](#nowplaying) and
[a screen that stays on](#keepawake). Each is of use without the others.

## Playback

`package:caney/playback.dart` (also in `caney.dart`): where a player's picture shows, in whichever window. The app owns the player (its
address, sound, position, bars, captions); caney owns only where the picture is, and picks no player package.

```dart
sealed class PlayerPicture {}
final class ElementPicture extends PlayerPicture { const ElementPicture(Object element); }    // a web.HTMLMediaElement of the page's document
final class TexturePicture extends PlayerPicture { const TexturePicture(ValueListenable<TextureFrame?> frame); }
final class TextureFrame { const TextureFrame({required int id, required Size size, int quarterTurns = 0}); }   // == by all three
final class WidgetPicture extends PlayerPicture { const WidgetPicture(Widget widget, {required ValueListenable<Size?> size}); }

typedef PictureResume = Future<void> Function(PictureRestart restart);
final class PictureHost {                         // one per player, held as long as the player
  PictureHost(PlayerPicture picture, {PictureResume? resume});
  ValueListenable<PictureMove> get move;          // what showing it in another window does now
  void dispose();                                 // twice does nothing
}
class PictureSurface extends StatefulWidget {
  const PictureSurface({required PictureHost? host, BoxFit fit = BoxFit.contain, bool takesPointer = false, Widget? placeholder});
}
final class PictureRestart { const PictureRestart({required Duration at, required bool playing}); }   // == by both
enum PictureMove { continuous, restarts }
```

- **A texture shows in every surface at once,** in every view of the engine: a `Texture` in the `fit`, turned clockwise by `quarterTurns`
  (the fit keeps the turned aspect), what lies past the box cut. Null shows the placeholder. Nothing is kept by id: id, size and turns may
  change while it plays. `move` is always `continuous`.
- **A widget is in one place,** by the element's rule below: the newest surface of its host that is in the tree with its tickers on shows it.
  `WidgetPicture` is for a player that gives neither an element nor a texture, only a widget (on Android a platform view over a `SurfaceView`,
  for a television where a texture shows the decoder's buffer wrongly). It takes any widget. `move` is `continuous`, with the exceptions
  below. Tried in widget tests and in one app on Android; in no web or desktop app, and a platform view was not moved between two windows.
  - **It moves with its State:** the widget is under a `GlobalKey` of the host's, so its State, and the native view of a platform view in it,
    are the same after a move between two surfaces that are both in the tree (one that comes, one that hides or shows again, one moved with a
    `GlobalKey`), and to a surface built in place of the one that goes (a `Row` that becomes a `Column`). Where a surface moves in the build
    of a frame, the old place draws the widget for that frame and the new one from the next. Two orders of building make it anew all the
    same: when the newest surface is given another host, the older one keeps the State only if it is built after it; and a newer surface
    that lives for one frame costs the State.
  - **A surface that leaves the tree takes the widget with it,** unless the surface shown next is built in that same frame after it has gone:
    the next one to show it builds it anew. So it is for a lazy list's surface scrolled far out, a surface that goes with nothing in its
    place, and one whose successor is built before it has gone (the picture moved to an earlier child of a `Column`). So the player is held
    outside the widget, and the widget gives it its surface again each time its view is made.
  - **Before removing the surface that shows it,** turn that surface's tickers off (`TickerMode`) a frame before: another surface of the host
    that counts takes the widget with its State. Closing a full-screen route is such a removal: turn its surface's tickers off, then pop. The
    page's surface counts again only as the pop starts, so the pop needs a transition; one without builds the widget anew.
  - **Shown nowhere** (every surface's tickers off) the widget stays in the tree, in the surface that had it, not painted, not hit and without
    the focus or the keys: its State and view live, and what draws on a thread of its own draws on. Pausing the player is the app's.
  - **Fit:** the widget is laid out at the size the `fit` gives the aspect of `size`, centred and cut at the box; it is never scaled by a
    transform. `none` and `scaleDown` read `size` as logical pixels. A null or empty size: the widget fills the box, under the placeholder.
  - **Pointer and focus:** with `takesPointer` false the widget is a picture: it gets no pointer and takes no focus (Tab and a remote's arrows
    do not land on it). A gesture detector around the surface gets every tap on the picture, and those in the bars beside it only with
    `behavior: HitTestBehavior.opaque`, as with a texture. True, the widget gets the pointer and can have the focus.
  - **`dispose`** takes the widget out of the tree; every surface shows its placeholder.
  - **On Android make it with `initSurfaceAndroidView`** where the player draws on a `SurfaceView`: with `initAndroidView` one of two televisions
    showed nothing (an NVIDIA Shield, Android 11, Impeller over Vulkan), with nothing in the log and the view drawing on; the other two showed it there.
  - **On Android** (Waydroid, Android 13, a `SurfaceView` in a platform view) the native view was kept in each move above and under a dialog, a
    menu, a clip, a rotation and a trip to the background, with `initAndroidView` (a virtual display for a `SurfaceView`),
    `initSurfaceAndroidView` (hybrid composition) and `initExpensiveAndroidView`. Where the surface left the tree with none built in its
    place it was made anew, with no picture for 0.4 to 0.7 s. The view's Android surface is destroyed in the background and made again on return, but in a virtual display only
    on return: pause a player by the app's lifecycle, not by `surfaceDestroyed`. `tool/android_test/MEASURED.md`.
- **An element is in one place:** the newest `PictureSurface` of its host that is in the tree with its tickers on (a `KeptAlive` that hides
  one, a closed shell panel, turns them off) shows it; an older one shows its placeholder and has it again when the newer goes or hides. A
  surface moved with a `GlobalKey` (a shell panel out to a window) keeps its place in that order. The rebuild that follows a change made
  while another surface leaves the tree waits for the end of that frame.
- **With no surface the element waits in the page,** in a holder of the page's own document (`data-caney="picture-holder"`): 1 by 1 pixel at
  opacity 0, `aria-hidden`, `inert`, no pointer, not `display:none`. It plays on there, sound and captured stream alike. The host takes the
  element into the holder when it is made.
- **In the page's own document** the element itself is put in the surface's `<div>` (each surface's platform view is a `<div>` of its own;
  the element is never a platform view's own node), with `display:block`, `width` and `height` 100%, `object-fit` and `pointer-events` set
  inline over the app's own styles.
- **In another window,** by what the browser does to an element another document adopts, asked once per page: a silent WAV of 64 samples
  made in memory is loaded into an `<audio>` and adopted by an inert document; a browser that sets its `readyState` back to `HAVE_NOTHING`
  there reloads on a move (Chrome 159, Edge 159), one that keeps it does not (Firefox 162). Until it answers (a few milliseconds) the element
  waits in the holder. An app with a `PictureHost` over an element needs `media-src 'self' blob:` in its content security policy
  (`tool/web/AGENTS.md`): without it this test cannot run and caney assumes that a moved element restarts.
  - Where a move would reload and the element can be captured: it stays in the page and the window's surface shows `captureStream()` in a
    `<video>` of the window's own document, made once the `<div>` is there, `muted` always (the sound is heard once, from the element),
    `data-caney="picture-copy"`. One stream per host, made when a window first shows the element and stopped by `dispose`, not when the
    window closes; nothing of the app's player is stopped. Chrome 159 and Edge 159 give every stream ever captured from an element new live
    tracks at each new source, so a stream caney is done with has them stopped as they come. A captured stream gains tracks as the source changes and Chrome 159 keeps the old ones `live` beside them with
    no frames, so the copy shows the stream's newest video track, given again on `addtrack`, `removetrack` and `loadedmetadata`.
  - Where a move does not reload (Firefox), and where there is no `captureStream`: the element itself moves into the window's document and
    back. `move` stays `continuous`.
  - Where a move would reload and `captureStream()` throws (protected content, a cross-origin source without CORS): the element is moved and
    the browser loads it again from the start. `move` is `restarts` for it. Capability is asked again by calling `captureStream()` (and
    stopping what it gives) at `loadedmetadata`, `encrypted`, and an `emptied` that is not a reload of caney's own move. Before such a move
    caney notes `currentTime` and `!paused`; a move is taken to have reloaded the element when its `readyState` drops from `HAVE_METADATA`
    or more to `HAVE_NOTHING` in the move itself. At the next `loadedmetadata` or `error`, once a move, `resume` is called with them: the
    app seeks, plays, or sets a new address (one with a ticket may have run out). When the app gave the element another source before then
    (its `currentSrc` is another), the noted place is dropped and nothing is called. With no `resume`, caney seeks and plays (only when it was
    playing) once metadata has arrived, and does nothing on an error. An error `resume` throws goes to `FlutterError.reportError`.
- **A window that closes,** by the person or the app: the window's own `pagehide` takes the element back into the page's holder before
  its document goes (and the surface's going would too); a document that said `pagehide`, or whose window is closed, is never used again.
  In Firefox the element plays on through it.
- **Fit:** `object-fit` for `contain`, `cover`, `fill`, `none` and `scaleDown` (`scale-down`); `fitWidth` and `fitHeight` are `contain` or
  `cover`, whichever matches the width or the height for `videoWidth` and `videoHeight` and the surface's size, taken again at the
  element's `resize`; `contain` until the size is known.
- **Pointer:** with `takesPointer` false the `<div>` and the video have `pointer-events:none` and the platform view is transparent to Flutter's
  hit test: Flutter widgets drawn over the picture and a gesture detector around the surface get every tap. True gives the element the
  pointer (`pointer-events:auto`, an opaque platform view).
- **`dispose`** takes the element out of caney's nodes, back before the node it was before in its first parent when that is still in a
  document (else out of any document, where a browser pauses it), and gives it back the `style` attribute it had, or none. Every surface
  shows its placeholder. A null host shows the placeholder too.
- **Off the web** an `ElementPicture` shows the placeholder and `move` is `continuous`. No file a desktop build reaches imports
  `package:web` (`test/playback_test.dart`).
- **Captions** of a `<track>` are drawn over the element by the browser and are not in its frames: in headless Chrome 159 a showing cue's
  text was on the page's screenshot and in neither the element's frames drawn on a canvas nor the frames of a copy of its captured stream.
  They are the app's to draw over the surface, from the track's cues.
- **Autoplay.** A `play()` is the browser's to allow in the document the element is in: Firefox 162 refused one made from the page's click
  for an element moved to a window's document (a click in that window is allowed), and an element Chromium reloaded in a window may be
  refused a `play()` the window's document has no click for.
- **Cost.** From the first window that shows a copy until `dispose`, Chromium copies every frame into the captured stream. In headless Chrome 159 and Edge 159, for a film drawn
  at 60 frames a second, the copy in the window presented 49.5 to 53.5 frames a second and the element in the page 40.5 to 48 (counted with
  `requestVideoFrameCallback` over 2 s); headless presents frames at its own pace, so this says nothing of a screen's.
- What was measured, and where: `tool/browser_test/MEASURED_PLAYBACK.md`, "Playback".

## NowPlaying

What the system shows of what plays, and its keys: the browser's media session (`navigator.mediaSession`) or Android's (`MediaSession`).
There is one per page or app, and the last `show` wins. It needs no `PictureHost`.

```dart
abstract final class NowPlaying {
  static bool get available;                   // a browser with a media session, or Android
  static void show(PlayingInfo info, PlayingKeys keys);
  static void position({required Duration at, required Duration? length, double rate = 1, required bool playing});
  static void clear();                         // words, pictures, keys, state and position
}
final class PlayingInfo {
  const PlayingInfo({required String title, String artist = '', String collection = '', List<PlayingPicture> pictures = const []});
}
final class PlayingPicture {                   // at, bytes, type: null where the other form is
  const PlayingPicture.address(Uri at);
  const PlayingPicture.bytes(Uint8List bytes, {required String type});
}
final class PlayingKeys {
  const PlayingKeys({VoidCallback? play, VoidCallback? pause, VoidCallback? stop, VoidCallback? next, VoidCallback? previous,
    void Function(Duration by)? skip, Duration skipBack = const Duration(seconds: 10),
    Duration skipForward = const Duration(seconds: 10), void Function(Duration to)? seek});
}
```

- **On the desktops and iOS** every call does nothing.
- **Keys.** A null one has no handler: the system shows no button for it, and a `show` without it takes off the one there was. A browser may
  still pause and play a media element by itself where the app gives no `play` or `pause`. `skip` gets `-skipBack` or `skipForward`; the
  offset the browser asks for is not used. An action a browser does not know is left out. A live stream has no `seek`, no `skip` and a null
  length; `show` again while something plays replaces the keys.
- **Position.** Said when it changes by a jump, a pause or another rate, not every second: the browser counts on from it. A browser throws
  for values it does not take, so: a null length, or one not above zero, shows no position; `at` is kept within 0 and `length`; a `rate` of
  0 is told as paused (at rate 1), one that is no number as 1; a negative one is kept.
- **A new item needs a `position` call.** `show` tells no position: the last one said stays, so a live stream shown after a film would
  show the film's length until `position` is called (with a null length).
- **Pictures.** The browser fetches an address by itself, with the page's cookies and no bearer: an app signed in with a key or a short-lived
  ticket gives bytes. For bytes caney makes a `blob:` address, keeps it while the same list is shown again, and revokes it when another takes its
  place and at `clear` (a changed picture is another list). A picture whose address the browser refuses is left out, the others kept.
  An address may carry a ticket: caney puts it in no message and no `toString`.
- **On Android** the session is there from the first call to `clear`. A headset, the television's own panel and an assistant press its keys;
  `next` and `previous` may well be the channels. A media key pressed while the app is in front comes to it as a key of Flutter's first, and
  to the session only where nothing in the app took it; pressed while the app is behind, Android gives it to the session of the app that played
  a sound last, so an app that has played none gets none. Of the pictures the largest of `bytes` that this Android reads is shown,
  512 pixels at most and no SVG; one at an address is not: other apps can read what a session shows, a ticket in an address too. Say `position` before the keys are looked for:
  a session that never said it plays gets none. No notification is made, which a telephone needs to show its own player, and nothing plays on
  in the background by this. While something is shown and the app is in front, the volume keys change the session's volume, which is the music's,
  whatever `setVolumeControlStream` says. An app that gives its window a media controller of its own keeps it, and has the keys there. With a
  `next`, Android hears two quick presses of play/pause as `next`, and one press a moment later than it was made.
- **Nothing shown.** Where `show` was not called, or `clear` was, a `position` is kept for the next `show` and tells the system nothing.
- **With a `PictureHost`.** The session belongs to the window whose element plays. Where the element moves to a window of the app (Firefox,
  and a source Chrome or Edge cannot capture) the words, keys, state and position go to that window's session and come back with the element,
  the position counted on to the moment of the move. Where the element stays in the page and the window shows a copy (Chrome, Edge) they stay
  with the page. Of several hosts, the element that moved out last of those still out has the session. With nothing shown a move touches no
  session, so a page's own use of `navigator.mediaSession` is left alone.
- **Not tried:** a media key on a keyboard or a headset, and what a system shows (headless browsers have neither); Safari; Android and iOS
  browsers. `tool/browser_test/MEASURED_PLAYBACK.md`, "Now playing".
- **In a test** `TestNowPlaying` (`package:caney/testing.dart`) stands in from when it is made until `dispose`, one at a time: what was
  told to the system, and its keys for the test to press. A press of a key the app does not offer is a `StateError`.

```dart
final system = TestNowPlaying();                  // TestNowPlaying(available: false): a system with no session
addTearDown(system.dispose);
// ... the app plays ...
system.info?.title;  system.keys;  system.position;   // ({at, length, rate, playing}), as the app said it; null while nothing is shown
system.pause();                                   // play, pause, stop, next, previous, skipBack, skipForward
system.seek(const Duration(minutes: 1));
```

## KeepAwake

Keeps the screen on until released: for a film, and for whatever else a person looks at without touching it (a comic, a book); not for
sound alone.

```dart
final class KeepAwake {
  static bool get available;
  static KeepAwake hold({required String why});   // why: what a system that shows the reason says; empty: ArgumentError
  ValueListenable<bool> get active;               // whether the screen is kept on for this hold now
  void release();                                 // twice does nothing
}
```

- **`active` is what the system said:** false until it has answered, after a refusal (which throws nothing) and after `release`. Holds are
  counted: the screen may go off once every one is released. A hold released before the system answered holds nothing afterwards. Where a
  system lets a hold go without saying so, `active` stays true: see Windows and Linux below.
- **`why`** empty is an `ArgumentError` on every platform. One too long for a system is cut there, between characters, without a word:
  Windows takes 32766 UTF-16 code units, macOS 128.

| | `available` | what is asked |
| --- | --- | --- |
| Browser | `navigator.wakeLock`, on https or localhost | a `screen` wake lock of each window of the app that shows |
| Windows | true | a power request of the process for the display and the system, with `why` as its reason |
| macOS | true | an assertion `PreventUserIdleDisplaySleep` named `why` |
| Linux | with a session bus | `org.freedesktop.ScreenSaver.Inhibit`; **not tried**; `active` false where no service answers |
| Android | true | an empty view with `keepScreenOn` in the app's window |
| iOS | false | nothing |

- **In a browser** a document gets a lock only while it shows, and loses it when it hides: caney asks again when it shows. A pop-up in front
  of a hidden page holds by a lock of its own document, so the screen stays on. With no window of the app showing, `active` is false. `why`
  is not used. A refusal (a battery saver) is asked again when a window shows again or at the next `hold`.
- **On Windows** each hold is a power request of its own, which `powercfg /requests`, as administrator, is to list with its reason (**not
  tried**). Windows ends power requests when the person starts a sleep, and on battery with Modern Standby ends the system's 5 minutes
  after the sleep timeout; `active` hears of neither.
- **On Linux** a screen saver service that leaves the session bus, or is replaced, ends its holds: `active` is false until a new hold. One
  that answers `Inhibit` after 3 seconds is not waited for, and its cookie is given back. `active` does not hear of the bus itself going
  away.
- **On Android** it counts while the window shows, so `active` is false while the app is in the background and true again as it comes
  back; it needs no permission. A `FLAG_KEEP_SCREEN_ON` of the app or of another plug-in is apart from it: neither ends the other. `why` is not used.
- **Not tried:** that a screen stays on, but on Android (elsewhere the calls and the system's own answers were checked, not a screen timing out); Linux; Safari;
  a battery saver. `tool/browser_test/MEASURED_PLAYBACK.md`, "Keeping the screen on".
- **In a test** `TestKeepAwake` (`package:caney/testing.dart`) stands in from when it is made until `dispose`, one at a time.

```dart
final awake = TestKeepAwake();                    // TestKeepAwake(available: false): a system with no way
addTearDown(awake.dispose);
// ... the app holds ...
awake.held;                                       // the reason of each hold that is on, oldest first
awake.keeps = false;                              // the system lets go of all and takes none: active is false; true takes again
```

  A hold of `TestKeepAwake` is `active` at once. A browser and Android say false first and true once the system has taken it: to try that, set
  `keeps = false` before the app holds and `true` later.
