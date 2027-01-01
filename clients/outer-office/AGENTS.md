# Outer Office — contributor notes

Outer Office (short name OO) is the AI6 operator app (Flutter desktop, web and Android); Moneypenny
is the AI assistant inside it. It talks only to Universal Exports, AI6's authenticated
public API. Build defines and stored preference keys use the short name (`OO_API`,
`OO_DEMO`, `oo.pre_sign_in_look`); the directory and Dart package keep the long one.
Colours come only from `OoTokens` (`lib/theme/`); icons from the design kit's SVGs through
`OoIcon` (line, small sizes) and `OoDuotone`/`OoTile` (`assets/icons/duotone/`, drawn in the
sentinel colours `#F6D58E`, `#B9832F`, `#2A1C08` that `OoDuotone` swaps for the look's);
Cinzel (`ooDisplayFamily`) only for the wordmark and section labels. The wallpaper
(`OoBackdrop`, one SVG recoloured from `OoWallpaper`, painted only as the picture `OoWallpaperBuilder` makes of it) and the map art (`OoMapBackground`, the Overview page's background only;
files by width in `OoArt`, each within `ooArtBudget`) never sit behind tables,
terminals, Run pages, dialogs, green ink, briefings or the chat, and nothing is plotted
on the hero. Ornament (glows, decorative gradients, art) reads `OoTokens.decorated`, which
high contrast clears; never infer it from colours. Accent edges and glow belong to the
selection and the primary action only. `test/contrast.dart` lists the pairs text is drawn
with and checks each side's chart series: a new text use on a new background joins that
list.

A look is one thing and light or dark another. `ooLooks` (`lib/theme/oo_looks.dart`) makes the looks,
each caney's `AppLook` with a light and a dark side from `oo_tokens.dart`, and caney makes the theme;
`_refine` there holds the few component themes Outer Office draws otherwise, and nothing else sets one.
Ask the theme in force (`OoTokens.of`, `TerminalLook.of`, `Theme.of`) and never the choice: what is drawn
is also the system's to say. `MissionBoard.look` is what is chosen (an empty key is one nobody chose),
`MissionBoard.looks` (`OoAppearance`) what every window of the app draws with; a choice goes through
`looks.choose`, which stores only the keys it sets and System as `system`. `ooBrand` has no accent, since
caney lays a brand's accent over every look. `test/looks.dart` names the sides for tests, and
`checkLook` must stay empty for each look. The splash's colours in `web/index.html` are Office's two
sides, chosen by `caney_mode.js` before the app runs.

The marks are SVG masters in `assets/brand/`; every icon (web, Windows, Linux, the macOS and Android
sets, the docs' logo, the splash's inline drawing) is exported by `tool/brand_icons.dart`, run with
`flutter test tool/brand_icons.dart`, and `test/brand_icons_test.dart` fails on a stale one. Never edit
an export. Moneypenny's picture is her portrait, not the drawn mark.

## Boundaries

- Universal Exports owns Station, Mission, Run and terminal-stream state; the app only presents it.
- Never pass M's ingress credential to this application.
- Do not put attach tokens in URLs, browser storage, logs or UI text.
- Terminal input requires an explicit user-scoped write lease; keep viewing read-only by default.
- A window closing only closes the view. It never stops or resumes the Run.
- Treat API fields as untrusted input and keep terminal bytes separate from lifecycle metadata.
- Moneypenny's views (`lib/assistant/`) are A2UI v1.0 payloads validated against AI6's
  `dev.coqui.ai6/views/1.0` catalog, read from the gateway (`lib/assistant/views_catalog.dart`), and rendered with
  `a2ui_flutter`'s `A2uiSurface` and the app's own widgets under `material_ui` (never
  `basic_catalog.dart`): never render model-written HTML, run a script or follow an outside
  link; a view the parser refuses is shown as refused with its reason. Proposals run only on
  the operator's Confirm. `test/fixtures/assistant_views.json` is shared with the gateway's
  tests: change both sides together.
- Words, choices and labels are the gateway's: `Vocabularies.current` (`lib/wire/vocabularies.dart`, from
  `GET /v1/user/schemas`) and the pages' fields and tabs (`lib/wire/app_routes.g.dart`). Never write such a list in
  Dart, a set of states included; add it to `crates/ai6/src/wire/vocabularies.rs` and generate. What the code has to
  switch on (a permission mode) is an enum of `lib/wire/enums.g.dart`, generated from the Rust enum. A word the app does not know is shown as it
  came, never an error, but one from a link only on the filter a person can remove; a gateway without the routes leaves the
  bundled lists in force. `test/gateway_versions_test.dart` holds both directions.
