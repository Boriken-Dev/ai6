import 'dart:async' show unawaited;

import 'package:caney/shell.dart';
import 'package:flutter/foundation.dart' show ValueListenable;

import 'oo_notices.dart';

import 'package:material_ui/material_ui.dart';

import '../theme/oo_decor.dart';
import '../theme/oo_icon.dart';
import '../theme/oo_theme.dart';
import '../widgets/oo_inline.dart';
import '../widgets/oo_phone.dart';

export '../theme/oo_theme.dart' show ooIconRailWidth, ooRailWidth;

/// Addressable pages. [OoRailGroup] defines the order of the rail.
enum OoPage {
  overview('overview', 'Overview', OoIconName.overview, ''),
  operations(
    'operations',
    'Operations',
    OoIconName.operations,
    'The projects you can see, their policy and the Missions under each.',
  ),
  missions(
    'missions',
    'Missions',
    OoIconName.missions,
    'Each Mission is one brief of work under an Operation.',
  ),

  /// What an assistant queued for the person and what waits on them.
  tasks(
    'tasks',
    'Tasks',
    OoIconName.briefings,
    'Missions Moneypenny or an outside assistant queued for you, and what waits for your decision.',
  ),
  runs(
    'runs',
    'Runs',
    OoIconName.runs,
    'Each Run is one run of an Agent on a Mission.',
  ),
  charges(
    'charges',
    'Charges',
    OoIconName.runs,
    "M's, each Operation's and each Station's standing Run: its state, where it runs, and a way to talk to it.",
  ),
  sleepers(
    'sleepers',
    'Sleepers',
    OoIconName.sleeper,
    'Recurring tasks: what starts each, when it fires next, what it did, and running one now.',
  ),
  agents(
    'agents',
    'Agents',
    OoIconName.agents,
    'The codenames that take Missions, with their model, clearance and record.',
  ),
  stations(
    'stations',
    'Stations',
    OoIconName.stations,
    'The machines running AI6 and the Theaters they reach.',
  ),
  greenInk(
    'green_ink',
    'Green Ink',
    OoIconName.greenInk,
    'Irreversible steps that wait for a person to sign.',
  ),
  briefings(
    'briefings',
    'Briefings',
    OoIconName.briefings,
    'Work that waits for your decision before it becomes a Mission.',
  ),
  reports(
    'reports',
    'Reports',
    OoIconName.reports,
    'What was reported to each Operation, assessed and resolved; and what AI6 knows.',
  ),
  roster(
    'roster',
    'Roster',
    OoIconName.roster,
    'The records every Station reads.',
  ),
  pools(
    'pools',
    'Accounts',
    OoIconName.pools,
    'The logins Runs draw from, their pools and how much of each is used.',
  ),
  loadouts(
    'loadouts',
    'Loadouts',
    OoIconName.roster,
    'What each Agent\'s Runs are issued: sandbox, MCP servers, overlays and secret names.',
  ),
  overlays(
    'overlays',
    'Overlays',
    OoIconName.roster,
    'Skills, rules and tools issued to Runs: where each comes from, its pin and what each Station fetched.',
  ),
  mcpServers(
    'mcp_servers',
    'MCP Servers',
    OoIconName.roster,
    'The tool servers loadouts issue, and the tools each one lists on request.',
  ),
  sandboxes(
    'sandboxes',
    'Sandboxes',
    OoIconName.settings,
    'Sandbox profiles for Runs.',
  ),
  secrets(
    'secrets',
    'Vault',
    OoIconName.settings,
    'Passwords, keys and other secrets, and the stores they come from.',
    also: 'passwords keys credentials',
  ),
  theaters(
    'theaters',
    'Theaters',
    OoIconName.stations,
    'The environments Stations use to place Runs.',
  ),
  systemSettings('system_settings', 'System settings', OoIconName.settings, ''),
  timeline(
    'timeline',
    'Timeline',
    OoIconName.timeline,
    'What happened in an Operation, newest first.',
  ),
  audit('audit', 'Audit', OoIconName.audit, 'Who did what, for review.'),
  access(
    'access',
    'Access',
    OoIconName.settings,
    'Who may do what, and the accounts.',
  ),

