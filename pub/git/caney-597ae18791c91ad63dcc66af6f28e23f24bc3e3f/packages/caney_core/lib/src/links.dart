import 'dart:math' as math;

/// What was measured of a link to a server: the wait before bytes arrive, the transfer speed, and when it was last
/// measured.
final class PlayerLink {
  const PlayerLink({
    required this.lag,
    required this.bitsPerSecond,
    required this.measured,
  });

  /// Median wait from asking to the first byte; null when no unheld piece has been seen.
  final Duration? lag;

  /// Transfer speed in bits per second over the union of active transfer stretches.
  final double bitsPerSecond;

  /// The `lastByte` of the newest piece in [bitsPerSecond]: the age of the speed, which a later [lag] does not renew.
  final DateTime measured;

  @override
  bool operator ==(Object other) =>
      other is PlayerLink &&
      other.lag == lag &&
      other.bitsPerSecond == bitsPerSecond &&
      other.measured == measured;

  @override
  int get hashCode => Object.hash(lag, bitsPerSecond, measured);

  @override
  String toString() =>
      'PlayerLink(lag: $lag, bitsPerSecond: $bitsPerSecond, measured: $measured)';
}

final class _SpeedPiece {
  const _SpeedPiece(this.firstUs, this.last, this.bytes);

  final int firstUs;
  final DateTime last;
  final int bytes;

  int get lastUs => last.microsecondsSinceEpoch;
}

final class _LagPiece {
  const _LagPiece(this.lastUs, this.waitUs);

  final int lastUs;
  final int waitUs;
}

/// Measures a link's speed and lag from the timing of finished pieces. No clock is read.
final class LinkMeasure {
  /// Starts with [begin] until pieces are measured; [begin] is outweighed as pieces arrive.
  LinkMeasure({PlayerLink? begin})
    : _begin =
          begin != null &&
              begin.bitsPerSecond.isFinite &&
              begin.bitsPerSecond > 0 &&
              (begin.lag == null || !begin.lag!.isNegative)
          ? begin
          : null;

  /// Number of newest pieces kept in each window: large enough that one odd piece does not turn the measure, small
  /// enough that a changed link settles within a few pieces.
  static const int _window = 8;

  /// Minimum transfer stretch (`lastByte - firstByte`) for a piece to count toward speed. Shorter stretches are
  /// dominated by cache hits, single-packet bursts, and browser event-loop jitter (1-4 ms). A piece that is here in less
  /// than this from the asking counts for nothing: it may never have come over the link.
  static const int _minStretchUs = 20000;

  final PlayerLink? _begin;
  final List<_SpeedPiece> _speedPieces = [];
  final List<_LagPiece> _lagPieces = [];

  /// Records one finished piece. Nonsense (non-positive bytes or backwards timestamps) is ignored.
  ///
  /// Set [serverWaited] when the server may have held the response to produce the piece; it still counts toward speed,
  /// not lag.
  void piece({
    required DateTime asked,
    required DateTime firstByte,
    required DateTime lastByte,
    required int bytes,
    bool serverWaited = false,
  }) {
    if (bytes <= 0) return;
    final askedUs = asked.microsecondsSinceEpoch;
    final firstUs = firstByte.microsecondsSinceEpoch;
    final lastUs = lastByte.microsecondsSinceEpoch;
    if (firstUs < askedUs || lastUs < firstUs) return;

    if (lastUs - askedUs < _minStretchUs) return;
    if (lastUs - firstUs >= _minStretchUs) {
      _insertSpeed(_SpeedPiece(firstUs, lastByte, bytes));
    }
    if (!serverWaited) _insertLag(_LagPiece(lastUs, firstUs - askedUs));
  }

  /// The current measurement, or null until speed is known.
  PlayerLink? get link {
    final begin = _begin;
    final speed = _speed();
    if (speed == null) return null;
    return PlayerLink(
      lag: _lag(),
      bitsPerSecond: speed,
      measured: _speedPieces.isEmpty ? begin!.measured : _speedPieces.last.last,
    );
  }

  void _insertSpeed(_SpeedPiece entry) {
    if (_speedPieces.length == _window &&
        entry.lastUs < _speedPieces.first.lastUs) {
      return;
    }
    var index = _speedPieces.length;
    while (index > 0 && _speedPieces[index - 1].lastUs > entry.lastUs) {
      index--;
    }
    _speedPieces.insert(index, entry);
    if (_speedPieces.length > _window) _speedPieces.removeAt(0);
  }

  void _insertLag(_LagPiece entry) {
    if (_lagPieces.length == _window &&
        entry.lastUs < _lagPieces.first.lastUs) {
      return;
    }
    var index = _lagPieces.length;
    while (index > 0 && _lagPieces[index - 1].lastUs > entry.lastUs) {
      index--;
    }
    _lagPieces.insert(index, entry);
    if (_lagPieces.length > _window) _lagPieces.removeAt(0);
  }

