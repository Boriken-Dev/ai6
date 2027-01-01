# Whether the person is at the computer

`package:caney/person_here.dart` (also in `caney.dart`): how long nobody touched the computer, and that its screen was locked or it went to sleep.
For an app that locks itself, or that sends a notice to a person who left. It is no border of the system's: a program of the same person can read
the app's memory whether it has locked itself or not.

```dart
class WhenAway extends StatefulWidget {                        // one around the whole app
  const WhenAway({
    required Duration? after,                                  // without a touch, 5 seconds at least; null: a lock and a sleep alone
    required void Function(AwayReason reason) onAway,
    VoidCallback? onBack,
    required Widget child,
  });
}
enum AwayReason { untouched, locked, sleeping }

PersonHere get personHere;                                     // one for the app
abstract interface class PersonHere {                          // nothing here throws
  Future<Duration?> untouchedFor();                            // null: cannot tell
  Stream<PersonEvent> get events;                              // broadcast; each change once
  Future<PersonHereReach> reach();                             // what this system can tell now
}
enum PersonEvent { locked, unlocked, sleeping, woke }
final class PersonHereReach {
  const PersonHereReach({required IdleReach idle, required bool lock, required bool sleep});
  static const PersonHereReach nothing;
}
enum IdleReach { computer, app, none }                         // whose keys and pointer untouchedFor goes by

// package:caney/testing.dart, not in caney.dart
final class TestPersonHere {                                   // in place until dispose; one at a time
  TestPersonHere({PersonHereReach reach});                     // idle of the computer, lock and sleep
  PersonHereReach reach;
  void touch();                                                // in another program; the tester's own taps and keys count by themselves
  void tell(PersonEvent event);
  bool get listened;  void dispose();
}
```

```dart
WhenAway(
  after: const Duration(minutes: 5),
  onAway: (reason) => vault.lock(),                            // no onBack that unlocks it
  child: const MyApp(),
)
```

**Building a lock on it: lock in `onAway`, and never unlock in `onBack` alone.** `onBack` says that somebody is there, not who: the person proves themself
again, with the password or the passkey the lock is for.

## Rules

- **When it is told.** The person is away from a lock, a sleep, or `after` without a touch on. They are back at the unlocking or, while the screen is not
  locked, at the first touch after that. An unlocking is a touch and ends a sleep, and so does a touch from 5 seconds after the sleep was told, since a waking may
  never be told.
- `onAway` and `onBack` come in turn. Who is away already is not told away again: a lock after five minutes without a touch calls nothing.
- A touch in the app is told back at once, one in another program within 5 seconds (it is looked for every 5 seconds, only while away and not locked). No touch
  counts behind a lock: that is the password being typed.
- **`after` is 5 seconds at least** (an assertion): less is a pause of someone at work.
- The time goes by the clock on the wall as well: a computer that stood for as long as `after` is away as it wakes, even where the system tells of no sleep, and
  then back at the touch that comes after. A clock set forward by that much looks the same. One set back makes nothing later.
- **`IdleReach.app`: a person at work in another program looks away**, since only the app's own windows are heard. For an app that locks itself that errs on
  the safe side; one that sends notices should say so, or ask `AppWindows.of(context).attended` too. A hidden page or window is not away for being hidden.
- What cannot be told is null in `untouchedFor` and said by `reach`; there is never a number that was made up. With `IdleReach.none` the time never comes, and
  `WhenAway` still hears what lock and sleep there are.
- `sleeping` is told as the system announces it, usually before the sleep, but nothing waits for the app: what must be done by then may run after the wake.
- Nothing listens to the system or asks it while nobody listens here: `await subscription.cancel()` completes once the window, the thread and the
  connections of it are gone. `WhenAway` asks once in `after`, not every second; an answer that fails is asked for again after 5 seconds, then less and less
  often, and one that does not come is given up after 30 seconds. Whoever listens while the screen is locked hears `locked` first.
- **What the system refused is tried again** while somebody listens, after a second and longer each time up to a minute: Windows' registrations early at the sign-in, a D-Bus
  connection that broke (looked at once a minute) or was never there. A question does not hurry it. Until then `reach().lock` and `.sleep` are false. While nobody listens they say what the system can do.
