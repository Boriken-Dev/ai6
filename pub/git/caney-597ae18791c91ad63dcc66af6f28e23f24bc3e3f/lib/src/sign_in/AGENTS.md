# The sign-in screen and its flow

## Sign in

`package:caney/sign_in.dart` (also in `caney.dart`): one sign-in screen for every product, over data and callbacks; it knows no routes.
It draws with `package:material_ui` and follows the surrounding `Theme` (light or dark).

```dart
class SignInScreen extends StatefulWidget {
  SignInScreen({
    required List<SignInMethod> methods,   // in order; at least one; each needs its callback
    required SignInCallbacks callbacks,
    required SignInBrand brand,
    SignInStep step = const SignInStep.first(),
    SignInBackground? background,
    SignInStrings strings = const SignInStrings(),   // every text the screen shows, English by default
    List<String> accountHints = const [AutofillHints.username],   // e.g. [AutofillHints.email, AutofillHints.username]
    SignInNotice? notice,                            // shown above the button at the start (a refusal reason learned earlier); a new value replaces it
    VoidCallback? onSignedIn,                        // after SignedIn and finishAutofillContext
    PasskeyAuthenticator? passkeys,                  // PasskeyAuthenticator.platform when null
    List<SignInField> fields = const [],             // further fields of the app's, first step only; ids all different
    SignInWait? initialWait,                         // counted down before the first attempt; read once, when the screen is made
  });
}
enum SignInMethodKind { password, certificate, totp, recoveryCode, passkey, proxy, negotiate, accessKey, account }
// .id: 'password', 'certificate', 'totp', 'recovery_code', 'passkey', 'proxy', 'negotiate', 'access_key', 'account'; static fromId(String) -> kind or null
class SignInField {
  const SignInField({required String id, required String label, required ValueChanged<String> onChanged,
      String value = '', bool optional = false, List<String> autofillHints = const []});
}
class SignInMethod { const SignInMethod(SignInMethodKind kind, String label); }
class SignInStep { const SignInStep.first(); const SignInStep.next({required String? account}); }   // .account, .isNext; equal by both
// account: named is shown, not asked; '' is neither shown nor asked (the server knows whose sign-in waits); null: a password asks for it
class SignInBrand { const SignInBrand({required String name, ImageProvider? mark, Widget? wordmark, Color? accent}); }
// mark: 56 px image; wordmark: a widget drawn under it in place of the visible name text (screen readers still read `name`);
// the panel's heading is `strings.heading` ('Sign in'), a semantics header, under the brand.

class SignInCallbacks {   // one per method; each returns (or Futures) a SignInResult
  const SignInCallbacks({
    FutureOr<SignInResult> Function(String account, String password)? password,
    FutureOr<SignInResult> Function(String account, String code)? totp,
    FutureOr<SignInResult> Function(String account, String code)? recoveryCode,
    FutureOr<SignInResult> Function(String? account)? certificate,                      // "try again": nothing is entered
    FutureOr<SignInResult> Function(String? account, PasskeyAuthenticator auth)? passkey,
    FutureOr<SignInResult> Function(String? account)? proxy,                            // "continue as who your organisation says": nothing is entered; shown as certificate is
    FutureOr<SignInResult> Function(String? account)? negotiate,                        // the computer's Kerberos ticket: a note and a button, as proxy
    FutureOr<SignInResult> Function(String? account, String key)? accessKey,            // one secret alone: an access key, a token
    FutureOr<SignInResult> Function(String account)? account,                           // a name alone, no secret
    VoidCallback? startAgain,   // when set, a "start again" action shows on a SignInStep.next step
  });
}
sealed class SignInResult;
final class SignedIn;                                              // finishes autofill (save), calls onSignedIn
final class SignInNotice { const SignInNotice({required String message, SignInNoticeAction? action, bool error = true}); }   // equal by message, error, action.label
final class SignInNoticeAction { const SignInNoticeAction({required String label, required VoidCallback onPressed}); }   // a text button inside the notice
final class SignInRefused { const SignInRefused(String message, {SignInNoticeAction? action}); } // an inline notice above the button, secret cleared
final class SignInWait { const SignInWait(int seconds, {String? message}); }   // counts down, takes no attempt meanwhile
final class SignInNextStep { const SignInNextStep(List<SignInMethod> methods, {String? account}); }   // methods replaced
// account: null is the one typed for the method just tried, and where none was, the step's password asks for it; '' as in SignInStep
```