  double? _speed() {
    final count = _speedPieces.length;
    final begin = _begin;
    if (count == 0) return begin?.bitsPerSecond;

    var totalBytes = 0;
    final intervals =
        [for (final piece in _speedPieces) (piece.firstUs, piece.lastUs)]..sort(
          (a, b) => a.$1 != b.$1 ? a.$1.compareTo(b.$1) : a.$2.compareTo(b.$2),
        );

    for (final piece in _speedPieces) {
      totalBytes += piece.bytes;
    }

    var unionUs = 0;
    var start = intervals.first.$1;
    var end = intervals.first.$2;
    for (var i = 1; i < intervals.length; i++) {
      final (nextStart, nextEnd) = intervals[i];
      if (nextStart <= end) {
        if (nextEnd > end) end = nextEnd;
      } else {
        unionUs += end - start;
        start = nextStart;
        end = nextEnd;
      }
    }
    unionUs += end - start;

    final measured = totalBytes * 8e6 / unionUs;
    if (begin == null || count >= _window) return measured;
    // Scale-invariant geometric blend giving `begin` the weight of one piece until the window fills.
    return math.exp(
      (math.log(begin.bitsPerSecond) + count * math.log(measured)) /
          (count + 1),
    );
  }

  Duration? _lag() {
    if (_lagPieces.isEmpty) return _begin?.lag;
    final waits = [for (final piece in _lagPieces) piece.waitUs]..sort();
    final mid = waits.length ~/ 2;
    final medianUs = waits.length.isOdd
        ? waits[mid]
        : (waits[mid - 1] + waits[mid]) ~/ 2;
    return Duration(microseconds: medianUs);
  }
}

/// When one file of a page was asked for and arrived, and its bytes as they came over the link: 0 for one of a cache.
typedef LoadTiming = ({
  DateTime asked,
  DateTime firstByte,
  DateTime lastByte,
  int bytes,
});

/// The least that is read as a link's speed by [linkFromLoads]: less says as much of the server's own pace.
const int _leastLoaded = 1000000;

/// What a connection sends before its first answer: ten packets.
const int _firstWindow = 14600;

/// What the files a page loaded from one server say of the link to it, before anything was measured on purpose; null
/// where they say too little.
///
/// The speed is that of the stretch without a gap in which the most bytes came, files side by side counted once. A
/// young connection doubles its pace each round trip, so a stretch is read only where it lasted twice that long: the
/// link then carries at most twice what is said, and a fast link far away is not taken for a slow one. A load held
/// back by something else, as a stream of events is, is left out where files within its time show a link more than
/// twice as fast.
PlayerLink? linkFromLoads(Iterable<LoadTiming> loads) {
  final came = [
    for (final load in loads)
      if (load.bytes > 0 &&
          !load.firstByte.isBefore(load.asked) &&
          !load.lastByte.isBefore(load.firstByte))
        load,
  ]..sort((a, b) => a.firstByte.compareTo(b.firstByte));

  while (came.isNotEmpty) {
    final stretch = _fullest(came);
    final bytes = _bytesOf(stretch);
    if (bytes < _leastLoaded) return null;
    final begin = stretch.first.firstByte;
    final end = stretch.map((load) => load.lastByte).reduce(_later);
    final us = end.difference(begin).inMicroseconds;
    if (us < LinkMeasure._minStretchUs) return null;
    final perUs = bytes / us;
    if (stretch.any((load) => _paceWithin(load, stretch) > 2 * perUs)) {
      came.remove(stretch.reduce((a, b) => _lasted(b) > _lasted(a) ? b : a));
      continue;
    }
    final lag = came
        .map((load) => load.firstByte.difference(load.asked))
        .reduce((a, b) => b < a ? b : a);
    final trips = math.log(1 + bytes / _firstWindow) / math.ln2;
    if (us < 2 * trips * lag.inMicroseconds) return null;
    return PlayerLink(lag: lag, bitsPerSecond: perUs * 8e6, measured: end);
  }
  return null;
}

DateTime _later(DateTime a, DateTime b) => b.isAfter(a) ? b : a;

int _lasted(LoadTiming load) =>
    load.lastByte.difference(load.firstByte).inMicroseconds;

int _bytesOf(Iterable<LoadTiming> loads) =>
    loads.fold(0, (sum, load) => sum + load.bytes);

/// Of [came], by their first bytes, those of the stretch without a gap in which the most bytes came.
List<LoadTiming> _fullest(List<LoadTiming> came) {
  var fullest = <LoadTiming>[], stretch = <LoadTiming>[];
  var end = came.first.lastByte;
  for (final load in came) {
    if (load.firstByte.isAfter(end)) stretch = [];
    stretch.add(load);
    end = _later(end, load.lastByte);
    if (_bytesOf(stretch) > _bytesOf(fullest)) fullest = [...stretch];
  }
  return fullest;
}

/// The bytes a microsecond that wholly came within the time of [load], the least the link carried then; 0 where they
/// are too few to say, or came too quickly to be timed.
double _paceWithin(LoadTiming load, List<LoadTiming> stretch) {
  if (_lasted(load) < LinkMeasure._minStretchUs) return 0;
  final bytes = _bytesOf(
    stretch.where(
      (each) =>
          !each.firstByte.isBefore(load.firstByte) &&
          !each.lastByte.isAfter(load.lastByte),
    ),
  );
  return bytes < _leastLoaded ? 0 : bytes / _lasted(load);
}

