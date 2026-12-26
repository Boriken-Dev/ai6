import 'dart:async';

import 'package:caney/window_files.dart' as caney;
import 'package:flutter/foundation.dart' show kIsWeb;
import 'package:material_ui/material_ui.dart';

import '../held/held_briefs_page.dart' show revealInvisible;
import '../shell/oo_freshness.dart';
import '../theme/oo_tokens.dart';
import '../widgets/oo_copy.dart';
import 'assistant_view.dart' show ViewLimits;
import 'entry_kind.dart';
import 'live_report.dart';

export 'live_report.dart'
    show
        FeedData,
        FeedRead,
        FeedRefused,
        LiveFeed,
        LiveReport,
        LiveReportPage,
        LiveReportView,
        LiveReports;

/// A link to a page: where to open it and when it stops working.
class PageLink {
  const PageLink(this.url, this.expiresAt);

  final Uri url;

  /// Unix seconds.
  final double expiresAt;
}

/// What the app asks of Universal Exports about the pages Moneypenny published.
abstract interface class PageActions implements LiveReports {
  /// The person's own pages, newest first, then the pages shared with them (each naming whose
  /// it is in `shared_by`): `{id, kind, title, bytes, expires_at, feeds}` and, for their own,
  /// `shares`.
  Future<List<Map<String, Object?>>> list();

  /// A link to page [id]; with [network] `none`, one whose page may reach nothing outside its
  /// own files. It carries a hand-off, which a browser holding no page cookie signs in with,
  /// once and for seconds; with [handoff] `false` it is the plain address, for a browser that
  /// holds the cookie.
  Future<PageLink> open(String id, {String? network, bool handoff = true});

  /// Keeps the page with no expiry, or lets it expire in a day.
  Future<void> remember(String id, {required bool remember});

  Future<void> delete(String id);

  /// Shares page [id] with [subjects] in place of whom it was shared with, and answers whom it
  /// is now shared with. A refusal throws with the gateway's reason.
  Future<List<String>> share(String id, List<String> subjects);

  /// Gives page [id] a public link, or takes it away; answers the link, `null` when off. A
  /// refusal throws with the gateway's reason.
  Future<String?> setPublic(String id, {required bool on});

  /// The app's own link to page [id], the one to give someone: it opens Her pages at that page
  /// after they sign in, if they may open it.
  Uri appLink(String id);
}

/// How a link is launched from the window [context] is drawn in: a new browser tab on the web,
/// the system's handler on a desktop, never a webview in the app.
typedef PageLauncher = Future<bool> Function(BuildContext context, Uri url);

/// Whether a browser told to open [url] holds the page cookie: only this web app's own browser,
/// on the origin its sign-in set the cookie for.
bool holdsPageCookie(Uri url) => kIsWeb && url.origin == Uri.base.origin;

/// Whether [url] is a web address, the only kind a link of the app opens: an issue's address is
/// its tracker's word, and a `javascript:` or `data:` one would run in the tab that opens it.
bool isWebAddress(Uri url) => const {'http', 'https'}.contains(url.scheme);

/// Launches [url] outside the app, inside the click that asked, through the window the click
/// was in (caney's `openLink`). False when the address is not a web one, or the browser refused.
Future<bool> launchPage(BuildContext context, Uri url) =>
    isWebAddress(url) ? caney.openLink(context, url) : Future.value(false);

/// Launches the address [address] comes to, for one that is made after the click (a hand-off):
/// the tab is opened in the click and sent there when it is known. False when the address is
/// not a web one, which the tab is closed for, or the browser refused; [address]'s own error is
/// thrown.
Future<bool> launchPageWhen(BuildContext context, Future<Uri> address) async {
  try {
    return await caney.openLinkWhen(
      context,
      address.then((url) => isWebAddress(url) ? url : throw _NotWeb(url)),
    );
  } on _NotWeb {
    return false;
  }
}

class _NotWeb implements Exception {
  const _NotWeb(this.url);

  final Uri url;
}

/// Launches [url] with [launcher]; when the browser refused, shows the address with a button that
/// copies it, so the person can open it by hand.
Future<void> openLink(
  BuildContext context,
  Uri url, {
  PageLauncher launcher = launchPage,
}) async {
  if (await launcher(context, url) || !context.mounted) return;
  await _showAddress(context, url);
}

