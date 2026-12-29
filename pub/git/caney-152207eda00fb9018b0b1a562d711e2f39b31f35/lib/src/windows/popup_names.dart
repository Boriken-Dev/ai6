import 'dart:math';

/// The names of one page's pop-ups: a random part, made once for the page, then a number. A page that another page opened cannot
/// guess a name and be handed a window by `window.open`.
final class PopupNames {
  PopupNames([Random? random])
    : _prefix = _randomPart(random ?? Random.secure());

  final String _prefix;
  var _next = 0;

  String next() => 'caney-window-$_prefix-${_next++}';

  static String _randomPart(Random random) => [
    for (var part = 0; part < 4; part++)
      random.nextInt(0x100000000).toRadixString(16).padLeft(8, '0'),
  ].join();
}
