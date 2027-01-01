# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/).

## [Unreleased]

### Added

- `SeriesPlot.band`: the room between two series over one axis, for a waveform's least and greatest sample in each step, or a measured
  value and its spread. The two lists are the same length. NaN in either is a missing point, where the band stops. The scale is of both
  and does not have to hold 0.
- A `monospace` face in a browser page. `dart run caney:fonts` also puts JetBrains Mono without ligatures, regular and bold
  (420 kB), into `web/assets/fonts/monospace/`; `--no-monospace` leaves it out. A page takes it with
  `caneyStart({ monospace: true })`, and then `fontFamily: 'monospace'` is monospace, with nothing named in Dart. caney is now
  a web plugin too. A run that checks the fonts, and a list of `--digests`, now include the face.
- `dart run caney:notices --texts` passes over font files in a folder.
- `packages/caney_libmpv`: libmpv for a Windows app with `media_kit`, x86-64 or Arm64, made from pinned sources by the app's
  build where the computer has none, and kept in its cache; named in place of `media_kit_libs_windows_video`. It holds the
  recipe that lay in `packages/caney_player/tool/libmpv`, which now also runs on a Windows computer.
- `BriefCard.focusNode`, for an app that gives the focus back to the card.
- `dart run caney:fonts --no-roboto`, for an app with a Roboto of its own.
- `DiffView.inline(counts: false)`: the lines alone, for a card with room for few.
- The filters over a table in a page's address: `TableFilters.inAddress` writes the search, each facet and the sort into the
  query and keeps what else is there, `TableFilters.fromAddress` and `sortFrom` read them. `FILTERS.md` has the lines that
  tie them to a `ScreenAddress`.
- `CopiedList` and `CopiedBlock` (`shell.dart`): a chat, or another list built as it is seen, is copied whole by a drag and by
  Select all, with a blank line between messages and a line saying whose each is. `SliverMarkdown(copiedAt:)` for Markdown in
  such a list.
- Pictures a person adds to a message (`package:caney/pictures.dart`). `picturesAmong` tells which of the picker's, drop's or
  paste's files are pictures, by their first bytes. `fitPicture` makes one fit an app's bytes and longest edge: the source where
  it fits, else scaled, as PNG, or as JPEG in a browser. By default it takes out the metadata, a photograph's place among it,
  without writing anew a picture that fits; `keepMetadata: true` gives such a source as it is. `upright: true` writes anew, turned, a picture
  its EXIF turns, for a receiver that does not heed that. A receiver may still learn the
  file's name, which is the app's to choose, and what the page lists. Apps that implement `ShellWords` need
  `pictureNotAPicture`, `pictureTooLargeToOpen` and `pictureDoesNotFit`.
- `PictureRow`: thumbnails of the pictures a person added, each large over the page on a press, and taken away by its own
  control. Apps that implement `ShellWords` need `pictureShow` and `pictureRemove`.
- `ToolButton` takes `size` (its side), `iconSize` and `color` (its icon at rest), for a button beside an app's own larger or
  brighter ones.
- Signing in with the computer's Kerberos ticket: `SignInMethodKind.negotiate` (a note and a button), `SignInBackend.negotiate()`,
  `SignInCallbacks.negotiate`, `SignInStrings.negotiateMethod`, `negotiateNote` and `negotiateButton`, and words for the refusals
  `no_ticket`, `ticket_not_sent`, `ticket_refused` and `server_unproven`, in English and Spanish. An app's exhaustive `switch` over
  `SignInMethodKind` has to take the new kind.
- `SignInOffer.asksAccount`: a next step whose password asks for the account, with the step's countdown and "Start again".
- `dart run caney:notices` writes into an app's assets the licences of the crates its Rust core links, and of the texts the app
  keeps for its other native parts; `addLicenses` (`package:caney/licenses.dart`) puts that file on Flutter's licence page. A
  crate with no licence file takes the one above it in its repository or workspace, or from a registry its licence's standard
  text; the crates under the GPL family are named.
- `dart run caney:fonts` puts the web engine's fallback fonts into an app's `web/`: all, or some scripts and languages with
  `--only`, fetched from a host or copied from a folder (`--from`), and only with `--yes`. It writes their licence beside them.
  With `--digests` every file is held to a list as `sha256sum` writes it, which `--write-digests` writes.
- `PageAction`: a page's one action, said once. On a narrow window a button at the thumb, which keeps clear of the last row, the
  keyboard and a notice; wider, and by arrows, at the end of the filter bar's row.
- `HintButton`: a small "i" beside a name that opens the sentence explaining it. Apps that implement `ShellWords` need `hintAbout`.
- `BadgeRow`: one line of the badges that fit and "+N" for the rest, which unfolds them. Apps that implement `ShellWords` need
  `showMore` and `showFewer`.
- `ChoiceStrip.several`: a line of choices that switch on and off by themselves.
- Brief rows of an `ItemTable` on a narrow window (`brief`, `ItemBrief`): a row's name, what is wrong or wanted and one line of the
  rest, which an arrow, the keys and a remote unfold in place, with a `footer`. `briefPadding` and `ShellLook.briefPadding`
  set the room around it. Apps that implement `ShellWords` need `briefArrow`.
- `BriefCard`: the same brief head on a card of an app's own list, unfolding a child, and the app's whole card where there is room.
  Its `menu` is a menu button or another small control at its end, with a press and a focus of its own.
- `ItemBrief.nameLines`, and `ItemBrief.tone` (`ItemTone`): what is wrong in the warning's colour, the danger's or the muted one.
- `package:caney/viewers.dart`, not in `caney.dart`: `FindBar` ("2 of 7", next and previous, match case, Escape gives the
  focus back) over a `FindSource`, `ListFind` for an app's own rows, searched by pieces, and `FindMarked`, which paints the
  matches over whatever text is under it. An app that `implements` `ShellWords` has to add its `find` members.
- `FileView` in `viewers.dart`: a file the app read, shown for what it is. Text and code with line numbers, wrap, a line to
  open at and a log that follows its end, laid out only where in view, with a selection that outlasts scrolling; details and
  the app's actions for what is not text. Markdown is drawn, with its headings to jump by and a section to open at, a unified diff as its changes, a picture to zoom and move, CSV and TSV as a table, and JSON, YAML and TOML as a tree (`yaml` and `toml` are new
  dependencies, loaded as such a file is first shown).
- `DiffView` takes a `find`, a `FindController`, that searches its lines and opens a folded run that holds a match.
  `FileKind` adds an app's own. An app that `implements` `ShellWords` has to add
  its `view` members.
- `TableFilters` and `TableFilterBar` in `shell.dart`: address-ready search and facet choices, with local or host counts,
  removable filters. Folded, on a phone and wherever its search and facets do not fit in `filterLines` lines (1), the bar
  is one row: the count, then icons for the search, the filters, the sort (`columns`, `sort`, `onSort`) and the page's own
  `tools`, over chips of what holds; `folded` says which instead. Tools that do not fit a line take more. A finger presses
  each button of the bar in 48 by 48. `TableSelection` gives bulk actions only the checked rows still shown.
  `tableFilterEmpty` distinguishes an empty table from a search with no matches. Apps that implement `ShellWords`
  need the new filter and selection words. A facet opens as a menu under its chip, and a long one is searched.
  `searchFocus` takes the app to the search from a key.
- The search over a table and the command palette find letters with marks by the plain ones and the other way round
  (`foldForSearch`).
- `BarPlot` and `BarSeries` in `plots.dart`: bars for labelled values, one series or several beside each other or stacked, from 0
  up and down, a missing value apart from a zero, the value told at the pointer, a touch and the arrows, and one sentence for a
  screen reader. An app that `implements` `PlotWords` has to add its `bars` members.
- `package:caney/diff.dart`, not in `caney.dart`: `DiffView` draws a `TextDiff` in one column, with line numbers, a `+` or `-`
  that a screen reader hears as added or removed, the changed words, code colours, folded runs, next and previous change, and a
  selection that copies the lines alone. `DiffView.inline` is for a chat. An app that `implements` `ShellWords` has to add its
  `diff` members.
- `DiffView(onLine:)` makes each line of code a button, by mouse, touch, keys, a remote and a screen reader, with the lines
  one stop of Tab; `marks:` shows which lines carry something of the app's.
- `DiffLine.file` in `package:caney_core/diff.dart`: the file a line of a unified diff is under.
- `package:caney_core/diff.dart`, plain Dart: `compareTexts` compares the lines of two texts and `readDiff` reads a unified diff, both to
  one list of `DiffLine`s; `changedParts` is what changed within a line. Bounded by `DiffLimits` (256 KiB and 5,000 lines to
  compare by default), and the result says what was not done.
- The words of playing on another device (`elsewhere.*`) in English and Spanish, for `caney_player`'s button, list, picture's place
  and bar. A look read from outside may not reword them.
- A `PageStack` keeps in each history entry the addresses of the pages under its own: after a reload, and as an entry is come to, the stack
  is as it was, so the app's Back and the browser's lead to the same place. `under` answers only where an entry does not say.
- `PageStack(footInPlace: true)`: another foot is shown in the same `Page` as the one before, so sections of a shell do not animate and keep
  their State, and Back still finds the page.
- `ShellLook.toolIconSize`: the size of the icons in the shell's tools (`ToolButton`, `CopyButton`, `SearchField`), and what
  `ToolButton.iconSizeOf` answers; `toolIconSize` in a look's JSON sizes. A `ToolButton` grows where the icon does not fit.
- `confirmAction` (`package:caney/shell.dart`): the dialog of `confirmRemoval` for a step that takes nothing away, such as signing
  out: its action is not in the colour of danger, and the button with the keys says Cancel.
- `AppWords.bitRate` (`package:caney/measures.dart`): a rate in bits a second in words (`4.2 Mbit/s`), with the decimal mark of
  the language.
- `AppWords.span(largest:)` with `SpanUnit`: a span that goes no higher than a unit, as `30 h` in place of `1 day 6 h`.
- `onNetworkFile` of `MarkdownView` and `SliverMarkdown`: a pressed link to a file of another computer (`\\server\share\...`, `file://server/share/...`)
  is given to the app, which shows it and asks. Without it the address is shown, as before.
- `opensLinks: false` of `MarkdownView` and `SliverMarkdown`: an address of the text is shown and copied, and never opened, by any press;
  `onLink` is called only for the app's own words and what `followsAlso` takes. `showAddressText` (`package:caney/shell.dart`) is its dialog.
- `dayTimeOf(context, at)` (`package:caney/measures.dart`): a day and a time on the person's own clock and in their order of a date;
  `AgeText` says the exact time so. `AppWords.dayTime` takes `writeDate` and `writeTime`.
- `ChoiceStrip` (`package:caney/shell.dart`): a line of choices that scrolls sideways by remote arrows, Home/End, touch drag, mouse drag, mouse wheel and end chevrons, with right-to-left support and screen reader position announcements (`ShellWords.choicePosition`, `choiceScrollBack`, `choiceScrollForward` in English and Spanish). It is one Tab stop with arrows inside, coloured as `SegmentedChoice`, and keeps the chosen one in view.
- `FirstFocus.here` (`package:caney/shell.dart`): marks the control an enclosing `FirstFocus` begins at without Flutter's `autofocus`, so replacing content inside a `FocusScope` of its own (such as a `ShellFrame` section) never takes the focus from a control beside it. It comes before an `autofocus` in the same `FirstFocus`, and in a `ChoiceStrip` it is the chosen option.
- `package:caney/pictures.dart` (also in `caney.dart`): `AppPicture`, a picture from an address, bytes or any `ImageProvider`. It is refused when its
  header or the engine says it is over `PictureLimits` (with a reason to show, in English and Spanish), decoded no larger than the box it is
  drawn in, fetched only when near the screen, and sized by its box, so nothing moves as it loads. A fetch ends when no picture wants it, and
  few run at once; what a picture's header cannot say its size for is refused unless the app allows it. **ICO is such a format, refused by
  default**: a favicon needs `PictureLimits(allowUnreadSizes: true)`.
  `plate` and `platePadding` draw a ground behind a picture, such as a dark logo on a dark look, only once it is there.
- `ShellWords` has `pictureTooLarge`, `pictureTooLargeFrames`, `pictureTooManyBytes`, `pictureRefused`, `pictureFailed` and `pictureUnreadable`.
  **An app that `implements` `ShellWords` has to add them** (one that `extends` it changes nothing).
- `FirstFocus` (`package:caney/shell.dart`): where arrows steer, a control has the focus as it appears, and as what had the
  focus in it is taken down, disabled or put out of sight; a text field rests, its `autofocus` too, and nothing is taken
  from anybody else. `ShellDialog` and `EmptyState` have one of their own: with a remote a dialog opens marked, with no keyboard over it,
  and an empty place has its first action under OK. A field to be typed into at once there is given the focus by the app's
  `requestFocus`, not `autofocus`.
- `pickNewFile` (`package:caney/window_files.dart`): asks where a file is to be made and answers its path, writing nothing.
- `pickExistingOrNewFile` (`package:caney/shell.dart`): for a path the app will open or make, asks whether the file is there and
  opens the dialog of `pickFiles` or of `pickNewFile`, so that nobody is offered to replace the file they mean to open. With
  `ShellWords.fileThereAsk`, `fileThereNote`, `fileThereNo` and `fileThereYes`, in English and Spanish.
