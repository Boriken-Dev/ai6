import 'dart:async';

import 'package:caney_core/text.dart';
import 'package:material_ui/material_ui.dart';

import '../../look.dart';
import '../files/calls.dart' show openLink;
import '../odd_address.dart';
import 'copy.dart';
import 'dialog.dart';
import 'held_back.dart';
import 'punycode.dart';
import 'shell_words.dart';
import 'web_host.dart';

/// Opens [address] outside the app after showing it: the whole address, its host set off, and a host in other letters in
/// both of its forms. Answers true where the system opened it, false where the person left it or it is not opened.
///
/// Only `http` and `https`, with a host a browser would go to and no user name before it, and with [mail] a `mailto`
/// with someone in it, the hosts of its recipients set off: anything else is shown with why and a button that copies it,
/// as is one the system did not open. A host is shown and opened as a browser goes to it (`127.1` is `127.0.0.1`). An
/// `https` address whose host is in [trusted] (`docs.example.org`; that host alone, none under it) is opened with no
/// question. Call it from the click or key, awaiting nothing before it. It needs a `Navigator` above [context].
Future<bool> openAddress(
  BuildContext context,
  Uri address, {
  Set<String> trusted = const {},
  bool mail = false,
}) => _open(context, _Target.of(address, mail: mail), trusted);

/// [openAddress] for an address that is still a text, as a document or a message holds it. One that is none, or has a
/// space, a backslash or a character that is not seen in it, is shown as it is written, those characters shown, with a
/// button that copies that; it is not opened.
Future<bool> openAddressText(
  BuildContext context,
  String address, {
  Set<String> trusted = const {},
  bool mail = false,
}) => _open(context, _targetOf(address, mail: mail), trusted);

/// Shows [address] as [openAddressText] does, with a button that copies it, and never offers to open it: for a text whose
/// addresses may carry off what the person or the app put beside them. It needs a `Navigator` above [context].
Future<void> showAddressText(BuildContext context, String address) async {
  final target = _targetOf(address, mail: true);
  // One that hides where it goes says that; any other is not opened for being in this text.
  final refused = switch (target.refused) {
    final it? when it != _Refused.notWeb => it,
    _ => _Refused.shownOnly,
  };
  await _show(context, target, refused, _Asked());
}

_Target _targetOf(String address, {required bool mail}) {
  final uri = oddAddress.hasMatch(address) || showHidden(address) != address
      ? null
      : Uri.tryParse(address);
  return uri == null ? _Target.written(address) : _Target.of(uri, mail: mail);
}

Future<bool> _open(
  BuildContext context,
  _Target target,
  Set<String> trusted,
) async {
  final host = target.host;
  if (target.refused == null &&
      host != null &&
      target.address!.scheme == 'https' &&
      trusted.any((named) => _named(named) == _bare(host))) {
    // Taken now: what asked may be gone by the time the answer comes.
    final navigator = Navigator.of(context, rootNavigator: true);
    final opened = await openLink(context, target.address!);
    if (!opened && navigator.mounted) {
      unawaited(
        _show(
          context.mounted ? context : navigator.context,
          target,
          _Refused.bySystem,
          _Asked(),
        ),
      );
    }
    return opened;
  }
  final asked = _Asked();
  if (await _show(context, target, target.refused, asked) ?? false) return true;
  // Left while the system was at it: its answer is still the answer.
  return await asked.opening ?? false;
}

String _bare(String host) =>
    host.endsWith('.') ? host.substring(0, host.length - 1) : host;

/// A host the app names, as [webHost] writes one; null where it is none.
String? _named(String host) {
  final read = webHost(
    host.startsWith('[') && host.endsWith(']')
        ? host.substring(1, host.length - 1)
        : host,
  );
  return read == null ? null : _bare(read);
}

/// The end of a long host, which says whose it is and may be far down the dialog; null for a short one and a number.
String? _end(String host) {
  if (host.length <= 40 || host.contains(':')) return null;
  final labels = _bare(host).split('.');
  if (labels.length < 3) return null;
  // `co.uk` and its like are no name of anybody's by themselves.
  final take = labels[labels.length - 2].length <= 3 ? 3 : 2;
  return labels.length <= take
      ? null
      : labels.sublist(labels.length - take).join('.');
}

enum _Refused { notWeb, namesUser, notRead, bySystem, shownOnly }

/// The opening a dialog has asked for, which may outlast it.
class _Asked {
  Future<bool>? opening;
}

