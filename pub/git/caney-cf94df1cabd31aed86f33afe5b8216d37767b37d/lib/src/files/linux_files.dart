import 'dart:async';
import 'dart:convert';
import 'dart:io' show Platform;
import 'dart:ui' show Offset;

import 'package:flutter/foundation.dart';

import 'desktop_hub.dart';
import 'pasted_picture.dart';
import 'rules.dart';
import 'window_file.dart';

// Drops and pastes on Linux, in GTK 3: each view that has an area is a drag destination whose signals come to Dart on GTK's
// thread, where Flutter runs Dart; the clipboard answers later, so a paste key that may carry files is held while it is read.

/// GDK's drag actions (`GdkDragAction`).
const gdkActionCopy = 2, gdkActionMove = 4, gdkActionLink = 8;

/// What [LinuxGtk.listen] answers: the view listens, or another made it a drag destination already (it is left alone).
const linuxListening = 0, linuxTaken = 1;

/// The targets of files: their addresses, and what a file manager puts beside them.
const linuxUriList = 'text/uri-list';
const linuxCopiedFiles = 'x-special/gnome-copied-files';
const _portalTypes = {
  'application/vnd.portal.filetransfer',
  'application/vnd.portal.files',
};

/// The text targets a paste reads, in order of preference.
const linuxTextTargets = [
  'UTF8_STRING',
  'text/plain;charset=utf-8',
  'text/plain',
];

/// The picture targets a paste reads, in order of preference: a PNG as it is, the rest made into one by GDK's pixbuf loaders.
const linuxPictureTargets = [
  'image/png',
  'image/bmp',
  'image/x-bmp',
  'image/tiff',
  'image/jpeg',
  'image/gif',
  'image/webp',
];

/// What GTK tells of drags over one view. Points are the view's own, in logical pixels; times are the events' own.
abstract interface class LinuxDragEvents {
  /// `drag-motion`: the first one of a drag is its entry.
  void motion(int context, int x, int y, int time);

  /// `drag-leave`, also told just before `drag-drop`.
  void leave(int context, int time);

  /// `drag-drop`.
  void drop(int context, int x, int y, int time);

  /// `drag-data-received`: the `text/uri-list` asked for, or null when none came.
  void received(int context, Uint8List? data, int time);

  /// The view is being destroyed; GTK has let go of its signals.
  void destroyed();
}

/// What GTK asks of the app while the clipboard holds what it put there.
abstract interface class LinuxOwner {
  /// A program asks for [target]: true holds its [request] until [LinuxSelection.resume] or [LinuxSelection.forget].
  bool holds(String target, int request);

  /// The bytes of [target], null for none.
  Uint8List? dataOf(String target);

  /// The clipboard holds something else now.
  void lost();
}

/// The GTK calls that read the clipboard.
abstract interface class LinuxClipboardReads {
  /// Calls [changed] each time the clipboard changes owner; each call adds a listener.
  void watchClipboard(void Function() changed);

  /// Reads the clipboard's targets; null when nothing answered.
  void readClipboardTargets(void Function(List<String>? targets) answer);

  /// Reads the clipboard's [target]; null when nothing answered.
  void readClipboard(String target, void Function(Uint8List? data) answer);

  /// Makes a PNG of a picture GDK's loaders read, or null; it runs in another isolate, so it holds nothing of this one.
  Uint8List? Function(Uint8List picture) get pngOf;
}

/// The GTK calls of a clipboard that is written too.
abstract interface class LinuxSelection implements LinuxClipboardReads {
  /// Whether the clipboard holds what this process put there.
  bool get ownsClipboard;

  /// Whether a window that gets the keyboard is told of the clipboard as if it had changed: on Wayland.
  bool get tellsWithKeyboard;

  /// Whether the system takes a program's clipboard now: on Wayland only while a window of the app has the keyboard.
  bool get mayUseClipboard;

  /// Whether [mayUseClipboard] is about to be true: the keyboard is on its way to a window of the app, as from another one of its own.
  bool get keyboardComes;

  /// Puts [targets] on the clipboard, whose contents [owner] gives; false when the clipboard is not to be had.
  bool own(List<String> targets, LinuxOwner owner);

  /// Gives GTK a [request] again that was held.
  void resume(int request);

  /// Lets go of a [request] that was held, of contents that are gone.
  void forget(int request);
}

