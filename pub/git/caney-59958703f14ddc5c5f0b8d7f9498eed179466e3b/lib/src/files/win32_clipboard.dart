import 'dart:async';
import 'dart:isolate';
import 'dart:typed_data';

import 'clipboard.dart';
import 'clipboard_system.dart';
import 'clipboard_types.dart';
import 'desktop_hub.dart' show desktopFilesOf;
import 'dib_png.dart';
import 'hdrop.dart';
import 'secret_clearing.dart';
import 'win32_clipboard_owner.dart';
import 'win32_clipboard_thread.dart';
import 'win32_formats.dart';

/// The calls a read of every kind makes beside those of a paste.
abstract interface class WholeClipboardCalls implements ClipboardCalls {
  /// `OpenClipboard` for no window, on another thread than the app's: that one is then free to fetch what the app itself promised.
  bool openAway();

  /// Whether the program whose contents are there answers within half a second: one that hangs would hold `GetClipboardData` up, and the
  /// end of the app with it.
  bool get ownerAnswers;

  /// `GetClipboardSequenceNumber`: another one after each change.
  int get sequence;

  /// The number of the registered format [name].
  int named(String name);

  /// The bytes of the open clipboard's [format], 0 for none.
  int size(int format);

  /// The window that put the contents there, 0 for none.
  int get owner;

  /// `EmptyClipboard`, of the open clipboard.
  bool empty();
}

/// What was read of the clipboard, a picture as a PNG; null when another program held it open, or the one that copied hangs.
typedef ReadBlocks = ({
  bool isPrivate,
  Map<ClipKind, Uint8List> blocks,
  Set<ClipKind> tooLarge,
});

/// Reads the clipboard with [calls], away from the app's thread. A program that is slow to give what it promised holds this call up.
ReadBlocks? readBlocks(WholeClipboardCalls calls, ClipboardQuery query) {
  if (!calls.ownerAnswers || !openClipboard(calls, calls.openAway)) return null;
  final tooLarge = <ClipKind>{};
  final blocks = <ClipKind, Uint8List>{};
  final bool isPrivate;
  var bitmap = false;
  try {
    isPrivate = privateOnWindows(
      named: calls.named,
      available: calls.available,
      firstWord: (format) {
        final block = calls.data(format);
        return block == null || block.length < 4
            ? null
            : ByteData.sublistView(block).getUint32(0, Endian.little);
      },
      open: () => true,
      close: () {},
    );
    if (!isPrivate || query.alsoPrivate) {
      for (final kind in query.kinds) {
        for (final format in formatsOf(kind, calls.named)) {
          if (!calls.available(format)) continue;
          if (calls.size(format) > query.maxBytes) {
            tooLarge.add(kind);
            continue;
          }
          final block = calls.data(format);
          if (block == null || block.isEmpty) continue;
          final isBitmap = format == cfDib || format == cfDibV5;
          if (isBitmap && !dibReadable(block)) continue;
          if (isBitmap && dibPixels(block) > mostPixels) {
            tooLarge.add(kind);
            continue;
          }
          bitmap |= isBitmap;
          blocks[kind] = block;
          tooLarge.remove(kind);
          break;
        }
      }
    }
  } finally {
    calls.close();
  }
  if (bitmap) {
    final png = pngOfDib(blocks.remove(ClipKind.picture)!);
    if (png != null) blocks[ClipKind.picture] = png;
  }
  return (isPrivate: isPrivate, blocks: blocks, tooLarge: tooLarge);
}

/// [readBlocks] in an isolate of its own, so that the app goes on meanwhile.
Future<ReadBlocks?> readBlocksAway(
  WholeClipboardCalls calls,
  ClipboardQuery query,
) => Isolate.run(
  () => readBlocks(calls, query),
  debugName: 'caney clipboard read',
);

/// The clipboard of Windows.
///
/// What the app puts there belongs to a window of a second thread, the clipboard's: it answers a program that pastes contents still to be
/// fetched while the app fetches them, and still answers when the app hangs.
final class Win32Clipboard extends ClipboardSystem {
  Win32Clipboard(
    this.calls, {
    this.start = startClipboardThread,
    this.readAway = readBlocksAway,
  });