- `pickersGivePaths` (`package:caney/window_files.dart`): whether the pickers name a path the app may keep (Windows, macOS,
  Linux), known before the click; `TestDesktopFiles(pickersGivePaths: false)` plays a system that gives none.
  `pickFolder` and `pickNewFile` are refused wherever it is false. **`pickFolder` on Android is now `FolderRefused`**, where it
  answered a path the app might not be able to open.
- `SignOutFlow` (`package:caney/sign_in.dart`): a sign-out that has to go through. It says so while it asks, gives the request up
  after `timeLimit`, and where it failed says the person may still be signed in, with Try again. `session` names the session,
  so that the next one in the same place is asked too, and Back does not take a pushed screen away. `SignInStrings` has `signOutHeading`,
  `signingOut`, `signedOut` and `signOutFailed`, in English and Spanish.
- `packages/caney_forms` hosts guatiao forms in a caney app, on a page or in a shell dialog.
- `packages/caney_access`, a package of its own: `AccessSignIn`, the `SignInBackend` of a host built on coqui-access.
- `SignInFlow` names with `debugPrint`, in a debug build, a refusal's reason that it shows as `SignInStrings.unknownReason`.
- `SignInBackend.abandon`: `SignInFlow` calls it when it stops waiting for a call that is out (the step's time is up, another backend, the flow is gone),
  so that a backend does not keep a session for an answer nobody waits for. The first offer is asked once the build that made the flow is done.
  **An app that `implements` `SignInBackend` has to add `abandon()`** (one that `extends` it changes nothing).
- A `SignInBackend` serves one `SignInFlow`, the newest: a flow that begins with it ends the one before, which says the sign-in has ended and offers
  "Start again".
- The reason `unreadable`, "The server's answer could not be read.", in English and Spanish.
- `PasskeyRequest.originOf`: the `origin` of a server's address, an international host in its ASCII form. A stated `origin` in other letters is signed
  in that form too, where it was refused, and an error about an origin no longer holds it.
- `PasskeyRequest.fromJson` leaves out the extensions `appidExclude`, `credProps` and `uvm` instead of refusing the options, and names every member it refuses.
- `SignInDenied.ended` and `SignInHeld.ended` (a named argument, and true for the reason `ended`): the waiting sign-in is gone, so `SignInFlow` starts
  again whatever the reason, says it, and for a hold counts it on the screen that follows. `SignInScreen.initialWait` is a wait a screen begins with.
- `ScreenAddress` and `AddressStep` (`package:caney/shell.dart`): a page's address and the screen saying the same, over the app's own state. Each history entry knows the entries under it, so
  going back in the app goes back in the browser and forward still leads on. A change enters, replaces, passes, or goes back to the entry that shows the address (`AddressStep.back`, a list's); a dialog left
  over another screen is closed, and one shown at an address is there again at it, so a dialog left open as the app goes on stays after the browser's Back; the browser's Back asks a screen that refuses, and over
  a dialog or another thing with no entry of its own closes it and stays, going back to the address it took the place of; a Back nobody takes goes by the history; `forget()` drops what is remembered of open
  dialogs, for a sign-out; a browser's `GoBack` and `BrowserBack` keys take one step, the app's where it has something to go back to and the browser's where not. See `lib/src/shell/ADDRESS.md`.
- `BackHandler` (`package:caney/shell.dart`): where the app's own Back goes, for the system's Back, a remote, Escape where it stands for Back and `popRoute`, and the browser's where the history has no entry for
  the step (`hasEntry` says so where it cannot be seen, as of content that loads after its address). Unlike a `PopScope`, which is for what must not be left, it does not have the browser's Back refused. What is
  nearer to the content goes first: a `PopScope` inside it before it, one around it (a route's own, a `ShellDialog`'s `dismissible`) once `onBack` is null. A `PictureFrame` leaves the Back to a step within it.
- `PageStack` and `StackPage` (`package:caney/shell.dart`): pages one over the other with an address each, over `ScreenAddress`, with what the app holds of a page in memory alone.
- `TestPageAddress` (`package:caney/testing.dart`): a browser's history over a stand-in, for an app's own test of its addresses.
- `SignInBackend.kinds`: the methods a backend can do; what else a server offers is left out. `SignInOffer.passwordTab` names the password's tab apart from its
  field. `SignInStrings.certificateButton`: the certificate's button says "Try again" only once something was tried or none was sent.
- `HeldBack` (`package:caney/shell.dart`): a button that takes no press for half a second after it appears, by pointer, key,
  remote or screen reader; `confirmRemoval` and `openAddress` hold theirs so. A key that is down as a `showShellDialog` opens
  or closes does not repeat until it is let go.
- `SearchField` (`package:caney/shell.dart`): a magnifier, the text and a button that clears; Escape ends a word being
  composed, clears the field next and goes on after. With `ShellWords.search` and `clearSearch`.
- `ClockTimer` and `LongTimer` (`package:caney/timers.dart`): waits of any length, past the 24.8 days a browser's timer counts,
  by the time of day (the computer's sleep counted, `until` a moment too) or by elapsed time.
- `DeferredPart` and `DeferredView` (`package:caney/shell.dart`): a part of the app loaded when it is first asked for, one load
  for all who ask, nothing drawn for 250 ms, a retry where it failed or has not answered in 20 s, and in a browser the page loaded again. With
  `ShellWords.partLoading`, `partFailed`, `partUpdated` and `reloadPage`.
- `confirmRemoval` (`package:caney/shell.dart`): asks before something is taken away, the keys on keeping, the removing button
  named and in the colour of danger. With `ShellWords.keepIt`.
- `openAddress` and `openAddressText` (`package:caney/shell.dart`): another's address shown whole before it is opened, its
  host set off, said again at its end where it is long, and written as a browser goes to it (a number as its four parts, other
  letters in ASCII with how they read); a host a browser would refuse or map to another is not opened. A button copies it.
  Hosts the app names are not asked about over `https`; only `http` and `https` with no user name, and `mailto` where the app
  says `mail`. `openAddressText` takes a text and shows one that is no address. With its words in `ShellWords`
  (`openAddressAsk`, `open`, `cancel`, `addressNotOpened`, `addressNotWeb`, `addressNamesUser`, `addressNotRead`,
  `addressRefused`, `addressHostReads`, `addressHostEnds`, `addressHost`).
- `CopyButton`, `CopyableText` and `copyAndSay` (`package:caney/shell.dart`): copy and say so, in the window pressed in; where
  the system refuses, the text stays on screen, selected. With the words `ShellWords.copy` and `notCopied`.
- Ages, spans, sizes and counts in words (`package:caney_core/measures.dart`, plain Dart; `package:caney/measures.dart`):
  `clockText`, and `ago`, `span`, `dayTime`, `byteSize` and `compactCount` on `AppWords`, in English and Spanish, each word the
  app's where it has the `measure.` key. `AgeText`, `ElapsedText` and `CountingText` count on by themselves, with one timer for
  all and none while nothing counts or the app is hidden.
  Changed with it: the time in `ShellWords.secretCopied` is said by `span` (`1 min 30 s`, was `90 s`), and caney's word pack no
  longer has `shell.seconds` and `shell.minutes`.
- `showHidden` and `oneLine` (`package:caney_core/text.dart`, plain Dart; `package:caney/text.dart`): somebody else's text with
  what draws nothing, turns the order of a text or acts on a screen shown as `<U+XXXX>`, with half a surrogate pair and the
  marks past the fifth on one character, or made one line for a name or a notice. The joiners of emoji and of words, the
  selectors of emoji and ideographs, flags and right-to-left text stay as they are. The list, its exceptions and samples, by
  Unicode 17.0, are in `packages/caney_core/test/hidden_text.json`, for a program in another language.
- `package:caney/markdown.dart`, not in `caney.dart`: `MarkdownView` and `SliverMarkdown` draw a Markdown text (GitHub's), one that grows too, with
  `MarkdownStyle`, `MarkdownWords` and `plainMarkdown`. For a text from a stranger: nothing is fetched or opened without a press, HTML is shown as text,
  characters that are not seen are written `<U+XXXX>`. A link the app does not take is shown by `openAddressText` before it is opened, and with `onLink`
  a screen reader has each link's long press, which shows it too. A link to a file of this computer goes to
  `onFile` as a plain path, where the app gives one, and never one to another computer. Its text is copied in lines, in an app's `SelectionArea` as in caney's
  own. Its work on a long or hostile text is bounded. See `lib/src/markdown/AGENTS.md`. It adds a dependency on `package:markdown` 7.4.0 or later.
- `package:caney/code.dart`: `codeColours` colours the reader's code blocks by the look, over a small lexer (`lexLine`, `codeLanguages`).
- `ShellWords.markdownShowAddress`, `markdownPicture`, `markdownCopyCode` and `markdownFootnote`, in English and Spanish.
- `package:caney_core/links.dart` (plain Dart, no Flutter): `LinkMeasure`, `PlayerLink`, `PieceLength` (`PieceOf`, `NoLengthKeepsUp`,
  `LagUnknown`) and `pieceLength` to measure a server link's speed (bytes over the union of overlapping transfer stretches, excluding
  stretches under 20 ms) and median lag (skipping `serverWaited` pieces), and to choose the shortest whole-fragment piece length that
  keeps up with hysteresis around `inUse`. `linkFromLoads` reads a `PlayerLink` off the files a page loaded, for a start with nothing
  measured yet.
- `WindowPlaces(store, rememberOpen: true)` keeps which windows are open, and `lastOpen`, `openAgain` and `forgetLastOpen`, with
  `LastWindow`, open them again the next time, in their size and place. A window that was closed stays closed; those that went with the app,
  or a killed one, come back. Their kind, title and `args` are written to the store. `rememberOpen` may be set while the app runs, as a
  person's setting: off, what was kept of the open windows is forgotten. A `WindowsHost` keeps the `WindowPlaces` it was made with while it is
  mounted. See `lib/src/windows/AGENTS.md`, "The windows of last time".
- `WindowRequest.place` and `AppWindowHandle.setPlace`, with `WindowPlace`: a window opens where the app says, and is moved there later. A
  place is a point in the work area of a display, in its logical pixels, and is never out of reach. On Windows, Linux under X11, macOS and
  a browser's pop-up; `setPlace` answers false on Wayland. With it `WindowPlaces` keeps a window's place on macOS too. See
  `lib/src/windows/AGENTS.md`, "Size and place".
- `MainWindowHandle.title` and `setTitle`: a main window made in Dart is named for what is in it.
- `PictureFrame` (`package:caney/shell.dart`): a picture that fills the window, edge to edge, with the app's controls that go by themselves, lists over it, a ground where there is no picture
  and one Back, for a pointer, touch and a remote. Over a picture a dark bar fades into it; where there is no picture the controls are always shown. With `PictureLayers`, `PictureList`, `PictureEdge`, `PictureStart`, `PictureSide`, `WebPointer` and the new word `ShellWords.showControls`.
  See `lib/src/shell/PICTURE.md`.
  What its `picture` holds, a platform view's focus node too, is no stop for arrows or Tab; a control with `autofocus` in a bar (`ToolButton` takes one) has the focus each time the start or a key shows the bars; `PictureLayers.covered` counts the fade beyond a dark bar; under `Steering.automatic` Back after an OK that entered them hides them first. One press of Android's Back takes one step, though the system tells of it twice. A list with `walk: false` has its arrows and OK from the first press.
- `PictureFrame.hideWhileFocused` lets the controls time out with keyboard or remote focus. Focus returns to the picture, and a key of `opens` shows the controls and restores focus.
- `ShortcutSpec.also` adds fixed unmodified keys alongside the editable chord, or on their own. `ShortcutSpec.repeats` can make a held key act once. `ShortcutTable.handler` takes boolean
  actions for `Focus.onKeyEvent` so that a shortcut can leave a key to the next focus handler. `ShortcutSettings` names the owner of a fixed key when an edit conflicts, with the new word
  `ShellWords.shortcutKept`. A shortcut on Android's Back key acts once a press and takes all of it, and that key only ends the wait of `ShortcutSettings` for new keys.
- `ShellNotices.show(replace: true)` replaces the current notice and starts its timer again while the queue waits; a replaced notice that stays until dismissed, or has an action, comes back in
  front of the queue. `NoticeView.plain` shows live-region text in the app's style over a picture, with no controls or focus. See the television example in `lib/src/shell/ARROWS.md` and in the
  gallery.
- `ShellRoutes.query`, what the address says after its `?` by name, and `ShellRoutes.goTo(section, item:, query:, replace:)`, which writes it and
  can put an address in the place of the entry shown, with no `BuildContext`. `go` is as it was.
- `EscapeLeaves` (`package:caney/shell.dart`): Escape leaves a whole page over another, as Back does, while it is shown and the focus is on it or on
  nothing, after everything in it that has a use for the key, and once a press. See `lib/src/shell/PIECES.md`.
- `Steering.automatic`, for where an app cannot know what steers it: the pointer's until an arrow or a key that only a remote or a pad has (OK, a pad's buttons, channel up and down, the guide and
  the like), then as `Steering.arrows` until a mouse moves or a touch. Such a key turns it also where the app or a terminal has a use for it, and is left to them, so what an app opens from a home
  of its own comes up as for a remote; an arrow there turns nothing, but for one of `ShortcutTable.handler` that moves the focus. On Android, up and down leave a single-line text field that
  nothing around claims. `ShellReachScope` is a `StatefulWidget` now, and a `switch` over `Steering` needs the new case. See `lib/src/shell/ARROWS.md`.
- Sign-in by a key alone (`SignInMethodKind.accessKey`: an access key, a token, hidden as a password is) and by a name alone (`SignInMethodKind.account`), in
  `SignInCallbacks`, `SignInBackend` and `SignInFlow`, and further fields of the app's on the first step (`SignInField`, `SignInScreen.fields`), as what a device
  is called. An exhaustive `switch` over `SignInMethodKind` needs the new cases.
- A brand's accent on some looks only, or one for each: `Appearance(accentFor:)` and `AppLook.branded(accent:)`, with `LookAccent`. The accent is moved
  until it reads, as the brand's is.
- The web's first paint in the chosen look's own ground: the app keeps the look beside the mode, and `caney_mode.js` draws the ground the page
  lists for it. `pageWithLookGrounds` (`package:caney/testing.dart`) writes that list into the app's `index.html`. Run `dart run caney:web`
  again for the new script and stylesheet.
- `Appearance.onChangedFrom`: the person's choice with the one before it, so that the app's store knows which of look, mode and language changed.
  `onChanged` is as it was.
- `walkWithArrows` and `ArrowWalk` in `package:caney/testing.dart`: a screen walked as a remote does, for an app's test that everything on it is come to and left.
- `SettingsRow` takes `onTap` (the row is one button), `autofocus`, `after` (buttons at its end, pressed for themselves) and `value` (a short word at its end at every width). With
  `Steering.arrows` or `Steering.automatic` it is at least 56 high.
- `NowPlaying` (`package:caney/playback.dart`), with `PlayingInfo`, `PlayingPicture` and `PlayingKeys`: what plays, its pictures, position and keys on a browser's media session, which goes with a
  `PictureHost`'s element to a window of the app; and on Android's, for a headset, a television's panel and an assistant. On the desktops and iOS it is not available and does nothing.
- `KeepAwake` (`package:caney/playback.dart`): the screen stays on while anything holds it, in a browser (by each window of the app that shows), on Windows, on macOS and on Android (by a plug-in class,
  which the build registers by itself); on Linux it is written and has not run. Not available on iOS. A hold says why: an empty reason is an `ArgumentError`, and one too long for a system is cut there.
- `TestKeepAwake` and `TestNowPlaying` in `package:caney/testing.dart`, for an app's tests: what is held and why, what was told to the system's media session, and its keys pressed by the test.
- `packages/caney_core`, plain Dart that caney depends on by path: `WordPack` (words and symbols in several languages, read
  from JSON), `AppWords` (the lookup, the languages' plural rules, `{brand}` and arguments filled in in one pass),
  `AppBrand` (name, accents and the application's own `names`, such as `{cli}`, filled in as `{brand}` is;
  `AppBrand.ofBuild` for `--dart-define-from-file`), and the names of languages from the Unicode CLDR.
- `package:caney/appearance.dart`, also in `caney.dart`: `AppLook`, a look with a light side and a dark one that makes a
  whole `ThemeData`; the `BasicLooks` neutral, paper, slate, terminal and contrast; `branded`, with an accent moved until it
  reads; `LookScene`, `LookSideOf`, `systemMarksOver`; a terminal's colours from the look; `AppLook.fromJson`, which
  reads a look over another one from what `toJson` writes, however it was made, leaving out words that are empty or
  that caney says itself unless the source is trusted; and `checkLook` in `testing.dart`.
- The person's choice of look, mode and language: `AppearanceChoice` (three strings), `Appearance` (what is offered, what
  is chosen, what an organisation set, the app's default mode and a look shown over the chosen one), `AppearanceBuilder`
  (what `MaterialApp` takes, and the words in scope), `AppearanceSettings` (with notes of the app's under its rows, and
  saying when what was chosen is not there), `AppearanceButton`, and `AppSymbol` with `IconSymbol` and `PaintedSymbol`.
  An app that gives no words of its own is in English, with no language to choose.
- caney's own words in English and Spanish, under `shell.`, `plot.` and `signin.`, that an app's or a look's pack replaces.
- `AppLook(componentThemes: false)` for an app with component themes of its own: the colour scheme, the text, the extensions and
  `refine`, and no themes of Flutter's widgets. A side's `LookContrast(componentThemes:)` says it apart for high contrast.
- `LookScenes(enabled: false)`: no `LookScene` below it draws.
- A `plate` on the light sides of the basic looks, which `checkLook` holds to 3:1 for a white mark and a black one. In the dark,
  `BasicLooks.contrast`'s cards and panels are a step off the ground.
- `ShellLook.fromLook`'s selected row is washed only as far as the accent, the text and the quiet text read on it, under a pointer
  too.
- Tab or an arrow that comes into `AppearanceSettings`' looks or a `SegmentedChoice` lands on the chosen one.
- `caney_mode.js`, a fourth file of `dart run caney:web`: a page's first paint takes the mode the person chose, and until
  the app has run the one the page's own `<html data-caney-mode>` says.
- The splash's own words are in Spanish on a page whose `lang` is Spanish.
- The app `dart run caney create` makes has a brand, words in English and Spanish and `AppearanceSettings`; the gallery
  shows each basic look on both sides.
- `LookTokens` takes `focus`, `scrim`, `onScrim` and `plate`, all optional; the focus ring and a remote's marks draw in `focus`, the accent
  where none is given. `checkContrast` takes the shell's grounds and another minimum.
- The text of what caney shows can be selected and copied: each section, side pane, panel, dialog, list and detail, table, settings, notice and the frame's bars, each by itself, in the page and in every
  window. `SelectableTextArea` does the same for a route or a window of the app's, `selectableText: false` on `ShellFrame`, `AppSection`, `ShellPanel` and `showShellDialog` says not, and so does Flutter's
  `SelectionContainer.disabled`. `ItemTree.selectableText` is on by default and goes with `drag`. A mouse's drag that starts on words selects them and a finger held on words selects one; every other press, hold and drag does what it did, what is out of sight is not copied, and
  with `Steering.arrows` nothing is selectable. See `lib/src/shell/TEXT.md`. A selectable
  `Text` has a pointer's region above its paragraph, so a test that read `renderObject<RenderParagraph>(find.text(...))` reads its `RichText`. Adds the `cupertino_ui` package as a direct dependency (`material_ui`
  already brought it).
- `SecretField(builder: (context, menu) => TextField(contextMenuBuilder: menu))` (`package:caney/secret.dart`), around an app's own `TextField` or `TextFormField`: a password that is revealed in the
  field is copied and cut as `copySecret` does it, private and cleared after a while, by keys, menu, screen reader and the browser. A refused cut leaves the text, and the menu gives it to no other
  program; on Android and iOS nothing is copied, and iOS keeps the system's own menu. `SignInScreen`'s password and code use it, and Ctrl+Z no longer brings back what that screen cleared. See
  `lib/src/files/SECRETS.md`, "A field".
- Ctrl+A (Cmd+A) in the rows of an `ItemTable` that selects rows selects every row shown.
- `WidgetPicture`, a third `PlayerPicture`: a player that gives only a widget of its own (on Android, a platform view) shows in the newest `PictureSurface` of its host, and moves to another with its
  State and native view. A surface that leaves the tree with none built in its place takes it along, and it is built anew.
- `tool/android_test`: what `WidgetPicture` and caney's parts did on Android, and the scripts that make and drive the app it was tried in.
- `pickFolder` (`package:caney/window_files.dart`): the person chooses a folder, from `start` where it is given: on Windows a dialog of caney's own over the window that asks, on macOS and Linux
  the platform's; `FolderRefused` in a browser, which gives no path of a folder.
- `ShellReach` and `ShellReachScope`: an app says once that its screen is seen from across a room or steered with a remote, and the margin, the size of text and the ring around what has the focus follow it.
- With `Steering.arrows` the rows of `ItemTable` and `ItemTree` are used with four arrows and OK alone: along a row to its controls and back, and out of the rows at their edges, where a held arrow stops.
- `ItemTable` and `ItemTree`: a remote's OK (`select`) and a pad's A press a row, as Enter does.
- With `Steering.arrows` an arrow that comes to a text field, the app's own too, opens no keyboard on the screen and goes on; OK begins to type.
- `CommandPalette`: a remote's OK runs what is chosen.
- With `Steering.arrows` Flutter's buttons and `Switch` have the ring too, an option of a `SegmentedChoice` is filled, and up and down pass by no `SettingsRow` whose control lies aside.
- The focus is seen wherever keys are in use, with a pointer too: a `SegmentedChoice` fills the option that has it, and a switch row, a table's checkboxes and sort headings, the buttons of `ShortcutSettings`,
  notices, `SecretText`, `CommandLine` (its button and its text) and the sign-in screen, its method tabs too, have a ring. So have the entries of caney's menus, and, where a `SegmentedChoice` or
  the looks of `AppearanceSettings` are too narrow to lie beside each other, the button and the entries of their menu. The sign-in screen's method picker, which stands for its tabs where they
  do not fit, keeps Flutter's own highlight.
- One rule says in every piece when the focus is marked: not after a touch; not a focus that moved after a press and before the next key, that a hover brought in its own event or that came
  to a touched screen, until a key moves or finds it; and never by a modifier alone. A press on another row of a table or a tree takes the mark. The
  focus rings of an `AppLook`'s theme follow it, so a theme's `side` resolved as focused is null while no key is in use. An app's widget test on Android sends a key before it expects a ring.
- `Steering.arrows` marks the focus from the start, before any key, so the first OK presses and the first arrow moves; after a touch, the first OK or arrow only marks the focus (except at a text
  field, a terminal or an app's own `Focus` with `onKeyEvent`). A held OK presses once where arrows steer (both `Steering.arrows` and `Steering.automatic` once turned), unless something below has
  a use for its repeats (a text field's Enter, `ShortcutSpec(repeats: true)`, a widget with keys of its own, or a row's menu), so a stepper on `ActivateIntent` goes one step a hold.
- caney's menus have the colour and edge of its dialogs (`LookTokens.raised` and `border`), with or without component themes, whatever the app's `menuTheme` says of those two.
- With `Steering.arrows` the arrows leave a part of `ShellFrame` and of `ListDetail` at its edge, and come back to where it was left; the first one comes to the section's chosen row. Dividers take no focus.
- A `ListDetail` whose detail closes beside the list gives the focus to the list, and a table or a tree keeps it when the row whose control was pressed is removed.
- With `Steering.arrows` text with nothing in it to press is scrolled by the arrows. Up and down go past a `Slider` and a `RangeSlider`, and every arrow past a radio of a `RadioGroup`, changing nothing.
- With `Steering.arrows` a rail of icons shows its labels while the keys are in it, over the section.
- With `Steering.arrows` the arrows go on past a plot and a terminal until OK takes hold of it; OK again, not Enter in a terminal, lets go.
- With `Steering.arrows` a held OK opens the menu of a row of `ItemTable` and `ItemTree`; where a row has one, a short OK acts as the key comes up.
- `create`: on Android the system draws no green frame of its own around the whole app when a key is pressed. In an app that is there already the line goes into its theme by hand (`lib/src/shell/ARROWS.md`).
- An icon in the tray (`package:caney/tray.dart`): `AppTray` on Windows, Linux desktops with a tray and macOS, drawn by the app, with a menu that is made as it opens; `TestTray` for an app's tests. See
  `lib/src/tray/AGENTS.md`.
- One running app (`package:caney/one_app.dart`): `OneApp.claim` says whether this start is the first and hands a later start's words over to it; `TestOneApp` for an app's tests. See
  `lib/src/one_app/AGENTS.md`.
- Shortcuts that work in every program (`package:caney/anywhere_keys.dart`): `ShortcutSpec.anywhere` in the app's table and `AnywhereKeys.follow`, on Windows, X11, Wayland desktops with the
  GlobalShortcuts portal and macOS. `ShortcutSettings` shows them with the rest, takes their keys away and says what the system answered: had, another program's, the person's own
  choice. `TestAnywhereKeys` for an app's tests. See `lib/src/anywhere_keys/AGENTS.md`.
- `ShortcutTable.none`: the override of a shortcut that the person took the keys from.
- Chord text has `F13` to `F24`.
- A small window over the others for a moment (`package:caney/quick_window.dart`): `QuickWindow` takes the keyboard, goes on Escape and as it loses it, and gives it back. See
  `lib/src/quick_window/AGENTS.md`.
- The app started as the person signs in (`package:caney/login_start.dart`): `LoginStart` turns it on and off, says what the system holds, and leaves what the person turned off there;
  `TestLoginStart` for an app's tests. No sign-in was tried on macOS. See `lib/src/login_start/AGENTS.md`.
- `HandOverOffer.outcome`: what a hand-over came to, true as soon as it was taken for good.
- An app that lives on with no window: `MainWindow.startShown` and `MainWindow.closing`, `AppWindows.main` with `hide`, `show` and `raise`, whose answer says whether the system let the window come to the
  front, `MainWindow.lastWork`, done once however the app is quit (Cmd+Q, the closing of the window, `quitApp`), and `quitApp`. Without an icon in the tray the window is minimised and never hidden. See `lib/src/windows/LIFE.md`.
- `MainWindow.minimizeHides`: a minimise by the person hides the main window as `hide` does, on Windows, macOS and X11; Wayland tells nobody of one. It and `closing` are read and set on `AppWindows.main` while the app runs.
- `ShellPanel.leading` and `titleStyle` for the bar the frame draws (a portrait, a name in its own typeface), and `ShellPanel.shortcuts` for the keys in the tooltips of its buttons.
- `dart run "caney@{git: https://github.com/Boriken-Dev/caney.git}" create my_app` makes a new app: a shell with a list and its detail, settings, the palette, addresses, light and dark
  looks, a sign-in to fill in and a test, for the web, Windows, macOS and Linux. Two tabs of its page follow each other's settings. It writes over nothing.
- `dart run caney runner`: the runners that `flutter create` made for Windows and macOS start the engine with no window, for an app that makes its main window in Dart. It can be run at every build, and
  fails with nothing changed where a file is not as Flutter's template: one with something of yours in it is never deleted. It prints the `mainWindow:` the app needs then. `create` does the same, so a new app's main window is made in Dart on Windows too.
- `create --forms`: the new app's settings drawn from a JSON Schema by guatiao, checked and kept. Building that app needs Rust, and it has no web.
- `tool/gallery`: an app that shows every widget with the code that makes it, and the pictures of the README drawn by one command.
- `tool/benchmark/shell.dart`: counts builds and times frames of a shell with a long list.
- `package:caney/terminal.dart`, not in `caney.dart`: `TerminalScreen` and `TerminalScreenView`, a terminal over the app's own bytes, with a search and links. Every key but the clipboard's is the program's, a paste
  whose lines would run is asked about, and so is a program that wants to copy. What a program prints types nothing, and takes no more time or memory than a screen needs. Adds the
  `xterm2` package, of which an app without a terminal builds nothing.
- `ShellRoutes`: the section and the item of a shell in the address, over `MaterialApp.router`.
- `fileLayoutStore`: a `SyncLayoutStore` over a file.
- `WindowPlaces`, for `WindowsHost.run` and `wrap`: the main window made in Dart and the opened windows open again in the size they were left in, maximised, and where the system tells it
  (Windows, X11) in the same place, or in sight when that display is gone. Kept through a `LayoutStore` of the app's.
- `package:caney/input.dart` (also in `caney.dart`), for a view of another computer: `SystemKeysArea`, inside which Alt+Tab, the Windows key and the like go to the
  app while it has the focus, with `systemKeys` saying whether they do and Ctrl+Alt+Shift+Escape always giving them back; `PointerPictureArea`, whose pointer is a picture of the
  app's; and `PointerLockArea`, which locks the pointer and tells its motion. `SystemKeysArea.askAgain` is for a button that gives the keys again, and `TestInput` of `testing.dart` plays
  the keys and the lock in a widget test: `flutter test` takes neither from the machine.
- `clipboardWatch`, `readClipboard` and `writeClipboard` (`package:caney/window_files.dart`): the clipboard tells when somebody else changed it and what kinds are there, text, HTML, a picture and
  files are read and written at once, and contents may be fetched only when somebody pastes (Windows and Linux; elsewhere the answer says there is no such thing). What a password manager marks as private is
  told so and not read. `TestDesktopFiles` plays it in a test, with the answers of macOS or of a browser where `clipboardLike` says so, and `flutter test` touches no clipboard without it.
- `SecretText` (`package:caney/secret.dart`, also in `caney.dart`): a password or a key as dots, fetched only as the person reveals or copies it, hidden again after a time, when the app is left and when its row goes, with
  letters, digits, signs and unseen characters told apart. `copySecret` copies one marked private and clears it after 30 seconds, or as the app closes, only while it is certain to be what is on the clipboard, and says where it
  stays, as in a browser whose window was left meanwhile; `clearSecretCopy` does it now, and calls off a copy that is still being fetched.
- `package:caney/person_here.dart` (also in `caney.dart`): `WhenAway` calls the app when nobody touched the computer for a time (5 seconds at least), or at once at a lock or a sleep, and again as the person is back. `personHere` says how long
  nobody touched it, tells each lock, unlock, sleep and wake once, and says what this system can tell: a browser page and most Wayland desktops know of the app's own windows alone. No permission is
  asked for. `TestPersonHere` of `testing.dart` plays the person in a widget test. The macOS part has not run yet.
- `package:caney/plots.dart` (also in `caney.dart`): `IntensityGrid`, a dense grid of numbers drawn through a colour ramp of the theme (`PlotRamp`, sequential or diverging) with zoom, pan and a readout, and
  `SeriesPlot`, a line or an area of up to millions of points with a position and a range that is brushed and adjusted by pointer, finger, keyboard and screen reader.
- `ShortcutSettings`: the person changes a shortcut by pressing the keys, and is told when another has them.
- `CloseGuard`: a window asks before the person closes it while there is something to lose, on the desktop in the app's words and in a browser in the browser's.
- `EdgeBar`: a bar that hides in full screen and comes back at the top edge.
- `AppLink` (`package:caney/links.dart`): opens here by a press, aside by the middle button or Ctrl, with a menu that has its address to copy; `pageLink` gives a route's whole address.
- `SettingsGroup`, `SettingsRow` and `SettingsSwitch`: settings in cards, the control at the end of its row or under its words where the row is narrow.
- `EmptyState`: what a place says while it has nothing to show, or could not read it.
- `QrPicture` (`package:caney/qr.dart`), a QR code in whole pixels of the screen, which needs the `qr` package.
- `TabStrip`: tabs on one line that never scroll, whose labels, icons and last a menu give way to the room; drag, keys, close, rename and a menu a tab, and the selected tab stays where it
  is while titles change. `ToolButton`, `ToolMenu` and `ShellMenuItem` for the bars around it, 28 a side for a pointer and 40 for a finger.
- `MenuArea`: a menu of `ShellMenuItem`s on any row or card, by the right button, a held finger, the menu key and Shift+F10, and a named action of a screen reader; `ItemTable.menu` for the rows of a table.
- `ShellFrameControl.closeNavigation()`: closes the drawer after a choice in the side pane.
- `ShellPanel.menu` and `LayoutControls.items`: the app's own entries in the panel's menu.
- `ItemTable`: rows under columns that leave in the app's order where there is no room, or a card a row; sort headers, selection, what is unfolded under a
  row, and a keyboard's place that is a row and not its number. `tool/browser_test/item_table.mjs` runs it in Chrome, Edge and Firefox.
- `ItemTable.current`: the row whose detail is open beside the table is marked, apart from the rows that are checked.
- `ItemTree`: items one inside the other, for a side pane of folders or a document of tens of thousands of rows: what is open, the keyboard and the scroll stay with an item's id, rows of any
  height with buttons, a menu and a drag out of the tree, text that can be selected, folders that are asked for as they open and may fail or be empty, a filter, and a screen reader is told each row's level
  and place. `tool/browser_test/item_tree.mjs` runs it in Chrome, Edge and Firefox.
- `SegmentedChoice`, one choice out of a few in a row, which is a button with a menu where the row does not fit.
- `CommandLine` (`package:caney/command_line.dart`), a command the person is to run, whole and selectable, with a button that copies it and says whether it did.
- `clipboardText` and `copyText` in `package:caney/window_files.dart`: the clipboard's text, answered within a time (`PastedText`,
  `PasteRefused`, `PasteUnanswered`), and a copy that says whether it was made, both through the window the click was in.
- `ListDetail`: a list and its detail beside each other where both have room, else the detail as a page over the list, with the state of both
  kept, and `ShellLayout.paneSize` for the size the person gives them.
- `showShellDialog` and `ShellDialog`: a dialog in the middle of the window that is a sheet in a narrow one, keeps its state between the two,
  and asks `dismissible` with the cause (`ShellDismissal`) before it is dismissed.
- `ShellFrame(railNames: true)`, `SectionRail(named: true)`: each section's name under its icon in the narrow rail, `ShellLook.namedRailWidth`
  (88) wide and wider as the person enlarges text; a name that is cut is told whole by a tooltip.
- `ShellFrameControl.toggleRail` and `canFoldRail`, `ShellLayout.railLabelled`: the person folds the rail or unfolds it at any width that has
  one, and it is remembered.
- `SyncLayoutStore`: a `ShellLayout` made with one is as it was kept from the first frame. `browserLayoutStore(key)` in
  `package:caney/web.dart` is one over the page's `localStorage`.
- `ShellBreakpoints.short` and a height for `formFor`.
- `WindowFullscreen.of(context)`: whether the window a widget is drawn in is full screen, told to listeners however it changes, and
  `request` to enter or leave it: a window opened by the app, a main window made by `WindowsHost.run`, a browser page and its windows.
  `tool/browser_test/fullscreen.mjs` runs it in Chrome, Edge and Firefox.
- `ShortcutSpec(reserved: true)`: a shortcut that fires although `leaveTo` keeps the keys for the focused widget. `ShortcutTable.bind` gives
  the bindings with `BoundShortcuts.specOf(KeyEvent)`, by which a widget that takes every key knows the shell's: decided at the key-down, the
  same for the key's repeats and its key-up.
- `package:caney/instance_link.dart` (also in `caney.dart`): `InstanceLink.connect` links two running instances of an app over a
  `LinkChannel` (`pageChannel` between two pages of one origin, `streamChannel` over one stream of a cabuya link, `memoryChannels` for
  tests), each told what the other says of itself; named streams of cabuya's multiplexer, `CallStream`, `StatePublisher` and
  `StateStream` over them; and `handOver`, which lets go last (ready, go, have), with `fateOf` an id on a later link. A third page on a
  page channel is refused. `tool/browser_test/instance_link.mjs` runs it in Chrome, Edge and Firefox.
- `SignInBackend.offer()` and `startAgain()` may throw a `SignInDenied` or a `SignInHeld`: `SignInFlow` shows its reason with the retry
  button, for a `SignInHeld` after its count, where it said the server cannot be reached.
- `package:caney/playback.dart` (also in `caney.dart`): `PictureHost` keeps a player's `ElementPicture` (a browser's media element) or
  `TexturePicture` (a `TextureFrame` that may change while it plays), and `PictureSurface` shows it, in the `fit`, in whichever window it
  is drawn: a texture in every surface, an element in the newest surface in the tree with its tickers on, waiting in the page and playing
  on while there is none. In a browser window of the app the element is shown by its captured stream in a muted copy where a move would
  reload it, and moved there where it plays on; one that cannot be captured is moved, `move` says `restarts`, and `resume` gets a
  `PictureRestart` with where it was and whether it played. `takesPointer`, a placeholder, and `dispose` giving the element back its
  styles and its place. `tool/browser_test/playback.mjs` runs it in Chrome, Edge and Firefox.
- `clipboardFiles(context, {alsoWithText})` in `package:caney/window_files.dart`: the files and the picture a paste would give now, for
  a Paste button, read from the click by the paste's rules with the focus anywhere; empty for none and for a refusal, never thrown.
- `AppNotifier(appIcon:)`: on Windows the path of the app's icon, written as the application id's `IconUri` at the first `show` unless
  one is there whose file still is, and taken away by `forget` with the key.
- `TestDesktopFiles` in `package:caney/testing.dart`: an app's widget test drags files over, drops them on and takes them away from
  a point of a view, and puts paths, a picture or text on a clipboard the paste keys read, through the app's own `FileDropArea`s and
  `FilePasteArea`s and caney's rules, with nothing of the system registered or read.
  With `answersLate` its clipboard answers at `answer()`, as Linux's does, so a test has the paste key held and let go before that.
- `PageAddress` and `addressRouteInformationProvider` in `package:caney/testing.dart`: an app's tests drive links, reloads, back and
  forward over an address of their own.
- `ShellFrame.phoneBarKey`: a test finds the phone bar by it, and which entry is selected in the entries' semantics.
- `pageRouteInformationProvider()` in `package:caney/windows.dart`: a `Router`'s route information provider that keeps the page's address
  where the app's windows are views and the engine keeps none: the first route from the address, one history entry per navigation and
  none for a replacement, back and forward given to the app, the router's state kept in the entry beside another script's, the app's URL
  strategy (hash, path under a prefix, or none) respected. Flutter's own provider elsewhere. `tool/browser_test/address.mjs` runs it in
  Chrome, Edge and Firefox; `cdp.mjs` and `bidi.mjs` gained `history` and `reload`.
- `package:caney/look.dart` (also in `caney.dart`): `LookTokens`, a `ThemeExtension` of the semantic colours (`bg`, `surface`, `raised`, `border`, `text`, `muted`, `accent`, `onAccent`, `success`, `warning`, `danger`), `radius`, `controlRadius`, `gap`, `padding` and `density`, with `fromScheme`, `of(context)`, `copyWith`, `lerp` and value equality. `package:caney/testing.dart`: `checkContrast` names each pair below 4.5:1.
- `package:caney/shell.dart` (also in `caney.dart`): the pieces a shell is built from, over data and callbacks, in `LookTokens` colours, with every word through a replaceable `ShellWords`.
  - `ShellFrame`: the frame of a window over `AppSection`s, a `ShellLayout` and `ShellBreakpoints`, with the slots `topBar` (over the sections where `topBarOver` says), `strips`, `railHead` and `railFoot`, `right` and `bottom` panels, `dock`, `statusBar`, `notices` and `over`. A labelled or icon rail, a drawer (rail and side pane) or a phone bar with More by width; each section's main kept alive in a `Navigator` of the frame's own, so a pushed route stays under the bars and the dock; the dock keeps its state through sections, widths and forms; safe areas counted once; back closes the drawer, a sheet or a full-screen panel first. The app may own the section (`section`, `onSection`). Every part of the frame is read out by a screen reader, and panels close and move with one on. `AppSection.keep: false` disposes a section when another is chosen, `listed: false` leaves one out of the rail and the phone bar, and `dividerStep` is how far an arrow key moves a divider. `ShellFrame.of` and `ShellFrame.areaOf`, a `ShellFrameController` for what is above the frame, `wrapWindow` for the app's own widgets around a panel's window, and `drawerIcons` for the icon rail beside the side pane in the drawer.
  - `ShellPanel`, `PanelFocus` and `LayoutControls`: a panel beside the main view, as a sheet or full screen by width unless pinned, or in a window of its own opened in the click (beside when none opens, its room given back while out, back as it was when the window closes); at the end or, with `atStart`, between the rail and the section; a section may give its own (`AppSection.right`, `bottom`); a body stays built while closed unless `keep` is false, and goes out to a window and back with its state; `underMain` puts a bottom panel under the main view alone; `header` draws the app's own bar; `maxShare` holds it to a part of the frame; one part takes the work area, with its state and the focus kept, and gives back each size to the pixel. `LayoutControls` draws the `buttons` named, with their `shortcuts` in the tooltips; `ShellPanel.windowed: false` keeps a panel in the frame.
  - `ShellLook` (rail and bar grounds, the selected entry as a fill or a `selectedDecoration` with its own `selectedIcon`, rail widths 56 and 226, bar height, and the rail's `railPadding`, `rowHeight` and `rowGap`, and the text styles of a `SideRow`) and `ShellWords` with a `ShellWordsScope`.
  - `AppSection`, `SectionGroup` and `SectionRail`: icon or labelled, group headings, entries at the foot, `head` and `foot` slots, badges, arrow keys, Home and End; a list longer than the rail scrolls between the slots, by the least that shows the selected entry whole.
  - `KeptAlive`: built when first shown, then laid out at the full size with its ticker off and no pointer, focus or reading while hidden, never an `Offstage`.
  - `ResizeDivider` (drag, arrow keys, Shift for larger steps, Home and double click reset, a spoken label and value), `SplitPane` (either axis, nestable, minimum and maximum, no overflow when both minimums do not fit), `SidePane` and `SideRow`.
  - `ShellBreakpoints` and `ShellForm`: phone bar, drawer, icon rail or labelled rail for a width; neighbouring numbers may be equal and that step is then never answered. `panelBeside` and `panelSheet` place panels apart from the rail's widths.
  - `ShellLayout` over a `LayoutStore` (and `MemoryLayoutStore`): the section, each section's side width, collapse, item and scroll, each panel's open state, size and placement, as one JSON text written on a choice and at a drag's end, one write at a time. A text that is not a layout is ignored; sections may be unknown when it is read; a store that fails is told to `onError`. `reset` puts the arrangement back.
  - `CommandPalette` and `showCommandPalette` over `CommandItem`s or an async source (a late answer to an old query is dropped), `ShortcutTable` and `ShortcutSpec` (overrides as chord text with bad ones named in `rejected`, keys shown in Apple's symbols on a Mac, `chord` is Cmd on macOS and Ctrl elsewhere, a shortcut of a key a field uses does not fire while one has the focus).
  - `CommandItem` takes an `id`, a `symbol`, `keywords` (matched, never shown) and a `group` (a heading over its rows); past `limit` the count says how many match; `CommandPalette` and `showCommandPalette` take a `refresh` that asks the items or the source again, keeping the chosen row.
  - A chord with Ctrl and Alt does not fire for a character typed with AltGr.
  - `ShortcutTable.bindings(leaveTo:)`: no shortcut of the table fires while the focused widget keeps its keys.
  - `ShellNotices` and `NoticeView`: one queue of short notices, one at a time, announced to screen readers, held while the pointer or the focus is on one, longer with an action. How long one stays goes by its kind (`durations`); an error stays until it is dismissed, `show(duration:)` gives one its own time, and the card shows how many wait. A notice is seen over a page, a dialog or a menu that covers the frame. `ShellNoticesScope` and `ShellNotices.of` give each window its queue; two views over one queue are an assertion.

- `openLinkWhen` that answers false at once drops what the address comes to, so an address that then fails is no unhandled error. The splash leaves the words the page set meanwhile at a stage that has none of its own.
- Linux notices in `package:caney/notify.dart` (`LinuxNotifier`, `LinuxBus`) over `org.freedesktop.Notifications` on the D-Bus session
  bus using the `dbus` (`^0.8.1`) dependency: lazy connection on first `ask` or `show` (pre-use `leave` from `DBUS_SESSION_BUS_ADDRESS`
  or `$XDG_RUNTIME_DIR/bus`), `ask` via `NameHasOwner` and `ListActivatableNames`, `Notify` with `replaces_id`, capability-aware body
  escaping and `default` action, `desktop-entry` and `suppress-sound` hints, sequential `show`s, `NameOwnerChanged` server-restart
  handling, `ActionInvoked` with `ActivationToken` and GTK 3 `dart:ffi` main-window presentation (`gtk_window_present_with_time` and
  `gdk_wayland_display_set_startup_notification_id`), `NotificationClosed`, `withdraw`, `dispose`, and 5-second timeouts. Shared
  main-view selection in `lib/src/main_view.dart` (`mainViewWindow`). Tested over a stand-in in `test/notify_linux_test.dart` and
  against a stand-in D-Bus server in `tool/desktop_test/notify_linux_bus_test.dart`. In the test app's windows in a headless sway, on Wayland
  and X11, with the runner's main window and one made in Dart, a click told while the main window was behind another program's gave the
  id once and brought the main window forward with the focus; on Wayland only with the compositor's activation token. On GNOME 40 a click on
  the shell's own banner does the same on X11, where the window is presented with the X server's time; on Wayland that GNOME sends no token.
- `package:caney/notify.dart` (also in `caney.dart`): `AppNotifier` shows a notice outside the window and `NotifyWhenAway` only while no window of the app is looked at (`AppWindows.attended`), withdrawing what it showed when one is. `AppNotice` (an id that replaces, a title, a body, `silent`), `NotifyLeave` (`given`, `notAsked`, `refused`, `unavailable`), `ask` for the person's leave (in a click), `leave` that follows the browser's setting, `opened` with the id of the notice chosen after the page is brought to the front, `withdraw`, `lastProblem` and `dispose`. Nothing is asked or registered until first use. On the web it is the page's own `Notification` (a closed page shows nothing; a frame, a page that is not https or localhost and a browser with no `Notification` are `unavailable`; a constructor that throws is `show` false); on Windows a toast through the Windows Runtime over `dart:ffi`, under an application id registered under `HKEY_CURRENT_USER\Software\Classes\AppUserModelId` at the first show (no Start menu shortcut, no plug-in): `leave` from Windows' setting for the id, the same id replacing a toast, `withdraw` through the notification history, a click restoring the main window (the runner's, or one made in Dart), and `AppNotifier.forget` to take the id's key, Windows' record of it and its toasts away; a toast left when the app ends stays in the notification centre with nothing to open it, so an app disposes its notifier before it exits; macOS and Linux have entries of their own; every other platform answers `unavailable`.
- Notices on macOS: `AppNotifier` over `UNUserNotificationCenter` in caney's macOS plug-in (channel `caney/notices`). `leave` from
  `getNotificationSettings`, read again at each `ask` and `show` and as the app becomes active (`notAsked` until the first answer);
  `ask` puts the question only while not determined; a notice is a request named `caney.notice:<id>`, replaced by the same id,
  withdrawn pending and delivered; caney becomes the centre's delegate at its first show and passes what is not its own to the one that
  was there; a click brings the main window forward and gives the id; `AppNotifier.forget` removes caney's requests. A process with no
  bundle identifier, or an app built without the plug-in, is `unavailable`. `check_macos.sh` checks it over a stand-in centre,
  `--centre` reads the real centre's settings, and `--ask` runs it with a person at the screen, who allows the notices and clicks them.
- `AppWindows.attended`, a `ValueListenable<bool>`: whether any window of the app, the main one included, has the keyboard focus.
- `package:caney/window_files.dart` (also in `caney.dart`): files and links from any window.
  - `FileDropArea` and `FilePasteArea` take files dropped or pasted in the document of the window they are drawn in and look it up again when they
    move between the page and a window. A drop goes to the innermost area on Flutter's hit-test path, so a hidden tab, a place under a dialog and
    one scrolled out of sight take nothing; each file goes to one place. A paste goes to the innermost area with the focus; text with files is the
    field's, and the files are given only with `alsoWithText`. `WindowFile` carries `name`, `mimeType`, `size` and `path` and is read when asked.
  - `pickFiles`, `openLink`, `openLinkWhen` and `saveFile` go through the window of the click: a browser opens a chooser or a tab only for
    that window. `pickFiles`, `openLink` and `openLinkWhen` ask `navigator.userActivation` first and refuse at once when the click is not
    counted by the browser. `openLinkWhen` opens an empty tab in the click (its `opener` cut) and sends it to the address when it comes. `openLink` takes only
    `http`, `https` and `mailto`; `saveFile` takes a file name with no folder, drive or control character.
  - On a desktop they are `file_selector` (1.0.0 and later) and `url_launcher` (6.2.0 and later), new dependencies that every app gets on every
    platform (web build: +2,151 bytes of `main.dart.js`, +13,166 bytes of licence list). `saveFile(folder:)` saves without asking and never over a
    file that is there (`name (2).txt`). `desktop_drop` registers a drop target on the first window only (measured on Windows 11 with
    Flutter's windowing), so it is not a dependency.
  - On Windows, `FileDropArea` takes the files dropped from another program on any window of the app, through an `IDropTarget` of Dart over
    `dart:ffi` (no plug-in) on each window that has an area: the innermost area at the point, once, copy where the source allows it and
    none elsewhere, `over` as in a browser, the point at the window's own scale. A drag with no paths (an Outlook attachment, a file in an
    archive) is not taken. A window with another drop target is left alone, and a Flutter that runs Dart on another thread than the
    window's is refused, each said once. `FilePasteArea` takes Ctrl+V and Shift+Insert: files, else a picture (`PNG`, or a bitmap made into
    a PNG in Dart), as the browser's rule says for text. A folder dropped or pasted is given with its path, a
    null size and bytes that cannot be read. Drops keep working through a hot restart: the hook goes with the isolate, and the next one
    takes over the target the earlier one left (named by the window property `CaneyDropTarget`).
- On macOS, `FileDropArea` takes files dropped on any window of the app and `FilePasteArea` takes Cmd+V, through caney's macOS plug-in:
  a drop view over each Flutter view that has an area asks Dart synchronously on the main thread, so the operation is exact; the same
  rules as on Windows (the innermost area, once, copy where the source allows it, `over` told). Files are file URLs with their paths, their
  security scope opened; files only promised (Mail, Photos, a browser's picture) are refused, a view another plug-in registered for drags
  is left alone, and Dart off the main thread attaches nothing, each said once. A paste gives file URLs, else a PNG, else a TIFF made into
  a PNG when read; the files' own names beside them (as Finder copies them) are not text. A hot restart leaves no call to the ended isolate.
  Built with Swift Package Manager and CocoaPods; run in the test app on a Mac with no Metal device, so its pixels were not seen.
- The macOS plug-in class is `CaneyPlugin` (it registers the passkeys too).
- On Linux, `FileDropArea` takes files dropped on any window of the app and `FilePasteArea` takes Ctrl+V and Shift+Insert, through GTK 3
  over `dart:ffi` with no plug-in: each view that has an area is a drag destination of `text/uri-list` (`file` addresses of this machine;
  another host, no file, an escaped `/` or zero refused; a name that is not UTF-8 given with U+FFFD), with the same rules as on Windows
  (the innermost area, once, copy where the source allows it, `over` told, the view's logical point at any scale). A source that offers
  only the desktop portal's transfer is not taken, a view another plug-in made a drag destination is left alone, and Dart off GTK's thread
  registers nothing, each said once. A paste holds the key while GTK reads the clipboard: files (`x-special/gnome-copied-files`, else
  `text/uri-list`), else a PNG, else a picture GDK reads made into a PNG; text that only names the files is theirs, as on macOS. A hot
  restart leaves GTK no call to the ended isolate.
- `tool/desktop_test/check_gnome.sh` runs the test app on GNOME Shell over Xvnc: files from GNOME's file manager and a click on its banner.
- `tool/desktop_test/check_linux.sh` runs the test app's drops, pastes and notices in a headless sway with Xwayland, on a private D-Bus
  session bus, with a virtual pointer and keyboard and a GTK drag source (`tool/desktop_test/linux_native`), on Wayland and on X11.
- `tool/desktop_test/macos_native` checks the macOS drop view and pasteboard reader in a plain AppKit window;
  `tool/desktop_test/app` has a macOS runner, and `tool/desktop_test/check_macos.sh` runs both checks on a Mac that can draw a Flutter view.
- `WindowsHost` answers every drag of files over the page and over each browser window of the app, with or without a `FileDropArea`, so a file
  dropped where nothing takes it does not open in the browser and take the app away; a drag of text is left to the browser.
- `tool/browser_test/window_files.mjs` runs the cases in Chrome, Edge and Firefox (66, 66 and 62 with 4 not measurable), each in the page and in
  a window of its own, and says which inputs are the browser's own (the drag over the DevTools protocol, the clicks) and which the test makes
  (the drag over WebDriver BiDi, every paste). `bidi.mjs` and `cdp.mjs` gained `drag` and the chooser's answer.
- `tool/desktop_test/app`, a small Windows app of two windows that draws the calls; `flutter build windows` builds it.
  `tool/desktop_test/check.ps1` runs its checks of drops and pastes in both windows and calls their drop targets from another process;
  its pastes read a stand-in clipboard unless `-Clipboard` is given. `tool/desktop_test/restart.ps1` hot restarts it under `flutter run`
  and drops and pastes afterwards.

- `tool/browser_test/window_calls.mjs` measures, in Chrome, Edge and Firefox, what a browser does with a `window.open`, a `target="_blank"`
  link, a download and a file chooser made from a click in a page's view and in a pop-up's view, on the page's own window and document and
  on the view's own: all four work from a view of the page itself; from a pop-up's view the three that need a click work only on the
  pop-up's own window and document, and a download begins either way.
- A page that cannot start says so. `caneyStart(options)` returns a promise that rejects with what failed in the chain it waits on (the
  options, the loader, `initializeEngine`, `runApp`, `addView`) and dispatches `caney-load` with `detail` `failed`; it logs nothing, and
  other scripts' failures are not its concern. The splash shows `data-text-failed` and a button with the words of `data-text-reload` that
  loads the page again, with the bar gone; when nothing has arrived for `data-slow-seconds` (20, 0 for never) it shows
  `data-text-slow` and the same button, and both go when the start goes on. A missing `main.dart.js` leaves the loader unsettled, so it
  is only slow. `tool/browser_test/start_failure.mjs` runs the cases in Chrome, Edge and Firefox.
- `SignInFlow`, `SignInBackend`, `SignInOffer`, `SignInSetup` and `SignInAnswer` (`SignInDone`, `SignInMore`, `SignInDenied`,
  `SignInHeld`): the app's half of a sign-in over a backend the product writes. The flow loads the offer; shows loading, "cannot reach
  the server" with a retry, "nothing set up" and "this app cannot use it" panels in the screen's look, each a live region; drops method
  ids it does not know and a passkey or certificate that cannot be used (unless nothing else remains); opens at a later step and moves
  to one; turns refusals into words (`SignInStrings.refusal`, or `reasonText` given the method just tried); counts a waiting sign-in's
  time from when its offer arrived and goes back to the start, saying so, when it is up; offers "set one up" or "ask an administrator";
  wraps every panel in `frame`; begins again for a new `backend`; and ignores answers that come after the widget is gone, after a new
  backend, after "start again" or after the time is up. It keeps no secret.
- `SignInMethodKind.proxy` (id `proxy`), `SignInCallbacks.proxy` and the screen's panel for it, shown as `certificate` is.
- `PasskeyRequest.fromJson` and `PasskeyAssertion.toJson`: WebAuthn's `PublicKeyCredentialRequestOptionsJSON` and
  `AuthenticationResponseJSON`. A request member the class does not carry (a non-empty `extensions`) is a `FormatException`.
- `SignInStrings`: the words of the new panels and notices, `refusal` (English words for each refusal and method), the proxy and method
  words, and `copyWith`.
- `WebWindowFallback.app`: returned when the app's `viewsReason` option refuses views on the page (such as `"app"`).
- `viewDocument(BuildContext)` in `package:caney/web.dart`: returns the `ownerDocument` of the view's host element on the web, or null
  off the web.
- `bin/web.dart` (`dart run caney:web [--to web] [--check]`): copies or checks `caney_bootstrap.js`, `caney_splash.css` and
  `caney_splash.js` with LF line endings without touching `flutter_bootstrap.js` or `index.html`.
- Multi-view browser windows in Safari (WebKit, on a Mac):
  - `Shims` in `lib/src/windows/web_views.dart` holds back the opener window's own `focus` and `blur` and tells the engine when no
    window of the app has the focus, or has it again (`lifecycle`), so that a window's field keeps the keyboard after the person
    went to the other window and came back: the framework put the focus away on the opener's `blur` and never gave it back.
    `window.caneyShimsOff` names it `lifecycle`.
  - `tool/web/caney_bootstrap.js` includes `"WebKit"` in `measuredEngines`, detected by `window.safari`, `GestureEvent`, no
    `TouchEvent` and no touch points.
  - `tool/browser_test/webdriver.mjs` (`CANEY_DRIVER=webdriver`) drives `popup_view.mjs`, `views_reason.mjs` and `first_paint.mjs` through
    `safaridriver` against Safari 18.6 on macOS 15.7: `popup_view.mjs` 25 of 25 measurable cases pass, 16 cases are not measurable
    there (input method composition, another device pixel ratio, a pop-up with no click), `views_reason.mjs` 8 of 8.
  - `popup_view.mjs` has a case for typing in a window with no click after the person was in the other window, and one for the opener coming to the front with no press in it (41 cases);
    its readings of the app go through the window in use, so a driver does not bring the opener's window to the front between the keys.
- Multi-view browser windows in Firefox (Gecko):
  - `Shims` in `lib/src/windows/web_views.dart` retries `NotAllowedError` `navigator.clipboard.readText` and `writeText` calls from the
    focused activated pop-up (`_clipboardFromPopups`), because Firefox requires transient user activation in the calling document.
  - `tool/web/flutter_bootstrap.js` includes `"Gecko"` in `measuredEngines`, detected via `window.mozInnerScreenX` and
    `CSS.supports("-moz-orient", "vertical")`.
  - `tool/browser_test/bidi.mjs` drives `popup_view.mjs` (34 of 34 measurable cases pass, 3 IME composition cases unmeasurable over BiDi),
    `views_reason.mjs` (6 of 6) and `first_paint.mjs` (6 of 6) against Firefox 162.0.2 over WebDriver BiDi (`CANEY_DRIVER=bidi`);
    `window.caneyShimsOff` disables individual shims for measurement.
- A browser window draws at the pixel ratio of its own screen. The engine keeps one ratio for the page, so the page now takes that of
  the window in use (the opener or the pop-up last focused, pressed or opened) and follows a change of it while the window is open
  (`WindowRatio`, installed by `WindowsHost.run`). The other window is drawn at that ratio until it is used. Measured with an emulated
  scale in Chrome and Edge. A page's own `matchMedia('(resolution: <n>dppx)')` query hears the change too, as a real one does (`change`
  on each flip of `matches`, `onchange`, `addListener`); the engine's and a page's queries are held only while they have a listener.
- The browser tests also run on a Wasm build (`flutter build web --release --wasm`) in Chrome; their servers send `.mjs` as JavaScript.
- `AppWindows.webFallback`, a `WebWindowFallback?` (`engine`, `frame`, `start`, `windowing`): why a browser page's windows are
  not views, null where they are. `InlineWindows(webFallback:)` and `AppWindowList.webFallback` carry it for windows an app makes.
- `tool/web/flutter_bootstrap.js` leaves `window.caneyViewsReason` and starts views by a list of engines measured to work
  (`["Chromium"]` by `navigator.userAgentData.brands`), which a page may replace with `window.caneyViewEngines`;
  `tool/browser_test/views_reason.mjs` checks each reason in a browser.
- A web bootstrap that paints at once: `tool/web/caney_splash.css`, `caney_splash.js` and the example `tool/web/index.html` give a loading
  splash (the app's mark in a slot, light and dark colours as custom properties, reduced motion, a live region, no inline script or
  style) that steps through the loader's stages and goes at `flutter-first-frame`.
- `tool/web/flutter_bootstrap.js` takes CanvasKit from the build's `canvaskit/` and the fallback fonts from `assets/fonts/fallback/`, under
  the page's `<base href>`; Google's CDNs are opt-in with `caneyStart({ engineFiles: "cdn" })`; another value of `engineFiles` is an error naming it.
- `servedBase()` in `package:caney/web.dart`: the document's base address as a folder, null off the web.
- `tool/web/content_security_policy.txt`, the policy a page built with caney needs, and `tool/browser_test/first_paint.mjs`, which paints the
  test app under a path prefix with it and every outside request blocked.
- `SignInNotice` and `SignInNoticeAction`: a notice above the sign-in button can offer an action (a text button the app handles), on `SignInScreen.notice` and on `SignInRefused.action`; `SignInScreen.notice` is now a `SignInNotice?`.
- `SignInScreen`, one sign-in screen for the web and the desktop, over data and callbacks: the methods offered in order (password,
  one-time code, recovery code, passkey, certificate) as centred tabs or, on a narrow screen or past four, a picker; one callback per
  method answering `SignedIn`, `SignInRefused`, `SignInWait` or `SignInNextStep`; the account named and the methods replaced on a next
  step; autofill hints in one `AutofillGroup` and `TextInput.finishAutofillContext` on success; brand, strings, light and dark.
- `SignInBackground`, a background design as data (picture from an asset or an address, fit, alignment, tint, scrim, gradient, panel
  opacity) drawn under a panel whose opacity `panelOpacityFor` raises until text keeps 4.5:1 contrast over any picture; the picture
  fades in unless the person asked for reduced motion.
- `SignInBackground.svgAsset` and `SignInBackground.svgString`: a vector background that scales to any window, drawn in sentinel colours
  (`#a00001`, ...) that `colours` replaces with the theme's `ColorScheme` colours, so one drawing serves light and dark. It is
  recoloured once per theme change, takes the same panel, scrim, tint, gradient and reduced-motion rules as a picture, and falls
  back to the gradient when it cannot be read. `recolourSvg` is the replacement on its own.
- `PasskeyAuthenticator`: passkeys through `navigator.credentials.get` on the web (`package:web`), through webauthn.dll on Windows (`dart:ffi`, on its own isolate) and through AuthenticationServices on macOS (a plugin under `macos/`); not available on Linux. `PasskeyRequest.origin` names the origin Windows signs in `clientDataJSON`.
- Sign-in slots: `SignInBrand.wordmark` (a widget drawn in place of the visible name, which stays its accessible label) and
  `SignInStrings.heading` (the panel's heading, a semantics header); `SignInScreen.accountHints` for the account field's autofill
  hints; a show-password button on the password field (`showPassword`, `hidePassword`); `SignInScreen.notice`, a message shown above
  the button at the start; `SignInCallbacks.startAgain`, a "start again" action on a next step (`SignInStrings.startAgain`); and
  `SignInBackground.label`, a picture credit at the lower start corner on a 4.5:1 panel, left out when the window leaves no room
  (`signInLabelMaxWidth`, `signInLabelMaxHeight`).
- The submit button is off while a field the current method needs is empty and follows typing and autofill. A refusal, a wait, a failure
  and "Signed in." are one notice above the button, in a live region.
- Depends on `material_ui` and `flutter_svg`.
- `AppWindows.open(WindowRequest)` returns an `AppWindowHandle`, or null when the content must be shown inline (`lastRefusal`:
  `inline`, `unavailable` or `blocked`). `WindowPlacement` is `auto`, `window`, `tab` or `inline`.
- `WindowsHost.wrap` draws the app's windows beside an app on the stock runner; `WindowsHost.run` starts an app, with a main window
  the app makes (`MainWindow`) or the engine's one view, and in a browser started in multi-view mode draws the page's own view with
  `runWidget`.
- Native windows on Windows, Linux and macOS over Flutter's multi-window API. A window is unregistered before it is destroyed and
  its controller is disposed in the frame after its widget left the tree.
- Browser windows that are views of the running app: `WebWindowingOwner`, installed as `WidgetsBinding.windowingOwner`, opens a
  `window.open` pop-up (or a tab) inside the click and adds a view to it with `app.addView`; `removeView` runs when the pop-up
  closes, and the opener's `pagehide` closes every pop-up. A blocked pop-up opens nothing.
- Page-side shims that give a pop-up's view what the engine reads from the opener's window and document: keys re-dispatched on the
  opener, `selectionchange` forwarded, widened `instanceof` for the checked constructors, the opener's `activeElement` following
  the window focused last, and frames and visibility from a visible pop-up while the opener is hidden.
- `tool/web/flutter_bootstrap.js` starts the engine in multi-view mode; `tool/browser_test` drives a real browser through typing,
  composition, Enter, arrows, Tab, a shortcut, a paste, focus switching, frames with the opener minimised, three ways a window
  ends, and a blocked pop-up; it passes in Chromium 156 on Linux and in Chrome 159 and Edge 159 on Windows.
- `docs/upstream` holds the engine change and its pull request text.

### Changed

- `checkLook` names `text`, `muted` and `accent` of a dark side that do not read at 4.5:1 on a `PictureFrame`'s bar over a white or a
  black picture. An `AppBrand`'s accent is moved on the dark side until it reads there, by a little where it only just read before.
- `TableFilterBar.foldBelow` is gone. The bar measures whether it fits: leave out a width set for that. `foldBelow: double.infinity`
  is `folded: true`, and `foldBelow: 0` is `folded: false`.
- `SignInStep.next` takes a null account, and then asks for it. On `SignInScreen`, a `SignInNextStep` with no account after a method
  that asked none (a certificate, a passkey) now asks for it at the password: give `account: ''` where the server knows it.
- `IntensityGrid` takes an infinite value for a missing one: it is not coloured, and `valueAxis.format` is not asked to write it.
- caney names cabuya 958a0b4f, whose Dart is the same as before: an app that names cabuya itself has to name the same commit. `caney_access` names coqui-access 0b5a8d1f.
- A `ShellDialog` with no `dismissible` is popped as any dialog is: its route no longer refuses every pop to ask nobody, and a `PopScope(canPop: false)` in it now holds it against Back. Escape and a press on the
  ground still close it: a form with something to lose gives `dismissible`.
- `ListDetail`'s open page and `ShellFrame` take Back as a `BackHandler` does: under a `ScreenAddress` the browser's Back goes to the entry under, where the open page or the section's step has an address, and a
  `PopScope` in their content goes before them. An open drawer or a bottom sheet of the route closes before a `ListDetail`'s page.
- An app that goes back itself with a `PopScope(canPop: false)` (to a list, a step before) takes a `BackHandler` instead: a `PopScope` is for what must not be left, and under a `ScreenAddress` it has the
  browser's Back refused and asked.
- **A passkey on Windows is asked for the site of the app's own server only.** The app must give `PasskeyRequest.origin` there, the address of its server (an `ArgumentError` without; it was `https://<rpId>`), and an
  `rpId` that is not its host or a parent domain of it is refused with the new `PasskeySiteRefused` (`SignInStrings.passkeySite`), as a browser refuses it. `PasskeyRequest.fromJson` takes `origin`.
- A class of an app's that implements `AppWindowHandle` needs `setPlace`, and one that implements `ViewWindowBackend` needs `setPlace`
  too.
- Flutter 3.52.0-1.0.pre-438 or later is needed. `tool/flutter.lock` names a commit of Boriken-Dev/flutter over it, with patches of the web engine that its `flutter` command fetches by
  itself: password managers fill a sign-in's fields, a field goes on hearing the keyboard as its panel moves to another window or a button in it is pressed, and lists keep their place for a
  screen reader. On Wayland an app no longer stops for good as a window opens or is resized (flutter/flutter#196945).
- Closing a main window made in Dart that ends the app now asks every `AppLifecycleListener.onExitRequested` too, after the `CloseGuard`s, as Cmd+Q does: one that refuses keeps the app. An app with a guard and a listener for the
  same question asks it twice: keep one of them.
- `AppWindows` has a `main`: a class of the app's own that implements it needs the member (one that extends `AppWindowList` has it).
- `PageAddress` has `go(steps, key:)`, `keys` and `length`: a class of the app's own that implements it, as a test's, needs all three.
- `MainWindowHandle` has `title` and `setTitle`: a class of the app's own that implements it, as a test's, needs both.
- `openLink` and `openLinkWhen` answer `false` for an address with a user name before its host (`https://bank.example@elsewhere.test`), which most people read as another place: show the address then.
- caney names cabuya 8ae5fbe8: an app that names cabuya itself has to name the same commit. A stream of an `InstanceLink` the other end has closed makes room for its next one before this end closes it.
- For a pointer (`LookTokens.density`) `SidePane`, `SideRow`, the command palette and `ItemTable` are lower and their text is a step smaller: a pane's title is on a line as
  high as a panel's bar, a command is one line, a row of a table is 32 high. `ItemTable.minRowHeight` and `SidePane.titlePadding` are null for that, and a value given is kept.
- For a pointer an entry of the rail is 35 high, a `SegmentedChoice(compact: true)` 28, and the title of a `ShellDialog` in `titleMedium`; for a finger they are as they were.
  `ShellLook.rowHeight` is a `double?`, null for that; a height an app gives is kept.
- The checkbox of an `ItemTable`'s card is beside its title with enlarged text too.
- In the narrow rail a count no longer hides the icon under it when the person enlarges text: the entry is higher.
- `ItemTable`: moving with the keyboard builds the row left and the row reached, where it built every row in view.
- `ItemTable`: a scroll bar pulled far, or any jump, builds the rows it lands on, where it built every row on the way. Rows that come or go above those in view leave them where they are.
- `CommandLine` wraps between its words, so a flag is no longer in two at one of its hyphens while it has room on a line of its own. It is drawn as one text a word: a test that looks for
  the whole command finds it by `find.bySemanticsLabel`.
- On a window so narrow that a panel has it whole, a `ShellFrame` no longer shows at start a panel remembered as open, nor keeps one that was beside the main view as the window narrows unless the person is in it:
  `ShellLayout.panelOpen` is false there, `togglePanel` opens it, and it is beside the main view again where there is room.
- `ShellDialog` draws a line at the edge where its body goes on, and the label of a field at the top of the body is no longer cut.
- The action of a notice is on the line of its text, and the actions of an `ItemTable`'s card at the end of its first line, where there is room; under it where there is not.
- `ItemTable`: the ground of a selected row and the lines between rows reach the edges, as the header's does.
- A `ToolButton` that is `selected` has a ground.
- `AGENTS.md` is an index: each part has its own file beside its code, and what was measured is beside the scripts that measured it.
- `AppWindows.attended` in a browser is true while any tab of the app is looked at, not this page's windows alone.
- A panel's bar has three buttons: one menu with the window and the placements, fill, and close. It is 35 high with buttons of 28 for a pointer, by `LookTokens.density`, 44 and 40 for
  a finger. `LayoutButton.window` and `place` are there for an app that names them; a test that looks for them opens the menu (`ShellWords.panelMenu`) first.
- The divider of a `SplitPane` takes 1 logical pixel of the room and not 9; it is taken hold of over both panes.
- `ShellWordsScope` and `ShellNoticesScope` reach dialogs, sheets and menus of the app's navigator, and so does `ShellFrame.of`.
- Dragging a `ShellFrame`'s divider no longer builds its sections, panels and bars again at each step, and a widget that reads `ShellFrame.of` is
  built again only when what the frame answers has changed. One that draws with `ShellLayout.sideWidth` or `panelSize` listens to the layout.
- A window lower than 480 has the narrow rail where its width would give the labelled one (`ShellBreakpoints(short: 0)`: as before).
- The rail brings the selected section into view when its own height changes too, as when a phone is turned.
- `tool/web/caney_bootstrap.js` holds the shared web start (`caneyStart(options)`), leaving `tool/web/flutter_bootstrap.js` as the
  app's template. An app that copied the old `flutter_bootstrap.js` now:
  run `dart run caney:web` (`--check` to verify) to copy `caney_bootstrap.js`, `caney_splash.css` and `caney_splash.js` into `web/`,
  load `caney_bootstrap.js` before `flutter_bootstrap.js` in `index.html` and drop `window.caneyViewEngines`,
  and replace `flutter_bootstrap.js` with `{{flutter_js}}`, `{{flutter_build_config}}` and `caneyStart({ viewsReason, config, engines })`.
- The bootstrap no longer starts views in any browser that has `navigator.userAgentData`: it starts them in an engine on its list.

### Removed

- The command `tool/web/fallback_fonts.dart` is gone. Use `dart run caney:fonts --from <folder> --to build/web --yes`, which
  ends with 1 when the folder lacks a file (there is no `--strict`).
- `window.caneyViewEngines`: pass `engines` to `caneyStart` instead.
- The second-copy window fallback: `WebWindowMode`, the `webMode` argument on `WindowsHost.run` and `WindowsHost.wrap`,
  `WindowRequest.location`, `AppWindowHandle.link`, `AppWindows.drawsWidgets`, `WebWindowFallback.asked`, `WindowLaunch`,
  `WindowLink`, `StringWindowLink`, `MemoryWindowLink`, `newWindowLinkId`, `WindowBackend`, `BackendWindows`, `BackendWindow`,
  `CopyWindows`, `BroadcastWindowLink`, `WindowCopy`, `fallback.dart`, `web_copies.dart`, and the `?caney_windows=copies` and
  `caney_window` address parameters (addresses carrying them are treated as ordinary addresses). Pass nothing in place of `webMode`;
  when a browser cannot open views, `AppWindows.open` returns null (`lastRefusal`: `unavailable`) and the app shows the content
  inline.

### Fixed

- Tab could go round for ever between a `SegmentedChoice`, or the looks of `AppearanceSettings`, and a control beside it, where a
  control as high as the page stood next to them. The choice is now one piece for Tab.
- With a remote, Down from an app bar's Back over a column in the middle of the page passed by its first text field. It
  now comes to the top of the page.
- What is selected stays on its words as the text around it grows or scrolls, in a list that follows its end too; it could
  slide to other words.
- A `ShellFrame.dock` that draws nothing takes no room. Where nothing else lay under it, it left a strip of the screen's edge.
- `caney_player`: in a browser, a live DASH item in pieces that has only just begun (its manifest keeping a window of which
  little is there) no longer begins with a few tenths of a second in hand and stands at the first late piece. It waits until it
  is a piece, the lateness seen and 0.2 s behind now, never past its delay; `LiveEdge.behind` is the most a start waits for.
- Selecting all of a `MarkdownView` or a `SelectableTextArea` on Android ended a debug build's frame with "visitChildElements() called during build".
- `caney create` uses the Flutter whose Dart runs it before the one `FLUTTER_ROOT` names, which may be an older one.
- `caney create`: a new app's settings log the kind of an error met reading or keeping them, not its text, which can
  quote what a person typed.
- `QuickWindow` hands the keyboard back and hides before notifying `isOpen` listeners, so Escape does not wait behind listener work on Windows.
- An `isOpen` listener that calls `QuickWindow.open` as it closes gets a window with its contents, not an empty one.
- A dialog opened with `showShellDialog` keeps the focus when a page below takes it (a control with `autofocus` built late, a page put there, a `requestFocus`), and that one has it once the dialog closes.
- Closing or placing a panel, on a `ShellFrame` or its `ShellLayout`, cancels its window request still waiting for the current frame to end. A change of section cancels it for a section's own panel.
- The sign-in button that shows or hides a secret is announced once per focus. A test finds it by `find.bySemanticsLabel`, no longer by `find.byTooltip`.
- An app's widget test opens its windows on macOS too: under `flutter test` a `WindowsHost.wrap` there opened none, a `QuickWindow` among them.
- A widget's words among a paragraph's words are copied with no space added beside those that are there.
- What a `showShellDialog` or a `PictureList` holds no longer finds the screen's edges in its `MediaQuery` that the dialog or the list keeps clear of: a `SwitchListTile` or a `ListView` stood in by
  them once more, on a television or a phone with a cut-out. A list with `fillsNarrow` keeps clear of both sides when it has the whole width.
- A `WindowsHost` mounted again with windows open (a new key) no longer marks a widget for building while the tree is locked.
- On Windows a native window draws a frame while it is made and at every change of its size: a window was not in `AppWindows.windows` until it was, so an app that asked there opened a second and lost the first, and `AppWindows.open`, `ShellFrame.openWindow` or `QuickWindow.open` called while a frame was drawn broke that frame ("Null check operator used on a null value"). The window is now listed first; one asked for during a frame, or in an app's first build, is made after it, and `setSize`, `activate`, full screen and `QuickWindow.setSize` asked for in a frame are done after it. A `ShellFrame` that goes while its panel's window is made closes that window. `TestWindowOpening` (`package:caney/testing.dart`) makes a test's windows draw those frames.
- `SignInFlow`: a call that throws says that the server was not reached (the reason `unreachable`) and no longer that the sign-in failed; and where a
  certificate is the only way and none was presented, the offer is asked again.
- `WindowPlaces` on a Linux display of scale 2 opens a kept window up to the size of the screen; it held it to half of that.
- The icon of a `SegmentedChoice`'s option reads while that has the focus of a remote: it kept the accent on the focus colour.
- `package:caney/windows.dart` exports `WindowFullscreen`, as its page says; only `caney.dart` did.
- With `Steering.arrows` a held OK that the app's own keys answered by opening a dialog pressed its button too.
- `pageRouteInformationProvider()` in a browser page of one view starts with the router's state of the history entry, so a reload keeps it, as in a page of views.
- `ShellRoutes` or `pageRouteInformationProvider()` made before `WidgetsFlutterBinding.ensureInitialized()` throws a `StateError` that says to call it, where it ended with "Null check operator used on a null value".
- Sign in: a password that was revealed is hidden again once the screen clears it (a refusal, another method, another step, starting again), so the next one is not typed in the clear.
- `ShellReach.steering` changed from `pointer` to `arrows` while an `ItemTable` or a lazy list is shown in a `ShellFrame` no longer
  throws "Null check operator used on a null value".
- In a release build a `ShortcutTable` bound only one of its shortcuts, `takenBy` answered another shortcut for keys that were free, and `AnywhereKeys.follow` did not see that keys had changed: chords were told
  apart by a text that Flutter writes in debug builds alone.
- A `NoticeView` stayed held, so that its notice never timed out, after the notice whose button had the keyboard was dismissed.
- On Windows, `AppWindows.attended` follows the foreground process even when Flutter reports `resumed` after a refused raise. `NotifyWhenAway` can show while another program has the keyboard and withdraws the notice when the app gets it back.
- `QuickWindow` retries a field's autofocus after layout when a view-focus event leaves the route scope holding focus. A kept window can restore its last focus, and a focus choice made by the contents takes precedence.
- In a browser with semantics on (a screen reader), a press on the sign-in screen's show-password button could throw in Flutter's web engine ("Null check operator used on a null value") and leave the
  password field taking no typing until it was pressed again. A press or a screen reader's click on a button in a `SecretField`'s decoration now leaves the typing in the field.
- With `Steering.arrows` an arrow no longer leaves the focus out of sight: Left from a dialog's buttons came to a row below what is seen of its body. What a scroll view has clipped away is not level
  with a focus outside it, is come to only where nothing seen lies that way, and what a move comes to is brought into view.
- With `Steering.arrows` Down from the last settings row in view of a long list went to what lies below the list, past the rows after it.
- In a `ShellDialog` with a long body Tab went to the actions between the fields that were scrolled out of sight, and Enter there answered the dialog.
- `ShellFrame` builds nothing while a window has no size yet (Linux draws its first frame at 1x1): no overflow is reported in a debug build, and no section is built in a phone's form first.
- On Linux an app that ended in good order (`quitApp`, its main window closed) was at times ended by a signal at the very last, on Wayland, and a crash
  reporter could tell of it. The process now ends before C takes the libraries down; an `atexit` handler of a library does not run.
- A notice was drawn under what the app draws over a `ShellFrame` (`over`: a picture in full screen, say), and could not be seen or pressed there.
- On Windows, macOS and Linux `saveFile` wrote straight into the file the person chose: a full disk, a share that went away or an app that ended meanwhile left it cut or empty. The new contents are
  now first written in whole to a file beside it, which takes its place; the file keeps its rights and attributes (Windows: its streams and creation time too; Linux and macOS: its owner, group, mode,
  extended attributes and access list), and a link stays a link. A file that has to stay itself (one with hard links, one that cannot be replaced, on Linux and macOS another user's) is written in place
  after that, and when that write fails the new contents stay beside it, named in the exception. On Windows a replaced file of another account's becomes the saver's, with the same access list. With `folder`, the name is given once all of the file is there. An app that ends waits up to a second for a save that
  runs. A hidden or system file, which Windows refused to have written, is now saved over. A save needs room for the old file and the new one. What is promised and what is not:
  `lib/src/files/AGENTS.md`.
- `TerminalLook.light`: a program's default text on a coloured block was hard to read, on blue 1.6 to 1. Every colour but the two blacks now reads as text and under the default text, which is
  black now.
- With `Steering.arrows` nothing showed where the focus was in an open `ToolMenu` or `MenuArea`, in the rail as it opened to its labels, and on Flutter's own widgets when Android gave the key no
  device. An entry has the ring, a ring notices a focus that was there before it, and Flutter's widgets always mark theirs.
- OK, Enter and the space bar pressed the button that had the focus after the app showed something else over it or left its section. They now press nothing that is hidden: the keys begin in what is seen, and where there is nothing, the next one is for the app's own shortcuts.
- With a menu open (`ToolMenu`, `MenuArea`, a tab's or a row's, `SegmentedChoice`'s list) the system's Back left the app or did what it does with none open; it now closes the menu. In an app started by `WindowsHost.run` none of the app's `PopScope`s is told of that Back. The app's own `Navigator.maybePop()` closes an open menu first as well; `pop()` always leaves.
- A `TestPersonHere` made in a test's `setUp` told its events to nobody.
- On Windows the closing of a main window made in Dart ended an app that goes on after it (`MainWindow.onClosed`) where that window was the only one of the process, which differs from computer to computer.
- On Windows `pickFiles` and `saveFile` ended an app whose runner makes no window, and gave every dialog to the main window. They are caney's own dialogs now, over the window that asks, which alone is held back while
  the app goes on; a window has one at a time, and a dialog is cancelled with its window, with the app and as the main window is hidden. An app that ends while a dialog answers
  nothing (a share that is gone) is terminated by caney, with `dart:io`'s `exitCode`, and does not stay running; a debug build is not. A save dialog suggests `_` for the
  characters Windows would take for something else (`%`, `< > " | ? *`).
- On Windows an app on the stock runner that ended by a call (`exitApplication`, or the closing of a main window made in Dart) crashed as it ended, with one window or more: no `onClosed` of an open window ran, and a secret of
  `copySecret` could stay on the clipboard. The secret is cleared at such an end of an app with no window of the runner's too, also where the main
  window has an `onClosed` of its own (not in a debug build).
- On Windows a click on a notice left the app's window behind the other programs' windows when Windows refused it the foreground: only its taskbar button flashed. The window is over them now, without the keyboard, unless the person
  has gone on to another window or the app has a topmost one. A click no longer touches another window of the app while the main one is closing.
- In a browser that asks the person before a paste, `clipboardFiles` never ended when the question was left alone, and `clipboardText` and `readClipboard` gave a person only 5 seconds to read it: each waits 30 seconds there.
- On Wayland `writeClipboard` and `readClipboard` were refused when they came just as the keyboard went from one window of the app to another, as from a timer: they wait half a second at most for it, and a write that waited gives way to what the app copied meanwhile.
- A `ShellFrame` that goes while a dialog or a panel's window it opened is still drawn (a person signs out) no longer throws "Looking up a deactivated widget's ancestor".
- In a window of a browser page, a key the app handled went on to the text field too: an Enter came twice.
- A menu opened with the right button on a tab, a row or a `MenuArea` stayed open when the person pressed another one.
- In a browser, on Windows, Linux and Android a `ShellDialog`'s title is the name of the dialog; a browser told it as a description and the dialog had no name.
- An `AppLink`'s menu can be opened by a phone's screen reader.
- The copy button of a `CommandLine` had its name on a group around it and none of its own.
- On Linux a window that a person closed stayed open until something else happened in the app.
- `ShellFrame.over` takes a `Positioned` itself; it threw, and a release build showed grey.
- `ShortcutSettings`, `ShortcutTable.keys` and `help` showed a person's own shortcut with `Mod` in it as `Mod`; a row with the button that takes it back was higher than the others.
- `SegmentedChoice`: the outline was faint around an option that is off. `SettingsRow`: a text given as `note` looked like the title.
- The narrow rail had a line above its first group; the checkbox of an `ItemTable`'s card and the palette's search icon were not at the height of the words beside them.
- In a browser, a first window that is a tab stayed blank, and the app stood still, where a frame was waiting as the tab hid the page: seen in Safari of a simulated iPad, where frames are
  slow. `tool/browser_test/ios_views.mjs` runs the page there; an iPhone or iPad still starts one view.
- On the web a right click on a tab opened the browser's own menu beside the app's. `tool/browser_test/tabs.mjs` runs the strip in Chrome, Edge and Firefox.
- `ShellFrame.of` threw in the phone's More and in a panel's window, and `ShellNotices.of` in a shell dialog; the command palette had English words under an app's own `ShellWordsScope`.
- A dialog's sheet pulled down stayed low when the app asked first and the person kept it.
- `ShellLayout` could write a nearly empty text over the one remembered, when its read failed or it was disposed while reading.
- A divider dragged past its limit came loose from the pointer.
- `ItemTable`: after End the rows jumped as the window grew; with `onOpenAside` alone a press with Ctrl or Cmd did nothing.
- A size reset or cleared right after a divider was dragged goes back on the screen too: a side pane, a panel and a `ListDetail` stayed at the
  dragged size while `ShellLayout` said it was cleared.
- `pickFiles` with media types alone (`text/csv`) threw on Windows, and beside a wildcard they hid the files asked for.
- `ItemTable`: Tab stopped at the checkbox and at each control of every row. It stops at the rows and at the controls of the row the keyboard is at. Tab into
  rows that were scrolled is at one in view.
- `SplitPane` without a `defaultSize` went back to the last size on Home, not the first, where the app gives back the sizes it is told.
- `AppWindows.attended` is false on Windows while the session is locked, and true again at the unlock; a window made in a locked session had the focus, so a notice that waits for no window to be looked at was never shown.
- A pop-up's name has a random part made once for the page, so another page cannot guess it; and the page-side shims let go of a window that closed, where they kept every one.
- `WindowFile.name` of a folder dropped with a trailing separator is the folder's name, not empty, and a backslash is part of a name on Linux and macOS.
- The page's address provider no longer throws on an address that is no URI, at the start or when typed, nor on a query that is not UTF-8; the route is `/` for the first.
- An `onClosed` that throws is reported and no longer stops `AppWindows.dispose` from closing the other windows; a closing window is out of `AppWindows.windows` while its `onClosed` runs.
- A `FileDropArea` whose `onFiles` throws reports the error and finishes the drop on every system; on Linux the drop was left unfinished and the error unreported.
- Back reaches a `PopScope` in the section a `ShellFrame` shows; it was asked only of routes pushed in the frame.
- A dialog or a menu asked for by a panel out in a window opens there: the window had no navigator, and `showDialog` threw.
- More, in the phone's bar, has the sum of the badges of the sections it opens. A section there said nothing of what waited in it.
- A panel whose window the browser refused stays where it was, and a notice says why, with a button that asks again. It was pinned beside
  the main view, silently and for good, at any width. New words: `ShellWords.windowRefused(why)` and `tryAgain`.
- A notice shown while a panel is a sheet or fills the screen, or while the drawer is open, is above it and can be pressed. It lay under.
- The bar between two panes has a mark at its middle, so it is seen to move on a touch screen too, and in a `SplitPane` a finger may take
  hold of it over 24 logical pixels where it had 9. The layout has not moved; a golden with a divider in it changes.
- On a desktop, a `FilePasteArea` heard no paste key when a field inside it handled the key itself (its own `onKeyEvent`): the areas now
  hear the paste keys before the focus tree, and the field gets the key only when the paste is its own.
- On macOS, an app that quit with a `FileDropArea` in a second window ended with a crash: AppKit closes the windows left after the engine has ended Dart, and the drop view told the area's window closing to Dart then. Nothing is told to Dart once the app terminates.
- On macOS, a paste of files with their names as text beside them, a name written precomposed (`Ñandú` with `Ñ` as one letter), went to the field as text: the paths macOS gives are decomposed and the names were compared as bytes. The text is now compared in the paths' form.
- On macOS, `WindowsHost.wrap` (the stock runner) offers no windows (`open` gives null, `lastRefusal` `unavailable`): the engine takes a second view only when the runner made none, so opening one threw inside the engine and the app hung. Windows there need the engine-only runner and `WindowsHost.run` with a `MainWindow`.
- A screen reader was told nothing of the keyboard's focus on a rail entry, a phone bar entry or a sign-in method tab: each hid its focus
  from the semantics tree, so in a browser with semantics on the page's focus stayed on the control before them. Each is one node that is
  focusable and focused as the keyboard's focus is, with its label read once. `tool/browser_test/shell_frame.mjs` checks the rail with
  semantics on in Chrome, Edge and Firefox.
- A paste key in a browser window that is a view of the app inserted the text twice when the app reads the clipboard for that key
  itself: the page cancelled the pop-up's key only when the copy re-dispatched on the opener was already cancelled, and the engine
  cancels it a microtask later, so the browser's native paste ran as well. The copy's cancellation is now forwarded to the pop-up's
  key whenever it comes, as the engine does for a key in the opener's own view: a key the framework handled is the framework's, and
  a key it did not handle (a text field's native paste) keeps the browser's behaviour. `tool/browser_test` has a field that pastes
  for itself, in a window and in the opener, and finds the page with a relative `CANEY_PAGE`.
- Sign in: a `SignInFlow` no longer asks for an offer and calls `onSignedIn` again when the time of a step runs out after the person is signed in.
  A refused or failed attempt puts the focus back in the field however long the server took. A step after a certificate, passkey or proxy does not
  name the account left typed in the password tab. A wait ends at its time, as a hidden page or a machine asleep finds it, and not after a count of
  ticks; its countdown is not read out each second (the reason once, then `SignInStrings.waitOver`). "Start again" ends a wait. The first step's `notice`
  no longer comes back on a later step. New strings reach a `SignInFlow`'s screen already shown. The method tabs have a tab bar above them.
- A passkey request's challenge and credential ids are made unpadded base64url, so the `clientDataJSON` Windows signs states the challenge as WebAuthn
  does; `PasskeyRequest.fromJson` refuses an empty one, or one with a `%`, `+` or `/`, which Dart would have decoded.
- Instance link: the 17th hand-over or call open at once, and any stream past the multiplexer's 16 of a protocol or 32 in all, waits for its turn in
  the order asked and no longer throws a `StateError`. A hand-over's timeout now runs from the call, so one over a channel that does not take
  messages, or one waiting for its turn, is withdrawn at its time. A follower that asks for snapshots without reading is sent one waiting at a time,
  not one for each ask. A reply over 16 MB in `CallStream.serve` is a `CallFailure(500)` for the caller and goes to `onError`, not an unhandled error.
- On Windows, a click on a toast that came as `show` was ending was dropped: the id was never given and the window not brought forward.
- On Linux, `withdraw` and `dispose` did nothing for notices shown before a D-Bus call timed out, until another call reconnected: they now
  connect again to close them.
- On macOS a main window hidden while it was minimised could come back while `MainWindowHandle.shown` stayed false: hidden again at once, shown and hidden, or shown or raised from the Dock and hidden at once. On a Mac
  that takes long to bring it back it is now taken off the screen after 3 seconds, unseen, and put away when macOS says that it is back.
- On macOS, with `minimizeHides`, a window that the app hid while it was minimised and minimised again before it was back could hide at that minimise, or not hide at the person's next one.
- On macOS a tray icon's menu could open a second time after two clicks that came before it, stay on the icon after an answer that came while it was open, or open for an icon that was taken away. An icon that is taken away closes its menu.
- On macOS `QuickWindow.close` answered before the program before had the keyboard: a quick window opened right after it gave the keyboard back to nothing.
- A brief row's or brief card's unfold arrow takes a finger's press in 48 by 48, drawn as before and nothing else moved. Beside a card's `menu` it stays at 40.
- `plainMarkdown` keeps the indent of a code block's first line, so a message copied whole has it too.
- Markdown: a link whose text holds a footnote mark, `[x[^a]](address)`, was drawn as its brackets and address in text. It is a link, with the mark in it.