/// The GTK calls the drops and pastes make: over `dart:ffi` in an app, stand-ins in tests.
abstract interface class LinuxGtk implements LinuxClipboardReads {
  /// Whether this isolate runs on the thread of GTK's main loop.
  bool get onMainThread;

  /// The `FlView` of the view [viewId] of this engine, as an address, or 0.
  int viewOf(int viewId);

  /// Makes [view] a drag destination that tells [events]: [linuxListening] or [linuxTaken].
  int listen(int view, LinuxDragEvents events);

  /// Makes [view] no drag destination; it tells nothing more.
  void stop(int view);

  /// The targets the drag [context] offers.
  List<String> targets(int context);

  /// The source's `GdkDragAction` bits.
  int actions(int context);

  /// Asks for the drag's `text/uri-list`, which comes to [LinuxDragEvents.received].
  void askDragData(int view, int context, int time);

  /// Answers a motion with a `GdkDragAction`, 0 for none.
  void status(int context, int action, int time);

  /// Ends a drop, taken or not.
  void finish(int context, bool success, int time);
}

/// The paths of the files of this machine in a `text/uri-list` (RFC 2483): `file` addresses with no host, `localhost` or
/// [hostName]; other addresses, an escaped `/` or zero, and a fragment are left out. Percent-encoded bytes that are not UTF-8 read
/// as U+FFFD.
List<String> linuxPathsOfUriList(Uint8List bytes, {String? hostName}) {
  final host = hostName ?? Platform.localHostname;
  final paths = <String>[];
  for (final line in latin1.decode(bytes).split(RegExp(r'\r\n|\r|\n'))) {
    final address = line.trim();
    if (address.isEmpty || address.startsWith('#')) continue;
    final path = _localPath(address, host);
    if (path != null) paths.add(path);
  }
  return paths;
}

/// The paths of `x-special/gnome-copied-files`: `copy` or `cut`, then a `text/uri-list`.
List<String> linuxPathsOfCopiedFiles(Uint8List bytes, {String? hostName}) {
  final end = bytes.indexOf(0x0A);
  if (end < 0) return const [];
  return linuxPathsOfUriList(
    Uint8List.sublistView(bytes, end + 1),
    hostName: hostName,
  );
}

// The path of a file address of this machine, as GLib's g_filename_from_uri reads it, or null.
String? _localPath(String address, String host) {
  if (address.length < 5 || address.substring(0, 5).toLowerCase() != 'file:') {
    return null;
  }
  var rest = address.substring(5);
  if (rest.startsWith('//')) {
    final slash = rest.indexOf('/', 2);
    if (slash < 0) return null;
    final named = rest.substring(2, slash).toLowerCase();
    if (named.isNotEmpty &&
        named != 'localhost' &&
        named != host.toLowerCase()) {
      return null;
    }
    rest = rest.substring(slash);
  }
  if (!rest.startsWith('/') || rest.contains('#')) return null;
  final out = <int>[];
  for (var at = 0; at < rest.length; at++) {
    final unit = rest.codeUnitAt(at);
    if (unit != 0x25) {
      out.add(unit);
      continue;
    }
    if (at + 2 >= rest.length) return null;
    final byte = int.tryParse(rest.substring(at + 1, at + 3), radix: 16);
    if (byte == null || byte == 0 || byte == 0x2F) return null;
    out.add(byte);
    at += 2;
  }
  return utf8.decode(out, allowMalformed: true);
}

/// The drag destinations of a Linux app, one for each view that has an area.
final class LinuxDropSystem implements DropSystem {
  LinuxDropSystem(this.gtk, {this.hostName, void Function(String message)? say})
    : _say = say ?? debugPrint;

  final LinuxGtk gtk;

  /// This machine's name in file addresses; null reads `Platform.localHostname`.
  final String? hostName;
  final void Function(String message) _say;
  final _views = <int, _ViewDrags>{};
  bool _toldPortal = false;

  @override
  int windowOf(int viewId) => gtk.viewOf(viewId);

  @override
  bool onWindowThread(int window) => gtk.onMainThread;

  @override
  int register(int window, DropSink sink) {
    final drags = _ViewDrags(this, window, sink);
    if (gtk.listen(window, drags) == linuxTaken) {
      return dragDropAlreadyRegistered;
    }
    _views[window] = drags;
    return 0;
  }

  @override
  String failure(int result) => 'GTK did not take the view';

  @override
  void revoke(int window) {
    final drags = _views.remove(window);
    if (drags == null) return;
    drags.gone = true;
    gtk.stop(window);
  }