- Methods are centred tabs; a picker replaces them below `signInNarrowWidth` (480) logical pixels of screen or past `signInMostTabs` (4).
  A tab is one semantics node (a tab and a button, its label, `selected`), focusable and focused as the keyboard's focus is, under a tab bar.
- **A key alone, a name alone.** `accessKey` shows one secret field and no account (`strings.accessKey`; hidden, shown by a button of its own words,
  `showAccessKey` and `hideAccessKey`; `AutofillHints.password`; a `SecretField` as the password is). `account` shows the account field and no secret: Enter in it sends.
  Before these, a secret alone could be asked only of a named account, on `SignInStep.next` (there `password`, under `SignInOffer.passwordLabel`, asks no
  account), and no method asked a name without a proof.
- **The app's fields** (`fields`) are asked on the first step, below the method's own, in order. `value` is what the field holds at first, and a later `value`
  takes its place while the person has not typed. `onChanged` is told what was typed: the app keeps it and reads it in the callback. One that is not
  `optional` keeps the button off while it is empty, and Enter in a field goes to it. Enter in an app field goes to an empty account or secret field first.
  `autofillHints` is what a password manager is told: none, and it is
  told nothing (a device's name). What was typed stays when a secret is cleared.
- A callback that throws shows `strings.failed`. A `PasskeyCancelled` thrown from the passkey callback shows `strings.passkeyCancelled`, not an error, and a `PasskeySiteRefused` `strings.passkeySite`.
- Fields carry `AutofillHints` inside one `AutofillGroup`: the account field `accountHints`, the password `password`, a code
  `oneTimeCode`. The account field is asked for password, code, recovery code and name alone on `SignInStep.first`, and for password and name
  alone on a next step with a null account; a code belongs to the sign-in that waits. An empty field names nobody: the button stays off.
  The password field has a show/hide button (`strings.showPassword`, `hidePassword`).
- A revealed key or password and a code are copied and cut as secrets, private and cleared after 30 seconds, and not at all on a phone: a `SecretField`
  (`lib/src/files/SECRETS.md`, "A field"). When the screen clears a secret (a refusal, another method, another step, starting again), it resets the reveal.
  Ctrl+Z does not bring back the cleared secret.
- The button that shows or hides a secret has the same words as its name, said once, and as its tooltip (not for a screen reader: `find.bySemanticsLabel` finds it in a test, `find.byTooltip` does not).
- The submit button is off while a field the current method needs is empty (the account where asked, the password or code); it follows
  the controllers, so typing and a password manager's fill both enable it. Nothing says "enter it": the empty case cannot be pressed.
- **In a browser, a password manager fills both fields only on a Flutter with flutter/flutter#190126**: the one `tool/flutter.lock` names has it, flutter/flutter itself not yet.
  Without it the engine gives the `<input>` of the field that is not focused no size, so a manager that fills only what it can see leaves it
  empty; and a field filled while the window has no focus is emptied as the window gets it back. Measured in Chrome with a manager's events
  replayed, not with a real manager.
- Messages (a refusal, a wait, a failure, "Signed in.", `notice`) are one notice above the button, in a live region screen readers
  announce; errors on the theme's error container, the rest on the secondary container. A `SignInNotice.action` or `SignInRefused.action`
  is a text button under the message, focusable and announced as a button; the app handles it (for example opening a code setup page).
  A new action closure with the same label does not reset a notice shown.
- A wait (`SignInWait`) ends at the time it was given, read from a clock that does not go back and that sleep does not stop, so a timer that
  runs late (a hidden page) ends it at once. The drawn count changes each second and is not read out: the live region says the reason with the
  time as it began, once, and `strings.waitOver` ("You can try again.") when it is over. "Start again" ends a wait; a server that still holds
  the person says so at the next attempt. After a refusal or a failure the focus is in the secret field once it is enabled again.
- `SignInCallbacks.startAgain` shows a "start again" button (`strings.startAgain`) on a next step: it calls the app and, on a screen
  that began at the first step, returns to it with the methods given. A screen the app started on a next step stays until the app
  passes its first step.
- Passkeys: `PasskeyAuthenticator { bool get available; Future<PasskeyAssertion> get(PasskeyRequest) }`. `platform` is, on the web,
  `navigator.credentials.get` (`package:web`); on Windows, webauthn.dll's `WebAuthNAuthenticatorGetAssertion` through `dart:ffi` (no
  plugin; `available` is whether the DLL has the calls; the call blocks until the person answers Windows Hello's dialog, so it runs
  on its own isolate; `PasskeyCancelled` for `NTE_USER_CANCELLED`, `ERROR_CANCELLED` and `NTE_NOT_FOUND`, any other HRESULT is a
  `WebAuthnError`); on macOS, AuthenticationServices through caney's macOS plugin (`macos/`, `CaneyPlugin`, channel `caney/passkeys`; `available` is
  true, a build without the plugin throws `UnsupportedError`); on Linux `available` is false, the tab says passkeys are not available
  and the button is off.
  `PasskeyRequest` and `PasskeyAssertion` carry WebAuthn's fields as base64url strings: the app fetches the challenge, builds
  the request, and posts what it chooses of the assertion. The two WebAuthn conversions are `PasskeyRequest.fromJson(Map<String, Object?>)`
  (`PublicKeyCredentialRequestOptionsJSON`, with or without the outer `publicKey`) and `PasskeyAssertion.toJson()`
  (`AuthenticationResponseJSON`, `clientExtensionResults` empty, `userHandle` left out when null). `fromJson` makes `challenge` and each
  credential id unpadded base64url and throws a `FormatException` for one that is empty or not base64url (a `+`, a `/`, a `%`); it also throws
  naming every member that is invalid or that the class does not carry (a member the specification does not list, an extension);
  `hints` and a credential's `transports`, hints to the specification, are ignored. The message names members, never values. `fromJson(json, origin: ...)` takes the origin beside it.
  **Extensions**: `appidExclude`, `credProps` and `uvm` are left out rather than refused: the first two are for making a passkey and
  say nothing at a sign-in, and `uvm` only asks to be told how the person was verified; WebAuthn (Level 2, §9) makes every extension
  optional for the browser and the authenticator, so a server cannot count on an answer. `appid` (§10.1) is refused: without it a
  credential registered through the older U2F API does not work. Any other is refused, since it may change what is signed or what
  the server is given.
  `PasskeyRequest.originOf(Uri address)` is the `origin` of a server's address: scheme, host and port, the host in ASCII
  (`https://bücher.example/app` is `https://xn--bcher-kva.example`); an `ArgumentError`, without the address in it, for one that
  states none.
  **`PasskeyRequest.origin` is the address of the server as the app knows it** (`https://portal.example`), never read from an answer: `http` or `https`, a host (one in other letters is signed in its `xn--` form)
  and a port, with no path; anything else is an `ArgumentError`. Windows signs it and compares nothing itself, so there caney needs it (an `ArgumentError` without) and holds `rpId`, which the server names, to it
  as a browser does to its page: the origin's host, or a parent domain of it by whole labels; none is the host. Else it throws `PasskeySiteRefused` before anybody is asked, and so for a server that can have
  no passkeys: without https (but `http://localhost`), or at an address of numbers. The screen says `strings.passkeySite`. A site that names others in `.well-known/webauthn` is not asked. A suffix that many share
  (`co.uk`) is not told from a domain: the origin that is signed is the true one all the same. macOS states an origin of its own and holds `rpId` to the app's associated domains, and to `origin` where it is given;
  without one `rpId` is needed. A browser takes its page's, and holds `rpId` to it itself: there one of another site is
  `strings.failed`, not `strings.passkeySite`. In a debug build the console says what a call threw where it was an `Error` or a `PasskeySiteRefused`.
  `timeout` is honoured on the web and Windows (60 s when null there), not on macOS.
  macOS needs the app's Associated Domains entitlement `webcredentials:<rpId>` and the relying party's `apple-app-site-association`
  (macOS 12 or later). The Windows ceremony asks for a user-verification requirement and any passkey for the site; extensions,
  attachment and hybrid transports are not set.
