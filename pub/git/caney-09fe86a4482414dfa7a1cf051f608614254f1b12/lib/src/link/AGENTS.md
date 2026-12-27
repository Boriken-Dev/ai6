# A link between two running instances

## A link between two instances

`package:caney/instance_link.dart` (also in `caney.dart`): named streams, calls, one owner's state followed by the other end, and a
hand-over, between two running instances of an app that share no memory (two tabs, a browser's side panel and a tab, two computers), over a
two-way channel of bytes the app gives. **Not for a child window**, which shares its page's state and never uses this. **Nobody is proved by
it**: caney finds no instance, says nobody may reach whom and encrypts nothing; the channel was admitted before it is given (one browser and
origin, a cabuya link's own proof, a gateway's sign-in). **Not for handing over what may exist only once** (a run, an account, a lock): there
the store's own lease decides, and a hand-over only says where to look.

```dart
abstract interface class LinkChannel {            // whole messages, in order
  Stream<Uint8List> get incoming;                 // done when the channel ended, from either side; a message before a listener waits
  Future<void> send(Uint8List bytes);             // StreamEnded once it has ended
  Future<void> close();
}
LinkChannel pageChannel(String name);             // the web: two pages of one browser and origin (BroadcastChannel); UnsupportedError elsewhere
LinkChannel streamChannel(MuxStream stream);      // one stream of a cabuya link that exists, or one a gateway joined
(LinkChannel, LinkChannel) memoryChannels();      // tests

final class InstanceInfo { const InstanceInfo({required String id, required String name}); }   // given by the app; value equality
enum LinkSide { first, second }                   // who made the channel's name or opened the stream, and the other

final class InstanceLink {
  static Future<InstanceLink> connect(LinkChannel channel, {required InstanceInfo me, required LinkSide side,
      Duration timeout = const Duration(seconds: 10)});
  final InstanceInfo peer;                        // what the other end says of itself
  Future<MuxStream> open(String protocol, [Uint8List? metadata]);
  Future<MuxStream?> accept();                    // null when the link has ended
  Future<String> get ended;                       // why: closed, ended, failed, silent, protocol
  Future<void> close();

  static const maxHandOver = 64 * 1024;           // bytes of `what`
  Future<HandOverResult> handOver(String id, String kind, Uint8List what, {Duration timeout = const Duration(seconds: 60)});
  Future<HandOverFate> fateOf(String id);         // on a later link, after HandOverUnknown
  Stream<HandOverOffer> get offers;               // with no listener every offer is refused
}
sealed class HandOverResult {}                    // HandOverTaken(), HandOverRefused(why), HandOverWithdrawn(), HandOverUnknown()
enum HandOverFate { taken, notTaken, forgotten }
final class HandOverOffer { final String id, kind; final Uint8List what; final InstanceInfo from;
  Future<bool> take(Future<void> Function() start); void refuse([String why = 'Not taken.']);
  Future<bool> get outcome; }                     // true as soon as it was taken for good; false: refused, withdrawn, or the link ended

// each over one stream of an InstanceLink
abstract final class CallStream { static Future<R> call<Q, R>(InstanceLink link, String protocol, Q request, {...}); static Future<void> serve<Q, R>(MuxStream stream, {...}); }
final class CallFailure; final class StateCodec<S, U>; final class StatePublisher<S, U>; final class StateStream<S, U>;   // StateEvent: StateSnapshot, StateUpdate
```

- **The wire is cabuya's** (`Mux`, exported here: `MuxStream`, `StreamEnded`, `CloseReason`). caney adds no format of its own: who is there
  and a hand-over are streams with a protocol name, messages of the app's bytes in a fixed order, one-byte answers, and how the stream ends.
  The app's data goes through the app's codec.
- **`connect`** sends `me` and completes when the other end has said who it is: an id of 1 to 256 bytes of UTF-8 and a name of at most 256
  (an `ArgumentError` here, `StreamEnded` `broken` from the other end). No answer within `timeout` is a `TimeoutException` and the channel is
  closed; a channel that ends first is its `StreamEnded` (`refused` from a page channel that has two ends already, else `link-lost`).
- **Streams.** Protocols that begin with `caney/` are caney's own: `open` refuses one with an `ArgumentError`, `accept` never gives one. When
  the link ends every stream's reader sees `StreamEnded` `link-lost`. `ended` says why: `closed` (this end), `ended` (the other end closed, or
  its page went), `failed` (the channel failed), `silent` (nothing heard for the heartbeat's time), `protocol`.
- **A link holds 16 streams of one protocol and 32 in all** open at once (cabuya's limits). `open`, a call and a hand-over asked for past
  that wait for their turn, in the order asked, until a stream closes or the link ends; none throws a `StateError`. A stream the other end
  opened counts too. A call has no time of its own: it waits as long as the link lasts.
- **An end that goes and comes back is a new link.** Nothing is replayed; state starts again from a snapshot.
- **State has one owner at a time**, the end with the `StatePublisher`; the other follows and asks for a change by a call. Two owners, merging
  and taking over the ownership are not in it. A follower's asks for a snapshot are answered with one snapshot waiting at a time, read when it is
  sent. A reply too large for the link (past 16 MB) is answered to the caller as `CallFailure(500)` and told to `onError`.
- **A hand-over lets go last**, in three steps. The receiver gets ready (loads, connects, signs the person in) and calls `take(start)`: *ready*.
  The sender, if it still waits, answers *go* and withdraws no more. Only then `start` runs, and when it completes the receiver says *have*:
  the sender gets `HandOverTaken` and lets go. The link ending before *go* arrives: `take` is false and `start` does not run; the sender gets
  `HandOverUnknown` and keeps it. After *go* and before *have*: both may have it for a while; the sender gets `HandOverUnknown`, and
  `take` is true once `start` completes, which goes on. Never neither.
- **The timeout** runs from the call until *ready*, the wait for a turn and the sending of the messages included (a channel that does not take
  them, a link full of streams); then the offer is withdrawn (`HandOverWithdrawn`) and a `take` that comes later is false. After *go*
  the sender waits for *have* or the end of the link, however long `start` takes. A `start` that throws is a refusal (`HandOverRefused`,
  words of caney's, not the error's), the sender keeps it, and `take` throws the error. `refuse(why)` gives the sender `why` (cabuya's
  close text, at most 256 bytes); no listener on `offers` refuses. Listen as soon as `connect` has answered, before anything else is awaited:
  what the other end offered at once has waited until then, and no longer.
- **A hand-over has an id of its own** (1 to 256 bytes; make it random). The receiver remembers, in memory and by its own `me.id`, the last
  256 ids it took or did not take. The same id offered again is the same hand-over: one taken is answered taken without a second offer, one
  open (on this link or another) is waited for and then answered so, and one not taken is offered again. A second `handOver` of an id under
  way on the same link answers what the first does. After `HandOverUnknown` the sender asks `fateOf(id)` on the next link: `taken`,
  `notTaken`, or `forgotten` (a page loaded again, or older than the last 256); an offer still open there, or a `start` still running, is
  waited for.
- **`what` is small** (1 byte to `maxHandOver`; more is an `ArgumentError` here and refused there): an id and a little state, since one large
  message holds up all behind it. Anything big goes in streams of the same link that `what` names: `open` and `accept` work before, during and
  after an offer, and the receiver reads them before it calls `take` (5 MB in a test).
- **What arrives is data**: an offer is taken by the app's rule or the person's, never by caney. Only for what a person looks at (a page, a
  draft): twice is a nuisance, gone would be a loss.
- **`pageChannel(name)`**: one instance opens the other and gives it the name, a random one, in its address; no discovery. The end that made
  the name is `LinkSide.first`. Any page of that origin that knows the name could join: whoever joins first wins, and `connect` refuses a
  third (`StreamEnded` `refused`). A second secret between the two would add nothing: pages of one origin read each other's storage already.
  A page whose end goes (`pagehide`, which a page put in the back/forward cache says too, or `freeze`) ends the link at the other end at once
  (16 to 148 ms measured); a channel made after the page's `pagehide` ends at once and one that lived through the back/forward cache ends as
  the page comes back, so a page back from the cache links again as a new link. **An end that dies without a word (a crashed page) is seen by
  the link's heartbeat**: a ping every 5 seconds, and after 2 minutes of silence the link ends as `silent`; it is that long because a page
  hidden for minutes may have its timers run once a minute. Two ends that both say `first` never link (`connect` times out).
- **`streamChannel(stream)`** carries the whole link in one stream, so who may reach whom was decided once, when that stream opened. It reads the
  stream all the time, so a slow reader inside holds only its own stream's credit: each stream inside has a window of 256 KB, and the outer
  stream's own window must be larger (an `ArgumentError` otherwise). Credit is counted twice; the outer stream's wins. No heartbeat inside:
  the outer link has its own.
- A channel of the app's own gets cabuya's default limits and no heartbeat.
- Tests: `flutter test test/instance_link_test.dart test/hand_over_test.dart test/link_calls_test.dart test/stream_channel_test.dart`. The
  hand-over's are over a wire that holds chosen frames, so the link is cut exactly before *ready*, between *ready* and *go*, between *go* and
  *have*, while `start` runs and after *have*.
- What was measured, and where: `tool/browser_test/MEASURED.md`, "A link between two instances".
