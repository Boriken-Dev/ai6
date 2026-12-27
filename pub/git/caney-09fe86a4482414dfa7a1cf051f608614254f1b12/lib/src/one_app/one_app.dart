import 'dart:async';
import 'dart:convert';
import 'dart:math';
import 'dart:typed_data';

import 'package:cabuya/cabuya.dart' show StreamEnded;
import 'package:flutter/foundation.dart' show visibleForTesting;

import '../link/channel.dart';
import '../link/instance_link.dart';
import '../windows/app_life.dart';
import 'place.dart';
import 'place_stub.dart' if (dart.library.io) 'place_io.dart' as platform;

/// Stands in for the system in caney's own tests.
@visibleForTesting
AppPlace? placeForTesting;

/// What a claim answers in an app's tests; `TestOneApp` sets it.
OneAppAnswer Function()? answerForTesting;

/// Whether this start of the app is the only one.
abstract final class OneApp {
  /// Takes the place of the running [app] with [key], or hands [args] over to the start that has it. Before `runApp`, and before the app opens
  /// anything that may be open once.
  ///
  /// [app] is the app's own name, such as its reversed domain; [key] tells apart what may run beside each other, such as the configuration's
  /// folder. The place is of one person in one session at a screen, and is free as its process ends, in whatever way.
  ///
  /// [args] is 256 texts at most, and with the folder 64 KB; it may be private, so caney writes it in no log and in no error. [patience] is how
  /// long the first may take to answer that it is there; one that is only starting has until it is half a minute old. One that is there has half a
  /// minute to take this start. One that is just quitting has a minute and [patience] to be done: this start is the first then, and is told
  /// [OneAppTrouble.busy] where it is not done.
  ///
  /// Throws [StateError] while this start has the place already.
  static Future<OneAppAnswer> claim({
    required String app,
    String? key,
    List<String> args = const [],
    Duration patience = const Duration(seconds: 5),
  }) async {
    if (answerForTesting case final answer?) return answer();
    final place = placeForTesting ?? platform.placeOf(app, key ?? '');
    if (place == null) return const OneAppUnguarded('Not on this system.');
    if (_held) throw StateError('This start has its place already.');
    _held = true;
    OneAppAnswer? answer;
    try {
      return answer = await _claim(place, args, patience, _slow);
    } finally {
      if (answer is! OneAppFirst) _held = false;
    }
  }

  static bool _held = false;

  /// A claim as another process makes it.
  @visibleForTesting
  static Future<OneAppAnswer> claimBeside(
    AppPlace place,
    List<String> args,
    Duration patience, {
    Duration slow = _slow,
  }) => _claim(place, args, patience, slow);

  /// Between two tries for the place.
  static const _pause = Duration(milliseconds: 50);

  /// How long a first that is there may take to take a start: it may be just starting itself.
  static const _slow = Duration(seconds: 30);

  static Future<OneAppAnswer> _claim(
    AppPlace place,
    List<String> args,
    Duration patience,
    Duration slow,
  ) async {
    // The same for every try: a first that has it already takes it no second time.
    final id = _random();
    final words = packStart(
      platform.currentFolder(),
      platform.startToken(),
      args,
    );
    final all = Stopwatch()..start();
    // Counted in tries and not by the clock: a start that stood still itself, as on a computer that is short of memory, has not asked meanwhile.
    var tries = 0;
    var denied = 0;
    var quitting = false;
    while (true) {
      switch (await place.attempt()) {
        case PlaceTaken(:final seconds, :final release):
          return OneAppFirst._heard(seconds, release);
        case PlaceMissing(:final why):
          return OneAppUnguarded(why);
        case PlaceDenied():
          // One that ends refuses too, for a moment.
          if (++denied > 5) {
            return const OneAppNotAnswering(OneAppTrouble.otherRights);
          }
        case PlaceBusy():
          denied = 0;
        case PlaceHeld(:final channel, since: final began):
          denied = 0;
          if (words == null) {
            await channel.close();
            return const OneAppNotAnswering(OneAppTrouble.tooLong);
          }
          // One that is only starting may answer nothing while it makes its first window.
          final young = began == null
              ? Duration.zero
              : slow - DateTime.now().difference(began).abs();
          final hello = young > patience ? young : patience;
          final answer = await _handOver(channel, id, words, hello, slow);
          quitting = answer == _Said.quitting;
          switch (answer) {
            // It was there a moment ago: the patience begins anew.
            case _Said.quitting || _Said.left:
              if (all.elapsed < const Duration(minutes: 1)) tries = 0;
            case _Said.lost:
              break;
            case final OneAppAnswer over:
              return over;
          }
      }
      if (_pause * ++tries >= patience) {
        return OneAppNotAnswering(
          quitting ? OneAppTrouble.busy : OneAppTrouble.hung,
        );
      }
      await Future<void>.delayed(_pause);
    }
  }

  /// Calls [over] once [time] is over, in waits of [_pause] that are counted: a start that stood still has used up one of them, and hears what came
  /// meanwhile. The answer ends the wait.
  static void Function() _countDown(Duration time, void Function() over) {
    late Timer timer;
    void wait(Duration left) {
      timer = Timer(_pause, () => left > _pause ? wait(left - _pause) : over());
    }

    wait(time);
    return () => timer.cancel();
  }