- `SignInStrings` also holds the words of the flow (below) and `copyWith(password:, loading:, refusal:, signingInAs:)`.
- Background, as data:

```dart
class SignInBackground {
  const SignInBackground({ImageProvider? image, SignInSvg? svg, BoxFit fit = BoxFit.cover, Alignment alignment = Alignment.center,
      double scrim = 0.35, Color? tint, SignInGradient? gradient, double panelOpacity = 0.92, Widget? label});
  SignInBackground.asset(String name, {String? package, ...});   SignInBackground.network(Uri uri, ...);   // same options
  SignInBackground.svgAsset(String name, {String? package, AssetBundle? bundle, Map<String, SignInColour> colours = const {}, ...});
  SignInBackground.svgString(String source, {Map<String, SignInColour> colours = const {}, ...});   // same options as asset
  const SignInBackground.gradient(SignInGradient gradient, {Widget? label});
}
const double signInLabelMaxWidth = 320, signInLabelMaxHeight = 48;
typedef SignInColour = Color Function(ColorScheme scheme);
class SignInSvg { const SignInSvg.asset(...); const SignInSvg.string(...); final Map<String, SignInColour> colours; }   // what `svg` holds
String recolourSvg(String svg, Map<String, Color> colours);   // sentinel -> '#rrggbb', one pass, any case, never inside a longer hex
class SignInGradient { const SignInGradient({required List<Color> light, required List<Color> dark}); }   // two or more each
double panelOpacityFor({required Color surface, required Color text, required double opacity, double minimum = 4.5});
double contrastRatio(Color a, Color b);
```

  The text never sits on the picture: it sits on a panel of the theme's surface at `panelOpacity`, raised by `panelOpacityFor` until
  text on it has 4.5:1 against both black and white below it. `scrim` darkens (dark theme) or lightens (light) the picture, `tint` is laid
  under the scrim, `gradient` shows while the picture loads, when it fails and when there is none. The picture fades in over 300 ms
  unless `MediaQuery.disableAnimations`. On the web the page's content policy usually allows only its own origin for the image: pass an
  address there or an asset.