/// Launches the address [address] comes to with [launcher], in the click that asked; with the
/// default launcher the tab is opened at once and sent there later, which a browser allows
/// where it would take a window opened after an `await` for a pop-up. A refusal shows the
/// address, as [openLink] does.
Future<void> openLinkWhen(
  BuildContext context,
  Future<Uri> address, {
  PageLauncher launcher = launchPage,
}) async {
  final Future<bool> opening = identical(launcher, launchPage)
      ? launchPageWhen(context, address)
      : address.then((url) => context.mounted ? launcher(context, url) : false);
  if (await opening) return;
  final url = await address;
  if (context.mounted) await _showAddress(context, url);
}

Future<void> _showAddress(BuildContext context, Uri url) => showDialog<void>(
  context: context,
  builder: (context) => _AddressDialog(url: url),
);

class _AddressDialog extends StatefulWidget {
  const _AddressDialog({required this.url});

  final Uri url;

  @override
  State<_AddressDialog> createState() => _AddressDialogState();
}

class _AddressDialogState extends State<_AddressDialog> {
  final _copy = OoCopyTarget();

  @override
  void dispose() {
    _copy.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => AlertDialog(
    // An address with a user name before its host is read as another place: it is shown, not opened.
    title: Text(
      widget.url.userInfo.isEmpty
          ? 'The browser did not open the link'
          : 'This address was not opened: it names a user before its host',
    ),
    content: Column(
      mainAxisSize: MainAxisSize.min,
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        OoShownValue(
          text: widget.url.toString(),
          display: revealInvisible(widget.url.toString()),
          target: _copy,
        ),
        OoNotCopied(target: _copy),
      ],
    ),
    actions: [
      TextButton(
        onPressed: () => unawaited(
          copyToClipboard(
            context,
            widget.url.toString(),
            done: 'Copied the address',
            what: 'the address',
            target: _copy,
          ),
        ),
        child: const Text('Copy address'),
      ),
      FilledButton(
        onPressed: () => Navigator.pop(context),
        child: const Text('Close'),
      ),
    ],
  );
}

/// A page she published: its kind, title, size and expiry (or "Remembered"), the feeds it
/// reads and whom it is shared with. **Open** launches it outside the app; the menu opens it
/// with the network off, remembers or forgets it, shares it and deletes it. A page someone
/// shared with the person says whose it is, and its menu only opens it.
///
/// The plain address is asked for when the card is shown and again before it ends, so a click in
/// the browser that holds the page cookie launches at once, within the click's activation, where
/// a browser lets a window open. Anywhere else a click asks for a hand-off, which lasts seconds
/// and works once, and launches that.
class PageCard extends StatefulWidget {
  const PageCard({
    required this.data,
    required this.actions,
    this.launcher = launchPage,
    this.holdsCookie = holdsPageCookie,
    this.viewLimits = const ViewLimits(),
    super.key,
  });

  /// The entry's `data`: `{id, kind, title, bytes, expires_at, feeds}`, with `shares` on the
  /// person's own page and `shared_by` on one shared with them.
  final Map<String, Object?>? data;
  final PageActions actions;
  final PageLauncher launcher;

  /// Whether the browser a link launches in holds the page cookie for it.
  final bool Function(Uri url) holdsCookie;

  /// The bounds a live report's surface is drawn within.
  final ViewLimits viewLimits;

  @override
  State<PageCard> createState() => _PageCardState();
}

class _PageCardState extends State<PageCard> {
  PageLink? _link;
  Object? _failed;
  Timer? _renew;
  bool? _remembered;
  List<String>? _shares;

  /// The public link once changed here; `''` when turned off.
  String? _public;
  bool _deleted = false;

  Map<String, Object?> get _data => widget.data ?? const {};
  String get _id => _data['id'] as String? ?? '';

  /// A live report is drawn in the app, not opened in a browser.
  bool get _live => _data['kind'] == 'live';

  @override
  void initState() {
    super.initState();
    if (!_live) unawaited(_mint());
  }

  @override
  void dispose() {
    _renew?.cancel();
    super.dispose();
  }