  final WholeClipboardCalls calls;
  final StartClipboardThread start;
  final Future<ReadBlocks?> Function(
    WholeClipboardCalls calls,
    ClipboardQuery query,
  )
  readAway;

  ClipboardThread? _thread;
  Future<ClipboardThread?>? _starting;
  void Function(ClipboardNews?)? _told;

  // The offers on the clipboard or on their way there, by the number of their write: a paste may still ask for the one that goes.
  final _offers = <int, ClipboardOffer>{};
  int _generation = 0;

  // The app's last write while it is on the clipboard, with the clipboard's number then: its contents outlive the thread and its window.
  ({ClipboardOffer offer, int? number})? _last;

  // Tells the secret copied last where it is.
  void Function(SecretPlace place)? _onPlace;

  // Writes that fetch or convert: a thread that ended under one would look like another program's change.
  int _busy = 0;

  // Whether the thread has told of a change: one that ends without that is not started again by itself.
  bool _worked = false;

  @override
  bool get tells => true;

  @override
  Set<ClipKind> get neverTaken => const {};

  @override
  LaterContents get later => LaterContents.pasted;

  @override
  ClipboardOffer? get held {
    final window = _thread?.window;
    return _offers.isEmpty || window == null || calls.owner != window
        ? null
        : _offers.values.last;
  }

  @override
  set onChange(void Function(ClipboardNews? news)? told) {
    _told = told;
    if (told == null) {
      _thread?.watch(false);
      _rest();
      return;
    }
    if (_thread case final thread?) {
      thread.watch(true);
    } else {
      unawaited(_started());
    }
  }

  Future<ClipboardThread?> _started() => _starting ??= _start();

  Future<ClipboardThread?> _start() async {
    ClipboardThread? thread;
    try {
      thread = await start(
        onNews: (news) {
          _worked = true;
          _told?.call(news);
        },
        onRender: (generation, format) async => switch (_offers[generation]) {
          final offer? => _bytes(offer, format),
          null => null,
        },
        onLost: _drop,
        onGone: _gone,
      );
    } catch (error, stack) {
      reportClipboardError(
        error,
        stack,
        'while starting the clipboard\'s thread',
      );
    }
    _thread = thread;
    if (thread == null) {
      _starting = null;
    } else if (_told != null) {
      thread.watch(true);
    } else {
      // Nobody may want it any more.
      _rest();
    }
    return thread;
  }

  // The thread ended by itself, and what it promised with it.
  void _gone() {
    _thread = null;
    _starting = null;
    if (_last case (offer: _, number: null)) _onPlace?.call(SecretPlace.stays);
    _offers.clear();
    if (_told == null || !_worked) return;
    _worked = false;
    unawaited(_started());
  }

  void _drop(int generation) {
    final offer = _offers.remove(generation);
    if (identical(offer, _last?.offer)) _last = null;
    _rest();
  }

  // The thread goes when nothing is watched and nothing on the clipboard is the app's; one that still starts, once it is there.
  void _rest() {
    final thread = _thread;
    if (thread == null || _told != null || _offers.isNotEmpty || _busy > 0) {
      return;
    }
    thread.end();
    _thread = null;
    _starting = null;
  }

  @override
  Future<ClipboardNote> noteChanges() async {
    final before = calls.sequence;
    _busy++;
    return ClipboardNote(
      () async => calls.sequence != before && calls.owner != _thread?.window,
      end: _idle,
    );
  }

  void _idle() {
    _busy--;
    // A write that comes next in the same turn needs the thread again.
    scheduleMicrotask(_rest);
  }

  @override
  SecretClearing Function({required bool written}) follow(
    void Function(SecretPlace place) onPlace,
  ) => ({required written}) {
    if (written) _onPlace = onPlace;
    return SecretClearing.onTime;
  };

  @override
  Future<bool> takeBack(ClipboardOffer? written, {bool asked = false}) async {
    for (final MapEntry(key: generation, value: offer) in _offers.entries) {
      if (identical(offer, written)) {
        return await _thread?.clear(generation) ?? false;
      }
    }
    return written != null && _emptied(written);
  }

  @override
  void Function(ClipboardOffer written) get takeBackAtOnce => _emptied;

