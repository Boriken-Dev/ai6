import 'dart:async';

import 'package:material_ui/material_ui.dart';

import '../controls/mission_actions.dart';
import '../held/held_briefs_page.dart' show revealInvisible;
import '../main.dart';
import '../routes/oo_route.dart';
import '../theme/oo_icon.dart';
import '../theme/oo_theme.dart';
import 'attention_summary.dart';
import 'oo_freshness.dart';
import 'oo_shell.dart';

export 'oo_search.dart' show OoSearch;

/// One thing that needs the person: a blocked Run, a green ink request or Mission
/// proposal waiting for a decision, a Mission only a person can check, a held brief, a dark Station, a Station's refused
/// configuration, a Report waiting for an assessment or a charge whose last turn failed or
/// whose lease lapsed, as the gateway's attention summary lists it, with whether it still
/// holds, what was checked and when.
@immutable
class OoAttention {
  const OoAttention({
    required this.icon,
    required this.color,
    required this.text,
    required this.route,
    required this.condition,
    required this.scope,
    required this.checkedAt,
    this.attention = Attention.worthALook,
    this.kind = '',
    this.subject,
    this.detail,
    this.at,
    this.editor,
  });

  final OoIconName icon;
  final Color color;
  final String text;
  final OoRoute route;

  /// Whether it holds now, has passed, or could not be confirmed either way.
  final AttentionCondition condition;

  /// What was checked: `operation:G` or `station:NAME`.
  final String scope;

  /// Whether it waits for the person or is worth their look.
  final Attention attention;

  /// When the gateway read its source, as Unix seconds.
  final double checkedAt;

  /// Why it is what it is, when there is more to say.
  final String? detail;

  /// When it began, as Unix seconds, when the data says.
  final double? at;

  /// Where a change to what a Station refused is reviewed: the record editor on its records.
  final OoRoute? editor;

  /// The gateway's kind of item: `station_dark`, `held_brief`, `blocked_run` and so on.
  final String kind;

  /// What the item is about, as its ID says after the kind: a Station, or an Operation and a
  /// held brief's key as `G:key`.
  final String? subject;
}

/// The sources the attention list is read from; it says "nothing" only when it is live.
const attentionSources = [BoardSource.attention];

/// How an item's condition is said when it is not simply current, or null when it is.
String? attentionStatus(OoAttention item) => switch (item.condition) {
  AttentionCondition.current => null,
  AttentionCondition.historical => 'Historical, no longer current',
  AttentionCondition.unverified => 'Could not confirm it still holds',
};

/// The icon of an attention item of [kind].
OoIconName attentionIcon(String kind) => switch (kind) {
  'assistant_proposal' => OoIconName.moneypenny,
  'green_ink' => OoIconName.greenInk,
  'held_brief' || 'mission_proposal' => OoIconName.briefings,
  'blocked_run' => OoIconName.interrupt,
  'login_needs_person' => OoIconName.pools,
  'report' || 'check_waits' => OoIconName.reports,
  'charge_failed' || 'charge_lapsed' || 'charge_missing' => OoIconName.timeline,
  _ => OoIconName.stations,
};

/// What needs a person or is worth a look: the gateway's summary, the same one Moneypenny reads, so
/// the page and her answer agree. Each item opens its own page; opening one changes nothing.
/// What needs a person comes first, then what is worth a look; items that have passed come last
/// and are muted.
List<OoAttention> attentionItems(MissionBoard board, OoTokens tokens) {
  final summary = board.attention;
  if (summary == null) return const [];
  int place(AttentionEntry entry) =>
      switch ((entry.condition, entry.attention)) {
        (AttentionCondition.historical, _) => 2,
        (_, Attention.needsPerson) => 0,
        _ => 1,
      };
  final ordered = [...summary.items]
    ..sort((a, b) => place(a).compareTo(place(b)));
  return [
    for (final entry in ordered)
      OoAttention(
        icon: attentionIcon(entry.kind),
        color: switch (entry.condition) {
          AttentionCondition.historical => tokens.muted,
          _
              when entry.kind == 'station_dark' ||
                  entry.kind == 'charge_failed' ||
                  entry.kind == 'charge_missing' ||
                  entry.kind == 'revocation_unread' =>
            tokens.danger,
          _ => tokens.warning,
        },
        // Parts of a title are an Agent's or a Source's own words: show what renders as nothing.
        text: revealInvisible(entry.title),
        route: entry.route ?? const OoRoute(OoPage.overview),
        condition: entry.condition,
        attention: entry.attention,
        scope: entry.scope,
        checkedAt: entry.checkedAt,
        detail: entry.detail == null
            ? null
            : localTimes(revealInvisible(entry.detail!)),
        at: entry.since,
        editor: entry.editor,
        kind: entry.kind,
        subject: entry.id.contains(':')
            ? entry.id.substring(entry.id.indexOf(':') + 1)
            : null,
      ),
  ];
}