/// The answer of [pieceLength]: a piece length that keeps up, or why there is none.
sealed class PieceLength {
  const PieceLength();
}

/// A piece length in whole fragments that keeps up with the link.
final class PieceOf extends PieceLength {
  const PieceOf(this.length);

  final Duration length;

  @override
  bool operator ==(Object other) => other is PieceOf && other.length == length;

  @override
  int get hashCode => length.hashCode;

  @override
  String toString() => 'PieceOf($length)';
}

/// No piece length within the bounds keeps up with the link at the requested share.
final class NoLengthKeepsUp extends PieceLength {
  const NoLengthKeepsUp();

  @override
  bool operator ==(Object other) => other is NoLengthKeepsUp;

  @override
  int get hashCode => runtimeType.hashCode;

  @override
  String toString() => 'NoLengthKeepsUp()';
}

/// Speed alone allows keeping up, but lag is unknown so the shortest piece length cannot be reckoned.
final class LagUnknown extends PieceLength {
  const LagUnknown();

  @override
  bool operator ==(Object other) => other is LagUnknown;

  @override
  int get hashCode => runtimeType.hashCode;

  @override
  String toString() => 'LagUnknown()';
}

/// The shortest piece length `L` in whole [fragment]s with `lag + L * bitrate / speed <= share * L`, not under
/// [least] and not over [most].
///
/// Returns [NoLengthKeepsUp] when `bitrate / speed >= share` or no whole-fragment length up to [most] keeps up
/// (checked before [LagUnknown]). Returns [LagUnknown] when [link.lag] is null and speed alone keeps up. Keeps
/// [inUse] unless the new length differs by more than one [fragment], provided [inUse] lies within `[least, most]` and
/// still satisfies `lag + L * bitrate / speed <= L`. Throws [ArgumentError] for invalid arguments.
PieceLength pieceLength({
  required PlayerLink link,
  required double bitrate,
  required Duration fragment,
  required Duration least,
  required Duration most,
  double share = 0.8,
  Duration? inUse,
}) {
  final speed = link.bitsPerSecond;
  if (!speed.isFinite || speed <= 0) {
    throw ArgumentError.value(
      speed,
      'link.bitsPerSecond',
      'must be finite and above 0',
    );
  }
  final lag = link.lag;
  if (lag != null && lag.isNegative) {
    throw ArgumentError.value(lag, 'link.lag', 'must not be negative');
  }
  if (!bitrate.isFinite || bitrate <= 0) {
    throw ArgumentError.value(bitrate, 'bitrate', 'must be finite and above 0');
  }
  if (fragment <= Duration.zero) {
    throw ArgumentError.value(fragment, 'fragment', 'must be above zero');
  }
  if (least <= Duration.zero) {
    throw ArgumentError.value(least, 'least', 'must be above zero');
  }
  if (most < least) {
    throw ArgumentError.value(most, 'most', 'must not be under least');
  }
  if (!share.isFinite || share <= 0 || share > 1) {
    throw ArgumentError.value(share, 'share', 'must be in (0, 1]');
  }
  if (inUse != null && inUse <= Duration.zero) {
    throw ArgumentError.value(inUse, 'inUse', 'must be above zero');
  }

  final ratio = bitrate / speed;
  if (ratio >= share) return const NoLengthKeepsUp();
  if (lag == null) return const LagUnknown();

  final fragUs = fragment.inMicroseconds;
  final leastUs = least.inMicroseconds;
  final mostUs = most.inMicroseconds;
  final lagUs = lag.inMicroseconds;

  final minCount = (leastUs + fragUs - 1) ~/ fragUs;
  final maxCount = mostUs ~/ fragUs;
  if (maxCount < minCount) return const NoLengthKeepsUp();

  bool withinShare(int lengthUs) =>
      lagUs * speed + lengthUs * bitrate <= share * lengthUs * speed;

  if (!withinShare(maxCount * fragUs)) return const NoLengthKeepsUp();

  final margin = share - ratio;
  final raw = lagUs / margin / fragUs;
  var count = !raw.isFinite || raw >= maxCount
      ? maxCount
      : math.max(minCount, raw.ceil());
  while (count > minCount && withinShare((count - 1) * fragUs)) {
    count--;
  }
  while (count <= maxCount && !withinShare(count * fragUs)) {
    count++;
  }
  if (count > maxCount) return const NoLengthKeepsUp();

  final chosen = Duration(microseconds: count * fragUs);
  if (inUse != null && inUse >= least && inUse <= most) {
    final inUseUs = inUse.inMicroseconds;
    final keepsUp = lagUs * speed + inUseUs * bitrate <= inUseUs * speed;
    if (keepsUp && (inUse - chosen).abs() <= fragment) {
      return PieceOf(inUse);
    }
  }
  return PieceOf(chosen);
}
