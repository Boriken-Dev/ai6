import 'package:caney/windows.dart' show LayoutStore;
import 'package:shared_preferences/shared_preferences.dart';

/// Keeps the size and place of the app's windows, and which were open, in this computer's
/// preferences. A window is known there by its title and the IDs of what it shows.
class WindowStore implements LayoutStore {
  const WindowStore();

  static const key = 'oo.windows';

  @override
  Future<String?> read() async =>
      (await SharedPreferences.getInstance()).getString(key);

  @override
  Future<void> write(String text) async {
    final preferences = await SharedPreferences.getInstance();
    if (!await preferences.setString(key, text)) {
      throw StateError('The windows were not kept.');
    }
  }
}