/// The heading an item stands under in the bell and on Overview: what needs a person, what is
/// worth a look, or what has passed.
String attentionGroup(OoAttention item) =>
    switch ((item.condition, item.attention)) {
      (AttentionCondition.historical, _) => 'Past conditions',
      (_, Attention.needsPerson) => 'Needs a person',
      _ => 'Worth a look',
    };

/// What could not be read, named, when the summary is missing a source or is not live: the
/// list may then be missing things, so it never says nothing needs the person.
String? attentionGaps(MissionBoard board) {
  final summary = board.attention;
  final stale = board.gaps(attentionSources);
  if (summary == null) return 'Could not be read: What needs a person.';
  if (stale.isNotEmpty) {
    return 'Showing an earlier read: the latest check failed. '
            '${summary.gaps ?? ''}'
        .trim();
  }
  return summary.gaps;
}

/// The bell: a count of [attentionItems], what needs a person and what is worth a look, and a
/// menu listing them with what needs a person first, each opening its page when the person may open it, then the controls the person asked for
/// that have not reached their end (each with the outcome so far).
class AttentionBell extends StatelessWidget {
  const AttentionBell({
    required this.board,
    required this.pages,
    required this.onOpen,
    super.key,
  });

  final MissionBoard board;
  final List<OoPage> pages;
  final ValueChanged<OoRoute> onOpen;

  @override
  Widget build(BuildContext context) {
    final tokens = OoTokens.of(context);
    final items = attentionItems(board, tokens);
    final gaps = attentionGaps(board);
    final requests = board.openRequests;
    // The summary's own count, which holds every item the gateway found: the list it returned
    // stops at `[timeline] attention_items`.
    final listed = items
        .where((item) => item.condition != AttentionCondition.historical)
        .length;
    final open = board.attention?.openCount ?? listed;
    // Of the open ones, those that wait for a person, counted before the list was cut as far as
    // the listed items say.
    final needs = items
        .where(
          (item) =>
              item.condition != AttentionCondition.historical &&
              item.attention == Attention.needsPerson,
        )
        .length;
    final omitted = board.attention?.omitted ?? 0;
    return MenuAnchor(
      alignmentOffset: const Offset(-260, 4),
      menuChildren: [
        const OoOverPage(),
        if (open == 0)
          MenuItemButton(
            child: ConstrainedBox(
              constraints: const BoxConstraints(maxWidth: 320),
              child: Text(
                gaps == null
                    ? 'Nothing needs a person or a look.'
                    : 'Nothing found in what loaded. $gaps',
              ),
            ),
          ),
        for (final (index, item) in items.indexed) ...[
          if (index == 0 ||
              attentionGroup(items[index - 1]) != attentionGroup(item))
            Padding(
              padding: const EdgeInsets.fromLTRB(16, 10, 16, 4),
              child: Semantics(
                header: true,
                child: Text(
                  attentionGroup(item).toUpperCase(),
                  style: ooSectionLabel(context),
                ),
              ),
            ),
          MenuItemButton(
            leadingIcon: IconTheme.merge(
              data: IconThemeData(color: item.color, size: 20),
              child: OoIcon(item.icon),
            ),
            onPressed: pages.contains(item.route.page)
                ? () => onOpen(item.route)
                : null,
            child: ConstrainedBox(
              constraints: const BoxConstraints(maxWidth: 320),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(item.text, maxLines: 2, overflow: TextOverflow.ellipsis),
                  if (attentionStatus(item) case final status?)
                    Text(status, style: TextStyle(color: tokens.muted)),
                  OoTime(item.at),
                ],
              ),
            ),
          ),
        ],
        if (omitted > 0)
          MenuItemButton(
            onPressed: pages.contains(OoPage.reports)
                ? () => onOpen(const OoRoute(OoPage.reports))
                : null,
            child: ConstrainedBox(
              constraints: const BoxConstraints(maxWidth: 320),
              child: Text(
                '$omitted more not shown. The Reports page lists every open '
                'Report.',
              ),
            ),
          ),
        if (open != 0 && gaps != null)
          MenuItemButton(
            child: ConstrainedBox(
              constraints: const BoxConstraints(maxWidth: 320),
              child: Text(gaps),
            ),
          ),

        if (requests.isNotEmpty) ...[
          Padding(
            padding: const EdgeInsets.fromLTRB(16, 10, 16, 4),
            child: Text('YOUR REQUESTS', style: ooSectionLabel(context)),
          ),
          for (final request in requests)
            MenuItemButton(
              onPressed: request.stage == ControlStage.unknown
                  ? () => unawaited(
                      board.checkControl(
                        request.operationId,
                        request.missionId,
                      ),
                    )
                  : null,
              trailingIcon: request.stage == ControlStage.unknown
                  ? const Text('Check again')
                  : null,
              child: ConstrainedBox(
                constraints: const BoxConstraints(maxWidth: 320),
                child: Text(
                  '${request.effect} · ${request.target} · ${request.stage.label}',
                  maxLines: 2,
                  overflow: TextOverflow.ellipsis,
                ),
              ),
            ),
        ],
      ],
      builder: (context, controller, _) => IconButton(
        tooltip: open == 0
            ? 'Nothing needs a person or a look'
            : [
                if (needs > 0) 'Needs a person: $needs',
                if (open > needs) 'Worth a look: ${open - needs}',
              ].join(', '),
        onPressed: () =>
            controller.isOpen ? controller.close() : controller.open(),
        icon: Badge(
          isLabelVisible: open != 0,
          label: Text('$open'),
          child: const OoIcon(OoIconName.notifications),
        ),
      ),
    );
  }
}