  compartments(
    'compartments',
    'Compartments',
    OoIconName.settings,
    'Need-to-know access to other Operations: what each grants, and who is read in.',
  ),

  /// The brief of a new Mission; opened from the Missions page and a Station's card, not the
  /// rail.
  newMission(
    'new_mission',
    'New Mission',
    OoIconName.newMission,
    'Write the brief, see where it would run, and queue it.',
    keep: true,
  ),

  /// The pages she published for the person and those shared with them; opened from her chat
  /// or a page's link, not the rail.
  pages('pages', 'Her pages', OoIconName.moneypenny, ''),

  /// A person's page: the signed-in person's own account, or another person's from Access;
  /// opened from the account chip or an Accounts row, not the rail.
  profile('profile', 'Account', OoIconName.settings, ''),

  /// Links to a person's own agents over `ai6 theater dial`; opened from Moneypenny's menu,
  /// not the rail.
  ownAgent(
    'own-agent',
    'Your agents',
    OoIconName.agents,
    'Connect an agent running on your own machine, and check or disconnect your links.',
  );

  const OoPage(
    this.id,
    this.label,
    this.iconName,
    this.purpose, {
    this.keep = false,
    this.also = '',
  });

  /// The page's name in its route, such as `green_ink`.
  final String id;
  final String label;
  final OoIconName iconName;

  /// One line on what the page is for, under its heading; empty on a page that says so itself.
  final String purpose;

  /// Whether the page stays built, with its state, while another is shown. Leaving any other
  /// page disposes it, and with it a secret or a one-time code it held; coming back reads it
  /// again. True only for a page that reads nothing that goes stale, never polls and can hold
  /// no secret: the brief being written.
  final bool keep;

  /// Other words a person may look for the page by, beside its name and [id].
  final String also;

  /// The page's line icon, for small sizes.
  Widget get icon => OoIcon(iconName);
}

/// The rail's groups, by what a person is asking, each with its pages in rail order. A group
/// the person may see nothing of is not shown.
enum OoRailGroup {
  work('Work', [
    OoPage.overview,
    OoPage.missions,
    OoPage.runs,
    OoPage.greenInk,
    OoPage.charges,
    OoPage.briefings,
    OoPage.tasks,
    OoPage.reports,
    OoPage.sleepers,
  ]),
  operationsAndPeople('Operations and people', [
    OoPage.operations,
    OoPage.agents,
  ]),
  quartermaster('Quartermaster', [
    OoPage.loadouts,
    OoPage.overlays,
    OoPage.mcpServers,
    OoPage.pools,
    OoPage.sandboxes,
    OoPage.secrets,
  ]),
  machines('Machines', [OoPage.stations, OoPage.theaters]),
  administration('Administration', [
    OoPage.access,
    OoPage.compartments,
    OoPage.systemSettings,
    OoPage.timeline,
    OoPage.audit,
  ]);

  const OoRailGroup(this.label, this.pages);

  final String label;
  final List<OoPage> pages;

  /// The groups [allowed] leaves something in, each with only those pages.
  static List<(OoRailGroup, List<OoPage>)> of(Iterable<OoPage> allowed) => [
    for (final group in values)
      if (group.pages.where(allowed.contains).toList() case final pages
          when pages.isNotEmpty)
        (group, pages),
  ];
}

/// A page's heading: its name, where the top bar does not already show it, and what it is for.
class OoPageHeading extends StatelessWidget {
  const OoPageHeading(this.page, {super.key});

  final OoPage page;

  @override
  Widget build(BuildContext context) {
    // A phone's top bar has the name, and the purpose behind it.
    if (page.purpose.isEmpty || onPhone(context)) {
      return const SizedBox.shrink();
    }
    final text = Theme.of(context).textTheme;
    final tokens = OoTokens.of(context);
    final titled = MediaQuery.sizeOf(context).width >= OoBreakpoints.wide;
    return Padding(
      padding: const EdgeInsets.fromLTRB(24, 16, 24, 4),
      child: Align(
        alignment: Alignment.centerLeft,
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            if (titled)
              Semantics(
                header: true,
                child: Text(
                  page.label,
                  style: text.headlineSmall?.copyWith(
                    fontWeight: FontWeight.w600,
                  ),
                ),
              ),
            Text(
              page.purpose,
              style: text.bodyMedium?.copyWith(color: tokens.muted),
            ),
          ],
        ),
      ),
    );
  }
}

