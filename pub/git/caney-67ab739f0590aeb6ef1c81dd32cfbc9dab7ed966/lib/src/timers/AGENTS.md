# Waits of any length

`package:caney/timers.dart` (also in `caney.dart`). Both are a `Timer`: `cancel`, `isActive`, `tick` (0, and 1 once it has ended; 0 still for one called off). The callback
never runs inside the call that makes one, for a time of nothing or less too.

```dart
ClockTimer(Duration time, void Function() then);        // by the time of day: ends `time` from now
ClockTimer.until(DateTime moment, void Function() then);
LongTimer(Duration time, void Function() then);         // by elapsed time, as a Timer
```

```dart
ClockTimer.until(session.expires, signOut)              // a moment: a sign-in that ends, a reminder, a secret that goes
LongTimer(const Duration(days: 30), checkAgain)         // a length of time the app has been running
```

- **A browser's timer counts to about 24.8 days** and ends a longer one at once, so a plain `Timer` of a month fires now.
  Either of these waits it.
- **By the time of day** (`ClockTimer`): the time the computer slept counts, and it ends within two seconds of the waking. It
  looks every two seconds. A clock set forward ends it sooner; one set back does not lengthen it, `until` too: it then ends
  before the clock shows the moment.
- **By elapsed time** (`LongTimer`): as a `Timer`, in turns of 20 days. A sleep is counted or not as the system's timers do.
- Neither runs while the app is not there: what must happen with the app closed is kept and looked at as it starts.
- In a widget test `pump(duration)` ends both.