- `label` (a picture's credit or title) is drawn at the lower start corner in a slot of at most `signInLabelMaxWidth` by
  `signInLabelMaxHeight`, on a small panel of the theme's surface whose opacity `panelOpacityFor` raises to 4.5:1; it is left out when
  that slot would touch the sign-in panel (a small window, or a panel that scrolls). Mirrored in right-to-left.
- SVG (`flutter_svg`): the drawing is made in sentinel colours (`#a00001`, `#a00002`, ...) and `colours` maps each sentinel to a function of
  the surrounding `ColorScheme`, so one drawing serves light and dark and scales to any window; a colour not in the map stays as drawn.
  The text is recoloured once per distinct set of resolved colours (a theme change), never per frame, and a rebuild with the same scheme
  reuses the string. The panel, `scrim`, `tint`, `gradient` and reduced-motion rules are those of a raster picture (an asset fades in;
  a string does not). A drawing that is missing or does not parse paints nothing and the gradient shows. `svgAsset` reads `bundle`, or
  the surrounding `DefaultAssetBundle`.
- The screen renders in the test font under `flutter test`; `test/goldens/` shows layout and colour, not letterforms. Regenerate with
  `flutter test test/sign_in_golden_test.dart --update-goldens`. `test/passkey_web_test.dart` runs in a browser:
  `flutter test --platform chrome test/passkey_web_test.dart` (`CHROME_EXECUTABLE`), over a stand-in for `navigator.credentials.get`, since
  a headless Chrome on Windows hands a real request to Windows' passkey service. `test/passkey_desktop_test.dart` runs the
  Windows and macOS mappings against stand-ins everywhere; its webauthn.dll structure tests run on Windows only. A real assertion needs a
  person at Windows Hello, so no test makes one.

## Sign-in flow

`package:caney/sign_in.dart` (also in `caney.dart`): `SignInFlow`, the app's half of a sign-in, over a backend the product writes. It draws
`SignInScreen` and the panels around it (loading, cannot reach the server, nothing set up, this app cannot use it) in one look.

```dart
class SignInOffer { const SignInOffer({required List<String> methods, bool next = false, bool asksAccount = false, Duration? endsIn,
    SignInSetup? setup, bool? certificate, String? passwordLabel, String? passwordTab}); }
enum SignInSetup { allowed, administrator }

abstract class SignInBackend {        // what fails throws; only `offer` must be written, the rest answer SignInDenied('not_offered')
  const SignInBackend();
  Set<SignInMethodKind> get kinds;   // what this backend can do, all unless overridden; the rest of an offer is left out
  Future<SignInOffer?> offer();       // null: somebody is signed in already; throws SignInDenied or SignInHeld when the server refuses one now
  Future<SignInAnswer> password(String account, String password);
  Future<SignInAnswer> code(String code, {required bool recovery});   // no account: it belongs to the sign-in that waits
  Future<SignInAnswer> certificate();
  Future<SignInAnswer> proxy();
  Future<SignInAnswer> negotiate();  // with the computer's ticket
  Future<SignInAnswer> passkey(PasskeyAuthenticator authenticator);   // asks its server, then the device, then posts
  Future<SignInAnswer> accessKey(String key);
  Future<SignInAnswer> account(String account);
  Future<void> startAgain();
  void abandon();                    // the flow stopped waiting for a call that is out; does nothing unless overridden
}
sealed class SignInAnswer;           // SignInDone(), SignInMore(SignInOffer), SignInDenied(String reason, {bool ended = false}),
                                     // SignInHeld(int seconds, {String? reason, bool ended = false}); `.ended` is true for the reason `ended` too

class SignInFlow extends StatefulWidget {
  const SignInFlow({required SignInBackend backend, required SignInBrand brand, required VoidCallback onSignedIn,
      SignInStrings strings, SignInBackground? background, String Function(String reason, SignInMethodKind? method)? reasonText,
      Map<SignInMethodKind, String> labels, VoidCallback? onSetUp, SignInNotice? notice, PasskeyAuthenticator? passkeys,
      List<String> accountHints, Widget Function(BuildContext, Widget panel)? frame, List<SignInField> fields});
}
```

- Reasons are words a program compares: `failed`, `ended`, `not_offered`, `too_many_attempts`, `unavailable`, `unreadable`
  (a server that answered what could not be read), `no_certificate`,
  `certificate_expired`, `certificate_not_enrolled`, `disabled`, and of the ticket `no_ticket` (none to send), `ticket_not_sent` (a
  browser sent none), `ticket_refused`, `server_unproven` (the server's answer did not prove who it is); any other word is the app's own and reads `SignInStrings.unknownReason`
  unless `reasonText` says otherwise. `reasonText` is given the method just tried, so "wrong code" and "that passkey was not accepted"
  differ while the server says `failed`; without it `SignInStrings.refusal` has English words for each reason and method.
  A reason that ends up as `unknownReason` is also named by `debugPrint` in a debug build: the reason alone, nothing else of the answer.
- A server that answers but offers nothing now (busy, closed for the night) is a `SignInDenied` or `SignInHeld` that `offer()`, or
  `startAgain()`, throws: a panel says the reason's words (`reasonText` is given no method) with the retry button, which for a `SignInHeld`
  comes when its count is over. Anything else thrown shows `unreachable`, and never the error.
- A method's call that throws is the reason `unreachable`, worded as any other (`strings.unreachable` unless `reasonText` or `refusal` has it),
  and keeps the step. An `Error`, and whatever a passkey's call throws but `PasskeyCancelled`, reads `strings.failed`: there the device may have
  failed as well, so a backend that knows the server did not answer returns `SignInDenied('unreachable')`.
- The certificate's button reads `certificateButton`, and `certificateRetry` once one was tried or the offer says none was sent. `no_certificate` where
  the certificate is the only method of a first step asks `offer()` again and keeps the reason as the notice: more may be offered by now.
- Methods: ids the app does not know, and kinds not in the backend's `kinds`, are dropped; an offer with none left for that reason shows `notUsable`, an offer with none at all
  `nothingSetUp`. A passkey this device cannot use, and a certificate when `certificate` is false, are left out unless nothing else
  remains, when they are shown and the screen says why. The password tab takes `passwordTab`; tab and field take `passwordLabel`, else `labels`, else
  `strings.password`; the other tabs take `labels`, else `strings`' method words (`accessKey`, `accountMethod`; the key's field takes `labels` too).
  `proxy` and `negotiate` are shown as `certificate` is, each with its own words. A backend that can do no ticket leaves
  `negotiate` out of `kinds`. What was typed in the app's `fields` is kept from one screen of the flow to the next.
- A later step (`next`) opens at it, under `strings.continuing`; `SignInMore` after a password moves on with the
  account typed (after a certificate, passkey, proxy or ticket, with none: the step does not name an account nobody gave, and `password()`
  there is called with an empty account). Where the server needs the account and nothing named it, the offer says `asksAccount`: the
  password then asks for it, under the step's own `endsIn` and "Start again". `notice` is the first
  step's alone. New `strings` or `labels` reach the screen shown, which keeps its step and what was typed. A step with `setup` has a notice: `allowed` with a button calling `onSetUp` (no button when null), `administrator`
  without one.
- `endsIn` counts from the moment the offer arrived (one `Timer`, not restarted by a refused code); when it is up the flow goes back to
  the start with `strings.timeUp`, calling `offer()` and not `startAgain()`.
  A non-positive `endsIn` is not counted. `SignInDenied('unavailable')` keeps the step and what was typed, but the secret.
  `SignInHeld` counts down as `SignInWait` does. A sign-in that is done ends the step's time. "Start again" on a step calls `startAgain()`, then `offer()`.
- An answer with `ended` (a `SignInDenied` or a `SignInHeld`, whatever its reason; always for the reason `ended`) means the waiting sign-in is
  gone: the flow asks `offer()` again, not `startAgain()`, and says the reason on the screen that follows. For a `SignInHeld` that screen also
  counts what is left of its seconds and takes no attempt meanwhile (`initialWait`).
- `SignInDone` finishes the autofill context, then calls `onSignedIn`; an `offer()` of null calls `onSignedIn` without finishing it,
  and the flow stays on "Signed in." until the app takes the page away.
  No browser is assumed.
- `frame` wraps every panel, loading and unreachable included. A new `backend` begins again with its offer: keep it in a `State`.
  One made in `build`, with an `onSignedIn` or a kept session that rebuilds that widget, begins again each time, without end.
- A reason said on the screen that follows an ended sign-in stays there until the next screen that is not an error: an `offer()`
  that fails in between does not lose it.
- An answer that comes after the widget is gone, after a new backend, after "start again" or after the step's time is up changes nothing
  (an epoch counter); a second press while a call is out makes no second call. The flow keeps no password, code or token, shows no error's
  text, and logs nothing but a reason it has no words for and a fault of the program, both in a debug build; the screen under it keeps what is
  typed in its fields until the step ends.
- With a call out, each of those also calls `abandon()` (for a new backend, on the old one; before `offer()` or `startAgain()`), so a backend that
  acts on an answer, as one that keeps a session does, can leave a late one alone. With no call out nothing is called.
- **One backend serves one flow, the newest.** A flow that begins with a backend (or is handed it) ends the one that had it: that one's
  calls are given up, and it says `strings.ended` with a "Start again" button, which makes it the newest and calls `startAgain()`, then
  `offer()`. A flow that has signed somebody in is left as it is. A flow that goes gives up nothing of a newer one's, so a route
  transition that keeps two for a moment needs nothing. The first `offer()` is asked once the build that made the flow is done.
  An app that wants two sign-ins at once makes two backends, each with a token of its own; a browser's cookie is still one.
- **A sign-in that is being kept**: a backend that stores a session when a sign-in is done answers no `offer()` or step until that
  has ended. The flow cannot stop the step's time when the answer is one it has not had yet, so a flow whose time is up then shows
  that it is busy, and goes on as the `offer()` answers. A storing that never ends stays busy: give it a time limit.
- **Signing out**: the first `offer()` may be answered `done` by what the browser or the app still holds. Show the flow only once
  a sign-out was confirmed by the server, with `SignOutFlow` (below) until then. A sign-out that failed (no network, a 5xx,
  refused) and a flow shown anyway signs the same person straight back in, without a word.
- Every message panel is a live region (as the screen's notices are) and its retry button takes the focus when it appears, where no other control
  has it. Goldens: `flutter test test/sign_in_flow_golden_test.dart --update-goldens`.

## Sign-out flow

`SignOutFlow`, in the same library: what stands between a session a server holds and the next sign-in. It draws the flow's panel under
`strings.signOutHeading`.

```dart
class SignOutFlow extends StatefulWidget {
  const SignOutFlow({required Future<void> Function(Future<void> givenUp) signOut, required SignInBrand brand,
      required VoidCallback onSignedOut, Object? session, SignInStrings strings, SignInBackground? background,
      String Function(String reason, SignInMethodKind? method)? reasonText, Duration timeLimit = const Duration(seconds: 30),
      Widget Function(BuildContext, Widget panel)? frame});
}
```

- `signOut` is the app's request. It **returns** once the server holds the session no more, also where it says there was none (a 401),
  and **throws** when the session may still stand: no network, a 5xx, refused. It is the app's own sign-out request, not
  `SignInBackend.startAgain()`, which may leave a kept session standing.
- It is called once the build that made the screen is done, and again only by the person's "Try again": never by itself. A
  rebuild does not call it; the next try calls the newest `signOut` given.
- Give `session` (any value, compared by `==`: an account, a session's id) where one place shows the sign-out of one session and
  then of another: a change gives the old call up and asks anew. Without it the screen that is done stays done, and the second
  session is never asked. A call tells only the `onSignedOut` the screen had as it was made. Keep the value, and never
  make it in `build`: a new one asks again each time, and one that changes with every rebuild asks without end. Do not clear
  it while the screen shows, as null is another value.
- `givenUp` completes when the screen stops waiting, after `timeLimit` or as it is taken off the screen: end the request then. What
  the call does after that is not read, a return included, so a request that ends quietly when cancelled signs nobody out.
- `onSignedOut` is called once, after the frame that shows the sign-out done (at once in a hidden app, which draws none).
  Forget the token and whatever else is kept of the session there, not before. It is not called for a screen that was taken off
  while `signOut` ran.
- Where it failed it says `strings.signOutFailed`: the sign-out could not be confirmed, as after the time limit the server may
  well have ended the session. A `SignInDenied` or `SignInHeld` that `signOut` throws adds the words of `reasonText` for its
  reason (the method is null). Nothing else of an error is shown or logged.
- Show it in place of the app, not over it. Pushed as a route all the same, Back is held until it is done (a `PopScope`):
  `Navigator.pop` leaves it, `maybePop` does only once it is done, as in `onSignedOut`. A pushed one needs a way out in its
  `frame`, as it holds Back for as long as the server stays away. As the first route Back leaves the app, as ever.
- The screen keeps nothing. An app that can be closed or reloaded with a sign-out not gone through remembers that itself and shows
  this screen again, or the person is signed in as it opens.
- The message is a live region. "Try again" takes the focus as it appears, for a keyboard and a remote, unless another control has
  it: one of `frame` that the person has moved to keeps it. `frame` is for a way elsewhere (another server): leaving by it leaves
  the session standing.