/// Window widths at which the layout changes, in logical pixels. They are caney's
/// [ShellBreakpoints] defaults, named here for the pages that lay out by them.
abstract final class OoBreakpoints {
  /// From here: the labelled rail and the board, with room for a panel beside it.
  static const double wide = 1200;

  /// From here: the compact rail. Below it one view at a time, the rail in a drawer.
  static const double compact = 900;

  /// Below this: a phone. The top bar keeps only what fits, Overview is one column, tables
  /// become lists and Moneypenny opens full screen.
  static const double phone = 600;

  /// The frame's breakpoints.
  static const ShellBreakpoints frame = ShellBreakpoints(
    phone: phone,
    compact: compact,
    wide: wide,
  );
}

/// A top bar's height on a phone and elsewhere.
const double _phoneBarHeight = 60, _barHeight = 68;

/// The application frame: caney's [ShellFrame] with the top bar, the rail of [pages] in their
/// groups and the page [main] draws.
///
/// The top bar holds the wordmark, the [search] field (an icon below
/// [OoBreakpoints.wide]) and [actions]. At [OoBreakpoints.wide] and wider the rail is
/// [ooRailWidth] px with labels beside the icons, in groups; down to [OoBreakpoints.compact] it
/// is icons with labels on hover; narrower, a drawer behind a menu button; on a phone the first
/// pages sit in a bottom bar and **More** opens the rest in a sheet.
///
/// The router owns the section: [page] is the page shown and [onSelect] is told when the person
/// chooses another. A page that is not in the rail (the account, a new Mission, the person's own
/// agents) is a section without an entry: it is reached by its address, and no entry is selected
/// while it shows.
class OoShell extends StatelessWidget {
  const OoShell({
    required this.pages,
    required this.page,
    required this.onSelect,
    required this.main,
    required this.layout,
    this.actions = const [],
    this.counts,
    this.search,
    this.strips = const [],
    this.right,
    this.over,
    this.controller,
    this.dividerStep = 16,
    this.wrapWindow,
    this.barFor,
    super.key,
  });

  /// The pages this person may open, in rail order.
  final List<OoPage> pages;

  /// The page shown.
  final OoPage page;
  final ValueChanged<OoPage> onSelect;

  /// What a section shows: the body of the page it is for.
  final Widget Function(BuildContext context, OoPage page) main;

  /// What the frame remembers.
  final ShellLayout layout;

  /// Top-bar buttons, after the search.
  final List<Widget> actions;

  /// How many things wait for the person in a page's section, drawn on its entry in the rail and
  /// summed under More in the phone bar; null for none.
  final ValueListenable<int>? Function(OoPage page)? counts;

  /// The search: a field when given `true` (wide windows), else a button that opens it.
  final Widget Function(bool expanded)? search;

  /// Full-width notices under the top bar.
  final List<Widget> strips;

  /// Moneypenny's panel, and what floats over the frame.
  final ShellPanel? right;
  final Widget? over;
  final ShellFrameController? controller;

  /// How far an arrow key on a divider of the frame moves it (`[oo.chat] width_step`).
  final double dividerStep;
  final Widget Function(BuildContext context, Widget child)? wrapWindow;

  /// Gives the top bar in place of the frame's [ordinary] one, for what a page holds open.
  final Widget Function(Widget ordinary)? barFor;

  /// The sections of [pages], in the rail's groups.
  List<AppSection> sections() => [
    for (final (group, pages) in OoRailGroup.of(pages))
      for (final each in pages)
        AppSection(
          id: each.id,
          label: each.label,
          symbol: each.icon,
          group: SectionGroup(id: group.name, label: group.label),
          keep: each.keep,
          badge: counts?.call(each),
          main: (context) => main(context, each),
        ),
    for (final each in pages)
      if (!OoRailGroup.values.any((group) => group.pages.contains(each)))
        AppSection(
          id: each.id,
          label: each.label,
          symbol: each.icon,
          listed: false,
          keep: each.keep,
          main: (context) => main(context, each),
        ),
  ];

