# Pictures from anywhere

`package:caney/pictures.dart` (also in `caney.dart`). `AppPicture`: a picture from an address, from bytes or from any `ImageProvider`, refused when
too large to decode and decoded no larger than it is drawn. And for what a person adds to a message: "Before a picture is sent".

```dart
const AppPicture.address(String? address, {Map<String, String>? headers, bool Function(Uri address)? allowsAlso,
    PictureFetcher? fetch, PictureWebMode webMode = PictureWebMode.decodeOnly, ...});
const AppPicture.bytes(Uint8List? bytes, {...});
const AppPicture.provider(ImageProvider? image, {...});
// All three: double? width, height; BoxFit fit = BoxFit.contain; AlignmentGeometry alignment = AlignmentDirectional.center;
//   bool matchTextDirection = false; FilterQuality filterQuality = FilterQuality.medium; PictureLimits limits = const PictureLimits();
//   bool animate = true; Decoration? plate; EdgeInsetsGeometry platePadding = EdgeInsets.zero; String? label; Widget? empty, loading; Widget Function(BuildContext, PictureFailure)? failed;
//   double preloadMargin = 250;

typedef PictureFetcher = Future<Uint8List> Function(Uri address, Map<String, String> headers, Future<void> unwanted);
enum PictureWebMode { decodeOnly, elementFallback }

class PictureLimits { const PictureLimits({int maxWidth = 8192, maxHeight = 8192, maxPixels = 50000000,
    maxFrames = 2000, maxBytes = 20 * 1024 * 1024, Duration maxFetchTime = const Duration(minutes: 2),
    bool allowUnreadSizes = false}); }   // equal by value
enum PictureFailureKind { refusedAddress, tooLarge, loadFailed, unreadable }
class PictureFailure {
  final PictureFailureKind kind;
  final int? width, height, frames, bytes, statusCode;
  final bool corsBlocked;
  String message(BuildContext context);   // one sentence, through ShellWords
}
```

## The box

- The picture's size is its box, never the picture's own: `width` and `height`, else all the constraints give. A side with neither takes the
  other's (a square), and with neither side 48. So nothing moves when it loads. For a picture's own shape, give it an `AspectRatio`.
- It answers intrinsic sizes by the same rule, so it can stand in a dialog.

## Decoding

- The box in screen pixels, rounded up to a step (32, 48, 64, 96, ... 8192: each power of two and one and a half of it), is what is decoded
  for. Its own shape is kept and it is never scaled up. `cover` and `fill` decode enough for both sides; `none` decodes all of it.
- A box that grows past its step decodes again, the old frame staying until the new one is there. It shrinks its decode only at half. An address
  is not fetched again for it: the widget keeps the bytes while it is there. One that found the picture in the image cache has none, and
  fetches once. The smaller decodes stay in the image cache until it lets them go.
- **32 million pixels are decoded at once**, the rest wait their turn; a picture of more decodes alone. Off the web a JPEG of one
  sequential scan counts at the size it is decoded to; a progressive one and every other picture count whole.
- Where opening a picture decodes it (a browser; Android, an AVIF or HEIF), the opening waits its turn. Another provider's AVIF or HEIF
  on Android is not known to be one, and is opened outside the turns.
- A screen of less than one pixel a point (a browser zoomed out) is taken as one.
- A picture the person zooms into is decoded for its box: give the box its largest size, or `fit: BoxFit.none`.
- Decoded pictures are in Flutter's `ImageCache`. Two widgets that ask the same share one: the same bytes list, or the same address, headers,
  `fetch` function and box step.

## What is refused

- `limits` are checked on the header (PNG and APNG, JPEG, GIF, WebP, BMP, AVIF and HEIF) before the engine sees the bytes, then on what the
  engine says before it decodes, then on its count of frames. So a header that says less than the truth is found by the second check, and
  one that says more costs only the refusal.
- `maxPixels` is width x height of one frame; frames are decoded one at a time and have a limit of their own.
- An AVIF or HEIF is read by its largest `ispe` or track.
- A header that cannot be read is `unreadable`: one that is cut, or has more parts (65,536) than are walked.
- So is any other format (ICO among them), and an AVIF or HEIF that says no size, unless `allowUnreadSizes`.
- **A provider's bytes** get the header check where this part can read them: `MemoryImage`, `FileImage`, an asset's and `NetworkImage`.
  **A `NetworkImage`'s address is fetched by this part**, with its headers and the limits and rules of "Fetching"; its
  `webHtmlElementStrategy` is not read (give `AppPicture.address` with `webMode`).
