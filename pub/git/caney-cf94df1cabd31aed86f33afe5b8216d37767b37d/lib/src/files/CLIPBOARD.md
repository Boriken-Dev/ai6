# The clipboard of every kind

`package:caney/window_files.dart` (also in `caney.dart`). For an app that watches the clipboard, copies more than text, or links two clipboards. A Paste button that wants the files or the text alone is
served by `clipboardFiles`, `clipboardText` and `copyText` ([AGENTS.md](AGENTS.md)); a password or a key is copied by `copySecret`, which clears it again ([SECRETS.md](SECRETS.md)).

```dart
enum ClipKind { text, html, picture, files }

ClipboardWatch get clipboardWatch;                       // a ValueListenable<ClipboardNews?>
abstract interface class ClipboardWatch implements ValueListenable<ClipboardNews?> {
  bool get available;                                    // whether this system tells an app of changes
  ClipboardNews? get value;                              // what somebody else put there last; null for nobody, and for the app's own
}
ClipboardNews({Set<ClipKind>? kinds, bool? isPrivate});  // each null where the system does not tell

Future<ClipboardAnswer> readClipboard(BuildContext context, {Set<ClipKind> kinds = <all four>, int maxBytes = 64 * 1024 * 1024,
    bool alsoPrivate = false, Duration? timeout});       // null: 5 seconds, and 30 in a browser; never throws
sealed class ClipboardAnswer
  ClipboardRead(ClipboardContents contents, {Set<ClipKind> tooLarge = const {}})     // contents may hold none of the kinds
  ClipboardIsPrivate()                                   // private contents, not read
  ClipboardRefused()                                     // held by another program; in a browser no leave, no click, no such call
  ClipboardUnanswered()                                  // nothing within timeout
ClipboardContents({String? text, String? html, Uint8List? picture /* PNG */, List<WindowFile> files = const [], bool? isPrivate});   .kinds

Future<ClipboardWriteAnswer> writeClipboard(BuildContext context, ClipboardOffer offer, {bool fetchNow = false});  // throws ArgumentError for an empty offer
ClipboardOffer({ClipValue<String>? text, ClipValue<String>? html, ClipValue<Uint8List>? picture /* PNG */, ClipValue<List<String>>? files /* paths */,
    bool isPrivate = false});                            .kinds  .later  [kind]
ClipValue(value)   ClipValue.later(Future<T?> Function() fetch)       // there already, or fetched when somebody pastes
sealed class ClipboardWriteAnswer
  ClipboardWritten({Set<ClipKind> fetchedNow = const {}})
  ClipboardWriteRefused()                                // not taken now, or something else was copied meanwhile
  ClipboardWriteUnavailable({Set<ClipKind> kinds, Set<ClipKind> later})   // this system never takes `kinds`, and takes `later` only when they are there already
```

```dart
clipboardWatch.addListener(() {
  final news = clipboardWatch.value;
  if (news != null && news.isPrivate != true) offerToTheOtherSide(news.kinds);
});

onPressed: () => writeClipboard(context, ClipboardOffer(
  text: ClipValue('a drawing'),
  picture: ClipValue.later(() => drawing.toPng()),       // only when somebody pastes a picture
));
```

## Rules

- **Nothing is watched until `clipboardWatch` has a listener**, nor after the last has gone. A change is told without its contents being read. Each change by others is told, also when `value`
  says the same as before; one of the app's own is told only when it takes the place of others' contents.
- **The app's own writes are told as nobody's** (`value` is null), whichever window wrote them, so two clipboards linked by an app do not echo each other. On Windows and Linux text the person copies in a field
  of the app is the app's own too. macOS and browsers name no owner: there `writeClipboard` and (macOS) `copyText` are known for the app's own, a field's copy is told as somebody else's.
- **Private contents** are those a password manager marks as not to be watched or kept. They are told as `isPrivate` and `readClipboard` answers `ClipboardIsPrivate`; `alsoPrivate: true` is for a
  person who asked for this very paste. An app that forwards or keeps a clipboard leaves them alone. A browser says nothing of it (`isPrivate` null).
- **Contents come from any program and nothing of them is checked.** HTML is what the program wrote, scripts and all. A picture is at most `maxBytes`, which bounds its bytes and not its pixels: decode it to the size it is
  drawn in. Text is given as the program wrote it: from Windows its lines end with CR-LF, and `writeClipboard` writes them so there. Linux and browsers give the contents' size only once they are in memory; Windows is asked for it first.
- **`ClipValue.later` is for what is large or slow.** `fetch` runs at the first paste, once, on the app's isolate; the program that pastes waits, on Windows with its window frozen. After 10 seconds, for all that one paste
  asks for, or when `fetch`
  throws (reported to `FlutterError.reportError`) or gives null, the paste gets nothing. Give text at once and the picture later.
- **The last copy stays.** When something else is copied, by the app or another program, while an offer is fetched or its picture made ready, the offer is refused; the app's own copies that began before it do not count. A browser tells
  nothing of another program's copy: there only a later one of the app's, in any of its windows, has the offer refused. After `ClipboardWriteRefused` what was on the
  clipboard is as it was, except on Windows and macOS when the system emptied it and then took nothing (no memory left). A kind for later that gives nothing is left out and the others are written.
- **A read is of one copy.** When the clipboard changes between two kinds of one read it is read again, and refused after the third time (Linux, macOS; Windows holds it still, a browser gives it whole).
- **Contents for later need the app.** They go when it ends, and a paste that waits then gets nothing. On Windows what was not for later stays; on Linux everything the app offers goes with it, as every program's does. An app that
  is closing and wants its copy to stay writes it again with values.