  /// A [OneAppAnswer], or what [_Said] tells.
  static Future<Object> _handOver(
    LinkChannel channel,
    String id,
    Uint8List words,
    Duration hello,
    Duration slow,
  ) async {
    // Not even its link said hello, which needs nothing of the app.
    const hung = OneAppNotAnswering(OneAppTrouble.hung);
    InstanceLink? link;
    var silent = false;
    final heard = _countDown(hello, () {
      silent = true;
      unawaited(channel.close());
    });
    try {
      link = await InstanceLink.connect(
        channel,
        me: InstanceInfo(id: _random(), name: ''),
        side: LinkSide.first,
        // The count above is what ends it.
        timeout: const Duration(days: 1),
      );
      heard();
      // Nothing may be handed over any more.
      if (silent) return hung;
      final result = await link
          .handOver(id, _kind, words, timeout: slow)
          // It said it takes it, or this start would have withdrawn by now: it does as soon as it runs on.
          .timeout(
            slow + const Duration(seconds: 5),
            onTimeout: () => const HandOverTaken(),
          );
      return switch (result) {
        HandOverTaken() => const OneAppHandedOver(),
        HandOverRefused(why: _quittingWord) => _Said.quitting,
        HandOverRefused(why: _versionWord) => const OneAppNotAnswering(
          OneAppTrouble.otherVersion,
        ),
        HandOverRefused(:final why) => OneAppNotAnswering(
          OneAppTrouble.refused,
          why,
        ),
        HandOverWithdrawn() => const OneAppNotAnswering(OneAppTrouble.busy),
        // It went before it took them, or as it did: then nobody has the place, and this start asks for it again.
        HandOverUnknown() => _Said.left,
      };
    } on StreamEnded catch (error) {
      if (silent) return hung;
      return error.reason == 'broken' || error.reason == 'protocol'
          ? const OneAppNotAnswering(OneAppTrouble.otherVersion)
          : link == null
          ? _Said.lost
          : _Said.left;
    } finally {
      heard();
      await (link?.close() ?? channel.close());
    }
  }
}

enum _Said { quitting, left, lost }

// The kind of the hand-over says how its bytes are read: another number for another way.
const _kind = 'caney/start/1';
const _quittingWord = 'caney/quitting';
const _versionWord = 'caney/version';

const _mostArguments = 256;

String _random() {
  final random = Random.secure();
  return [
    for (var i = 0; i < 16; i++)
      random.nextInt(256).toRadixString(16).padLeft(2, '0'),
  ].join();
}

/// A start in the bytes of a hand-over: the folder, the token and each argument, a zero between them. Null when it is too much, or an argument
/// has a zero in it.
Uint8List? packStart(String folder, String? token, List<String> args) {
  final parts = [folder, token ?? '', ...args];
  if (args.length > _mostArguments ||
      parts.any((part) => part.contains('\x00'))) {
    return null;
  }
  final bytes = utf8.encode(parts.join('\x00'));
  return bytes.length > InstanceLink.maxHandOver ? null : bytes;
}

/// What [packStart] made; null for bytes it does not make.
({String folder, String? token, List<String> args})? unpackStart(
  Uint8List bytes,
) {
  final String text;
  try {
    text = utf8.decode(bytes);
  } on FormatException {
    return null;
  }
  final parts = text.split('\x00');
  if (parts.length < 2 || parts.length > _mostArguments + 2) return null;
  return (
    folder: parts[0],
    token: parts[1].isEmpty ? null : parts[1],
    args: List.unmodifiable(parts.skip(2)),
  );
}

/// What a start of the app is.
sealed class OneAppAnswer {
  const OneAppAnswer();
}

/// It is the first: it runs, and hears of the later ones.
final class OneAppFirst extends OneAppAnswer {
  OneAppFirst._(this._release);

  factory OneAppFirst._heard(
    Stream<LinkChannel> seconds,
    Future<void> Function() release,
  ) {
    final first = OneAppFirst._(release);
    first._listening = seconds.listen(first._second, onError: (Object _) {});
    // A process may take long to end after the app did: a graphics driver's own clean-up can hold it for good.
    appLife.leaving.add(first.release);
    return first;
  }

  /// For `TestOneApp`.
  factory OneAppFirst.forTesting(Stream<SecondStart> starts) {
    final first = OneAppFirst._(() async {});
    starts.listen(first._give);
    return first;
  }

  final Future<void> Function() _release;
  final _me = InstanceInfo(id: _random(), name: '');
  StreamSubscription<LinkChannel>? _listening;
  Future<void>? _released;

  // Every later start that is linked, by its channel, with how its link is closed once it is there.
  final _links = <LinkChannel, Future<void> Function()>{};

  // What the app has taken while the later start is still to hear of it.
  final _taking = <Future<void>>{};

  // Before the app listens.
  final _waiting = <SecondStart>[];
  late final _starts = StreamController<SecondStart>(
    onListen: _deliver,
    onResume: _deliver,
  );