/// What is shown and opened for an address, and why not.
class _Target {
  const _Target(
    this.address,
    this.whole, {
    this.off = const [],
    this.host,
    this.reads,
    this.refused,
  });

  factory _Target.of(Uri address, {required bool mail}) {
    if (mail && address.scheme == 'mailto') return _Target.mail(address);
    final web = address.scheme == 'http' || address.scheme == 'https';
    String? written;
    try {
      written = Uri.decodeComponent(address.host);
    } on ArgumentError {
      // Bytes that are no text: nobody can be told where it goes.
    } on FormatException {
      // The same.
    }
    final host = written == null || written.isEmpty ? null : webHost(written);
    final opened = host == null || host == address.host
        ? address
        : address.replace(host: host);
    final whole = '$opened';
    final reads = unicodeHost(host ?? written ?? address.host);
    return _Target(
      opened,
      whole,
      off: _hostIn(whole, opened),
      host: host,
      reads: reads == (host ?? address.host) ? null : reads,
      refused: !web || address.host.isEmpty
          ? _Refused.notWeb
          : address.userInfo.isNotEmpty
          ? _Refused.namesUser
          : host == null
          ? _Refused.notRead
          : null,
    );
  }

  factory _Target.mail(Uri address) {
    final whole = '$address';
    final query = whole.indexOf(RegExp('[?#]'));
    final path = whole.substring(0, query < 0 ? whole.length : query);
    // After each `@`, to the next recipient.
    final off = [
      for (final found in RegExp('@([^,@]+)').allMatches(path))
        (found.start + 1, found.end),
    ];
    final written = [for (final (from, to) in off) whole.substring(from, to)];
    final read = [for (final host in written) _decoded(host)];
    return _Target(
      address,
      whole,
      off: off,
      reads: read.join() == written.join() ? null : read.join(', '),
      refused:
          address.path.isEmpty || address.hasAuthority || _addsToMail(whole)
          ? _Refused.notRead
          : null,
    );
  }

  /// A text that is no address.
  factory _Target.written(String text) {
    // What [showHidden] leaves as a text's own, which an address has no use for.
    final whole = showHidden(text)
        .replaceAll('\t', '<U+0009>')
        .replaceAll('\n', '<U+000A>');
    var off = const <(int, int)>[];
    final slashes = whole.indexOf('//');
    if (slashes >= 0) {
      var from = slashes + 2;
      // A browser takes a backslash for a slash.
      final path = whole.indexOf(RegExp(r'[/?#\\]'), from);
      final to = path < 0 ? whole.length : path;
      final at = whole.substring(0, to).lastIndexOf('@');
      if (at >= from) from = at + 1;
      if (from < to) off = [(from, to)];
    }
    return _Target(null, whole, off: off, refused: _Refused.notRead);
  }

  /// What is opened; null for a text that is no address.
  final Uri? address;

  /// The address as it goes, or the text as it is written: what is shown and copied.
  final String whole;

  /// Where in [whole] its hosts are.
  final List<(int, int)> off;

  /// The host a web address goes to, in ASCII.
  final String? host;

  /// The hosts as their letters read, where that is not how they are written.
  final String? reads;

  final _Refused? refused;
}

final _codedControl = RegExp('%(?:[01][0-9a-f]|7f)', caseSensitive: false);
final _codedLine = RegExp('%(?:09|0a|0d)', caseSensitive: false);

/// Whether a `mailto` holds a coded control where a mail program could read one more header of it, such as another
/// recipient. Line ends and tabs belong in the value of `body` alone.
bool _addsToMail(String address) {
  final query = address.indexOf('?');
  if (query < 0) return _codedControl.hasMatch(address);
  return _codedControl.hasMatch(address.substring(0, query)) ||
      address
          .substring(query + 1)
          .split('&')
          .any(
            (field) => _codedControl.hasMatch(
              field.toLowerCase().startsWith('body=')
                  ? field.replaceAll(_codedLine, '')
                  : field,
            ),
          );
}

String _decoded(String text) {
  try {
    return Uri.decodeComponent(text);
  } on ArgumentError {
    return text;
  } on FormatException {
    return text;
  }
}

/// Where the host of [address] is in [whole], which is it written out.
List<(int, int)> _hostIn(String whole, Uri address) {
  final host = address.host;
  final slashes = whole.indexOf('//');
  if (slashes < 0 || host.isEmpty) return const [];
  var from = slashes + 2;
  // After a user name; a host in brackets is found between them.
  if (address.userInfo.isNotEmpty &&
      whole.startsWith('${address.userInfo}@', from)) {
    from += address.userInfo.length + 1;
  }
  final at = whole.indexOf(host, from);
  return at < 0 ? const [] : [(at, at + host.length)];
}