- **Any other provider is not checked by header**, a `ResizeImage` among them: only by what the engine says, which in a browser is after
  its first frame is decoded. Give `AppPicture` the provider inside a `ResizeImage`: it sizes the decode itself.
- A provider whose key fails is `loadFailed`, and nothing it said reaches the app's errors. Flutter's own `ResizeImage` does not hand on
  the failure of the key inside it: that one is uncaught.
- **The second check comes after a decode** in a browser, and for AVIF and HEIF on Android. There the header is the only check before one:
  `allowUnreadSizes` gives that up, and so does a file whose `ispe` says less than what it holds.
- `maxBytes` is checked as the bytes arrive, on a `data:` address by its length, and on the app's own bytes too.

## Addresses

- Taken: `http` and `https` with a host and no user name, `data:image/*` but SVG, in a browser a path of the app's own server, and what
  `allowsAlso` says yes to. Refused: everything else, and any address with a space, a control, a backslash or a hidden character.
  `javascript:` and `vbscript:` are refused whatever `allowsAlso` says.
- A `data:` address holds 2 MiB at most, or `maxBytes` if that is less, told by its length before anything reads it. The rules above are for
  what stands before its comma. It is decoded on the UI thread.
- `allowsAlso` needs `fetch` for a scheme of the app's own. An asset is `AppPicture.provider(AssetImage(...))`.
- **Headers** go to the address's own scheme, host and port only: off the web a redirect elsewhere (from `https` to `http` too) is followed
  without them. In a browser the browser follows redirects by its own rules.
- Off the web there are 5 redirects at most, and one to an address with a user name is refused. **A redirect may lead anywhere else**, to a
  private address or one of this computer: where that matters, the app's own server must fetch the picture and refuse it there. In a
  browser the browser follows redirects.
- Of an address only the origin is in any `toString`, failure or log: no path, query or header. Give the app's `failed` widget care: the
  address is the app's to keep out of it.
- `AppPicture.provider` has no rule of addresses: the app vouches for its provider. One that makes images without the engine's decode
  callback is held to neither the limits nor the box.

## Fetching

- Nothing is fetched until the box is shown and within `preloadMargin` of the screen and of each scrolled view around it. Hidden by `KeptAlive`,
  `Visibility`, `IndexedStack`, `Offstage`, `TickerMode` off or an opacity of 0 is not shown.
- Widgets of one address (with the same headers, `fetch`, `maxBytes` and `maxFetchTime`) that are there together make **one request**,
  whatever their sizes.
- **A request ends as soon as no widget wants it**: one gone, or showing another source.
- It fails when the server is silent for 30 seconds, and when it has taken `maxFetchTime` in all. Off the web and on it.
- **6 at once for one server and 12 in all.** The rest wait: those on the screen go first, then those near it. One nobody wants is dropped.
- A request that has had nothing from its server for 4 seconds is none of the 12 until something comes: silent servers do not hold up the
  others, and then more than 12 are open. It stays one of its server's 6.
- The app's `fetch` has the same limits and is told by `unwanted`; it is heard only when it answers. One nobody wants gives up its place at
  once, so a `fetch` that goes on anyway is not counted. Its bytes are counted when it is done, not as they arrive.

## States

- A failure stands until the source changes: the address, the bytes (by identity), the provider, `limits`, `animate`, `webMode`, or, while
  nothing is drawn, the headers. A rebuild tries nothing again. **To try again, give the widget a new `key`.** New headers with a picture
  drawn keep it, and go with the next request.
- `empty` for no source, `loading` until the first frame, `failed` for a refusal or a failure. Without them: the look's `surface`, and a
  broken-picture mark in `muted`.
- `plate` is drawn behind the picture, over the whole box, once the picture is there: none while it loads or where it fails, so a list of logos shows no
  empty plates. `platePadding` is what it keeps around the picture, inside the box. The look's own colour for it is `LookTokens.plate`
  (null: this look needs none).