  @override
  Widget build(BuildContext context) {
    final sections = this.sections();
    final ordinary = _TopBar(page: page, actions: actions, search: search);
    return _WithNotices(
      builder: (notices) => ShellFrame(
        notices: notices,
        sections: sections,
        layout: layout,
        breakpoints: OoBreakpoints.frame,
        section: page.id,
        onSection: (id) {
          for (final each in pages) {
            if (each.id == id) return onSelect(each);
          }
        },
        topBar: barFor?.call(ordinary) ?? ordinary,
        strips: strips,
        right: right,
        over: over,
        controller: controller,
        dividerStep: dividerStep,
        wrapWindow: wrapWindow,
      ),
    );
  }
}

/// Owns the notices of the frame while it stands, and tells [OoNotice] so.
class _WithNotices extends StatefulWidget {
  const _WithNotices({required this.builder});

  final Widget Function(ShellNotices notices) builder;

  @override
  State<_WithNotices> createState() => _WithNoticesState();
}

class _WithNoticesState extends State<_WithNotices> {
  final _notices = OoFrameNotices();

  @override
  void dispose() {
    _notices.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => widget.builder(_notices.queue);
}

/// The top bar: the wordmark, the page's name where the rail does not show it, the search
/// and the buttons.
class _TopBar extends StatelessWidget {
  const _TopBar({required this.page, required this.actions, this.search});

  final OoPage page;
  final List<Widget> actions;
  final Widget Function(bool expanded)? search;

  /// The page's [name], which on a phone opens what the page is for.
  Widget _purposed(BuildContext context, bool phone, Widget name) {
    if (!phone || page.purpose.isEmpty) return name;
    return Tooltip(
      message: 'About ${page.label}',
      child: InkWell(
        key: const ValueKey('page-purpose'),
        borderRadius: BorderRadius.circular(8),
        onTap: () => unawaited(
          showShellDialog<void>(
            context,
            builder: (context) => ShellDialog(
              title: page.label,
              body: Text(withoutBackticks(page.purpose)),
              actions: [
                TextButton(
                  onPressed: () => Navigator.of(context).pop(),
                  child: const Text('Close'),
                ),
              ],
            ),
          ),
        ),
        child: ConstrainedBox(
          constraints: const BoxConstraints(minHeight: ooTouch),
          child: Row(
            mainAxisSize: MainAxisSize.min,
            children: [
              Flexible(child: name),
              const SizedBox(width: 6),
              Icon(
                Icons.info_outline,
                size: 16,
                color: OoTokens.of(context).muted,
              ),
            ],
          ),
        ),
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final width = MediaQuery.sizeOf(context).width;
    final wide = width >= OoBreakpoints.wide;
    final phone = width < OoBreakpoints.phone;
    final tokens = OoTokens.of(context);
    return SizedBox(
      height: phone ? _phoneBarHeight : _barHeight,
      child: AppBar(
        toolbarHeight: phone ? _phoneBarHeight : _barHeight,
        titleSpacing: phone ? 16 : 20,
        title: Row(
          children: [
            if (wide)
              const FittedBox(fit: BoxFit.scaleDown, child: OoWordmark())
            else if (!phone) ...[
              const OoWordmark(compact: true, size: 26),
              const SizedBox(width: 14),
            ],
            if (!wide)
              Flexible(
                // A long name shrinks to fit between the buttons rather than being cut off.
                child: _purposed(
                  context,
                  phone,
                  FittedBox(
                    fit: BoxFit.scaleDown,
                    alignment: Alignment.centerLeft,
                    child: Text(
                      page.label,
                      style: TextStyle(
                        fontFamily: ooDisplayFamily,
                        fontWeight: FontWeight.w700,
                        fontSize: phone ? 18 : 20,
                        letterSpacing: 1.2,
                        color: tokens.text,
                      ),
                    ),
                  ),
                ),
              ),
            if (wide && search != null)
              Expanded(
                child: Center(
                  child: ConstrainedBox(
                    constraints: const BoxConstraints(maxWidth: 440),
                    child: search!(true),
                  ),
                ),
              ),
          ],
        ),
        actions: [
          if (!wide && search != null) search!(false),
          ...actions,
          SizedBox(width: phone ? 4 : 12),
        ],
      ),
    );
  }
}
