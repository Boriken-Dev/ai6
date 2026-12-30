# Pictures from anywhere

`package:caney/pictures.dart` (also in `caney.dart`). One widget: a picture from an address, from bytes or from any `ImageProvider`, refused when
too large to decode and decoded no larger than it is drawn.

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