  // More at once are no person's.
  static const _mostOpen = 32;

  /// The later starts, each until it is taken or refused; one that comes before there is a listener waits for it, and is not here any more once
  /// it was withdrawn. A start may be asked for by any program of the same person: what it says is a wish and no permission.
  Stream<SecondStart> get starts => _starts.stream;

  /// Gives the place up while the app goes on, such as before it starts itself again. A start that is being taken is waited for, 2 seconds at
  /// most, so that it is done once; one that was not answered asks for the place again.
  Future<void> release() => _released ??= _letGo();

  Future<void> _letGo() async {
    if (_listening == null) return;
    await Future.wait(_taking)
        .timeout(const Duration(seconds: 2), onTimeout: () => const []);
    Future<void> closeAll() =>
        Future.wait([for (final close in _links.values.toList()) close()]);
    await closeAll();
    await _release();
    // Heard until here, since one that came to nobody would wait for its answer.
    await closeAll();
    unawaited(_listening?.cancel());
    appLife.leaving.remove(release);
    OneApp._held = false;
  }

  Future<void> _second(LinkChannel channel) async {
    if (_links.length >= _mostOpen) return channel.close();
    _links[channel] = channel.close;
    try {
      final link = await InstanceLink.connect(
        channel,
        me: _me,
        side: LinkSide.second,
        timeout: const Duration(seconds: 5),
      );
      _links[channel] = link.close;
      link.offers.listen(_offered);
      await link.ended;
    } on Object {
      // It went, or says something else.
    } finally {
      _links.remove(channel);
    }
  }

  void _offered(HandOverOffer offer) {
    final words = offer.kind == _kind ? unpackStart(offer.what) : null;
    if (words == null) return offer.refuse(_versionWord);
    if (_released != null || appLife.isEnding) {
      return offer.refuse(_quittingWord);
    }
    final start = SecondStart(
      args: words.args,
      folder: words.folder,
      token: words.token,
      take: () {
        final taking = offer.take(() async {});
        _taking.add(taking);
        unawaited(taking.whenComplete(() => _taking.remove(taking)));
        return offer.outcome;
      },
      refuse: offer.refuse,
    );
    unawaited(offer.outcome.then((_) => _waiting.remove(start)));
    _give(start);
  }

  void _give(SecondStart start) {
    _waiting.add(start);
    _deliver();
  }

  void _deliver() {
    while (_waiting.isNotEmpty && _starts.hasListener && !_starts.isPaused) {
      _starts.add(_waiting.removeAt(0));
    }
  }
}

/// The first has what this start was asked to do: this one ends (`exit(0)`), and showed nothing.
final class OneAppHandedOver extends OneAppAnswer {
  const OneAppHandedOver();
}

/// Another start has the place, and did not take what this one was asked to do. Tell the person; a second app beside it may do harm.
final class OneAppNotAnswering extends OneAppAnswer {
  const OneAppNotAnswering(this.why, [this.words]);

  final OneAppTrouble why;

  /// With [OneAppTrouble.refused], what the first says.
  final String? words;
}

enum OneAppTrouble {
  /// It runs and does not answer at all.
  hung,

  /// It runs and answers, and did not take this start in its time: half a minute, or a minute and the patience while it quits. The start is
  /// withdrawn, and the first will not do it later.
  busy,

  /// It runs with other rights than this start, more or fewer, such as an administrator's; or the place is another person's.
  otherRights,

  /// It is another version of the app, and does not know what this one says.
  otherVersion,

  /// The app refused: [OneAppNotAnswering.words].
  refused,

  /// There were too many arguments, or too long ones. The first heard of nothing.
  tooLong,
}

/// Nobody knows whether another one runs: a page, a phone, a Linux session without a folder for running programs. The app decides whether it goes
/// on.
final class OneAppUnguarded extends OneAppAnswer {
  const OneAppUnguarded(this.why);

  /// For a log.
  final String why;
}

/// What a later start was asked to do. It may be private: it is in no text of this object.
final class SecondStart {
  /// For caney and its tests.
  SecondStart({
    required this.args,
    required this.folder,
    required this._take,
    required this._refuse,
    this.token,
  });

  final List<String> args;

  /// The folder it was started in, for a path among [args] that is not whole.
  final String folder;

  /// Its activation token, for `MainWindowHandle.raise`, which takes it by itself once the start is taken.
  final String? token;

  final Future<bool> Function() _take;
  final void Function(String why) _refuse;
  bool _answered = false;

  /// The app will do it, and the later start ends. At once, before the work itself, and the work only where this answers true: false where the
  /// later start waits no more, or was answered already.
  Future<bool> take() async {
    if (_answered) return false;
    // One that is about to end keeps nobody from being the next.
    if (appLife.isEnding) {
      refuse(_quittingWord);
      return false;
    }
    _answered = true;
    if (!await _take()) return false;
    appLife.clicked(token);
    return true;
  }

  /// The app does not, and [why] is for the person there; 256 bytes at most.
  void refuse(String why) {
    if (_answered) return;
    _answered = true;
    _refuse(why);
  }
}