  Future<void> _mint() async {
    _renew?.cancel();
    try {
      final link = await widget.actions.open(_id, handoff: false);
      if (!mounted) return;
      setState(() {
        _link = link;
        _failed = null;
      });
      final left =
          link.expiresAt - DateTime.now().millisecondsSinceEpoch / 1000 - 60;
      if (left > 0) {
        _renew = Timer(
          Duration(seconds: left.round()),
          () => unawaited(_mint()),
        );
      }
    } on Object catch (error) {
      if (mounted) setState(() => _failed = error);
    }
  }

  Future<void> _open({String? network}) async {
    if (_live) {
      await Navigator.of(context).push(
        MaterialPageRoute<void>(
          builder: (_) => LiveReportPage(
            id: _id,
            title: _data['title'] as String? ?? '',
            reports: widget.actions,
            limits: widget.viewLimits,
          ),
        ),
      );
      return;
    }
    final ready = _link;
    if (network == null && ready != null && widget.holdsCookie(ready.url)) {
      await openLink(context, ready.url, launcher: widget.launcher);
      return;
    }
    // A hand-off or a link of another profile is minted on demand, after the click: the tab is
    // opened in the click and sent to the address when it comes.
    await openLinkWhen(
      context,
      widget.actions.open(_id, network: network).then((link) => link.url),
      launcher: widget.launcher,
    );
  }

  Future<void> _share() async {
    final shares = await showDialog<List<String>>(
      context: context,
      builder: (context) => ShareDialog(
        id: _id,
        kind: _data['kind'] as String? ?? 'file',
        shares: _currentShares,
        actions: widget.actions,
      ),
    );
    if (shares != null && mounted) setState(() => _shares = shares);
  }

  String? get _publicUrl {
    final url = _public ?? _data['public_url'] as String?;
    return url == null || url.isEmpty ? null : url;
  }

  Future<void> _makePublic() async {
    final url = await showDialog<String>(
      context: context,
      builder: (context) =>
          PublicDialog(id: _id, url: _publicUrl, actions: widget.actions),
    );
    if (url != null && mounted) setState(() => _public = url);
  }

  List<String> get _currentShares =>
      _shares ??
      [for (final share in (_data['shares'] as List?) ?? const []) '$share'];