- An animation stands still while it is off the screen and while `TickerMode` is off. It keeps its first frame with `animate: false` or where
  the system turns animations off.
- A frame that cannot be decoded, after one that could, leaves the last good one drawn.

## Screen reader, remote, right to left

- `label` is read out as an image; null or empty leaves the picture out as decoration. A failed picture with a label says the label and why. The
  app's own `empty`, `loading` and `failed` widgets keep what they say and do, after the label.
- It takes no focus and no pointer: a button around it is the app's.
- `alignment` is directional. `matchTextDirection` mirrors a picture drawn for left to right.

## In a browser

- A picture is fetched by the page and decoded by the engine, so **another server's picture needs that server's leave** (CORS). Without it
  `PictureWebMode.decodeOnly` fails with `corsBlocked`, which a server that cannot be reached gives too.
- `elementFallback` shows it then in an `<img>` element, where there are no headers and no `fetch`. The browser fetches it a second time. Its
  size is checked once the browser has it; its frames and bytes are not, and it is none of the fetches counted above.
- The element's request names no page (`referrerpolicy="no-referrer"`). **It carries the cookies the browser has for that server**: for one
  of the page's own site as any request of the page's would, for another site those set `SameSite=None; Secure`, unless the browser blocks
  third-party cookies. caney's own request carries cookies only to the page's own origin.
- The element shows in the page and in a window `AppWindows` opens, takes no tap from what is around it, and so does the element of Flutter's
  own `WebHtmlElementStrategy.fallback` show in both (`tool/browser_test/MEASURED_PICTURES.md`; Safari not measured).
- A content security policy must name other servers in `connect-src` (to read a picture) and in `img-src` (for the element): caney's own names
  neither (`tool/web/AGENTS.md`).

## Before a picture is sent

```dart
Future<({List<NamedPicture> pictures, List<({String name, PictureUnfit why})> others})>
    picturesAmong(List<WindowFile> files, {PictureLimits limits = const PictureLimits()});
typedef NamedPicture = ({String name, Uint8List bytes});

Future<FitAnswer> fitPicture(Uint8List bytes, {required int maxBytes, required int maxEdge,
    bool keepMetadata = false, bool upright = false,
    PictureLimits limits = const PictureLimits()});          // ArgumentError: a limit that is not above 0
sealed class FitAnswer {}
final class FittedPicture implements FitAnswer { Uint8List bytes; String type; int width, height; }
enum PictureUnfit implements FitAnswer { notAPicture, tooLargeToOpen, tooLargeToFit;
    String message(BuildContext context); }                  // one sentence, through ShellWords
```

```dart
final found = await picturesAmong(files);                    // from pickFiles, a drop or a paste
for (final picture in found.pictures) {
  switch (await fitPicture(picture.bytes, maxBytes: 5 * 1024 * 1024, maxEdge: 2048)) {
    case FittedPicture(:final bytes, :final type): send(bytes, type);
    case final PictureUnfit why: tell(picture.name, why);    // why.message(context)
  }
}
```

- **Which files are pictures** is told by their first bytes, never by name or type: PNG, JPEG, GIF, WebP, BMP, AVIF and HEIF; no SVG. Each file is read whole, one at a time.
  One that cannot be read (a folder) is among `others`, as `notAPicture`. One whose size is known and is over `limits.maxBytes` is not read: `tooLargeToOpen`.
- **A source that fits** (a PNG, JPEG, GIF or WebP within `maxEdge`, and within `maxBytes` once stripped) is not decoded or written anew: its metadata is cut out of its
  bytes, so a photograph does not say where it was taken. With nothing to take out, the same list comes back. `keepMetadata: true` gives it as it is.

  | Form | Taken out |
  | --- | --- |
  | JPEG | EXIF, XMP, IPTC, comments, every application segment but JFIF, the colour profile and Adobe's, and all after the picture's end |
  | PNG | `eXIf`, `tEXt`, `zTXt`, `iTXt`, `tIME`, and all after `IEND` |
  | WebP | `EXIF` and `XMP `, and all after the length `RIFF` says |
  | GIF | comments, application extensions but the loop count, and all after the end mark |

- **It stays upright**: where the EXIF turned it, an EXIF with the orientation alone takes its place. Engines differ (measured: Windows turns a WebP by it
  and not a PNG, Chrome a PNG and not a WebP), so both keep it.