- What AI6 knows (memories, tradecraft, rules, contacts) is on the Reports page (`lib/reports/`), by kind and
  topic: `loadReports` reads `global`, the person's own `person:ID`, each Operation and a search per known kind
  (the shipped guides, and what a compartment gives); the gateway decides what a person sees, never the app.
  A save is `POST` or `PUT /v1/reports` from `KnowledgeEditorPage` and names the revision it opened, a forget
  `DELETE`, a proposal is decided by `PUT ./assessment` (`accepted` or `no_action`), a built-in (`built-in.` ID)
  is read only and overridden by filing a `global` Report with its title, and **Download as Markdown** saves
  `GET /v1/reports/{id}/document`. A refusal shows in Universal Exports' own words. There is no memory route:
  Moneypenny's menu opens `/reports?report_kind=memory`.

- `lib/forms/` renders any schema and form and names no kind of record, which
  `test/record_forms_test.dart` checks; what is about the roster is in `lib/roster/`. No field,
  title, default, choice or bound is written in Dart: the app shows what the route sends. A record
  type's change regenerates `assets/record_forms.json` (see `README.md`).
  A provider's settings are parts of the record's form: `lib/roster/provider_parts.dart` answers guatiao's `partFor` for
  `settings-of:`, `flat-settings-of:` and `account-kind:` (`null` only when no provider is chosen; a chosen one not yet
  reported is Pending or Unknown; flat parts are always `beside`; held paths only for the provider the record is stored
  with), and `choicesFor(slot)` asks per field. Nothing of that is kept per kind of record outside these files.
  Every path the app names to the form (`held`, `problems`, `unavailable`, the review's secrets) is written as the form writes
  it: `a.b` for a member of a group, `a[b]` for a map's entry (`keyedPath`), never a dotted guess; `test/form_paths_test.dart`
  holds entries named with a dot, a space and quotes. `test/unreported_provider_test.dart` holds the rule that a provider no
  Station reports keeps its stored settings on save.
  A form is drawn by caney_forms' `CaneyForm`, in a page or, through `showCaneyFormDialog`, in a dialog or a bottom sheet:
  it owns the buttons, the question before changes are lost and the checks before `onSave`. `onSave` answers `{}` for saved,
  messages by path for a refusal (`''` for the whole form; `refusedAt` of `form_model.dart` places a gateway's sentence)
  and `null` for neither; it reads the draft before its first `await`. `localPathPickers` is `false`: a path is the
  server's. `form_dialog.dart` holds what stands around it: a model owned by its dialog and a dialog that waits for one.
  A dialog's title is fixed when it opens. `problems` is compared by content, so set it empty before the same judgement
  again. What a form cannot say is a change in caney or guatiao, not a wrapper here.
  A refusal is worded in `lib/forms/refusal_words.dart` from its keyword and limit (`OoFormWords.invalid`; the unit is
  the field's format's), an unknown keyword keeps the library's sentence, and a pattern is not shown where the field has a
  description (`test/refusal_words_test.dart`). Text another program wrote is drawn by `OoInline` (code between
  backticks as code, read without them), a form draws such code itself, and a command to run is
  caney's `CommandLine` (a line to copy); caney's notices cannot, so `OoNotice` leaves the backticks out.
  The preview's roster (`lib/roster/demo_records.dart`) has a record of each kind a form opens and opens it for a
  change `saveRosterRecord` refuses (`test/demo_records_test.dart`).
- `[oo]` is generated from its Rust declaration and the settings form uses the same schema.
  The deployment's public file supplies defaults. Both desktop and web read and save the
  person's record through `/v1/user/oo-preferences`. Conditional saves preserve choices
  made elsewhere while a transfer is in progress. The device keeps the last look and mode for
  pre-sign-in display. Earlier appearance, table and chat keys are removed after transfer.

## The preferences folder on Windows

`shared_preferences` keeps its file under `%APPDATA%\CompanyName\ProductName`, both from `windows/runner/Runner.rc`, so a
change of either moves it. `carryOverSettings` (`lib/settings/settings_folder_io.dart`) copies the former publisher's folder
before the first read of a preference; a further change of name needs the same there.

## The shared chat

Moneypenny's chat (`lib/assistant/assistant_panel.dart`, and so every placement and her window)
and the Run attach view (`lib/charges/attach_view.dart`) draw through `coqui_acp_chat_ui`'s
`ChatTranscript` and `Composer`, pinned by one coqui-acp commit for `coqui_acp`, `coqui_acp_chat` and
`coqui_acp_chat_ui`. Outer Office keeps its own conversation and socket: `lib/assistant/chat_entries.dart`
adapts an `AssistantEntry` to the package's `ChatEntryData` (`OoEntry`, `OoSources`, `OoNote`), and the
kinds that are Outer Office's own (views, proposals, cards, her avatar and Markdown) are one `entry`
renderer in each of the two files. `chat_look.dart` makes the `ChatLook` of each side from `OoTokens`.
A widget the package provides is not kept here; a gap is a change in coqui-acp.

Markdown is drawn by one reader, caney's, through `OoMarkdown` (`lib/shell/oo_markdown.dart`, over the package's `AgentMarkdown`):
- The text is a stranger's. Nothing in it is fetched (no `picture`), a link to a file only shows its address (no `onFile`), and it goes
  through `revealInvisible` first. An `app:/` link that `OoRoute` reads opens in the app; any other address is shown before it opens,
  but for `https` on one of the document's `trackers`.
- `webLinks: false` (Moneypenny's answers, her views, an attached Run) is the reader's `opensLinks: false`: an address outside the app is
  shown and copied, and nothing opens it. Both chats draw every Markdown entry themselves, so that it holds for all of them
  (`test/closed_links_test.dart` holds both).
- References become `MarkdownWords`, kept in the state and made again only when where they lead changes: other objects build every block again.
- The reader's text is a kind of `RichText`: a test finds it with `findRichText: true`, in a check that a text is absent too, and
  `test/reader_support.dart` presses a link by its words.

A message written while a permission request waits is held in the app (`WaitingMessages`, `lib/assistant/waiting_messages.dart`;
`Attachment.waiting` and `AssistantController.waiting`), since neither the Station nor the gateway can give one back. It is
drawn by the package's `QueuePanel`, and only the end of the turn sends it. A Mission's Run sends no `turn` frame
(`Attachment.tellsTurns`): there the answer to the request does.

Both wrap the transcript in `SteadyTranscript` (`lib/assistant/transcript_scroll.dart`) and give it the controller: a
change of size keeps the end in view, or for who reads further up the entry at the top. Without it `ChatTranscript` takes
the list's own spring back for the person scrolling and stops following (`test/transcript_resize_test.dart`).

The transcript draws again only what changed, so what a renderer reads has to reach it:
- An entry of the chat carries a key (its role and ID, else its place) and a version (`OoVersion`: role, text, time and the
  whole tree of the entry's `data`, maps and lists compared by what they hold), so `ooChatEntries` can make them again at each
  build. A row of sources is versioned by its tools or reads and whether the turn still runs. A renderer that reads a new part
  of an entry puts it in the version, and a test in `test/chat_entry_versions_test.dart` changes it in the controller and
  looks at what is drawn.
- What a renderer reads beside the entry is in the renderers object, which is another object when it changes
  (`_renderersNow` in `assistant_panel.dart`: the panel's `onOpen`, `imageLoader`, `missions`, `pageActions`, `proposalWait`,
  the controller, `runner.isOwnAgent` and `viewLimits`; `_renderersFor` in `charges/attach_view.dart`: the Agent's name, the
  attachment and whether it is attached). The theme reaches a drawn entry through the widgets that read it, and `ooChatLook`
  gives one `ChatLook` for the same tokens, width and centring, since a new one at each build changes the theme under every
  entry. A card keeps its own state (a timer, a form) because the same widget stays in the tree.
- Around the transcript (the header, the notices, the composer) both files draw from one record, `_Chrome`, through `DrawnFrom`
  (`lib/assistant/chat_parts.dart`), which builds again only when the record is another value; the transcript listens on its
  own. What is drawn there reads the record (`now`), not the controller. A new value goes in the record, one that a widget
  given the controller reads itself included, with a test in `test/chat_chrome_test.dart` that changes it alone; the panel's
  own state changes in a `setState`, since a notification may draw nothing.
- Who the chat is with is `MoneypennyChat`'s: `talking` (null is Moneypenny), `listing` (the list, `lib/assistant/chat_people.dart`)
  and `people`; `ChatWho` is the one row over the messages, in the frame's bar and in the floating chat's, and its mark is
  `doing`, which `AttachView.onDoing` tells. They are read through `TalkSource` (`lib/charges/board_talk.dart`). A charge's chat is `AttachView` with a `ChargeTalk`:
  `ChargeConversation` (`lib/charges/charge_conversation.dart`) joins the kept pages, the live Run's frames and the messages that
  wait, and attaches again by itself; a Mission's Run has none and keeps Reconnect.
- `test/chat_stream_cost_test.dart` counts what one streamed piece costs in a conversation of 500 entries, for Moneypenny's chat
  and an attached Run.

The app's `Theme` and `Material` are `material_ui`'s, the package's are Flutter's own: `OoChatTheme`
(`chat_look.dart`) wraps the chat in Flutter's theme made from the app's tokens. The app must carry `flutterMaterialLocalizations` (a test that pumps the chat does too), and the
composer's field is Flutter's `TextField`, not `material_ui`'s: tests find it as `flutter.TextField`.
The package's Copied note goes through `ShellNotices`, like every message of the app (`OoNotice.of(context)`, `lib/shell/oo_notices.dart`): each window (the main one, a Run's, Moneypenny's) has its own queue; one asked for before an `await` and shown after it finds that queue again, or the main window's when its window has closed. An error stays until dismissed.

## Adding a pool account

The dialog of **Add account** and **Sign in again** is `coqui_acp_chat_ui`'s (`accounts.dart`); the app gives it the host and
what stands under **More** (`lib/pools/add_account.dart`) and the words, English and Spanish (`account_words.dart`).
`AccountSignIns` (`account_sign_ins.dart`, `MissionBoard.accountSignIns`) holds the sign-ins, so one goes on when its dialog is
closed or the page is left; it tells its listeners when an account was made and the page reads its list again.

- The messages are Guatiao's wire form in plain Dart (`sign_in_messages.dart`, no native module), on the link's stream
  `sign-in/1`, else on `/v1/socket/sign-in`. The server's side is in `crates/universal-exports/AGENTS.md`.
- A start is sent once. When its connection drops before an answer, the sign-in is looked for in the offers'
  `under_way`; it is never sent again, since it may have begun.
- A form's ask is the same object while its number stands: the dialog keeps what was typed by the ask's identity.
- Nothing here logs, and no `toString`, label or error holds a page address, a code or what was typed.

## The sign-in page

`lib/shell/sign_in_page.dart` is caney's `SignInFlow` with this app's words (`SignInStrings`, "nothing is set up here"), the wallpaper,
the wordmark and why the last sign-in or Run ended as its notice (`MissionBoard.loginError`). The flow does the loading, the
unreachable panel with a retry, the later step, the time that runs out and the refusals; the page and `OoSignInBackend`
(`lib/shell/sign_in_backend.dart`) hold none of that. The backend calls `GET /v1/auth/methods`, `POST /v1/auth/login`,
`POST /v1/auth/passkey/challenge` and the proxy as they are, through `MissionBoard.signInStep`; `negotiate`, the computer's Kerberos ticket (`lib/sso/`), is caney's kind, and is left out of the backend's `kinds` where this build can send none; the board keeps the waiting
sign-in's token, methods and end in memory, and the backend drops the token before it answers `ended`. A refusal's `reason` (a word
of coqui-access-signin's `Refusal`) is passed on; a `401` at a later step with none is `failed_or_ended`, worded as before. Never put
a password, code or token in a log, a widget or a string. The page's own reasons (`origin`, `unreachable`, `try_later`, `http_NNN`,
`failed_or_ended`, `passkey_unusable`, `passkey_origin`) are worded in `_reasonText`.

Passkeys sign in through caney's `PasskeyAuthenticator` (`MissionBoard.passkeyAuthenticator`, a fake in tests), wrapped in
`GatewayPasskeys` (`lib/shell/sign_in_passkeys.dart`): on Windows the request states the gateway's own origin, on macOS a gateway
whose origin is not `https://` and the relying party ID is refused before the prompt, a desktop over `http` is offered none.
`PasskeyCredentials` is only the browser's `create`, for the passkeys section.

## Flutter windowing

- Stable Flutter lacks the first-party Desktop Windowing API; use the Flutter `main` commit `tools/sdk/sdk.lock` names, installed as `README.md` describes.
- `env.sh` and `env.ps1` under the SDK prefix set `FLUTTER_WINDOWING`; any other Flutter needs `enable-windowing` before running or building a desktop client.
- The API is experimental and internal in this Flutter revision; keep its use isolated in this package and do not describe it as production-stable.
- Web starts in multi-view mode where the browser can (`web/flutter_bootstrap.js`, caney's start
  with this app's `ai6.cfg` engine origins; `WindowsHost.run` in `lib/main.dart`);
  elsewhere it is one view as before. Run details navigate inside the page. Moneypenny's window is
  a view of the running app (`chatWindowOpener`, `lib/assistant/chat_window.dart`, over caney's
  `AppWindows.open`) that reads the page's own `MoneypennyChat`: never a second copy of the app,
  never a second sign-in, a channel, or a copied draft or theme. Where `open` returns null she
  floats (`ChatLayout.floating`, `lib/assistant/chat_float.dart`) and says why once.
- Native desktop windows are a separate, experimental Flutter feature. Opening or closing
  a Run window must not start, resume or stop its Run.
- A Run's window (`openRunWindow`, `lib/shell/missions_board.dart`) and Moneypenny's open through caney's `AppWindows`.
  On the desktop `WindowPlaces` keeps their size and place, the main window's and which Runs were open, in the preference
  `oo.windows` (`lib/shell/window_store.dart`). `RunWindowRequest.args` are written there: IDs only. The Runs' windows open again
  once, after the sign-in and the first reading of the board, where the person may read the Run (`_tendRunWindows`,
  `lib/shell/app_shell.dart`). Moneypenny's comes back with her layout. Her conversation and layout live
  in one `MoneypennyChat` per sign-in (`lib/assistant/chat_layout.dart`), so every layout
  and window shows the same conversation and only one `AssistantPanel` is mounted at a time.
  Her shortcuts are one `HardwareKeyboard` handler in `ChatShell`, which also serves her
  window. The preview's scripted sample (`lib/assistant/demo_conversation.dart`) is built
  only when `MissionBoard.demo`; keep it that way (`test/demo_conversation_test.dart`).
- Pages lay out by the width they are given (`LayoutBuilder`), never the window's: a docked
  chat takes part of it. The window width decides only the shell (rail, top bar, chat).
- The shell is caney's `ShellFrame` (`lib/shell/oo_shell.dart`: `OoShell`): one `AppSection` per
  `OoPage` (id `OoPage.id`), our router owns which one is shown, so addresses and back/forward are
  ours. The rail, the phone bar with its More sheet, the drawer, arrow keys and focus rings are the
  frame's. Leaving a page disposes it, and with it a secret or a one-time code it held; coming back reads
  it again. `OoPage.keep` is `true` only for a page that polls nothing, reads nothing that goes stale and
  can hold no secret: the brief of a new Mission. Kept out of sight, it is not rebuilt (`PageSection`). A page with no rail entry (new Mission, profile, her own
  agent) is an unlisted section (`AppSection(listed: false)`): no entry is selected while it shows.
- The address is the route after `#`. The engine keeps it only for a page of one view, so where the
  windows are views (Chrome, Edge, Firefox) caney's `pageRouteInformationProvider()` keeps it
  (`lib/routes/page_route_provider.dart`), written the same, and the router's state in the history entry.
- Notices while away (`[oo.notices]`, `lib/notices/away_notices.dart`): `AwayNotices` turns what `MissionBoard` already
  holds (green ink requests, Moneypenny's busy flag) into caney `NotifyWhenAway` notices, one per kind, never with a
  request's text. It asks the browser or Windows only in the Save click of the settings section
  (`OoSettingsSection`, `away.ask()` before any `await`); `ooAppName` and `ooAppId` (`lib/app_name.dart`) are the
  app's one name and its stable Windows id. `MissionBoard.closeNotices()` runs from `didRequestAppExit`, so a toast
  is withdrawn before the app ends. A click id is looked up (`ApprovalsTarget`, `ConversationTarget`), never trusted.
- A Runs address that names a Run does not filter the list: its `operation_id` says where the Run is, and the list is
  `runsListRoute` (what the board remembers of the person's last list with no Run open). Read and write the list through it.
- A word an Agent wrote is drawn through `revealInvisible` (a request's `shownAgent`, `shownKind`, `shownTarget`): the gateway's own list
  (`isInvisible`), and then what caney's `showHidden` knows beside it.
  An Agent's form keeps its own words, which are sent back, and says above itself what hides in them. A test that puts
  such a character in a fake gateway's answer sends it as UTF-8 bytes: `http.Response` from a string is Latin-1.
- On a phone (`onPhone`, under 600 px) what a page is for starts within 200 px of the bar, at 360 and 412 px wide
  (`test/phone_pages_test.dart`). A list gets that from caney's phone pieces, not from a layout of its own: `OoListBar`
  (`lib/widgets/oo_list_bar.dart`, over `TableFilterBar`: folded, one row of the count, the search, the filters, the sort and
  the page's `tools`, with a chip for each thing set), `OoListPage` (`lib/widgets/oo_phone.dart`: bar, notes and the page's one
  action through `PageAction`; a list ends with `ooListPadding`, which adds `PageAction.roomUnderOf`), `BriefCard` and
  `OoDataTable.brief` for a row (`ItemBrief`: name, what is wrong, one line of the rest; the arrow unfolds the whole),
  `BadgeRow`, and `HintButton` for a sentence that explains (`ooAboutTool`, and `ooAboutNote` for the same sentence on a
  wide window). A `BriefCard` goes by its own width: its buttons go in `footer`, its menu
  in `menu`, and `child` names what it is. The bar's title opens `OoPage.purpose`; no page
  repeats either.
- On a phone an open Run takes the top bar: `OoShell.barFor` with `RunPhoneBar` (`lib/shell/run_phone_bar.dart`), while
  the page heading and `RunDetail`'s own are not drawn (`openRunOf` decides for all three). Buttons that become two and a
  menu where they do not fit in one line are `OoOneRowOr` (`lib/widgets/oo_one_row.dart`); a test finds an entry of one of
  caney's own menus as a `TextButton`, not a `MenuItemButton`.
- Messages are caney notices: `OoNotice.of(context).show|error(...)` (`lib/shell/oo_notices.dart`); never a
  `SnackBar`. A notice shown after an `await` goes to the queue of the window where it began, the main
  one when that has closed. The search is caney's `showCommandPalette` over our ranking
  (`lib/shell/oo_search.dart`); Ctrl+K is a `ShortcutTable` chord (`ooShortcuts`).
- Moneypenny's chat is the frame's right panel (`ShellPanel`, `keep: false`: a closed chat is not built
  and holds no prompt or code), `atStart` when docked left. `MoneypennyChat` stays the one record of where
  she is (`[oo.chat]`, per person, after sign-in); the frame's `ShellLayout` has no store and is only
  mirrored from it by `ChatFrameBridge` (`lib/assistant/chat_frame.dart`), which also draws the floating chat
  and the note that she is in her own window, and calls `layout.reset()` for another chat. A value the person
  sets before their record arrives is not replaced by it (`MoneypennyChat.restore`). Her own window is ours
  (`chatWindowOpener`), not the frame's: the panel is `windowed: false`. `[oo.chat] width_step` is the
  frame's `dividerStep`.
  Docked and full she has no bar of her own: the frame's (`ShellPanel.menu` is `chatFrameMenu`, the words are
  `OoSearchWords`'s `panelMenu`, `panelFocus`, `panelRestore`, `panelClose`); `ChatPanel(framed: true)` draws
  only her status line. Floating and in her window she draws a bar of caney's `ToolButton` and `ToolMenu`
  (`assistantMenu`, `lib/assistant/chat_menu.dart`, one list of entries for all of them). A page beside her
  listens to `chat.side`, since `atStart` changes where she docks.
- One density rule: `table_density` (`OoTablePreferences.density`) is caney's `LookTokens.density` (`OoDensity.visual`:
  Compact is `null`, caney's pointer and finger heights; Comfortable is `VisualDensity.standard`). The app sets no
  `minRowHeight`/`rowHeight` of its own. `OoTabs` is caney's `TabStrip` (`keep: true` keeps each body's state, as a
  Run's terminal needs; a page that passes `onSelect` holds the choice). `OoEmptyState`, `SettingsSwitch`, `AppLink`
  (`OoLink`: our colour, underline and phone target kept) and `QrPicture` are caney's.
  `AppWindows.attended` is read in one place, `AwayNotices.attach`; sign-in and renewal never read it.
- The Windows runner starts `FlutterEngine` without a `FlutterViewController` host. `WindowManager` owns all native views, so do not reintroduce the legacy blank host window alongside the Dart-created windows.
  `AppWindows.attended` is read in one place, `AwayNotices.attach`; sign-in and renewal never read it.
- A Run's terminal is caney's `TerminalScreen` and view. `lib/terminal/run_terminal.dart` is a deferred library that
  only `run_terminal_host.dart` imports (a test may). A screen lives in `board.openRuns` by view and Run while any
  `LiveRunTerminal` holds it, so never make one in a widget. `takesInput` follows the write lease, and `fixedSize` is
  the size the gateway tells (channel 3, sequence 0) for who holds none. The face is the bundled Source Code Pro,
  loaded by `loadCodeFont` and named in no `fonts:` entry, so it is no part of a first download.
- Code text anywhere takes `ooCode` (`lib/theme/oo_code.dart`), the same face, fetched after the first frame. A browser page has
  no family called `monospace`, so `test/code_text_test.dart` refuses that name anywhere else in `lib/`.
- The live terminal uses Guatiao's Dart wire receiver. A browser with X25519
  shares its Noise link with Moneypenny through `BrowserLinks`; the plain
  routes use `web_socket_channel`. Run `dart run tool/build_guatiao_wasm.dart`
  before a non-demo web build to stage the Guatiao and browser Noise modules.
- Attachment credentials remain in memory and one-use cookies stay out of URLs and UI. A browser app and Universal Exports must share an HTTPS origin; desktop connections require a public HTTPS gateway origin.

A table (`OoDataTable`, `lib/widgets/oo_data_table.dart`) turns to cards below 900 wide (or by the person's choice) and is the one piece every list page uses: its header, rows, cards, keyboard place and keys are caney's `ItemTable` (its `AGENTS.md`, "A table of rows"): a card is its card, a field a label and its cell, its actions (`OoColumn.actions`, `cardActions`) together at its end. The keyboard's place is a row's id, so a poll that brings a row above it leaves it where it was, and the keys scroll it into view; Space selects, Enter opens, and a press with Ctrl or the middle button opens the row's `address` (a `Uri`, from `OoRoute.addressAt`: Missions, Runs and Reports have one) in another tab from the click. A cell with nothing returns null (an empty box or text counts), and what a person types into a cell is kept by the page, never by the cell, since the table builds only the rows in view and keeps none (`test/data_table_cursor_test.dart`). Routes, presets and what a facet holds are the app's; the row over the rows is `OoListBar`, so the search, the facet chips, the bulk actions (on the checked rows that are shown) and the Sort menu of cards are caney's. Density and Columns are of a table and are not drawn on cards; the sort a header gives is the **Sort** menu, unless the page sorts itself (`narrowed`, as Missions and Runs do). A page's `tools` (refresh, the Operation picker of `ooScopeTools`) are in that row, where they do not wrap: the row density is a choice of its own from 1200 and in the Columns menu below that. The table keeps the list it narrowed and sorted until the rows (by identity, element by element), the route, the columns' ids, the facets' ids or the default sort change, so a row that changes in place without being replaced is not seen by it (a page replaces the row), and neither is what a sort key or the search text reads beside the row (a lookup that loads later) unless the page names it in `beside` (`OoPrincipals.revision`, `OperationNames.known`), as Audit, Reports and the access rules do: then the order follows at once. A thumbnail of a picture is decoded at the size it is drawn (`ResizeImage` with `cover`); the picture opened full size is not. A rule of the policy is read as one sentence for every operator (`ruleSentence`, `SettingFinding.sentence`). Wide, the bar is one row of the search, the facet chips, the count and the tools; under 600, and over cards, it is folded. A list that shares the width folds earlier (`foldBelow`, as Runs does).

## Android

`_startAndroid` (`lib/main.dart`) runs `GatewayApp` (`lib/shell/gateway_app.dart`): no `ai6.cfg`, the gateway's address in the
preference `oo.gateway`, the token in the keystore through `TokenStore` (`lib/settings/token_store.dart`, `MainActivity.kt` and
`SealedValue.kt`), Android's trust store given to Dart's default `SecurityContext` (`lib/settings/platform_trust_io.dart`: make no
context of your own), and `OoRouterDelegate.popRoute` for the system's Back. What Android has no way to do is a field of
`OoPlatform` (`lib/platform/oo_platform.dart`), never a test of `defaultTargetPlatform`, which is Android in every widget test.
`android:enableOnBackInvokedCallback` is false, since Back has to reach the router's own history.

## Verification

From this directory, run `dart format --output=none --set-exit-if-changed lib test`, `flutter analyze`, `flutter test`, and build the Windows and Web targets with the documented main SDK.
A control a screen reader can press needs a name, and some names are lost only in the browser: also run `flutter test --platform chrome test/semantics_names_test.dart`. A `DropdownMenu` that opens on a tap goes through `OoMenuName` (`lib/widgets/oo_menu_name.dart`).

`lib/issues/linked_issues.dart` holds a Mission's Linked issues section and the issue proposals panel.
Issue text is other people's: show it through `revealInvisible`. An action a person lacks is shown
disabled with what it needs, not hidden. `reasonWords` words a blocked reason everywhere it is shown.

A Mission is shown by its handle (`MissionBoard.handleOf`) and routed and linked by its UID, the
`mission_id` the gateway sends. A route's `mission_id` may be a handle, current or former: the
board matches the current one without case, and the Missions page asks `GET
/v1/missions?mission=` for any other and moves the route to the UID. Renaming is
`lib/shell/mission_rename.dart`. Delete is `lib/shell/mission_delete.dart`: `DeleteMissionButton` on a done, failed, blown or abandoned Mission (with `mission.delete`, `MissionBoard.canDeleteMission`) and `DeleteRunButton` on an ended or lost Run (`run.delete`), each behind a confirmation that names what goes; `MissionBoard.deleteMission` and `deleteRun` send `DELETE` and read the board again, and a refusal shows in the gateway's words.

`lib/sleepers/` is the Sleepers page: `MissionBoard.loadSleepers` reads `GET /v1/user/operations/{op}/sleepers`
for each Operation (All is the default), and `sleeperVerb` posts `authorize`, `revoke`, `disable`, `enable` and `fire`;
a refusal shows in the gateway's own `{"error"}` words. Its verbs show only to who holds `mission.control` there, and
Run now on a standing Sleeper with a Run in flight asks before superseding it. A Mission's Sleeper origin
(`MissionNameLine`) links to its row (`OoLinkTo.sleeper`).

A person's page (`PersonHub`, `lib/access/person_hub.dart`) is titled by their name and asks
`GET /v1/user/principals/{subject}` who they are; its Overview is a row (`OoFact`, `lib/widgets/oo_fact.dart`) for each
field that came, the ID and the groups among them. The app never says that an address is withheld: it has not been told.
`lib/stations/station_sources.dart` shows a Station's `source_polls` on its card. `lib/stations/station_switch.dart` is the
switch on a Station's Overview: off asks for a reason and a time, and it is live for a person with `station.configure`.

`lib/keys/keys_section.dart` is the Keys section of the account page (`lib/access/person_hub.dart`, `#/profile`): the signed-in
person's API keys through `/v1/user/keys` (`?all=true` for an administrator with `account.manage`).
A new key's secret is shown once in a dialog and held nowhere else; a revoke asks first.

A sign-in lasts while it is used. `MissionBoard` renews the token `renew_before` ahead of its end
when input (a key, pointer or scroll, seen by `OoActivity` at the app root and reported by her
window) came since the last renewal. With none it asks "Stay signed
in?" (`lib/shell/stay_signed_in.dart`), counting down to the answer's `idle_ends_at` (the token's
end when null), and signs out when the countdown ends, keeping the route. Every time comes from
the gateway's `expires_in` and `idle_ends_at` on `ooClock`, never the device clock. A non-null
`ends_at` keeps the old "Your sign-in ends at" strip.

Copying, counts and a refused window (caney `624a63d`):
- A copy goes through `copyToClipboard` (`lib/widgets/oo_copy.dart`), never `Clipboard.setData`: it asks caney's `copyText`
  whether the text is on the clipboard. `done` and `what` are the words of the notice and never hold the text, except for a value
  that is no secret (`textInNotice`). A value the person is to copy is drawn by `OoShownValue` with an `OoCopyTarget` that the
  button is given too: on a refusal the value becomes a selected, focused, read-only field and `OoNotCopied` says so under it.
  `OoShownOnceDialog` is the dialog of a secret shown once (a key, a new password). A test in `test/not_copied_test.dart` refuses
  the clipboard and looks at what is drawn and that the secret is in no notice or its semantics. What is no secret takes caney's
  `CopyButton` or `CopyableText`.
- Removing, revoking and forgetting ask through caney's `confirmRemoval` on the screens that draw Markdown; its other button is **Keep it**,
  and neither takes a press in the first half second, so a test pumps 600 ms before it presses.
- `OoShell.counts` gives a section's entry its `badge` (`attentionCount` in `lib/shell/attention_counts.dart`): the open items of the
  attention summary that route to the page (Green Ink counts only those the gateway says need a person, `Attention.needsPerson`; the
  gateway's word, never the app's, says which an item or a Run is: `RunSummary.attention`, `runGroupOf`). Runs open in groups
  (`lib/shell/runs_page.dart`), a Run beside its list in `RunDetail` (`lib/shell/run_detail.dart`), holding its green ink request in the
  same `GreenInkRequestView` as Green Ink; the table is the choice `[oo.appearance] runs_as_table`. A row narrower than `_narrowRow` stacks the state under the Mission; the age column has one width so the state column starts at one place in every row. Caney sums the badges of the sections under More. A page that waits on something
  else gets its count the same way, by a `ValueListenable<int>`.
- A refused window of Moneypenny's (`ChatWindowRefused`) keeps her in her layout and says `ShellWords.windowRefused(why)` and, for a
  blocked browser window, `tryAgain`, which asks again from the click. The reason of a page that cannot open windows
  (`chatWindowUnavailable`) is added only where caney's words do not give it.
- `OoBreakpoints.frame` leaves `ShellBreakpoints.short` at 480: a window lower than that and as wide as the labelled rail has the icon
  rail; a phone on its side, 844 by 390, is below `compact` and has the drawer with the page under the top bar.

Lists, choices and command lines (caney `ed935a7`, coqui-acp `5a3e40b`):
- A choice out of a few is caney's `SegmentedChoice` (`OoSegments` is gone); it is a button with a menu where its labels do not fit
  the width its parent allows, so in a `Row` it needs `Expanded` or `Flexible`, and in an `IntrinsicWidth` a width. A command to run is
  caney's `CommandLine` (`OoCommandLine` is gone); a refused copy is said under it in `ShellWords.copyRefused`. It draws a command word by word, so a test finds it by `find.bySemanticsLabel`.
- Moneypenny's request for a tool (`PermissionRequestCard`, `lib/assistant/own_agent_chat.dart`) is the package's
  `PermissionCard(layout: PermissionLayout.onceFirst, request: id)` while it waits, in the app's words (`PermissionWords`: the
  question is the tool's title, `needsInput` says "Your agent asks to use a tool", Allow once and Refuse are the request's
  `allow_label` and `refuse_label`); the kind, the note and the time left are its `notes`. Once it is answered, expired or cancelled the
  card is the old line with its status. The attached Run's view (`lib/charges/attach_view.dart`) keeps the package's default layout.
- A test finds a table's row, or card, by `rowOf(id)` and its header by `headerOf(label)` (`test/table_finders.dart`): the row is the
  subtree keyed by the row's id (caney `ed935a7`: its `_IdRow`).