  String _size() {
    final bytes = (_data['bytes'] as num?)?.toInt() ?? 0;
    if (bytes < 1024) return '$bytes bytes';
    if (bytes < 1024 * 1024) return '${(bytes / 1024).toStringAsFixed(1)} KiB';
    return '${(bytes / 1024 / 1024).toStringAsFixed(1)} MiB';
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final tokens = OoTokens.of(context);
    if (_deleted) {
      return Card(
        margin: EdgeInsets.zero,
        child: Padding(
          padding: const EdgeInsets.all(12),
          child: Text('Page deleted.', style: theme.textTheme.bodySmall),
        ),
      );
    }
    final kind = _data['kind'] as String? ?? 'file';
    final expires = (_data['expires_at'] as num?)?.toDouble();
    final remembered = _remembered ?? expires == null;
    final feeds = [
      for (final feed in (_data['feeds'] as List?) ?? const []) '$feed',
    ];
    final sharedBy = _data['shared_by'] as String?;
    final shares = _currentShares;
    return Card(
      key: ValueKey('page-${_data['id']}'),
      margin: EdgeInsets.zero,
      child: Padding(
        padding: const EdgeInsets.all(12),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          spacing: 6,
          children: [
            Row(
              spacing: 8,
              children: [
                const EntryKindIcon(EntryKind.pageLink),
                Expanded(
                  child: Text(
                    revealInvisible(_data['title'] as String? ?? ''),
                    style: theme.textTheme.titleMedium,
                  ),
                ),
                FilledButton(
                  onPressed: _id.isEmpty ? null : () => unawaited(_open()),
                  child: const Text('Open'),
                ),
                PopupMenuButton<String>(
                  tooltip: 'More',
                  onSelected: (choice) async {
                    switch (choice) {
                      case 'none':
                        await _open(network: 'none');
                      case 'share':
                        await _share();
                      case 'public':
                        await _makePublic();
                      case 'remember':
                        await widget.actions.remember(_id, remember: true);
                        if (mounted) setState(() => _remembered = true);
                      case 'forget':
                        await widget.actions.remember(_id, remember: false);
                        if (mounted) setState(() => _remembered = false);
                      case 'delete':
                        await widget.actions.delete(_id);
                        if (mounted) setState(() => _deleted = true);
                    }
                  },
                  itemBuilder: (context) => [
                    if (!_live)
                      const PopupMenuItem(
                        value: 'none',
                        child: Text('Open with network off'),
                      ),
                    if (sharedBy == null) ...[
                      PopupMenuItem(
                        value: remembered ? 'forget' : 'remember',
                        child: Text(remembered ? 'Forget' : 'Remember'),
                      ),
                      const PopupMenuItem(
                        value: 'share',
                        child: Text('Share…'),
                      ),
                      if (!_live)
                        const PopupMenuItem(
                          value: 'public',
                          child: Text('Public link…'),
                        ),
                      const PopupMenuItem(
                        value: 'delete',
                        child: Text('Delete'),
                      ),
                    ],
                  ],
                ),
              ],
            ),
            Wrap(
              spacing: 12,
              children: [
                Text(kind, style: theme.textTheme.labelMedium),
                Text(_size(), style: theme.textTheme.bodySmall),
                if (remembered)
                  Text('Remembered', style: theme.textTheme.bodySmall)
                else if (expires != null)
                  OoTime(expires, prefix: 'Expires '),
              ],
            ),
            if (feeds.isNotEmpty)
              Text(
                'Reads live: ${feeds.join(', ')}',
                style: theme.textTheme.bodySmall,
              ),
            if (sharedBy != null)
              Text(
                'Shared by ${revealInvisible(sharedBy)}',
                style: theme.textTheme.bodySmall,
              )
            else if (shares.isNotEmpty)
              Text(
                'Shared with ${shares.map(revealInvisible).join(', ')}',
                style: theme.textTheme.bodySmall,
              ),
            if (sharedBy == null && _publicUrl != null)
              Text(
                'Public: anyone with its public link sees it',
                style: theme.textTheme.bodySmall,
              ),
            if (holdsMarks(_data))
              Text(
                'Made after she read what an exposed Run wrote: its text is '
                'unverified.',
                key: ValueKey('page-marked-${_data['id']}'),
                style: theme.textTheme.bodySmall,
              ),
            if (_failed != null)
              Text(
                'The link could not be made; open it again later.',
                style: theme.textTheme.bodySmall,
              ),
            Text(
              _live
                  ? 'Opens here, drawn by Outer Office: nothing in it runs.'
                  : 'Opens in a new tab or your browser, outside Outer Office.',
              style: theme.textTheme.bodySmall?.copyWith(color: tokens.muted),
            ),
          ],
        ),
      ),
    );
  }
}

/// Whom a page is shared with, one subject a line: `person:`, `group:` or `account:` and an
/// ID, `compartment:` and one the person is read into, or `operation:` and one where they may
/// read Missions. Save sends the whole list; an empty one shares the page with nobody.
class ShareDialog extends StatefulWidget {
  const ShareDialog({
    required this.id,
    required this.kind,
    required this.shares,
    required this.actions,
    super.key,
  });

  final String id;

  /// The page's kind: a report says it shows what its author could read.
  final String kind;
  final List<String> shares;
  final PageActions actions;

  @override
  State<ShareDialog> createState() => _ShareDialogState();
}

class _ShareDialogState extends State<ShareDialog> {
  final _link = OoCopyTarget();
  late final _text = TextEditingController(text: widget.shares.join('\n'));
  String? _refused;
  bool _saving = false;

  @override
  void dispose() {
    _text.dispose();
    _link.dispose();
    super.dispose();
  }