- An error an app's `onAway` or `onBack` throws is reported as Flutter reports a callback's, and keeps no other from being told.
- No permission is asked for on any system, and nothing is logged.
- `flutter test` hears nothing of the computer: `personHere` can tell nothing there until a `TestPersonHere` is in place, which counts by the time of `pump`.

## What each system can tell

| System | Without a touch | Lock | Sleep | How |
| --- | --- | --- | --- | --- |
| Windows | the computer | yes | yes | `GetLastInputInfo`; a hidden window on a thread of its own hears the session's and the power's messages |
| macOS, **not run yet** | the computer | yes | yes | `CGEventSource`, which needs no permission for the time alone; `com.apple.screenIsLocked` and `screenIsUnlocked`, which Apple documents nowhere; `NSWorkspace` for the sleep and for another person's session in front |
| Linux, GNOME | the computer | yes | yes | Mutter's `IdleMonitor`, `org.gnome.ScreenSaver`, logind |
| Linux, X11 | the computer, with `libXss` | with a screen saver's service, or as logind is told | yes | `XScreenSaverQueryInfo`, `org.freedesktop.ScreenSaver`, logind |
| Linux, another Wayland desktop | the app | the same | yes | logind |
| A browser's page | the app: the page and its windows | no | no | the page's own key, pointer and wheel events |
| Android, iOS | no | no | no | |

- **Windows**: the time is the session's own, so in a remote desktop session it is that session's keys. Leaving a remote session, or another person's
  sign-in at the same computer, counts as `locked` and coming back as `unlocked`, whether Windows locks it or not.
- **Linux**: a lock that logind and the desktop both tell is one. On GNOME `locked` comes as the screen saver covers the screen, also where the settings have it
  ask for no password. Where neither a screen saver's service nor logind is told, as with a bare `swaylock`, `reach().lock` is false; a lock that
  logind does hear of is told all the same. A Wayland compositor's own count (`ext-idle-notify-v1`) is not used: it says that nobody is away while a film plays.
  The X server inside a Wayland session is not asked, as it hears the keys of X11's windows alone.
- **A page** cannot know that the screen was locked or the computer slept: a page that stood still may have been frozen by the browser, so nothing is
  told and the clock on the wall decides. Events made by a script do not count. **Keys and motions inside a frame (`<iframe>`) are not heard,
  one of the same site neither.** A pointer that is locked is heard by its movement. The browser's
  Idle Detection API would know of the whole computer and its lock, but it asks the person for a permission, and Firefox and Safari do not have it: caney does not use it.
- **macOS**: another person's session in front (fast user switching) counts as `locked`, also where the app started behind it, until this one is in front and
  unlocked.
- Of the app's own windows the time counts from the first question, or the first `WhenAway`: nothing was heard before.

What was tried where: `tool/desktop_test/MEASURED.md` and `tool/browser_test/MEASURED.md`, "Whether the person is there".

## Working on it

- `flutter test test/away_orders_test.dart test/when_away_test.dart test/person_*_test.dart`. The Windows one posts its messages to its own hidden window: it locks
  nothing, makes no input and never puts the computer to sleep. A real lock on Windows, by a person: `tool/desktop_test/person.ps1`. Linux with real buses: `tool/desktop_test/check_linux.sh --only person`. Browsers: `tool/browser_test/person_here.mjs`.
- The tick count of Windows starts again every 49.7 days: `ticksSince` is the only place that subtracts two of them.
- The rule is `AwayRule` (`away_rule.dart`), with no clock, timer or question of its own; `AwayWatch` brings it what is known and when; `WhenAway` only holds that.
  `test/away_orders_test.dart` plays every order of five events and touches, and long ones by chance, and judges each step by an account of its own, which
  can be wrong too: an order that matters has a test by its name as well.
- `lib/input.dart` needs the app's own touches alone: `appTouches` is in `flutter_touches.dart` and `browser_touches.dart`, away from what any system needs.
- A system's count may leave out how long the computer slept: `SteadyTime.touch` says when a touch was at the earliest and the latest.
- A system's part is a `PersonSystem` (`system_person.dart`), which may tell twice and throw: `SystemPersonHere` tells once and contains it.
