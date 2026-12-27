import 'package:flutter/services.dart';

import 'person_here.dart';
import 'system_person.dart';

/// macOS, through caney's plug-in (`macos/caney/Sources/caney/CaneyPresence.swift`) over the `caney/presence` channel: `idle` answers in
/// seconds, `listen` with the events that hold already, and the plug-in then calls `told` until `stop`.
final class MacPerson implements PersonSystem {
  static const _channel = MethodChannel('caney/presence');

  // Of the round of listening: what an earlier one left in the channel, a hot restart's too, is dropped.
  int _round = 0;

  Future<Duration?> _idle() async {
    final seconds = await _channel.invokeMethod<double>('idle');
    return seconds == null || !seconds.isFinite || seconds < 0
        ? null
        : Duration(microseconds: (seconds * 1e6).round());
  }

  @override
  Future<PersonHereReach> reach() async {
    // An app built without the plug-in throws here: it tells nothing.
    await _channel.invokeMethod<double>('idle');
    return const PersonHereReach(
      idle: IdleReach.computer,
      lock: true,
      sleep: true,
    );
  }

  @override
  Future<Duration?> untouchedFor() => _idle();

  @override
  Future<void> listen(void Function(PersonEvent event) tell) async {
    final round = _round = DateTime.now().microsecondsSinceEpoch;
    var locked = false, left = false;
    void session() =>
        tell(locked || left ? PersonEvent.locked : PersonEvent.unlocked);
    void heard(String event) {
      switch (event) {
        case 'locked':
          locked = true;
          session();
        case 'unlocked':
          locked = left = false;
          session();
        // Another person's sign-in is in front, and this one's again.
        case 'left':
          left = true;
          session();
        case 'returned':
          left = false;
          session();
        case 'sleeping':
          tell(PersonEvent.sleeping);
        case 'woke':
          tell(PersonEvent.woke);
      }
    }

    _channel.setMethodCallHandler((call) async {
      if (call.method != 'told') return;
      if (call.arguments case {'round': final int of, 'event': final String it}
          when of == round) {
        heard(it);
      }
    });
    final now = await _channel.invokeListMethod<String>('listen', round);
    now?.forEach(heard);
  }

  @override
  Future<void> stop() async {
    _channel.setMethodCallHandler(null);
    await _channel.invokeMethod<void>('stop', _round);
  }
}