  // Whether [written] is off the clipboard, which this thread empties while the number is the one of its write.
  bool _emptied(ClipboardOffer written) {
    final last = _last;
    if (last == null || !identical(last.offer, written)) return true;
    if (last.number == null || !openClipboard(calls, calls.openAway)) {
      return false;
    }
    try {
      // Nobody else changes it while it is open.
      if (calls.sequence == last.number && !calls.empty()) return false;
    } finally {
      calls.close();
    }
    _last = null;
    return true;
  }

  @override
  Future<bool> write(ClipboardOffer offer) async {
    _busy++;
    try {
      return await _write(offer);
    } finally {
      _busy--;
      _rest();
    }
  }

  Future<bool> _write(ClipboardOffer offer) async {
    // Both are taken before anything is awaited: what is copied while a picture is converted is newer, and stays.
    final generation = ++_generation;
    final before = calls.sequence;
    bool passed() =>
        generation != _generation ||
        (calls.sequence != before && calls.owner != _thread?.window);
    final formats = <(int, Uint8List?)>[];
    // HTML before text: a program that looks for the first it knows takes the richer one.
    for (final kind in const [
      ClipKind.files,
      ClipKind.html,
      ClipKind.text,
      ClipKind.picture,
    ]) {
      final value = offer[kind];
      if (value == null) continue;
      for (final format in formatsOf(kind, calls.named)) {
        // Windows makes a CF_DIB of a CF_DIBV5 itself.
        if (format == cfDib) continue;
        if (value.fetch != null) {
          formats.add((format, null));
        } else if (await _bytes(offer, format) case final bytes?) {
          formats.add((format, bytes));
        }
      }
    }
    if (formats.isEmpty) return false;
    if (offer.isPrivate) {
      formats.add((calls.named(excludeFromMonitors), Uint8List(4)));
    }
    if (offer.isPrivate || offer.later.isNotEmpty) {
      // The clipboard's history would fetch everything as it comes.
      final no = Uint8List(4);
      formats
        ..add((calls.named(mayBeInHistory), no))
        ..add((calls.named(mayBeUploaded), no));
    }
    if (passed()) return false;
    _offers[generation] = offer;
    final thread = await _started();
    if (thread != null &&
        !passed() &&
        await thread.write(generation, formats, since: before)) {
      _offers.removeWhere((earlier, _) => earlier < generation);
      _last = (offer: offer, number: thread.number);
      return true;
    }
    _drop(generation);
    return false;
  }

  static Future<T?> _value<T extends Object>(ClipValue<T>? of) async =>
      of?.value ?? await of?.fetch?.call();

  // The block of [offer] in [format], fetched where it is still to be.
  Future<Uint8List?> _bytes(ClipboardOffer offer, int format) async {
    if (format == cfUnicodeText) {
      final text = await _value(offer.text);
      return text == null ? null : textBlockOf(text);
    }
    if (format == cfHdrop) {
      final paths = (await _value(offer.files))?.where((it) => it.isNotEmpty);
      return paths == null || paths.isEmpty ? null : hdropOf([...paths]);
    }
    if (format == calls.named(htmlFormat)) {
      final html = await _value(offer.html);
      return html == null ? null : htmlBlockOf(html);
    }
    final png = await _value(offer.picture);
    return png == null || format != cfDibV5 ? png : dibOfPng(png);
  }

  @override
  Future<ClipboardAnswer> read(ClipboardQuery query) async {
    final found = await readAway(calls, query);
    if (found == null) return const ClipboardRefused();
    if (found.isPrivate && !query.alsoPrivate) {
      return const ClipboardIsPrivate();
    }
    final text = found.blocks[ClipKind.text];
    final html = found.blocks[ClipKind.html];
    final paths = found.blocks[ClipKind.files];
    return ClipboardRead(
      ClipboardContents(
        text: text == null ? null : someText(textOfWide(text)),
        html: html == null ? null : someText(htmlOfBlock(html)),
        picture: found.blocks[ClipKind.picture],
        files: paths == null
            ? const []
            : desktopFilesOf(dropFilesOf(paths, narrow: calls.narrow)),
        isPrivate: found.isPrivate,
      ),
      tooLarge: found.tooLarge,
    );
  }
}