  Future<void> _save() async {
    final subjects = [
      for (final line in _text.text.split('\n'))
        if (line.trim().isNotEmpty) line.trim(),
    ];
    setState(() {
      _saving = true;
      _refused = null;
    });
    try {
      final shares = await widget.actions.share(widget.id, subjects);
      if (mounted) Navigator.of(context).pop(shares);
    } on Object catch (error) {
      if (mounted) {
        setState(() {
          _refused = '$error';
          _saving = false;
        });
      }
    }
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    return AlertDialog(
      title: const Text('Share this page'),
      content: SizedBox(
        width: 480,
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          spacing: 8,
          children: [
            const Text(
              'One a line: person:ID, group:NAME, account:NAME, compartment:ID (one you '
              'are read into) or operation:ID (one where you can read Missions). Leave it '
              'empty to share with nobody.',
            ),
            Row(
              spacing: 8,
              children: [
                Expanded(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Text(
                        'Send them the app\'s link, which opens it after they '
                        'sign in:',
                        style: theme.textTheme.bodySmall,
                      ),
                      OoShownValue(
                        text: widget.actions.appLink(widget.id).toString(),
                        target: _link,
                        style: theme.textTheme.bodySmall,
                      ),
                      OoNotCopied(target: _link),
                    ],
                  ),
                ),
                IconButton(
                  tooltip: 'Copy the link',
                  icon: const Icon(Icons.copy),
                  onPressed: () => unawaited(
                    copyToClipboard(
                      context,
                      widget.actions.appLink(widget.id).toString(),
                      done: 'Copied the link',
                      what: 'the link',
                      target: _link,
                    ),
                  ),
                ),
              ],
            ),
            TextField(
              key: const ValueKey('share-subjects'),
              controller: _text,
              minLines: 3,
              maxLines: 8,
              decoration: const InputDecoration(
                border: OutlineInputBorder(),
                labelText: 'Shared with',
              ),
            ),
            Text(
              widget.kind == 'report'
                  ? 'A report shows what you could read when it was made, to everyone '
                        'you share it with.'
                  : "Each viewer's live data is read with their own permissions.",
              style: theme.textTheme.bodySmall,
            ),
            if (_refused case final refused?)
              Text(
                refused,
                style: theme.textTheme.bodySmall?.copyWith(
                  color: theme.colorScheme.error,
                ),
              ),
          ],
        ),
      ),
      actions: [
        TextButton(
          onPressed: _saving ? null : () => Navigator.of(context).pop(),
          child: const Text('Cancel'),
        ),
        FilledButton(
          onPressed: _saving ? null : () => unawaited(_save()),
          child: const Text('Save'),
        ),
      ],
    );
  }
}

/// Her pages: the person's own, then those shared with them, each as a [PageCard]. Opened from
/// a page's app link, [focus] is that page, shown first; a page the person may not open reads
/// as one that does not exist.
class HerPagesPage extends StatefulWidget {
  const HerPagesPage({
    required this.actions,
    this.launcher = launchPage,
    this.focus,
    super.key,
  });

  final PageActions actions;
  final PageLauncher launcher;

  /// The id of the page a link named.
  final String? focus;

  @override
  State<HerPagesPage> createState() => _HerPagesPageState();
}

class _HerPagesPageState extends State<HerPagesPage> {
  List<Map<String, Object?>>? _pages;
  Object? _failed;

  @override
  void initState() {
    super.initState();
    unawaited(_load());
  }

