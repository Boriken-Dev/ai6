![Outer Office](../../docs/assets/outer-office-header.png)

# Outer Office

[![Version](https://img.shields.io/badge/version-0.1.0--dev-blue.svg)](https://github.com/Boriken-Dev/ai6/blob/main/CHANGELOG.md#unreleased)
[![License: MPL-2.0](https://img.shields.io/badge/license-MPL--2.0-blue.svg)](https://github.com/Boriken-Dev/ai6/blob/main/LICENSE)
[![Docs](https://img.shields.io/badge/docs-latest-blue.svg)](https://boriken-dev.github.io/ai6/)
[![CI](https://img.shields.io/github/actions/workflow/status/Boriken-Dev/ai6/test.yml)](https://github.com/Boriken-Dev/ai6/actions/workflows/test.yml)

The AI6 operator app for desktop and web (short name OO), where operators deal with
Moneypenny, the AI assistant. **Outer Office talks only to Universal Exports,
AI6's authenticated public API; it never reaches a Station, a provider or M's
credentials.** It shows Station health and the Headquarters Station, the Operation →
Mission → Run board, Mission briefs, live Run terminals, administration and audit.

## Features

- A name opens what it names: an Operation, Mission, Run, Station, Theater, Agent, role or
  pool anywhere on a page is a link through the typed routes (keyboard reachable, underlined under
  the pointer, announced as a link, a full tap target on a phone), and plain text where the person
  may not open that page. A count on Overview opens its page filtered to what it counted. Each
  page has one heading and a line on what it is for, and an empty one says what to do first.
- Stations: health, roles, capacity and the elected Headquarters Station (HQS).
- Operations → Missions → Runs, with state filters; queue a Mission on an Operation
  you hold `mission.create` for, and review Agent-proposed Missions.
- The Tasks page (route `tasks`) lists what Moneypenny or an assistant outside AI6 queued for the person
  ("Queued for you": the Missions table's rows with a "Queued by" column, from `GET /v1/user/tasks`) and what waits
  on them ("Waiting on you": the attention rows and each proposal an outside assistant made, from
  `GET /v1/user/assistant/proposals`). A proposal's card is labelled "Proposed by your assistant, outside AI6",
  shows its request, what it needs, when it ends, an Exposed mark and, when the gateway says `rechecked: false`,
  "Not re-checked at Confirm". **Confirm** posts the digest of the card shown; a `changed` answer replaces the
  card and runs nothing; **Cancel** is `DELETE`. The Missions page has the chips "Mine", "Queued by Moneypenny" and
  "Queued by an assistant" (route fields `mine=true` and `via`), which ask the gateway. The page reads when opened
  and on Refresh, never on a timer, and nothing notifies.
- The Missions page is the queue (with no Mission yet, **New Mission in …** starts the first):
  one row per Mission with its state as a word and icon
  (and why, when the Station says), its Operation and Mission, the Station and Theater of its
  current run, when the board last heard of it (relative, the exact local time and zone
  on hover) and the Agent and role its brief names, newest update first unless the route
  sorts, ties in Operation and Mission order so rows stay put between refreshes. Its state filter
  and counts go by a Mission's state, that of the Run updated last, as Overview and an
  Operation's counts do; the Runs page filters each Run by its own. With the
  `queued` state a strip counts the briefs vetting holds and the Mission proposals waiting,
  each linking to Briefings; neither is ever a row. A Mission no Run has been recorded for is
  a row too: queued, waiting for a place, retrying a start (its failures and next try), a brief no
  Station has taken, or failed before it started, each with the reason the Station gave; Overview's
  Upcoming lists the queued ones. **Mission details** (route
  `missions?operation_id=…&mission_id=…`) opens a read-only detail beside the queue, or in
  place of it in a narrow window: the state and the Run that sets it, every run (its
  Station and Theater as links, why it was lost, its checkpoint branch, the Runs on it
  to open), the brief and the Timeline, the actions the person has and, for a queued
  Mission, the Operation's placement now (what it rules out; hidden when the gateway refuses
  the preview). Closing it returns focus to the row.
- Mission brief view: the brief as a document: its launch context (Agent, role, Station,
  Theater, handler, model, environment variable names only, never values) as the frontmatter
  panel, then the exact instructions as Markdown.
- Documents: briefs, green ink requests, held briefs, a Mission's reviews and a Station's report
  (its Chief of Station's charge) are read from the gateway's document routes (`docs/documents.md`)
  and drawn by `OoDocumentView` (`lib/shell/`) on `OoMarkdown`: the frontmatter panel, then the
  body with its headings, tables and links. Each has **Copy as Markdown**, which copies the
  document exactly as served; issue keys and Mission references open as the gateway resolved them
  for the reader, other web addresses ask first. A Station card shows the first lines of its
  report and **Read the report**; a held brief opens its document under **Show the brief
  text**; a Mission's review section shows each gate's standing and, under it, the votes and
  reasons as the document. Works the same in the web build.
- Live terminals: read-only by default; **Request input lease** takes a write lease.
  Closing a view never stops the Run.
- Mission actions: each Mission card's menu cancels, retries (optionally for another
  Agent), resumes (optionally with a message) or interrupts, offering only what the
  Mission's current state allows and saying why the rest are unavailable; it needs
  `mission.control`, and the outcome the Station reports shows on the card.
- Sleepers: AI6's recurring tasks across the Operations the account reads, each with what starts it
  (a schedule in words, or the event of a source), whether it is stopped, its next window, its last
  result linking to its Mission and whether its current definition is authorized. With
  `mission.control` a row offers Authorize, Revoke, Disable or Enable and Run now, in the gateway's
  words when it refuses; Run now on a standing Sleeper with a Run in flight asks before superseding it.
- Timeline: an Operation's activity newest first (lifecycle, controls, Cables, Sleepers,
  audit), filtered by Operation and Mission, with older pages on request and new activity
  added on top every ten seconds; it needs `audit.read`.
- Accounts, in tabs: **Logins** (each login with its service, pool, state, what is left and when it was last checked;
  a row's menu edits, renames, moves, signs in again or removes it), **Pools** (each pool's service, logins and
  Operations; its menu edits, renames or removes it), **Usage** and, for who has it, **Configuration**. Changing a
  record needs `config.manage` on `config:pool`. **Usage** shows the pool accounts each Operation may draw from, with
  the Runs using
  each against its limit (other Operations' counted, not named), quota used per window, tokens today and until when a limited
  account waits, refreshed every fifteen seconds; it needs `pool.read`. **Read usage now** asks a Station holding the
  account to read its usage from its provider (the refresh reads only the Registry's board, never a provider), and the
  account shows how the last ask went. With `pool.manage`, **Add account** signs in to a service from the page: choose the
  service, open the page it shows or paste what it asks for, and the account is listed when it is done. The pool, its
  Operations, the servers that may use the login and the Runs at once are under **More**, each with a default. **Sign in
  again** stands beside an account that needs a person. **Finish later** closes the dialog and leaves the sign-in under
  way: the next **Add account** shows it.
- Agents (`agent.read`): each Agent of an Operation with its record there
  (Missions done, failed, stalled and the incidents charged to it), the model occupying the
  codename, the clearance it works at, a coming retirement and a promotion waiting for green
  ink; with `agent.configure`, lower its clearance there or restore the configured one.
  An Agent's form lists its models in order (service, model, effort, pool, whether each can run
  now) to add, change, remove and reorder, and how a Run picks among them; its **Models and
  quota** tab shows the same list with the pool accounts and holds.
  Its Roles tab holds the Operation-scoped Agent roles (purpose and policy).
- A Station (route `stations?station_id=…`) is a charge: Online or Dark, the last check-in,
  its roles, running Runs of its capacity, resources as last sampled (**Not reported**
  when it sends none), and **Runs here**, each Mission with an active run there as a
  link to its detail.
- An Operation (route `operations?operation_id=…`) opens a summary: what the person may do
  there, its Missions counted by state (each count links to the Missions in that state), the
  share done, the held briefs and Mission proposals waiting, and its newest activity with
  **View all** (`audit.read`).
- Stations, with tabs for every Station's Theaters, each Station's settings (its Mission
  capacity and resource limits: the free memory and CPU past which it takes no new
  Missions; 0 MiB and 100% turn them off) and a placement preview.
- Overview, the page Outer Office opens on, with the look's map as its background: four
  columns (two on a medium window, one on a phone), each a count that opens its page with
  the list behind it under it, scrolling inside its own panel so the page does not grow:
  Operations (every Operation the person can see, each with the share of its Missions done,
  searchable and filterable by status), Stations (every Station, searchable, online or
  dark), active Missions with Upcoming (queued Missions oldest first, then held briefs, each
  labelled), and waiting Runs with recent activity from the Operations' timelines (with
  `audit.read`); below them what needs
  attention (blocked Runs, green ink requests waiting where the person has
  `approval.decide`, briefs vetting holds and Mission proposals waiting where the person has
  `mission.create`, dark Stations), each saying what, where and when and linking to its page
  or request. It says nothing needs the person only when every source was read; otherwise
  "Nothing found in what loaded" and the sources it could not read by name. With no visible
  Operation it says "No Operations you can see" and that a controller grants access, never
  whether any exist. Operations: each Operation's Missions by
  state; Runs: every Run in a table sorted by any column (a list on a phone).
- The top bar: the OO wordmark, search across the Operations, Missions, Runs and
  Stations on the board (Ctrl+K, or ⌘K on macOS, opens it unless the key would type a
  character into a text field; results say they are "in the loaded board", each opens what it
  names, and a miss says "No matches in the loaded board"), **Ask Moneypenny**, the bell (**Needs a person** and **Worth a look**) (a
  count of the items above, derived and never stored, with no unread state; its menu opens
  each item's page and, under **Your requests**, lists the controls you asked for that are
  not yet applied or refused, offering **Check again** on an outcome unknown), a **Demo
  data** chip in the demo, Settings, and the person's chip (initials, name and
  first directory group) opening a small account panel (name, groups, appearance, **Open my account**, sign-out).
- Freshness: each source (Stations, Runs, Missions, held briefs, green ink, Mission
  proposals, timeline) is read on its own. A failed read keeps that source's last data and
  the page says "Last updated 14:02:31"; while the gateway is unreachable a strip says so
  and when the data is from; a 403 hides a source (it is not shown empty); a 401 signs the
  person out and drops every view, item and request before the sign-in page shows. Every
  time is relative text with the exact local time and zone on hover and in its semantics
  label. A Station that has not checked in for three board intervals reads "No check-in for
  N s" beside its state word.
- A control (cancel, retry, resume, interrupt) is sending, accepted, then applied or
  refused; one still open after ten seconds is an outcome unknown. While a request is open
  the Mission's action menu is disabled ("A request is in progress"); **Check again** reads
  the same control and never posts a second time. Requests are not kept across a reload.
- Configuration records open from Operations, Agents, the Quartermaster pages, Stations,
  Theaters or the relevant **System settings** section. Each family uses the gateway's read and
  manage permissions. The editor shows the revision each Station runs, any refusals and pending
  restarts, and **As configuration** for reading and copying what the files would hold. It says under the text what it left out (a secret: `Left out: session (hidden)`); the copy is the text only. With
  permission to manage a record and a SQL roster, add, edit or remove it in a form the gateway
  describes (below). The roster checks the whole roster first: a refused edit shows why on the field it
  names and changes nothing; an accepted one reaches every Station at its next poll. A save names
  the revision it read: if the record changed meanwhile, nothing is saved and **Reload** shows what
  it holds now. A removal says first what else names the record. Moneypenny's settings are one
  record; after an edit, each setting it leaves different from its default is shown. **Add Operation**
  and **Add Agent**, and an edit and a remove on each one, are on those pages too, with which
  Stations run the change and any waiting for a restart.
- Access: the roles (the built-in `chief` is fixed; role editor with a switch per
  action, greyed with the reason when you do not hold it or the delegation cap withholds it),
  the ordered rules (drag handles or move buttons; Save sends the whole list with the revision
  and a stale one asks to reload), the delegation cap with the settings it reports outside policy, the chief list
  (host chiefs read-only), orphaned rules, the accounts (disable, enable, groups with
  `access.manage`, and a password reset whose new password shows once in a dialog and is kept
  nowhere) and a Check that explains an answer. It shows with `access.read` or
  `account.manage`; an Operation's own policy opens from that Operation's card (`access.read`
  there) and holds only actions within the cap.
- Green ink: the irreversible steps Agents wait to take (scope, Agent, Mission, reason,
  expiry), each approved for a chosen time with an optional note or rejected with a reason
  (`approval.decide`), and the Operation's class authorisations with their uses, revoking
  the live ones (`approval.class`). A Run held for green ink shows `BLOCKED · GREEN INK`.
  Reasons are rendered as Markdown, what they name links to the Operation's Sources, and a request's
  links follow them. A reason longer than eight lines shows its first lines and **Read all**,
  which opens the request as a document (frontmatter, body, **Copy as Markdown**); a shorter one
  has **Open as document**. The Expired tab lists what no one decided in time, and re-arms it. A Mission's
  page says what a stopped Run waits for (a check, by a charge or a person, or the end of a limit), and
  shows its Agent's final report and any verdict, and takes one with `mission.verify`.
  The Missions board counts the Missions that ended and wait for a check (`verifying`). Such a Mission's page
  shows each deliverable with the latest probe of it (found, missing, unprobed or failed), the final
  report, and, with `mission.verify`, Probe now and Verify done, Redispatch (as the next run,
  with an amendment) and Failed, each with a required reason, and the verdict (confirmed, disputed,
  failed verification); the same three decisions are in the Mission's actions menu on the board and in
  the table. Without `mission.verify` the page says what deciding needs. After a decision a message
  says where the Mission stands.
- Agents, Accounts and Green ink open on **All Operations**: every Operation the person
  may read there, each one's rows under its name, an Operation that could not be read named with
  why. The picker narrows to one (`operation_id` in the route), and an action on a row goes to
  that row's Operation. The table's one **Add filter** narrows by a field the shown rows hold (Agent, Mission,
  pool), each a chip that removes it. Below 900 wide a table is cards, one card per entry with its actions at its end; density and Columns go and a Sort menu gives the sort a header gave.
- Moneypenny, the assistant: **Ask Moneypenny** on every page opens a chat with her (see
  Layout for where it goes and its shortcuts), where the profile says the gateway serves her;
  elsewhere the app offers no card, button or chat for her and Settings says she is off and who
  can change that. She greets the person only once her socket says she is ready; a socket that
  fails, closes or stays silent past `[chat] connect_timeout` says so with **Try again**. She
  answers from AI6's records, through tools that run with the signed-in operator's own
  permissions, shows tables, charts, cards, timelines and diffs rendered by the app, offers
  pages as cards (the page and its filters as chips, and **Open**, which only reads and
  shows **Opened by Moneypenny** on the page), and
  proposes changes the operator confirms or cancels (the exact request is shown, with what
  she had read, the page it affects as a chip that only opens it, and how it stands:
  Waiting for you, Applying, Applied, Refused with the reason, Cancelled, Expired, or an
  outcome unknown when it has been applying for thirty seconds); **Stop**
  ends an answer she is still giving. **Copy** beside each of her answers copies it as she wrote
  it, Markdown included, and any text in the app can be selected and copied. Her menu's **Export
  conversation** saves the conversation as Markdown: a download in a browser, a new file in
  Downloads on a desktop. Her menu opens **Her memory of you**: the Reports page on the
  `memory` kind, where the entries she keeps of the operator are searched, opened, saved, added or forgotten
  (after a confirmation), beside everyone's and each Operation's memory, tradecraft, rules and contacts the
  operator may read, with a mark on what an exposed Run wrote and what Agents proposed for it. See the
  [assistant guide](https://boriken-dev.github.io/ai6/assistant/) and
  [reports](https://boriken-dev.github.io/ai6/reports/#knowledge).
- Pages she publishes (a dashboard of live data, a report or a file) appear in her chat as a
  card: kind, size, expiry or **Remembered**, the feeds it reads and whom it is shared with.
  **Open** launches it in a new browser tab (the system browser on a desktop), never inside
  the app; the menu opens it with the network off, remembers or forgets it, shares it (one
  `person:`, `group:`, `account:`, `compartment:` or `operation:` subject a line) and deletes
  it. Her menu's **Her pages** lists your pages, then those shared with you, which say whose
  they are and only open. Only you, and whoever you share a page with, can open it.
- Her menu's **Your agents** (`#/own-agent`) connects, lists and disconnects relays running on
  your own machine (`ai6 theater dial`). It opens with plain words on what reads still stay
  in AI6 and what AI6 cannot enforce once an agent runs outside a Theater. With
  `assistant.own_agent`, **Connect an agent** asks Universal Exports for a one-time code with
  a countdown and shows the `ai6 theater dial` command with the gateway WebSocket URL and
  peer ID filled in (copying pipes the code on standard input rather than putting it on a
  command line); pending relays show a **Confirm** action with the peer ID to compare against
  the relay's output before activating tools. Anyone signed in can still list and disconnect
  their own links behind a confirmation when the page loads.
  Below them it lists the agents a browser provider offers (`document.acp`: **Ask for my agents**
  on a click, **Try this agent** to connect and see whether it takes AI6's tools) and the agents
  added by hand (address plus a pinned or paired key; a web page dials only `[oo.agents] origins`).
  It says a provider's connection ends with the tab, names WebMCP when the browser has it, and
  lists the `oo` values outside policy `default` with their key, value, rule and note. A provider agent is given AI6's MCP as an `http` entry
  with a token from `POST /v1/user/assistant/mcp-tokens` when a conversation uses it; the page
  only tries the connection.
- Where she runs: a new conversation offers **Pool** (the default) or each connected agent by
  label, and the choice is fixed for that conversation (`runner` in `hello`). On an agent's
  conversation a **Permissions** chooser (Manual by default, Plan, Auto, Full access in the
  warning colours), the agent's own model and effort pickers, and a warning strip above the
  composer that cannot be closed sit in every layout and window. A tool request in Manual mode
  is a card with **Allow once**, **Refuse** and the time left, counted down from the card's
  `expires_at`, the deadline the gateway enforces; a proposal says it came from your agent,
  outside AI6. When the gateway says the link is lost (`link` in `ready`, and a `link` frame
  after) the composer is off and the chat offers
  **Reconnect instructions**, **Download** and **New conversation from this one**, never
  Pool for the same conversation.
  The agents a browser provider offers (verified ones, unless `[oo.agents] unverified` allows more)
  and the hand-added agents whose key is pinned are offered beside them. The page speaks ACP to
  such an agent itself: it opens with AI6's MCP as an `http` entry under a token for that
  conversation (only when the agent takes one), her context and the page at the head of the
  first prompt, its tool requests are the same cards (decided by the mode), the strip adds that
  the connection ends with the tab, and the token is withdrawn when the conversation ends or the
  page closes. Hand-added agents are dialed on the desktop by a child `ai6ctl agent dial` found
  in `AI6CTL` or beside the app (on `PATH` only with `[oo.agents] ai6ctl_from_path`); the web keeps its note that it cannot.
- Audit log for operators with `audit.read`, each action in words with its name on hover;
  the account page (`#/profile`, tabs Overview, Permissions with a tester, API keys, Compartments,
  Moneypenny memory, Preferences and Audit trail) and sign-out.
- Sign-in: the wordmark over the look's wallpaper, the account and password form, and the
  reason a try was refused; the login limit's wait counts down and holds **Continue**.
- Five looks, each with a light and a dark side: Office (the default), Dossier, Black Ops, Red File
  and High contrast. A look is one choice and the mode (System, Light or Dark) another; both are kept
  in the person's settings record at Universal Exports, and the app recalls the last ones before
  sign-in. Settings (the person's chip in the top bar) show each look as a tile with a picture of both
  sides, a line on its character and a check mark on the chosen one; a choice applies at once.
  Every colour text is drawn in reaches WCAG AA (4.5:1) where it is drawn, panels over art included;
  each side's eight chart colours stay apart for colour-blind readers. The system's reduced motion
  stops the transitions, and while it asks for high contrast every look is drawn in High contrast's
  colours (7:1), with no glow, decorative gradient or picture. The person's **Wallpaper** choice puts
  art behind sign-in, the Overview hero and empty pages only; Red File and High contrast have no
  wallpaper. The hero is decorative: a world map with glowing routes (Office's dark side as drawn,
  Black Ops quieter in its greys, Red File in its crimson), a Westminster skyline (Dossier's dark
  side), or pale cartographic contours on paper (the light sides); nothing is plotted on it, and its
  text sits on a solid panel. Accent edges and glow mark only the selection and the primary action.
  Large icons (stat tiles, recent activity, the phone menu) are duotone drawings of the kit's icons
  in the look's accent.

## Forms

`lib/forms/` draws a schema and a form from anywhere and gives back a value; it knows no kind of
record. The types in the `ai6` crate declare every field once (title, words, default, choices,
section, whether it is rarely changed), and `GET /v1/user/roster/{kind}/schema` serves them.
`guatiao_intake` judges the form: whether it fits, the layout, and which fields show. Caney's `caney_forms` hosts it
in a page, a dialog or a bottom sheet: Save and Close, the question before changes are lost, and each refusal at its
field. The record's
`format` names what a field refers to (`record:agents`, `reported:handlers`), and the page says what
to offer for it (`lib/roster/record_editor.dart`). `assets/record_forms.json` holds the same answers
for the preview's summaries and the tests; a test in the `ai6` crate fails when it is stale, and
`cargo run -p ai6 --features cli --example settings_reference` writes it.
The same example with `-- --check` checks it alongside the generated settings.

`[oo]` is declared the same way, on `OoSettings` in the `ai6` crate.
`lib/settings/oo_settings.g.dart` holds its schema and form and each default as a constant, since a
`const` constructor needs one; `lib/settings/oo_schema.dart` reads a file by that schema, and the
operator menu draws it as a form. `cargo run -p ai6 --features cli --example settings_reference`
writes the file, and a test in the `ai6` crate fails when it is stale. A new key is added on the
struct, not here; a test in `test/oo_settings_test.dart` fails until `OoConfig` holds it.

The lists of words the app offers (actions, states, verdicts, kinds of record) and the catalog of
Moneypenny's views come from the gateway after sign-in: `lib/wire/vocabularies.dart` reads
`GET /v1/user/schemas` and `lib/assistant/views_catalog.dart` reads `GET /v1/user/view-catalog`.
`lib/wire/vocabularies.g.dart` and `view_catalog.g.dart` are the copies of the version the app was built
with, for the preview, the tests and a gateway that does not serve them; `app_routes.g.dart` is the
table of the app's pages and their fields, and `enums.g.dart` holds the enums the app must know when
it is built (the permission modes and what each lets through among them), which only a new build
changes. The same `settings_reference` command writes them all.
[What Outer Office reads from the gateway](../../docs/clients.md#what-outer-office-reads-from-the-gateway)
says what happens when the two are of different versions.

The forms need the `guatiao_intake` surface and `ai6.cfg` the `guatiao_serde` one (`lib/settings/oo_config.dart`
reads and writes it in TOML, JSON or YAML through that package): `web/ai6_guatiao.wasm` on the web, built below,
and on desktop the libraries the two build hooks bundle.

## Toolchain

The app builds for Linux, Windows, Android and the web; a checkout has no macOS runner, so on macOS
it runs `flutter test` and the web build.

Native desktop Run windows use Flutter's first-party Desktop Windowing API, which is
experimental and only on Flutter `main`, so the app builds with the Flutter commit
[`tools/sdk/sdk.lock`](../../tools/sdk/README.md) names. From the repository root:

```sh
sh tools/sdk/bootstrap.sh          # or: pwsh -File tools/sdk/bootstrap.ps1
. ~/.ai6-sdk/env.sh                # or: . ~/.ai6-sdk/env.ps1
```

That SDK lives under its own directory, so any other Flutter on the machine is unchanged, and the
file sets `FLUTTER_WINDOWING`, which turns the windowing API on for this shell only. Then, from
this directory:

```sh
flutter pub get --offline --enforce-lockfile   # with AI6_OFFLINE=off in .env: flutter pub get
flutter analyze --fatal-infos
flutter test
flutter build linux --debug        # or: flutter build windows --debug
dart run tool/build_guatiao_wasm.dart
flutter build web --release
dart run tool/cdn_files.dart fill --deps "$AI6_SDK_DEPS"   # PowerShell: "$env:AI6_SDK_DEPS"
```

The first command is what keeps the rest offline: pub's own `--offline` is a flag, not a setting, so a
`flutter build` or `flutter test` would otherwise run a `pub get` that may reach the network; it skips
it once `pub get` has written newer files than `pubspec.yaml`. `tools/sdk/README.md` has the rest.

On Linux the runner (`linux/runner/my_application.cc`) draws with the engine's software renderer (Skia; Impeller has
none) when the display is X11 and `FLUTTER_LINUX_RENDERER` is not set, since with OpenGL the first window under Xvfb
stays black (the engine logs that it timed out waiting for an OpenGL frame; release build, Mesa software GL, arm64); on
Wayland the engine keeps OpenGL. It has not been tried on an X11 desktop with a graphics card: a person who has one starts
the app with `FLUTTER_LINUX_RENDERER=opengl` to have the card draw, and if the driver does not serve the context a window
stays black or the app ends, at its first window or as Moneypenny's own window opens (what was typed there and not sent
is lost). Without the variable it starts again with the software renderer. Its application id is `Dev.Boriken.OuterOffice`, the name the
notices carry (`lib/app_name.dart`). Dropped and pasted pictures and the notices are caney's: GTK 3 over `dart:ffi`, and
`org.freedesktop.Notifications` on the D-Bus session bus.

Every web build, a release one included, runs `tool/cdn_files.dart fill` after
`flutter build web`: it puts the fallback fonts into `build/web` (below).

The built bundle has no base path of its own: `web/oo_base.js` (the first script in `index.html`) sets
the document's base to the directory the page was loaded from, so one `build/web` serves at `/`, `/oo/`
or any other mount path with no build flag. Serve a mount path with a trailing slash; a server must
redirect `/oo` to `/oo/`, since without the slash the base would be the parent directory.

An image with all of this in it, on any base and any Flutter, is one `podman build` away:
`containers/README.md` on the
[`deps` branch](https://github.com/Boriken-Dev/ai6/blob/deps/containers/README.md).

The Windows runner uses the Skia renderer until Impeller with native windowing is verified
across Windows GPUs.

## Android

The application ID is `dev.boriken.outeroffice`, the only permission asked for is the network, and
the app supports Android 7 (API 24) and later. With the `android` group of the SDK installed
(`--groups core,app,android`), from this directory:

```sh
flutter build apk --release --target-platform android-arm64
```

Only arm64 is built: without `--target-platform` the build hooks of the native libraries compile for
every ABI. Gradle and Maven artifacts are fetched from the network. A release is signed with the key
`android/key.local.properties` names (`storeFile`, `storePassword`, `keyAlias`, `keyPassword`; the
file is ignored by git), and with the debug key without it; `flutter build apk --debug` needs none.

The first start asks for the gateway's address (a name alone is taken for `https`), tries it and
keeps it; a build with `--dart-define=OO_API=...` asks nothing. The sign-in page changes it. The
token is kept encrypted under a key of Android's keystore and renewed at the next start; signing out
deletes it. The app trusts what Android does, the authorities a person added in Android's
settings included, read at start and again on the way back to the app. A certificate the device does
not trust is refused, and the page names its issuer and says where to add that authority.

Sign-in is by password and second code. Passkeys, a browser sign-in that returns to the app,
saving a document as a file, pasting a picture from the clipboard, notices while away and windows of
their own are not there on Android. The system's Back closes a dialog, a sheet or the chat, then
returns to the page before, then leaves the app.

## Quick start

A demo board with sample data and no network connection. Moneypenny answers there from a
short scripted sample, labelled "Sample conversation — demo": canned replies to her quick
questions (one with a table and a chart, one with a proposal whose Confirm and Cancel change
nothing) and one reply to anything else. A signed-in app never uses the script.

```sh
flutter run -d web-server --web-hostname 127.0.0.1 --web-port 7357 --release --dart-define=OO_DEMO=true
flutter run -d windows --dart-define=OO_DEMO=true
```

Open `http://127.0.0.1:7357` for the web build.

## Connecting to Universal Exports

| Build define | Effect | Default |
| --- | --- | --- |
| `OO_API` | Universal Exports origin for desktop builds | `http://127.0.0.1:7082` |
| `OO_DEMO` | `true` shows sample data (a record of each kind a form opens, a secret provider holding a secret, one empty kind and one very long name, opened for a change the preview does not save) and makes no connection | `false` |

Web uses its own origin: a reverse proxy serves the build and passes `/v1/` to Universal
Exports on one HTTPS origin, which is the gateway's `public_origin`, so a live web build opened
straight from the Flutter dev server cannot sign in. [Access and
sign-in](https://boriken-dev.github.io/ai6/access/#signing-in-from-a-browser) lists what the proxy must
pass. The sign-in page asks `GET /v1/auth/methods` what the gateway accepts and shows, through caney's `SignInFlow` over `lib/shell/sign_in_backend.dart` (one tab per method, a picker on a narrow window), its name and
password form, the button of an organization proxy that vouches for the person, or both, on web
and desktop alike; a gateway that cannot be reached shows **Try again**. The bearer token is kept in memory only (Android also keeps it in the keystore, see above), and signing out revokes it. On the web
a sign-in also gets an HttpOnly session cookie that this code cannot read, nothing else is kept, and
a reload asks `POST /v1/auth/resume` for a new token and goes back to the page the URL names and the
last conversation. So someone with the browser open on that machine stays signed in while it is used and up to `[gateway]
session_idle` (thirty minutes) after, until they sign out; `[gateway] session_cookie = false`
turns that off and a reload signs in again. The desktop app has no cookie: closing it signs out. An
open app renews its token `[refresh] renew_before` ahead of the idle deadline while the person
works, and with no input asks "Stay signed in?" with a countdown instead. Signing in again goes back to the last conversation, kept per person on the device
([Staying signed in](https://boriken-dev.github.io/ai6/access/#staying-signed-in)).

The board reads what the page shown displays every three seconds (`[refresh] runs`), such
as `/v1/missions` on Missions and nothing on Audit; what only the bell and the search need
every fifteen (`[refresh] slow`); and the person's profile every minute (`[refresh] profile`).
While the tab or window cannot be seen it reads everything once a minute (`[refresh] hidden`),
and it catches up as soon as it can be seen again or another page opens. Universal Exports
filters them by `mission.read` per Operation. A Run view uses a DipTel stream
on the browser's Noise link when the browser supports X25519. The plain
WebSocket path exchanges a Run-scoped grant for a one-use HttpOnly cookie.
Both paths decode DipTel frames with Guatiao's Dart receiver and draw them with
caney's terminal (`lib/terminal/`), resuming from the last event after a disconnect.
An open Run keeps its text and scrollback while you move between its tabs, narrow
the window or open its own page. Without the input lease it is drawn at the size the
gateway says the program has; with the lease, or where the gateway says none, your view sizes
it. The terminal has copy, paste, find, links and, on
a phone, a row of the keys a phone lacks; a paste of several lines asks first.
Ctrl+Plus, Ctrl+Minus and Ctrl+0 change the size of its text, which is kept with your settings
(`[oo.terminal] font_size`). On the web the terminal is loaded with the first one
you open.

The web build loads Guatiao's WebAssembly wire runtime from `web/ai6_guatiao.wasm`, which
is generated and ignored: run `dart run tool/build_guatiao_wasm.dart` after `pub get` and
before a non-demo web build. It builds `wasm/`, a member of the repository's Cargo workspace
that links guatiao's core, `guatiao-intake` and `guatiao-serde` (JSON, TOML and YAML) at the
revision in the root `Cargo.toml`, with `Cargo.lock` and the Rust `tools/sdk/sdk.lock` names;
it says what is missing, and needs no network with the SDK's offline switch on. The record forms
and the configuration reader run in the same module. This step also stages the pinned browser
Noise module from the locked SDK mirror for same-origin loading. To stage only
that module, run `dart run tool/build_browser_link.dart`. Set
`AI6_BROWSER_NOISE_CHECKOUT` to use a local checkout containing the pinned
`coqui-peer-noise` revision.

## Icons and marks

Outer Office's mark is a pair of O letters in a rifled bore. It is the app's icon (web page,
installed web app, Windows, Linux), its wordmark on the sign-in page and the top bar, the web
splash and the Windows notices. AI6's shield and seal and Universal Exports' globe are the
documentation's. Moneypenny keeps her portrait, `assets/brand/moneypenny-128.png`.

Provenance: the marks are vector masters in `assets/brand/`, drawn 2026-10-30 by Claude
(Anthropic, `claude-sonnet-5-5`) as plain SVG geometry, after concept sketches made with an image
generation tool, none of which is traced or shipped; no font, stock or reference art is in them.
Every raster icon is exported from those masters by `tool/brand_icons.dart`
([which file, from which master, at which size](assets/brand/README.md)). After a change to a
master:

```sh
flutter test tool/brand_icons.dart        # writes the exports
flutter test test/brand_icons_test.dart   # fails when one no longer matches its master
```

On Linux the build's bundle holds the icon theme files and `Dev.Boriken.OuterOffice.desktop`
under `share/`. The runner gives its windows the icon from there; on Wayland a compositor takes it
from the installed desktop entry, so a package copies `share/` under its prefix and puts
`outer_office` on `PATH`.

## No outside requests by default

Outer Office ships everything it shows: the Roboto font (Apache-2.0) for text and the
Cinzel font (SIL Open Font License 1.1, version 2.000) for the wordmark and section labels,
both in `assets/fonts/` and listed on the app's licence page, Material icons, the design
kit's icons and their duotone drawings, the wallpapers and the hero art.
The web build loads its engine (CanvasKit or skwasm) from its own `canvaskit/` directory
and the fonts for characters Roboto lacks from its own `assets/fonts/fallback/`, so by
default the browser fetches nothing from any origin but the one serving the app. Desktop
builds never use a CDN: the operating system's fonts cover other scripts and emoji there.

The hero art in `assets/heroes/`, each file named by its width and chosen at run time by the
box's physical size (`OoArt`; `[oo.art] max_width` in `ai6.cfg` caps it): `map-940.jpg` and
`skyline-774.jpg` cut from the AI6 brand banners; `paper-1536.jpg`, the bottom 454 px of a
1536×1024 picture, and `paper-940.jpg`, its 940×278 crop at the left edge, 746 px down, made with a built-in image generation tool on 2026-10-29 from a written prompt and no
reference images (pale ivory paper, thin taupe coast-like contours and drafting arcs at the
left and right edges, a blank centre, no text, labels, routes or markers), mirrored so its
contours sit on the right, clear of the hero's text panel, and saved at JPEG quality 92.
The `-2560` and `-3840` files are enlarged from those pictures with Real-ESRGAN (BSD-3-Clause),
`realesrgan-ncnn-vulkan` from release v0.2.5.0, SHA-256 of the Windows zip
`abc02804e17982a3be33675e4d471e91ea374e65b70167abc09e31acb412802d`: the map and skyline from the
banners' lossless crops with the `realesrgan-x4plus-anime` model, the paper from `paper-1536.jpg`
with `realesrgan-x4plus`. Each is blended 70% with a bicubic enlargement to keep the art's tone,
then resized and saved at JPEG quality 92. The model invents the added detail, so it is decoration
and shows no real geography or building.
The wallpaper in `assets/backdrops/` is one drawing, `wallpaper.svg`, made into a picture for the window
in each theme's colours (scaled while the window changes size, made again once it has outgrown the
picture and stands still): its graph and circles were measured from the AI6 brand pack's pictures,
which it replaces, and its label, `wallpaper-label.svg`, is outlined from Roboto, so no font is
involved. It is crisp once the window rests, and the label is left out where it would not fit whole.

The fallback fonts are the 728 files the Flutter web engine can ask for: the Noto families
(SIL Open Font License 1.1, `licences/Noto fonts.txt`) and one Roboto. Chinese, Japanese and
Korean are most of their 36 MB. The engine fetches a file only when the text needs one of its
characters; CJK comes in slices of about 60 KiB, emoji in ten of about 200 KiB.

They are not in this repository. `tool/fonts.sha256` lists each with its SHA-256, and
`dart run caney:fonts` places them. `tool/cdn_files.json` lists the engine's own files for each
Flutter engine in its `engine_revisions`, those under `/flutter-canvaskit/<revision>/`: the
engine `tools/sdk/sdk.lock` names, and maybe others, such as that of a vendored SDK.

- `dart run tool/cdn_files.dart fill [--deps DEPS] [--web build/web]` checks the build's engine
  files against its engine's entry and puts the fonts into the build, each held to its digest.
  A build of an engine the list does not name gets the fonts and a warning, with no engine
  check. With `--deps`, a checkout of this repository's `deps` branch, the fonts come from
  `DEPS/cdn/` and no network is needed; otherwise they come from `fonts.gstatic.com`.
- `dart run tool/cdn_files.dart mirror --out DIR` writes every file of both lists to
  `DIR/<host>/<path>`, which is how `deps` keeps its `cdn/`.
- After a Flutter update, `dart run tool/cdn_files.dart update`, after `flutter build web`,
  rebuilds the engine's list (`add` in its place keeps the other engines), and
  `dart run caney:fonts --to build/web --no-monospace --digests tool/fonts.sha256 --write-digests --yes`
  writes the fonts' list anew; its diff is the review.

The licence page names the crates of the native libraries and of the web build's module, and the
fonts, from `assets/native_notices.txt`. `dart run tool/native_notices.dart` writes it from the
Guatiao revision `pubspec.lock` pins and the texts in `licences/`: run it when either changes.

A web deployment may opt in with `[oo.assets] cdn` in the public `ai6.cfg` beside `index.html`,
read by `web/flutter_bootstrap.js` before the engine starts:

| `cdn` | Fetched from outside |
| --- | --- |
| `"none"` (default; also a missing, unreadable or unknown value) | nothing |
| `"fonts"` | the fallback fonts, from Google Fonts (`fonts.gstatic.com`) instead of the build |
| `"all"` | those fonts, and the engine from Flutter's CDN (`www.gstatic.com`) |

```toml
[oo.assets]
cdn = "fonts"
```

That file is `ai6 config public --config /etc/ai6/ai6.cfg --output /srv/web/ai6.cfg`, written beside
the deployed build: it holds `[unex] url`, the host's `[unex] public_origin` when it has one, and
what the page needs of `[oo]`, from an allow list. A web
build never bundles a host's own `ai6.cfg`, and `test/oo_config_test.dart` fails if `web/` holds one.

`test/no_cdn_test.dart` fails if the page or the bootstrap names a CDN host, if the
default stops loading the engine and fallback fonts from the app's origin, or, given a
`build/web`, if a listed font is missing from it. Moneypenny's linked pages are separate
pages and may load what they need.

## Layout

A top bar, a rail of pages and the page, Overview after sign-in. The rail groups its pages by
what a person is asking. **Work** holds Overview, Missions, Runs, Charges, Green Ink, Briefings, Tasks,
Reports and Sleepers. **Operations and people** holds Operations and Agents, including Agent roles.
**Quartermaster** holds Loadouts, Overlays, MCP Servers, Accounts, Sandboxes and the Vault (page `secrets`:
the secrets, and under Connections the stores they come from).
**Machines** holds Stations and Theaters. **Administration** holds Access, Compartments, System
settings, Timeline and Audit. A page shows only with its permission, and a group with no page
left does not show. From 1200 px wide the rail has labels beside its icons; from 900 px it is
icons with each label on hover, the groups set apart by a line; narrower it opens from a menu
button, one view at a time, its pages as rows with icon tiles. Below 600 px (a phone) the first
pages sit in a bottom bar, **More** opens the same drawer, and the top bar keeps the page title,
search, Moneypenny, the bell and the person's initials; Overview is one column, tables are
lists, and Moneypenny's chat fills the screen.

Open the command palette from the search button or with **Ctrl+K** (**⌘K** on macOS).
It finds pages and settings you can open, and entities already loaded in Outer Office.
Type **>** for actions, or press **Enter** to open the first result.

How often each page asks again (`[oo.refresh]`), how a Mission control is followed
(`[oo.controls]`), how much the timeline and audit log ask for (`[oo.pages]`), the live terminal's
scrollback and reconnects (`[oo.terminal]`) and how much a text field takes (`[oo.limits]`) are
`ai6.cfg` tables too; every key is optional and the example shows the defaults. On the desktop the
app reads the same `ai6.cfg` as the other programs on the machine (`AI6_CONFIG`, else the user's
then the system's configuration directory), and takes `[unex] url`, `ca_file`, `negotiate` and `spn`
and `[oo]`. `[unex] negotiate` says when the app signs in by itself with the Kerberos ticket the computer
holds (`lib/sso/`): a browser sends it for sites it trusts, the Windows app takes it from the logon
session, and other desktops have none ([Single
sign-on](https://boriken-dev.github.io/ai6/access/#signing-in-with-the-computers-account)).

Open **Account → Preferences → Outer Office settings** to edit these settings. The web app
starts from the deployment's settings and saves your edits with your account in Universal
Exports. Reload the page to apply them. The deployment's `[oo.assets] cdn` selects the engine
and fonts before sign-in. On desktop, the form saves to the local `ai6.cfg` and takes effect
when you restart Outer Office.

Moneypenny's chat is hidden behind the top bar's Moneypenny button until opened; a dot on
the button says she answered or proposed something meanwhile. Docked, it sits beside the
page from 1200 px wide (drag the handle, or focus it and use the arrow keys, to make it 320
to 720 px wide; `ai6.cfg`'s `[oo.chat]` changes these and its other sizes, see
[Configuration](https://boriken-dev.github.io/ai6/clients/#outer-office-unex-and-oo)), is a modal sheet over the
page from 900 px, and fills the screen below
that. Expanded, it takes the centre, the rail stays, and the page keeps its scroll and
filters for **Back to …**; below 900 px it is the same as docked. **Float over the page** makes
her a panel over the page that is moved by its bar, resized by its edges and docked left or right
(its place and size are kept in `[oo.chat]`, and stay inside a smaller window). **Pop out** moves
her into a window of her own, "Moneypenny | Outer Office": a native window on desktop, a browser
window on the web that is another view of the running app (no second sign-in, copy or draft);
closing it brings her back where she was, and where no window can open she floats and says why
once. Every layout shows the same conversation.| Outer Office"; closing that window brings her
back. Every layout shows the same conversation.

| Keys (macOS) | Effect |
| --- | --- |
| Ctrl+Alt+I (⌃⌘I) | Open the chat where it was last open and focus the composer; focus it if open; hide it if it has focus |
| Ctrl+Alt+Shift+I (⌃⌘⇧I) | Expanded or docked |
| Ctrl+Alt+O (⌃⌘O) | Pop out, or bring back |
| Esc | In the composer: back to the page; expanded: docked; sheet or full screen: hide |
| Enter, Shift+Enter | Send; a new line |

A key that types a character in a text field is left to it, so AltGr layouts (where Windows
reports AltGr as Ctrl+Alt) keep typing. The layout and width are kept in the person's gateway
settings and follow their sign-in across devices. A phone starts with the chat hidden. **Open
Moneypenny's links at once** in her menu (off by default) opens
each page card as it arrives, except while a dialog covers the page.

Account → Preferences shows the deployment's `[oo]` defaults with the person's choices over
them. Desktop and web both save the record at `/v1/user/oo-preferences`. The first successful
sign-in after an upgrade moves the earlier appearance, table and chat choices into that record,
preserving fields already set there.

Web starts the engine in multi-view mode in Chrome, Edge and Firefox (`web/flutter_bootstrap.js`, from
caney's), with the page as the first view: wide windows keep the board beside the selected Run,
narrow windows navigate to it in-page with browser back, and Moneypenny's window, when popped out,
is another view of the running app. Native desktop opens each Run, and Moneypenny when popped
out, in its own window sharing the board's state.

## Development

```sh
dart format --output=none --set-exit-if-changed lib test
flutter analyze --fatal-infos
flutter test
```

`test/run_connection_test.dart` decodes the protocol vectors in
`crates/ai6-diptel/tests/vectors/`, so run tests from this directory inside the repository.

## License

MPL-2.0. See [LICENSE](https://github.com/Boriken-Dev/ai6/blob/main/LICENSE).