Future<bool?> _show(
  BuildContext context,
  _Target target,
  _Refused? refused,
  _Asked asked,
) => showShellDialog<bool>(
  context,
  builder: (context) => _Address(target, refused, asked),
);

class _Address extends StatefulWidget {
  const _Address(this.target, this.refused, this.asked);

  final _Target target;
  final _Refused? refused;
  final _Asked asked;

  @override
  State<_Address> createState() => _AddressState();
}

class _AddressState extends State<_Address> {
  late _Refused? _refused = widget.refused;
  bool _opening = false;

  Future<void> _go() async {
    if (_opening) return;
    _opening = true;
    final navigator = Navigator.of(context);
    final route = ModalRoute.of(context);
    // In the press itself: a browser opens a tab for the window that has the click.
    final opening = widget.asked.opening = openLink(
      context,
      widget.target.address!,
    );
    final opened = await opening;
    if (!mounted || route?.isCurrent != true) return;
    if (opened) return navigator.pop(true);
    setState(() => _refused = _Refused.bySystem);
  }

  @override
  Widget build(BuildContext context) {
    final words = ShellWords.of(context);
    final look = LookTokens.of(context);
    final target = widget.target;
    final refused = _refused;
    final end =
        (refused == null || refused == _Refused.shownOnly) &&
            target.host != null
        ? _end(target.host!)
        : null;
    return ShellDialog(
      title: refused == null ? words.openAddressAsk : words.addressNotOpened,
      body: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          // First, so that it is in view as the dialog opens, however far down the host goes.
          if (end != null) ...[
            Text(
              words.addressHostEnds(end),
              style: const TextStyle(fontWeight: FontWeight.bold),
            ),
            const SizedBox(height: 12),
          ],
          if (refused != null) ...[
            Text(switch (refused) {
              _Refused.notWeb => words.addressNotWeb,
              _Refused.namesUser => words.addressNamesUser,
              _Refused.notRead => words.addressNotRead,
              _Refused.bySystem => words.addressRefused,
              _Refused.shownOnly => words.addressShownOnly,
            }),
            const SizedBox(height: 12),
          ],
          _shown(context, look),
          // Under the address, not among the actions: a third button there takes the room the host is seen in.
          if (refused == null)
            Align(
              alignment: AlignmentDirectional.centerStart,
              child: CopyButton(target.whole, label: words.linkCopy),
            ),
          if (target.reads case final reads?) ...[
            const SizedBox(height: 12),
            // On a line of its own, from left to right: in a sentence of another direction its parts would turn.
            MergeSemantics(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  Text(words.addressHostReads),
                  Text(showHidden(reads), textDirection: TextDirection.ltr),
                ],
              ),
            ),
          ],
        ],
      ),
      actions: [
        if (refused == null) ...[
          TextButton(
            autofocus: true,
            onPressed: () => Navigator.of(context).pop(false),
            child: Text(words.cancel),
          ),
          HeldBack(
            child: FilledButton(onPressed: _go, child: Text(words.open)),
          ),
        ] else ...[
          CopyButton(target.whole, label: words.linkCopy),
          TextButton(
            autofocus: true,
            onPressed: () => Navigator.of(context).pop(false),
            child: Text(words.closeDialog),
          ),
        ],
      ],
    );
  }

  /// The address, from left to right in every language, its hosts in bold on a ground of their own.
  Widget _shown(BuildContext context, LookTokens look) {
    final words = ShellWords.of(context);
    final whole = widget.target.whole;
    final off = TextStyle(
      color: look.text,
      fontWeight: FontWeight.bold,
      backgroundColor: Color.alphaBlend(
        look.accent.withValues(alpha: .18),
        look.raised,
      ),
    );
    var done = 0;
    final parts = <TextSpan>[];
    for (final (from, to) in widget.target.off) {
      final host = whole.substring(from, to);
      parts
        ..add(TextSpan(text: whole.substring(done, from)))
        ..add(
          TextSpan(
            text: host,
            semanticsLabel: words.addressHost(host),
            style: off,
          ),
        );
      done = to;
    }
    return Text.rich(
      key: const Key('address'),
      textDirection: TextDirection.ltr,
      TextSpan(
        style: TextStyle(color: look.muted, fontFamily: 'monospace'),
        children: [
          ...parts,
          TextSpan(text: whole.substring(done)),
        ],
      ),
    );
  }
}
