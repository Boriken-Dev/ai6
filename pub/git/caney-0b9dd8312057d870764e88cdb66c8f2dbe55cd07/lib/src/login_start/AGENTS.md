# The app started at sign-in

`package:caney/login_start.dart` (also in `caney.dart`): whether the app starts as this person signs in to the computer, on and off, and what the system says of it now.

```dart
final class LoginStart {
  LoginStart({required String app, required String name, String word = '--background'});
  Future<LoginStartState> state();
  Future<LoginStartState> set(bool on);           // what holds after
  Future<bool> begun(List<String> arguments);     // whether this start is the one at sign-in
}
enum LoginStartState { on, off, offByPerson, another, notHere }
```

```dart
final login = LoginStart(app: 'dev.example.notes', name: 'Notes');

Future<void> main(List<String> args) async {
  WidgetsFlutterBinding.ensureInitialized();
  final quiet = await login.begun(args);
  WindowsHost.run(const MyApp(), mainWindow: MainWindow(size: size, title: 'Notes', startShown: !quiet, closing: MainClosing.hides));
}
// in the settings, asked anew each time they are shown:
SettingsSwitch(title: 'Start when I sign in', value: state == LoginStartState.on, onChanged: change);   // null where offByPerson or notHere
```

- **Never on by itself**: call `set(true)` only as the person says so. It is for this person alone, and needs no rights.
- **`offByPerson` is told, never overridden**: the person turned the entry off in the Task Manager, in the desktop's settings or in macOS's "Login Items", or macOS waits for their word there. `set`
  changes nothing then; say where it is turned on again.
- **`set` answers what holds after.** `off` after `set(true)` is a system that did not take it: a folder that cannot be written, a policy, a path too long for Windows (260 characters with the word).
- **`another`** is an entry of this name for another program: an older copy, or one in another folder. So is one that is there and cannot be read. An app whose folder changes with its version calls `set(true)` again where it finds that; leave it alone in a
  copy that is only tried out.
- **`app` and `word` stay the same in every version**: `app` is the name of the entry. `name` is what a Linux desktop shows for it; Windows and macOS show the program's own. A word that a start does not know is one more argument to ignore.
- **A second start at sign-in** happens where the app runs already: hand it over (`lib/src/one_app/AGENTS.md`), and raise no window for a start with the word.
- With `startShown: false` an app needs its tray icon: `lib/src/windows/LIFE.md`.

## By system

| | |
| --- | --- |
| Windows | A value of the person's `Run` key; what the Task Manager says of it is read from beside it. `notHere` in a package (MSIX), whose manifest says it |
| Linux | `~/.config/autostart/APP.desktop` (`XDG_CONFIG_HOME`), written whole or not at all. KDE, GNOME and others read it; **sway and other small desktops read none by themselves**: it says `on` and nothing starts. An AppImage starts as such. `notHere` in a Flatpak or a Snap. An app that was only started from one of these is none itself |
| macOS | **Nobody signed in with it yet**; turned on, off and read on macOS 15.7. `SMAppService`, of macOS 13; `notHere` before. The app is started with no arguments, so the word is not there and `begun` asks the system: it needs caney's plug-in, and Flutter's binding |

## Tests

`TestLoginStart` (`package:caney/testing.dart`) stands in from when it is made until `dispose`; without one a test changes nothing for anybody, and all is `notHere`.

```dart
final system = TestLoginStart(state: LoginStartState.off);   // refuses: true, begun: true
addTearDown(system.dispose);
system.state = LoginStartState.offByPerson;                  // the person was in the Task Manager
```

What was run where: `tool/desktop_test/MEASURED.md`, "The start at sign-in".