- **Contents for later are always marked private**: a program that keeps every clipboard would fetch them at once.
- **The app's own paste of its contents for later**: `readClipboard` waits for them. A text field, `FilePasteArea`, `clipboardText` and `clipboardFiles` get nothing of a kind that was not fetched yet.
- **Where there is no fetching at the paste** (macOS, browsers) an offer with something for later writes nothing and is answered with `ClipboardWriteUnavailable(later: ...)`. With `fetchNow: true` it is fetched at once, before
  the clipboard changes, and `ClipboardWritten.fetchedNow` says which.
- Call both from the click or key, awaiting nothing before them (AGENTS.md).

## By system

| | Windows | macOS | Linux, X11 | Linux, Wayland | Chrome, Edge | Firefox | Safari |
| --- | --- | --- | --- | --- | --- | --- | --- |
| A change is told | as it happens | the count is asked twice a second, and told 0.1 s later | as it happens | while a window of the app is in use, and as one is used again | yes, with the page in use | no | no |
| ... with its kinds | yes | yes | yes | yes | yes | - | - |
| ... and private | yes | yes | yes | yes | no | - | - |
| Read text, HTML, a picture | yes | yes | yes | with a window in use | a click, and the person's leave | a click; the browser asks for what another site copied | as Firefox |
| Read files | yes | yes | yes | yes | no | no | no |
| Write | yes | yes | yes | with a window in use | a click | a click | a click |
| Write files | yes | yes | yes | yes | no | no | no |
| Fetch at the paste | yes | no | yes | yes | no | no | no |
| Run | over stand-ins; the clipboard's thread for real, the clipboard not | for real | for real | for real | Chromium for real; Edge not | for real | not |

A phone has none of it: not watched, reads refused, writes unavailable.

- **Windows.** A thread of its own owns what the app copies, so a paste in another program does not wait for the app's isolate longer than the 10 seconds; it runs while the clipboard is watched or holds the app's contents. Private:
  `ExcludeClipboardContentFromMonitorProcessing`, `Clipboard Viewer Ignore`, or `CanIncludeInClipboardHistory` / `CanUploadToCloudClipboard` with 0; written as the first, and the last two with 0. A bitmap (`CF_DIBV5`, `CF_DIB`) is given
  as a PNG up to 64 million pixels; a picture is written as `PNG` and as `CF_DIBV5`. A hot restart leaves the clipboard's window behind for some seconds.
  While the screen is locked the system refuses the clipboard to every program: a read is `ClipboardRefused`, a write `ClipboardWriteRefused`, and both work again at the unlock. caney does not try them again by itself, but for the clearing of a secret.
  While the app hangs a paste waits its 10 seconds once; the next ones get nothing at once until the app goes on. A read is refused when the program that copied does not answer within half a second. One that answers and is then slow to give
  what it promised holds the read, and the end of the app with it (30 seconds for one text; caney sets no limit of its own, and several kinds may add up): `timeout` ends the wait alone, and a window that is closed goes at once while the process stays. When another program fetches such contents while the app writes, that counts as a copy and the write is refused.
- **macOS.** Private: `org.nspasteboard.ConcealedType` and `TransientType`; written as the first. AppKit wants contents for later before its call returns, on the thread Dart would fetch them on, so there are none. A read happens in the system's call, on the app's
  isolate, and takes 0.1 s more for a copy that has just come, whose mark may follow it. A mark that comes later than that is not told, and copies less than 0.1 s apart are told once they pause. While another program gives what it promised the app waits, and `timeout` does not end that. A newer macOS may ask the
  person before an app reads the pasteboard.
- **Linux.** Private: the target `x-kde-passwordManagerHint`. On Wayland the compositor gives and takes the clipboard only for the program in use: `readClipboard` and `writeClipboard` are refused otherwise,
  at once. While the keyboard goes from one window of the app to another they wait for it, half a second at most; a write is refused too when the app stood still and finds the keyboard only later. A write that waited gives way to what the app copied meanwhile, by caney or in a text field
  (the same text copied again in a field is not noticed), and what another program copied meanwhile is written over. Pastes with something to fetch are answered one after the other there.
  A GTK program keeps on Wayland the empty answer it got until the clipboard changes; on X11 it waits up to 30 seconds of its own for an app that ended.
- **Browsers.** A browser may ask the person before a read: Firefox with a "Paste" of its own for what another site copied, Chromium for a leave that holds for the whole site. A question that is closed is a refusal at once, and the next press asks again. One left
  alone ends the read after 30 seconds (`timeout`; `clipboardFiles` is empty then), and a press on it after that pastes nothing. `clipboardchange` is Chromium's alone. The app's own change is known by its time: from when the contents are there until half a second after the write. The clipboard is there only on https and localhost. HTML comes as the browser cleaned it.

## Tests

Under `flutter test` an app has no clipboard: not watched, reads refused, writes unavailable, so a test never touches that of whoever runs it. `TestDesktopFiles` (`package:caney/testing.dart`) puts one in place:

```dart
final files = TestDesktopFiles();
addTearDown(files.dispose);
files.copy(text: 'theirs', html: '<b>theirs</b>', isPrivate: false);   // another program copies: told, and read
await writeClipboard(context, offer);                                   // of the app
files.written!.picture!.fetch!();                                       // another program pastes a picture for later
files.clipboardHeld = true;                                             // reads and writes are refused
```

`TestDesktopFiles(clipboardLike: TestClipboard.macOS)` gives macOS' answers (nothing for later), `TestClipboard.browser` a browser's (no files either, and no word of private marks).