  // GTK's points are logical pixels of the widget, the view's own.
  @override
  Offset toView(int window, int x, int y) => Offset(x.toDouble(), y.toDouble());

  List<String> _pathsOf(Uint8List? data) =>
      data == null ? const [] : linuxPathsOfUriList(data, hostName: hostName);

  void _tellPortal() {
    if (_toldPortal) return;
    _toldPortal = true;
    _say(
      'caney: files a source offers only through the desktop portal (application/vnd.portal.filetransfer) are not taken: a '
      'drop takes text/uri-list.',
    );
  }
}

final class _Paths implements DropData {
  const _Paths(this.paths);

  @override
  final List<String> paths;

  @override
  bool get hasFiles => paths.isNotEmpty;
}

const _noPaths = _Paths([]);

/// One drag over one view: its addresses are asked for at the first motion, and the motion is answered when they come.
///
/// GTK 3 on Wayland keeps one drop context for every drag of a device, so a motion after a leave may be another drag through
/// the same context: its addresses are asked for again, and an answer still due to the earlier one is passed over. A drop
/// follows its own leave, and keeps the addresses.
final class _ViewDrags implements LinuxDragEvents {
  _ViewDrags(this.system, this.view, this.sink);

  final LinuxDropSystem system;
  final int view;
  final DropSink sink;
  bool gone = false;

  int? _context;
  _Paths? _data;
  bool _entered = false;
  bool _left = false;
  int _x = 0, _y = 0, _time = 0;
  ({int x, int y, int time})? _dropping;

  // The answers still due, by context: GTK gives one for each asking, an empty one when the source does not answer in time.
  final _due = <int, int>{};

  LinuxGtk get _gtk => system.gtk;

  int _allowed(int context) {
    final actions = _gtk.actions(context);
    return (actions & gdkActionCopy != 0 ? dropEffectCopy : 0) |
        (actions & gdkActionMove != 0 ? 2 : 0) |
        (actions & gdkActionLink != 0 ? 4 : 0);
  }

  static int _action(int effect) =>
      effect & dropEffectCopy != 0 ? gdkActionCopy : 0;

  // A new drag: its addresses are asked for when it offers them; otherwise it carries no files.
  void _begin(int context, int time) {
    _context = context;
    _data = null;
    _entered = false;
    _left = false;
    _dropping = null;
    final targets = _gtk.targets(context);
    if (targets.contains(linuxUriList)) {
      _due[context] = (_due[context] ?? 0) + 1;
      _gtk.askDragData(view, context, time);
      return;
    }
    if (targets.any(_portalTypes.contains)) system._tellPortal();
    _data = _noPaths;
  }

  int _enter(int context, int x, int y) {
    _entered = true;
    return sink.enter(_data!, x, y, _allowed(context));
  }

  @override
  void motion(int context, int x, int y, int time) {
    if (gone) return;
    if (context != _context || _left) _begin(context, time);
    _x = x;
    _y = y;
    _time = time;
    if (_data == null) return;
    final effect = _entered
        ? sink.over(x, y, _allowed(context))
        : _enter(context, x, y);
    _gtk.status(context, _action(effect), time);
  }

  @override
  void received(int context, Uint8List? data, int time) {
    final due = (_due.remove(context) ?? 1) - 1;
    if (due > 0) _due[context] = due;
    if (gone || context != _context || _data != null || due > 0) return;
    _data = _Paths(system._pathsOf(data));
    final dropping = _dropping;
    if (dropping != null) {
      _finishDrop(context, dropping.x, dropping.y, dropping.time);
      return;
    }
    if (_left) return;
    _gtk.status(context, _action(_enter(context, _x, _y)), _time);
  }

  @override
  void leave(int context, int time) {
    if (gone || context != _context) return;
    _left = true;
    if (!_entered) return;
    _entered = false;
    sink.leave();
  }

  @override
  void drop(int context, int x, int y, int time) {
    if (gone) return;
    if (context != _context) _begin(context, time);
    if (_data == null) {
      _dropping = (x: x, y: y, time: time);
      return;
    }
    _finishDrop(context, x, y, time);
  }

  // The app's onFiles may destroy the view inside the drop: GTK keeps the context until the drop is finished.
  void _finishDrop(int context, int x, int y, int time) {
    final data = _data!;
    _context = null;
    _data = null;
    _entered = false;
    _dropping = null;
    final effect = sink.drop(data, x, y, _allowed(context));
    _gtk.finish(context, effect & dropEffectCopy != 0, time);
  }