  Future<void> _load() async {
    try {
      final pages = await widget.actions.list();
      if (mounted) {
        setState(() {
          _pages = pages;
          _failed = null;
        });
      }
    } on Object catch (error) {
      if (mounted) setState(() => _failed = error);
    }
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final focus = widget.focus;
    final all = _pages ?? const <Map<String, Object?>>[];
    final focused = [
      for (final page in all)
        if (focus != null && page['id'] == focus) page,
    ];
    final pages = [
      for (final page in all)
        if (!focused.contains(page)) page,
    ];
    final own = [
      for (final page in pages)
        if (page['shared_by'] == null) page,
    ];
    final shared = [
      for (final page in pages)
        if (page['shared_by'] != null) page,
    ];
    Widget card(Map<String, Object?> page) => Padding(
      padding: const EdgeInsets.only(bottom: 8),
      child: PageCard(
        key: ValueKey('her-page-${page['id']}'),
        data: page,
        actions: widget.actions,
        launcher: widget.launcher,
      ),
    );
    return Scaffold(
      appBar: AppBar(
        title: const Text('Her pages'),
        actions: [
          IconButton(
            tooltip: 'Refresh',
            onPressed: () => unawaited(_load()),
            icon: const Icon(Icons.refresh),
          ),
        ],
      ),
      body: _pages == null
          ? Center(
              child: _failed == null
                  ? const CircularProgressIndicator()
                  : const Text('Her pages could not be read; try again.'),
            )
          : ListView(
              padding: const EdgeInsets.all(16),
              children: [
                if (focus != null) ...[
                  Text(
                    'The page you were sent',
                    style: theme.textTheme.titleMedium,
                  ),
                  const SizedBox(height: 8),
                  if (focused.isEmpty)
                    Text(
                      'There is no page ${revealInvisible(focus)} you can open: it is gone, '
                      'or it is not yours and nobody shared it with you.',
                    )
                  else
                    for (final page in focused) card(page),
                  const SizedBox(height: 16),
                ],
                Text('Your pages', style: theme.textTheme.titleMedium),
                const SizedBox(height: 8),
                if (own.isEmpty)
                  const Text('She has published no page for you.')
                else
                  for (final page in own) card(page),
                const SizedBox(height: 16),
                Text('Shared with you', style: theme.textTheme.titleMedium),
                const SizedBox(height: 8),
                if (shared.isEmpty)
                  const Text('Nobody has shared a page with you.')
                else
                  for (final page in shared) card(page),
              ],
            ),
    );
  }
}

/// A page's public link: before one exists it says what one gives away and makes it; while one
/// exists it shows the link, copies it and takes it away. Pops the link, `''` once taken away,
/// or nothing when nothing changed.
class PublicDialog extends StatefulWidget {
  const PublicDialog({
    required this.id,
    required this.url,
    required this.actions,
    super.key,
  });

  final String id;

  /// The public link there is, if any.
  final String? url;
  final PageActions actions;

  @override
  State<PublicDialog> createState() => _PublicDialogState();
}

class _PublicDialogState extends State<PublicDialog> {
  final _link = OoCopyTarget();
  String? _refused;
  bool _saving = false;

  @override
  void dispose() {
    _link.dispose();
    super.dispose();
  }

  Future<void> _set({required bool on}) async {
    setState(() {
      _saving = true;
      _refused = null;
    });
    try {
      final url = await widget.actions.setPublic(widget.id, on: on);
      if (mounted) Navigator.of(context).pop(url ?? '');
    } on Object catch (error) {
      if (mounted) {
        setState(() {
          _refused = '$error';
          _saving = false;
        });
      }
    }
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final url = widget.url;
    return AlertDialog(
      title: Text(url == null ? 'Make this page public?' : 'Public link'),
      content: SizedBox(
        width: 480,
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          spacing: 8,
          children: [
            const Text(
              'Anyone holding a public link sees this page, without signing in, until you '
              'turn it off or the page goes. It shows no live data: feeds answer only to '
              'people signed in.',
            ),
            if (url != null)
              Row(
                spacing: 8,
                children: [
                  Expanded(
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        OoShownValue(text: url, target: _link),
                        OoNotCopied(target: _link),
                      ],
                    ),
                  ),
                  IconButton(
                    tooltip: 'Copy the public link',
                    icon: const Icon(Icons.copy),
                    onPressed: () => unawaited(
                      copyToClipboard(
                        context,
                        url,
                        done: 'Copied the public link',
                        what: 'the public link',
                        target: _link,
                      ),
                    ),
                  ),
                ],
              ),
            if (_refused case final refused?)
              Text(
                refused,
                style: theme.textTheme.bodySmall?.copyWith(
                  color: theme.colorScheme.error,
                ),
              ),
          ],
        ),
      ),
      actions: [
        TextButton(
          onPressed: _saving ? null : () => Navigator.of(context).pop(),
          child: Text(url == null ? 'Cancel' : 'Close'),
        ),
        if (url == null)
          FilledButton(
            onPressed: _saving ? null : () => unawaited(_set(on: true)),
            child: const Text('Make public'),
          )
        else
          FilledButton(
            onPressed: _saving ? null : () => unawaited(_set(on: false)),
            child: const Text('Turn off'),
          ),
      ],
    );
  }
}
