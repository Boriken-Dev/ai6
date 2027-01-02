# Clients

What the two programs a person works with read: the `ai6ctl` command and Outer Office. Both
take it from [the bootstrap file](configuration.md#the-bootstrap-file).

## `ai6ctl`

`ai6ctl` has no file of its own. `--timeout SECONDS` (default 5, fractions allowed, `0` for no
limit) bounds each HTTP request and the control commands take `--poll-interval SECONDS` (default
0.5). Its Universal Exports origin is `--server`, else `UNEX_URL`,
else `[unex] url` of the `ai6.cfg` [found as every program finds it](configuration.md#where-it-is-found) (`--config` included), else
`http://127.0.0.1:7082`. Besides the system's roots it trusts the authorities of `--ca-file`, else
`UNEX_CA_FILE`, else `[unex] ca_file` of that `ai6.cfg`; one that cannot be read or holds no
certificate is refused before any request, naming the path. Its user token comes from
`UNEX_ACCESS_TOKEN`, else with `--negotiate` (or `UNEX_AUTH=negotiate`) from [the computer's Kerberos
ticket](access.md#signing-in-with-the-computers-account), asked for the service `[unex] spn` names; it
never reads `[unex] station_token`.

`--client-cert`, else `UNEX_CLIENT_CERT`, else `[unex] client_cert` selects the operator CLI's
keystore certificate for HTTPS and WebSocket attachments. The default `auto` sends a sole
usable match to the server's requested CA list and fails naming every match when several
qualify. `none` sends no certificate. A certificate's hex SHA-1 or SHA-256 thumbprint, or
a case-insensitive substring of its subject, selects one explicitly. The configured trust
anchors apply in every mode, and so does the proxy of the environment (`HTTPS_PROXY`,
`ALL_PROXY`, `NO_PROXY`): through an `http://` proxy's tunnel the TLS session, certificate
included, is end to end with Universal Exports.

## Formats of the user API

The routes for access and accounts, pools, loadouts, Agents' clearances and holds, held briefs, a Mission's issues, a
Report's clearance and the documents answer in the format `Accept` asks for and read a body in the one `Content-Type` names:

| Format | Media type |
| --- | --- |
| JSON, the default | `application/json` |
| Guatiao's wire format, AI6's own clients' | `application/vnd.ai6.guatiao` |
| YAML | `application/yaml` |
| TOML | `application/toml` |
| Markdown, documents only | `text/markdown` |

Quality values are honoured and the answer says `Vary: Accept`. JSON is also the answer where `Accept` names nothing the
route can give, and where the format cannot say the value: TOML has no list at the top and no null. A body of another
type is refused with 415. The other routes speak JSON.

## Outer Office: `[unex]` and `[oo]`

Outer Office on the desktop reads the same `ai6.cfg`, found the same way, and takes `[unex] url`,
`[unex] ca_file`, [`[unex] negotiate` and `spn`](access.md#signing-in-with-the-computers-account)
and `[oo]`; another section is another program's, so it is left alone. A missing
or unreadable file is logged, by path and never quoting it, and the defaults apply. Saving an
address in the app edits only the `url` line of `[unex]` and keeps everything else, comments
included; a file spelled so that this cannot be done safely is refused and edited by hand.

On the web a page can fetch only what is served, so what sits beside `index.html` is a public
`ai6.cfg`, never a host's own, which names files and addresses that are not the public's business.
`ai6 config public` writes it from a host's file:

```console
ai6 config public --config /etc/ai6/ai6.cfg --output /opt/ai6/web/ai6.cfg
```

It keeps an allow list, so a new key is private until someone says otherwise: the gateway's address,
`[unex] negotiate`,
and of `[oo]` its tables' numbers and booleans, `[oo.assets] cdn`,
and the declared choices for `[oo.appearance] look`, `mode` and `table_density` and `[oo.chat] layout`. The address is written as the page's `[unex] url`: the host's `[unex]
public_origin`, where browsers reach the gateway, else its `[unex] url`, since a host's own
`url` is often a loopback address no browser can use. Any other text under `[oo]` is left out and
named on standard error. `[oo.agents] origins`, the origins a web page may
dial an agent at ([Moneypenny](assistant.md#agents-added-by-hand)), is the one list carried, as long as no origin holds a
credential, a query or a fragment; `[oo.agents] unverified` and `ai6ctl_from_path`, booleans, are carried too. An address holding a credential, a query or a fragment is refused, naming
its key. Without `--output` it prints to standard output; the
host's file itself is refused as an output. A web build never bundles a host's file: copy the
public one beside `index.html` after the build, and a missing one (`404`) means the defaults.

`ai6 config public --check FILE|URL` reads a public file as it is served, a path or an `http://` or
`https://` address (fetched with the system's trust and proxy, as every AI6 call is), and exits non-zero
with the reason when it is not one: an HTML page (a content type of `text/html` or
`application/xhtml+xml`, or text that starts with `<`, which is the app page a web server falls back
to), text that does not read as TOML, a status other than a `2xx`, or any key the allow list above would not
write. It names each key outside the list, such as `oo.chat.token`, and never a value, nor the
text it could not read. Run it against the deployed address after each deploy.

A web server that falls back to the app's `index.html` for a path it has no file for answers
`ai6.cfg` with that page, status `200`, when the public file was not copied. Outer Office takes an
answer whose content type is `text/html` or `application/xhtml+xml`, or whose text starts with `<`, for
that page and not for configuration: it logs "the server returned the app page, not the public
config: check the web server's fallback" and keeps the defaults, so the app opens as it does
without the file. Its page script, which reads `[oo.assets] cdn` before the app starts, does the same
and keeps `none`, so the engine and fonts still load from the page's own origin. Any other status
than `200` and `404`, or a file that does not parse, is also logged and leaves the defaults. Fix the
server to serve the file, or to answer `404` for it.

```toml
[unex]
url = "https://ai6.example"           # desktop; on the web the page's own origin is the API
ca_file = "enterprise-ca.pem"         # desktop: trusted as well as the system's roots, beside this file when relative
negotiate = "auto"                    # sign in with the computer's ticket: auto, after_success or off
# spn = "HTTP/ai6.example"            # desktop on Windows: the service a ticket is asked for

[oo.appearance]
look = "office"                       # office, dossier, black-ops, red-file or contrast; each has a light and a dark side
mode = "system"                       # system, light or dark: which side is drawn

[oo.chat]                             # Moneypenny's chat; logical pixels, every key optional
min_width = 320                       # the docked chat's narrowest drag
max_width = 720                       # and widest
width = 400                           # its width until the person drags it
width_step = 16                       # an arrow key on the drag handle moves it this far
min_page_width = 360                  # the page keeps at least this much beside it
text_width = 960                      # expanded: her text keeps to a column this wide
window_width = 520                    # desktop: her own window's size when popped out
window_height = 760
transition_ms = 200                   # how long the chat takes to move; 0 for none
connect_timeout = 10                  # seconds her socket may take to say it is ready before it counts as failed
retry_delay = 1                       # seconds before her socket's first reconnect; each next one doubles
retry_max_delay = 16                  # seconds, the longest wait between reconnects

[oo.routes]
text_bytes = 128                      # the longest text filter a page link may carry, in bytes

[oo.art]
max_width = 3840                      # the widest hero picture fetched, in pixels; a site on slow links sets 1920

[oo.refresh]                          # seconds between a page's asks; 0 turns that refresh off
runs = 3                          # what the page shown displays from the board of Runs, Stations and Missions
overview = 10                         # the overview's recent activity
timeline = 10                         # an Operation's timeline
pools = 15                            # the account pools
slow = 15                             # what the bell and search need and the page does not show: Runs, Stations, held briefs, green ink requests, Mission proposals; 0 reads them with every refresh
profile = 60                          # who the person is and what they may do; 0 reads it only at sign-in and when the operator menu opens
hidden = 60                           # everything, while the tab or window cannot be seen; 0 reads nothing until it can
silent_intervals = 3                  # a Station silent for this many `runs` intervals shows as silent
renew_before = 600                    # how long before the access token ends the app renews it, and before the sign-in ends says so; 0 does neither
renew_retry = 30                      # how soon a failed renewal is tried again when `runs` is 0; else at `runs`

[oo.controls]                         # following a Mission control until the Station reports
wait = 10                             # seconds; 0 returns once the control is queued
poll = 0.5                            # seconds between asks for its status
confirming = 30                       # seconds a proposal of Moneypenny's may stay applying before its outcome reads unknown

[oo.pages]
timeline = 50                         # items in one page of the timeline
audit = 100                           # records in the audit log
summary = 5                           # recent activity, and Operations and Stations, a summary lists
search = 24                           # results the top bar's search lists at once

[oo.terminal]                         # the live Run terminal
scrollback_lines = 10000
connect_timeout = 10                  # seconds the socket may take to open
retry_delay = 1                       # seconds before the first reconnect; each next one doubles
retry_max_delay = 16                  # seconds, the longest wait between reconnects

[oo.limits]                           # characters a text field takes (a green ink note: bytes); 0 takes the bound away
mission_title_chars = 512
mission_prompt_chars = 65536
reason_chars = 512                    # the reason for lowering an Agent's clearance
note_bytes = 1024                     # bytes of a green ink note, checked before it is sent

[oo.assets]
cdn = "none"                          # web only: none, fonts or all (read by the page's bootstrap)

[oo.notices]                          # a person's own choice; off until they turn it on
approvals = false                     # a step waits for the person's approval (green ink)
answers = false                       # Moneypenny has answered
```

The keys are declared on `OoSettings` in the `ai6` crate, and the app takes that schema with its
build; the values above are their defaults, which a test holds them to.

`[oo.appearance]`

<!-- schema:oo.appearance:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `look` | `office` | **Theme.** The look a person who has chosen none starts with; what a person chooses wins. |
| `mode` | `system` | **Mode.** Which side of the look is drawn for a person who has not chosen; what a person chooses wins. |
| `backdrop` | `true` | **Wallpaper.** Whether the wallpaper is painted where one may be. |
| `table_density` | `comfortable` | **Table density.** How much space rows in a table occupy. |
| `missions_as_table` | `false` | **Missions table.** Whether the Missions queue is shown as a table on a wide page. |
| `runs_as_table` | `false` | **Runs table.** Whether the Runs page is shown as a table instead of grouped by what needs a person. |
<!-- schema:oo.appearance:end -->

`[oo.chat]`

<!-- schema:oo.chat:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `layout` | `collapsed` | **Chat layout.** Where the chat is shown when the person signs in. |
| `follow_at_once` | `false` | **Open Moneypenny's links at once.** Whether pages Moneypenny offers open without a click. |
| `last_conversation` | none | **Last conversation.** The conversation the person last opened. |
| `read` | none | **Read up to.** How far the person has read what each charge said to them, each a charge's scope, a space and a Unix time in seconds; the app writes it. Default: none. |
| `min_width` | 320 | **Narrowest docked chat.** How narrow the docked chat may be dragged. |
| `max_width` | 720 | **Widest docked chat.** How wide the docked chat may be dragged. |
| `side` | `right` | **Side of the docked chat.** Which side of the window the docked chat sits on. |
| `width` | 400 | **Width of the docked chat.** The docked chat's width until the person drags it; what they drag to wins. |
| `width_step` | 16 | **An arrow key moves it.** How far an arrow key moves the drag handle. |
| `min_page_width` | 360 | **Page kept beside the chat.** The page keeps at least this much beside the docked chat. |
| `text_width` | 960 | **Widest column of her text.** The widest column her text keeps to when expanded. |
| `window_width` | 520 | **Width of her own window.** The width her own window opens at (desktop). |
| `window_height` | 760 | **Height of her own window.** The height her own window opens at (desktop). |
| `float_left` | see meaning | **Floating chat, from the left.** The floating chat's distance from the page's left edge, until the person moves it. Default: none, the lower right corner. |
| `float_top` | see meaning | **Floating chat, from the top.** The floating chat's distance from the page's top edge, until the person moves it. Default: none, the lower right corner. |
| `float_width` | 420 | **Width of the floating chat.** The floating chat's width until the person resizes it; it stays inside the window. |
| `float_height` | 560 | **Height of the floating chat.** The floating chat's height until the person resizes it; it stays inside the window. |
| `min_height` | 240 | **Shortest floating chat.** How short the floating chat may be made. |
| `transition_ms` | 200 | **The chat moves in.** Milliseconds the chat takes to move; none when the system asks for no animations. |
| `connect_timeout` | 10 | **Her socket says it is ready within.** Seconds her socket may take to say it is ready before it counts as failed. |
| `retry_delay` | 1 | **First reconnect after.** Seconds before her socket's first reconnect; each next one doubles, up to `retry_max_delay`. |
| `retry_max_delay` | 16 | **Longest wait between reconnects.** The longest wait between reconnects. |
<!-- schema:oo.chat:end -->

`[oo.routes]`

<!-- schema:oo.routes:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `text_bytes` | 128 | **Longest text filter in a link.** Bytes of the `text` filter of a page link; a web URL or one of Moneypenny's links with a longer one is refused like any other bad link. Keep it equal to the `unex` record's `route_text_bytes`, or her links that one accepts and this one does not show as a refused view. |
<!-- schema:oo.routes:end -->

`[oo.art]`

<!-- schema:oo.art:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `max_width` | 3,840 | **Widest hero picture.** Pixels of the widest hero picture ever fetched; a site on slow links sets 1920. |
<!-- schema:oo.art:end -->

`[oo.refresh]`: how often each page asks again; `0` turns that refresh off.

<!-- schema:oo.refresh:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `runs` | 3 | **The page shown.** What the page shown displays from the board of Runs, Stations and Missions. |
| `overview` | 10 | **The overview.** The overview's recent activity. |
| `timeline` | 10 | **A timeline.** An Operation's timeline. |
| `pools` | 15 | The account pools. |
| `slow` | 15 | **The bell and the search.** What the bell and the search need and the page shown does not display: Runs, Stations, held briefs, green ink requests and Mission proposals; `0` reads them with every refresh. |
| `profile` | 60 | **Who the person is.** Who the person is and what they may do; `0` reads it only at sign-in and when the operator menu opens. |
| `hidden` | 60 | **While nothing can be seen.** Everything, while the tab or window cannot be seen; `0` reads nothing until it can. |
| `silent_intervals` | 3 | **Intervals before a Station is silent.** A Station that has not checked in for this many `runs` intervals shows as silent. |
| `renew_before` | 600 | **Renew a sign-in before it ends.** How long before the access token ends the app renews it, and before the sign-in itself ends the person is told; `0` does neither, and the sign-in ends with the token. A shorter lifetime than this is renewed halfway through. |
| `renew_retry` | 30 | **Retry a failed renewal after.** How soon a failed renewal is tried again when `runs` is off; else it is tried again at `runs`. |
<!-- schema:oo.refresh:end -->

`[oo.controls]`: following a Mission control until the Station reports.

<!-- schema:oo.controls:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `wait` | 10 | **Follow a control for.** How long to follow a control for the Station's outcome; `0` returns once it is queued. |
| `poll` | 0.5 | **Ask for its status every.** How often to ask for its status meanwhile. |
| `confirming` | 30 | **A proposal may stay applying.** How long a proposal of Moneypenny's may stay applying before its card says the outcome is unknown. |
<!-- schema:oo.controls:end -->

`[oo.pages]`: how much a page asks for.

<!-- schema:oo.pages:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `timeline` | 50 | **Timeline items in a page.** Items in one page of an Operation's timeline. |
| `audit` | 100 | **Audit records shown.** Records in the audit log. |
| `summary` | 5 | **Items in a summary.** Items of recent activity, Operations and Stations a summary lists. |
| `search` | 24 | **Search results listed.** Results the top bar's search lists at once. |
<!-- schema:oo.pages:end -->

`[oo.terminal]`: the live Run terminal.

<!-- schema:oo.terminal:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `scrollback_lines` | 10,000 | **Lines kept.** Lines the terminal keeps. |
| `waiting_output_bytes` | 4,194,304 | **Output kept while it waits to be drawn, in bytes.** Bytes of output kept while the terminal has not drawn them yet; of more, the oldest is dropped and the terminal says that output is missing. |
| `font_size` | 13 | **Text size.** The size of the text, from 6 to 40. A person who changes it in a terminal keeps their own. |
| `connect_timeout` | 10 | **The socket opens within.** How long the socket may take to open. |
| `retry_delay` | 1 | **First reconnect after.** The wait before the first reconnect; each next one doubles, up to `retry_max_delay`. |
| `retry_max_delay` | 16 | **Longest wait between reconnects.** The longest wait between reconnects. |
<!-- schema:oo.terminal:end -->

`[oo.limits]`: how much a text field takes, in characters; `0` takes the bound away.

<!-- schema:oo.limits:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `mission_title_chars` | 512 | A new Mission's title. |
| `mission_prompt_chars` | 65,536 | A new Mission's instructions. |
| `reason_chars` | 512 | **The reason for lowering a clearance.** The reason for lowering an Agent's clearance. |
| `note_bytes` | 1,024 | **A green ink note, in bytes.** A green ink note, in bytes: the gateway's `[unex.text] green_ink_note_bytes`, so a note is checked before it is sent. |
<!-- schema:oo.limits:end -->

`[oo.agents]` says what the app may do to reach a person's own agents.

<!-- schema:oo.agents:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `origins` | none | **Origins a web page may reach agents at.** Origins the web page may dial an agent at, each `wss://host` or `ws://host` with an optional port; the reverse proxy's `connect-src` must name the same. A bare `wss:` allows any host, and the Your agents page says so. The desktop app reads nothing here. Default: none. |
| `unverified` | `false` | **Connect agents that cannot prove who they are.** Whether an agent whose `initialize` says `identity.verified` is false may be connected. Off, it is refused; on, it is connected, and the Your agents page says that such agents may be. Default: off. |
| `ai6ctl_from_path` | `false` | **Find ai6ctl on PATH.** Whether the desktop app may look for `ai6ctl` on `PATH` when `AI6CTL` names none and it is not beside the app. Off, it uses only those two places; on, any program of that name earlier on `PATH` runs with the app's agent keys, and the Your agents page says so. The web page reads nothing here. Default: off. |
<!-- schema:oo.agents:end -->

`[oo.secret_prompts]` says whom the app trusts for secret prompts.

<!-- schema:oo.secret_prompts:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `roots` | none | **Secret prompt trust roots.** Ed25519 public keys this deployment trusts to certify secret-prompt identities. |
<!-- schema:oo.secret_prompts:end -->

`[oo.assets]`: read by the web page's bootstrap, before the app runs.

<!-- schema:oo.assets:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `cdn` | none | **Fetched from outside.** What the web page may fetch from outside its own origin; the desktop app reads nothing here. |
<!-- schema:oo.assets:end -->

`[oo.notices]`: what Outer Office tells a person while no window of it is looked at. Each kind is off
until the person turns it on in their settings; the deployment may set a default, but a device is asked to
allow notices only in the click that saves a kind turned on, never at the app's start.

<!-- schema:oo.notices:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `approvals` | `false` | **A step waits for my approval.** Whether a notice says that a step of a Run waits for this person's approval (green ink). It names the kind and the count, never the request. Default: off. |
| `answers` | `false` | **Moneypenny has answered.** Whether a notice says that Moneypenny has answered. It names the kind, never the message. Default: off. |
<!-- schema:oo.notices:end -->

A notice names the kind and the count (`2 steps wait for your approval`, `Moneypenny has answered`) and
never a request's text, an Operation's name, a message or a secret, because a locked or shared screen draws it. It
is shown only while no window of the app is looked at, one of each kind, replaced as the count changes,
and withdrawn when the person is back, when the request is settled elsewhere, when the kind is turned off
and when they sign out. A click opens the list of requests waiting for approval, or Moneypenny's conversation,
in the window that is there. The choice is kept in the person's `[oo]` record like their other settings; each
device asks for its own permission, so a device that refuses, or cannot show notices (a Linux desktop with no notification service on its session bus, a page
that is not on `https` or `localhost`), says so beside the switch, with the switch left on (the choice is the person's, for
every device) and the words saying it is on for them and not on this device; the others are not affected.
Two tabs of one browser each show their own notice under one name, so the browser keeps one; a tab the person
looks at does not withdraw the notice of a tab they are not looking at, because a page cannot see another's
attention. The browser and the Windows app are two devices, each with at most one notice of a kind. A closed page
shows nothing. On Windows the app's notices are kept under one fixed application id, and Windows
holds the person's choice for it.

Every value of `[oo.refresh]` is a number of seconds, whole or fractional, `0` or more; `[oo.controls]`
`wait` likewise, and the other seconds are more than 0. The counts of `[oo.pages]`,
`silent_intervals` and `scrollback_lines` are whole numbers of 1 or more, and `[oo.limits]` takes whole numbers of 0 or
more. An unknown table or key of `[oo]`, or a value that is not what its key takes, refuses the file. These
are what Outer Office asks of Universal Exports and how it paces itself; what the gateway allows
is the `unex` record's ([Universal Exports limits](records.md#universal-exports-limits)), and Moneypenny's
view bounds come from the gateway's `[assistant.views]`.

The build define `OO_API` beats `[unex] url`, which beats the loopback default. After sign-in,
the person's record at `/v1/user/oo-preferences` supplies their choices over the deployment's
`[oo]` defaults, on desktop and web. Before sign-in, the app uses the last look and mode chosen on
that device (`oo.pre_sign_in_look` and `oo.pre_sign_in_mode`), or the deployment's, or Office as the
system is set. On the first successful sign-in after an upgrade, the app transfers
the old appearance, table and chat preferences, keeping any choice the gateway already holds.
In `[oo.chat]`, the sizes and durations have the bounds in their schema and `width` lies
between `min_width` and `max_width`. A dragged width is saved for the signed-in person.
The system's reduced motion setting turns transitions off whatever `transition_ms` says.
`[oo.routes] text_bytes` (1 or more, default 128) bounds the `text` filter of a page link: a web
URL or one of Moneypenny's links with a longer one is refused like any other bad link. Keep it
equal to the `unex` record's `route_text_bytes`, or her links that one accepts and this one
does not show as a refused view. The operator
menu on desktop writes `[unex] url` back in the format the file declares, keeping its `#!`
line, its comments and every other program's section. The address applies at the next start.
On the desktop the windows open where they were: the app keeps their size and place on this computer, and the Runs that
were open in windows open again after the sign-in. `window_width` and `window_height` hold for
Moneypenny's window until you change it.

Account → Preferences draws `[oo]` from the same generated schema on both desktop and web.
Saving writes the person's record at the gateway and applies appearance choices and the notices at
once. Sign in again to apply all settings. The deployment controls `[oo.assets]` before sign-in.
The gateway returns a settings version with its record, and a save can use that version to
detect another device's edit.

`look` and `mode` take the place of `theme`, which named both at once. A person's stored `theme` is
read as the two and written so when they next sign in. `ai6.cfg` is not rewritten: `ai6 config public` and the
app say what to write in place of the `theme` it still has, which is not in force.

| `theme` was | `look` | `mode` |
| --- | --- | --- |
| `night-ops` | `office` | `dark` |
| `light` | `office` | `light` |
| `classic` | `dossier` | `light` |
| `dusk` | `dossier` | `dark` |
| `black-ops` | `black-ops` | `dark` |
| `red-file` | `red-file` | `dark` |
| `system` | `office` | `system` |

While the system asks for high contrast, every look is drawn in the colours of `contrast`, without the wallpaper.

A gateway or an app of another version may have stored a key of `[oo]` this one does not know, or a
value it does not take. That key is left at its default and the others are in force; it is kept as
written and goes back into the record with whatever the person saves next, so moving between two
versions loses nothing. The gateway's log names each such key once, never its value. A key a person
or a tool adds is still refused by name.

### What Outer Office reads from the gateway

The app's own settings are `[oo]`, above. What it offers, orders and names is the gateway's, read
once a person has signed in and again whenever their sign-in is renewed:

| Route | What it answers |
| --- | --- |
| `GET /v1/user/schemas` | Every list of words as one JSON Schema object, a property for each list: the actions of an Operation and of a Station, the states of a Mission, the verdicts, outcomes and likelihoods of a Report, the clearances, the kinds of record and what each is called, the states in which a Mission can be retried, resumed, interrupted or judged, who files a Report and what can be asked of a Station's host. A list is an `enum`, with `x-enum-labels` where a person reads something other than the word |
| `GET /v1/user/schemas/{name}` | One list, such as `operation_actions`; `404` for a name it does not have |
| `GET /v1/user/view-catalog` | The [A2UI catalog](assistant.md#views-she-shows) Moneypenny's views are checked against |
| `GET /v1/user/roster/{kind}/schema` | The schema and form of a kind of record |

The first three need a sign-in and no action; the last one needs the right to read that kind of
record. The adapters shown on **Your agents** come with
`GET /v1/user/assistant/agent-links`, from `[assistant.own_agent] adapters`.

The app and the gateway may be of different versions. An app older than its gateway shows a word it
does not know as it came: a Mission's state, a record's kind, a component of a view or a kind of
chart (its name and what it was given). In a page link, a tab, a sort order or a state it does not
know leaves the page as it is without one. An app newer than its gateway uses the lists and the
catalog it was built with for whatever the gateway does not serve, as the app's demo mode does.