- **`upright: true`**, for a receiver that does not heed an EXIF orientation: one that is turned by it (orientation 2 to 8) is written anew with its pixels turned and
  no EXIF, within `maxBytes` and `maxEdge`, even with `keepMetadata`; so is one whose parts cannot be walked. All others are as without it. It costs the decode,
  and an animation's later frames. A browser writes a turned photograph as JPEG again; **elsewhere it is PNG, several times a JPEG's size, so it is scaled further for
  the same `maxBytes`**.
- **Further pictures after a JPEG's end go too**, an HDR photograph's gain map among them.
- **What a receiver may still learn**: the file's name, which is the app's to choose; the size; the colour profile, which may name a display or a camera; how a JPEG was
  compressed, which hints at what wrote it; chunks of a PNG or a WebP that are none of the above; and what is in the picture.
- **One whose parts cannot be walked to their end** (cut short, or a GIF without its end mark) is decoded and written anew, as below: an animation then keeps its
  first frame. With `keepMetadata` it comes back as it is.
- **Refused before it is decoded**: what `limits` refuses by its header (`tooLargeToOpen`), and what the engine says is over them.
- **Scaled**: the longest edge is `maxEdge`, or the picture's own if that is less, then less until the bytes fit, down to 256 (or the first edge, if that is
  less); then `tooLargeToFit`. Its shape is kept and it is never scaled up. One scaled copy at a time is held. What is written anew has no metadata.
- **`width` and `height`** are as it is drawn. A picture its EXIF turns is turned in what is written anew.
- **An animation** that fits comes back as it is. One that is scaled keeps its first frame.
- **Transparency** is kept: what has it is never written as JPEG.
- **What comes out.** `dart:ui` writes PNG alone, and JPEG is written only where the platform does it without a plugin of its own: a browser's canvas.

  | Scaled, or a BMP, AVIF or HEIF | In a browser | Elsewhere |
  | --- | --- | --- |
  | from a JPEG | JPEG (quality 85, then 70) | PNG |
  | from another, opaque | PNG; JPEG where that is over `maxBytes` | PNG |
  | with transparency | PNG | PNG |

  A photograph as PNG is several times its size as JPEG: off the web it is scaled further to fit the same `maxBytes`.
- AVIF and HEIF are opened only where the engine can: elsewhere `notAPicture`.
- Tried: Windows (a widget test's engine) and Chrome (`test/pictures/fit_test.dart`, `test/pictures/metadata_test.dart`, `test/fit_web_test.dart`). Not tried: Android, iOS, macOS, Linux,
  Firefox, Safari, AVIF and HEIF.

## Shown before it is sent

```dart
class PictureRow extends StatefulWidget {
  const PictureRow({required List<NamedPicture> pictures, ValueChanged<int>? onRemove,
      double size = 64, PictureLimits limits = const PictureLimits()});    // size: 40 at least
}

PictureRow(
  pictures: added,                                          // (name: ..., bytes: ...)
  onRemove: (at) => setState(() => added.removeAt(at)),     // null: shown, not taken away
)
```

- A square thumbnail of each, wrapping into lines, and nothing at all for no pictures. Each is decoded no larger than drawn, covers its square and stands still.
  Keep a picture's list of bytes the same from one build to the next.
- **A press shows it large** over the page, as `showShellDialog` does: the file viewer's picture, with its zoom, pan and keys ([../viewers/AGENTS.md](../viewers/AGENTS.md),
  "A picture") and its animation playing. Escape, Back, its button and a press beside it close it, and the focus returns to the thumbnail.
- **`onRemove`** gives each a control at its end corner and is told the place in `pictures`. The app takes it out, now or after asking. When that is done
  from the keys, the focus goes to the picture now in that place, or to the last.
- A screen reader hears "Show name larger" and "Remove name" (`ShellWords.pictureShow`, `pictureRemove`); the pointer is told the name. A name is made one line.
- Tab and a remote's arrows go thumbnail, its control, the next thumbnail. From a field under the row, up comes to a thumbnail.
- A picture that `limits` refuses, or that cannot be read, is a broken mark; the large view says why.
- Tests: `test/pictures/row_test.dart`.