  @override
  void destroyed() {
    if (gone) return;
    gone = true;
    system._views.remove(view);
    sink.closing();
  }
}

/// Reads the clipboard for a paste, which on Linux answers later: files (`x-special/gnome-copied-files`, else `text/uri-list`),
/// else a picture ([linuxPictureTargets]), and whether there is text. What the clipboard offers is kept as it changes, so a paste
/// of text alone is let go at once.
final class LinuxClipboard implements LaterClipboardReader {
  LinuxClipboard(this.gtk, {this.filesOf = desktopFilesOf, this.hostName}) {
    gtk.watchClipboard(_changed);
    _changed();
  }

  final LinuxGtk gtk;
  final List<WindowFile> Function(List<String> paths) filesOf;

  /// This machine's name in file addresses; null reads `Platform.localHostname`.
  final String? hostName;

  /// How long a paste waits for the clipboard before the key goes on to the field.
  static const patience = Duration(seconds: 3);

  List<String>? _targets;
  int _asked = 0;

  void _changed() {
    final asked = ++_asked;
    _targets = null;
    gtk.readClipboardTargets((targets) {
      if (asked == _asked) _targets = targets ?? const [];
    });
  }

  static bool _mayGive(List<String> targets) =>
      targets.contains(linuxCopiedFiles) ||
      targets.contains(linuxUriList) ||
      targets.any(linuxPictureTargets.contains);

  @override
  ClipContents? read({required bool withText}) => null;

  @override
  bool get mayHoldFiles {
    final targets = _targets;
    return targets == null || _mayGive(targets);
  }

  Future<T?> _read<T>(void Function(void Function(T?) answer) ask) {
    final done = Completer<T?>();
    ask((value) {
      if (!done.isCompleted) done.complete(value);
    });
    return done.future;
  }

  Future<Uint8List?> _readTarget(String target) =>
      _read<Uint8List>((answer) => gtk.readClipboard(target, answer));

  @override
  Future<ClipContents?> readLater({required bool withText}) =>
      _readAll(withText: withText).timeout(patience, onTimeout: () => null);

  Future<ClipContents?> _readAll({required bool withText}) async {
    final targets = await _read<List<String>>(gtk.readClipboardTargets);
    if (targets == null) return null;
    _targets = targets;
    if (!_mayGive(targets)) {
      return (
        hasText: targets.any(linuxTextTargets.contains),
        hasFiles: false,
        files: const <WindowFile>[],
      );
    }
    var paths = const <String>[];
    if (targets.contains(linuxCopiedFiles)) {
      final data = await _readTarget(linuxCopiedFiles);
      if (data != null) {
        paths = linuxPathsOfCopiedFiles(data, hostName: hostName);
      }
    } else if (targets.contains(linuxUriList)) {
      final data = await _readTarget(linuxUriList);
      if (data != null) paths = linuxPathsOfUriList(data, hostName: hostName);
    }
    final textTarget = linuxTextTargets.where(targets.contains).firstOrNull;
    var hasText = false;
    if (textTarget != null) {
      final data = await _readTarget(textTarget);
      final text = data == null ? '' : utf8.decode(data, allowMalformed: true);
      hasText =
          text.isNotEmpty && !(paths.isNotEmpty && textNamesFiles(text, paths));
    }
    if (paths.isNotEmpty) {
      return (
        hasText: hasText,
        hasFiles: true,
        files: hasText && !withText ? const <WindowFile>[] : filesOf(paths),
      );
    }
    final pictureTarget = linuxPictureTargets
        .where(targets.contains)
        .firstOrNull;
    if (pictureTarget == null) {
      return (hasText: hasText, hasFiles: false, files: const <WindowFile>[]);
    }
    if (hasText && !withText) {
      return (hasText: true, hasFiles: true, files: const <WindowFile>[]);
    }
    final picture = await _readTarget(pictureTarget);
    if (picture == null || picture.isEmpty) {
      return (hasText: hasText, hasFiles: false, files: const <WindowFile>[]);
    }
    return (
      hasText: hasText,
      hasFiles: true,
      files: [
        pictureTarget == 'image/png'
            ? PastedPicture.png(picture)
            : PastedPicture.converted(picture, gtk.pngOf),
      ],
    );
  }
}