/// The signed-in person's chip: initials, and unless [compact] their name and first
/// directory group (the profile names no roles). Opens the account dialog: profile,
/// permissions, theme and sign-out.
class UserChip extends StatelessWidget {
  const UserChip({
    required this.run,
    required this.onPressed,
    this.compact = false,
    super.key,
  });

  final UserSessionSummary? run;
  final VoidCallback onPressed;
  final bool compact;

  @override
  Widget build(BuildContext context) {
    final tokens = OoTokens.of(context);
    final name = _name(run);
    final given = run?.initials?.trim();
    final initials = given != null && given.isNotEmpty
        ? given
        : ooInitials(name);
    final group = run?.groups.firstOrNull;
    final avatar = Container(
      width: 36,
      height: 36,
      alignment: Alignment.center,
      decoration: BoxDecoration(
        color: tokens.raised,
        shape: BoxShape.circle,
        border: Border.all(color: tokens.border),
      ),
      child: initials == null
          ? Icon(Icons.person_outline, size: 19, color: tokens.text)
          : Text(
              initials,
              style: TextStyle(
                color: tokens.text,
                fontWeight: FontWeight.w600,
                fontSize: 13,
              ),
            ),
    );
    return Tooltip(
      message: 'Your account and settings',
      child: InkWell(
        onTap: onPressed,
        borderRadius: BorderRadius.circular(24),
        child: ConstrainedBox(
          constraints: const BoxConstraints(minHeight: 48, minWidth: 48),
          child: Padding(
            padding: const EdgeInsets.symmetric(horizontal: 6),
            child: Row(
              mainAxisSize: MainAxisSize.min,
              children: [
                avatar,
                if (!compact && name != null) ...[
                  const SizedBox(width: 10),
                  ConstrainedBox(
                    constraints: const BoxConstraints(maxWidth: 160),
                    // Large text shrinks the two lines to the bar's height.
                    child: FittedBox(
                      fit: BoxFit.scaleDown,
                      alignment: Alignment.centerLeft,
                      child: ConstrainedBox(
                        constraints: const BoxConstraints(maxWidth: 160),
                        child: Column(
                          mainAxisSize: MainAxisSize.min,
                          crossAxisAlignment: CrossAxisAlignment.start,
                          children: [
                            Text(
                              name,
                              maxLines: 1,
                              overflow: TextOverflow.ellipsis,
                              style: TextStyle(
                                color: tokens.text,
                                fontSize: 13.5,
                                fontWeight: FontWeight.w500,
                              ),
                            ),
                            if (group != null)
                              Text(
                                group,
                                maxLines: 1,
                                overflow: TextOverflow.ellipsis,
                                style: TextStyle(
                                  color: tokens.muted,
                                  fontSize: 12,
                                ),
                              ),
                          ],
                        ),
                      ),
                    ),
                  ),
                ],
              ],
            ),
          ),
        ),
      ),
    );
  }
}

String? _name(UserSessionSummary? run) {
  final displayName = run?.displayName?.trim();
  final name = displayName?.isNotEmpty == true ? displayName : run?.name.trim();
  return name == null || name.isEmpty ? null : name;
}

/// Up to two initials of [name]: the first letters of its first word and its surname, among the
/// words that start with a letter. A directory gives one string, so the surname is the word after
/// the last middle initial when there is one (`Ana M. Ortiz Vega`), else the last word.
String? ooInitials(String? name) {
  if (name == null) return null;
  final words = [
    for (final word in name.split(RegExp(r'\s+')))
      if (RegExp(r'^\p{L}', unicode: true).hasMatch(word)) word,
  ];
  if (words.isEmpty) return null;
  String letter(String word) =>
      String.fromCharCode(word.runes.first).toUpperCase();
  if (words.length == 1) return letter(words.first);
  final initial = RegExp(r'^\p{L}\.?$', unicode: true);
  final lastInitial = words.lastIndexWhere(initial.hasMatch);
  final surname = lastInitial >= 0 && lastInitial + 1 < words.length
      ? words[lastInitial + 1]
      : words.last;
  return letter(words.first) + letter(surname);
}
