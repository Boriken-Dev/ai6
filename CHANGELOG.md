# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/).

## [Unreleased]

### Added

- **The gateway answers in the format a caller asks for:** Guatiao's wire format, YAML or TOML as well as JSON, by `Accept` and
  `Content-Type`, on the routes for access, accounts, pools, loadouts, held briefs, Mission issues, clearances and documents.
- **A Station clones missing project checkouts by itself.** An Operation a Station's own host runs, with a `repository` and a `path` that does not exist there yet, is cloned to that path in the background as the Station's own user, one clone at a time, into a folder beside the target renamed into place when whole (never touching an existing path, and dropping the losing copy if two Stations share a folder). While it runs, placement says the Station is fetching the project while check-ins and other Missions continue; stopping the Station stops the clone and removes its unfinished folder. A failure retries with a growing wait and reports a `checkout-clone` health event with any credential masked. On by default; `[ops] clone_missing = false` on a `station` record or `clone_missing = false` on an Operation turns it off live.
- **Stations share a project's source with no public push.** `repository = "station:ID"` on an Operation clones from that
  Station's own checkout, commits not pushed anywhere included, and `workspace.settings.checkpoint_remote = "station:ID"` saves
  each Mission's work to a repository that Station keeps, over the link their nodes already have.
- **What a charge's turns take is counted,** a day at a time on the charge and on the account they ran on: `spent` in the charges
  list, `Took N tokens on DAY` in Outer Office. The Registry keeps the last `[registry.limits.charges] spent_days` days (31).
- **A Station is on or off.** `ai6ctl stations off STATION --reason "..."` turns one off until `ai6ctl stations on STATION`, or for
  a time with `--for 15m`; so does the switch on the Station's page in Outer Office; `ai6 registry station-off` and `station-on` do it on a host while the gateway is down. A Station that is
  off takes no new Mission and nobody is woken for its silence. One that is on and silent is down however long ago it was last heard
  from, and M is told. This replaces `stations stopping` and `resuming`, which could mark a Station for two hours at most, and the
  settings `stop_usual`, `stop_longest` and `[head_of_station] dark_window`.
- **A save says when it leaves an Agent no account it may use:** saving an Agent, a pool, a charge or an Operation names the Agent,
  the work it cannot start (Moneypenny's conversations, a charge, an Operation's Missions) and why each of its pools refuses it.
- **Sign in to Grok from Outer Office and `ai6ctl pools login`,** as to Claude Code and Codex: AI6 keeps the login, renews it and
  gives it to every Station that may hold it.
- **Sign in again to any account AI6 can sign in to,** from its menu and from its **Edit** dialog, which says why where it cannot be
  done. An account that used the login a machine already held becomes one whose login AI6 keeps.
- **An Agent waits for an answer in one call.** `read_cables` takes `wait_seconds` and answers as soon as a Cable not read before is there, else with an empty list when the time is up, and `reply_to` to hear only the answers to one Cable. The `cables` record's `max_wait` (300 seconds) caps a wait; AI6 raises Codex's, Antigravity CLI's and Claude Code's own tool limits for it.
- **An Agent's question to an Operation is answered.** A reply to a Cable sent to an Operation, Station, Theater, channel or everyone goes on the grants that carried the question, to the Run that asked or else that Agent's next Run in the same Operation, and to nothing else. Such a Cable no longer comes back to the Run that sent it, and one sent to an Operation reaches its charge also while other Agents work there. A refused `reply_to_cable` says when the Cable expired or was never delivered to the Run.
- **An Operation with no charge of its own is kept by the nearest charge above it.** That charge is woken for its Missions that end, held briefs, green ink requests, questions, Reports, Source items and stuck work, takes the Cables sent to it, and decides them with its own clearance under the Operation's own settings. A charge record added to the Operation takes the open work over. `ai6 config check` and Outer Office say which charge keeps it; M covers only an Operation with no charge at or above it.
- **An answer is one line of the Run ledger, not one for each piece it streamed in.** The Station joins a Run's pieces for up to `[ledger] join_wait` (2 seconds) or `join_bytes` (16 KiB); a tool call, a permission, the end of a turn or Run and a Station's stop write them first. People attached to the Run get each piece as before. Rows already stored stay as they are.

- **An account is added from the command line:** `ai6ctl pools login SERVICE` goes through the steps of Outer Office's **Add account**, for a person at a terminal or a program (`--json`). `ai6ctl pools rename`, `move` and `remove` change a pool and its accounts.
- **The Account Pools page is Accounts,** with the tabs Logins, Pools, Usage and Configuration. Each login and each pool has its own menu to add, edit, rename, move and remove it.
- **A login is turned off without being removed:** **Turn off** in its menu, or `off = true` on the account. It takes no new Run, Runs that use it go on, and its login is still renewed.
- **A pool or an account takes a new name, or moves to another pool,** with its sealed login, limit, standing, Runs and every record that names it, and no new sign-in. `POST /v1/user/pools/{pool}/rename` and `POST /v1/user/pools/{pool}/{account}/rename`, with `config.manage` on `config:pool`. Refused while a Run holds the login.
- **A pool with named Operations can also serve M and the Stations' own charges:** `outside_operations = true`.
- **Each account's usage is read on a timer,** every `[roster.usage] every` seconds (900; 0 never), with no model turn: a limit that is over frees the account, and a login the service refuses is renewed or marked as needing a person.
- **A charge reads what you write while it works.** A message to a charge whose turn is running joins that turn where the turn is your own or a wake and the harness takes it (Claude Code and Codex), and the chat shows it waiting and then **Read**. While another person's turn runs, and with Antigravity CLI or an `acp` agent, it is the next turn, as before. A charge is told to start a Mission for work of more than a few minutes.
- **A Run goes on on any account of its pool that has usage left, with its history.** At a limit the same Run resumes on another account, on a login too: the Station copies that session's transcript (Claude Code) or rollout (Codex), and nothing else, to the account it moves to. A charge and a conversation with Moneypenny do the same, before taking another route. A parked Mission goes on as soon as any account of its pools has room, and `ai6ctl mission resume` moves it to one. Each move is one line on the timeline; where the history cannot be moved, a new run takes its place and the line says why.
- **A used-up account is not taken before its reset,** and one that was never read is taken after those known to have room.

- **A charge is given the secrets of its loadouts.** Each secret of `[charge.<scope>] loadouts` is in the environment of the charge's harness under its variable, leased as a Mission's Run is, renewed while the charge runs and replaced in all it says and files. A change of the loadout or of a secret opens the harness again and it resumes; one that cannot be read is named to the charge, which runs without it.
- **M adds a Station to a new host.** `station_add` on a host over ssh, or on a Theater, copies the release Headquarters runs, writes the Station's record, bootstrap file and secrets, certifies its keys, installs and starts it as a systemd service, and waits for it to check in. `dry_run` lists the steps, and the same call goes on after a failure.
- **A charge finds out why something fails.** `station_check` answers with a Station's configuration check, libraries, health, Sources and build; `station_logs` reads its service's log, or its node's, by time (`since`), text (`contains`) and count, and replaces `station_host_logs`. M has them for any Station, a Station's charge for its own. A charge is told at its start where the source and documentation of its build are, and `[scheduler] faults_operation` names the Operation that faults of AI6 are filed in.
- **`ai6 theater repair logs` takes `--unit`, `--since` and `--contains`,** and says when the account may not read the journal. `[node] log_search` bounds a search.
- **A Station can run under the service manager of an account without root.** `[node] user_units` has `ai6 theater repair` ask `systemctl --user`.
- **Evidence says when it is older than what a Run was given.** A Sleeper's Run records the definition revision and the list its brief held. A file or comment dated before that is marked with its own date, to the charge that verifies, in the gateway's answer, in `ai6ctl` and in Outer Office. It counts as it did.
- **Theaters over Bohío's provider libraries.** `access = { sources = { source = { gw = { provider = "ssh", … } }, exec = ["gw"], fs = ["gw"] } }` reaches a machine by any provider library of Bohío's kinds that a Station loads, with no change in AI6 for a new one; Outer Office shows the provider's own fields. Update the Stations a record applies to before storing one.
- **Talk to an Operation's charge as you talk to Moneypenny.** The chat button opens a list of who you can talk to: Moneypenny, then each charge, with what it does now, the last thing it said to you and an unread mark. You can always write: with no Run live the message starts one, or is kept for the next with the reason. What you said is there after a Station restarts and on another device, and a Mission the charge proposed says in the chat how it ended. `POST /v1/user/charges/{scope}/messages` and `GET /v1/user/charges/{scope}/conversation` serve it, for whoever holds `charge.converse` there. One row over the messages says who you talk to and what they do now, in place of four. This replaces the chat's **Talking to** menu; a Mission's Run is opened from its Mission.
- **Add account in Outer Office.** The Account Pools page signs a person who holds `pool.manage` in to a service, with no shell on any host: choose the service, open the page it shows or paste its code or key, and the account is there. The pool, its Operations, the servers that may use the login and the Runs at once have defaults, under **More**. **Sign in again** stands beside an account that needs a person. A connection that drops comes back to the same sign-in.
- **Secret providers of Guácara.** A Station and the gateway load a library of its kind `guacara_secrets` as a secret provider: `[secret_provider.<name>]` names it, a secret's `key` is the item's ID or exact title, and `field` its field. One that asks another machine needs its address, or `ask_this_machine = true` to ask the Guácara on the Station's own machine: off by default, reported by the policy (`facts.secrets.providers_asking_this_machine`), and turned on only with `config.manage` on `config:secret`. An item its provider lends is checked out for the time of the lease and given back when it ends.
- **What AI6 keeps in its Registry is a vault of Guácara's kind.** A sealed value can be an item of several fields with a title, a kind and hosts, encrypted together; `field` in a `[secret.<name>]` record of the provider `registry` names the one it reads. An item can be held while it is renewed, so two never renew it at once. Values kept before are read as they are.
- **A Mission says what it waits for, the same everywhere.** `ai6ctl mission`, `missions products` and `describe`, and the Mission's page in Outer Office, say that it ended and waits for a check, since when and by whom: the charge that will, or a person and why no charge can. A parked one says why and when it goes on. The final report is shown there, or that there is none.
- **The Overview names a Mission only a person can check** (`check_waits`): its charge is not run, is out of quota, fails, or sent it up.
- **The Station that holds M's key renews its own certificate** when it names no prompt key or ends within seven days, with one audit entry. `renew_certificate_before` in the `station` record's `[scheduler]` table sets how early; `0` turns it off.
- **A Station whose certificate ended, ends soon or names no prompt key is put back in order without a person.** M's charge and that Station's charge are told of it and have `renew_station_certificate`; `ai6ctl stations renew-certificate ID` asks for the same (`station.enroll` on the Station). The Station with M's key signs it at its next check-in, for the same keys, and the Station takes it by itself. This needs M's key certified for `station-sealing`.
- **The Overview names a Station whose certificate names no prompt key** (`prompt-key`) where neither of these can mend it, with the command that does and who can run it.
- **A loadout can be opened to Operations.** `operations` on a loadout names where whoever may file a Mission may ask for it, and `description` says what it is for. They read those two and nothing of what it holds, with `ai6ctl loadouts open --operation ID` or `GET /v1/user/operations/{id}/loadouts`. Unset opens it to none, and one that names a secret still takes `config.read`.
- **Outer Office on the desktop opens its windows where they were.** The main window, Moneypenny's and a Run's keep their size and place, and the Runs that were open in windows open again after you sign in.

### Removed

- Outer Office no longer carries over the look, table and chat choices that builds before the saved preferences kept on a device. What a person saved at the gateway is unchanged.
- **AI6's own kind of secret provider, `ai6_secret`, and its libraries `ai6-secret-system` and `ai6-secret-bitwarden`.** Every secret provider is one of Guácara's kind `guacara_secrets`: load Guácara's `system` and `bitwarden` instead. Its `system` cannot read what the old one wrote, so those values are stored again; its `bitwarden` asks the server itself and takes `email` and `password` where the old one could take a `session` of the `bw` program. A script serves `guacara_secrets` too.

### Changed

- **Names in `ai6`'s API say where a setting stands, not that it is worse:** `AppliedPolicy::outside_base` (was `weakens`),
  `Kept::notices` (was `weakenings`) and the like. What is stored and sent keeps its names.
- **The GitHub, GitLab and Jira Sources share one way to page, check an address and report a failure,** in `ai6_api`'s
  `source_http`. GitLab's file tree is now read `page_size` entries at a time, as its other lists are.
- **A brief's state is a type in the Rust API:** `FiledBrief::state` and `BriefSearch::state` are a `BriefState` (`New`, `Held`, `Claimed`, `Done`, `Failed`) in place of text. The stored words and the answers of the API stay the same.
- **An Agent is a list of models in Outer Office.** Its form shows them as one ordered list in place of the handler, model, effort and Routes fields: service, model, effort, pool, and whether each can run now. Add, change, remove and reorder them, and choose whether a Run takes the one with the most usage left or the first in the list that has some. The Agents page names every model, and an Agent's **Routes and quota** tab is now **Models and quota**.
- **The services of Add account have the names people know**: Claude Code, Codex, Anthropic API key, OpenAI API key, LiteLLM, Open WebUI, Another gateway, each with one plain sentence.
- **Claude's sign-in takes a code copied without its last part,** from the `#` on, as a phone copies it, and the address the browser ended on.
- **Logins are looked at for renewal every four minutes** (`[accounts] renew_every`, 600 before). Claude Code renews a login only in its last five minutes, which a round every ten could miss.
- **Add account is shorter and reads for people, on a phone too.** A single way to sign in needs no choosing, what may be left out stands under **More**, nothing is said to be missing before you typed, help texts are shown whole, a code or key field has **Paste** and show buttons, and in a browser it brings up no saved passwords.

- **A member of the wrong type between AI6's own programs is refused and named,** where it used to read as if it were not there: in a Station's check-in (the Station is left out of the Board until it checks in again), in a queued issue write (the write is refused, or held, with the reason) and in a Report document's `truncated`. A harness's events and a library's `package.json` are read as before.
- **Waiting resource requests are not carried over.** A charge's resource request or answer that is still waiting when the Station is updated reaches the charge as plain text; ask again. In Rust, `ChargeControl.note` is a `ControlNote`, `PairingAnswer.payload` is a `PairingReply`, and `ai6_diptel::station::CheckIn::KEYS` is removed.
- **Add account lists services for people.** Those a person signs in to come before those that take a key, each by name, and a service no Station has installed says so in words.

- **A provider's setting that is out of its range is refused when it is saved,** by the provider's own schema, which names the setting and the range: a `0` for a Source's `page_size`, `max_pages`, `request_timeout_secs`, `rate_limit_wait_secs` or `landed_reads`, a secret provider's `timeout_secs`, or a terminal's `read_chunk_bytes`. The refusal used to come only when the provider was built. In Rust, `BitwardenConfig`, `SystemConfig`, `PipeConfig` and `PtyConfig` hold them as `NonZeroU64`.
- **The account kind `anthropic-auth-token` is gone,** with its `auth_token` setting and the provider name `api_key_accounts`. Write the account as `kind = "api-gateway"` with `standards = ["anthropic-api"]`, the key as `api_key`, and `by_standard.anthropic-api.credential = "auth_token"` for a bearer token. A pool that still names the old kind is refused as of an unknown kind. `ai6::directorates::q::legacy_credential_keys` is removed.
- **Outer Office's pages start with their list on a phone.** Search, filters, sort and the Operation are one row of icons, and what is set is a chip that takes it off. A row is its name, what is wrong and one line of the rest; a press opens or unfolds it. What explains a page is behind its title, and Add stands at the thumb. Search opens a field over that row, and what was typed stays as a chip; Filters is a dialog of each field's values with their counts. Missions has an icon of its own for **Mine** and **Queued by**, and the **Sorted by** chip is gone: the sort menu shows the sort.
- **Outer Office's lists in a wide window** have one chip for each filter (State, Operation and so on) in place of **Add filter**. Row density is in the bar of a table at least 1200 wide and in **Columns** on a narrower one, **Operation configuration** is an icon, and a list whose filters do not fit beside its tools keeps search and filters as icons. Actions on several rows have no icons, and act only on the checked rows that are shown.
- **A picture sent from Outer Office no longer says where it was taken.** Before it goes, its metadata is taken out, it is turned upright and, over 2048 pixels or 5 MiB, scaled down; BMP, and AVIF and HEIF where the platform opens them, are taken too.
- **A list's address in Outer Office says the search as `q` and the order as `sort=updated` or `sort=-updated`,** and a filter with several values is named once for each. A link written before loses its search and its direction. The gateway's `app:/` links are unchanged.
- **The computer's ticket is a choice of its own at sign-in, This computer.** When a later step wants a password, the page asks for the account too, with a countdown and **Start again**.
- **A notice shows its difference as Outer Office's other comparisons do.** A line over 500 characters is cut, with a count of what is left out.
- **A turn that an agent built on `coqui-acp` fails says why in the harness's own words.** In a Run of an `acp` Agent the reason began with `Internal error:`, and a chat with your own agent showed the error's data as JSON.
- **A gateway listener for links that fails stops, and the log says so** (WebTransport for Stations and browsers, and Liaison's). One with no descriptor or memory for another connection waits, then goes on.
- **An ssh Theater whose agent is locked, or waits for a yes, still tries the key file and the password:** the agent has 30 seconds of its own, where it could take the whole time to connect.
- **A passkey signs in only while its account is enabled when the sign-in is written down.**
- **A granted MCP server that does not answer ends an `acp` or Antigravity Run at its start,** as with Claude Code and Codex. These report nothing of their servers, so the Station sends each one MCP `initialize` before the harness starts, with the Run's environment and secrets: the Mission fails naming the server and why, and an `optional` one is only written on the timeline. A harness on another host is not asked for.
- **Outer Office draws every Markdown text the same way,** with caney's reader: Reports are drawn as Markdown too. A link shows its address before it opens; in Moneypenny's answers and a Run's chat an address outside the app can be read and copied, not opened.
- **The host's own accounts need a PAM `account` line.** `coqui_access_system` now asks PAM, at every lookup, whether an account may sign in: the service's file (`/etc/pam.d/coqui-access`, or what `pam_service` names) needs an `account` line as well as its `auth` line, and `account_check = "off"` asks nothing. [The host's own accounts](https://boriken-dev.github.io/ai6/access/#the-hosts-own-accounts) has what else changes for a gateway that is not root, and for SSSD.
- **A refused access provider no longer stops the gateway, the directory's included.** It is left out, the start and the findings say what its provider says of it, and the gateway serves.
- **A node is not dialed at `serial://`.** A Theater's `access.node.endpoint` takes `tcp://`, `ws://`, `wss://`, `webtransport://` or `pipe://`, and a record naming `serial://` is refused.
- **A node reached through another node has its name looked up there.** The carrying node's `forward.connect` rule names the host as the endpoint writes it, where the Station used to look the name up and the rule named the address.
- **A node that was not reached is said to "not answer",** with its address as it is safe to show; "does not take this Station" is said only when the node refused.
- **A pinned certificate outside its dates is refused, with the date,** and a node name that does not resolve no longer stops the provider being built: the node shows as down.
- **A setting that is a file or a folder says so in its schema** (`file-path`, `folder-path`).
- **`ai6 secret-trust rotate-station` takes a replacement that adds the prompt key,** which it refused as a change of purposes.
- **A base that names a remote's branch is fetched before a Mission's copy is made,** at the address of the Operation's record. When the remote does not answer within 20 seconds, the Mission starts from the last fetch, and its timeline (`safe-house.old-base`), its start record and the Agent's prompt say how old that is and why.
- **A harness is started from where the Station found it.** With Claude Code in `~/.local/bin` and a service whose `PATH` leaves that out, no Agent could start it. One search now serves every look: the Run's `PATH`, the Station's, then `~/.local/bin` of its user, and the log says when a harness is started by its whole path.
- **A Mission whose harness is nowhere to be found says that it needs a person,** at once and with where was looked, in place of being tried for ever. It starts by itself when the harness is there.
- **Reasons give a time in your own zone.** `ai6ctl` and Outer Office write a limit's reset or a next try as local time and how long until then; the API keeps the number.
- **`ai6ctl operations` works with an API key.** `GET /v1/user/profile` answered `401` to every key, also a service account's; `expires_at` is now absent for a key that does not end. What takes a sign-in answers a key `403` and says so.
- **A setting whose schema has a reference that leads nowhere is hidden.** Where a provider declares a setting by a `$ref` to nothing (a name it does not define, an address elsewhere), nothing says the setting is no secret: the record's page, the roster's answer and the history show it as `<redacted>`, and a save seals it where it can. The finding names it and says why it is hidden. It reaches its provider as before, and `<redacted>` sent back keeps it.
- **A record a newer version stored no longer stops an older one.** A field a Station, the gateway or `ai6ctl` does not know is read past, named in the log once, and kept when the record is written again: for people, accounts, Agents' records, usage, logbooks, linked issues, reviews. Where the field may limit what is allowed it is not passed over: an API key, an app link, a sign-in or an assistant's session token then lets nobody in and can still be ended, a hold holds all it names, and clearances, approvals, second factors, briefs, Runs and sealed values are refused as before. [Records a newer version wrote](https://boriken-dev.github.io/ai6/stations/#records-a-newer-version-wrote) has the list.
- **One record that cannot be read no longer takes its list with it.** The others are listed, and the log names it by its key. A second factor that cannot be read is an error now, no longer the same as none.
- **An older gateway no longer drops an assistant's session tokens and a node's answers that a newer one stored** when it sweeps those that ended.
- **A window of a standing Sleeper gets only its own outcome.** A window that had no Run yet could be filed, failed or counted as lost with what the window before it ended with, when its Station was away, a claim was given up or a verdict came late; and the reason it failed was written on the last window's Run. Each now asks which Run answered the window.
- **No comment a window has not read goes without a word.** Comments kept without their text (their author may not write to the Mission, or they were a decision) no longer take a place among the ten a window is given, nor push out one with text; a window whose Mission lost comments past `[registry.limits.issues] replies_per_mission` is told so.
- **A resumed Claude Code Run no longer ends before its instructions are answered.** Claude Code may first end a turn of its own, for a background task the last Run left unfinished; a Mission was then taken for finished, and a charge's turn for over. What it says there stays on the Run's record, what it spends is counted, and the Run goes on. A message stopped behind such a turn ends as cancelled.
- **A Mission's next Run has its secrets replaced in the ledger from its first line,** also when it starts before the Run before it has closed.
- **Where a secret provider asks needs the right to the secrets.** A new secret provider, and a change of its provider, address, peer, paths or accounts, need `config.manage` on `config:secret`; its numbers and switches do not. An address of the Station's own machine needs `ask_this_machine`, and the policy reports both that and a path outside the secrets directory for every provider.
- **No secret provider record is an instance of `inline`,** and the text a reference holds as its `value` is shown as `<redacted>` whichever provider it names. One stored before works as it did.
- **A Run a Station takes up again has its secrets replaced in what is kept of its words,** and the secrets of a Mission's earlier Runs are replaced until the Mission is over. One the Station cannot read is named on the timeline.
- **A Report whose question a person rejected keeps that** when the question was referred again since; a person opening the Report ends it as before.
- **A setting hidden because its schema's reference leads nowhere is asked for again** when the same save changes a destination the schema marks, or the provider.
- **`ai6 peer` says when its database does not exist yet,** and that it goes by the default settings and policy.
- **A record takes no `inline` secret.** `{ provider = "inline", value = "…" }` in a record's settings is refused at the save, in an apply, in Moneypenny's proposal and by `ai6 config check`: type the text itself, or name a stored secret. A record that holds one works as before, with its text shown as `<redacted>` and a finding that names the setting. `ai6.cfg` and the other files of a host take it as before.
- **A credential in an open table is known by its name.** Where a provider's schema declares no field for a key, as in an `acp` Agent's `handler_settings.env.OPENAI_API_KEY`, a name that says a credential makes it one: it is sealed when the record is saved, shown as `<redacted>` and given to the agent by the Station.
- **A field runner's refusal is withheld where the Agent's settings name a secret,** at a start and a resume, as a handler's on the Station is.
- **What a Source says of a failed poll has its own secrets replaced** by `[redacted]`.
- **Every form of a secret reference in a provider's settings needs the right to name it,** one without a `key` too, and so does the same key at another provider.
- **The certificate trust page covers a second gateway,** which uses the first one's key and certificate, and says that a revocation needs the Registry within reach. The refusal of the shared Station token says to allow it until the Station is certified.
- **`tools/sdk/crates.py use` keeps its cargo home in your own cache** when `--out` is left out, and refuses a folder there that another user owns or may write.
- **Moneypenny's tools after a proxy sign-in are tested end to end.** A person a reverse proxy signed in has them listed; nothing needed to change.
- **Certificate trust has one page, in order.** [Certificate trust across a fleet](https://boriken-dev.github.io/ai6/certificate-trust/) goes from making the root key to the renewals, Moneypenny and Agents read it as a guide, and a Station's or gateway's refusal about certificates names it and the step to do.
- **Outer Office for Windows keeps its preferences under its publisher, Boriken-Dev.** The first start copies what `%APPDATA%\com.example\Outer Office` holds to `%APPDATA%\Boriken-Dev\Outer Office`, unless that folder already has something, and leaves the old one as it is.
- **Outer Office's Secrets page is called Vault.** Its sections are **Secrets** and **Connections** (the secret providers); the page's links, the records, the API and `ai6ctl` keep their names, and the app's search finds it by "secrets" and "passwords" too.
- **Outer Office takes its words from the gateway.** The lists it offers and orders by (an Operation role's actions, a Mission's states, a Report's verdicts, likelihoods and outcomes, clearances, kinds of record) and the catalog of Moneypenny's views are read after sign-in from `GET /v1/user/schemas` and `GET /v1/user/view-catalog`, both new, and no longer written in the app. An Operation's role can now be given the nine actions the app's own list had missed, among them `mission.delete`, `secret.reveal` and `memory.write`. A word the app does not know, from a gateway newer than it, is shown as it came: a state is counted on the board, and a component or a kind of chart shows its name and what it was given where the whole view used to be refused. With an older gateway the app uses the lists it was built with.
- **Outer Office takes the rest of its copied lists from AI6 too.** Which states a Mission can be retried, resumed or interrupted in, which have an outcome to check, which filed briefs are still open, who can file a Report and what can be asked of a Station's host are served by `GET /v1/user/schemas`; the permission modes of your own agent and what each lets through, the state of its link, what a condition is for you and what a Confirm came to are generated from AI6's own types. So a Report filed by a probe, a review, the Watchdog, Moneypenny, an outside assistant or AI6 itself says so instead of showing its stored word, and a Mission that was blown or abandoned now counts as settled on a draft's card. A permission mode, a Confirm outcome or a proposal state the app does not know shows as its own word, where it read as Manual, as refused or as waiting for you.
- **The adapters on Your agents are a setting.** `[[assistant.own_agent.adapters]]` names the programs the page shows as examples; unset, they are the four it showed before. `GET /v1/user/assistant/agent-links` answers them as `adapters`.
- **A credential typed into an Operation's Source, a Theater's transport or an Agent's handler settings is sealed when the record is saved,** as one typed into a secret provider is, and these settings may name a stored secret (`{ secret = "<name>" }`). The first save of a record that still holds one as a text moves it and needs a Station to seal it and `config.manage` on `config:secrets` and `config:secret`; the older versions the history keeps lose the text too. A proposal of Moneypenny's that types a credential into such a record is refused, and her conversation log keeps the call without it.
- **A configuration file that repeats a key says so in the same words in every format:** `duplicate key`, with the line and column. `ai6ctl` writes a list in TOML on one line now.
- **Accounts over one login count as one.** Two pool accounts that read one secret, or hand over one `config-dir` on one Station, share the login's limit, its reset, its quota windows and its `max_concurrent`, across pools and Stations. What you may notice: a Run waits, or goes to another account or route, where it was given the login a second time before; the least `max_concurrent` any of the accounts sets holds for all of them, also for one that sets none; a limit reached through one shows on each, and lifting it lifts it for all; Account Pools and `ai6ctl pools` count the login's Runs on each. To have two pools draw on their own, give each a login of its own. An account whose login no other account names behaves as before, and so do logins sealed for one account, a harness's own login and a credential typed into the record. The Registry keeps the digests that name the logins in a table of their own (`ai6_rec_account_logins`, made at the first start; a `.logins` file beside each account in a Registry of files), so a build from before reads every record; a Station still running one goes on counting apart.
- **A credential typed into a secret provider's settings is said wherever its provider marks it.** One in a setting the provider marks `writeOnly` alone, under a name that does not speak of a credential, works as before and is now a finding (`records.inline_credentials`) of `ai6 config check`, the Station's log and the record's page, naming the record and the setting: save the record in Outer Office and the text moves into a sealed secret. A provider's setting declared by a `$ref` to a definition of its own schema is judged by that definition: marked a secret there, its value is hidden, moved and read as any credential is.
- **Flutter 3.52.0-1.0.pre-447.** Outer Office builds with it (Dart `3.15.0-293.0.dev`), from the Boriken-Dev mirror's branch that patches the web engine: a password manager can fill a field; a text field goes on hearing the keyboard when its panel moves to another window, or when a button in it is pressed with semantics on; with semantics on, lists keep their place. An app no longer hangs on Wayland as a window opens or is resized. The web SDK is a release on GitHub, which the bootstrap fetches once. Run the bootstrap again: `sdk.lock` moved Flutter and `deps`, and has a new row, `flutter-web-engine`.
- **Outer Office's forms behave alike.** A form in a dialog has **Close** and **Save**, asks before Close loses a change, and shows what the server refuses at the field it names; on a narrow window it opens as a sheet from the bottom. A record that lacks a required setting says so at that field before anything is sent, and a roster change that needs confirming is asked about over the form.
- **Outer Office is on caney `67ab739f`**, with cabuya's Dart package at `3a14c251` and Guatiao's at `59714ff2`. A message that is dismissed by a button the keyboard was on no longer keeps the message after it on screen until it is dismissed by hand.
- **A streaming answer draws less of the chat.** While Moneypenny or an attached Run answers, each piece of the answer draws the conversation again and no longer the panel around it (the header, the notices, the message box), which is drawn again when something in it changes.
- **A long answer is read once as it grows.** Outer Office reads and draws the Markdown of an answer that is still being written from its last block on, where each new piece read the whole of it again; an answer that names Runs or Missions too.
- **The web app and `pub get` build with no network.** With the bootstrap's SDKs and the `deps` branch, `flutter pub get --offline --enforce-lockfile` clones nothing, and `dart run tool/build_guatiao_wasm.dart` builds the new workspace member `clients/outer-office/wasm` with this repository's `Cargo.lock` and the Rust `tools/sdk/sdk.lock` names, where it built Guatiao's workspace from the pub cache with whatever cargo was on `PATH`. Run the bootstrap again: `sdk.lock` moved `deps`.
- **A new bootstrap installs the pinned Flutter again.** A fresh clone reported `3.52.0-0.2.pre`, the newest tag of the Flutter repository, and the bootstrap stopped at its version check. It now drops from its own new clone the version tags the pinned commit does not descend from. A Flutter that is installed is not touched; one a bootstrap stopped on is removed by hand, as the message says.

- **Stored credentials.** Tightened who may point a stored credential at an address.
- **A Theater names a Station's host in one way,** `access = { station = "<id>" }`. A `node` form with the id of a Station's node is not opened, and its reason names the form to use. Look through your Theaters after the upgrade.
- **An audit record is written however long what it names is:** past 512 bytes it is cut. A setting that says how much of it is kept takes at most 512; one stored above that still loads.
- **Up and down move through a text field of several lines again,** the message to Moneypenny too: each press failed and the caret stayed.
- **Pop out opens one window on Windows.** Moneypenny's own window came twice, and Bring back closed one and opened another. A start with her window open no longer loses what the app was about to do in that frame.
- **A short answer of Moneypenny's stands beside her portrait,** where it sat at the far edge like the person's own words.
- **A Theater reached through a node follows what the node grants.** The Station asks the node again every `[transports] reprobe_after` seconds what it offers. A node that is away, or that took this Station's grant away, leaves the Theater unreachable with the reason; it was listed as reachable with what the first answer had offered.
- **More records wait for a person with the right to the secrets.** An Agent whose harness signs in by itself, without a pool, and the reviews an Agent does now wait too when its `env` sets an endpoint, a proxy or a certificate that nobody with `config.manage` on `config:secret` has saved. After the upgrade look at Overview: it names each such Agent and loadout with the variable; a person with the right opens it, reads it and saves it once, as it is. Overview also lists Operations, overlays, Theaters and loadouts stored before that right was asked (`destination_unreviewed`); these go on working meanwhile.
- **A save says what else it approves.** When a person with the right to the secrets saves a record that holds such a place nobody with the right had saved, the save waits and names it, in Outer Office, `ai6ctl` (`--yes` answers it) and Moneypenny's card. A yes counts for what was shown: the save names each place with its value where that is no secret, waits again when something else stands there by then, and its answer and the audit log name what it approved. Clients of the gateway's API repeat the request with `confirm` and the `approves` of the answer that waited.
- **A Station's own loadout stays approved** for each variable that says what the approved global one says.
- **The `git` safe house keeps to its limits sooner.** `carry_bytes` is 256 MiB unless set, where it was 1 GiB: more than the index and refs of the largest public repositories take. A repository with more says so and names the setting. The commits a checkout has not pushed are listed only from the repositories its Operation names.
- **A finding reads as a person writes the value.** `station peers.pin is true`, `is [team]`, `is 134217728 bytes`, `is ***` for a secret, in `ai6 config check`, the logs and Outer Office, where it was `bool(true)` and `[String(team)]`; the finding keeps the typed `value` and gains `written`. The rule values `none_or_verified` and `compartments` are said in words. Messages, `ai6ctl compartments` and `ai6ctl access`, the setting help and the docs say what a value does or that it is reported, where they called it a weakening; `ai6ctl` prints `outside policy` for `weakening` and `delegable beyond default` for `delegable weakens`.
- **A provider built before a question is not taken to have answered it.** Before it reads a handler's refusal of a clearance, its hold on an assistant's tools and its settings outside their defaults, a tracker's pull request for a branch, or what a Source says of its instance, the Station asks whether the provider has that call. Where it has not, the answer is said to be not known: a clearance is judged by `facts.handler.clearance_unknown` (the `default` policy refuses it, so the route is passed over; a profile may report or accept it), an assistant is reported (`assistant.without_tool_limit`), a field runner logs that the settings are not known, and a tracker or Source is named once in the log.
- **A second install says what is wrong.** A start of `ai6 serve` or `universal-exports` says when its state folder was last used for another bootstrap file (the two would use the same keys and tokens), naming both files and the setting that gives it a folder of its own; it goes on. It says nothing for two programs of one Registry kept outside the folder, and a bootstrap file that was moved is told once. A listener whose address is taken now names the address and the setting it comes from.
- **The gateway says when it cannot read a revocation.** One item that needs a person (`revocation_unread`) on Overview, the bell and Moneypenny, for a person who reads a Station, naming the record and the command that signs it again, and the same entry in `gateway_degraded` of `GET /v1/stations`. It ends when the record reads again. Stations are still believed by the revocations read before.
- **A look is one choice and light or dark another.** Outer Office has five looks, Office (the default), Dossier, Black Ops, Red File and High contrast, each with a light and a dark side, and a mode, System (the default), Light or Dark. The six themes are the sides they were, in the same colours: Light and Night Ops are Office, Classic and Dusk are Dossier; Black Ops and Red File have a light side for the first time. A theme chosen before is kept as its look and mode, on the device and in the person's record. Somebody who never chose one now gets Office as their system is set, where it was Night Ops always. While the system asks for high contrast every look is drawn in High contrast's colours. The ground of a selected row or segment is lighter than it was, so that quiet text reads on it. In `[oo.appearance]`, `look` and `mode` take the place of `theme`; `ai6 config public` and the app say what to write for a `theme` that is still there, which is no longer in force. Moneypenny's `oo_preferences` and a proposal to change it use the same two keys.
- **The web page starts in the mode and the look you chose.** The first thing a browser draws, before Outer Office runs, is light or dark as the mode last chosen in that browser says, else as the system is set; it was always dark. Its ground is that of the look last chosen there, and Office's on a first visit.
- **An account whose record is damaged says so, and stops nobody else.** The accounts page, a person's page, `ai6ctl accounts` and `GET /v1/user/accounts` (`unreadable`) say why such an account cannot be used. The others sign in as ever.
- **The libraries are one set of revisions**: guatiao `7dd8d3e2`, Bohío `54a72a85`, cabuya `3a14c251`, `coqui-peer` `02f191f3`, `coqui-peer-tls` `f49e881e`, `coqui-transport` `294c3784`, `coqui-transport-web` `d29a684b`, `coqui-aos` `c1d45d06`, `coqui-db` `eea8f4d2`, `coqui-access` `ff0f8f35`, `coqui-syshttp` `df4f353b`, `coqui-sslcontext` `9eecec49`, agentic-host `26be0314`, agentic-peer `0f9f5767`, `coqui-acp` `2375bc21`, `coqui-a2a` `a8963d0f`, Guácara `8b09efe1`, `coqui-route` `e89da61d`, caney `c7c7ff9f`; Outer Office's Dart packages are at the same ones, but for those of `coqui-aos` (`2d16d6c2`) and `coqui-transport-web` (`796ef0bb`). Provider libraries are rebuilt together with AI6: an account provider built before refuses every sign-in. **Replace the gateway, the Stations, Theater nodes, field runners, `ai6ctl` and Outer Office together**: a link of these revisions was not tried against one from before. The keys and the trusted peers a Station, a gateway or a person has stay where they are, in the same files.
- **No list of certificate authorities is built in.** Every https request of AI6 is checked against the operating system's authorities, and a configured `ca_file` besides. A Linux host or container needs its `ca-certificates`.
- **A SQLite database AI6 makes is its user's alone** (mode `0600` on Unix), so the programs that share one run as the same user. A file that is there keeps its permissions.
- **A form shows its further settings where one of them is set.** "More settings" starts open when something in it holds a value, a long label takes several lines, and a form can be gone through with the arrow keys and Enter alone.
- **Settings say which of them decide who receives a secret.** The settings types of the GitHub, GitLab and Jira Sources, the `bitwarden` secret provider, the configuration provider, the Registry, `[unex]` and the sign-in providers mark their address, certificate authority and unencrypted switch with guatiao's `x-destination`, a Source's `token_env` with `x-secret-name`, and the provider of a sign-in entry with `x-identity`. AI6's own check of a kept credential is as it was.
- **A provider says how it answers calls.** The kinds `ai6_secret` and `ai6_agent_handler` are wrapper kinds: a provider written in Rust adds `impl SecretProviderOffers for Mine {}` or `impl AgentHandlerOffers for Mine {}`, and one that passes calls on to another implements `SecretProviderWrapper` or `AgentHandlerWrapper`, which also passes on what the kind gains later. The kinds' tables and hashes are the same, so a built provider library still loads.
- **An overlay's Python requirements are read as pip reads them.** Every line of `lib/python/requirements.txt` must be a requirement (a name with its extras, versions, marker and hashes) or a comment; anything else is refused before pip starts, and in a lock each requirement is pinned with `==` and has SHA-256 hashes.
- **A copy and a clone are read and written through a git directory the Station owns.** With `isolate = true`, and in a clone, the `git` safe house runs each of its commands in a private git directory with a configuration of its own, as it does in place: no hook, filter, `core.fsmonitor`, `core.sshCommand`, diff or merge driver, `gpg.program`, credential helper, remote or submodule configuration of the checkout, the copy or the clone is used, whenever it was written, while the Station user's own Git configuration applies. New objects go to the repository; a ref, a log, an index or a new copy's git directory is carried back under Git's own lock files, and a command stopped halfway leaves no lock. The Run's own Git goes by the checkout's configuration, and files, commits, branches, authors and messages are the same. What reads differently: a submodule whose own files changed is listed under the diff; an object a partial clone lacks, or a Git LFS file the checkout does not have, is fetched from the Operation's `repository`, never from a server the project's `.lfsconfig` names, and is an error without one; a clone's `origin` is asked at the address it was cloned from; a clone of a local repository shares no hard links with it; the Station's commands never run an automatic `gc`.
- **A message sent while a permission request waits is queued.** In Outer Office's chat with a Run and with Moneypenny's agent it answers nothing: it stands above the message box with the reason, can be edited or removed, and goes when the turn has ended (to a Mission's Run, once the request is answered). After a stop, a failure or a refusal it stays until **Send next**.
- **Work in place is read through a git directory the Station owns.** With `isolate = false` the `git` safe house makes a private git directory for each command it runs on the checkout, with a configuration of its own: `HEAD`, the branch, the index, the ignore and attribute lists are carried over as data, the objects are read where they are, and of the checkout's configuration only the settings that say how files are read and a diff is laid out are taken, with Git LFS's stock filter. No hook, filter, `core.fsmonitor`, `core.sshCommand`, pager, diff driver, `gpg.program`, credential helper, remote or submodule configuration of the checkout is used, whenever it was written. A diff leaves the checkout's index as it is. A submodule whose own files changed is listed under the diff, a missing object of a partial clone is an error and is not fetched, and a repository format or extension the provider does not know is refused by name. A Mission's branch tip is read from the ref alone.
- **The drawn marks are the icons.** Outer Office's new mark, two O letters in a rifled bore, is its browser favicon and installed web app icon (maskable ones included), its Windows icon, its Linux icon (the bundle now holds icon theme files and `Dev.Boriken.OuterOffice.desktop` under `share/`, and the runner gives its windows the icon), its wordmark on the sign-in page and the top bar in the theme's accent, the web splash and the picture of its Windows notices (one colour). The documentation site takes AI6's shield as logo and favicon, the seal on its home page and Universal Exports' globe on the architecture page. Moneypenny keeps her portrait. Every one is made from the SVG masters by `clients/outer-office/tool/brand_icons.dart`; `assets/brand/outer-office-256.png` is gone.
- A Run's terminal in Outer Office is caney's shared terminal. It finds text (Ctrl+Shift+F), opens links (Ctrl or Cmd and a press, or its menu), asks before a paste of several lines, and on a phone has a row of the keys a phone lacks. An open Run keeps its text and scrollback while you move between its tabs, narrow the window or open its own page. Ctrl+Plus, Ctrl+Minus and Ctrl+0 change the size of its text, which is kept with your settings (`[oo.terminal] font_size`, 13). Its colours are the theme's and its face is Source Code Pro, which comes with the app. Of a program that prints faster than the screen draws, `[oo.terminal] waiting_output_bytes` (4 MiB) waits and the terminal says where output is missing. A `/` typed in the terminal stays there when a table is on the page. Who looks on at a Run's terminal without the input lease is shown it at the size the program has, its text made smaller where the view is narrow, in place of lines wrapped for another screen; the Station and Universal Exports of this version are both needed for that, and with an older one the view sizes its own as before.
- **A Run's terminal reads in the light theme.** A program's default text on a coloured block, and the colours themselves as text, have enough contrast on the light terminal (caney `09fe86a`).
- **A node dials Universal Exports, not Headquarters.** `[node] dial` is `["gateway"]` when unset, and `headquarters` no longer means anything in it: name `gateway`, or the ID of a Station whose node listens. A Station that does not publish to a gateway keeps no such link, and `ai6 theater serve` says so at start. A reverse proxy in front of the gateway must pass `/v1/links/node` on as a WebSocket, beside `/v1/links/station`.
- **A green ink request's card shows its facts in rows.** In Outer Office the card has a border of the green ink colour and says whose words its reason is; what happens if nobody signs, and when, the revision and the recommended option are rows of their own. A push of one branch with no options is titled "Let quill push release/2.4", with the target under it in the code font; any other request keeps its kind and target as its title.
- **Runs by what needs a person.** Outer Office's Runs page opens in four groups with counts: Needs a person, Worth a look, Going on and Finished. Which of the first two a Run or an item is comes from the gateway: every item of `GET /v1/user/attention` and every Run's row of `GET /v1/missions` carries `attention` (`needs_person` or `worth_a_look`; the app reads a word it does not know as worth a look), and Moneypenny's `attention` tool answers the same field. A question an Agent asks, green ink, a secret prompt, a verification waiting for a decision, a held brief, a proposal and an account whose login needs somebody need a person; what a charge decides by default does not. The table stays one press away (`[oo.appearance] runs_as_table`), a sorted column or a state filter shows one plain list, and a Run opens beside the list from 1040 px or as a page below, holding its green ink request ("Review and sign…"), and after a decision names the next Run that waits. The bell, Overview and the assistant's suggestion say needs a person and worth a look, not attention; Green Ink takes Charges' place in the phone bar for a person who may sign, and its count is what waits for a person. A row shows the Mission over its Operation, the state in words with why under it (the request, "No word from its Station for 22 min", the failure; nothing where the server gives none) and the age; in a list narrower than 520 px the state and why stand under the Mission. The Run ID is in the Run's heading and menu (**Copy Run ID**), not in the rows. While Universal Exports does not answer, the request's buttons are off and the Run says that signing needs a connection. On a phone an open Run has one bar, in place of the page's: Back, the Mission's name over the Operation and the Run ID, Moneypenny and the Run's menu, which also opens the Mission and the Operation. Where a request's four actions do not fit in one row, here and on Green Ink, it shows **Reject…**, **Review and sign…** and a menu (**More actions**) with **Rework…** and **Talk it over…**.
- **Changing an address now asks for the credential again.** A write that keeps a stored credential (the forms, `ai6ctl apply` and `restore`, Moneypenny's proposals, the sign-in policy) and also changes the same provider's address, port or another setting than a number or a duration is refused, and nothing of it is stored. The answer names the fields: type the credential again, or put them back.
- **A kept credential beside a typed one.** A write that keeps a stored credential and types another is answered the same whatever it types. `ai6ctl apply` reports such a record as changed, also when what it stores is what was there, and its dry run gives it no revision.
- **An Operation's source and an Agent's environment count as addresses.** Beside a kept credential, `workspace.source` (safe house settings) and an Agent's `env` (`handler_settings`) say where it is sent, and so do the source, safe house and settings an Operation lays over what it inherits.
- **An Agent's own handler settings beside its routes.** The roster, an Agent's record, its history and `ai6ctl get` show a credential in the `handler_settings` of an Agent with routes, or of one that extends another, as `<redacted>`, and a write that sends that back keeps it while the routes' handlers and environments stay as they were.
- **Naming a stored secret asks for the right to it.** A write that names a stored secret in a pool, an Agent, a loadout, an overlay, a secret provider or the `unex` record, or changes where a named one is sent, needs `config.manage` on `config:secret` besides the right to the record, and is answered `403` with the place, the secret and the missing right without it. A name that stood there before stays with no further right. Changing or removing a record that others take from (an Agent that is extended, a pool, an Operation with others under it, an MCP server, an overlay, a sandbox) asks for the same right where it changes where their secrets are sent.
- **A credential moved out of an account pool serves that account.** A record elsewhere that names it gets the value once a person with `config.manage` on `config:secret` has saved it: do that once for each loadout, Agent, overlay, provider or other account that names a `pool.…` secret, or its Runs do not start and say why.
- Outer Office offers the stored secrets' names in a record's form only to a person who may manage the secrets.
- **A provider's setting marked `writeOnly` is a credential**, as one marked `x-sensitive` is: `<redacted>` on every read, typed hidden at a sign-in, and stored as a secret. No provider AI6 ships marks one that way alone. An account of another provider that holds a value there is judged as one that holds a credential: name a stored secret in its place, or allow inline credentials on the pool and save it, which moves the value.
- **A credential typed into a secret provider's settings is kept as a stored secret.** The record holds `{ secret = "secret_provider.…" }`, the value is sealed in the Registry by a Station, and the versions in the record's history hold no copy of it. The write needs `config.manage` on `config:secrets` and `config:secret`, and a Station to ask. Save a secret provider that still holds one once, to move it.
- **A secret provider's credential can be named by a reference when the record is saved.** Outer Office, `ai6ctl` and Moneypenny were answered `422` ("expects text") for `{ secret = "…" }` in a setting such as Bitwarden's `password`.
- **An Antigravity quota read asks only processes of the Station's machine.** A harness the Station runs on a Theater gives no process ID, so the read goes to a private `agy acp`.
- **More characters that draw as nothing are shown by code.** Outer Office writes out every character AI6's vetting counts as invisible: the combining grapheme joiner (U+034F), U+2065, U+206A to U+206F and control characters with the rest.
- **The signing dialog shows what is signed.** Outer Office's dialog shows the Agent's reason and, for a step with a form, the answers that are sent (a secret one as "given"), and scrolls when they are long. **What changed** names the options and form fields that are new, changed or removed, as well as the target and the reason.
- **The SQL Registry is on coqui-db's half round trips.** AI6 is on coqui-db `0f084be5` (coqui-acp `6145d72`, coqui-a2a `6e3eb1b`, coqui-access `2bbb57b`, one copy of each in `Cargo.lock`): a statement with parameters is one round trip, a begin travels with the first statement, a connection's timeouts go with its startup (`options`), and an empty transaction sends nothing. The seven record schemas of a Registry are opened with one `Store::with_schemas` (in the order the moves need, `stops` last) instead of one attach after the other. A reading open (`ai6 config check`, a reader that migrates nothing) makes one connection where it made two. A location's own `options` still wins, and a pooler that ignores startup options leaves the timeouts unset without saying so.
- **A command stopped in a container Theater now really ends there.** AI6 is on agentic-host `13c65e0`: a cancel, a kill or the Station's death ends the program inside the container, not only the engine's client. The container needs `sh`, and a directory the program's user may write: `/tmp`, or the one a template's new `state_dir` names (with `--read-only` among `run_args`, `--tmpfs /tmp` also does). A template whose image has no `sh` sets the new `guard = false`, and a stopped command then goes on inside the container until the container is removed.
- **A start far from its database waits half as long.** `ai6 serve` reads the configuration once and hands it to the Station (`ServeConfig::config_read`; what changed since is applied at the first poll), and the node, having just read its grants, reads them next after its refresh interval, not at once. Measured with release builds against PostgreSQL behind 140 ms each way (280 ms a round trip; 3 pools of 5 accounts), before and after this and the change above: a start with nothing changed 29.5 s and 121 round trips, now 13.7 s and 48; `ai6 config check` 16.6 s and 57, now 5.8 s and 18. A first start on an empty database, which makes every table, took 164 s and now takes 124 s (two runs each).
- **A signature names the revision that was read.** A green ink request keeps its ID when its Agent asks again, so a person who read revision 1 (`push PR 42`) could sign revision 2 (`PR 43`) after somebody else sent it back. `Ruling` now carries the `revision` (`Ruling::approve(signer, revision, at, expires_at)`, `Ruling::reject(signer, revision, at, note)`, and `Amendment::Rework` and `Amendment::Say` carry one too), and `decide_approval` compares it with the pending one in the same transaction or under the same lock, on the file Registry, SQLite and PostgreSQL. Another revision, or a request that waits for its Agent (`awaiting = "agent"`, where no one can have read the next one), is refused with `StaleRevision` inside the `AlreadyExists` error, which says which revision waits, who asked it and when, and, for a request already decided, who decided it and how. Every change an Agent makes in a revision (options, form, recommendation, what happens on expiry) is a new number. A re-armed request keeps its revision (only its deadline changed), and a class authorisation is matched when a request is filed and never again on a revision. Records already stored read as revision 1; none changed shape.
- Every way to decide names it. The gateway's `approve`, `reject`, `answer`, `rework` and `say` take `revision` and answer `409` with `{error, signed, waiting, awaiting, revised_by, revised_at, decided?}` (`ai6::wire::green_ink::RevisionConflict`) when it is not the one that waits; a client that sends none (an `ai6ctl` or Outer Office from before this) is refused with a sentence that says to update. The request's document carries `revision`. `ai6ctl green-ink approve|reject|rework|say|answer` read the request, show its revision and send it, take `--revision N` for scripts, and refuse a revision after the first without a terminal (at one they ask). A `/approve` or `/reject` comment in a tracker decides the revision that was asked when the comment was made, so a request its Agent revised or sent back since is refused (`decision_refused`) and a comment made before the request decides nothing. The Operation's charge and M send the `revision` the `green_ink` event named (`decide_green_ink { request, revision, decision, reason, option }`, told again for each revision), and Moneypenny's `propose_green_ink` puts the revision she read in the proposed body and in the summary.
- Outer Office's decision dialog names the revision it opened with and posts that one, also when the page behind it read a newer one. When the gateway refuses it says "Nothing was signed." and what happened, keeps the note, and offers to read the new revision; it never signs from there. A post that gets no answer says "It is not known if this was signed." with a way to look again, and never posts a second time by itself.
- A tracker's clock may run ahead of the Station's, so a `/approve` or `/reject` comment made less than `clock_skew_secs` (an instance's `decisions` table; 30 when unset) after the Agent asked again decides nothing, and the audit and the Mission's timeline say to comment again: it may have been written before. A comment's own creation time is what counts, so one edited into a command after the Agent asked again is refused, and one the Station first saw as another comment is not read again as a command. A build from before this refuses an Operation whose Source sets `clock_skew_secs`: unset it before going back to one. The gateway tells whoever may not decide so (`403`) before it says a client sent no revision (`400`), and that before it says another revision waits (`409`); answers to a form are judged only when the revision that waits is the one that was read.
- A second person who approves or refuses a request that somebody already decided the same way is told who did (`409`, "the request was already approved by …") instead of getting the first person's record back, and is no longer audited as having approved it. The same person's decision sent again still answers with the record.

### Added

- **A charge answers what a person writes on its question.** Rework and Talk it over on a question a charge referred reach that charge once (a `question_words` event), and it answers or asks the question again in other words with `answer_question`. A question nobody would answer is approved or rejected with a note: Outer Office does not offer the two there, the gateway refuses them with the reason, and `ai6ctl green-ink list` says so (`NO_REWORK`).
- **A question a charge refers to a person carries what the charge recommends and what its expiry does.** `assess_report` with `decision` takes `recommended`, `recommended_reason` and `on_expiry`; the person who decides sees them, and who recommends, on the Green Ink page, on the Report, in `ai6ctl green-ink list` and from Moneypenny. With nobody to decide, the recommendation is enacted only where the charge's `default_on_expiry` is `enact_recommendation` (as shipped it is not); otherwise the question is asked again or parked, listed with the reason. Look at that setting after the upgrade: where it already enacts, it now covers these questions too.
- **A person's page says who they are.** It is titled by their name, with the username, first and last name, email address, groups and ID as rows, each only where there is one. The email address is shown to the person themself and to who holds `access.read` or `account.manage`; `GET /v1/user/principals/{subject}` answers the same.
- **How each Source is polled is seen without asking the Station.** `GET /v1/stations` (`source_polls`), `ai6ctl stations` and the Stations page say how the last poll ended and when one last began, finished and succeeded, for the Operations a person may read.
- **One package builds from a mirror of its own crates.** `python3 tools/build.py deps subset PKG --deps DIR --out OUT` writes a side workspace with `Cargo.lock` trimmed to what `PKG` reaches and those crates, and prints the offline cargo line to run there; `--dev` adds what its tests need. The repository's `Cargo.toml` is not edited, and `crates.py` and the bootstrap still want the whole lock. `tools/sdk/README.md` has the commands.
- **Single sign-on at the gateway.** With the `coqui_access_negotiate` provider in the `unex` record's `authenticators`, `POST /v1/auth/negotiate` signs a person in with the Kerberos ticket their computer already holds (HTTP `Negotiate`). The sign-in policy decides `negotiate` as it does any method, a second step included, and `GET /v1/auth/methods` lists it. A ticket must be bound to the certificate clients see, which the new `[unex.negotiate] binding_certificate` names; `max_ttl`, `context_seconds`, `header_bytes` and `plain` are its other keys. The `default` policy reports a provider that does without the binding or accepts NTLM. The provider's library is built apart. Outer Office signs in by itself with that ticket, in a browser that trusts the site and on Windows, and has a button for it; `[unex] negotiate` (`auto`, `after_success`, `off`) of `ai6.cfg` says when, and `[unex] spn` which service to ask for. `ai6ctl --negotiate` (or `UNEX_AUTH=negotiate`) signs in for one command and revokes the token at its end; it cannot bind its ticket to the certificate yet, so it needs a provider whose `channel_binding` is `when-sent`. Outside Windows it is a build with `ai6ctl`'s Cargo feature `negotiate`, which needs the Kerberos development files and libclang. See [Single sign-on](https://boriken-dev.github.io/ai6/access/#single-sign-on-kerberos).
- **A Theater can be a machine whose Bohío node is no Station's.** `access = { node = { endpoint = "tcp://…", server = "sha256:…" } }` names where the node listens and the id it must prove, and `through` names the Theater whose node carries the link when the Station cannot dial it. The Station shows its own node key: what the machine's keeper grants to it (`bohio peer approve`) is what the Theater can do, and every command there is audited first, as on another Station's host. A Station of an earlier version refuses a configuration with such a record and keeps the last one it accepted; update the Stations first.
- **A Station's host is reached through Universal Exports, also while its Station is stopped.** A node keeps a link of its own to the gateway (`GET /v1/links/node`), proved by the key its Station's signed node record names, so nothing on the host has to listen. With the node as its own process (`ai6 theater serve`), M's `station_host_*` tools and `POST /v1/user/stations/{id}/host/*` read and repair a host whose Station does not run. The gateway decides who may ask (a Station, or a person who holds `station.host` there) and audits each stream (`station.host.relayed`); the node still decides by its own keys and grants, and what passes is sealed from the asker to the node. `[unex.gateway] node_links`, `node_joins` and `node_joins_per_opener` bound it.
- **A node may repair its Station without a right to the service manager.** With `[node] restart_request` set to a path, `ai6 theater repair` (`restart`, `install`, `rollback`) makes that empty file in place of calling `systemctl restart`, and a path unit of the host's administrator removes it and restarts the Station; the node then restarts itself by ending its process. `[node] restart_request_wait` (100 seconds) is how long that may take; a request nothing takes is removed and reported. See "Repair from the host" in the Stations guide for the units.
- The pages Universal Exports itself draws around a published page (its frame, the "Open this page" and "Continue as" ones) have its globe as their icon.
- Outer Office is on caney `ed935a7` and takes what its new look does: one density rule (the person's Compact or Comfortable, `table_density`, is caney's `LookTokens.density` for rows, tab strips, tool buttons, panel bars and the rail; Compact is caney's pointer and finger heights, never below a finger on a touch screen; the record is unchanged); Moneypenny's panel is the frame's panel in every place (docked and full: the frame's bar and menu in our words, with her host entries, **Pop out**, export, log, memory, pages and agents in that menu; floating and her own window keep a bar of caney's `ToolButton` and `ToolMenu`; the "Back to" chip is gone, **Back to the side** is the frame's); `OoTabs` draws caney's `TabStrip` (a Run's terminal now stays connected while its Context shows; swiping between tabs is gone); `OoEmptyState` is caney's `EmptyState`, switches on the settings pages are `SettingsSwitch`, a link to a page of ours is `AppLink` (its address, so a browser's menu can open it in a tab) and the second factor's code is `QrPicture` (its meaning is "QR code for your authenticator app", never the secret). `AppWindows.attended` is read only by the away notices: other tabs count and a locked screen does not, and no part of signing in or its renewal depends on it. A page beside her panel now rebuilds when she docks on the other side. Stored layouts (`[oo.chat]` dock, width, float position and size; `table_density`) read as before. Her portrait and name, in the display face, are in the docked and full bar, and its tooltips keep the shortcut hints. A link whose address holds a user name is not opened: the address is shown. A menu closes on the next press.
- Outer Office takes caney's `ItemTable`, `SegmentedChoice` and `CommandLine`; a frame's divider drag no longer builds the sections, `pickFiles` with media types (`text/csv`) no longer throws on Windows, and `SplitPane` without a default goes back to its first size on Home.
- A table's keyboard place is a row, not a number: after a poll that brings a row above the marked one Enter still opens the marked row, Space still selects it, and Up, Down, Page Up, Page Down, Home and End show the row they reach, however far (10,000 rows). `OoDataTable` keeps its name and API and draws its header, rows, cards, cursor and keys with caney's `ItemTable`: 292 lines of the table went (header, row, card, the keys, the list) and 101 were written (the adapter and `address`), 191 fewer in all (1173 to 982), and `OoSegments` (60 lines) and `OoCommandLine` (107) are gone with their tests. A press with Ctrl (Cmd) or the middle button on a Mission, a Run or a Report opens its address in another tab, from the click. Measured with 10,000 rows in `flutter test` (the Dart VM, not a release build, so only the two against each other say anything; old table, then new, median of three): first draw 27 and 29 ms, End 4 ms (no key: nothing happened) and 30 ms (the last row is in view), an arrow held for 100 rows 981 and 1,391 ms (the old one never showed the row it had reached), the scroll bar pulled to the middle 8.8 and 15.6 s (a list of rows of their own heights builds the rows it passes, as it did before, and a row of the new table is a little dearer to build). Finding `the-data-table-s-cursor-is-a-place-not-a-row-after-a-poll-en` is closed.
- A choice out of a few (the Missions page's Cards and Table, a table's Compact and Comfortable, a record's format and the review of changes) is caney's `SegmentedChoice`: the same segments where they fit, a button with a menu where they do not. A command a person is to run (Account pools' "Needs a person") is caney's `CommandLine`: whole, selectable, with a button that says "Copied" or, when it could not, says what to do under it.
- Moneypenny's request for a tool is the package's card with allow once first (`PermissionLayout.onceFirst`): **Allow once** is the filled answer beside **Refuse**, under the question `Your agent asks to use a tool`, with the kind, the note and the time left. What the answers send, and what a message sent while a request waits does to it, are as before.
- Outer Office is on caney `624a63d` (the `deps` branch's `pub/` holds it): a copy asks the clipboard whether it holds the text (`copyText`), a section's entry can count what waits in it, a window that is refused says so in caney's words, and the window lower than 480 (a phone on its side) keeps the icon rail where its width would give the labelled one. Not taken: `WindowFullscreen` (the app asks for no full screen of a window), `ListDetail` and the sheet dialog, which wait for the owner's word. Every dialog the app opens in Moneypenny's own window opens there already, as her window is a `MaterialApp` with a `Navigator` of its own. No shortcut is `reserved`: Ctrl+K is left to a Run's terminal on purpose, and Moneypenny's chords are read from the keyboard itself, which a terminal does not stop.
- **What a program prints in a Run's terminal stays output:** it cannot read or write the clipboard, resize the terminal beyond its view, or send text of its choice to the Run as if a person had typed it.
- A copy that did not reach the clipboard says so: Outer Office asks caney's `copyText` whether the text is there (a browser may refuse it, and a window that is out has another document) and, when it is not, shows a notice "Not copied: …", leaves the text on screen and selects it (a read-only field with the focus, so Ctrl+C copies it) and says so under it; on a phone or a tablet, in the app or its browser, it says to press and hold. A value shown once, an API key, a new password, the second factor's recovery codes, a login command, the relay's one-time code and a page's address or public link, is never in the notice, a log or the notice's semantics; only an ID or the link of the page shown, which are no secret, are named in it. A copy that worked says "Copied …" where before the secret dialogs said nothing. All copies go through `copyToClipboard` (`lib/widgets/oo_copy.dart`).
- A section's entry in the rail, and **More** in a phone's bar for the sections under it, counts what waits for the person there: the items of the attention list, the one the bell counts, that open that section, current or not confirmed (a condition that has passed waits for nobody). When the gateway says it left items out of the list, a section counts the items listed.
- Outer Office is on guatiao `b9912d1b` (the Rust crates stay at `2e2de028`: `guatiao_serde` and `guatiao_channel` do not differ, `guatiao_intake` and the schema check only add the refusal's `keyword` and `limit`, and no byte of a frame differs). A form's refusal is worded from the keyword that refused and its limit, not from the library's English: "At most 64 characters", "Between 1 and 100 seconds" (the unit is the one the field's format names), "A multiple of 5 seconds", "One of: Alpha, b", "Repository is needed", a whole number, on or off; a pattern is never shown where the field's help says what it takes, and a keyword the app does not know keeps the library's sentence. The keyword comes from the native library the app's build hook compiles from the pinned checkout and the web module `tool/build_guatiao_wasm.dart` builds from it (a module built before `34ec57e7` carries none: rebuild it).
- A form's help, note and reason draw `` `code` `` as code, the same way the rest of the app does (`OoInline` through the form's `prose`); the notices, findings, reasons and details of the screens that show text another program wrote draw code the same way, and a notice (caney draws its text as it is) shows it without the backticks. A command a person is to run is a line to select and copy (`OoCommandLine`): Account pools' "Needs a person" says why and shows `ai6 pools add-login ...` as one.
- The preview (`OO_DEMO`) has a record of each kind a form opens, a secret provider (Bitwarden) holding a client secret, a role with a very long name and one kind with no record, and opens them for a change it does not save ("Roster changes are unavailable in preview"), so the review of changes and **As configuration** can be looked at. The preview also loads the forms' module when the page has one.
- `ai6 secret-trust forget-marks [--yes]` removes this Station's `sealing.marks` (and its lock) after a Registry restore made it refuse every sealed record. It refuses while the Registry shows the Station checking in, says what protection goes (no rollback, put-back key record or answered request is refused until the Station has read each record again after its next start) and asks for a yes at a terminal, or `--yes` without one. It writes `station.sealing_marks.forget.intent` to the Registry's audit log before it removes anything and `station.sealing_marks.forgotten` after; where the Registry cannot be written to it says so and leaves the marks. The restore steps in `docs/agents.md` use it.
- An Agent record takes `posted_only_to`: the Operation it is posted to alone. It resolves there and on the Operations under it, whatever clearance it holds and whatever another Operation's roster says, and on no other; an Operation's charge other than that one's cannot name it. The keeper that registering an Operation seeds (`<base>-<code>`) now carries it, so its `00` no longer resolves on another Operation whose ceiling is `00`. A keeper seeded before this keeps its record as it is and holds `00` wherever a ceiling allows: `ai6 config check` and the Station's check-in report it as `facts.charge.keeper_holds_elsewhere` (outside the `default` profile), naming `ai6ctl set agent AGENT posted_only_to=OPERATION`, which narrows it.
- Removing a passkey ends the sign-ins that passkey opened, on every gateway: a sign-in keeps which passkey opened it (`SignInFactor::credential`), and `DELETE /v1/user/passkeys/{id}` answers `ended: { opened, unknown, this_sign_in }` and audits `passkey.sign_ins_ended` with the counts. The sign-in the person removes it from ends too when that passkey opened it, and the Passkeys section of Outer Office says so before they confirm (`opened_this_sign_in` on the list). Sign-ins opened another way and API keys stay. A sign-in from before this change, or one that passed a passkey as one step of several, does not say which passkey it used: every such sign-in of that person ends, counted as `unknown`. A sign-in that finishes after its passkey is removed is refused and ended. The Registry's record of a passkey step gains an optional `credential` (`AccessTokenStore::revoke_passkey_logins`); a gateway of an earlier build refuses to read a sign-in record that carries it, so update every gateway before people sign in by passkey; `ai6 registry move-back` takes it out again, and those sign-ins go on.
- `ai6 registry brief [KEY [--settle --keep FILE]]` lists the stored briefs that do not read, shows one by the columns that do, and settles one named record: the stored values go to `FILE` first, then the Mission is filed as ended by hand (failed, or as it was when it had ended) with the reason and who, in one transaction with an audit entry `registry.brief_settled`, so its Runs, ledgers, reviews and handles stay and two Stations asking at once settle it once. `ai6 config check` names each (`unreadable brief KEY`). Nothing settles by itself (`BriefMendStore`, on files and on SQL).
- `[registry.limits.cables] keep_expired` (7 days by default, null keeps every one): storing a Cable removes, with its recipients and, while there is one, its copy for the way back, each Cable that expired more than that before the new one was sent, in one transaction on SQL and under the Registry's lock on files, except one that a Cable still kept replies to. A person loses the body and delivery states of a Cable a week after it expired, and a retry of the same request after that makes a new Cable. A Registry that has never removed one removes its old ones at the next Cable sent.

- Outer Office's record forms are on guatiao `a186ddb3`, and the code it kept for them is gone. A provider's settings (`settings-of:`, `flat-settings-of:`, `account-kind:`) are parts of the record's own form (`partFor`), drawn in place, and a choice list is asked per field (`choicesFor(slot)`); a time or size shows its unit from the field's format (`FormWords.textOf`). `lib/roster/provider_settings.dart` is 187 lines (416 before) and `record_editor.dart` about 1,200 (1,532); the new `lib/roster/provider_parts.dart` holds what is about providers. What a person gets: what was typed for each provider stays until the form closes, so switching a provider and back loses nothing; a secret the gateway holds back (`<redacted>`) shows as "Set; type to replace it", takes a new value and can be cleared (and kept again); a choice no longer offered shows as "X (not offered now)". A provider the Stations do not report, or that takes no settings, keeps its stored settings when saved. A stored `null` stays `null` unless the field says its record reads it as a word (`x-null-reads-as`); the old build wrote `none`. Provider settings of a route or handler sit behind the same "More settings" as the route. Nothing stored changes by opening and saving. The Rust crates stay on guatiao `2e2de028`: the revisions differ only in additions.

- Outer Office takes caney aab4a87: a Windows notice shows the app's own icon beside its name (`AppNotifier(appIcon:)`, the picture in the build's `data/flutter_assets`, none for a run from source), and the chat's + menu has **Paste**, which adds the picture the clipboard holds as the paste key does (`clipboardFiles`) and says so when it holds none.

- A Station can be marked stopped on purpose until a time, for a reason: `ai6ctl stations stopping NAME... [--all] [--for 15m] --reason TEXT` and `ai6ctl stations resuming NAME...`, or `PUT` and `DELETE /v1/user/stations/{id}/stopped`, under `station.configure` on the Station and audited (`station.stop`, `station.stop.clear`). Until the mark ends nobody is woken for the Station's silence: M files no dark-Station Report and `station_heal` refuses it, a charge lease that lapsed or a wake that was missed since its last check-in is not reported, no Report is filed for a verifying Mission on it, and the Missions it holds stay with it for `stop_keeps_work` (15 minutes) after their leases lapsed. Past that a Mission another Station could take goes to it, as when a Station is lost; one nobody else could take waits until the mark ends. Whatever else goes wrong on the Station is reported as always. `--all` marks the Stations that check in now and names those already silent. The mark ends at its time, when ended, or when the Station checks in after it was silent; a Station's last check-ins just after the call do not end it. It is shown on the board, in `ai6ctl stations` and in Outer Office's Stations page and Overview row as "stopped on purpose until ..., by ...: reason". `[registry.limits.stations]` gains `stop_usual` (15 minutes), `stop_longest` (2 hours; a longer time is refused naming it), `stop_keeps_work` (15 minutes; `none` for as long as the mark lasts) and `stop_text_bytes` (512). The SQL Registry keeps the marks in a table of its own (`ai6_rec_station_stops`, record schema `ai6_records_stops`): schema 4 is unchanged, nothing moves, and a database of an earlier build gets the empty table when it is opened; the file Registry keeps them in `stops/`. The board's Station gains an optional `stopped` field.
- Moneypenny's "Sources checked" row survives a gateway restart and shows on another device: each read of a source is a `source` entry of her conversation log. A conversation from before this says once that its sources were not kept. A source that named an Operation, a Mission, a Station or a compartment the person can no longer read shows as "a source you may no longer read", in the conversation and in its transcript.
- A Mission whose start fails `[scheduler] start_report_after` times in a row (default 8, about ten minutes) for the same reason, so that nothing but a person can end it (no harness on the Agent's `PATH`, a loadout that cannot be applied), is reported once to its Operation's charge and the person in a Report of kind `start_blocked` (a Watchdog Report in the Operation's scope, so it reaches the attention feed): the Mission, the reason, and what to do. The tries go on as before, and the Report closes when the Mission starts or leaves the queue. `0` files none. New setting; the Station record's `scheduler` table gains `start_report_after` (an older record without it reads as the default).
- `ai6ctl login --first-start` signs in as the account that runs a first-start gateway (loopback, no `[unex] station_token` of its own) on the same host, with no password: the account is the owner of the gateway's owner-only `station-token` file, and only that account (or root) can read it, who could already ask the gateway for the same token by hand. Without it a host with no PAM service file for the gateway refuses every password and nobody could sign in at all. Unix only. It asks `POST /v1/station/first-start-access-tokens`, which only a gateway that is a first start answers (on loopback, with none of `[unex]`'s token, keys, public origin and proxy secret named in the configuration, so a deployment behind a reverse proxy never does; any other answers `403` and `ai6ctl` says to use the password), whose token lasts what an ordinary sign-in's does (`access_token_ttl`, within `session_idle`), carries the step `first-start` and is audited as `access_token.first_start`.
- `POST /v1/station/access-tokens` takes no `ttl_seconds` and then issues the gateway's own `access_token_ttl`.
- `cargo run -p ai6 --features cli --example package -- DIR [--release]` lays a source build out as a package: the programs in `DIR/bin`, the provider libraries and the library of the host's own accounts in `DIR/lib/ai6`, where `ai6` and `universal-exports` look with no setting. A release archive has the same tree, so installing one is unpacking it. `docs/getting-started.md` uses it in place of copying files by hand.
- `universal-exports` says at a first start, before anybody signs in, when the host has no PAM service file for the host's own accounts (`coqui-access` in `/etc/pam.d`, `/usr/lib/pam.d` or `/usr/etc/pam.d`): PAM then checks passwords under `other`, which refuses everyone on most hosts. The notice names the file to make.
- Outer Office on Linux: a picture dropped on the message box or pasted (Ctrl+V and Shift+Insert, in the page and in Moneypenny's own window) and the notices of `[oo.notices]` work there as on Windows, on caney `c624db4` (GTK 3 over `dart:ffi`, and `org.freedesktop.Notifications` on the D-Bus session bus through the pure-Dart `dbus` package, new in the app's `pubspec.lock` and in the `deps` branch's `pub/`). A Linux desktop with no notification service on its session bus is `unavailable`, and the switch says so. The runner's application id is `Dev.Boriken.OuterOffice`, the name the notices carry. On X11 the runner draws with the engine's software renderer (Skia, no Impeller) unless `FLUTTER_LINUX_RENDERER` is set: the engine's OpenGL context was refused at the first window under Xvfb (`BadAccess` from GLX, release build, Mesa software GL), and with the software renderer Moneypenny's own window opened ten times in ten with a draft in it (no cost measured when idle, about a quarter of one core while the pointer moves over the page, at 1280 by 820). `FLUTTER_LINUX_RENDERER=opengl` keeps OpenGL, for a desktop whose driver gives the context; on Wayland the engine keeps it by default.
- Password checks have one bound for a gateway process, `[login] checks_most` (8 by default; each check takes the memory its hash names, 19 MiB for the default Argon2id), read live. A sign-in, a password at a second step, a second-factor code and the making of an account's password each take a place while they hash. A check that finds none within `checks_wait` seconds (2) is refused as busy: 503, `reason` `unavailable`, `Retry-After`; it is not counted as a failed try and reads the same for a known and an unknown name. `checks_kept` (2) places are never taken by a stranger, so the owner's browser with a device mark still signs in during a flood. Before, about twenty checks at once ended a 512 MB gateway.
- Every refusal of a sign-in names its `reason` beside its status and text, as a JSON body `{"error", "reason"}`: `failed` (a wrong password, a wrong code, an unknown name and somebody else's credential read alike), `ended` (the waiting sign-in is gone, said only to a request that names a token), `not_offered`, `too_many_attempts` and `unavailable`, the words of the shared `Refusal`. Outer Office reads them already and keeps reading the status of an older gateway.
- A change of several records is one write on the Registry (`factor_mutate`: one transaction in SQL, one hold of the lock on the files), so gateways sharing it each decide from what the other left.
- Sign-in tries are counted by the kit's throttle, shared by every gateway through the Registry. A try is counted against its address (and an IPv6 /48 network), the account from everywhere and the address at that account; an account's failures from anywhere slow each try at it; and a try that signs somebody in, or that nobody could judge (the directory, a provider or the Registry did not answer), is taken back, so an outage uses up nobody's tries. A held-off person is told how long to wait, the same whether the name exists or not. A complete browser sign-in sets the cookie `__Secure-ai6_device`, bound to the person, which gives that browser a budget of its own and is never a factor or a session; a password change, a removed account and every sign-in ended at once drop it. `[login]` gains `window`, `per_account`, `per_network`, `per_account_all`, `per_device`, `per_unknown`, `slow_after`, `slow`, `slow_most`, `refusal`, `per_person`, `per_person_day`, `day`, `held_most`, `records_most` and `device_days`. An administrator's unlock: `POST /v1/user/accounts/{name}/unlock` (`account.manage`, audited `account.unlock`), `ai6ctl accounts unlock NAME` (also the name of a person of the directory who has no account here) and an Unlock button on the account in Outer Office. `ai6ctl login` says how long a person held off waits. A held-off person is told when their own limit clears (their address, their own device, an account held off for how it was tried) and the whole window after a count that holds other people's tries; an unlock the Registry could not take answers `503` and is audited `account.unlock.failed`.
- `ai6 registry move` (`SqlOptions::move_rows`) moves the rows of an earlier SQL Registry and roster into this build's tables from wherever it runs. A start does it by itself beside the database; one far from it (a statement takes over 5 ms) leaves a move of over a minute to another process and waits up to an hour for it.
- `ai6 registry move-back` (`SqlOptions::move_back`) gives a SQL Registry and roster back to the build that ran on it before this one, with what was written since. It refuses while a Station checked in within the last minute.
- `RunStore::find_runs` takes a `RunQuery` (an Operation, Missions, provider ids, open, unsettled, since a time, each Mission's latest) and `run_counts` counts each Mission's Runs. The gateway's board, Mission page and search and the charges ask for the Runs they show; they read every Run before.
- A pool's `strategy` and an Agent's `balance` take one name, as before, or a list applied in order, each settling the ties the ones before it left: `strategy = ["priority", "headroom"]` is the highest priority and, among equals, the account with the most quota left. A strategy named twice, and a `round_robin` that is neither alone nor last, are refused. The pool and Agent forms in Outer Office draw the list as chips added in order, and one choice is still stored as its bare name. In the API, `AccountPool::balancing` answers a slice, `Agent.balance` is a `Vec<RouteBalance>` (`Agent::strategies`), and `choose_route` and `choose_account` take a slice; `OneOrInOrder` and `check_strategies` are new.
- An Operation's `repository` setting: the `https` or `ssh` address the deliverable probes and `repo_ref` read, checked when written (no password or token, and a user only in an `ssh` address, refused without repeating it) and winning over the first repository Source's page. It is not inherited, as `path` is not. Where an Operation has a `path` and no address, `ai6 config check` (a notice), `ai6ctl describe operation` (`REPOSITORY`) and the board's Station entries (`repository_notes`, from the new check-in key of the same name) say its branches cannot be checked, and show the checkout's `origin`, redacted, as a suggestion to confirm; that is the only place `origin` is read, and nothing uses it. The Operation's page in Outer Office shows the same words, which also say when running work is not checkpointed for want of an address. **An older build refuses a record that carries `repository`** (an unknown key): deploy this build to every Station before writing the key, and a Station on an older build ignores the new check-in key.
- Outer Office, in a browser and on Windows: notices while no window of the app is looked at, one for a step that waits for the person's approval (green ink) and one for Moneypenny having answered, each off until the person turns it on in `[oo.notices]` (`approvals`, `answers`). The browser or Windows is asked in the click that saves a first kind on, never at start. A notice names the kind and the count, never a request, an Operation or a message; there is one per kind, replaced and not stacked, withdrawn when the person is back, when the request is settled elsewhere and at sign-out, and a click opens the request list or the conversation. The choice is kept in the person's `[oo]` record and the permission per device; a refusal is said beside the switch. Two tabs of one browser share a notice (one tag); the browser and the Windows app are two devices.

- The agent sources page lists an `[oo.agents]` value outside policy `default` as "Outside policy default", one row each with its key, value, the rule it is judged by (the layer and the policy) and a note of what the value does, the same row the settings pages use, and no longer as "Loosened by your deployment". Outer Office's other sentences say what a value does (past a ceiling, different from its default) and do not call it looser; the gateway's own `weakenings` fields are read as before until they are renamed on both sides.

### Fixed

- A change of a charge's record is worked out before the database's turn is taken, so a Station far from the
  database no longer makes every other writer wait for it.
- A Mission that waits for a long reason, such as several routes with no room, has that reason on its timeline,
  cut to fit; the event was dropped before.
- **A Station far from the database no longer holds the others up when it checks in.** It held every other write of the Registry
  until its whole record had arrived, and the gateway could drop its links to the Stations meanwhile.
- **A Mission run by Codex, or by any Agent Client Protocol agent, has its final report.** These only say that a turn is over, so the Mission ended with no final report, waited for a check nobody could make, and a review by such an Agent was never read. The last message the Agent streamed is now its report.
- Outer Office: Tab no longer goes round between the looks on the Appearance page and a control beside them (caney `c7c7ff9f`).
- **M leaves a charge that waits for an account's limit alone:** the wait was taken for a missed wake, and M restarted the charge
  as the limit ended.
- **The log of a Station's node is read on Windows too.** `station_logs` and `ai6ctl stations logs` with `node` refused it there.
- **A deleted Mission leaves the board at once:** the Run of a Mission deleted soon after it ended could stay listed until the
  gateway next read all its Runs.
- **An Antigravity turn that ends on a used-up allowance is a limit,** not a finished turn: the account rests for the wait the notice
  names and the work goes to another account or waits.
- **Revoking a renewed Station's old certificate no longer drops its node link:** the node signs its record again as soon as the
  new certificate is there, instead of after the old one is refused.
- **A standing Mission resumed without its Run's record files its outcome:** the Run opened then records the window it answers.
- **M's repair of a Station whose host it cannot reach ends with a Report.** The attempt stopped with no end in the audit log and
  nobody was told that the Station was still dark; an unread log no longer keeps M from the restart either.
- **A charge keeps its conversation when its Station restarts.** On an account whose login AI6 holds, the Station removed the
  charge's home at its first check-in, so Claude Code and Codex found no conversation to go on with and began a new one.
- **A full five-hour Codex limit no longer takes the account out until the week's end.** Every limit of a refused account was
  read as used up, so charges and Runs waited for the weekly reset; now they wait only for the limit that is full.
- **On Windows a host's own service restarts itself after it installed or rolled back a release.** The delayed restart was
  written in quotes the command shell does not read, so a task name with a space was refused and the former service went on.
- **A Station's node links to Universal Exports by `[unex] url` alone.** It asked for a `station_token` too, so the node of a
  Station that does not publish could not be reached through the gateway, and its log did not say why.
- **The Station's log names an ambient credential of a Theater once,** not at every look at the Theater: again only when it is found anew.
- **Removing an account removes the key typed for it.** The key a person typed into **Add account** stayed in the Vault, named by
  nothing.
- **An answer in the chat keeps its paragraph breaks** when the harness sends the break as a piece of its own.
- **A renewed login is kept though its file names its account differently or not at all.** The Station threw the renewed copy away
  and kept the used-up one, so the account had to be signed in to again.
- **Saving a configuration record checks its policy once,** not once for each charge and each rule.
- **A change a person makes is audited though their connection ends while it is stored.** The gateway carries a write through to its end.
- **A required MCP server that is away for a moment no longer ends a Mission.** It is asked again, and then the start or resume is tried again later with the reason shown.
- **A refused setting of a secret provider is named in the Station's log,** without its value.
- **A charge is told of a Mission's branch that was not pushed:** the look at the deliverable says where it is in the Operation's checkout.
- **A Mission is not held for a file its report only mentions:** `added` before a bare file name is no promise of a file; one with its folder still is.
- **A waiting Mission that names its Agent says what holds that Agent back,** and no longer lists every other Agent of the Operation before the reason.
- **A harness on a Theater with no runner starts.** The detached wrapper's marker is no longer part of the harness's first line, so an `acp` Agent's first answer is read there.
- **A first-start sign-in that the gateway refuses names the way in.** Where the shared Station token is not accepted, `ai6ctl login --first-start` says to sign in with `ai6ctl login --name NAME` and the host password of the account that runs the gateway.
- **A long press in a dialog selects nothing of the page behind it.** While a dialog, a sheet or a menu is open over a page of Outer Office, the page's text is not selected, by a press, a drag or Select all.

- **M acts on its own Station's host and Theaters, and on a node behind another node.** The first asked its own node, which a Station without one does not have; the second was refused where the Station that manages it reaches it.
- **A Run's chat draws each answer once.** An answer that the harness repeats when its turn ends was shown a second time, without its formatting.
- **A gateway's first start reads a pages key kept as 32 raw bytes.** On loopback with no `[unex] station_token`, a `.key` that an earlier release left stopped the start with `stream did not contain valid UTF-8`; it is used as it is, as at every other start.
- **A Mission that is being closed is no longer reported as held with no live Run.** The log line and the `orphaned-claim` item came for one whose Run had just ended while its safe house was being finished; its claim was never lost.
- **A question a person wrote on waits for an answer.** A request a person sent back or wrote on, and nobody answered, is parked at its expiry with that as the reason, where its recommendation could be enacted or it was asked again. A request re-armed is back with the person.
- **What a person rejected stands until a person opens the Report.** A question a charge asks again of that Report is parked at its expiry whatever it asks for, and shows who rejected the last one, when and their note, on the Green Ink page, on the Report, in `ai6ctl green-ink list` (`REJECTED_BEFORE`) and to the charge.
- **A question whose Report was opened again leaves the inbox.** It is listed as expired with the reason, and re-arming it says that it is over.
- **What an expiry does and its audit entry are written together,** so neither stands without the other; a renewal of a Sleeper's Mission is audited before it is made, by the gateway and by `ai6 sleeper renew`, and its entry names the Mission it replaces.
- **A Sleeper's window that is told comments of its issue is marked exposed before its credentials are issued.** A comment that was stored without its text no longer takes the place of one to tell, and an author's name stands with their words, as data.
- **An Operation's timeline does not name the Operation above it** in why a Mission waits for a subtree cap: it says that one above has no room or has spent its day, and the Station's log names it with the figures.
- **Universal Exports builds on its own again** (`cargo build -p universal-exports`), without the Station's Cable tools.
- **What a charge said of a question goes with its Report** when the Report is removed, two questions of one Report in the same second are two, and a charge at `desk` clearance opens no Report again.
- **The `git` safe house pushes the objects it looked at.** A push, a replay, a trial's clone and the list of unpushed commits read them from a directory of the Station's own, so nothing that changes in the checkout meanwhile is sent. Where the Station's temporary directory is on another file system than the checkout small files are copied, at most `copy_bytes` (new, 4 GiB) for one push; past it the work stays where it is and the error names the setting.
- **A trial's clone holds only what its checkout may borrow.** One whose checkout borrows objects from a repository of another address, not named in `alternates`, is refused, as a push from it is.
- **A checkout is read by its own git directory.** One whose `.git` or `commondir` leads to another checkout's is refused, naming it, and the git directory of a checkout worked on in place is found once, when the Mission starts. Who commits is read from the repository's configuration as data.
- **A link among the Git LFS files a repository keeps is refused** by a checkpoint and a new copy, at any depth, naming it.
- **A list of models that could not be read is not an empty one.** When a harness answers and its list of models does not come, or holds only entries that cannot be read, the account keeps the models found before, and says why when there were none; it showed no models.
- **An overlay's env script may print `{}`**, which sets nothing; it was refused.
- **A Mission whose verifying Run has a lost one after it is listed for its charge.** `operation_missions` left it out, though the charge could decide it.
- **An Operation's retention keeps the Mission of a standing Sleeper.** It was deleted once it was old enough, and the Sleeper then started nothing. The pass and `ai6ctl missions purge` name what they kept; a disabled Sleeper's goes like any other, and a person may still delete one.
- **A short answer through the `acp` handler is read as it is written.** It came in one piece at the end of the turn: text was delivered only at 64 KiB (`text_flush_bytes`). It is now also delivered half a second after the first of it arrives, the new setting `text_flush_ms` of the handler (`0`: each piece as it comes). A long answer is that many more rows of Moneypenny's log and of the Run ledger, at most two a second. A secret that lies across two of those pieces is still taken out of both.
- **A refused `ai6ctl login --first-start` says whose token it sent.** Against the gateway of a second install it answered a bare `401`; it now names the token file it read, and `AI6_CONFIG` as the way to name another install's `ai6.cfg`.
- **A power loss no longer leaves half of a Station's file.** The addresses of its peers, the certificates it was known by, a runner's settings and Runs, and the history of the installed releases are written to the disk before they take the place of the old file, and are readable by their owner alone. A Run whose `run.json` does not read is named in the runner's log, where it was skipped without a word, and an error about the Mission store or the runner's settings names the file.
- **A command that only shows something no longer moves the database.** `ai6 quarantine list`, `ai6 sleeper list`, `ai6 pools list`, `ai6 registry brief`, `ai6 peer` and `ai6 theater repair` run from a newer build moved the Registry's tables to that build's schema, and the Stations of the build before it were then refused. They now make and move nothing: they read what an older schema holds in the same place, and otherwise stop and name `ai6 registry move`, which moves it.
- A Station that is no longer Headquarters stops reporting a tracker's failed write check (`source-write`), which it kept saying until it was restarted.
- **A charge probes and decides the Run that is verifying.** `deliverable_probe`, `verify_mission` and `redispatch` took the Mission's latest Run, so a later one that was lost kept its charge from deciding the work. They now pick the Run as a person's verdict does, and take an optional `run`; a Run that is not verifying, or is another Mission's, is refused.
- **A Sleeper's window that no Station takes says why.** The reason is kept with the queued brief and is the last window's reason in the list, in `ai6ctl sleeper list` (`LAST_REASON`) and on the Sleepers page, and why the next window has not fired; it was on the timeline alone, and the window read `new` or "the last run was in flight".
- **A Sleeper whose standing Mission was deleted says so.** Its list entry, authorizing it, running it now and its windows name the deleted Mission; they said the window had fired, or nothing. Authorizing it again starts nothing; the new act `renew` (`ai6ctl sleeper renew`, `ai6 sleeper renew`, "Start a new Mission" on the Sleepers page) gives it a new Mission, is audited, and keeps the deleted one's record.
- **Missions that fail to start together do not come back together.** Each adds up to `[scheduler] retry_spread_permille` (500) of the wait to it, a provider's limit that says when it lifts is waited for, and a restart of the Station keeps the wait and the count of failures.
- **Outer Office on a desktop asks only for a passkey of the gateway's own site**, its host or a domain above it, as a browser does.
- **A chat stays where you read it when its window or panel changes size.** In Outer Office, Moneypenny's chat and an attached Run stay at their end if you were there, and keep the message you were reading in view if you had scrolled up.
- **A Run's window no longer names the Run in its title while your account is refused.**
- **The Expired tab says when the rejected list could not be read.** It said nothing, or that no step had expired.
- **An Operation that refuses you keeps no rows on screen, even when the other reads fail.** Outer Office showed its old held briefs, proposals and green ink requests until another Operation answered.
- **A Claude Code Run that was resumed no longer ends early.** A turn Claude Code began by itself was taken for the end of the prompt that was sent, and the Run ended with that turn's text as its result.
- **An attached Run counts tools used, not sources checked.** Its row of tool calls is headed "Tools used (N)", since a call may have failed; Moneypenny's chat still says "Sources checked" for the reads that answered.
- **A list of green ink says what it left out.** The inbox and the Expired tab show Universal Exports' note above a list that leaves out stored records it cannot read.
- **A reviewer on a replaced author's model is not chosen.** A review now keeps the model each iteration was put up from, and an Agent on any of them is off the panel and the arbiter's place, as one on the current author's model was already; the reason a review waits with names the model. Reviews opened before are judged as they were.
- **A notice that a Report is open again is not lost.** When an Operation's charge could not be told (it has no grant to receive Cables, or the Registry did not take the notice), the warning only named an unavailable target. It now names the Report and the cause, the Headquarters Station is degraded (`report-notice`) while it lasts, and the notice is sent again every `[sources] retry_untold_every` until it arrives, once, also after a restart or a change of Headquarters.
- **A charge is not offered tools that always refuse it.** `request_approval`, `ask_person`, `check_approval` and `approval_reply` need a Mission, which a charge's Run does not have; they are no longer in its list or its instructions, and `propose_mission` is left out for M's and a Station's charge. A call by name is refused as before.
- **A refused account keeps nothing on screen.** When Universal Exports answers `403` to the profile, Outer Office drops what it had read and shows that the account has no access, until the profile is read again.
- **A standing Mission is told every comment on its issue.** When more had come since its last finished window than one window is shown (`[sources] replies_read`, 10), the older ones were never told. A window now gets the oldest first and how many more wait, and the next one goes on from there.
- **A standing Mission's new window no longer gets the outcome of the window before.** When the Station that took a window went away before its Run began, the window was filed as the last one had ended and never ran; it is queued again.
- **Refused Kerberos tickets hold nobody off from another way in.** They are counted by address in a count of their own, so a second step or a passkey from that address goes on.
- **A renewed certificate needs no restart for single sign-on.** The gateway reads the file `[unex.negotiate] binding_certificate` names again when it changes, and keeps the last good certificate while the file cannot be read.
- **A renewed token keeps the lifetime it was asked for.** One asked for with `ttl_seconds` gets that again at each renewal, where it got `access_token_ttl`; that of `ai6ctl --negotiate` stays a minute.
- **A ticket for a sign-in that is over is told so.** `POST /v1/auth/negotiate` with a `pending` that names no sign-in under way answers `401` with reason `ended` and does not look at the ticket.
- **A Station's sign says what its word says.** Outer Office showed a healthy Station's tick beside the word "Degraded" in a Station's header, card and list row. Sign, colour and word now come from one place: a tick (Online), a warning (Degraded), a stop sign (Stopped on purpose) or a broken link (Dark), also on Overview, which now names a degraded Station. A Station stopped on purpose is no longer called Dark in its header. A Theater's chip is red when the Theater cannot be reached and amber when its requirements are not met.
- **Overview counts Stations by their state.** The Stations tile names each state that a Station is in, in its colour (`1 online · 1 degraded · 1 stopped · 1 dark`), and the list has a filter for each of those besides All. It counted a degraded Station as online and a stopped one as dark.
- **A Station on Overview shows its name and state whole.** The state stands on a line under the name, as an Operation's does, where both were cut short on one line.
- **An account that needs a person no longer has a green check.** On an Agent's **Routes and quota** it has a warning sign and says why, also while it is limited; on Account Pools its sign has the warning's colour, and a limited one's the colour of a fault.
- **Search text stands level with its icon.** In Outer Office's search fields on Overview, Runs and above a table, the typed text and the hint stood above the magnifier, by 8 pixels at the normal text size. They and a form's settings filter are now one field.
- **Resizing a window no longer paints Outer Office's wallpaper again at every size**, which at 3840x2160 took frames of over 33 ms on the sign-in page. The drawing is made into a picture for each theme and pixel density, which is scaled while the window changes size, and made again only when the window has outgrown it and stands still.
- **An Antigravity Run calls only the MCP servers it was given**, whatever the settings of the user it runs as say.
- **Outer Office settings that cannot be read at all no longer stop their person.** A stored record that is no JSON object answered `500`, and the next save replaced it. Its defaults are in force now, and every save keeps its text in the record as `unread_record`.
- **What a Run leaves in its checkout is read with limits.**
- **A turn cut off by a gateway restart says so.** A note made while Moneypenny was answering, such as a Station's `Risk status`, hid the line `The gateway restarted during this turn.`, and the conversation came back with the question unanswered and no reason. A note an earlier version kept is read as before.
- **A setting another version saved costs that setting, not all of them.** After going back to an older gateway, a person's Outer Office settings could not be read at all (a `500`) when the newer one had stored a key or a value the older one did not know. The rest is now in force, that key is at its default and is kept in the record until the version that knows it is back. Outer Office reads the gateway's answer and its public `ai6.cfg` the same way.
- **One Run's slow ledger write holds up no other Run.** Against a distant Registry every write of a Run ledger, and every look at the homes of harness logins, kept every other Run's events, prompts and hand-overs waiting. Each ledger and each home now waits only for itself; a ledger write the Registry refuses at the Run's end is kept for the next one, where its lines were dropped.
- **A Run whose harness answers nothing at once costs no processor time.** Antigravity's handler answered an empty read without waiting once its agy had ended or a restricted Run was stopped, and the Station's and the field runner's pumps asked again at once, so each such Run held a core. It now takes the wait it was given, and the pumps wait out any handler that does not.
- A Mission's page that waits on green ink shows the request first: the Operation picker, filters and heading of the Green Ink page no longer stand above it, and on a phone the tabs under it are whole while the page scrolls.
- Code, identifiers and commands are drawn in the bundled Source Code Pro on every platform; in a browser they fell back to the font of the text around them.
- An open Run that waits for a signature tells a person who may not sign that somebody with the right to decide has to, instead of "Its request could not be read" with a **Try again** that could not help. A read that failed keeps it.
- In Outer Office a character that renders as nothing, such as a right-to-left override or a zero-width space, is told (`<U+202E>`) wherever an Agent's words of a request or a proposal are drawn: a green ink request's title, target and options, the dialogs that sign, refuse, rework and re-arm it, the Runs rows, Mission proposals and the Timeline. Titles and dialogs drew a target as it was written, so what a person signed could read as another name.
- In Outer Office two quick presses on **Review and sign…** open one dialog, and two on **Approve** or **Reject** send one decision. The second press could come before the button was drawn off and sent the decision again.
- A Mission's page that waits on green ink scrolls as a whole on a phone or in a short window, with the request drawn in full; it overflowed a phone of 420 by 844.
- Opening a Run from the bell, Overview, search, a Mission, the Timeline or **Open it** no longer narrows the Runs list to the Run's Operation: the list stays as the person had it, and the Run is shown open even when the list does not hold it. An address that names an Operation and no Run filters as before.
- A line of names and values in Outer Office, such as "Agent quill · Mission release-2-4", breaks after a dot, never before one.
- Outer Office's Runs table, its Operation filter and its search show and find an Operation by its name, as the group rows do; they showed and matched the ID.
- In the reason of a green ink request, a word after "branch" is linked as a branch only when its name holds a `/`, a `_` or letters with digits. "Pushing this branch starts the public build" linked `starts`, and every other use of the word, to a branch page that does not exist. A branch with a plain name, such as `main`, links when written as `refs/heads/main`.
- **A charge whose every route is out at a limit waits for the end the accounts name, and does not ask again every few minutes.** A turn that ended on a limit now marks the account it ran on (the provider's `resets_at` when its event carries one, else the Operation's `limit_fallback_secs` after the database's clock; a time written only in a provider's words has no zone and is not read). With every route of the Agent out, the charge waits until the earliest end by the Registry's clock, wakes sooner when a route or account is added or changed, a limit is lifted or moved, or a person asks again, and asks nothing of the service meanwhile; a person's wake that was already waiting does not end the wait. One item for a person (`charge-limit`) says which account, until when and what waits meanwhile. A failure that is no limit keeps the doubling wait.
- A credential a schema marks inside a list of an account's settings is found: redaction, the move into a sealed secret and the report of literal fields walk by one function (`SecretBearing`) that follows lists, and `set_at` takes a position in one.
- A credential written as a value in the settings of a provider a record chose (`secret_provider`, an Operation's Source, a Theater's transport, an Agent's handler) is a reported policy finding (`records.inline_credentials`) naming the record and the setting, never the text. The move into a sealed secret on write is not made for these records (see `docs/configuration.md`).
- A login's renewal lease and the wait after a failed renewal are judged by the Registry's clock on SQLite and PostgreSQL, not the Station's, so a Station ten minutes ahead or behind keeps its leases as long as intended.
- A Station no longer keeps a small process beside it for every program it started. The one that ends a program when the Station dies now ends itself once nothing of that program is left (agentic-host c600df5). 500 short commands in a container left more than 2,300 of them, 4.9 GB, until the Station ended; they leave none. A Station killed outright still takes its harnesses, commands and their children with it.
- A Station far from its database asks for its start in far fewer statements. The SQL configuration provider reads the revision and every family in one statement (29 before, one snapshot now: a write can no longer land between the revision and the rows), a family read for an administrator or a check is one statement, the accounts of the pools are declared in one transaction that writes only an account whose profile from this Station differs (a restart with the same configuration writes none), and the documents the nodes answer by are read in one statement instead of four. `SqlDatabases::statements`, `transactions` and `statements_at` count what a program asked; `FactorStore::factor_documents_of` and `AccountStore::declare_accounts` take several at once (the defaults ask one by one). The audit records a start writes for its findings are one transaction (`AuditStore::record_audits`), a Station that starts again with the sealing key it published writes none (its identity signs the key anew each time and the signatures differ, though each proves the same key; a stored signature that no longer proves it is written over), the Station's certificate record is read once where finding the certificate read it twice, the revocations are read with one prefix read (`SealedStore::sealed_values_with_prefix`) instead of every sealed value and then each revocation, and the two markers of the loadout step are read in one statement (`SourceStore::source_cursors_of`). Measured against PostgreSQL behind 140 ms each way, three runs each: `ai6 config check` 38.3 to 39.0 s before and 20.4 to 20.6 s now (77 statements, 46), a first start 106 s and 36 s (207, 66), a start with nothing changed 67 s and 27 s (127, 50). What is left is the library's: each statement of a record costs two round trips and each schema asks for itself.
- What a start writes together keeps nothing out for one entry that is refused: the audit records of its findings and the accounts of its pools are then written one by one, and each that cannot be is logged by itself.
- **Behaviour change: a revocation that cannot be read stops every use of sealed secrets until it reads.** Which certificate it ends is not known, so nothing is trusted past it; before, one use in each refresh interval (5 seconds) was refused and the others passed, and on the file Registry it was left out with a warning. The refusal names the record and the command that ends it (`ai6 secret-trust revoke --root KEY --subject SUBJECT --serial N --publish`, which now replaces a record that does not read); it is logged once, and the Station reports itself degraded (`revocation`), so it is an item for a person. The other revocations are still taken, and a sealed value that is no revocation stops none of it any more. A Registry that does not answer is another matter and stays as it was: said once in each interval, and what was read before holds.
- Claude Code, Codex and Antigravity CLI say themselves which clearance they can hold a Run to, where the built-in answer said any. Antigravity CLI keeps its edit tools at every clearance, so it says that it cannot be held to reading: a charge on it whose profile takes neither `write` nor `exec` is opened with no command tool, and the audit no longer says that its writing was held.
- The gateway holds back a credential that is in a list of a provider's settings: every text of a provider that no host reports, and what a schema marks in the entries of a list. A read gave them in clear, where the texts beside the list were `<redacted>`. A save puts a held text back at its own place, the keys that lead to it and in a list its position: two settings of one name in two tables both got the text of the first. A list whose length or more than one entry was changed keeps the placeholder for its held texts and is refused, since it does not say which text was whose: type them again.
- Audit, Reports and the access rules of Outer Office are searched and sorted by the names of all their people: a name is asked for when a search or a sort reads it, not only when its row is drawn, and the list follows when the names arrive. A link that searches the audit by a name showed no record.
- Outer Office is on guatiao `b9912d1b`, which mends a loss of data: a held path in the middle of a list that has values moved the entries after it, and a boolean, a choice, a list, a map, a group or a union held whole looked empty. A typed number past its `minimum` or `maximum` comes through `FormWords.invalid` with its field (`atLeast` and `atMost` are gone), so the form words it like every other refusal: "Between 1 and 100 seconds.", "At least 1 byte.".
- Outer Office's data tables keep the narrowed and sorted list until the rows, the route (search, filters, sort) or the columns change, so a key on the list and a poll that brings the same rows narrow nothing again (at 10,000 rows each key on the list narrowed twice, 20,000 text reads and about 190,000 sort-key reads, and now narrows none), and a sort reads each row's key once, not at every comparison (10,000 reads for 10,000 rows, not about 316,000). Rows are not drawn at a fixed extent: a row grows with its cells, so the list is left as it is.
- Outer Office decodes a picture of the conversation at the size of its thumbnail: a 12-megapixel picture kept 48 MB decoded for a thumbnail of 64, and keeps 88 KB. The picture opened full size is read as before.
- A command Outer Office shows to be run wraps between its words and never inside a flag (`--` at the end of one line, `handler` at the start of the next), and what a person selects is the command as it is written.
- A card of a narrow list draws no label for a field with nothing in it (Timeline's "By"); the panels "Scorecards" and "Models by account" keep the page's side margin at every width; Timeline's "Filter by Mission" has a row of its own below 440 px and is not cut; and an account's limit that has passed says "Limit ended 1 d ago", not "Limited, back 1 d ago" (the icon follows).
- **As configuration** leaves out a value the gateway keeps back (`<redacted>`) and names it under the text, for a provider's settings too, which the record's schema does not mark.
- A finished brief read from a SQL Registry (`filed_brief`, `filed_briefs`, `search_briefs`) carries the provenance it came with, as the file Registry answers it, so a finished Mission shows its origin, a Sleeper's or a panel review's Missions are told apart and the gateway's documents show who asked.
- A limit with no reset of its own, a named reset the Station's clock calls past and the horizon a reset is cut to are added to the clock the limits are judged by (`AccountStore::limit_account_for`): the database's on SQL, the Station's on files. A Station whose clock is ten minutes ahead no longer keeps an account out ten minutes too long for every Station. A login's renewal lease and `next_try` still use the Station's clock.
- `[registry.limits.accounts] claims` says that it bounds a Registry of files only; a database keeps every claim as a seat.

- Outer Office, what the pictures of batch 94 showed: **As configuration** says under the text what it left out (`Left out: session (hidden)`), in the dialog and in the review of changes, and the copy is still only the text. In **Review changes** the chosen one of Changes and As configuration is drawn chosen, as a segmented control that the keyboard reaches and a screen reader names, like the format choice beside it; the Missions page's Cards and Table and a table's Compact and Comfortable are the same piece (`OoSegments`) and are named too. The Agents, Account pools and Sleepers pages had **Add filter** twice, one beside the Operation picker and one beside the search; a table has one, its own menu now listing the page's fields (`OoDataTable.fieldChoices`) beside its facets. A filter saved in a link or in the person's preferences reads and narrows as before. A `backtick` in an empty state's text, a vetting finding and a settings notice is drawn as code and read without the backticks (`OoInline`); the forms' help texts stay as they were, because guatiao_flutter draws them as plain text (a finding is filed in guatiao's store).
- A bootstrap file that sets only the listener (`[unex] listen`, so a second install can have a port of its own) no longer turns the provider into the read-only directory that seeds nothing: with no `[provider] location` and no family file in the file's directory (nor in `stations/<id>/`), the provider is `ai6.db` beside it, as with no file at all, and the Registry follows it unless a file Registry is already in the state directory. A directory that holds records stays the provider, as it was, and so does a file that names a provider. The gateway and the Station read the one `[unex] listen`, so they find each other on it. Where something in the directory may be meant as a record (another suffix or capitals, a folder, a link that leads nowhere, what cannot be read, a table of the file that AI6 does not know, a misspelt `[provider]`, a `[provider] password` with no location), the directory stays the provider as before, and the start of either program and `ai6 config check` say what is in doubt.
- On a host with no PAM service file `coqui-access` (a stock Fedora), the gateway checks the host's accounts under the host's own `login` (or `system-auth`) service and says so, where PAM used to check under `other` and refuse every password; with neither, the start prints the exact command to run as root.
- `settings_reference` writes the table of `[assistant.own_agent]` into `docs/assistant.md`, which had it by hand, and a test fails for any table of settings that has no generated table in a doc and no reason on its list.
- The history of a record (`GET /v1/user/resources/{kind}/{key}/history`) hides what a provider's schema marks as a credential, whatever the setting is called; it went by the setting's name alone.
- A Station far from its database waits for the pool accounts as long as for one question, and a placement asks once for all the Agents it compares instead of once for each.
- The gateway no longer gives back a credential written as a value in a provider's own settings: a secret provider's (Bitwarden's session, master password and client secret), a Source's, a Theater's transport's, an Agent's `handler_settings`. Every read of a record shows a setting the provider's schema marks `x-sensitive` as `<redacted>`, as an account's key in a pool already was (every text, of a provider no Station reports), and a write that sends `<redacted>` back keeps what is stored for the same provider at the same place, never for another provider or record. A `session` is hidden in the versions kept too.
- Outer Office: **As configuration**, in the review of a change and in its own dialog, leaves out every secret, also one below the first level and one of a provider's settings. It showed, and copied, one typed for a secret provider or a Source.
- Outer Office keeps the stored settings of a Source whose provider no Station reports (a library nobody loaded): an Operation opened, changed in another field and saved lost them (for example `repo`). They are written back as they were, with the keys its provider does not name, as the settings of an Agent, a Theater, a secret provider and a pool's account already were. A Source's own settings are drawn, edited and saved in an entry of an Operation's `sources` whatever the entry's name holds (a dot, a space, a quote), on guatiao `a186ddb3`. Every path the app names to the form (the secrets the gateway holds back, the secret a review of changes hides) is written as the form writes it, `sources[github]` for a map's entry, so a secret typed into an entry named `my repo` or `a.b` is hidden in the review of changes, as one in a group already was.
- A review's working directory and the private home of a look at the models are kept under the Station's own state directory (`reviews`, `models-home`) instead of the shared temporary directory, where a Station that stopped before a review ended left them; the library's tests no longer leave `ai6-review-*` and `ai6-models-*` folders behind.
- A start with no configuration says once, in plain words, that secrets and sealing are not set up and what to do, in place of a log line for each state that follows from it (secret requests refused, no root pinned, this Station not certified, no replay floors for a node with no Registry, the node's record or grants that could not be read every 30 seconds). The Station also says once, not at every check-in, that it keeps no charge (its own or M's), and why the node cannot open its trust roots; it says either again when that changes. Only the log is shorter: a policy profile, the audit and the Station's status are told of a missing root and certificate as before, and a node that had a Registry and has none now goes on saying so. A configured deployment gets every line it got.
- `cargo run -p ai6 --features cli --example package` refuses a package whose terminal providers do not suit a handler of the host (no `pty` for a terminal handler, no `pipe` for a JSON handler), naming what is missing, instead of laying out a package no Run can start from.
- `GET /v1/sleepers` and Outer Office's Sleepers page say which Source a Sleeper sweeps (`sweep`), `ai6ctl sleeper list` has a `SWEEP` column, and a save of the record from Outer Office keeps it.
- Outer Office shows a record's empty limit as "No limit" only where the record itself reads it so: each field that offers one word (such as "none") beside another choice carries `x-null-reads-as` in the schema the app gets (the word, or `default` where a null is the same as leaving the key out), written by a test over every record type, so opening and saving a record leaves a null as it was.
- A file Registry whose directory is gone while a Station or a gateway runs (removed, or on a share that is no longer mounted) refuses its writes naming the directory. It made an empty one and went on in it.
- On Windows a program that a detached field runner or a node's restart starts opens no terminal window: both have a console with no window, which what they start shares. They had no console, so Windows opened a window for each `git`, probe or overlay step.
- A Mission whose Operation the Registry knows is no longer failed for good (or its brief filed failed) because the Station that decides has not read the Operation yet: a start, an intake placement, a claim's Mission and a direct create read the configuration again when the roster lacks an Operation, Agent or role, and refuse only for what the source holds now. When the source cannot be read, or its newest revision is refused, the Mission waits and says why (`waiting`, the check-in's queue, the Report after `start_report_after` tries). One read answers for every brief of a pass, and while the source is behind it is asked again only when the next poll is due, so briefs that name nonsense cost no more than one does.
- A harness that a signal ended while nothing asked for it (a person's `kill`, the machine's memory killer) is a lost Run, not a failed Mission: the Mission goes on as a new run with a hand-off, as the documentation says (`RunEnd::from_reason` reads `ended by signal N`; a harness that exited is still a failed one). A Run this Station ends itself (a cancel, an interrupt, a limit, its own stop) ends as that act says, whatever its harness ended by.
- `cargo run -p ai6 --features cli --example package` builds the library of the host's own accounts that it lays out. On Linux and macOS the two commands of `docs/getting-started.md` ended with "the library is not built" in a checkout whose tests had never been built.
- A lost Run's brief is queued again on a Registry whose clock counts milliseconds (SQLite): the Station renewed the lease to a lapse at every try, so it never lapsed behind the next one and the brief was filed failed.
- A Mission that owes no deliverable no longer opens an informational Report "Deliverables of ...: 0 of 0 not found" at each verification.
- The Station says once, not at every refresh, that the node's record could not be published (and again when the reason changes, or when it is published again), and no longer warns of missing replay floors at a first start, when there is no floors file yet.
- `ai6ctl describe mission` (and `GET /v1/missions?mission=`) answer for a Mission that a Station has claimed and not yet started, and for one whose brief ended before any Run (placement failed), from its filed brief: the state and the reason. They said "not among the Missions you may read" for both, by UID or by handle, while the Mission was filed by the same person.
- Outer Office: the Tasks page says what it is for once, in its header (its first line said it again in other words); the cards of Green Ink's Expired tab have a gap between them; a device that refuses notices, or cannot show them, says beside the switch that it is on for the person and not on this device (the switch stays on, since the choice is the person's for every device), and names where Linux, macOS and Windows keep that setting; a message with a picture that the assistant's harness cannot take, answered with an error entry, comes back to the composer with its words and its pictures, as one refused before it was listed already did.
- Outer Office on a desktop: Ctrl+V of a picture in the message box attaches it, in the page and in Moneypenny's own window. The box took the key for the clipboard's text alone, so only Shift+Insert, a drop and **Add an image** did.
- A person's own agent that connects again while its first connection is still binding its code keeps the newer connection. The first, registered last, ended it.
- Attention no longer reads an Operation no Station lists (a Mission, or the tree's lineage, may still name one): the read was refused as unknown every minute, and the bell said for ever that a source could not be read about an Operation that was removed. A refusal of the gateway now says what it refused (`not found: no Station lists the Operation, ...`, `Station away`, ...), not `gateway request was refused`.
- A SQL Registry lists Reports for a deployment whose `priorities` are none; the database refused the question (`ORDER BY 0`).
- A Run's final report is filed with the Station that files it and its fence, and refused (`RunError::Stale`) when another Station took the Run since: `RunStore::file_final_report(&report, station, fence)`. A Station cut off for a while could replace the report of the one that went on.
- A SQL Registry that was moved back refuses every write of a process of the newer build that still runs; audit entries, Station reports, green ink, final reports and charges were still written, to tables nobody read.
- Naming a passkey or taking one away needs a sign-in the policy still accepts (`resume`), not a rule for `enrol`, so a lost device can always be taken off; a refusal to add one says that a rule for `enrol` is missing.
- `ai6 config check` notes an Operation with no charge of its own and what that leaves undone, and a `sign_in_policy` with passkeys or codes and no rule for `enrol`, which the gateway's start says too.
- Outer Office: a password a Confirm on the Tasks page set is shown once, in a dialog as in Moneypenny's chat, and forgotten when the dialog closes, the page is left, the address changes or somebody signs out (it was never shown). A sign-out now closes every open dialog with what it showed.
- Outer Office: a screen reader hears the Operation menu of New Mission, and the one of the empty Missions page, in the browser (it had no name there); a test walks the rail pages and New Mission for a control that can be pressed and has no name (`test/semantics_names_test.dart`, also run with `--platform chrome`).
- Outer Office: the expired green ink list says that a request with a mode that is not carried out yet waits for its stalled Mission, links to the Mission and names what is then done.
- Outer Office: a message Universal Exports refuses (too many or too large pictures) comes back to the composer with its words and pictures, in whichever window the chat is.
- Outer Office: a gateway that is busy checking passwords (`503`, reason `unavailable`, `Retry-After`) is shown on the sign-in page as "The gateway is busy checking passwords. Try again in N seconds." with the countdown, never as a wrong password.

- `POST /v1/user/resources/apply` seeds the charge `operation:<code>` of each Operation it creates, as registering one record does, once (`seeded agents ...` in `changes`, audited `config.seeded`); an Operation whose clearance ceiling is not `00` after the records are stored is told it has no charge, the ceiling is never raised for it, and a repeated apply seeds nothing. Before, an Operation made by apply had no charge and nothing kept it.
- The gateway relay takes a piece of mail only when its delete took the row, so two gateways sharing the Registry cannot both hand out the same mail, and sweeps frames by the Registry's clock, the one that stamped them: a gateway whose clock ran ahead swept fresh frames, one behind kept old ones.
- An Agent that sets no `PATH` (the one a first start seeds, which sets no `env` at all) is started on this machine with the Station's own `PATH`, and with nothing else of the Station's environment, so the harness the seeding found there is found when its first Mission starts; before, that Mission waited for ever with "has no PATH in its environment". It is given when the Run starts, never written into the record, so a Station started with another `PATH` finds the harness where that one does. A `PATH` the Agent's `env` or a loadout sets is exactly as it was; a Run on another host's Theater gets none from the Station, that host's own finds the harness there. The same holds for a charge's turn, a resumed Run, Moneypenny's own Agent, and an MCP server's command a loadout names.
- A first start's Station no longer logs, every 30 seconds, that "no Registry is configured for the node": the Station's node, hosted in its own process, started before the Station had written its identity and so had none to read its Registry as. The Station's identity is made before the node starts, and both use the same one.
- A gateway that holds no signing key (the first start has none) no longer logs a 503 "who may reach a Station host was not checked" every few seconds when nobody holds a grant to a Station's host: there is nothing to sign. With a grant and no key it says so, as before.
- Outer Office in a browser: the address follows the page again, and a link, a reload, back and forward open what they name. Since the chat's window became a view of the running app (Chrome, Edge, Firefox), Flutter's engine neither read nor wrote the address, so every link opened Overview and back and forward did nothing; the app now does it. Back, forward and a typed address also close a dialog of the page left.
- `[login] pending_seconds`, `pending_tries`, `enrol_fresh_seconds` and `max_pins` are followed by a running gateway, as the rest of the table is; a change of them waited for a restart.
- Two right steps of one waiting sign-in at two gateways at the same moment no longer leave a sign-in nobody can finish: the first to settle completes it, and the other decides again from both steps or is told it ended. A try that no provider could judge is given back to the sign-in as well as to the person.
- A decision about another gateway's Run asks the Registry. Registering a Run as a certified Station (`mission_held_by_another`) and the claims on a Mission (`mission_claims`: acting on a Mission by its UID, the Operation's known-Mission check, the retry of a Mission) read this gateway's copy of the Run documents, which a poll feeds, so a Run another gateway had registered and this one had not yet polled was missed: a Station could register a Run under a Mission another Station holds, and another Operation's claim on a Mission was not refused, for up to one poll. They now read the Run documents from the Registry (one read each), and when it does not answer they refuse as unavailable (`503`) instead of deciding from the copy. The board keeps reading the copy.
- A green ink request that expires while its Mission is stalled is settled. It stayed expired, not enacted and not asked again, for good. The stalled Mission now shows that a request of it expired and waits for the Mission (`waiting`, and an `expired_waits_for_mission` timeline event); when the Mission goes on, the request is judged by its mode under the policy of that moment, once and audited; a Mission that ends settles it as not enacted (`approval.expired.not_enacted`).
- Deleting a Mission leaves its Runs on no board. `DELETE .../missions/{mission}` found the Mission's Runs in the gateway's copy of the Run documents, which only a poll feeds: a Run registered since the last poll (here or at another gateway) was not ended and came back on every board at the next poll, and a Run the copy still showed live stayed on the board of the gateway that answered until then. The Runs are now read from the Registry, and the copy takes what the delete wrote before the answer goes out
- The history of a record no longer keeps a literal the live record has lost. Every family is judged, not `unex` and pools only: a text is `<redacted>` in a kept version when its schema marks the field `x-sensitive`, the setting's name says it holds a credential, or it is shaped like a credential; a field `unex`'s `secret_fields` names later hides it in the versions kept before; and a gateway's start shows the versions already kept again the same way (idempotent; a handle that cannot write leaves them). A version put back (`ai6ctl restore`, `PUT`, apply) that would store the text `<redacted>` is refused with the field named. `ConfigShow`, the function a provider shows a version with, now also gets the record as it stands. A secret written once is still to be rotated: the live read of those families showed it.
- A desk Run's `fs_read` and `fs_list` on a remote-hands Theater are judged on the path after its links, not on the text of the path: a link under the working directory that leads out of it was read, and is now refused, as is a path whose links the Theater cannot be asked about (at most 40 are followed, and a loop is refused). A link that stays inside the working directory is read as before.
- Removing an account no longer strips a person who is still in the directory. `DELETE /v1/user/accounts/{name}` asks the directory about each person ID that went by the name (the account's own, and those the roster of people seen has under it) and clears only a person it no longer has; one it still has, under that name or another, and one it did not answer for, keep their second factor, passkeys, sign-ins and keys, and the answer (`kept`: `id`, `name`, `because`, `now`) and the audit record (`account.remove.cleared`) name who was left and why. Before, removing a key account that shared a person's name ended that person's sign-ins and took their second factor, a chief's among them. Every person that would be cleared is judged as a chief by the roster's ID, name and groups (a chief named by `person:` or `group:` was not recognised by the account's name alone), and `DELETE /v1/user/access/factors/{person}` has the same check: only a chief resets a chief's second factor.
- **A charge nobody keeps says why.** When its Agent is not posted to the Operation, the coverage and the unclaimed item say so in the roster's words (`its Agent 0014-caney is not posted to Operation "caney"`). A missing handler is still named. The unclaimed item stays one item.
- **The promotion, vetting, green ink, exposure and budget tables show the defaults that hold** (field and 00 differ). A record that names one value still takes the others from the policy, and a value left out stays left out. A watchdog limit names no number of its own: left out, the Station's holds, or the Agent this one extends.
- Outer Office on a phone's width: a table that becomes cards (below 900 wide) no longer shows the density choice and Columns, which do nothing there, and keeps the sort a header gave in a **Sort** menu (each sortable column, ascending and descending; the same `sort` and `order` of the link). The search and **Add filter** share one row, the count with the page's refresh, the Sort menu and the cards/table choice the next, so nothing stands alone in a row; the Timeline's Mission filter shrinks to fit beside its Operation picker and refresh. An entry is one card (the kit's card, 8 px between cards), its parts 8 px apart, each field a muted label over its value, and what can be done to it (Agents, Accounts and the rules editor's Actions, Account pools' Read usage now, Add Station and Remove login, a Sleeper's Authorize, Revoke, Disable and Run now) together at its end with no label: `OoColumn.actions`, `OoDataTable.cardActions`. On Account pools those three buttons are now an Actions column in the table too. Links keep their 48 px tap target on a phone, so a line of links is taller than a line of text. Sort, filters, saved links and the density and Columns choices are unchanged. A finding of batch 95 closes (`outer-office-narrow-cards-keep-table-only-tools`).
- Outer Office's own one-name-or-a-list form field is gone (`oneOrInOrderAsList` and its `x-oo-one-or-in-order` mark in `lib/forms/form_tools.dart`): guatiao `a186ddb3` (it holds c681c5cac) draws a field that takes a name or a list of the same names as a list and writes one entry as the bare name. The pool strategy and an Agent's balance are written as before (`priority`, or `["priority", "headroom"]`), nothing stored changes by opening and saving, and no list of the roster became masked or read-only (`test/record_forms_test.dart`).

### Changed

- When Moneypenny's own window is refused she stays where she was, docked or floating, instead of floating, and the banner says it in caney's words (`ShellWords.windowRefused`, with the page's own reason after them when a browser page has one) with **Try again** where a browser blocked the window. Her blocked-window message and the once-only reasons are gone: the words are said each time, since pressing Pop out now changes nothing else on the screen.
- Outer Office's chat, Moneypenny's and the view of an attached Run, draws only the entries that changed while an answer streams (on coqui-acp `6cd9b0a`, for the Dart packages; the Rust crates stay at `8f71537`, which differs from it in `coqui_acp_chat_ui` alone). Each entry carries a key and a version (`OoEntry`, `OoSources`, `OoNote`), the renderers are one object until what they read beside an entry changes, and the look of a theme is one object for the same tokens, width and centring. In a conversation of 500 entries with an answer that grows by 200 pieces, a piece goes over 9 entries instead of 450 (3 instead of 395 in an attached Run) and builds 1 entry instead of 4 to 9, and about half the elements (341 instead of 632, 298 instead of 678). What a piece still costs is the panel around the chat, which is built again at each piece, and the Markdown of the answer itself, which is read again whole. Nothing a person sees differs.
- The libraries are one set of revisions: guatiao `60dded53` (`a3ba8258` for Outer Office's Dart packages: no Rust source differs), Bohío `47d3bc60`, cabuya `0596853f`, `coqui-peer-noise` `56463706`, `coqui-aos` `a43d778d`, `coqui-db` `3f3b86b9`, `coqui-access` `16dc4e1b`, agentic-host `db1f2a71`, agentic-peer `0ebb9583`, `coqui-acp` `417973e0`, `coqui-a2a` `bec2d26d`. A node and a provider program built on different guatiao wires refuse each other when they connect, so rebuild both together. A program started on a Theater over a Bohío node waits up to the Theater's `open_retry` (10 seconds by default) for room on the link before it is told "busy"; a refusal for a grant is still "denied" at once, and a link that made no progress after the stream opened says the node did not answer.

- Outer Office says what a rule of the policy expects in a sentence, for every operator the policy has: "The policy default expects none. Set in the install layer.", "The policy lab expects one of a, b or c. Set in the record layer.", "…expects a value from 1 to 10.", "…expects at most 24h.", "…expects only entries from a or b.", "…expects exactly these entries: a, b.", "…expects a value to be set.", "…expects no value to be set.", "…expects the form to be one of a or b.", where it said "expects equal to none (install layer, policy default)". A rule along a rank is worded by the size of the value: `at_least = "24h"` of a time limit, which holds for 24 hours or less, reads "at most 24h"; a finding carries which way its setting ranks (`rule.rank`, `ascending` or `descending`). `ai6 config check`, the Station's and the gateway's logs and their refusals say the same sentences, from one place (`RuleView::sentence` of `ai6-diptel`), where they said `"default" expects at_least 24h`: the layer is in the sentence and no longer in parentheses, and the rule's note follows as "Note: …".
- The words of `crates/ai6` say what a setting does, not whether a report names it: form titles, labels and help texts, the settings tables in `docs/configuration.md` and `docs/operations.md` and `record_forms.json`, log lines and the comments and test names beside them. "Optional" and "A grant alone" lose "a reported weakening"; "Accepted weakenings" is "Accepted as unenforced"; a longer lifetime or a larger bound says what follows from it ("Longer: a leaked old key works that much longer"). No field, key or wire name changes here. `tools/retired_words.sh` lists what is left per branch of the sweep, and the test `retired_words_do_not_grow` holds each file to its line in `tools/retired_words_allow.txt`, so the count only goes down.
- Outer Office builds on caney 974adcb: the page address, back and forward come from caney's `pageRouteInformationProvider()`, and `lib/routes/address_bar*.dart` is gone.
- Adding a passkey is judged as setting up a second factor is. With a `sign_in_policy` configured, `POST /v1/user/passkeys/begin` and `finish` need a sign-in the policy decides for `enrol` from where the request is made, and `may_register` in the list says so; before, any sign-in the policy still accepted for `resume` could add a passkey, which signs in alone. **A deployment with a policy and passkeys must write an `enrol` rule** (`purposes = ["enrol"]`, for example `allow = [["password"]]`), or nobody adds a passkey; with no policy nothing changes.
- **Outer Office stands on caney's look and shell.** `OoTokens` holds a caney `LookTokens` (the theme registers it for the shell as well) and each theme is checked with caney's `checkContrast`. The rail, the top bar, the phone bar with its More sheet and the drawer are caney's `ShellFrame`; the rail has arrow-key and focus-ring behaviour, leaving a page disposes it, with any secret or one-time code it held, and coming back reads it again; only the brief of a new Mission, half written, is still there. Moneypenny's chat is the frame's right panel (docked left or right, taking the work area, a sheet or the whole window as the width decides), still saved per person in `[oo.chat]`; a value changed before that record arrives is no longer replaced by it. Every message is a caney notice (errors stay until dismissed, and one shown after an await finds the queue of the window where it began), the command palette is caney's (our order of results, groups and words, with "First N of M" from the palette), and Ctrl+K goes through a `ShortcutTable` chord that a text field or a terminal keeps for itself. A page with no rail entry (new Mission, the account, her own agent) is an unlisted section, with no entry selected while it shows, and `[oo.chat] width_step` steps the frame's dividers. Differences: the chat does not slide in (caney's panel has no motion), and on a middle-width window (900 to 1200 px) its sheet lies over the top bar too, which stayed free before.
- Outer Office's Classic and Light themes draw success, warning (and, in Light, danger) text in colours that reach 4.5:1 on the page background; each moved by the smallest lightness step that passes (Classic success `#367253` to `#31684B`, warning `#915D1D` to `#80521A`; Light success `#258262` to `#237A5C`, warning `#9D691A` to `#946319`, danger `#BA4F55` to `#B7484E`).
- **A sign-in that waits for its next step is kept by the shared flow** (`coqui_access_kit::flow`), as documents of the `flow` family, for a browser or for a program. It lasts `login.pending_seconds` in whole seconds (a fraction counts as the next second), a person holds at most 8, and one whose tries (`login.pending_tries`) are used up is answered as gone by `GET /v1/auth/methods`; a value of 0 for either is refused when the record is written. A sign-in waiting in the `pending` family when a gateway of this build starts is not read: its person begins again, at most `pending_seconds` of waiting lost.
- **`login_tries_per_name`, `[login] address_window`, `[login] name_window` and `[login] forget_every` do nothing now.** They are still read, so a record that holds them starts, and the gateway names each one that a record sets in a notice at start. A name's tries from everywhere are `[login] per_account_all` (100) and every try is counted over `[login] window` (15 minutes). `login_tries_per_address`, set or not, counts failed tries over that window, and its default is the kit's 10, not 5 a minute: **a record that sets it allows that many failures in 15 minutes now, not in one**. A right step of a sign-in is not counted against its address, so an office behind one address signs in freely. A flood of refused tries takes no write of the Registry for each: what refuses is answered from the gateway's memory for `[login] refusal` (2 seconds). `[unex.gateway] attach_tries` stays a count a minute, whatever `[login]` says. Counts held before the change (the Registry's `login-tries` documents) are dropped once at the first start, so nobody is locked out by it; sessions are untouched. A gateway built from this change and one before it count apart until both are replaced.
- The client address a trusted proxy forwards, and the proxy secret, are read by the kit's rule (`coqui_access_claims::forwarded`): a record with `client_address_header` only still trusts loopback and needs no secret. A hop of the header that carries a port is no longer read, and a proxy secret sent twice is not the secret. Certificate and subject headers stay off.
- The Runs on a pool account are counted once each, by one clock. In a Registry in a database a claim is a seat of `coqui-acp-seats` (tables `seats` and `seat_accounts`), one for each Mission, charge or conversation, taken in the same write that chooses the account, and limits, resets and claims are judged by the database's clock instead of each Station's; so are the checks a Station makes before it claims. The order accounts are tried in is unchanged. Two counts were wrong and are not any more, on files too: a Run that another Station takes over keeps its place, where it took two until the first Station's claim lapsed; and a Run whose Station was silent for longer than `[accounts] claim_ttl` is counted again at the next check-in, past `max_concurrent` if its place went meanwhile, where it was never counted again and the account took one Run too many. `AccountStore::claim_account` answers the account's name (`AccountRef`) instead of its record, `renew_account_claims` asks for the Station's Runs (`AccountUse`) once the accounts are held, and `account_book` is new. `[registry.limits.accounts] claims` bounds a Registry of files only.
- The SQL Registry's schema is version 7. Kept in tables with a column for each field (`ai6_rec_*`, through `coqui_db::records`) instead of a text for each record: the audit log, the Station logbooks and the Runs (schema 3); green ink (requests, decisions and class authorisations), the Runs' final reports and the charges (schema 4); the usage ledgers, the timeline, Moneypenny's conversations, the Runs' contexts, the Run ledgers, access tokens, Cables and their quotas, Reports with their revisions, links, sources and clearances, quarantines, incidents, clearance grants, holds, API keys and Sleeper authorizations (schema 5); the Missions' briefs with their leases, holds, clearances and outcomes, Mission handles, counters and tombstones, Mission proposals and Source cursors (schema 6); the pool accounts, with their profiles, quota windows, limits, days' tokens and the state of their logins (schema 7). A lease ends when it did, and the same Station would take the same Mission; a claim on an account ends when it did, and the same Run would get the same account. A permission lasts exactly as long as it did, and what was spent is the same to the last unit. **The first start of this build moves the rows, once, in one transaction, and the earlier build cannot open the database afterwards.** Stop every Station and gateway first and give the service time to start: a large audit log or many Run ledgers take minutes. `ai6 config check` counts the rows, names any that would stop the start and then fails; one that cannot move stops the start with its table, key and reason, quoting nothing of it, and nothing has changed. The old tables are kept as `ai6_kept_*` until the next schema, for `ai6 registry move-back`; a database already of schema 3, 4, 5 or 6 loses what that move kept (the check names those tables and their rows, `RowsToMove::drops`) and goes back to the schema it came from only. **A Station or command far from its PostgreSQL server takes longer to start**: an open sends about 560 messages, 190 before, so two and a half minutes at 280 ms. Another process that starts meanwhile waits for it, up to ten minutes; it failed once `[registry] statement_timeout` ran out. The file Registry is as it was.
- Writing an audit entry, a Station report, green ink, a final report or a charge waits for no other kind of write in a SQL Registry, a gate that asks whether a Run may take a step sends one statement and holds nothing, and an audit page of an Operation or a Station reads its own index rather than the log.
- In a SQL Registry an Operation's spending of the day, whether an Agent is quarantined, an inbox of Cables, what a scope of Reports has room for and where a Run ledger past its bound is cut are each asked of an index; they read every ledger, quarantine, live Cable, Report of the scope or line before. Ending every sign-in of a person is one statement. `TimelineStore::find_events` takes an `EventQuery` (an Operation, a kind, an action, a Station, a Mission, a Run, an actor, a place before or after, the newest or oldest so many), and the timeline page, the queue's reasons and vetting ask for the events they show; `timeline_events` is every one, as before.
- A start, and every `ai6` command that opens a SQL Registry, asks a database that is as this build made it one question for each schema of its tables and takes no lock. It looked at every table, under a lock every other start waited for: opening a PostgreSQL 280 ms away took 47 seconds at schema 4 and would have taken 105 at this one, and takes 5 (20 the first time); a Station there listens after about 87 seconds, where it took 119. The first start of this build looks once more and keeps a digest of what it found (`coqui_db_schema.digest`, a new column); it does not notice a table changed by hand after that. `ai6 config check` looks at every table whole, names what one lacks or keeps otherwise, and then fails (`SqlOptions::tables_at_fault`).
- A claim in a SQL Registry reads the one brief it takes and counts what runs under a cap in an index; it read every queued brief and every lease before. Renewing a lease writes one row and reads none.
- An Operation's newest Missions, and a search by state, Operation or Agent, are asked of the whole of a SQL Registry; the first looked at the 5 times `[registry.limits.briefs] records` briefs changed last, and a search counted briefs of other Operations against its `scan`.
- A list of Cables in a SQL Registry looks at every live Cable, not at the oldest `[registry.limits.cables] records` of them, so an inbox no longer misses a Cable behind that many.
- The libraries AI6 shares with its family moved together: guatiao 2e2de028 (a186ddb3 for Outer Office's Dart packages, whose value and wire formats are the same), coqui-access df8187e, coqui-acp 8f71537, coqui-db 34a15c9, coqui-aos 7ebc733, agentic-host c600df5, bohio 2de7a4d, cabuya 3e87929, agentic-peer 28daf57 and coqui-a2a 2262e20. Provider libraries are rebuilt together with AI6, since guatiao's allocator table grew. Stored records, account files and keys read and are written as before.
- Outer Office's settings forms are drawn in the app's own theme whole (its buttons, fields and text), not only its colours.
- A one-time code that links an agent of a person's own is 43 characters, not 32.
- An Agent whose account reports no use is no longer placed ahead of every Agent of the same `priority` that reports some: it counts as `[accounts] unknown_use_permille` (half used by default), as in a pool. Placement orders Agents through `coqui-acp-pool` (priority, then the most quota left, then the longest wait, then the codename); `OperationPolicy::unknown_use_permille` carries the figure.
- A gateway whose `unex` record holds a value that a sign-in provider refuses (`authenticators` or `page_authenticator`) starts without that provider, says so in its journal and in its `degraded` list (`access-provider`), and every other way in works; it used to stop. Nothing signs in through the provider left out. A provider that is not loaded, or an accounts file that cannot be read, still stops the start.
- `coqui_access_proxy` refuses a `trusted` entry that is every address (`0.0.0.0/0`, `::/0`), as it refused `any`, and a header name no header has; a forwarded chain is refused when any certificate of it does not parse or it holds more than eight. `certificate_encoding` also takes `auto`.
- Outer Office dials a person's own agents within `limits.terminal.connectTimeout` (the setting that already governed the browser link), not a fixed 30 seconds: the app's dialers took no setting. **The default is 10 seconds, so a link that took 11 to 30 seconds to open now times out until the setting is raised**; pairing keeps its 2 minutes, now one named value (`peerPairTimeout`).
- Library clean-ups with nothing for a person to see: hex digests and ids are written by `data-encoding` (`HEXLOWER`, the same lowercase text) instead of a formatter at 50 sites, and a Run result's `state` is the typed `ai6::ResultState` (`Known(MissionState)` or `Other(word)`) instead of a `String`; the words on the wire and in the Registry are unchanged, and a word an older or newer build wrote that this one does not know is read and written back as it was. `MissionState::word` spells a state.
- Every `git` command the Station runs on a Mission's worktree copy (`finish`, `diff`, `changes`, `exports`, the checkpoint's commit and a re-attach) names the git directory the Station's own `git worktree add` made, found from the Operation's checkout by the `gitdir` file that names the copy, and the copy as the working tree, with no hook, filesystem monitor or signing, and `safe.directory=*`; and the Station's own `GIT_DIR`, `GIT_WORK_TREE`, `GIT_INDEX_FILE`, `GIT_OBJECT_DIRECTORY` and `GIT_EXTERNAL_DIFF` are dropped. A planted `core.fsmonitor`, filter, `core.sshCommand`, `core.hooksPath`, `diff.external`, `credential.helper`, `gpg.program` or a `.git` replaced by a repository of the Run's own runs nothing. `exports` of a worktree fetches the Station's address (the Operation's `repository`) in a clean repository that borrows the copy's objects, not the remotes the copy lists; with no address every commit since the base reads as unexported. A copy whose `.git` is not the one the Station made is kept: `finish` does not remove it, a checkpoint is refused, and the report and `exports` name the copy and what a person does. A filter driver that the checkout's own configuration defines no longer runs, neither when a copy is made nor when it or a checkout in place is read or saved, so **the files of such a driver are in a new copy as they are committed (a `git-crypt` file stays encrypted) unless the driver is moved to the Station user's global configuration**; a driver of the global or system configuration, stock Git LFS (also from `git lfs install --local`), `autocrlf` and `eol` work as before. On Windows, a copy of a checkout with Git LFS no longer gets an untracked `dev` folder (Git LFS made it for its hooks, under the path that named none), which had it read as changed and kept. A `branch@commit` deliverable with no commit named reads the Mission's branch in the Operation's checkout, not the copy's `HEAD`. `exports` of a worktree takes about twice as long on a copy of this repository (0.9 s against 0.5 s, a local check on Windows).
- The client address a proxy names is believed only with the proxy secret where one is configured. `[unex] proxy_secret` (which a proxy identity already needed) now also gates `client_address_header`: with it set, the header counts only from a request that carries `X-AI6-Proxy-Secret`, whatever the connection, so a process on the gateway's own host (a Run of a Station that runs there among them: loopback is every process of the host) can no longer name an address of its own choosing to escape the per-address sign-in limits, use up another person's, or meet a sign-in rule that names networks. A request without the secret counts by its connection's own address, logged once per address. With no secret nothing changes, and `universal-exports config check` and the start now say, while the header is believed from loopback with no secret, what that allows. **To turn it on, make the proxy send the secret on every request it forwards first (`proxy_set_header X-AI6-Proxy-Secret "...";` in each `location` that proxies to the gateway; it is ignored until then), then set `[unex] proxy_secret` in `ai6.cfg` and restart**; the other order puts every client under the proxy's own address until the proxy sends it. `LoginLimits.proxy_secret` is the new field.
- A charge's notice about several things closes when they are all well again. A notice filed in a turn that several tracked conditions woke (two Stations gone dark, say), and that names more than one of them, is tied to each it names (`Report.condition` and `also`) instead of to none; each that clears is recorded (`Report.cleared`, audited `report.condition_cleared`), a Report stays open while any stands and `open_reports` and `notify_person` say which (`conditions`, `standing`), a condition that comes back after it cleared stands again (`report.condition_back`) and does not make a new Report, and the last to clear closes it with a resolution that says for each when and why. A record of one condition is stored as before; a build from before this cannot read one of several, since a Report refuses fields it does not know. Clearing is one write whichever Station judges first.
- What an event lists for a charge to judge says how it stands now. The timer's `notices_to_settle` and the `reports` event's `assess_now` rows carry `about`, read when the event is built: each Station the Report names (`alive` or `dark`, last check-in, seconds silent) and each Mission (its state), at most the new charge setting `max_named_per_report` (10) of each; the prompt tells the charge to judge by it, not by what it remembers. The production case: a notice about two Stations that had both checked in an hour before stayed open because the charge answered from its memory.
- A timer turn that settles nothing no longer repeats at full price. While a charge's own notices are the only open work and nothing they are about changed since its last timer turn, each timer turn waits twice as long as the one before, up to the new charge setting `wake_backoff_max` (6 hours; `none` keeps `wake_every`). A change in what a notice is about, or any other work, starts again from `wake_every`; the wait it stood at is kept in the charge's record (`notices_unchanged`), so a Station that restarts or takes the charge over goes on from it.
- A person's word is not held back by the wait a failed charge turn leaves: a control (a "run now", a note or a restart) starts its turn at once, as a prompt typed into the charge's Run already did, and that turn counts in the run of failures like any other. The charge's own wakes (its timer, its retry, what it watches) still wait out the doubling `[scheduler] retry_backoff`; an account's limit is not a failure of the turn and keeps its own wait. The wait, the count and how the last turn ended are in the charge's record, so a Station that restarts or takes the charge over is still degraded until a turn ends well or a person acknowledges it.
- A Codex thread that is given tools is refused at its start, a Station reports in its `degraded` list (`tool-host`) and `ai6 config check` prints (a `harness` notice, which now loads the provider libraries as a Station does, starting nothing) each file the Codex package its executable belongs to lacks, naming the path: besides `codex-code-mode-host` beside the executable, the package's `codex-package.json`, the exec server that file names and, on Linux, `codex-resources/bwrap`. A handler names them with the new `AgentHandler::companion_files`, from `programs::resolve_program` and `programs::missing_files`; the method moves the handler kind's floor hash, so every handler library is rebuilt with the Station. An executable in no package is judged as before.
- One Mission and Run id bound: `ai6::directorates::m::identity::MAX_ID_BYTES` is `ai6_diptel::MAX_ID_BYTES`. `[unex.relay] frames_rows` is written from 16 to 65,536 (a write outside it is refused naming the bound), and the clamp that cut a stored value to that range without saying so is gone: a value an earlier build stored outside it still reads and the gateway starts, saying so, with the Registry keeping that many frames and a watcher's buffer, which is made whole for each stream, held to the range.
- A charge's Claude Code or Codex harness is offered what the profile in force takes. Both answer their own permission asks, so a profile that held `exec` did not take `Bash` or the shell out of a charge's tools. Now a profile that does not take `exec` (`host.unattended`, or outside `host.permitted`) opens the harness at `desk` (no command tool), and one that does not take `write` at `read` (no tool that changes a file, and no command, which writes); the shipped `default` profile takes both, so nothing changes under it. The profile is read when the harness opens and again at every turn: one opened under another profile is closed and resumed on the same Run at the clearance the profile gives now (a `reopened` line in the logbook), and nothing opens again when nothing changed. Each narrowing is audited once, before the harness opens, as `station.host.ask` with `decision=narrowed`. An `acp` agent, whose asks the decider judges, keeps its Agent's clearance. A change of an Agent's clearance in the roster is likewise taken at the charge's next turn.
- A Mission's checkpoint is checked and pushed from a clean bare repository that borrows the copy's objects through `alternates` and has one remote, `origin`, at the address the Station keeps, so the copy's `remote.*`, `url.*.insteadOf`, `core.sshCommand`, `credential.*`, `push.*`, `core.hooksPath` and hooks are never read by the push, and the force goes only to the copy's own branch (refused when it is the branch the work is based on or not a valid ref name). The address is `workspace.checkpoint_remote` when that is a URL or path, or the one the Operation's record names (its `repository`, else its first repository Source's page) when it is a bare name such as `origin`; with neither the save is skipped, which the Mission's timeline says once a Run (`safe-house.not-checkpointed`), and a Run recorded by an older build under a remote name resumes from the record's address or is refused with that reason. A checkpoint is fetched the same way, from a clean repository, and so is the target branch a new safe house is checked against: the provider asks no remote of the checkout's when it opens, but the new `SafeHouseSpec.repository`, and nothing when there is none. `SafeHouseCheckpoint.remote` now records the address pushed, with no password in it. Git LFS objects and submodule commits are not pushed by a checkpoint. Every Git command the `git` safe house runs in a checkout or a copy (`worktree add` too) now starts no hook and no `core.fsmonitor` they name. Still run there: the filters their configuration and attributes name. **Set `repository` on an Operation that checkpoints to `origin` and has no repository Source as soon as every Station and gateway runs this build**, or its checkpoints stop.

- The deliverable probes and `repo_ref` read a remote at the address the Operation's record names (its `repository`, else its first repository Source's `https` page), never at a checkout's `origin`, and run `git` in a private empty directory with no repository, so a Run that writes the configuration of the checkout it works in (another `origin`, `core.sshCommand`, a credential helper, `url.*.insteadOf`, `protocol.*`) changes nothing a probe reads. Only `https` and `ssh` addresses are taken, after `--`; `-x`, `ext::`, `file::`, paths and addresses with a space are refused. `commit_on` fetches the branch's history into an empty repository of the Station's instead of the checkout, and every failure text of a probe has an address's user and password removed. An Operation with no repository Source now has `branch` and `commit_on` deliverables `unprobed`, and `repo_ref` refused, with that reason; before, the checkout was asked.
- Outer Office takes caney's files and links from any window (`package:caney/window_files.dart`, caney `1755995`): pictures are pasted, dropped and picked through `FilePasteArea`, `FileDropArea` and `pickFiles`, links open through `openLink` and `openLinkWhen`, and a document saves through `saveFile`, each from the browser window the person's click was in, the page or the chat's own window. `lib/assistant/image_input_*.dart`, `page_window*.dart` and `save_text_*.dart` are gone, and so is the window the app remembered from the last key or button.
- Outer Office, pictures: a paste keeps its text in the field and attaches the picture beside it; a browser and the Windows app take pictures dropped on the message box and show a sign over it while a file is above it, and the Windows app takes a pasted picture too, in the main window and in the chat's own (caney `e1b41b4`; Linux and macOS take neither); **Add an image** now also works on a desktop, with the system's file chooser. A file that is no PNG, JPEG, WebP or GIF (still told by its first bytes) is named above the composer, not dropped in silence. The pictures of the message being written are kept with its draft, so the page and the chat's window show the same ones, and moving the chat between them no longer loses them.
- Outer Office, links: a page card's hand-off, made after the click, opens through `openLinkWhen` (a tab is opened in the click and sent to the address when it comes). Only `http` and `https` addresses open; any other (`javascript:`, `data:`, `file:`, `mailto:`) shows its address with the copy button, as a refused tab does.
- Outer Office, saving: **Export conversation**, a Report's **Download as Markdown** and a context's **Download** save into the Downloads folder on a desktop with no dialog, never over a file (`name (2).md`), and the path is told; a browser downloads as before.
- `source_items::follow_up_retired` returns a `FollowUpError` (no Mission, not retired, or the Registry's reason) in place of a `String`, and audits the follow-up before queueing it, so a Mission nobody accounted for is never queued.
- A person's `done` is held to a Mission's deliverables as a charge's is. One function (`ai6::directorates::m::deliverables::open`) decides which are open (not read back for this Run, missing, an approval that was granted and never used, or unknown because nothing could read it), and `POST .../verify` with `done` and a `confirmed` verdict over any is refused `409` with `open` naming each and why. A person who means it passes `override_deliverables` with a reason (`ai6ctl missions verify ... --override-deliverables WHY`): it needs the same `mission.verify`, and `mission.verify.override` is audited first with each deliverable it passed over. Outer Office's decision dialog lists the open ones first and offers the override as a second step; Moneypenny's proposals show them in the card and never carry the override. A declared deliverable no Station could look at now holds a charge's `done` too (it was passed before). The Mission's detail lists the verifying run's `open_deliverables`.
- A deliverable `approval_used[:ACTION]` is an approval a step ran under (`used_at` or `spent_at` set); an approval granted and never used is `unused` (a new probe result, kebab-case `unused`) and counts for nothing there. `approval[:ACTION]` keeps its meaning: a decision is enough.
- An apply (`POST /v1/user/resources/apply`, `ai6ctl apply --dry-run`, Moneypenny's `propose_resources_apply`) shows, for each Operation record it creates or changes, the exposure restrictions an exposed Run is held to before and after (`exposure: {before?, after}`), read by the roster's own code over the stored Operations with the document laid over them, parents' inheritance included. Only the Operation named, not the ones below it.

- Outer Office: the sign-in page is caney's `SignInFlow` over a backend of the app's own (`lib/shell/sign_in_backend.dart`), pinned at caney `0899758`, which also adds the flow, the `proxy` method and WebAuthn's JSON. The page keeps the wallpaper, the wordmark, its own words, the notice of why the last sign-in or Run ended and the account hints; the flow now says when the gateway cannot be reached, with **Try again** (the typed account stays through a failed try, the secret does not), goes back to the start with a notice when a waiting sign-in ends or its `expires_in` runs out, and says this app cannot use a method it does not know. A refusal's `reason` field is read when the gateway sends one; with none, a `401` at a later step keeps its sentence. Passkeys sign in through caney's authenticator on Windows and macOS as well as in a browser: Windows states the gateway's own origin, macOS is refused before the prompt when its origin would not match, and a desktop is offered no passkey over `http`; the button is **Use a passkey** everywhere. The board's own code, passkey, proxy and methods calls and its login-limit state are removed. caney moves on to `0899758`: a page that cannot start, or is slow to, says so in the splash with **Reload page** (the words are the splash block's `data-text-failed`, `data-text-slow` and `data-text-reload` in `web/index.html`), so the page's own handling of a failed start is gone, and `caneyStart` takes `engineFiles` (`build` for the default, `cdn` for `fonts` and `all`) in place of the meta tag.
- Outer Office: the web page starts the engine with caney's shared start (`caney_bootstrap.js` and the splash's files, kept equal to the pinned caney's by `dart run caney:web --to web`; a test fails when they differ): `web/flutter_bootstrap.js` keeps Flutter's two template lines, the engine origins of `[oo.assets] cdn` and one call, `caneyStart({config: ...})`, and the start-up page is caney's splash in Outer Office's colours, which also says so when the start fails. The build keeps its own CanvasKit and fallback fonts, the wasm preload and a `script-src 'self'` page. A page that keeps the app in one window (`WebWindowFallback.app`) gets its own plain words in the chat. caney moves to `034fbee`, which changes only caney in `pubspec.lock`. A start that fails (the engine or the app's script missing, or a script that throws) says so in the splash and offers **Reload page**.
- The Station's policy constants are `station` record settings, each defaulting to the value it had: `[harness] interrupt_grace` (10 seconds a harness is given to end a turn after an interrupt), `[head_of_station] dark_window` (a day, how far back M's charge looks for dark Stations), `[accounts] script_operations` (5,000,000) and `script_time` (120 seconds) for a Source's script, `error_bytes` (512) and `usage_result_chars` (300), `[peers] join_timeout` (15 minutes; `join` and `join_with_pin` take it, and the default profile reports a longer one), `[oversight] missions_page` (50, up to `max_page`), `[ledger] subagents` (64) and `subagent_text_bytes` (2,048), `[transports] host_probe_wait` and `node_offers_wait` (10 seconds each), `[charges] said_bytes` (1,024) and `[safehouses] rollover_reason_chars` (240). Text a limit cuts says how much it cut: a charge's logbook entry, a rollover's timeline line, a usage request and a turn's ledger tags (`acp:ai6:truncated`). `script_operations`, `script_time`, `host_probe_wait` and `node_offers_wait` are read when the Station starts, so changing them restarts it.
- Moneypenny's links to people's own agents and Liaison take six more of their bounds from records, with today's values as defaults. `[assistant.own_agent]` gains `idle_misses` (3), `recheck` (1 s), `stream_queue` (256), `send_wait` (30 s), `tool_cards_per_turn` (1024) and `commands` (256); a turn with more tool calls than `tool_cards_per_turn` says so in the conversation, and an agent's announcement of more commands than `commands` reports the count left out (`truncated` on the event and on `GET /v1/user/moneypenny/commands`). The `unex` record gains `[liaison]` (`dial_wait`, `proof_wait`, `page`, `max_page`). Moneypenny's `audit` and `timeline` tools ask for as many rows as `[timeline] max_audit_page` and `max_page` allow, where they stopped at 500 and 200. The default profile reports a `recheck` above 1 s.
- Removing an account removes everything that can sign in or act as it, in the same audited act: `DELETE /v1/user/accounts/{name}` takes the account from its provider and its certificate pins and map entries (kept by name), second factor, passkeys, sign-ins, personal API keys and Bohío keys (kept by person ID), and audits `account.remove` before and `account.remove.cleared` after. Making an account whose name still holds pins or map entries (the account left its directory without AI6 being asked) is refused with `409`, naming what is left; the same `DELETE` on that name clears them. An account an access rule still names (`account:NAME`) is not made either: the refusal names the rule. A directory that does not answer removes nothing. Before this, an account removed outside AI6 and made again under the same name inherited the old certificates, so whoever held the old certificate signed in as the new person.
- The gateway believes `[unex] client_address_header` only from a connection that is a trusted proxy: the new `trusted_proxies` (addresses and networks; `any`, `0.0.0.0/0` and `::/0` are refused; loopback when unset, and the start and `universal-exports config check` say so). From any other connection the address is the connection's own, for the sign-in policy and the per-address limits, so a request that reaches the gateway without the proxy can no longer name its address or escape its count; such a header is logged once per address. From a trusted proxy the address is the last hop that is not itself a trusted proxy (a hop that does not read gives none, and what stands left of it is never looked at). An IPv4-mapped IPv6 address is IPv4 everywhere. A proxy that connects from outside loopback must be listed.
- The sign-in cookie is named `__Secure-ai6_session` (the browser now refuses to set it from an insecure page or a sibling subdomain without `Secure`), and two cookies of that name in a request count as none, so one planted from a sibling subdomain cannot stand in for the real one. The old `ai6_session` is no longer read: **everyone signs in once more after this deploy** (a page reload no longer resumes the previous sign-in).
- A check reads and never migrates. `ai6 config check`, `ai6 plugins check`, `ai6 theater grants` and `universal-exports config check` open a SQL Registry or roster without making or moving its schema (the mode is part of the handle cache's key): a schema older than the build is reported (`this build would move the schema from N to M; the check changes nothing`), a newer one is refused naming both versions, and a Registry that does not open fails `ai6 config check` with the reason instead of being skipped. A Station's start and the gateway's start still migrate.
- `GET /ready` on the gateway and the Station: 204 while the Registry takes this build's writes, 503 with a short reason (`the Registry was changed by a newer build`, `the Registry does not answer`) when it does not; the reason names no address, table or version. The gateway keeps the answer `[gateway] ready_answer_life` seconds and the Station the `station` record's `[api] ready_answer_life` (each 5 by default). `/health` and `/healthz` stay liveness. `ai6ctl health` shows both; `docs/access.md`'s proxy examples route `/ready`.
- `POST /v1/user/resources/apply` (`ai6ctl apply`) refuses a record that leaves out a field the stored one holds, naming the fields, unless `replace` (`--replace`) names it: an overlay document no longer drops an Operation's checkout, roster, Sources or Sleepers silently. The answer and the dry run list each record's removed and changed fields and, for an Operation, the Sources and Sleepers it loses and the open standing Missions they feed; Moneypenny's `propose_resources_apply` shows the same and never adds `replace`. A record may carry the revision it was read at (`_revision` in what `ai6ctl get` writes, `revision` in the request): a stale one stores nothing and answers 409.
- A plugin refused by a pin says which record holds it: `pinned by the station:<id> record, revision R; the global record pins <digest>` (R is the configuration revision the Station read), in the scan's refusals and the check-in's verdict. Writing a global pin (`ai6 plugins pin --import`, `ai6ctl apply`, its dry run included) lists each Station whose own `plugin` record pins another digest of that file; `--station-pins replace` rewrites those whose Station reported the new library, audited and kept in the record's history, and leaves the others. Before this, a roll left Stations without their handlers and the refusal pointed at no record.
- A decided approval a charge has not acted on stays before it: it is offered at every turn (with the turns that passed it by, kept on the charge's record) until its Mission runs again, the charge answers it with `approval_not_enacted`, or it lapses, and it wakes nothing by itself. A person is told once, by a Report, when the charge has passed it by `approval_unconsumed_wakes` times, and the gateway's charge view lists `unconsumed_approvals`.
- A granted MCP server is verified on every harness. Codex starts a server that is not `optional` as `required` with a start wait (`mcp_start_wait_ms`) and a failure ends the start as `loadout-server-missing`; a Claude `init` that lists no servers counts as not reporting them; a harness that cannot say (ACP, Antigravity) declares `LoadoutSupport.mcp_attach`, and the Run's timeline says each such server is unverified (`loadout-server-unverified`); a loadout dropped for the Agent's clearance is written as `loadout-dropped`.
- A Mission is verified by default. Its deliverables are probed when its Run goes `verifying` and the findings (`found`, `missing`, `unknown`, `not_read`) go to the charge with the event; the Station derives the deliverables the Run owes (`derived`, apart from `declared`) and reads the claims of the Run's report (`claimed`) as data, and a claim the probes find missing is named on the timeline (`claim-missing`) and refuses a `done`. A probe that could not run is `unknown`, asked again after `[probes] retry_after`, and never missing. M's charge verifies a Mission with no Operation, and an Operation's Mission only while its charge is missing or its Agent cannot be started past `stuck_verifying_after`; two charges deciding one Mission give one decision. A charge's `max_redispatches` (default 3) ends a redispatch loop: Operation charge, then M, then a person. The `attended` policy keeps today's behaviour (the policy fact `charge.verifies`). A `comment` deliverable needs no text. New: `RunRecord::{derived, claimed}`, `ProbeLimits::retry_after`, `ChargeDefinition::max_redispatches`, `ai6::directorates::m::claims`, `registry::runs::NO_OPERATION`.
- Outer Office uses a single account settings record for desktop and web. Theme, wallpaper,
  table density, Missions view, and Moneypenny's chat choices follow the person between
  devices. Older local choices transfer at the next successful sign-in and keep any fields
  already set at the gateway. The settings form and configuration reader share the generated
  `[oo]` schema.

- `ai6 config check` reads `ai6.cfg` as `ai6 serve` does: a key this release does not declare is reported (`starting degraded, ...`) and left out, where the check failed on a file that serves. The `default` policy's report of Moneypenny beside local Missions is printed at every start with its reason and under `attended` as a refusal.
- Green ink is decided by the Operation's charge by default (`decide_green_ink`, audited as `charge:operation:CODE`): every kind but `clearance`, unless the Operation's `[green_ink] person` lists a kind for a person or `charge_decides` is `[]`. A request that expires undecided is asked again (the charge's `default_on_expiry` is `re_ask`), then told to the charge and M as a `green-ink-unanswered` health event. The `attended` policy keeps today's behaviour.
- A quarantine lifts by itself once its window passes with no new incident (`lift_after_hours`, audited as `agent.quarantine.lift`), and M's charge may release one a Station raised (`release_quarantine`). The `attended` policy keeps manual release.
- A charge's `stall_after`, `stuck_verifying_after` and `stuck_blocked_after` default to 600 seconds.
- An Operation's charge settles briefs held for a duplicate, the rate or landed work (`release_held_brief`, `settle_held_brief`), and the Station ships each Operation class authorisations for `proposal` and `issue-create` (`shipped_class_days`). Screening holds stay with a person. `attended` leaves both to a person.

### Added

- `repo_ref`, a read tool of a Run's Cable endpoint: what one ref of the Run's own Operation's configured repository points at, by name (`main`, `v1.2`, `pull/12`, `merge-requests/12`), with an optional `expect` object ID. It answers `object_id` (a tag's is the commit it names), `observed_at` and, only when `expect` was asked, `matches`; a ref it cannot read, does not find or finds twice (a branch and a tag of one name) is a refusal with the reason, never `matches: false`. The name is checked before `git` is run (no leading `-`, `..`, control or space characters, `~ ^ : ? * [ \`, `@{`, a full `refs/` name or an address), the Station reads it at the address the Operation's record names with the reading the branch probe makes, writes nothing, and what it says of a failure holds no address's user or password. It is listed with the issue tools, so a Mission linked to no issue is not shown it; another Operation's repository is refused. New in `ai6`: `RefCheck`, `RefAnswer`, `RefKind` (guatiao schemas), `station::probes::remote_refs`.
- A review follows its author across a replacement. The review record keeps `authors`, every Agent that authored an iteration (first to latest; `author` stays the one the work is up under now), and a panel is chosen against that list instead of the roster: each put-up binds the Mission's Agent of now, a round that finds the Mission under another Agent puts the work up again under it (a new iteration, in one write a verdict read before it cannot overwrite), and an author the roster no longer holds does not stop a panel from being filled. A record written before the list has none and reads as its one recorded `author`, the first iteration's Agent; the Mission's Agent of now is always out. The timeline says `author_replaced`.
- A requested charge wake shows what came of it. The charge's view lists its `wakes`: each waiting one says why no Station has taken it (`no_station`, `lease_lapsed`, `agent_cannot_start` with why, `turns_used` with when the next turn may start), and each taken one names the Station, when it was taken, the turn it started and the Run that turn took. A Station writes taken and started in one write; a wake whose Station stopped before its turn ended waits again once, and is not taken a third time. `ai6ctl charge wake` prints the reason or the turn; `--wait` (with `--within` and `--every`) waits and exits 3 when the time is up, 1 when the wake was refused, and `charge show` lists the wakes; the Charges page says the same. A charge record from before still reads; a build from before refuses a record that holds a taken wake (rewrite it before rolling back).
- A charge's cancel of a Mission goes on past a Run record it cannot read, as the gateway's does, and names it (`passed_over`: family, key and where it fails, never a value); a Mission or brief record that cannot be read is refused by family and key instead of a bare error.
- A Sleeper names the catalog loadouts its briefs ask for (`loadouts = ["read-only"]` on `[operation.X.sleepers.NAME]`, and the `loadouts` field of the Sleeper form in Outer Office's roster editor, picked from the loadout records), checked as a person's loadouts for a Mission are: the role must accept them, the catalog must declare and combine them, and whoever authorizes it must be able to read them (`config.read` on `config:loadout`). One function does it for a Mission's request, the loadout preview and a Sleeper (`ai6::check_loadouts`, `ai6::equipment_for`, `Sleeper::loadout_problem`); the gateway refuses to authorize or run a Sleeper whose loadouts fail it (422, 409), a window or event that would fire one is not queued and is on the timeline as `skipped` with the reason, and the Sleepers list shows `loadouts` and `loadout_problem` (`ai6ctl sleeper list` adds `LOADOUTS` and `LOADOUT_PROBLEM`; the Sleepers page shows both). Each brief carries the list as the Mission's request, so its Runs record each loadout and revision. `loadouts` is part of the fingerprint, so editing it asks for authorization again, and a Sleeper without any keeps the fingerprint it had, so no authorization is lost. A manual Mission's loadouts are now also refused by the Operation's intake role when the request names no role, as the Station already did. An older build refuses an Operation record whose Sleeper has `loadouts` (an unknown field).
- `ai6 config public --check FILE|URL` checks a public `ai6.cfg` as it is served (a path, or an http(s) address fetched with the system's trust and proxy): it fails on an HTML page (the app page a web server falls back to), text that does not read as TOML, a non-2xx answer, and any key the allow list would not write, naming the key and never a value (`ai6::bootstrap::public::check_public`).
- `ai6ctl secret migrate` says, in the answer and in a dry run's plan, that the value sat in a file, where the file and its copies still hold it, and names `ai6ctl secret rotate NAME`; neither says the value or its length.
- A person with `mission.create` on an Operation follows up a Source item whose Mission was deleted: `POST /v1/user/operations/{operation}/source-items/{report}/follow-up`, `ai6ctl sources follow-up --operation OP REPORT`. The new Mission is audited as `mission.followed_up` under the person's name; `409` when the item has no Mission or its Mission is not deleted.
- The Operation timeline reads forward and narrows: `after` (a cursor) and `since` (Unix seconds) return the oldest `limit` newer items, oldest first, with `next_cursor` the newest given, and `station`, `run`, `sleeper` and `charge` filter beside `mission`; a scan that stops short of the position says so as a `cut` gap.
- `ai6ctl events` reads that timeline for an Operation or one Station, Sleeper, charge, Mission or Run (`--since`, `--follow` from the cursor, `-o json`), marking a partial read and going on from the same place over a restart of the gateway; `ai6ctl describe station|operation|sleeper|charge|mission|run ID` joins the gateway's answers into state, blocking reason, revisions, lease, last turn and start, verdict and delivery, naming what it could not read. Both mask anything shaped like a credential.
- The store keeps the last `[text] roster_history` (default 10) definitions of each configuration record in the new `ai6_config_history` table (columns for revision, time, person and the definition, a credential `<redacted>`): `GET /v1/user/resources/{kind}/{key}/history`, `ai6ctl history KIND KEY` and `ai6ctl restore KIND KEY --revision R` (an ordinary apply of the old definition, audited). An older build that does not know the table opens the same database.
- A standing Mission's detail shows the exposure its next Run will use: `next_exposure` (`restrictions` and the roster `roster_revision` they were read at, `ai6::wire::NextExposure`) on `GET /v1/operations/{operation_id}/missions/{mission_id}`, and a `NEXT` line in `ai6ctl mission`. A change to the Operation's policy reaches the next Run; Runs that ended keep what they ran under, and a retry or the next window is the re-mint. The guides say so.
- Outer Office: Moneypenny's chat floats over the page, on the web and the desktop: a panel moved by its bar,
  resized by its edges and corners, and docked on the left or the right. Its place, its size and the docked
  side are kept with the person's other settings (`[oo.chat]` `layout = "floating"`, `side`, `float_left`,
  `float_top`, `float_width`, `float_height`, `min_height`) and the panel stays inside a smaller window.
- Outer Office: **Pop out** is a window of its own that is another view of the running app (Flutter's windows on
  the desktop; on the web a browser window with a view added to it, over caney's windows and a multi-view start of
  the page). It reads the page's own conversation, so there is no second sign-in and nothing is copied between
  pages; closing it brings the chat back where it was with its draft. Where a window cannot open, she floats in the
  page and says why once.
- Outer Office: the web page leaves why it has no views for the app (`window.caneyViewsReason`, caney's start), so the
  chat says which cause it is; a window of its own opens in Chrome, Edge and Firefox, and in Safari she floats in the
  page; caney is pinned at `034fbee`, which changes only caney in `pubspec.lock`.

- `ai6ctl secret migrate NAME --to registry [--dry-run] [--scope S] [--station ID]` moves a secret a `[secret.NAME]` record reads from a file into the sealed Registry under the same name: a Station checks the trust root and that every Station of the scope can open the envelope, seals the file's value, points the record at the Registry (keeping `env`, `operations`, `green_ink`, `kinds`, `targets`), leases it once and compares a digest with the file's, never the value; a failed lease or differing digest restores the record to the file and removes the sealed value. The file is kept and the answer says it may be removed once the lease verified. `ai6ctl secret list` also shows each record's storage (`file`, `registry`, or its provider). New: `SecretRequest::Migrate`, `SecretHome`, `SecretMover` (`Vault::serve_requests_with`), `StationMover`, `Vault::check_recipients`, `VaultError::Migration`, `SecretListing::definitions`, `SecretOutcome::would`.
- Outer Office answers a Run's secret prompts: its own device key (a non-extractable WebCrypto key on the web, an owner-only P-256 file opened through `ai6ctl secret-device` on desktop), a trust store on the device (`[oo.secret_prompts] roots` seeds it; "only this key" is offered first and widening asks again), the chain check of the vectors file in Dart (the Rust and Dart tests read the same `secret_prompt_chain.json`), and on a Run's page claim, release, takeover and the request and show cards, each drawn only after its chain checked. New: `GET /v1/user/secret-prompts/trust` (the gateway's device-signing certificate and the signed revocations), `generation` on a claim (`409` when the claim moved since the person looked), `ai6::directorates::q::sealing::prompts::take_claim_at`, `Trust::revocations` and `ai6ctl secret-device`.
- A Station's checkout of an Operation can be mapped per Station: the `station` record's `[ops]` gains `paths.<operation> = PATH`, which replaces that Operation's `path` on that Station (before `[ops] base` roots a relative one), so a shared Operation no longer needs one absolute path that fits every host. The Station reports its checkouts from the mapped paths, `GET /v1/user/roster/operation/{id}/effective?station=S` adds `station` and `checkout`, and `ai6ctl operations show ID --effective --station S` prints the path that Station uses.
- An operator can retake a failed Source Mission: `ai6ctl mission retake ID` (the `retake` control, `ControlAction::Retake`, `POST .../missions/{mission}/actions`) queues the failed Mission of a still-linked item again as its next run, tied to the failed Run: one retake per failed Run, so a second ask for the same Run (two people at once, or one request sent twice) is refused naming the first. It needs `mission.create` on the Operation (checked at the gateway; the Station acts only on a control the gateway recorded for that Mission and Operation) and is audited twice: `mission.retake`, the ask at the gateway, and `mission.retaken`, which names the Station (`resource`), before that Station acts. An ask for a Run a newer one has replaced is refused, as any other control for it is. It does not count against the Source's `retakes`, which only its automatic retakes use: operator retakes are counted apart on the brief (`BriefData::operator_retakes`: `count` and the `last` one's Run, person and time) and survive an automatic reopen. Outer Office's Mission menu offers Retake on a failed Mission to a person with `mission.create`. New: `ControlAction::Retake`, `BriefData::operator_retakes`, `OperatorRetakes`, `OperatorRetake`.
- A brief held only for the intake rate shows why and until when: the held-brief summary (`GET .../held-briefs/summary`, `ai6ctl held-briefs summary`) gains `reason` (the Station's count-and-limit wording) and `eligible_at` (the hold time plus the Operation's `rate_hold_hours`, capped at the vetting rate window; absent when `rate_hold_hours = 0` keeps it for a person), and Outer Office shows it on the held brief. The Station re-reads `eligible_at` from the Operation's settings every sweep, so a changed `rate_hold_hours` moves it without holding or ingesting the brief again. `ai6ctl held-briefs summary` prints two more columns, `ELIGIBLE_UNIX` and `REASON`. `VettingStore::set_held_eligible_at` and `HeldBrief::eligible_at` carry it in the Registry.
- `[registry] pool_size` (default 2), `statement_timeout`, `lock_timeout`, `idle_in_transaction_timeout` (each a quarter of `headquarters_lease` unless set) and `checkout_timeout` (default 0, wait as long as it takes) set a database's connections and PostgreSQL timeouts. A Station's Registry and configuration roster that name one database now share one handle: opened once, its schema checked once (`ai6::SqlDatabases`). A bootstrap policy judges the five as `registry.<name>`.
- `LeaseStore` (`ai6::directorates::registry::leases`, part of `RegistryBackend`): named leases on the Registry's clock, in the SQL Registry's lease table (coqui-db's `Leases`) and one file each in the file Registry. The gateways keep the write lease of a Run in it, as `gateway-write:<run>`, held by a connection sealed under the relay key the gateways' documents are sealed with; a lease held by a gateway that is not up, or by a holder no gateway sealed (planted by a writer of the database, or changed), is taken over, as before.
- A Run's secret tools: a `field` or `00` Run lists `secret_request`, `secret_use` and `secret_show` from `coqui-acp-secrets`, one `Secrets` per claim of the Run's secret prompts, opened when the Run is bound, renewed at each change of claimant and ended however the Run ends, so the Agent holds a handle and the value never enters its context, a tool result, the ledger, a log or the Registry. Using a secret (writing a file, a command's environment, showing a command's output) raises green ink of the new kind `secret-use` with the whole action, which no class authorisation approves. `ai6ctl run secret-prompts answer RUN` is the person's device at a terminal: it claims the Run, reads values with no echo and seals them to the Station's key. `ai6ctl` gains `coqui-acp`, `ring`, `zeroize` and `rpassword`; `ai6` gains `coqui-acp-secrets` under `cables-mcp`.
- The loadout catalog shows the equipment and secret reference scopes of each entry, including Station-scoped entries, and the charges, open Missions, roles and assistant settings using it. `ai6ctl loadouts list`, `show ID` and `preview --agent A --operation O --loadout ID` read the new `/v1/loadouts` and `/v1/loadouts/preview` routes. The preview combines chosen entries and applies effective clearance and exposure policy without launching a harness or leasing secrets. Outer Office shows the catalog and assigned-work previews in Quartermaster and links each assignment in the Agent hub to its catalog entry.
- `universal-exports` starts with no `ai6.cfg` and no keys when its `listen` is loopback (the default): it makes its Station token as `station-token` in its state directory (64 hex digits, no access but its owner's; never printed), takes `http://<listen>` as its public origin (`https` with `[unex.tls]`), makes the link and pages keys it would otherwise stop for, and, when its `unex` record names no way to sign in, signs the host's own accounts in (`coqui_access_system`, found beside the program like the Station's libraries) with the OS account that runs it as chief. A Station of the same user on the same host, with no `station_token` of its own, reads that token and publishes to `[unex] url`, else to `http://<listen>`; a token file open to other users is not read. A listener beyond loopback still requires `public_origin`, `station_token` and every key, and `config check` fails without them; with a loopback first start it says what the start would make and changes nothing. New: `ai6::bootstrap::local_token`.
- Outer Office's empty states say where to start: the sign-in with no method says the computer's own accounts sign in once their library is found, and an account with no Operation is offered "Register this folder" and then "Give the first task", on the web as on the desktop.
- A fresh install works with one harness logged in: a Station finds its provider libraries beside the program (its own directory and `../lib/ai6`) when `[station.plugins] paths` names none, and the unscanned default is reported in the scan summary (`scanned`) and the start-up log. On an empty roster the first start writes one Agent per harness found on the `PATH` (`007`, `008`, ...), and with no charge at all `[charge.m]` and `[charge."station:*"]`, kept by the first of them; a registered Operation that names no charge is given `operation:<code>`, kept by an Agent of its own that holds `00` on that Operation (a new Operation that sets no `clearance` ceiling is given `00`). Seeded once, only into an empty family, through the configuration provider's writer, audited as `config.seeded`, never overwriting a record; a configuration directory takes no change, so with no `ai6.cfg` and an empty configuration directory the provider is now a SQLite file `ai6.db` there (a directory that holds files stays the provider, and a Station on it says it seeded nothing).
- The shipped policy `attended` beside `default` and `open`: the default profile with Moneypenny refused beside Missions that run on her own host (`use = "attended"`).
- Registering a child Operation that names no `clearance` keeps the ceiling it takes from its parent: the gateway seeds its charge only when that ceiling is `00`, instead of writing `00` into it, which a parent that locks its ceiling refused, failing the registration.
- `ai6 plugins pin --import`, written on a Station with no pin, lists the libraries it finds that the first pin leaves refused: a Station holding any pin runs `strict`.
- M heals a Station that went dark: `station_heal { station, reason? }` asks the Station's node for `status`, then `logs`, then `restart`, and waits `[node] health_wait` for a check-in later than the one the heal began from; a Station that does not check in is rolled back to the release before and given the same wait again. Every ask is audited first as `station.host.act` by `charge:m` and judged by the repair profile, the heal is bracketed by `station.heal.begin` and `station.heal.end`, and a step the profile holds for a person files a request and ends the heal there. The outcome is a Report of M's scope, kind `station-dark`, with the steps and the last lines of the Station's log as data; it closes itself (`no_action`, by `charge:m`) when the Station has checked in after the check-in it was filed from, in the heal or at M's next pass. M's standing context sends `station-dark` to it.
- A Station's charge heals its own Station: `restart_source { source }` polls a failing Source (and its Tracker) at once with its provider built afresh, answers whether the poll finished and what it failed with, and is audited first as `station.source.restart`; a Source the Station does not poll is refused. The Station charge's standing context names it with `provision_theater` (re-provisioning a Theater) and `tidy_safe_house` and `host_exec` on `local` (clearing space), and asks it to check each result and say what it did with `file_report`. New: `PollBoard::ask_restart`.
- A charge's harness asks are judged when no person is attached, where every one was refused: its Run works on its Station's host as the Station's account, so a shell command it asks leave for is the `exec` verb, a file change `write`, a read or search `read`, and the profile in force judges each by `host.unattended` and `host.permitted` (the `default` profile takes them) and the Agent's clearance (a clearance that runs no commands refuses `exec`, `read` clearance refuses what changes anything). A verb the profile holds for a person is refused naming the rule, not filed as a request, because the harness's turn waits on the answer; a tool of the Run's own AI6 servers and `think` are allowed, and any other tool no verb covers is refused. Every answer is audited first as `station.host.ask` by `charge:<scope>` with the tool, the command or path, the decision and the reason, and an ask whose record cannot be written is refused. A person attached still answers first. `docs/charges.md` says what a Claude and a Codex charge can do on the host.
- M acts on every Station's host and on every Theater: `station_host_read`, `station_host_write`, `station_host_list` and `station_host_terminal` join `station_host_exec`, and each takes `theater` to act on a Theater the Station manages (Headquarters dials the Theater by the way its record names; an unknown Station or Theater is refused). Each act is audited first as `charge:m` with `station=` and `theater=`, and judged by the profile's `repair.*` facts, which now name the `terminal` verb (the `default` profile takes it unattended); a verb a profile holds files a request. `HostRun` gains `client`, the way to files, commands and terminals on a Station's host or Theater.
- A Station's charge acts on its own host and on the Theaters its Station manages: `host_exec`, `host_read`, `host_write`, `host_list` and `host_terminal` (one terminal open per target, driven by `open`, `send`, `read` and `close`) take a `target` of `local` or a Theater of this Station, and any other target answers as unknown. They go through the transport a Mission's Run reaches the Theater by, check that this Station still runs the charge, and are audited first as `station.host.act` with the actor `charge:station:<id>` (a written file by its size and SHA-256, a Theater as `theater=<id>`), refusing the act when the record cannot be written. The profile in force judges each verb by the new facts `host.unattended` and `host.permitted` (the `default` profile takes `exec`, `read`, `write`, `list` and `terminal` unattended; a profile that holds one files a request, decided as a repair's is, and a verb outside `host.permitted` is refused naming the rule). The Station charge's standing context names the tools. New: `EffectivePolicy::judge_station_host`, `HostFacts` and `HostService::gate`.
- Storing a `theater` record whose `access` names another Station's host writes, through the gateway, the signed `station:<managing Station>` grant on that host's node (`[unex.gateway] theater_grant`, `info`, `fs.read`, `fs.write`, `exec` and `shell` by default, and `theater_grant_roots`), audited first, after the person is checked to hold `station.host.grant` on the host's Station and the policy in force has judged the grant; removing the Theater or storing it with another host takes the grants it made away. New: `Theaters::host_station_of`.
- `[unex.link] webtransport`, a UDP address (default none, so no port is opened): the gateway also listens for Station links over WebTransport, and `GET /v1/links` (a guatiao value, asking for no proof) lists the transports a Station may dial, WebTransport first when it is offered and the WebSocket always. A Station dials the transports the document lists, and uses the WebSocket when the path to WebTransport fails; a certificate or key that is refused never falls back. Stations and the gateway are deployed together: the gateway answers the document and a Station without it reads the gateway as unable to link.
- A Codex thread that is given tools is refused at its start, naming both paths, when the `codex` executable it resolves to has no `codex-code-mode-host` beside it: without the host every `exec` call fails, and the thread, which reaches its shell and MCP tools only through `exec`, cannot act (a charge on a Station without it failed every turn for weeks). A Station reports the same as a `tool-host` entry in its `degraded` list (`AgentHandler::companion_programs`, `programs::missing_companion`).
- A loadout is a catalog entry named for its purpose, not an Agent: `[loadout.<id>]` has no Agent field, and the entries a Mission's Runs are handed are the ones it is assigned. `POST /v1/user/operations/{operation_id}/missions` and `ai6ctl missions create --loadout ID` (repeatable) take `loadouts` as a request (it needs `config.read` on `config:loadout`; the brief carries it as `data.loadouts`). A role's optional `loadouts` list is the entries its Agents accept: an assignment of another is refused when it is made, naming the role, and again when its Run starts. Each Run record keeps `loadouts` (each `id` and `revision`, a digest of what it was handed), and `ai6ctl missions show` prints a `LOADOUT` line for each.

### Changed


- A Station's Bohío node shares the Station's own ports instead of listening on a port of its own: a Bohío socket (first byte `0x00`) arriving on the API port or the peers port is handed to the node the Station serves in process, while HTTP (an ASCII letter) and TLS (`0x16`) go where they went and any other first byte, or none within `[node] first_byte_wait` (new, 10 s; the peers port uses `[peers] handshake_timeout`), is closed; past `[node] first_byte_waiting` (new, 256) silent connections on the API port, the one that has waited longest is closed. With no node in this process (a separate `ai6 theater serve`, or `in_process = false`) a Bohío socket is closed and logged at most once a minute. A Station whose record lists `[node] listen` still starts and still binds those endpoints (deploy notes: list every host that has one, and delete the entry once its clients use the Station's ports; its firewall rule can go then). New: `ai6::station::node::shared_port` (`Arrival`, `classify`, `Handoff`, `Shared`), `Running::handoff`, `StationConfigBuilder::node_handoff`, `PeerService::node_handoff`, `NodeLimits::first_byte_wait`.
- A Station's own state files are guatiao values in guatiao's wire form, not hand-written JSON: the sealing trust (`sealing.trust`), the marks (`sealing.marks`), the revocations it kept (`sealing.revoked`), the identity succession (`identity.succession`) and the peers' addresses (`peers/addresses`); the last two were `identity.succession.json` and `peers/addresses.json` and are renamed, since they no longer hold JSON. A file is the bytes of `to_bytes_of` of its value; the trust file still lives beside the Registry, so a Registry write cannot change the roots a Station trusts. A Station reads only the new encoding: `ai6 identity rewrite` converts the files an earlier release wrote, once, with the Station stopped (`--trust-file PATH` does a gateway's pinned file and its revocations), keeps each old file as `<name>.before-guatiao` until the next start reads the new one, and a second run changes nothing. `ai6 config check` names a file still in the old encoding, or still under an old name, by its path. A Station that meets an old-encoding file, or one of the two under its old name, refuses to start and names the file and `ai6 identity rewrite`; it never reads one as empty. Certificates, the epoch statement and a signer file's `.cert` stay JSON text: other programs read them, and the Registry carries them.
- The shared loadout migration reads every Station's catalog before marking the Registry's briefs, charges and assistant settings migrated. Starting a Station with an empty catalog first still migrates work using entries stored at another Station.
- A Station serves its Bohío node by default (`[station.node] in_process = false` turns it off; a running `ai6 theater serve` still takes precedence), and the node's defaults open no listening port: `[node] listen` is empty and `[node] dial` is `["headquarters"]` (it was `tcp://0.0.0.0:17630` and none), so the node dials Headquarters and no firewall changes. Every Station whose signed record names its key is accepted by a node with no permission, so the link it dials is let in; nothing is granted, not even `info`, so a Theater placed on another Station's host over that link stays unreachable, naming the grant to make, until a grant to `station:<id>` holds what it needs. A Station certified `--headquarters` that holds the lease is Headquarters on every node without being named (`[station.node] headquarters_any`, default `true`; naming Stations in `[station.node] headquarters` still limits Headquarters on that host to them, and `headquarters_any = false` with none named gives no Station the Headquarters grant): a writer of the Registry cannot make itself Headquarters, because eligibility is a root's signature, not a lease row. The `default` profile's `repair.unattended` and `repair.permitted` gain `exec`, `read`, `write` and `list` and its `repair.unattended` takes `install` and `rollback` too: M's `station_host_exec`, `station_repair install` and `rollback` run unattended, audited first, where they waited for a person; `power` and `account` stay held. A person who wants a decision chooses a profile that holds those verbs. New: `TrustConfig::headquarters_any`, `RunConfig::headquarters_any`, `NodeBootstrap::headquarters_any`, `RepairFacts::VERBS` names `read`, `write` and `list`.
- The `default` policy reports Moneypenny beside Missions that run on her own host (`facts.assistant.beside_local_missions`) at every start, with its reason, and places her, where it refused her; `attended` refuses it as `default` did. `Install::read` takes the `attended` document as its second argument.
- Charges settle what they report. The bell of Outer Office counts every open item the gateway found (the summary's totals) and says how many more are not shown, where it counted only the 100 listed (`[timeline] attention_items` stays the size of the list), and the Reports page reads a scope past one page (`GET /v1/reports?scope=…&offset=N`, `more` in the reply). M's charge assesses the `m` scope and any scope with no charge of its own, and a Station's charge its own Station's, with `assess_report` and the new `open_reports`: audited first as the charge, `no_action` closing the Report with the reason as its resolution; each charge closes the notices it filed once they are handled. `notify_person` and `raise_flag` take a `subject` and a `condition`: one Report per subject (the open one is updated, with `occurrences` and `last_reported`), and a notice about `station-dark`, `charge-lapsed`, `charge-failed`, `source-poll-frozen` or `station-health` closes itself, with the time and reason as its resolution, when AI6 sees the condition clear. The count of unassessed Reports that M's charge is given leaves out the Reports charges filed, so its notices no longer grow the backlog they report.
- The GitHub, GitLab and Jira Sources share one HTTP layer, `ai6_api::source_http` (also `ai6::source_http`): request sending, the typed JSON read, the rate-limit wait, path-segment encoding and `Link`-header paging are no longer copied three times. A `Link` header is read as RFC 8288 says (a comma in a target or in a quoted parameter, a `rel` that lists several relations, an unquoted `rel`), where the copies split on every comma; Jira's requests now carry the `User-Agent` `ai6-source-jira`. Wait settings and refusal messages are unchanged.
- Network policy, approval expiry, evidence freshness, timeline detail keys and Run hub event kinds use guatiao-derived vocabularies with their established wire and stored spellings. Rust callers spell `NetworkPolicy`, `OnExpiry` and `Freshness` through `ai6_diptel::word_of`; unknown timeline keys and hub event kinds retain their names and data.
- An Agent's promotion tally counts per Agent and per the model of the route each Mission ran on. An Agent whose routes name several models keeps one tally for each (before, it was read under the routes' joined names and stayed empty), one moved from a model to routes keeps the tallies of the models it already ran, and a promotion is judged on the route model with the fewest Missions done, since the Agent holds one clearance on all its routes. Tallies already filed keep their key: a tenure is the model its Runs launched with, as before, so nothing is rewritten.
- Moneypenny's tools and her confirmed proposals call the gateway's own handlers in process, with the person's bearer and the handler's own scope and role checks, instead of building the 254-route router and sending an HTTP request for each call; a stored outside-assistant proposal keeps its tool arguments as a Guatiao value (rows written before still read). `Gateway::router()` starts nothing any more: the pages sweeper, the host-access loop and the conversation log start in the new `Gateway::start()`, which `serve_loopback` and `serve_tls` call (a caller that serves `router()` itself calls it once).
- Outer Office reads and writes `ai6.cfg` through `guatiao_serde`, the library the Rust programs read it through, in whichever of TOML, JSON or YAML the file is, in place of its own TOML and YAML packages (`lib/settings/config_format.dart` is gone). A TOML date or time now reads as the text the Rust reader gives (`1979-05-27`), where the old reader gave a package object, and YAML's `0o17` and `017` read as the Rust reader reads them (`test/fixtures/config_format_vectors.json`, written by the Rust test of `ai6::bootstrap::format`, holds both). Saving the address or the `[oo]` settings into a YAML file rewrites the file, so its comments are not kept (a TOML file keeps its comments; a JSON file never had any). The four guatiao Dart packages move to the revision of the Rust crates, and the web build's module (`web/ai6_guatiao.wasm`) is guatiao's application library, which carries the forms and the JSON, TOML and YAML surfaces together.
- Outer Office keeps a person's `[oo]` choices in one place, their `oo-preferences` record at the gateway, over the deployment's `[oo]` defaults, on desktop and web alike; the app decodes the value its generated `OoSettings` class describes, and Account → Preferences draws the form from the same schema. The device keeps only the last theme (`oo.pre_sign_in_theme`), for the screen before sign-in. The first sign-in after an upgrade moves the earlier appearance, table and chat choices into the record, keeping any field it already holds, and a save sent with an older settings version is refused, so one device does not overwrite another's edit.
- The SQL Registry's schema is version 2: the Headquarters lease is the row `headquarters` of `ai6_leases` (coqui-db's `Leases`), `elect` is `Leases::acquire`, and the step that makes the version moves the old table's holder, expiry and term into it and drops `ai6_headquarters`. Run the new build on every Station and gateway together: an earlier build refuses the newer schema. coqui-db is at 176b23c.
- The gateway's key files are secret references in `ai6.cfg`: `[unex] agent_link_identity`, `[unex] browser_link_identity`, `[unex.liaison] identity` and the new `[unex] pages_key` name a secret as `station_token` does (`{ provider = "file", key = "..." }`, or `env`, `system`, `bitwarden` or a loaded provider). A link key is the PEM text of its PKCS#8 key; `pages_key` is the 32 bytes as base64 text. A deployment that sets none keeps working: a key `ai6.cfg` does not name is the file earlier releases made, at `moneypenny/agent-link-identity`, `browser-link-identity`, `liaison/identity` and the pages directory's `.key`. To move a key, store the file's contents in the provider (`base64 -w0 .key` for the pages key), name the secret in `ai6.cfg`, run `universal-exports config check` and restart. `config check` prints a `key <setting>` line for each key saying how it moves, and an `error` line for a key that is neither named nor present. The gateway now stops at start, naming the setting, when it does not find a key, named or not, where it used to make a new one; `universal-exports config make-keys` makes each key `ai6.cfg` names that its provider does not hold yet and stores it there, once, before the first start. New: `universal_exports::gateway_keys`, `Gateway::{browser_links_with, agent_links_with}`, `liaison::LinkListener::start_with`, `PagesConfig::key`, `PagesKey` and `ai6::bootstrap::{GatewayKey, PAGES_KEY_FILE}`; `KeyFiles::new()` takes the files with `.file(path)`.
- A Theater's look for ambient credentials takes the variables it reports from the Claude Code and Codex account providers (every variable they say holds a secret, so `ANTHROPIC_AUTH_TOKEN`, `CODEX_API_KEY`, `CODEX_ACCESS_TOKEN` and the cloud-provider keys they clear are reported too) and the login files' names from the harness crates, and a login's token claims are read by `coqui-acp-harness`'s reader instead of a copy.
- Every outbound HTTP client of AI6 (the Station's calls to Universal Exports, the pairing and host calls, the URL probes, the model checks, the GitHub, GitLab and Jira Sources, `ai6ctl`, and a Liaison `wss://` peer) goes by the system's proxy settings and trusts the operating system's certificate store, through `coqui-syshttp`: a company's proxy (a PAC script, its login, `HTTPS_PROXY` and `NO_PROXY`) and a certificate authority installed in the system are honoured with no setting. `[unex] ca_file` and a Source's `ca_file` now add their authorities to the system's roots, not to a bundled list of public roots; the account fetch keeps its own connection and address guard and trusts the system's roots.
- The messages of the Station-gateway link are guatiao values in guatiao's wire form: `Hello`, `Welcome`, `Publish`, `Reply`, `Order` and `Done` derive guatiao, a terminal frame is a bytes field of its `Publish`, and the gateway's controls and terminal input go on `orders/1` streams as one `Handed` message (the order and its guatiao frame as it is) answered by a `Done`. The hand length prefix (`frame`, `unframe`), the JSON headers and the A2A tasks with base64 frames between a Station and the gateway are gone, and so are `ai6::wire::link::FRAME_MEDIA_TYPE` and the Station's `coqui-a2a` dependency. Formats stay version 1: a Station and the gateway are deployed together.
- Outer Office signs in through the shared sign-in screen of caney: the methods the gateway offers (password, one-time code, recovery code, organization sign-in, and a passkey in a browser) are tabs, or a picker on a narrow window, and the wallpaper is drawn by the screen with the theme's colours. The steps, refusals and waits are as before. The page keeps its "Sign in" heading and wordmark, Continue stays disabled while a field is empty, the account field offers the username and email autofill hints, the password has a show/hide button, and refusals and Start again sit in the panel; the wallpaper's credit is the screen's own label. The one-line hint about directory accounts and access keys is no longer shown.
- Moneypenny's conversations take their loadouts from `[assistant] loadouts`, the way a charge takes `[charge.<scope>] loadouts`: her harness is handed the environment of those catalog entries combined in the order listed, and none by default. A Station that has an entry named `moneypenny` writes it into that list once, at start.
- A Station that starts with a loadout entry named for an Agent's codename writes it into that Agent's open work: the loadouts of its queued and claimed briefs (`BriefStore::append_agent_loadouts`, on the file Registry, SQLite and PostgreSQL), of the Missions it holds that are not finished and of the charges whose `agent` it is. No Agent default is set, a Mission or brief whose loadouts a charge assigned keeps them, records only change (a Run in progress and its leases are untouched), and the step runs once, the Registry keeping that it did (the shared briefs and charges once, each Station's Missions once), so work a person creates afterwards with an Agent and no loadouts is left alone.
- The charge chooses a Mission's Agent and its loadouts together, and several loadouts combine in the order listed: `assess_report` takes `agent` and `loadouts` with a `mission` verdict, a conflict between two loadouts (a different sandbox, a different value of one variable) is refused at the assignment naming both and the item, and a role's `loadouts` list still restricts. An Agent has no loadout and there is no fallback to an entry named for its codename; the `loadout` key of an Agent record is read and ignored. `[charge.<scope>] loadouts` names the loadouts of a charge's own Runs. A Run records every loadout's ID and revision, `ai6ctl missions create --loadout` is repeatable, and a choice that differs from the creator's request is written on the timeline.
- A charge turn whose harness tool calls all failed names the failure (how many, and what the first said, bounded) instead of "none of its tools answering a call", which stays for a turn that attempted none; a handler reports a failed call as an `ai6::TOOL_FAILED_EVENT` event.
- A failed charge turn holds the charge back for `[scheduler] retry_backoff` doubled for each failed turn in a row, up to `retry_backoff_max`, not a fixed `retry_backoff`; a good turn starts it again. The wait, the last failure's words and whether its tools answered are kept in the charge record (`failing`; a record without it reads as none), so a restart or a takeover keeps the charge degraded and waiting. A turn that ends well but called no tool does not end a run of turns that failed with none of the tools answering.
- Moneypenny's tool connection is checked before her harness starts or resumes: the Station lists the tools her endpoint serves to the conversation's token, and a harness that cannot reach it, is refused, or is not shown `profile` and `attention` is not started; the message is refused as `tools-unavailable` naming transport, authorization or the missing tools. The `station` record's new `assistant_tools_url` sets the address her harness reaches her tools at (the address the Station publishes to when unset).
- "Sources checked" in a Moneypenny conversation counts only the reads of her data tools that answered. The gateway tags each read with its source, scope and whether it answered; Outer Office lists the sources with their scope and time and shows the attempts that failed as coverage gaps. A shell call, a refused lookup and her reference pages are no longer counted.
- A login a Run writes back is kept only when it is the pool account's, for a kind whose login files name no account. The Station asks an `AccountReader` (`LoginDesk::account_reader`) whose login each copy is with the copy's own token, and keeps it only when that is the account the home was written for; a copy of another account, or one whose account cannot be read, leaves the previous login in the Registry and the home, and the log names the pool account and never a token. Claude Code's login holds only opaque tokens, so a Station reads the account of each Claude copy from Claude's OAuth profile (`/api/oauth/profile`, asked with the copy's own access token) and holds it to the account the home was written for; Codex's login files name the account and were already held to it. A Claude copy whose profile is refused (401, 403, a login or profile that is not what Claude issues) is not kept, and the previous login stays. A profile that cannot answer now (network failure, timeout, 429, 5xx) neither keeps nor replaces the copy, since Claude rotates refresh tokens and the Registry's older login may no longer work: the renewed copy stays in the home, a look does not ask again for `[accounts] login_read_retry` (60 seconds), and the home of a finished Mission is kept for up to `[accounts] login_read_keep` (an hour, counted across a Station's restarts) for a later look before the copy is dropped with a warning. When the pool account's own login cannot be read (a token with no profile scope), its copies are kept unchecked and the Station warns once per home, naming the pool account and never a token.
- The Codex handler's new setting `limit_kinds` (`usage_quota`, `rate_limit`, `credit` and `context_window` by default) names the Codex errors that limit an account; an error of a kind not listed is no limit, and a list other than the default is judged by the default policy (`provider:agent/codex` `limit_kinds`). Two kinds the earlier reading counted as limits are not any more: `unauthorized` marks the pool account as needing a sign-in (`AccountState::sign_in_needed`, shown on the pool board as `sign_in_needed` and by `ai6ctl pools` in a `SIGN_IN_NEEDED` section; it is passed over by every claim and does not return after the fallback wait, and a login sealed or renewed clears it), and the Mission moves as it does for a limit; `serverOverloaded`, `flexUnavailable` and `policyCapacityUnavailable` fail the turn with the server's words once Codex gives up on them (an `error` with `willRetry: true` is left to Codex's own retry), so the Mission's retry policy applies and no account is marked limited.
- `[assistant] conversations_private` (default `true`) keeps every Moneypenny conversation off a route marked `trains_on_input`, as a private Operation is: the route list says why a route was passed over. Set `false`, the route may carry her conversations and the default policy lists the value as outside it (`assistant` `conversations_private`).
- The agent terminal kind (`AgentTerminal`, `TerminalRun`, `Spec`, `ExitInfo`, `JsonLines`, `StreamLine`, `TerminalOutputLimits`), `Limit` and `OpaqueJson` are declared in `ai6-api` and re-exported by `ai6` at their old paths, and the terminal the Claude Code and Codex handlers shared as two copies is one module, `ai6_api::handler_terminal`. The terminal kinds keep their plugin floor hashes. The Station's doubling waits (start retries, the publisher's retry and pause, the claim backoff, the egress accept loop and sign-in retries) are one `Backoff`.
- The `acp` handler's settings `tools_limited`, `tool_profile_flag` and `tool_profile_mcp`, `tool_profile_files`, `tool_profile_commands`, `tool_profile_web`. A conversation with Moneypenny on an `acp` agent that declares neither `tools_limited` nor `tool_profile_flag` is listed by the default policy as outside it (`facts` `assistant.without_tool_limit`, naming the Agent), and a profile a person chose may refuse it. With `tool_profile_flag` (Grok: `--agent-profile`) the handler writes a profile of only the tools her loadout allows for each Session, on a resume too, and removes it when the Session ends.

### Changed


- A private overlay that another overlay `requires` now keeps a route marked `trains_on_input` out, as one named in a loadout or an Operation always did: the route choice follows the `requires` of the overlays the Station holds, and a Run's start is refused, naming the overlay, when what it is issued after the fetch holds a private one.

- Bearer tokens, attach tokens, tickets, page capabilities and the loopback relay tokens are made by `coqui_access_kit::secret::generate`: 256 random bits as 43 URL-safe base64 characters (they were two UUIDs, 244 random bits, as 64 hex or dashed characters), and every comparison of one is `secret::same`. A token made before the change is still accepted as the string it is.
- A Run's `web.policy` is a `NetworkPolicy` (`denied`, `limited` or `open`), the type the `[assistant]` table and an Operation's `web` already used, so a policy that is none of the three is refused where it is read, where an unknown word was read as `denied`. The spelling on the wire is the same.
- The GitLab Source's tree read for issue templates asks for `page_size` items a page, as every other listing does, and stops at a page shorter than that.
- The GitHub, GitLab and Jira Sources take the wait for a rate-limit refusal that names none from a setting, `rate_limit_wait_secs` (60 by default; 0 is refused), where it was 60 seconds in the code.
- `ai6ctl approve --answers` and the file roster read a document's format through the same detection as every other configuration document (`anycfg`): a first line `#!json`, `#!yaml` or `#!toml`, a `%YAML` marker, or the extension; a file holding only such a first line is read as an empty document of that format.
- The Station keeps one HTTP agent for each of its links to Universal Exports (host requests, pairing, Source reads, MCP tool listings and the assistant desk), and one for the Cables of a Run it relays, so a connection and its TLS handshake are reused between polls and requests.
- `tools/sdk/check_lock.py` refuses a library the Flutter app pins at a different git revision than `Cargo.toml` does, unless `tools/sdk/library_pins.txt` lists that exact pair.
- The Station's clearance, lockable-setting, compartment, policy, Mission, Report and other closed word vocabularies are guatiao-derived enums. The Rust API uses `ai6_diptel::from_word` and `word_of` for their established spellings, including the stored approval and signing words.

- Moneypenny event kinds use `AssistantEventKind` with guatiao-derived values and schema; the `AssistantEvent::kind` field and constructor take the enum. All 14 existing wire words stay the same, and `Other(String)` preserves an unknown kind from a newer sender.

- `RunState`, `ControlAction`, `TerminalDirection`, `PoolStrategy` and `CredentialsSource` are derived vocabularies (`ToValue`, `FromValue`, `Schema`) with the spellings they had; their hand-written `as_str` and `parse` are gone (`ai6_diptel::from_word` and `word_of` read and write one), and `PoolStrategy` becomes the pool crate's `Strategy` through one `From`. The wire vectors are unchanged.
- The settings notices a Station and the gateway report are typed values, not sentences. Each carries its `class` (`configured`, `risk_status` or `fallback`), a `kind` (`non_default`, `unencrypted`, `open_to_others`, `made_private`, `plugin_unpinned`, `plugin_mismatch`, `not_applied`, `unavailable`, or a kind a newer sender names), the `path` of the setting, its `value` and `default` as shown, a `detail` and the `scope` it was found in. `settings.notices` of `/v1/stations`, a Theater's `notices` and the check-in's `intake_non_default` are lists of them where they were lists of sentences, and `ai6ctl` and Outer Office write each as one line made from its fields. The class of a notice comes from the code that reports it; no wording is read back, so a change of words cannot change a class. A handler's report of its settings (`AgentHandler::weakenings`) and the plugin scan's `notices` (formerly `weakened`) carry the same type. The handler kind's plugin floor hash moved with it, so handler libraries are rebuilt with the Station.
- The SQL Registry and roster run on the shared `coqui-db` library instead of a copy of its connection, transaction, TLS and migration code. The tables, the lock key of the migration and the revisions are as they were, so a database a Station already runs opens unchanged. `ai6::PostgresTestSchema` and `ai6::directorates::registry::sql::redact` are gone: tests use `coqui_db::testing::TestSchema` and the gateway's messages use `coqui_db::location::redact`.
- A finding names the Run and interval that produced it, and verification flags one that is not fresh coverage of the Run it is kept on. `Evidence` carries `run`, `collected` (`from`, `to`) and `prior`; the Station's probes fill the first two, and a finding another Run read, one read before the Run's window began, one that names no Run, and one marked `prior` (context carried over on purpose) do not count as coverage of a deliverable: a charge's `done` is held with the reason and the deliverable is read back for this Run. A deliverable written `accepts_prior:` before its kind (`accepts_prior:file:out.txt`) takes a finding marked `prior` too; the default does not. A Mission's run detail shows the same as `evidence_flags`, and `ai6ctl mission` / `ai6ctl missions probe` print `RUN`, `COLLECTED` and `FRESHNESS` beside each finding.
- An item whose Mission was deleted reports `Ingest::Retired`, with the Mission, its handle and its Operation, where it used to read as finished. The Station logs it once, notes it on the item's Report (an `evidence` link `retired:<Mission>`) and on the timeline, counts it in the poll's `retired`, and queues nothing; an item decided `mission` is claimed as dispatched, and tied to a Mission, only once its brief is queued, running or ended, so a retired item stays open to dispatch. Follow-up work on it is a Mission of its own under a new key (`source_items::follow_up_retired`, audited as `mission.followed_up`), and the deleted key is never filed again.
- A cancel names the stored records it was routed past. A Run record, lease, Station record or Headquarters record that cannot be decoded does not stop a cancel, and the control's status now lists each as `passed_over` (`family`, `key` when the read names it, `position` where decoding stopped, never a value); `ai6ctl` prints a `passed over, unreadable:` line for each and Outer Office adds them to the control's status line. The records stay stored unchanged; any other action still refuses naming the source. The formats stay version 1: the field is optional and omitted when empty.
- A wrapped harness's gate is re-opened once before it is called down. When the check after a Station resumes a Run finds the Cable forward on the Theater closed, the Station opens it again on the port the harness holds and checks again, writing `gate-renewed` to the Mission's timeline with the cause; a forward that cannot be opened again or still does not answer is `gate-unavailable` with that cause, and no gated step runs while the gate is down.
- A control's delivery and application are observable apart from the Station's heartbeat. A control's status carries `delivered_at` (when a Station took it) and `applied_at` (when it reported it applied), and one that waits out `[controls] ttl` expires as `expired_undelivered` (no Station took it; the reason names the Station and when it last checked in) or `expired_unanswered` (a Station took it and never answered), decided from the Registry's record in the write that expires it, on the file Registry, SQLite and PostgreSQL. `ai6ctl` says which and prints the times; Outer Office shows both in a control's status line, and a `409` on a control shows the gateway's own answer (the Run that holds the Mission, or that the Run it was for has ended) instead of "moved on to another Run". The status `expired` is gone. The formats stay version 1: the new fields are optional.
- A standing window's outcome is filed only for the window the brief is queued for. `BriefStore::finish_run` files an outcome for one Run, and the Registry refuses it (`false`, nothing filed), in the transaction or under the lock that would file it, unless that Run belongs to the brief's Mission and answered the window the brief is queued for now. A Station that observes an ended Mission whose standing brief was entered again for a later window leaves the brief `new` for dispatch instead of recording it done or failed with the previous window's Run and verdict.
- A Mission action takes a Run's UID or handle in the route as well as a Mission's. `POST .../missions/{mission_id}/actions` acts on that Run's Mission with the Run bound as the one expected: a Run that is no longer the Mission's current one is refused `409`, an ID that names a Mission and a Run is refused `409` naming both, and an ID that names nothing is `404` instead of being taken as a Mission ID. A control carries the Run current when it was asked for, and a Station, or the gateway when it hands out again what a restarted Station never reported on, answers `rejected: the Run it was for has ended` rather than acting on the Run that came after. The formats stay version 1.
- A verdict, a decision and a probe name the Run they judge. `POST .../missions/{mission_id}/verdict` and `.../verify` take an optional `run` (a Run's UID or handle) and `.../probe` an optional `run` query; `ai6ctl missions verdict|verify|probe` take `--run`. The Registry checks, in the same transaction (or under the same lock) that writes it, that the Run belongs to the Mission and Operation, is verifying (a verdict also takes a Run that ended done or held), and that its brief is still claimed by the Station that holds the Run at the generation it was launched under; it then writes the verdict, recommendation or probe request on that Run only. A mismatch is refused (`409`) naming the Run that holds verification, and nothing is written. Without `run`, the latest Run is judged as before, except that a latest Run which was lost gives way to the Run that holds verification, so a newer lost attempt no longer masks the Run that is waiting. An Operation's charge decides and probes the Run it read. The formats stay version 1.
- A Run is fenced to the claim of its brief as well as to its own lease. A Run records the brief's key and the claim's generation it was launched under; once the brief is claimed again, by this Station or another, the Registry refuses that Run's launch, renewals and writes, and the Station refuses its gate requests and tracker writes. The Run is quiesced, not cancelled: its harness is detached, and the Run keeps its lease, safe house and evidence for the holder of the brief to resume. The Mission's timeline says which claim took the brief.
- The Codex handler's new setting `escalation_under_sandbox` (`refuse` by default, or `allow`) decides what a command or file change approval request gets while the Run's loadout sets a sandbox, since Codex runs what is approved outside its sandbox. With `refuse` the request is declined before green ink is asked, the Agent is told why, and the Run's timeline records `codex.escalation_declined` naming the command; the loadout's profile stays applied. With `allow` green ink decides as before and the default policy reports the value as outside the profile (`provider:agent/codex` `escalation_under_sandbox`). A Run whose loadout sets no sandbox is not affected. Measured on Codex 0.164.0 in the Codex handler's `AGENTS.md`.
- A Moneypenny conversation's spend is kept as a running total on every entry of the log (`spent_tokens` and `spent_micro_usd`), so `[assistant.gateway] log_age` and `log_bytes` pruning older entries no longer give a long conversation its budget back after a restart. A log written before the totals existed is still summed from its turns.
- A charge's event about a Mission `verifying`, a `stuck` condition or the Station's `health` is marked seen only when a turn could act on it: at least one of the charge's own tools answered a call during the turn, and the turn did not end on a limit. A turn that ran with none, or ended `limit`, leaves those events waiting for the next wake, counts as a failed turn (so `[charge] failing_after` reports the charge degraded, naming it) and says so in the logbook (`unacted`).
- The Headquarters Station files a Report of kind `verifying_stuck` for the Operation of a Mission that has stayed `verifying` longer than `[registry.limits.stations] verifying_report_after` (24 hours by default; no floor; `none` never reports), on whichever Station holds it. It names the Mission, since when, the Operation's charge's Agent and that charge's last turn. One Report per Mission; nothing is failed.
- The budgets and once-only rules of the gateways that share a Registry (and the same `[unex] relay_key`) are the site's, not each process's. The tries at `POST /v1/auth/login` and `/v1/auth/resume` are also counted in the Registry (`login-tries`), so tries that alternate between gateways are refused after exactly the limit, and a try the Registry cannot count is refused with the `429` and `Retry-After` of a counted refusal. A Station proof's nonce is also taken in the Registry (`station-proof`): a proof accepted at one gateway is refused at the others, and `503` when the Registry cannot keep it. A Cable to a Liaison peer is carried once across gateways, under a claim in the Registry (`liaison-carry`), and a peer whose link is up at one gateway (`liaison-link`) is left to that link by the others' dialers. The document names are HMACs under a key made from the relay key, the times are the Registry's, a Registry that does not answer within the new `[unex.relay] registry_wait` (5 s) refuses the try or the proof, and the sweep also removes what does not open. A Liaison claim holds only while its gateway is up, so a Cable whose carrier died is sent again under the same message ID. A gateway that holds no relay key while others are up reports it (`gateway-relay-key`). While a process other than the gateways can write the Registry's rows, deleting `login-tries` or `station-proof` documents returns the budget to each gateway's own and lets a captured proof be used at another gateway until it ends.
- Moneypenny resumes a Run only on the Station that reported it. A conversation that moves to another Station, or whose resume fails, continues in a new Run started from the authorized recap: the conversation shows which earlier Run it continues and why it was not resumed, and the earlier Run's ID is kept (`AssistantJob::continues`, the `continued` event) instead of being replaced by the failure's.
- The Overview's Operation badges read each Mission's filed disposition and owning Station, which `GET /v1/missions` and a Mission's own route now carry as `disposition` (`state`, `outcome`, `verdict`, `owner`), not its last Run's state: a settled Mission is never stalled, a Mission nothing names shows `unknown`, and the progress line counts succeeded (done and confirmed) of settled (any filed end).
- A Station with a certificate that registers a new Run under a Mission another Station holds a live Run of is refused (`403`), so it can neither extend that Mission nor replace its brief at the gateway.
- A Station with a certificate may no longer mint or revoke a person's bearer: `POST /v1/station/access-tokens` and `DELETE /v1/station/access-tokens/{token_id}` answer `403` to it, naming the route. The shared Station token keeps both. Nothing but tests called them as a certified Station.
- The Headquarters Station sweeps the Station book each round. A brief a Station claimed and left, whose claim ran out although the Registry already holds that its latest Run ended the Mission (`done`, `failed`, `blown` or `abandoned`), is filed from that Run's record, as a verdict files one, and no longer queued for a second run. A Mission verifying on a Station that has been dark for longer than the new `[registry.limits.stations] verifying_gone_after` (6 hours by default, no floor, `none` never reports) is put in front of a person in a Report of kind `verifying_gone` naming the Station and since when; it is never failed by the sweep.
- A Run's result records when the Registry first saw it report its state (`since`), so a standing Sleeper's in-flight note says `verifying since T` for a verifying Run that is still open; a record written before says `verifying; its run opened T` as before.
- The Codex handler's limits are the ones `coqui-acp-codex` reads. Besides `usageLimitExceeded` and `rateLimitExceeded`, a spend limit (`credit`), `serverOverloaded`, `flexUnavailable`, `policyCapacityUnavailable`, `unauthorized` and any HTTP 429 (`other` and `rate_limit`, which the Station treats as the account's: it is marked limited and the Mission moves or waits) and the context window and a session budget (not continuable: the conversation starts over in a fresh session) are limits, where only a usage or rate limit was before. A rate-limit error no longer takes the reset of the window the account reported as used up: it waits the Station's fallback time. The handler's API header lists every variant with its kind.
- Every harness session a Station starts (a Mission's Run, a review, a charge's turn, an assistant conversation) gets the Agent Overlay Specification's session variables: `AGENTS_HOST` (`ai6`), `AGENTS_HARNESS`, `AGENT`, `AGENTS_VENDOR`, `AGENTS_MODEL` and `AGENTS_PROJECT_ROOT` in the base environment the overlays are applied to, and `AGENTS_ACCOUNT`, `AGENTS_ACCOUNT_KIND` and `AGENTS_ACCOUNT_PROVIDER` once its pool account is leased. A variable whose value is not known is not set, none is empty or holds a credential, and one already in the environment is kept.
- The Codex handler names the quota windows of a turn as `coqui-acp-codex` names them when it reads the account (`codex:five_hour`, `codex:weekly`, `<limit id>:<window>` for an additional limit), so one Codex account shows each allowance once, not twice with figures from different read times. A window that has no length it knows is named by its position (`codex:primary`), and the exhausted window a limit error takes its reset from carries that name. Windows stored under the old names (`five_hour`, `weekly`) age out with their reset.
- Codex Mission loadouts report write and network limits as unsupported. A green ink command approval can let Codex retry outside its sandbox. Stdio MCP servers and per-tool filters remain available. The loadout's write, MCP deny and network limits were measured against real Claude Code 2.1.335 (all three hold), Codex 0.173.0 (MCP deny holds; write and network do not) and Antigravity CLI 1.4.12 (MCP deny holds; write and network unsupported); the table is in `docs/agents.md` ("Loadouts are catalog entries the charge assigns") and each handler's `AGENTS.md`.
- A retry of a Mission no Station's book holds, whose brief the Registry filed `failed` (it failed before its harness started), queues that brief again from the Registry, under the same Operation check as any retry, where the Station answered "this Station has no such Mission". `BriefStore::requeue_failed` does it on the file and SQL Registries.
- An Operation with no `path`, `theater` or `workspace.source` is no longer refused at intake: placement lets it work only on a Theater that names a `workdir`, and the Mission works there (`OperationPolicy::workdir_only`). With no such Theater its brief waits with the reason.
- A loadout MCP server command its Agent's `PATH` does not reach, a loadout secret no `[secret.<name>]` defines and a loadout the Station has not loaded keep the brief queued with the reason at placement, once on the Operation's timeline. A harness program the environment cannot find, and a secret lease that fails, now leave the Mission waiting with the reason (and tried again) instead of failing it; the lease error names the secret (`SecretBroker::lease_names_named`, `NamedSecretError`).
- The `/v1/mcp` request ceiling is decided in the same Registry step that counts a request, by the Registry's own clock. The first request over it in a window is audited once, and the rest of the window is refused without changing anything in the Registry. A request refused at the door once the person is known (a key without `assistant.external`, a sign-in token, a session token whose sign-in ended) counts against the person and is audited once per window. `[unex.gateway] mcp_requests_per_minute` of `0` is refused, and the settings report names a value that differs from the `[assistant.external] tool_calls_per_minute` it overrides. `docs/assistant.md` says the ceiling is per endpoint.
- The audit log is kept for `[registry.limits.audit] retention` (90 days; `none` keeps every record), removed as records are written. A log past `[registry.limits.audit] records` still lists, as its newest records, and says it was cut. `GET /v1/user/audit` and the `audit` tool apply the Operation and Station filters in the Registry query and read on until `limit` visible records are found, the records run out or `[unex.timeline] audit_scan` (10,000) records were read; `before` and the `x-audit-next` and `x-audit-cut` headers page through it. On SQLite, `list_audit_by_action` no longer fails.
- Session tokens for `/v1/mcp` are kept in the Registry, not in one gateway's memory: a token made at one gateway works at every gateway, a revoke at any of them ends it everywhere at once, and `[assistant.external] session_tokens` counts across gateways.
- The preview a person confirms no longer ignores every `*_at` key: only a listed set of clocks (`updated_at`, `last_used_at`, `renewed_at`, `notified_at`, ...) is left out, so a changed `expires_at`, `spent_at` or `used_at` answers `changed`.
- The Registry shares the `/v1/mcp` request ceiling per person across all personal keys, session tokens and gateways. Every admitted request counts. The gateway audits requests rejected before dispatch, including unknown tools and requests past the ceiling. Configure `[unex.gateway] mcp_requests_per_minute`; it defaults to the assistant record's allowance of 120 requests per minute.
- Audit queries apply the action prefix before selecting the newest records. The assistant's `audit` tool accepts the same `action` filter as the API.
- A brief's claim backoff (`[scheduler] claim_backoff`, doubled for each failure in a row) grows to the new setting `[scheduler] claim_backoff_max` (60 seconds), not to `retry_backoff_max` (600), which stays the ceiling of Mission start retries. A claim that failed because the Registry could not be reached (a lost or refused connection, a timeout) is tried again on the next round once the Station's check-in reaches the Registry, instead of after the wait the failures had grown to; a claim the Registry answered and refused keeps its wait.
- The SQL Registry holds a transaction for fewer round trips, which a Station far from its PostgreSQL feels most. A read of one statement (a lease, a brief, a record, the Station's settings and list, the leases that expired) goes out on its own, with no transaction around it: one round trip where `BEGIN`, the statement and `COMMIT` took three, and the server never sees the connection idle in a transaction for it. `stations` and `expired` read the database's clock in the same statement as their rows, and the leases of claimed briefs come in one statement, not one for each (a claim read them under the lock on the Registry's clock). A write reads the schema version in the statement that moves the clock, one round trip less under that lock, and a read of several statements ends its snapshot without waiting for the answer. A read of one statement that asks a second is refused with an error naming it.
- The rules of `provider:agent/<handler>` judge the handler as its Runs build it: a route's `handler_settings` laid over the Station's `[providers.<id>]` table (the shipped Claude rule `hook_plugin` can now fire, from either), at a Station's start and revisions and when an Agent is written through the gateway, with the Run's environment. Codex has no `allowed_tools` setting, so its rule judges what the handler reads, `AI6_CODEX_TOOL_CHECK` in the Agent's environment (`tool_check`, `strict` unless it says otherwise, reported when it does not), and every other handler is judged by what its settings hold when a policy writes a rule for it.
- The provider library scan records for the policy everything it checks: what a check of one library found is kept in the scan's `policy_keys` (an unpinned or mismatched library under `report`, which was dropped), and an `ai6_account_provider` script library sets `unsandboxed_account_provider` under every profile, not only `off`. Under `report` a refusing rule of the policy in force (by default an unpinned library while a pin set is active, and a library that does not match its pin) refuses that library, which is listed in `refused` with the rule's sentence and not loaded; the Station starts with the others, where it refused to start at all.
- The checks made at a moment, not on a stored record, use the policy in force and no longer the shipped `default`: whether a Station pairs with a pin by a digest, whether a certificate outside its dates stands (`facts.peer.certificate_in_dates`, judged alone, not with a made-up digest), whether a sealing trust, a Source or an account sign-in at an address with a login in it is let through (`facts.address.has_login`), and which Agent may keep an Operation's charge, which is also judged with the system file's limits when a Station starts and at each revision. A program shares its policy through a `PolicyHandle` that the Station makes the policy of its configuration at start and at each revision; `ServeConfig::policy_handle`, `PluginPolicyBuilder::policy_handle`, `TrustBuilder::policy`, `PeerService::use_policy` and `open_sealing_vault`'s new argument take it, and `identity::client_config`, `pairing::greet`, `pairing::join` and `pairing::visit` take the policy to judge the pin by. The commands (`ai6 peer join|ping`, `ai6 pools sign-in`, `ai6 secret-trust ...`) judge with the policy of their own host's configuration (`station::config_check::command_policy`).
- A write through the gateway is judged for every family a Station judges at start: an Agent's `handler_settings` per route, a Review, a Secret and a SecretProvider (the facts of the secrets), a Compartment (the compartments route judges its writes against the policy in force and answers `422` with the findings that refuse, and its saved answer and views are judged against it too), the plain-`http` accounts of a Pool and each library of a Plugin write by itself (a library added beside another is a finding of its own that waits for `confirm`). A record the way a Station would read it fails is refused with why, in place of being skipped, and a Station's own records are judged with that Station's own rules.
- A write of the `policies` record through the gateway (a `PUT`, a `DELETE`, or a record of an apply, a dry run included) is judged against everything stored under the policy it would make, and answers `422` with the findings that refuse when it would refuse any stored record, changing nothing. In an apply the other records are judged against the policy in the same apply, and a record written with it replaces the stored one it is judged for. `GatewayPolicy::with_install` builds the layers on a packager's own install.
- A rule of the stored `policies` record at a key the system file's limits hold no longer refuses the whole configuration at a Station or at the gateway: it is set aside with a notice (in the Station's check-in notices, the gateway's settings and `config check`) and the limit stands. Writing such a rule through the gateway is still refused with the layer named.
- A Station tells and audits a refused change of its system policy file once. The file's modification time and size are remembered when it is refused, and the file is judged again only when they change, so a refused file no longer writes a `config.refused` audit row at every poll.
- The gateway keeps a configuration revision its policy refused refused: the provider hands it again at the next poll, and it is refused again with the same reasons until a newer revision, or a change of the system file, is judged. It was applied at the poll after the one that refused it.
- A rule of the `policies` record at a section more specific than a limit that refuses (`operation:G`, `operation@alpha` or `operation:G@alpha` under a limit at `operation`) is refused like one at the limit's own section, naming the layer that holds the key, and the rules of the limits that refuse are laid again last when a section is read, so no section of a shipped or recorded policy takes a fixed key back.
- `ai6 config check` and the new `universal-exports config check` judge the stored configuration against the policy in force before a build is activated, as the program starting on it would: the install's limits, the system file (`policies.cfg` or `policies_file`) and the `policies` record are laid, then the records, the bootstrap keys, the standing facts and (for `ai6`) the provider libraries under the configured profile are judged. Each finding prints as `refuse` or `report` with its layer, what would stop the start prints as `error`, and the command exits non-zero on an unreadable record, a refusal or an error, changing nothing. The sealing trust and the account providers' inline credentials, which only a running Station knows, are not judged by `ai6 config check`. `universal-exports` takes its flags before or after `config check`.
- The `assistant` record no longer has `allow_beside_local_missions`; placing Moneypenny beside local Missions is `facts.assistant.beside_local_missions` of the policy, and a record that still holds the old key does not read (no old shape is read). Deploy in this order: remove the key from the `assistant` record, run `ai6 config check` and `universal-exports config check` against the production configuration, deploy, then write a `policies` record that relaxes `facts."assistant.beside_local_missions"` (`use = "lab"`, a policy `lab` with `from = "default"` and `{ expect = "any" }` at that key). `ai6 config check` names the record and the key and says this.
- The gateway judges its own settings against the effective policy, as a Station does: `policies.cfg` beside the bootstrap (or its `policies_file`) holds the machine's limits, a refused finding stops `universal-exports` at start naming the policy, the layer and the rule, and each configuration revision and each change of that file is judged and kept out when it refuses. Its `GatewayFacts` (the shared Station token, the agent link's view of client addresses, public pages on the API's origin) and its sealing trust are judged as the `facts` section. `GET /v1/user/policies/effective` serves the rules in force with the layer each came from.
- A configuration write through the gateway (`PUT /v1/user/roster/{kind}/{key}`, `POST /v1/user/resources/apply`, a dry run included, and the library approval) is judged against the effective policy before anything is asked of a Station or stored: a rule that refuses answers `422` with `refused` naming the layer and the rule and `findings`, and stores nothing. The `policies` record is served as the kind `policies`; a write that sets a rule at a key the system file's limits hold is refused, and a stored record is in force at the next revision.
- The answers of those writes carry `findings` (what the stored records are outside the policy in force that the ones they replace were not) and `changes` (what an `assistant` record redirects, what an Operation does to the ceilings under it, what a dry run would seal) in place of `weakened`; the ceiling audit row is `roster.bounds_changed`. A trust-root record or an `assistant` record of an apply with a new finding still waits for `confirm`.
- `/v1/stations` carries each Station's `settings` (`{ policy, findings, notices }`, a Theater's findings in its own `findings`) and the gateway's `gateway_settings`, in place of the `*_weakened` lists, `settings_status` and `gateway_settings_status`; the check-in no longer carries them, and the pairing status carries the `peers.*` findings. Moneypenny's proposals carry `findings` and `changes` as data in place of a `Weakens:` sentence.
- `ai6ctl config policy show|derive|effective` prints a policy, writes a skeleton of a derived one into the record and prints the rules in force with the layer of each; `ai6ctl` prints findings (`finding	<report|refuse>	<sentence>`) in place of its `weakening` lines.
- The repository moved to https://github.com/Boriken-Dev/ai6 and the documentation to https://boriken-dev.github.io/ai6/. The repository's own links, the `repository` field and the `deps` URL in `sdk.lock` name the new home.
- The pins move together to the revisions that state a setting as a fact and name no judgement: Guatiao b45fd713, coqui-builder fe34266, coqui-acp b5e67fa8, coqui-access e2bbc0c9, coqui-aos fb732b2f (and Outer Office's `coqui_aos`), bohio a81ab48b, agentic-host 0a8705f3, agentic-peer f3bb255c, coqui-a2a 192b0527 and the leaf crates coqui-peer b3129d74, coqui-peer-tls f0a039db, coqui-net-acl 5dde160a, coqui-transport 3eb6ba03, coqui-peer-noise c82fcee0, coqui-peer-webcrypto 23b104f5, cabuya 88c09432, coqui-transport-web fd943926.
- A source setting given at other than the default its file's schema declares is reported in `weakened` of the plugin scan summary under every profile, as `` `key` = value (default: d) ``, and is passed to the source (a secret's value is `[secret]`). Guatiao no longer marks a setting `x-weakens`, so the scan no longer drops a top-level setting or refuses a nested one under `strict`. `PluginScanSummary::source_settings` and the settings' forms are as before.
- The conformance vectors of the Agent Overlay Specification are copied again from `78f84b64`: the non-default setting `insecure-transport` is `plain-transport`.
- The Station's settings types (`station` record and its tables, `Limit`, `Seconds`, `TimeLimit`, the provider settings) derive coqui-builder's `Describe`, so a profile can judge them field by field, with the rank each bound declares.
- Guatiao moves to 2e32b75a. A source file must declare its settings (`guatiao_source_settings`; a file without it, and a library that is not a source, is refused). The scan reads each source's schema with `Registry::source_file_settings`, reports it with its form in `source_settings` of the scan summary, refuses a setting the schema does not declare before the source is added, and judges every setting the schema marks `x-weakens` itself: dropped and reported in `failed` under `strict`, listed in `weakened` under another profile. This replaces AI6's own list of Python's `paths` and `home`, and adds Python's `isolation = "inherit"`, a source's `dirs`/`manifests` (still taken from the scan) and the limits a source's schema marks. `ai6::kinds::KINDS` lists AI6's own kinds and `kinds::json()` is Guatiao's `kind_document` over them, so a kind a slot names comes with it; the three `host_*` kinds a script may serve are listed too, and a test holds every kind a linked provider serves to the document (all but the native-only `account_provider`).
- A control whose routing cannot read a Registry source (Run records, leases, Station records, the Headquarters record) answers `500` naming the source (`the Registry's leases could not be read; the gateway's log says why`) and logs the error, where it answered a bare `500` and logged nothing. A `cancel` goes on without a lease, a Headquarters record or a Station list it cannot read, as it already did without a Run record, since it ends work and starts none.
- A Station and the gateway start without a stored theater, cover, review, compartment, loadout, sandbox, MCP server, overlay, secret, secret provider, pool, cable, cache, `operation_access` or `unex` record this build cannot read, and name each (family, key, why; never a value), as they already did for an Operation, Agent, role or charge. What names a record that is left out goes with it, and an Agent whose loadout is left out goes too, since with no loadout it would run with no sandbox or secrets policy. A record whose absence would loosen a check is never left out: the TLS policy, the access policy, the provider pins, the Station's runtime settings, the Registry's and the roster's settings, and an `unex` record that sets an `authorizer`, a `sign_in_policy` or a `proxy_user_header` refuse the whole configuration, and the refusal says `the <family> record is not left out` and why.
- `ai6 config check [--station ID]` reads the stored records as a Station starting on this build would, changes nothing, prints each record it would leave out and exits non-zero when it names one or must refuse (the check to run before activating a build).
- Green ink names the stored requests it cannot decode instead of failing or skipping them silently. A Mission's history (the charge's `approvals` read), the pending list, and the gateway's `green-ink`, `green-ink/questions`, `green-ink/expired` and `green-ink/rejected` lists return the rows that decode, and say `N records unreadable: ids` (ids only, never a record's text): in the read's answer, in the `x-ai6-unreadable` response header, and after the table `ai6ctl green-ink list` prints. A decision that depends on a Mission's approvals (the live approval, the incident coalescing) still refuses, now naming the ids and not the stored text.
- A Mission's start-up context is ordered stable-first: the Cable instructions, the Agent's context, its role's purpose and policy, the Theater's instructions and the overlays' rules come first, byte-identical across Runs of one Agent and role, then the routing lines for the skills a harness does not load (`RunOverlays::routing_after` says where they go; unset keeps them last), then the Run's own part (the hand-off, the start request's context, the briefing, what was withheld, the history a started Run replays). Codex's developer instructions begin with the stable part, and its prefix cache reads up to the first byte that differs.
- Claude Code gets only the stable part of the start-up context in `--append-system-prompt-file` (with an assistant mode's context file) and the Run's own part, the routing lines included, in a `<run-context>` block in front of its first message, so the system prompt, which Claude Code caches as one unit, is the same for every Run of an Agent and role. A resume does the same with its message; with `routing_after` unset, or no message, everything stays in the file.
- The Cable instructions name only the tool groups a Run has (the issue tools while the Mission is linked to an issue, the compartment tools while it holds a compartment, `propose_mission` for a `00` Agent) and come to 1.7 KB with every group and 1.1 KB with none, from 2.8 KB; a Run held to its plan gets none. The Cable server's own copy, which a resumed Mission or a charge still gets, names the groups its endpoint has.
- The Cable tool descriptions and the skill routing lines are shorter (about 0.9 KB of the descriptions of the 18 largest tools); no argument or behaviour changes.
- Moneypenny starts with the field dictionary table, not the whole `organization` page: 12.4 KB of starting context becomes 5.4 KB, and the directorates, conventions and lore of that page are read through `field_guide` by topic when a question needs them.
- Charge and Mission Run attachments work across gateways sharing a Registry. Stations can poll for attachment commands and post frames through any gateway. `[attach] queue` is shared per Station, and `[attach] clients` applies per gateway. Watch documents (`gateway-attach-client`), `attach:<client>` frame rows and `hub:<station>` commands are sealed under `[unex] relay_key`, and follow the same Registry-writer trust note as other `gateway-*` rows (replaying or deleting rows remains possible for direct Registry writers until the separate gateway database role is deployed). Commands expire unread after `[unex.relay] mail_ttl`, a sequence number that is not the next one, or a watch not renewed for a `watch_ttl` while another gateway is up, closes the socket with `1013`, a stream with a watch is never swept so its sequence numbers never restart, and a watch's expiry is the Registry's clock. Outer Office drops frames with `seq` at or below the last it showed and does not reorder them; `ai6ctl attach` does neither.
- Guatiao moves to 8b0bee8e, ABI 2, with the families that build on it: `coqui-access` eecbbd8d, `coqui-aos` ebf26aeb, `coqui-transport-guatiao` 6f2e18ac, `agentic-host` 531be629, every `coqui-acp` crate bde10628 and `bohio` 3bf45c1f. A provider library or source file built against the ABI 1 header is refused, so every one is rebuilt; one built with `guatiao::provider!` or `guatiao::source!` needs no change. `sdk.lock` names the `deps` commit that holds them.
- Every plugin loads through Guatiao's verified load, under every profile. A library, a source file and each file a source reads for a script library is read once, hashed, checked against the pin set on those bytes and mapped or interpreted from them, so a file replaced after the check is never the one that runs; a library the pins refuse is refused before anything of it is mapped. Under `strict` a source reads only the files of a script library a pin accepted, matched by digest. Nothing is copied: the Station no longer writes `plugins/verified/`, holds or clears copies, and the plugin summary has no `verified_removed`, `verified_held` or `loaded_from`. A platform that cannot hold a checked file (anything but Windows and Linux) loads no provider library and says so. A Python library holds source files only: the Python source refuses extension modules and zips while a check is set.
- Under `strict` a plugin directory holding a shared library no pin accepts is not loaded (`failed` names it), since a plugin resolves its imports beside itself and Guatiao does not check those. The kind descriptions and copies of a source file written for a scan go under `plugins/` in the state directory, refused unless only the Station's account may change it. A script library's files are admitted by path and digest, not digest alone, and `paths` and `home` in a source's settings are refused under `strict` and a weakening under another profile. On Windows a loaded plugin stays locked until the Station stops, so an upgrade needs a stop.
- `keep_verified` (`[station.plugins]`, `[unex.plugins]`, `--keep-verified`) is gone, since there is no copy to keep; a configuration that sets it is refused.
- A JSON document that holds a key twice is refused by Guatiao's reader in every place AI6 reads one, so the scan the configuration reader ran for it is gone; the words are Guatiao's (`a key repeated in its map`).
- A credential written in a pool's account record is no longer stored in the clear. The gateway moves it into a Registry secret when it takes the write (`PUT /v1/user/roster/pool/{key}` or `POST /v1/user/resources/apply`): it asks the Stations that hold the pool's scope key to put each value, then stores the pool with `{ secret = "pool.<pool>.<account>.<key>.<8 hex>" }` where the value was, beside a `[secret.<name>]` record for the `registry` provider. The write needs `config.manage` on `config:secrets` besides the pool's rights, is refused with `422` when no Station can be asked (the scope has no key yet, no Station is certified) or the account's kind is one no Station reports and holds a text, and answers `sealed: [{ account, key, secret, request }]` (omitted when empty) naming each request to read the answer of. `dry_run` asks nothing and lists in `weakened` what would be sealed; a write held for `confirm` asks nothing. A write that loses its `If-Match` race takes its requests back, a write that replaces a moved value asks the old one removed, and a credential stored in the clear before this is moved by the pool's next write. New pool setting `credential_scope` (`global` by default, or `operation:<id>`, `compartment:<id>`): the scope whose key seals the moved values; an unknown one refuses the record. The `pool.<id>.allow_inline_credentials` weakening now says so and names the scope. A `credentials = "sign-in"` account is never moved. New in `ai6`: `directorates::q::inline_seal`, `AccountPool::credential_scope` and `sealing::withdraw`; in `universal-exports`: `SealedCredential` and `RosterChange::sealed`.
- A credential written in a pool's account record is no longer stored in the clear. The gateway moves it into a Registry secret when it takes the write (`PUT /v1/user/roster/pool/{key}` or `POST /v1/user/resources/apply`): it asks the Stations that hold the pool's scope key to put each value, then stores the pool with `{ secret = "pool.<pool>.<account>.<key>.<8 hex>" }` where the value was, beside a `[secret.<name>]` record for the `registry` provider. The write needs `config.manage` on `config:secrets` besides the pool's rights, is refused with `422` when no Station can be asked (the scope has no key yet, no Station is certified) or the account's kind is one no Station reports and holds a text, and answers `sealed: [{ account, key, secret, request }]` (omitted when empty) naming each request to read the answer of. `dry_run` asks nothing and lists in `weakened` what would be sealed; a write held for `confirm` asks nothing. A write that loses its `If-Match` race takes its requests back, a write that replaces a moved value asks the old one removed, and a credential stored in the clear before this is moved by the pool's next write. New pool setting `credential_scope` (`global` by default, or `operation:<id>`, `compartment:<id>`): the scope whose key seals the moved values; an unknown one refuses the record. The `pool.<id>.allow_inline_credentials` weakening now says so and names the scope. A credential in a `credentials = "sign-in"` account is refused (it is never moved and never stored). The pool and its secret records are stored in one conditional change (`ConfigProvider::put_all_if`, new): it holds only while the pool is what the writer read, so of two gateways writing one account only one is kept. A secret the gateway made is marked (`moved_from`, `put_request`; `retired`, `remove_request` once it is replaced): a write that no longer names it, or the removal of its pool, retires it and keeps it, and `Gateway::sweep_moved_credentials` (run by `universal-exports` at each provider poll, by any replica) asks its value removed only once the requests that put it and its replacement are done, then deletes the record. `sealing::withdraw` takes the request's claim itself, and a Station that read a request before it was taken back no longer does it. A credential found by the same walk that shows a pool's credentials as `<redacted>` (nested fields too) is moved, and a write with one left is refused. Moving also needs `config.manage` on `config:secret`, an `operation:<id>` scope needs the pool to list that Operation by its ID, and the answer reports a moved secret that lists no `operations`. New in `ai6`: `directorates::q::inline_seal`, `AccountPool::credential_scope`, `sealing::withdraw`, `ConfigProvider::put_all_if` and `SecretBearing::literal_paths`; in `universal-exports`: `SealedCredential`, `SweepReport`, `Gateway::sweep_moved_credentials` and `RosterChange::sealed`.
- `ai6 sleeper list` and `ai6ctl sleeper list` say why the latest window did not fire (`ai6ctl` has a `WHY` column), and `ai6ctl` a `PIN` column for a Sleeper whose pinned Agent cannot take it. A window held by a Run whose outcome is being verified names it ("the last run is verifying since T") instead of "in flight".
- The gateway refuses to authorize a Sleeper whose pinned Agent is retired, not posted to the Operation or without its role (422, with the reason), as `ai6 sleeper authorize` does, and the Sleeper list carries that reason as `pin_problem`; the Sleepers page shows it.
- Lifting a quarantine no longer leaves its cause to trip it again unseen: `GET /v1/user/quarantine` and the lift's answer show the incident counts, a lift may say `reset` (`ai6ctl quarantine lift --reset|--keep`, `ai6 quarantine release --reset|--keep`) to start the count again or keep it, and the audit records which. A lift that does not choose follows the new Operation setting `quarantine.reset_on_lift`, off by default (keep): turning it on is a weakening.

- `GET /v1/user/keys?all=true` without `account.manage` at `config:accounts` answers 403 naming that grant, and revoking a key that is not yours answers the same 404 whether or not the key exists, naming the grant that would allow it.
- A green ink note counts in bytes at the gateway, as the Registry counts it, so a long multi-byte note is no longer let through and then refused: `[unex.text] green_ink_note_chars` is now `green_ink_note_bytes` (the old name is not read). Outer Office checks a note against the new `[oo.limits] note_bytes` (1,024) before it sends and shows the reason.
- The attention summary's `coverage` names why a source could not be read (`cause`, bounded by the new `[unex.text] attention_cause_bytes`), the headline says it, and the gateway logs it as a warning.
- Moneypenny's memory tools, on her endpoint and at `/v1/mcp`, are the shared memory tools: `memory_search`, `memory_read`, `memory_write`, `memory_forget` and the new `memory_versions` (the kept prior revisions), with the inputs, canonical-JSON answers and JSON refusals of coqui-acp's `docs/memory.md` (`invalid`, `hidden_character`, `not_found`, `forbidden`, `stale` with the current revision, `full`, `declined`, `failed`). `file_report`, `read_report`, `forget_report` and `report_versions` are gone from those two endpoints, and `reports` lists only the Reports waiting for an assessment. A forget names the revision it read; a stale proposal is refused when it is made; a stale write is refused before it is audited. A new conversation's block of summaries leaves out marked memories and counts them (`marked_not_shown`) instead of starting exposed. The spec's 200 test vectors run against the tools (`crates/universal-exports/tests/fixtures/memory-vectors/`).
- The transport family moves together: `cabuya` ff4320e1, `agentic-peer` 0363cc03, `coqui-a2a` 08635d46, `bohio` a7ff2c71, `agentic-host` d8732d5c, every `coqui-acp` crate 368cbc76, `coqui-transport` 996d917b and `coqui-transport-web` 0e2e35ec (which keeps `rustls` below 0.23.48 on the ring provider). `sdk.lock` names the `deps` commit that holds them.
- A gateway's bearer token is an `api-gateway` account (`coqui-acp-gateway`, linked into the Station like the API-key providers), and `ai6-account-api-key` is gone. An account of the old kind `anthropic-auth-token` reads as the gateway it became: the same `base_url` and `auth_token` secret, speaking `anthropic-api` and giving its key as `auth_token`, so Claude Code is given `ANTHROPIC_AUTH_TOKEN` and `ANTHROPIC_BASE_URL` as before. A new account says `kind = "api-gateway"`, with `standards`, and `by_standard` to name another address or a credential key for a standard. A gateway reports no plan limits, which the old kind did read. A deployment that loads `ai6_account_api_key` as a library stops needing it.
- The Claude hook plugin's token now reaches Claude Code (the Station's terminal ignored the launch's environment, so every hook post was refused and each failed turn waited `hook_wait_ms`). A plugin report is advice: a failure it calls a limit moves the Run to another account only when the turn's own result line bears out the status, at most one facts report is queued per turn (the newest), a subagent list and each subagent's text are bounded, and facts that arrive after a turn ended are not kept for the next. The plugin stays off for a Run placed on a Theater, which says so, and its weakening now says what it lets a Run do.
- A record of the old `anthropic-auth-token` kind is redacted as the kind it is: the gateway's `auth_token` is no longer shown in clear, because the gateway judged it by the `api-gateway` schema, which marks `api_key`. A record that still names provider `api_key_accounts` reads as the same account. A gateway account is checked when a record is written, against its pool's handler for the standards it names, and a harness's own login (`claude-code`, `codex`) is no standard a gateway's key fills, there or when a Run claims it; a credential key a kind names applies to an API standard only, and renames a held key only for a kind with one credential. Plain `http` beyond this machine in a `by_standard` address is reported like the account's own `base_url`.
- A kind's `by_standard` table is applied: the Station gives the harness the credential key and address the kind names for the standard it takes the account as.

- A Codex Mission thread at `field` or `00` keeps its shell and switches off the built-in tools no headless Run can use: the questions to a person (`request_user_input`), the sub-agent tools, app connectors and the skills catalog. Codex's rendered input for it is about 36% smaller. A Mission's web search is still set by its Operation's `web`.
- The Cable instructions reach a Mission's Run once: in the context it starts with, and no longer also as the Cable server's own instructions, which Claude Code added to its first message a second time. A charge, a triage Agent and a resumed Mission, which start with no such context, still get them from the server.
- The Cable server lists a Mission's Run the issue tools (`issues`, `issue_read`, `issue_comment`, `issue_request_info`, `issue_update`, `issue_create`, `issue_split`, `issue_mirror`, `issue_link`) only while the Mission is linked to an issue, and `file_report` and `request_approval` say the same in fewer words: a field Run's listing is about a third smaller. The checks on each call are as they were.
- A Claude Code Run that holds the Cable tools is offered `ToolSearch`, so Claude Code defers every MCP tool and the `Task` and `NotebookEdit` tools: a field Run's first request is about 44% smaller. A Run in remote-hands mode, and an Agent whose `denied_tools` names `ToolSearch`, keep every tool loaded.
- `AssistantNetwork` is `RunNetwork`, with no alias: it is what any Run's web tools may reach, Moneypenny's and a Mission's, and `AgentStart` and `AgentResume` carry one as `web`.
- The Station's and the gateway's log lines are `tracing` events, and `ai6 serve` and `universal-exports` print them with a `tracing-subscriber` formatter on standard error: a timestamp, the level, the module and the message, the message text as before without its `ai6: ` or `warning: ` prefix. `RUST_LOG` sets the filter; with none, this workspace's events at `info` and above print, as the lines did before. The provider libraries (`ai6-agent-claude`, `ai6-agent-codex`, and the other loaded plugins) still write to standard error themselves, since a loaded library does not share the host's subscriber.
- `[unex.gateway] input_queue` bounds the input waiting for each Station (and for the Runs no Station holds) instead of one queue for all, and input waits at most `[unex.relay] mail_ttl` for a Station that is away. A gateway without a Registry no longer accepts input for a Station (there is nothing to mail it through). `Gateway::receive_agent_input` and `receive_agent_input_within` take the input of the Runs no Station holds only.
- Input typed into a Run no Station holds is refused (`409`), and so is input for a Station that is away (`503`, "Station away": no link up at a gateway that is up and no check-in within `[stations] gone_dark_after`; the viewer's socket closes `1013` with that reason), instead of waiting `mail_ttl` to expire unread. Mail past its expiry no longer counts against `[unex.gateway] input_queue` and `[unex.relay] mail_per_addressee`, and `RelayStats::expired` counts it. A certified Station takes only its own post of input; only a caller of the shared token drains `station:`. A control's id comes from its idempotency key and it is created only when the Registry holds none, so the same key sent to two gateways at once is one control. The poller asks the Registry once per `poll` for the newest revision of the mail and the controls (`GatewayRelayStore::relay_heads`) and reads either only when one is newer, so an idle gateway reads about four times a second again. `Relay::take` takes the kinds it reads.
- An approval that lapses unused is no longer reported as work that did not happen when its Mission ended done: the Report is informational, names the Run that resolved the Mission, and the approval is marked `superseded_by` (never used). A Mission that did not end done is reported as before.
- An `issue-close`, `issue-assign` or `issue-comment` request is refused, naming the Mission's links, unless it names an issue the Mission is actively linked to, both when it is filed and at the gate. An Operation's `green_ink.check_issue_links = false` lifts the check and is reported as a weakening. Push, delete and release targets are not compared with the Mission's branch or remote, since the Mission records no remote.

### Fixed

- Outer Office in a browser: Ctrl+V (⌘V on a Mac) in the message box of Moneypenny's chat and of an attached Run is the browser's own paste. The box took the key and read the clipboard through the API the browser asks leave for, so a prompt came up and a picture never arrived; now neither asks, the text goes into the field and the picture is attached.
- Outer Office: a link clicked in Moneypenny's own window opens, because the app opens it through the browser window the person last pressed a key or a button in (the system's launcher when that window is gone), and a tab the browser refused shows the address with a button that copies it.
- Outer Office: a picture pasted in Moneypenny's own window reaches the chat, and **Add an image** opens its file dialog in that window. The paste listener and the dialog belong to the document of the view the person is in (caney's `viewDocument`), not the page's, so the chat hears a paste once wherever it is: when it moves between the page and its window the listener moves with it and none stays behind.
- A limit a harness reports twice (Codex says one as an error and again as the turn's own end) ends one turn of a charge, not the next as well: what a kept harness still had to say of the turn before is taken before the next is sent. Before this, the turn after a limit was recorded as failed with the old limit's words while the harness worked on, and the charge's failures counted up.
- A gateway that has just started and has read no gateway's presence yet no longer takes a live gateway's write lease of a Run, nor a live gateway's claim on carrying a Cable, nor misses a Mission claimed by a Run of a gateway that is up: where a gateway not shown as up would lose what it holds, the Registry's own presence document is read first (before the take, never inside the Registry's lock or transaction), so a gateway that is down still loses it within `presence_ttl`.
- A notice a charge files without a `condition` takes it from the events that woke the turn, when exactly one tracked condition among them (a Station dark, a charge lapsed or failing, a Source poll frozen) is what the notice is about, so it closes itself with the time and the reason when the condition clears. A charge's own open notices that nothing else settles are open work for its `wake_every` timer, which lists their IDs, so the charge is woken to settle them; they stay out of the backlog count
- A Station whose claim of a brief outlived its Run is settled at its next check-in: when the Registry's Run for the claim's window already ended the Mission (done, failed, blown or abandoned) while the Station's own book still held the Mission live and no harness ran for it, the claim is filed from that Run and the book entry dropped, so a standing Mission's next window is no longer blocked. A Run that is `verifying` is live verification work: its claim is renewed and left alone.
- A green ink request or decision a build before 2026-11-13 stored with the Run that asked under `session` (it is `run` now) no longer fails a Mission's history: opening the Registry rewrites each such record in place, in the Registry's own transaction or under its lock, with no schema version bump, and a record already in the current shape is left alone. Only a Station's or the gateway's open rewrites: `ai6 config check` writes nothing, counts such records (`green ink records in an earlier shape: N`), and lists a record that does not read even so as `unreadable green ink record ID` and fails. New: `ApprovalStore::{migrate_approvals, check_approvals}`, `ApprovalMigration`, `SqlOptionsBuilder::migrate` and `SqlOptions::migrates`.
- A Mission the Station has claimed and cannot start for want of a place, or because a green ink decision holds it, says so: its `waiting` reason names the step (`waiting for a place to start: daemon Mission capacity is full`, `held before it starts: ...`) and the Operation's timeline carries it once, where the Mission sat claimed with no Run and nothing in the log.
- A Run whose loadout grants an MCP server that its harness did not attach now fails at its start with `loadout-server-missing`, naming the server and the harness's own words, instead of spending its window without the tool. Claude Code's `system/init` `mcp_servers` list is the report: a granted server it does not list as `connected` ends the harness before its first model request. A server defined with `optional = true` in `[mcp.<name>]` does not end the Run; its absence is written on the Operation's timeline as `loadout-server-optional-missing`. The Codex, ACP and Antigravity handlers do not yet report their servers, so they are not checked.
- An Operation's activity timeline asks the Registry for its own audit records, and for each Station's that the person may read, a page at a time (each source with its own position, so the next page continues without gaps or repeats), where it read the whole audit log and filtered it; its records past `[registry.limits.audit] records` were silently missing. The answer now says which source it could not read in full: `gaps` lists `{source, status}` with `audit:operation:<id>`, `audit:station:<id>` or `events` and `unavailable` (the read failed) or `cut` (the log is past its record bound), and is left out when empty. A source that fails no longer empties the page or fails it with `500`; the items of the others are shown.
- Outer Office's Overview no longer shows `0` Operations before the profile has been read: the tile shows a spinner (`Loading Operations`), and when a later read fails it keeps the last count marked `stale`. A profile that could not be read at all says `Not read`.
- Outer Office diagnoses a web server's fallback to the app's HTML when reading its public `ai6.cfg` and keeps the safe defaults, including local engine and font assets.
- `ai6 plugins check` prints, as `ai6 plugins pin` does, what the policy in force says of the pin set: a publisher's signature that admits its libraries with no digest beside it.
- A timed-out setup step and a wrapped harness on a Debian host end with everything they started: the step script and the detached wrapper kill the whole process group with `kill -s TERM -- -PID`, the form dash accepts, where `kill -TERM -- -PID` was refused there and left the step's children running.
- Outer Office's web sign-in page no longer logs `RenderBox was not laid out`. The browser reports the page's focus as soon as the engine starts, which can be after the first build and before the first layout; the selection area's focus node was then read for its size. It is now skipped by focus traversal, and a tap in the area still focuses it.
- A node believes the Registry's documents only when the roots its own Station pins vouch for their signature, because whoever can write the Registry is not thereby allowed to reach a host. `station_nodes/<station>` is signed by that Station with the key its Station certificate names (and only a Station whose certificate marks it Headquarters-eligible can be Headquarters), kept under its own Station's key and never replaced by an older copy; the grants and their tombstones, the people's answers and the enrolled keys are signed by the gateway with a key certified for the new purpose `host-grants` (`AI6_EXPORTS_SECRET_REQUESTER`; a gateway with none writes none and answers `503`), and a key's proof by the Station that saw it. A document that is unsigned, signed by the wrong kind of signer, kept under another key or older than one already seen is ignored and named in the node's log; one that cannot be read no longer stops the others. The node's own Headquarters default grant is no longer a Registry document.
- A Station has two node keys: `node.key`, which a Theater on another Station's host dials with and which is that Station and no more, and `repair.key`, which M's tools and people's repairs dial with and which is Headquarters on the other node only while the Station holds the lease. A Theater `access = { station }` placed on the Headquarters Station no longer holds Headquarters's grant.
- The Headquarters default grant's file roots are the Station's log directory, `<install_dir>/incoming` and `[node] file_roots`; no longer the state, configuration and install directories, which hold the node's keys, the Registry login and the installed releases. The audit of a local grant no longer trusts an `audited` flag in the file: every grant the host's files ever held is told by content, with who ran `ai6 theater grant`, even one that ended before the node next read the Registry.
- An install no longer trusts a directory a peer may write: the delivered directory (`incoming/<id>`, not a link) moves to a staging directory no grant reaches, each file is opened without following a link and copied into the release while it is hashed, and installed releases are read-only. A rollback goes only to a release an install made and hashes it against the manifest recorded then. An install's request shows the approver the manifest's files and digests (`ai6 theater repair manifest`), and what runs on the host is the node's own `ai6` by absolute path with its `--config`. The health wait wants `[node] health_stable` check-ins in a row from a process that is not the one that was running.
- Deciding a repair needs `station.host` as well as `approval.decide`, and nobody decides their own request; `ai6ctl stations host ID decide REQUEST` needs `--approve` or `--deny`. A decision is bound to the Station as well as the verb and arguments (each length-prefixed in the digest).
- `[node]` gains `headquarters_grant`, `file_roots`, `cache_life` (the kept copy of the grants answers for a day, then only the host's own grants), `strangers_kept`, `stranger_window` and `audit_queue` (refused keys are counted per source, not recorded one by one, and a full spool drops them before an act), `command_audit_bytes` (an act's command is recorded whole as a JSON array, with a SHA-256 beyond the cap, its working directory and the names of its variables), `health_stable`, `host_wait`, `host_output` and `answer_grace`; `[unex.gateway]` gains `host_keys_per_person`. An unreadable `local-grants.json` no longer refuses every peer.
- A node accepts a Station as Headquarters only when its own bootstrap file names it: `[station.node] headquarters` is a list of Station IDs, read once at start, empty by default (no Station is Headquarters on that node, so the default grant reaches no one until the owner names one for that host). The lease row, which the Registry holds unsigned, and a certificate marked `--headquarters` give nothing alone: a Station whose Registry login or account was read could otherwise write its own lease and be Headquarters on every host. Re-certifying a Station without `--headquarters` stays the owner's step.
- A node keeps the highest certificate serial it saw of each signer, and refuses a document signed under a lower one, so a key renewed without a revocation retires the old one at once (a newer serial in the same read does too). It keeps that floor and the newest signing time of each document in `<state>/node/floors.json`, apart from the copy of the grants, so a restart, a lost copy of the grants or a new process still refuses an older copy of a document. A node with no floors takes its first read as the baseline and says so in its log. A document signed further ahead of the node's clock than `[node] clock_skew` (300 seconds by default) is left out, so one far-future signature cannot hold a document's place. Two Station records that name one key are neither believed.
- A `[node] file_roots` entry that overlaps the state, identity or configuration directory or `<install_dir>/{releases,current,node}`, or is not an absolute path without `..`, is left out of the default grant and named at start. A full audit queue keeps room for an act: refused keys may fill half of it and links three quarters. A node that could not open its trust roots retries them at its next read instead of believing nothing until the Registry fails. Trimming the audit spool measures each record once.
- A node grant's `station:<id>`, as node or subject, takes only an ID a Station may have (the charge rule: no whitespace, control character or `:`, at most 128 bytes), so it names the same Station a `station:<id>` charge does; `station:*`, the charge template, is refused there with the hint that every node is `*`.

### Added

- Every Station and M must have a charge. A `station:*` charge record is the template that keeps each Station with no `station:<id>` record of its own, under that Station's own scope (`ChargeScope::EveryStation`, `Roster::station_charge`). A Station ID must now be a charge scope name: no whitespace, control character or `:`, at most 128 bytes, and not `*`. A Station whose charge is missing, or whose charge's Agent has no handler it can start, reports `charge-missing` or `charge-unstartable` (naming the Agent and the handlers it lacks), takes no new Missions (placement skips it and its queued Missions wait with the reason) and keeps the Runs it has, until the record is added; the coverage rides in the check-in (`charge_coverage`). The Headquarters Station without M's charge keeps its Headquarters duties and reports `charge-missing` for `m`. Timer wakes stay optional: a charge with `wake_every` and `wake_every_idle` `none` is still claimed and woken by events and a person's Run now.
- M is the charge of charges. Its charge is told, as `stuck` events behind `stuck_charge_after` (`none` turns them off) and once per stretch, of a Station with no charge (`charge-missing`), a charge whose Agent no Station can start (`charge-unstartable`, naming the Agent and handlers), a roster charge no Station ever claimed (`charge-unclaimed`), and a charge whose turns failed or took no action as often as its own `failing_after` (`charge-failing` now counts `unacted` turns); `charge-lapsed` names the Station that held the charge and when it went dark. Only M has `restart_charge` (audited `charge.restart`, actor `charge:m`) and `propose_charge`, which files a `charge-proposal` Report in M's scope carrying the record for a person with `config.manage` on `config:charge` to apply: M never writes configuration. `wake_charge` now reaches a Station kept by the `station:*` template.
- The gateway refuses any write that would leave M or a Station it knows without a charge (`422`, `M and every Station must have a charge: <scopes>`, audited `roster.refused`): removing the `m` record, a Station's last cover (its own `station:<id>` record when no `station:*` template exists), or the template while a Station relies on it. `force` does not lift it. An `apply` that states charges leaves none of them uncovered. An Operation's charge stays optional.
- `ai6 config check` fails, as it does on a policy refusal, when `m` has no charge record or the Station checked (`--station`, or the bootstrap file's `[station] id`) has neither its own `station:<id>` record nor the `station:*` template, and notes when the Agent of M's charge (on a `control` Station) or of this Station's needs a handler no provider library found is named for. `examples/config/charges.toml` shows `m` and `station:*`.
- `GET /v1/user/charges` lists a row for each gap (`missing: true`, `why`: the Station's own words from its check-in, else what the roster lacks) for a person who may see that scope, marks a Station kept by the `station:*` template (`from_template`, with the template's `agent`) and lists `station:*` itself; the attention summary has a `charge_missing` item per gap. Outer Office shows a missing charge as a card in the error colour ("No Chief of Station keeps Station X", "M has no charge") with an **Add charge** action that opens the Charges record form with the scope filled in, on the Charges page and on the Station's Charge tab, calls `station:*` "Every Station without its own", and says on a template-kept Station's card that the template keeps it.
- `DELETE /v1/user/stations/{station_id}` forgets a Station that has gone dark (not seen within `[registry.limits.stations] gone_dark_after`): it needs `station.configure` on the Station, answers `204`, `404` for an unknown Station and `409` for one still checking in, and is audited `station.forget` before the check-in record goes. Its charge record may be removed afterwards, since only known Stations must be covered; a Station that checks in again is known again. `ai6ctl stations forget STATION` calls it.
- The gateway signs people in with a passkey (WebAuthn). `[unex.passkey] enabled = true` loads coqui-access's passkey provider over the Registry, so a challenge, a registration or a passkey one gateway made is finished and used at another; each passkey's key and each waiting registration or challenge is sealed with `[unex] factor_key` as one-time code secrets are. The relying party, its origins, user verification, discoverable credentials, attestation, algorithms, `reject_synced` (synced passkeys are accepted unless set), the lifetimes and the waiting-challenge bounds are the table's typed settings; `rp_id` and `origins` default from `public_origin`, and the provider's own defaults stand for what is left out. With no `sign_in_policy` a passkey alone is enough from any network, and a policy may list `passkey` alone (`[["passkey"]]`, from outside 10.0.0.0/8 too) or after a password (`[["password", "passkey"]]`). `POST /v1/auth/passkey/challenge` issues the options for `navigator.credentials.get` (each costs the address a sign-in try, and only a policy that offers a passkey from there is answered); `POST /v1/auth/login` takes `{method: "passkey", challenge, secret}` as a first step, or with `pending` as the next step of a waiting sign-in, and an answer is taken once. A person registers, lists, renames and removes their own passkeys at `/v1/user/passkeys`, only while signed in by a method the policy still allows; registering and removing are audited (`passkey.registered`, `passkey.removed`).
- Outer Office on the web signs in with a passkey: the sign-in page offers it, first or as the next step, when the gateway lists it, and the account page lists, adds, renames and removes a person's passkeys. The desktop app shows no passkey button and says passkeys are a web sign-in. The sign-in harness's shared passkey flow now runs against the gateway's passkey provider with a software authenticator instead of being skipped.
- A Station checks a Theater's runner before a Run goes to it. The runner answers `_ai6/runner_build` with its wire (`RUNNER_WIRE`, 1), version and build (`AI6_BUILD`, else `git describe` of the checkout, else the version). A runner on another wire is refused for every policy, naming `ai6 theater provision THEATER`. A runner of another build on the same wire is the moment fact `facts.runner.other_build`: the shipped `default` reports it in the Station's log and the Run goes on, and a policy that refuses it (a `policies` record layer with `on_unmet = "refuse"`) stops the Run. The Theater setting `runner_build` (`same`, the default, or `any`) decides whether the build is asked about; a runner from before the check counts as a build that differs.
- A Run of a Claude Code or Codex route with no account and no `secrets`, on the Station's own host, is judged as the moment fact `facts.route.ambient_login` when the Station's user keeps that harness's login file (`~/.codex/auth.json`, `~/.claude/.credentials.json`): the shipped `default` reports it naming the Agent, the route and the file, and the Run starts as before; a policy that refuses it fails the start naming the file.
- A Sleeper can sweep a Source: `sweep = "NAME"` makes each brief it queues on its schedule, or when run by hand, list the Source's items that changed after the sleeper's settled cursor, oldest change first, by ID, kind, change time, link and title (no body), bounded by the new `[registry.limits.sleepers] sweep_items` (50 by default, compared against the profile in force), and say how many it left out. The cursor moves to the last item a brief listed only when that brief settles `done`, so a failed or cancelled window leaves it and the next sweep lists the same items again. Setting `sweep` withdraws the Sleeper's approval, as any edit does; a Sleeper without it keeps its approval.
- A request for a person carries its Agent's recommendation and what becomes of it if nobody decides in time. `request_approval` takes `recommended` (the `id` of one of its `options`) and `on_expiry`: `park` (the default; the request stays expired for a person to re-arm, and the Agent is told it is parked, not refused), `re_ask` (the Station opens the same request again with a new deadline) or `enact_recommendation` (the recommended option is approved, signed `expiry` and never as a person's green ink, audited `approval.expired.enacted`). A request naming no mode takes the new charge setting `default_on_expiry` (`park`). For a step that needs green ink, `enact_recommendation` is accepted only where the new Station setting `[approvals] enact_on_expiry_for_green_ink` is on and the effective policy accepts it (the shipped `default` profile asks for `false`; `open` accepts it), when the request is filed and again at expiry. Outer Office and `ai6ctl green-ink list` show both beside the deadline. New in `ai6`: `OnExpiry`, `ApprovalRequest::{recommended, on_expiry, recommending}`, `Approval::{refused, parked, enacted_on_expiry}`, `ApprovalStore::enact_expired_approval`. An expired request is no longer described as refused.
- A request with `on_expiry` of `re_ask` is asked again at most `[approvals] re_asks` times (3 by default, a limit; `none` is no bound), counted on the request (`ApprovalRequest::re_asks`, which only the expiry's own re-asks add to); after that it parks as `park` does. The shipped `default` profile accepts up to 3 and `open` any number, and a value outside the profile in force is reported as data.
- A `merge`, `push` or `delete` step is checked against what its Mission is linked to when it is asked about: a `merge` must name a pull or merge request among the Mission's active links, a `push` or `delete` a branch among the branches of its links and its safe house, and a refusal names the target and what it was compared with. A Mission linked to nothing of that kind has nothing the target could contradict, and a `release` names a tag, which no link holds. The same Operation setting as the issue check (`green_ink.check_issue_links`) turns it off. For a `merge`, the tracker is asked too when its provider can say (GitHub and GitLab answer for a pull or merge request through the new `Tracker::target`, which defaults to "cannot say"): a pull request the tracker does not find, or one opened from a branch the Mission does not hold, is refused naming both. A target the tracker could not be asked about is listed on the request as `unchecked` (`ApprovalRequest::unchecked`, shown in the green ink document as `unchecked`). New in `ai6`: `LinkedResources`, `ActionScope::{check_resource_link, linked_pull}`, `TargetKind`, `TargetLookup`, `TargetAnswer`.
- An Operation's charge consumes the approvals a person signed. Each approved, unexpired approval of its Missions that no gate, lease or other Run has taken up is offered to its next turn as an `approval_decided` event (once per approval: the request, Mission, Agent, step, signer, the signer's note and the deadline), and the new `approval_not_enacted { approval, reason }` tool files a Report to the Operation, kind `approval-not-enacted`, linked to the approval and its Mission, when the charge cannot take the step (audited `approval.not_enacted`; the approval stays valid until it lapses). An approval still unused after the new charge setting `approval_unconsumed_wakes` turns (2 by default; `none` never flags one) is told again as the health event `approval-unconsumed`, naming the request, the Mission and the turns it stood through. New in `ai6`: `ApprovalStore::unused_approvals` and `ChargeDefinition::approval_unconsumed_wakes`.
- `ai6ctl` presents a keystore-held client certificate for mutual TLS on HTTP requests and WebSocket attachments. Select `--client-cert`, `UNEX_CLIENT_CERT` or `[unex] client_cert` (`auto` by default, `none`, a thumbprint or subject query). Auto sends a sole match to the server's requested CA list and fails naming several matches. The configured trust anchors still verify Universal Exports, and HTTP requests keep the proxy the environment names.
- M, and people with `station.host` on a Station, can repair that Station's host through its Bohío node: read its status and log, run a command, restart it, config-check it, roll it back or install a release, each as `ai6 theater repair` on the target, started by the Headquarters Station. M has the tools `station_host_status`, `station_host_logs`, `station_host_exec` and `station_repair` (M's charge only; a Station's or an Operation's charge has none, and Moneypenny has no host tool); people use `POST /v1/user/stations/{id}/host/status`, `/logs` and `/repair`, relayed to the active Headquarters Station and never to the target, `ai6ctl stations host ID status|logs|repair|requests|decide`, and the Host tab of a Station's page in Outer Office. Each act is audited first as `station.host.act` with the asker as actor and the command in the record, and does not run when the record cannot be written.
- The repair profile decides each verb: the `facts` rules `repair.unattended` (the verbs that run without a person; `status`, `logs`, `config-check` and `restart` in `default`: `exec` waits, since it runs any command, an install included) and `repair.permitted` (the verbs the profile allows at all; a verb outside it is refused naming the profile, layer and rule). A verb held for a person files a request (record family `repair_requests`: Station, verb, SHA-256 of the arguments, asker, reason, decider), which a person with `approval.decide` on `station:<id>` decides through the gateway, `ai6ctl` or Outer Office; M is woken `repair_decided:<request>` and asks again, which runs the act once for exactly the arguments decided. A request nobody decided or took lapses after `[node] repair_request_life` (24 hours); `[unex.gateway] host_act_wait` and `host_acts_waiting` bound a person's waiting request. `approval.decide` now also means something at `station:<id>`.
- Who may reach a Station's Bohío node is AI6 data, in the Registry and revocable on a running stream. Each Station publishes `station_nodes/<station>`: its node's id, endpoints, account and version, signed by the Station's identity the way its sealing key is (a record whose signature does not hold is ignored). A grant (`node_grants`) names the node (`station:<id>` or `*`), the subject (`headquarters`, the Station that holds the lease now; `station:<id>`; `person:<id>`), Bohío's permission names, the directories and programs, an expiry and who made it. The node reads them every `[node] refresh` and answers every connection and stream from them: a grant taken away ends a running stream within a refresh and Bohío's `[link] recheck`, the last good copy (`<state>/node/grants.json`) answers while the Registry is dark, and with no copy nothing it grants is allowed. Each node gives Headquarters, once, the default grant `default:<station>` (`info`, `fs.read`, `fs.write`, `exec`, `shell`, `session`; a deleted one is not made again). `ai6 theater grant PEER --allow ...`, `ai6 theater grants` and `ai6 theater serve revoke PEER` manage the grants made on the host, which need no Registry and are audited as `station.host.grant.local` when it answers; the node dials its `[node] dial` entries (`headquarters` follows the lease).
- `ai6 theater serve` serves the Station's Bohío node: the Bohío library linked into `ai6`, with AI6's own settings, key and grants and no Bohío configuration file. Its settings are the `station` record's `[node]` table (`listen`, `dial`, `station_unit`, `node_unit`, `install_dir`, `releases_keep`, `health_wait`, `refresh`, `spool_max`; the node reads them at start and keeps the last good copy in `<state>/node/settings.json`). Its key, `node.key` in the state directory, is a Noise key made at first start with no access but its owner's, and `ai6 theater serve id` prints the node's id. `node.lock` keeps one holder: `ai6 serve` serves the node on its own threads only when the host's bootstrap file sets `[station.node] in_process = true` (default false, so a Station serves no node until its owner installs one) and no `ai6 theater serve` holds it, says `serving the Bohío node in-process; it stops with the Station`, and reports `node.hosting = "in-process"` at check-in. Until grants are in the Registry, a peer is let in by `<state>/node/local-grants.json`.
- People reach a Station's host through its Bohío node with grants AI6 makes and can take back, through the gateway. `POST|GET /v1/user/stations/{id}/host/grants` and `DELETE .../grants/{grant}` need the new action `station.host.grant` on `station:<id>` (on every Station for a grant to every node; the chief holds it, no seeded role does) and are audited before they act; a person enrolls the Bohío client key their client holds with `POST /v1/user/me/bohio-keys` (their own sign-in, not an API key; `GET`, and `DELETE .../{key}`): it is pending until a node sees it complete a handshake within `[unex.gateway] bohio_key_proof_wait` (600 s), one key belongs to one person, and the node audits the proof (`station.host.key.proved`). A person's key reaches a node only while the gateway's answer, asked every `[unex.gateway] host_recheck` (10 s) and standing `host_answer_life` (60 s), says the person holds the new action `station.host` on that Station: a person who lost it, one the directory no longer knows and a gateway that stopped asking are refused at the node's next question. A grant of `exec`, `shell`, `session`, `forward.connect`, `forward.listen` or `power` is a fact the policy in force judges (`facts.grant.reaches`): `default` reports it with the answer, a profile a person chose may refuse it, `open` asks nothing.
- Every event a Station's Bohío node reports is an audit record `station.host.<event>` (`link_up`, `link_down`, `opened`, `refused`, `revoked`, `paired`, `pairing_refused`, `stranger`, `forwarded`, `power`, `media`, `vscode`), the actor being the peer's subject (`station:<id>`, `headquarters:<id>`, `person:<id>`, else `unknown:sha256:...`). The node only queues an event; a writer files it, and while the Registry cannot be written the records wait in `<state>/node/audit-spool.jsonl` (private) and go out first, in order, once it can; past `[node] spool_max` the oldest are dropped and one `station.host.audit_dropped` record counts them. What AI6 itself starts over a node is audited with its command before it runs, and does not run when its record cannot be written (`station::node::act::audited`). Bohío's events carry no command or path, so what a person runs with their own client is audited per stream.
- A Theater can be another Station's host: `access = { station = "<id>" }` (kind `station` in the check-in) reaches it through the Bohío node that Station serves, never by an address in the Theater's settings. This Station reads that Station's signed node record in the Registry (a record that does not verify is ignored), dials its first endpoint pinned to the node id, shows its own node key and holds what that node grants `station:<this Station>`: a Theater needs `info`, `fs.read`, `fs.write`, `exec` and `shell`, and a reverse `forward` is offered only when the grant also holds `forward.listen` (the probe asks the node what it offers). A node that grants nothing leaves the Theater unreachable with the reason and the grant to make (`ai6 theater grant …` on that host, or a grant to the Station through the gateway). Every command and terminal started there is audited first (`station.host.act`) and not started when its record cannot be written; the Station's own host, the Theater `local`, never goes through a node. A node that only dials is reached over the link this process's node holds. A node grant (and `ai6 theater grant`, and the grant route) now also carries the rules `forward.connect` may reach and `forward.listen` may bind (`forward_connect`, `forward_listen`; `--forward-connect` and `--forward-listen`), as Bohío writes them: a forward permission with no rule allows nothing, and a bind no rule allows is refused by the node. `ai6 config check` notes an `ssh` Theater whose host is an endpoint of a verified node record. The probe now also reports why a part of a host (programs, files, terminals) is unavailable.
- `ai6 theater repair status|logs|config-check|restart|install|rollback` repairs a host's Station from the host itself, each verb printing one JSON object and exiting non-zero when it did not do what it was asked. With `[node] install_dir` set the host keeps `releases/<id>`, `current` (the release the Station runs), `node` (the last release that passed the health wait) and the order `current` moved in. `install RELEASE --manifest FILE [--manifest-sha256 HEX]` checks every file of `incoming/RELEASE` against the version 1 manifest (a file it does not list, a missing one, a link, a path outside `bin/` and `lib/` or a differing SHA-256 refuses, with nothing changed), switches `current`, restarts the Station and waits for its unit and a check-in newer than the restart within `[node] health_wait`; a release that does not get there is taken back and `node` never moved. A release that does moves `node`, removes the oldest releases past `[node] releases_keep` (never the two in use) and restarts the node's own unit once its answer is out. `rollback [RELEASE]` returns to the named release or the one before the current. Without `[node] install_dir`, `install` and `rollback` answer `unsupported`, naming the setting.
- Antigravity Mission loadouts can start stdio MCP servers and block individual tools. The handler reports loadout write paths and network limits as unsupported.

- A Mission Run on Claude Code whose Operation's `web` reaches a host, with its harness on the Station's host, sends `WebFetch` through a loopback proxy the Station starts for the Run (`HTTP_PROXY` and `HTTPS_PROXY` with the Run's token in the URL, an empty `NO_PROXY`). The proxy resolves the host itself, refuses with `403` when the host is not on `web_hosts` or any address it resolves to is one `web_denied` names, and checks the address the connection reached before it relays a byte, so a name that changes its address after the hook's check and a redirect to a denied address are refused; a request without the Run's token is `407`. The `[web_proxy]` table of the `station` record sets the handlers that use it (`claude`), the hosts a harness reaches for itself (`api.anthropic.com`), and the request head, waits and connections it bounds. The Run's own `--settings` carries the proxy in its `env`, so a user's or a project's settings `env` cannot route around it. Only the endpoints the Station itself sets (the model's base URL, the Cable and Theater tool endpoints) and `harness_hosts` (now also `platform.claude.com`, Claude Code's login refresh) pass unchecked, and the Mission's timeline lists them at launch. A tunnel reaches ports 443 and 80 unless `connect_ports` says otherwise, ends after `tunnel_idle` or `tunnel_total`, and counts against `station_connections`; name lookups are bounded by `lookup_timeout` and `lookups`; a failed `accept` backs off. A refused request is a Mission timeline entry and a `web.refused` audit record, at most one in `refusal_report_every`. A Run on another host, another handler and Codex keep the `assistant web-gate` hook as their only check.
- A review policy can name an arbiter: `on_no_agreement = "arbiter"` with `arbiter = { agent = "..." }` or `{ role = "..." }`. Once the panel's rounds are spent without agreement, the arbiter casts one deciding vote in a round of its own, after reading the others' reasons: a pass passes, a redo sends the author back (up to `redo_limit`). It is bound as a reviewer is: a veto that stands is never overruled (a vetoed round does not reach it), it is not the author, on the author's model or on the panel, with `distinct_models` of 2 or more it shares no model with a reviewer, and a pass still needs the policy's different models. One that cannot be placed (no Agent qualifies, its handler is not reported, it is quarantined or held), that runs out of the review's budget, or that abstains, fails or times out sends the review to a person, recorded on the timeline (`arbiter_fallback`) with the reason; it never passes by default. The default stays `person`, a policy that sets `arbiter` without choosing it (or the reverse) or names a panelist as its arbiter is refused, and choosing it is no weakening, though a brief from outside cannot swap a policy that decides with a person for one that decides with an arbiter. The arbiter's vote and reason are on the review record (`arbiter` on the record and on the vote), in the timeline (`asked_arbiter`, `arbiter_placed`, `vote` with `arbiter`), in `ai6ctl reviews show` and in the Mission's review document, and count on the scorecard tally like a reviewer's. A person with `mission.review` can still overrule. New in `ai6`: `ArbiterSeat`, `OnNoAgreement::Arbiter`, `ReviewPolicy::arbiter`, `Reviewer::arbiter`, `Step::Arbiter`, `choose_arbiter`, `arbiter_step`.
- The `ai6_tracker` kind gains a last slot, `landed(LandedRequest { item, branch }) -> LandedAnswer { landings, unchecked }`: what proves that the change an issue asks for is already on a branch. A `Landing` is a `closed_completed` issue, a `merged_pull` (a pull or merge request linked to the issue and merged into the branch) or a `commit` (a commit on the branch whose message closes the issue; `ai6::closes_issue` is the one reading of `closes`, `fixes` and `resolves` before `#N`, and a bare mention is not one); `unchecked` names what the instance cannot answer. The default looks at nothing. `github` answers all three (`landed_reads`, default 10, bounds the pull requests it reads), `gitlab` a merged `closed_by` merge request and a closing commit, `jira` only `closed_completed`, for a done issue resolved as one of `completed_resolutions` (`Done`, `Fixed`). The slot is part of the kind's floor, so the pinned floor hash and `kinds.json` change: a provider library built before it is refused until it is rebuilt.
- A brief can end as `already_implemented`: a new `MissionOutcome` state (JSON `{"state": "already_implemented", ...}`) for a brief whose change was already on its target branch, filed done with the branch, why, who settled it (`by`: `tracker` or `agent`), what the tracker found (`proofs`) and the Agent's evidence. `GET /v1/missions/search` and `ai6ctl missions search` show how a finished brief ended (`outcome`, a fifth column), so it is told apart from `done`,, the Mission view of a brief that ran no Run says `already_implemented` (`pending.kind`) and why, and the report written on its issue says no work was needed.
- A Source instance may check the tracker before it places a brief (`preflight = { check = true }` under `sources.<name>`, off by default): the Tracker says whether the issue is closed as completed, a pull or merge request linked to it was merged into the Operation's `workspace.settings.base`, or a commit on that branch closes it. Proof holds the brief for a person's verification, as a finished Mission waits for it: a held brief with a `landed` finding, "already implemented (by tracker: <evidence>)", which they confirm (`POST .../held-briefs/{key}/confirm`, `ai6ctl held-briefs confirm`; the brief is filed done as `already_implemented`, with no Mission and no Run, audited and on the timeline) or release (it is placed as any brief is). `settle_unverified = true` settles it at once instead, and is reported as a weakening. A tracker that finds nothing, cannot say or fails lets the brief go on, and says so on the timeline. A plan or output review that applies to the work (the Operation's, the brief's role's, or any role the roster has when the brief names none, since placement may choose it) keeps the tracker from settling it (`kept`): no setting lets a brief skip a review.
- A Source instance may give the first turn of a Mission's Run to one question (`preflight = { decide = true }`, off by default, bounded by `decide_secs` (300) and `decide_tokens`): whether the work is already on the target branch. The Agent holds only what reads, its only tool is `landed_verdict` (done, not_done or unsure, with evidence), which exists for that turn alone, and the turn's tokens are the Run's usage. Anything but `done`, or no answer in time, goes on with the real brief in the same Run; `done` ends the Mission as `already_implemented` through the same plan or output review and verification as any finished Mission, with the evidence on the timeline and in Audit (`mission.already_implemented`). A handler that cannot be held to reading, or a Mission whose plan is reviewed first, is not asked.
- Policies. The root `policies` record (a global singleton, `config.manage` on `config:policies`) names the policy in use (`use`, `default` when left out) and holds the person's own (`policy.<name>`: `from`, `description`, and `rules.<section>."<key>"` of `expect`, its `value`, `values`, `min` and `max`, `on_unmet` `report` or `refuse`, and a `note`). The install ships `default`, which reports the settings outside their defaults that the old lists named, each with its explanation as the note (the `station`, `unex`, `registry`, `roster`, `cables`, `tls`, `assistant`, `compartment` and `review` records, and the `facts` a Station computes), and `open`, which has no rules, as data under `crates/ai6/policies/`; `limits.toml` there is the install's limits. An optional system file, `policies.cfg` beside `ai6.cfg` or `unex.cfg` or the path of the new bootstrap key `policies_file`, holds `[limits.<section>]` rules that a record cannot go beyond: a rule held with `on_unmet = "refuse"` fixes its key, and a record that writes one is refused naming the layer. `ai6::directorates::m::policies` builds the effective policy and judges a stored `station` record against it (`EffectivePolicy::judge_record`, `SettingFinding`); nothing acts on the findings yet. The `ai6_config_policies` table is created on open in SQLite and PostgreSQL. `Limit`, `Seconds`, `TimeLimit`, `Rate` and `ChosenSettings` are coqui-builder leaves, and those records and their tables derive its `Describe`, with the rank each bound declares. `StationFacts` (secrets, Moneypenny, Operations) are the standing facts a policy judges as the `facts` section.
- `[unex.moved_credentials]`: `sweep_every` (30 seconds, more than 0; a pace, not a bound) is how often the sweep of the secrets the gateway made from pool credentials runs, whatever the provider poll is, and `remove_attempts` (5, at least 1; more or `none` is reported as a weakening) is how many times the removal of one value is asked before the sweep stops asking and reports it, after waits that double. The sweep also removes values of a moved name that have no record and no pool, once they are older than a request lives. A person cannot write the marks of a moved secret (`moved_from` now names the configuration scope too, with its parts written so it reads one way; `remove_attempts`, `remove_after` are new), a secret is retired only when no pool of any scope and no other record names it and only while its pool is as it was read, its record is written retired before its value is asked, and a write held for `confirm` asks nothing. An account of a kind no Station reports is refused when any setting holds a value that is not a reference or a boolean, nested or not, signing in or not. New in `ai6`: `UnexMovedCredentialLimits`, `ValueInfo::written_at`, `directorates::q::inline_seal::{Mark, parse_mark}`.
- A Run and a charge record what they ran on. The Run record keeps the roster revision its Station held and the route (handler, model, pool) it started on, and the charge record the same for its last turn; the Mission history returns them as `roster_revision` and `route`, the charges routes as `ran_on`, `ai6ctl mission` and `ai6ctl run` print a `RAN` line, and `ai6ctl charge show SCOPE` prints a charge's. A charge that goes on with the harness it kept logs `reusing Agent ... on revision N, route R`, and one that starts a Run logs the route too. The fields are optional, so a record from before reads without them, but `RunRecord` refuses unknown fields: an older Station cannot read a Run record that has them, so upgrade every Station that shares a Registry before the first Run starts on a new one.
- A Run records the restrictions its Operation's exposure policy held an exposed Run to when it started (`restrictions` on the record and in the Mission history, on `ai6ctl`'s `RAN` line), and a Run that starts under another set than the Mission's previous Run writes an `exposure-changed` event on the Operation's timeline, naming the restrictions `added` and `removed`, beside the log line a drifted launch exposure already had. The same deploy note applies.
- The effective view of an Operation (`GET /v1/user/roster/operation/{id}/effective`) returns `exposure_restrictions`, the restrictions an exposed Run is held to once the preset and `restrict` apply, so `strict-except-secrets` shows what it means before it is applied; `ai6ctl operations show ID --effective` prints it.
- `ai6ctl mission-proposals list|show|approve|reject --operation <ID>` decides the child Missions Agents proposed (`mission.create`), as `issue-proposals` does for issues.
- Approving a Mission proposal runs a placement dry run against what the Stations published and refuses, with the reasons, a brief no posted Agent can take (HTTP 409). The approver can file it anyway with `{"allow_unplaceable": true}`; the override is audited as `mission.proposal.placement_overridden` and reported in the answer. Nothing is placed by the dry run, and an Operation no Station has published is not judged.

- `GET /v1/user/operations/{operation_id}/held-briefs/summary` (`mission.read`) and `ai6ctl held-briefs summary`: the briefs vetting holds, with no text of theirs: key, handle, source, the title as filed (cut to `[text] mission_title_chars`, and left out for a brief held for screening), the kinds of finding and when it was held. The attention summary uses it, so a person who only reads an Operation is told of its held briefs; the full list, the document, release and refusal still need `mission.create`.
- An assistant outside AI6 can use `POST /v1/mcp` with a personal key scoped to `assistant.external@config:assistant` or a session token minted by a signed-in person. Every seeded role holds the action. The endpoint serves read and proposal tools, with tool results fenced in `<ai6-data>`. The assistant's host stores its credential and runs its schedule.
- Outside-assistant proposals wait for their person's confirmation in Outer Office. The Registry holds each `propose_*` card and its credential binding. A changed preview returns a new card for the person to confirm. `memory_write` and `memory_forget` create exposed Report proposals in the person's own scope. Both forms count toward the person's outside proposal limit.
- `GET /v1/user/brief?since=` and the `brief` tool: the data a morning brief is written from, derived on each request and kept nowhere. It lists what waits for the person (the attention summary's current and unverified items), the conditions that began since `since` and have passed, and the Missions queued through Moneypenny or an assistant that changed since, read with the caller's own credential (a key narrowed to `mission.read@operation:G` is told of G alone) and bounded by `[timeline]`: `since` is moved up to `attention_history` ago (`capped` says so) and the lists are cut at `attention_items`. A proposal of an outside assistant is never told to a key, a session token or a tool. AI6 keeps no last-brief time, time zone or timer.
- A brief or a tasks read looks at the briefs of at most `[timeline] attention_reads` Missions (500), the ones that changed last first, and drops by `since` before reading any. What it did not look at, and any brief it could not read, is counted in `queued_omitted` and the `queued_missions` coverage entry, and the answer is `complete: false`. A Mission's provenance `reference` shows the key, token or conversation behind it only to the person who asked; others see `assistant:` or `moneypenny:`.
- `GET /v1/user/tasks` and the `tasks` tool: the caller's Missions queued through Moneypenny or an assistant outside AI6 (state, when it last changed, `via`, link) and what waits on them.
- Outer Office's Tasks page lists the Missions Moneypenny or an assistant outside AI6 queued and what waits on the person, with each outside assistant's proposal as a card ("Proposed by your assistant, outside AI6") to Confirm, which names the digest of the card shown and replaces it when the answer is `changed`, or to Cancel. The Missions page has the chips "Mine", "Queued by Moneypenny" and "Queued by an assistant"; the bell's `assistant_proposal` item opens Tasks; the create-key form offers `assistant.external@config:assistant`. The route table has the `tasks` page and the Missions fields `mine` and `via`, and the attention item points at Tasks instead of Overview.
- A Mission queued from a confirmed proposal records how: its provenance `reference` is `moneypenny:CONVERSATION:PROPOSAL` or `assistant:KEY_OR_SESSION:PROPOSAL`, set only by the gateway's own request (a request extension no client can send); the create route's body takes no such field. `GET /v1/missions` takes `mine=true` and `via=moneypenny|assistant`, and the `missions` tool takes both.
- LiteLLM and Open WebUI accounts. The Station links `coqui-acp-litellm` and `coqui-acp-openwebui`, so `litellm` and `openwebui` are pool account kinds (`provider` may be left out) that provide `anthropic-api` and `openai-api`: Claude Code takes the key as `ANTHROPIC_API_KEY` at the proxy's or server's address and Codex as an OpenAI key, and the Station reads the account's models and usage (a LiteLLM key's budget and limits, an Open WebUI person's token totals) through the provider. `credentials = "sign-in"` on such an account takes its credentials from the provider's own sign-in instead of from secrets: `ai6 pools sign-in POOL ACCOUNT` runs the sign-in on this host (LiteLLM's SSO, an Open WebUI email and password or LDAP user, or a key typed in), relays its pages and questions to the terminal, and seals what it made in the Registry to the Stations named, as a harness login is sealed. The Headquarters Station's round renews it through the provider on the Station that holds its renewal lease, under the revision check, so an older renewal never replaces a newer one. A secret is read with the terminal's echo off where the platform allows, is never printed or logged, and only the one credential the harness's slot takes reaches the harness. `credentials` defaults to `secret`; nothing is weakened by choosing `sign-in`.
- A Run's end has a cause. A Run lost for any reason keeps on its record how its harness was seen to end (`ended_by`: `exit-code` with the code, `signal`, `stream-closed`, `station-gone`, `stopped`, `unknown`) and when it was last seen active (`last_activity_at`), beside `lost`; the Mission's timeline gets a `run` event `lost` with them. A Station fenced out of a Run writes a `run` event `fenced` naming the refused operation (lease renewal, status update, start record, hand-off, retry), the fence it held and the Station and fence that hold the Run now, and a start the Registry refuses writes `start-refused`. `ai6ctl mission` prints a `LOST` line and the gateway's Mission detail carries `ended_by` and `last_activity_at` on each run. New in `ai6`: `RunEnd`, `RunEndKind`, `RunUpdate::ended`. Records written before this read as they were.
- A Run a Station re-attaches to goes on only when its gate answers. After a re-attach the Station makes one `check_approval` round trip (the gate that carries green ink and approvals) by the way the harness reaches it, through the runner's relay for a runner's Run (new runner call `_ai6/cable_probe`), through the forwarded port on the Theater for a wrapped harness, on the Run's own endpoint otherwise, and writes `gate-checked` to the Mission's timeline; a gate that does not answer (`gate-unavailable`) refuses to continue the Run, which is given up with that reason; the check runs once the Station is reading the Run, since a runner's relay is answered only then. A round trip waits `[green_ink] gate_timeout` (a wrapped attempt counts two), and the check stays within three quarters of `[scheduler] control_timeout`. A wrapped harness is checked at each resume with `curl` or else `nc` under POSIX `sh`; a Theater with neither is `gate-unprobeable`, refused like a down gate, and `gate_check_tries = 0` relaxes it, reported. The runner answers `_ai6/cable_probe` only for the Station its Run is bound to. A refusal that comes after the Run finished leaves its Mission as it ended. A Run that ends by itself clears its runner key, so a later cancel does not wait on it. `[recovery] gate_check_tries` (default 3) sets the tries, and `0` skips the check, a weakening reported on the timeline as `gate-check-skipped`. A wrapped harness whose Cable forward cannot be opened again is logged as a warning.
- A cancel of a Run a runner supervises (live here or waiting to re-attach) answers `applied` only after the runner reports the Run ended or gone; when that cannot be confirmed within `[recovery] probe_timeout`, the Mission is abandoned and the control is `rejected` with a reason that says the process is not confirmed gone and a `cancel-unconfirmed` timeline event. Asking again stops the Run again and confirms it. A `gate_check_tries` of 0 is listed among the Station's weakenings.
- The values the new `run` timeline events carry are cut to what the timeline takes and stripped of control characters, so a long reason no longer drops the event; a Run the Registry would not let this Station mark lost is written as `fenced` and not `lost`; the same fence is written once; and a Station that takes a Run over starts with no `ended_by` or `last_activity_at` of its holder's.

- What Claude Code says of a turn reaches the Run ledger. With `hook_plugin = true` in `[providers.claude]` (off by default, and reported as a weakening), each Run loads `coqui-acp`'s hook plugin: a turn's subagents, compactions and model switch are kept on the ledger line that ends the turn (`_meta` `dev.coqui.ai6/turn`, a turn record whose tags are `acp:claude:subagents`, `acp:claude:compactions`, `acp:claude:model_switch`, ...), and a failure the plugin says is a limit (a billing or authentication failure) ends the turn as a limit, so the pool moves the Run to another account. A payment refusal (HTTP 402) is a credit limit and a conversation too long for the model (`prompt_too_long`) is a context-window limit, with or without the plugin. New in `ai6`: `TurnFacts` and the `turn_facts` event. `hook_wait_ms` (500) bounds the wait for the plugin's report.
- Input typed into a Run reaches its Station through the Registry, whichever gateway the person typed at and whichever the Station is linked or polling at: it is mail to `station:<id>` (`station:` for a Run no Station holds), sealed under `[unex] relay_key`, taken once and in the order typed. Controls are read back from the Registry by revision (`ControlStore::controls_since`), and every change of one is a compare-and-swap on its record (`ControlStore::update_control`), so a control asked at one gateway is offered by another to its Station and never by two, and the Station's answer at one is what a status read at another shows. A Station that holds the shared token names itself in its Run registration (`RunRegistration.station`), as it does when it polls; a certified Station may name only itself. The gateway holding a Station's link keeps `station-link-up/STATION` in the Registry while it is up.
- Live tracker reads, MCP tool listings and pairing requests go through the Registry, so the person's request and the Station's poll need not reach the same gateway. A request is sealed mail (`source-reads:`, `mcp-tools:STATION` or `mcp-tools:` for a request that names no Station, `pairing:STATION`), taken once by the Station at any gateway, and its answer is sealed mail back to the gateway that asked; a Station takes only the kinds it reads, so mail of another kind stays in its post. A request nobody took when its caller stops waiting is taken back out of the post. Pairing requests that wait are one document in the Registry (`pairing-open/waiting`: who asked, of which Station, which action; no secret), so `[unex.pairing] pending_per_station` and `pending_per_person` count over every gateway, and an answer is accepted only once, from the Station the request was handed to; an invitation secret or a PIN is in the Registry only inside sealed mail. A result for a tracker read or an MCP listing that nobody waits for any more is now answered `204` instead of `404` (the answer is mail and expires unread). `[assistant.gateway] source_reads` bounds both the unexpired mail in the post and the callers one gateway holds waiting. New `[registry.limits.mail] body_bytes` (default 2 MiB) bounds one piece of mail as the Registry holds it, where mail used the 16 KiB access-token record bound; the default carries the largest answer a Station gives (`source_answer_bytes`, 1 MiB). A value other than the default is reported with the Registry's other limits.
- Runs work across gateways. A Station registers, publishes and is controlled at whichever gateway its link or poll reaches, and a person views, writes and reads the board at any other. A Run is one document in the Registry (`gateway-run/RUN`: its Operation, Mission and Station, its latest lifecycle event, the gateways that ingest its frames, its schema frames), registered under the same rules at every gateway (another Operation, Mission or Station is `409`); a Mission's launch brief is one (`gateway-brief/OPERATION~MISSION`). Every gateway mirrors both, so the board lists a Run registered at another gateway with its lifecycle and brief within a poll, and `forget_mission` at one removes the Run and brief from all boards. Attach tokens and connection tickets are documents under the SHA-256 of the secret (`gateway-attach/`, `gateway-ticket/`; the secret is never written), spent by the one removal that wins. A token minted at one gateway can be exchanged at another. A spent token or ticket stays spent only while other processes cannot write the `gateway-*` Registry rows. Stations can still write these rows until a separate gateway database role is deployed. Expired tokens and tickets are swept at each full read. The write lease of a Run is one document (`gateway-lease/RUN`), so a writer at one gateway is refused while another gateway's connection holds it, and it is free when that connection closes or its gateway stops saying it is up. Frames a gateway ingests are offered to the relay on `run:RUN`; a gateway with a viewer of a Run watches the stream while another gateway is up, merges the frames it is given with its own by sequence number and tells its viewers in order, holding a frame past a gap for `[unex.relay] gap_wait` (1 s) for the one before it. A viewer that attaches at a gateway that did not ingest the Run waits up to `[unex.relay] catch_up` (5 s) for the frames the ingesting gateways hold (`run_wanted` and `run_have` mail between gateways). Nothing is written for frames while no other gateway shows the Run. A control request reads the Run records of its Mission only (`RunStore::mission_runs`) and knows a Mission registered at another gateway. `RelayHeads` has the newest revision of the run and brief families, so an idle mirror costs no read. The documents are sealed under `[unex] relay_key` with their family and key as associated data (a document that does not open is none, so a Registry writer without the key forges no ticket, lease or Run), and a Run is listed on the board only while a gateway that registered or ingests it is up. For shared Run data, every gateway with a Registry needs the same `relay_key`. Run registration, attach and write lease requests answer `503` when the key is missing or differs. A brief is kept for the other gateways without its prompt, and a brief that cannot be kept never fails a registration. A guess at an attach token, a ticket or a socket costs one read and no write, and `[unex.gateway] attach_tries` (60) bounds the tries per gateway process and per client address in a `[login]` address window. Behind a proxy, configure `client_address_header` to name the header the proxy fills with the client address. A viewer that falls behind its queue is not dropped: it is subscribed again and told the frames after the last it was told, from the history. A write attach takes its place and lease before the Registry is asked and gives them back when it does not finish, also when its future is dropped.
- The relay between gateways. Several `universal-exports` processes serving one site reach each other through the Registry alone: mail with an exactly-once take (`ai6_gateway_mail`, `GatewayRelayStore`), frames of a stream one gateway ingests and another shows, written only while another gateway watches (`ai6_gateway_frames`), delta reads on `revision` (`FactorStore::factor_since`, an index on `ai6_factors (family, revision)`), and a presence document per gateway. One poller per gateway asks for what is newer, so the load on the Registry is fixed by `[unex.relay]` (`poll`, `resync`, `presence_every`, `presence_ttl`, `mail_ttl`, `mail_page`, `mail_per_addressee`, `frames_flush`, `frames_rows`, `frames_bytes`, `watch_ttl`, `hold_ttl`) and does not grow with the traffic: about four reads a second and a write every five seconds per idle gateway at the defaults. The new tables are made when a Registry is opened. `GET /v1/user/gateways` lists the gateways that are up (`config.read` on `config:unex`). Everything a gateway leaves in the Registry for another (the whole body of a mail, each frame) is sealed under `[unex] relay_key`, a file every gateway sharing the Registry must hold; the first to start makes it, readable by its user alone (default `relay-key` in the state directory), and a copy given to a replica is made owner-only before it is read. What does not open for the mail or frame it was found in (written without the key, lifted from another, put back after it was taken) is dropped and counted. A gateway whose key differs from the others' (a check document, `gateway-relay/key-check`, tells) starts degraded as `gateway-relay-key` and relays nothing; `GET /v1/user/gateways` shows each gateway's key fingerprint. Only a `mail_ttl` longer than its default is a weakening of `[unex.relay]`; a table that cannot work is refused.
- The `cache` record, a new configuration family (global, a Station's own record over it, applied live), sets the prompt cache lifetime each kind of Run asks its harness for: `short` for Missions, Sleeper windows and reviews, `long` for Moneypenny, and a charge follows its wake interval (`charge_long_from`, `charge_long_to`). Claude Code gets it as `CLAUDE_CODE_PROMPT_CACHE_TTL` and its sub-agent twin (`DISABLE_PROMPT_CACHING` for `off`); an Agent's own `env` wins; Codex ignores it. `AgentStart` and `AgentResume` carry `cache_lifetime` (coqui-acp's `CacheLifetime`, by name on the wire; absent reads as `default`). The usage ledger of a Mission records each Run's kind, the lifetime asked for and its cache hit rate, and the same by kind (`MissionUsage::caches` and `kinds`; a ledger written before reads with none). On a subscription the default was the 1-hour write (2 times the input price) for a Mission whose cache nothing reads again. No setting is a trust weakening; a lifetime above the kind's default is logged. New SQL table `ai6_config_cache`.
- Outer Office shows a locked key's ceiling on a child's record form. The effective view (`GET /v1/user/roster/operation/ID/effective`) carries `locks_below`, the ceiling of each locked key for an Operation placed under `ID` (the tightest among `ID` and its ancestors, with the Operation that holds it and what a child may hold); the Operation form reads it for its `parent`, lists the ceilings above the form, marks the choices they rule out and refuses a looser value on its field before sending. The gateway still refuses the roster a looser value would leave. New: `ai6::directorates::m::locks::{Ceiling, Bound, ceilings_below}`, `universal_exports::{EffectiveCeiling, EffectiveBound}`.
- A write that loosens an Operation's subtree cap or locks is told and audited. A subtree cap raised or lifted, a key dropped from `locked`, a locked value raised, and an Operation removed while it held a cap or a lock each add a line to the answer's `weakened` (`PUT` and `DELETE` of an Operation, and `resources/apply`) and one `roster.loosened` audit row per write, naming the Operation and key. The write is stored all the same; moving an Operation to another parent is not a loosening. New: `ai6::directorates::m::locks::loosenings`.
- Web tools by Mission policy. An Operation's `web` (`denied`, the default, `limited` to `web_hosts`, or `open`, with `web_denied` naming what the web tools' gate refuses: loopback, link-local, metadata and private by default) decides what a Mission's Run's web tools reach on every handler, but a `desk` Run has none: Claude Code gets `WebFetch` to the listed hosts behind the `assistant web-gate` hook, or `WebFetch` and `WebSearch` at `open`, where it had none; Codex gets `web_search` `disabled`, `disabled` or `live`, where it kept its own default. `web` is lockable (`locked = ["web"]`): a locked ancestor's value is a ceiling, and a limited child's hosts must be within the ancestor's. A locked `web` also holds the ancestor's `web_denied` entries. A brief may narrow it (`web` beside `stations`) and never widen it: a brief that asks for more, or names a host that is no host name, runs at the Operation's value and says so on the Mission's timeline. The gate checks addresses before the fetch and does not see redirects or a changed address. `limited`, `open` and an emptied `web_denied` are reported weakenings. The value is read again at every start and resume.

- The `ai6_account_provider` kind, in `ai6-api` (`ai6::account`): coqui-acp's nine `account_provider` slots with the same requests and answers, and one more last argument, `host`, on the six that do work (`login`, `renew`, `watch`, `usage`, `models`, `signed_in`): an `ai6_account_host` object the Station lends for that call alone, whose `context()` says where the call runs (`AccountHostContext`: station, and operation, pool, account, run, agent and egress when the call has them), with `egress(id)` (an `ai6_egress` object that `fetch`es an `HttpRequest`) and `secret(name)` beside it. The Station calls this kind only: a Rust provider of `account_provider` is wrapped unchanged (`NativeAccountProvider` drops `host`), and a script library may now serve `ai6_account_provider` (the same pin, publisher and `strict` checks as every script library, listed in the check-in's providers and chosen by an account's `provider` like any other). `account_provider` stays native-only, and the refusal says which kind a script serves. `kinds.json` lists the new kinds and the objects their slots take.
- The Station's host for script account providers. A provider of `ai6_account_provider` in a script is now lent a host that answers: `context()` (the station, the pool and the account of a plan usage read, the Operation when the pool is open to exactly one by its ID, and the Run and the Agent for a call made for a Run); `egress("")`, the call's own place and no other (the Station's own client), so another id is `not_found` and an Operation cannot lend its egress to another Operation's accounts; and `secret(name)`, the loadout secrets the call's own account record references (by name, or by the credential key that reads one, `api_key`), from the lease the call holds, audited by name (`account.host.secret`, resource `pool:<id>`, written before the value is returned) and never holding a value. A name the record does not reference is `not_found`, and so is every name for a call with no account. Each refused lookup is audited too (`account.host.secret.refused`, `account.host.egress.refused`); the Registry accepts the new `pool:` audit resource. `secret` is a `#[sensitive]` slot, so a script's copy is wiped when dropped by the host. A fetch is `http` or `https` only, never follows a redirect, and sends and reads at most `station.accounts.host_fetch_bytes` (new, 1 MiB) within `station.accounts.host_fetch_timeout` (new, 30 seconds); a larger value, or `null` for either, is reported as a weakening. A Rust provider keeps the Station's process-wide HTTP client and is lent nothing. A script provider that loads is not reported as a weakening: its pin is the consent. The `usage` read of a provided account now names the Operation in its context when its pool is open to exactly one by ID.
- A script account provider's host is held to what its account names. A fetch goes only to the scheme, host and port of the account's own address settings and its kind's endpoint defaults (`station.accounts.host_fetch_origins`, `account` by default; `any` is a reported weakening), never to a link-local or cloud metadata address, and, unless it is the account's own origin, never to loopback or a private network: the address is checked as the connection is made, with an IPv4-mapped address counted as its IPv4 address. Only GET, HEAD, POST, PUT, PATCH, DELETE and OPTIONS are fetched, and `host_fetch_bytes = 0` turns fetches off. A refused lookup is audited with a fixed target, the length of what was asked and never the text (a provider could ask with the credential itself), and no record holds a value the call leased. A call is bounded: `host_secret_lookups` (8) and `host_fetches` (16) answer busy past them, `host_refusals_audited` (4) refusals are audited one by one and the rest counted in one `account.host.refused.capped` record, and a larger value or `null` of any is a reported weakening. When the call is over every lookup answers gone. A script's grant holds no credential, since it reaches a secret only through the audited `host.secret`; native providers keep theirs. What the Station keeps of a provider's error has every credential the call was granted or leased removed and is cut to 512 bytes. A script library serving `ai6_account_provider` in Python or Lua runs with the Station's privileges and is reported as a weakening; JavaScript, WebAssembly and Luau ones are sandboxed. A script source that serves one runs its calls under limits of 5 000 000 operations and 120 000 ms unless its settings give others, and a script may not take the ID of a provider AI6 maps an account kind to. The Run's Theater egress is gone from the host until a fetch can go through the Theater's transport. A pool's lookups made for one Operation are read with that Operation's audit.
- A script account provider's fetch origins come only from the account's own record: the values of the settings its kind marks as an address (`endpoints[].key` or `format: uri`), never the endpoint defaults the script declares in `offers()` (those count only for a native provider of a kind AI6 maps itself). A fetch no longer goes through an environment proxy, which would resolve the target past the connect-time check, and the always-refused list adds `fd20:ce::254`, `0.0.0.0/8` and the NAT64 forms of the metadata and link-local addresses. Every string of a usage report has the call's granted and leased values removed, as an error does. A source's own `limits` that leave out `operations` or `time_ms` are filled with the defaults, key by key.
- A route may name a model check, `model_check = "models"`, `"readiness"` or `"completion"`, so a Run is not sent to a gateway or host whose model is not loaded. `models` asks the route's gateway (`ANTHROPIC_BASE_URL` or `OPENAI_BASE_URL`) for `/v1/models` and wants the route's model listed, `readiness` asks `/health/readiness`, and `completion` has the route's handler ask the model one short line (`AgentHandler::check_model`, an appended slot; the `claude` handler runs one `--max-turns 1` turn, a handler that cannot counts as the model being missing). A route whose check fails, times out (`[accounts] model_probe_timeout`) or cannot run has no room and says why, so the next route or Agent takes the work, and it counts again once the check passes. The route's secret is leased for the check alone and sent only as the gateway's bearer token; no reason or log line carries it or the other end's words. New: `[roster.model_check] every` (60 seconds, how long an answer stands; 0 asks at every weighing and there is no least value; a longer one is reported as a weakening); a route with no `model_check` is taken as available, as before.
- The relay for secret prompts. A Run's prompts have one claimant at a time, kept with everything else of them in the Registry (`secret-prompt/RUN/...`), so any gateway serves any request. `GET /v1/user/runs/RUN/secret-prompts` shows who holds them and, to the claimant only, the waiting prompts; `POST .../claim` takes a device chain (its person must be the signed-in caller, who needs `secret.provide` or `secret.reveal` on the Run's Operation; over another's claim it needs `secret.provide` and is audited `secret.takeover`), `POST .../release` ends it (the claimant, or `access.manage`), and `POST .../REQUEST/answer` takes the claimant device's signature over `ai6-prompt-answer-v1` (Run, request and the SHA-256 of the answer, each length-prefixed), checking the person's actions again for the prompt's kind. `GET /v1/user/secret-prompts` lists Runs an Agent waits on. `ai6ctl run secret-prompts list|claim|release`. The Station's `PromptRelay` posts a prompt and returns the signed answer. New settings: the `station` record's `[secret_prompts]` (`poll` 1, `presence` 60, `longest_wait` 180, `message_bytes` 80 KiB, `pending_per_run` 8) and `message_bytes` in `unex`'s `[secret_prompts]`; a longer `presence` or `longest_wait`, or a larger `message_bytes` or `pending_per_run`, is reported as a weakening.
- Locked keys: `[operation.X] locked = ["clearance", "max_concurrent", "budget.mission_cost_usd", ...]` makes X's value for each listed key a ceiling for every Operation under it. A child may set it tighter, never looser; a looser value (inherited or set, and `inherit = false` is no escape) refuses the whole roster, as a cycle does, naming the key and both Operations. The lockable keys are `clearance`, `max_concurrent`, `private`, `budget.run_tokens`, `budget.mission_tokens`, `budget.mission_cost_usd` and `budget.operation_cost_usd_per_day`; any other key is refused. Nothing is locked unless listed.
- Subtree caps: `[operation.X.subtree] max_concurrent` bounds the Missions running at once in X and every Operation under it, and `cost_usd_per_day` the whole subtree's spend in one UTC day. Both are off unless set and are not inherited. The running count is read from the Registry's leases inside the claim itself (`BriefStore::claim_with_lease_within`, `SubtreeGuard`), so Stations sharing a Registry cannot both take the last place; a brief a cap leaves queued waits with a reason naming the capping Operation and its count. A spent subtree places no new Mission that day and stops a Run that reports usage.
- Outer Office's web page dials an agent added by hand: it proves its key to the agent itself over the pinned `@boriken/coqui-peer-noise` module the build stages beside the app, speaks ACP over an `acp/1` stream of the link, pins the agent's key by PIN pairing and connects only to the pinned key. The page's key is one per signed-in person in the browser, shown on the hand-added card with a **Forget this browser's agent key** action (entries stay; each agent must pair again), and the card says which `--origin` the agent's `pair-accept` must list.
- Pool accounts of a kind an account provider defines. An account names `provider`, `kind` and that kind's `settings`: a Station reports each account provider's kinds with their settings schema, standards, endpoints, notices and sign-in methods (`ProviderEntry::account_kinds`, read from `offers()`), Universal Exports checks a pool record against them (`account-kind:` and `settings-of:kind` formats: an unknown setting is refused naming the provider and the key, and a handler that takes none of the standards a kind provides is refused naming both lists), and Outer Office draws the form. A setting its schema marks `x-sensitive` is a credential and holds `{ secret = "<name>" }`; the harness is given only the credential its slot takes, with the account's settings, and a kind's plan usage is read by its provider with every credential the account holds. `provider` may be left out for the kinds AI6 maps to one provider (`anthropic-api-key`, `openai-api-key`, `anthropic-auth-token`, `litellm`, `openwebui`). An account's `base_url` is its setting, and plain `http` beyond this machine is reported (`pool.<id>.account.<name>.base_url`); a kind's `notices` are logged when a Run starts and shown on the pool board.
- `allow_inline_credentials` on a pool, off by default: a credential written in an account's record (or an inline `{ provider, key }` reference) is refused without it (a reference of any other form is never read for an account), and with it each account holding one is reported (`pool.<id>.account.<name>.inline_credential`, with the pool's own setting) and shown as `<redacted>` wherever the record is shown. Such a value is stored unsealed in the configuration store, backups included.
- The trust chain for secret prompts, on the sealing certificates a Station already holds. A Station makes a P-256 prompt key, `sealing.prompt` (readable by its user alone, tightened at start like its other keys), which `ai6 secret-trust station-keys` prints as `prompt-key` and `certify-station --prompt-key p256:KEY` certifies: the certificate gains an optional `prompt` and the purpose `secret-prompts`, signed over only when present, so every certificate issued before verifies byte for byte as it did. Upgrade every Station before using `--prompt-key`: an earlier Station refuses a certificate that names one. The root may certify the gateway's key for the new purpose `secret-frontends` (`ai6 secret-trust certify --purpose secret-frontends`); `POST /v1/user/secret-prompts/device` (after `GET` for a single-use nonce) then certifies the P-256 key of a device that proves it holds it, for a person who holds `secret.provide` or `secret.reveal` on some Operation, audited `secret.device`. `[unex.secret_prompts]` (new) holds `device_certificate_lifetime` (28800 s; longer is reported as looser, 0 is refused) and `nonce_wait` (60 s). `secret.provide` and `secret.reveal` are new actions on an Operation, seeded on `controller` alone and withheld from an Operation's own roles by the default cap (`NOT_DELEGABLE` grows to seven). New in `ai6::directorates::q::sealing`: `PromptKey`, `PromptPublicKey`, `DeviceChain`, `verify_prompt_station`, `verify_device` and `Certificate::issue_prompt_station`; `StationIdentity` can hold the prompt key; `VaultError::Signing`. `crates/ai6/tests/fixtures/secret_prompt_chain.json` holds the chain's vectors for other implementations.
- The link of a Station to Universal Exports. `[publisher] gateway_link` (`auto` by default, `on`, `off`) lets a Station hold one link to the gateway, proved by a Noise key it enrols over HTTP (`POST /v1/station/link`, as `/v1/station/*` is proved) and the gateway checks against that enrolment, refusing any other key. Runs' registrations, lifecycle events and terminal output go on a `diptel/1` stream, numbered as the HTTP routes number them; controls and terminal input go to the Station as A2A tasks on `a2a/1` in place of the long polls. A Station that cannot hold the link, or loses it, publishes over HTTP and loses nothing; `on` says when it cannot. New: `ai6::wire::link`, `[publisher] link_proof_wait`, `link_heartbeat`, `link_heartbeat_misses`, `[unex.gateway] station_links`, `station_unproven_links`, `station_proof_wait` and `station_recheck`, and `link` in `/internal/publisher`. The Station's `[publisher]` Cargo feature now needs `cabuya`, `coqui-transport-web` and `coqui-a2a`.
- The Station link may be enrolled at one gateway and dialled at another, which several Universal Exports processes serving one site need. The key a Station enrols (`POST /v1/station/link`) is kept in the Registry (`ai6::StationLinkStore`, one `station-links` factor document per Station: the key, the serial of the certificate that proved the enrolment or none for the shared token, a revision, the epoch of the newest link and the time; no new table). A key that changes is audited (`station.link.enrol`, the actor `station:ID serial N` or `shared-token`) before it is written; the same key again writes and audits nothing; the shared token cannot replace what a certificate enrolled (`403`). Each gateway keeps one in-process copy of the enrolments, refreshed every `[unex.gateway] station_recheck` (on SQL by the rows newer than the last read), and every link reads that copy. A link ends within `station_recheck`, on every gateway, when its key is enrolled again, when a newer link of the Station is proved anywhere, when the certificate that enrolled it is revoked, when the shared token that enrolled it is no longer accepted, or when an operator removes the enrolment, and every link ends when the copy is older than the new `[unex.gateway] station_link_staleness`. Still per process: Run registrations, viewer connections and the agent-input queue.
- `ai6ctl stations unlink ID` (`DELETE /v1/user/stations/ID/link`, `config.manage` on the Station, audited as `station.link.remove`) removes a Station's enrolled link key; the Station enrols again by its next request. New settings: `[unex.gateway] station_link_staleness` (3 seconds, at least `station_recheck`; longer is reported as a weakening, 0 is refused), `station_link_heartbeat` (15 seconds) and `station_link_heartbeat_misses` (3), which end a Station link that went quiet.
- A gateway records its link key in the Registry at start and reports a `gateway-link-key` degradation when another host's gateway on the same Registry recorded a different one: replicas behind one origin keep the same `browser_link_identity`, Moneypenny pages `.key` and `agent_link_identity`, each an owner-only copy.
- A Station with `[publisher] gateway_link = "on"` that cannot hold the link reports it in its check-in as a `degraded` entry of kind `gateway-link`, besides standard error and `/internal/publisher`: once a dial has failed, or the link has been down longer than `link_proof_wait` plus `link_heartbeat` times `link_heartbeat_misses`, never at start or while it dials again after one link ended. `auto` still shows it in `/internal/publisher` only.
- `universal-exports` takes every access but its owner's off its own key files at start, as `ai6 serve` does for the Station's: the own-agent link key (`[unex] agent_link_identity`), Liaison's identity (`[unex.liaison] identity`), the browser and Station link key (`[unex] browser_link_identity`) and Moneypenny's pages `.key`. It says `made these private files readable by their owner alone: ...` when it changed any, and reports one it cannot restrict as a warning and a `key-file` degradation while it keeps running. The TLS key (`[unex.tls]`), the secret requester's signing key and what the file secret providers read are left as the operator set them, deliberately. New: `ai6::private_file::{keep_private, Kept}` (`station::private_files::Kept` is the same type) and `universal_exports::KeyFiles`.
- Making a file private no longer follows a link or trusts the path: on Unix the file is opened with `O_NOFOLLOW` and `O_NONBLOCK`, must be a regular file this user owns (another user's file is reported as a weakening and left as it is), and loses its group and other bits on the open file; on Windows the access list is set on a handle opened as the link itself, and a link, a junction or a directory is refused.
- Input typed into a Run reaches only the Station that registered the Run. One queue served every Station, so a Station could take input typed into another's Run, over the link and over `GET /v1/station/inputs/next`. A Station now names itself in the poll (a certified one is its certificate's; one that holds the shared token sends `station=`), and a caller that names none is handed only input of Runs no Station is known to hold.

### Changed


- `AccountKind` keeps the harness's four own kinds (`claude-oauth-token`, `codex-access-token`, `config-dir`, `harness-login`) and gains `Provided`, described by `Account::provided()` (`ProvidedAccount`: provider, kind, settings, the secret of each credential) and built by `Account::from_provider`; `AnthropicApiKey`, `AnthropicAuthToken` and `OpenAiApiKey` are no variants, and `Account::kind_id` spells the kind of either. `AccountLogin::login` is given the account's grant, so a login saved to a home follows the standard the account provides. A pool whose handler is not `claude` or `codex` refuses an account of a kind a provider defines; the Station's key-kind fixtures use the harness's own kinds for mock handlers.
- The address an account sends its credential to is the account's `base_url` setting: `ANTHROPIC_BASE_URL` and `OPENAI_BASE_URL` of a Run's environment are no longer read as an account's endpoint, and a kind whose endpoint has no default and that names none is neither read nor handed over (`no endpoint`). Claude Code is given it as `ANTHROPIC_BASE_URL` and Codex reads it as `openai_base_url` from its Mission home's `config.toml`; an endpoint of the Agent's environment never redirects an account's key, and such an account takes no `env`.
- A Codex Agent's route that holds an OpenAI API key (`OPENAI_API_KEY` or `CODEX_API_KEY`) gets a `CODEX_HOME` of its own holding only that key, with the route's `OPENAI_BASE_URL` as its `openai_base_url`, and is refused when the home cannot be made. Codex reads no key from its environment, so such a route ran on the Station user's own `~/.codex` login and sent its requests to OpenAI.
- Names follow the Rust standards: no `_with` family and no `with_` setter remains. A setter is named for its setting (`ServeConfig::plugin_paths`, `Theater::runner`, `Gateway::roster`), and `with_` is kept only for a constructor that takes one extra resource (`Watchdog::with_config`, `Gateway::with_registry`, `Bitwarden::with_runner`, `SystemSecrets::with_store`, `ContainerTheaters::with_engine`, `SecretLeaseRequest::with_ttl`). A type whose getter has the setting's name takes its settings on a builder, finished by `build()`: `AssistantSettings`, `AssistantNarrowing`, `WatchdogConfig`, `LoadoutCatalog`, `OverlayRecord`, `Vault`, `Trust`, `Signer`, `NewRun`, `SqlOptions`, `StationSettings`, `FileRegistry`, `CablePrincipal`, `CableEndpoint`, `CableRelay`, `PluginPolicy`, `SafeHouseHygiene`, `StationConfig` and `MissionControl` each have `builder(..)` (or `try_builder(..)` where `new` is fallible) and a `<Type>Builder`.
- The `_with` pairs became one entry point each: `Plugins::scan_with` is `PluginPolicy::scan`; `Plugins::handler_with`, `source_with`, `tracker_with` and `theater_provider_with` are `handler_from_settings`, `source_from_settings`, `tracker_from_settings` and `theater_provider_from_settings`; the four `open_with` are `SqlOptions::{open_registry, open_config, open_sql_registry, open_sql_config}`; `web_fetch_gate_with` is `WebFetchGate::new(allow, deny).resolver(r).decide(input)`; `ProjectManifest::digest_with` is `digest_as`, `UnexRecord::running_with` is `to_running` and `programs::starts_with` is `lies_under`.
- Other renames: `Gateway::with_access(config, registry, access)` is `Gateway::with_registry(config, registry).access_providers(access)`, `Gateway::with_liaison` and `with_assistant` are `liaison_config` and `assistant_config`, `LibraryPin::publisher(file, key)` is `signed_by` (`publisher` is its setter), `SecretValue::with_exposed` and `SecretLease::with_secret` are `expose`, `Cable::with_recipient_state` and `with_recipient_taken` are `updated_recipient_state` and `updated_recipient_taken`, and `RunOverlays::with_routing` is `routed_context`.

### Fixed

- An unassessed-Reports read that could not be read keeps a short cause (bounded by `[unex.text] attention_cause_bytes`, logged whole): the attention source's headline and `GET /v1/user/reports/unassessed` (`coverage.cause`) say why, not only that the read was unavailable. The empty, unreferenced `crates/universal-exports/src/attention.new` is removed.
- Certified Stations can publish lifecycle updates, terminal output and event frames, and issue attach grants only for their own registered Runs; a request for another Station's Run is `403`, naming the route and never the owner. Source reads and answers require the certified caller to hold the Headquarters lease. Gateway replicas use the same Registry registration, including for publishing on certificate-enrolled Station links.
- A Claude Code Run at `desk` reads and searches only under its working directory (`Read(/**)`, which covers `Glob` and `Grep`), as a Run held to reading already did; the bare tool rules let it read any file the Station user can. `field` and `00` keep the bare rules, since their shell reads anything anyway.
- A Claude Code Run held to reading until its plan passes loads no settings file (`--setting-sources=`): the Station user's own `~/.claude/settings.json` can no longer add `permissions.allow` or `additionalDirectories` beyond `Read(/**)`. Measured with Claude Code 2.1.345.
- A Codex answer-only thread (a Chief of Staff review) runs with a `CODEX_HOME` the Station writes under its state directory, holding only the account's `auth.json` (kept per Mission and removed when the Mission ends or is purged; a login the thread renewed is written back to the configured home only if the copy changed and the configured login still is what was copied, else the one renewed last stays, and a newer login a crash left is recovered at the next start), so the instructions file in the Station user's Codex home no longer reaches its prompt. The login must be the file `auth.json` or an API key; one kept in the OS keyring is not carried over.
- A Claude Code Run at `desk` loads no settings file of the Station user (`--setting-sources=`, and `project` when the Operation allows project settings), as a Run held to reading already did, so the user's own `permissions.allow` or `additionalDirectories` cannot widen its reads; the user's `CLAUDE.md`, skills and hooks stay out too (measured with Claude Code 2.1.345). A bare `Read`, `Glob` or `Grep` in an Agent's `allowed_tools` lifts a desk Run's rooting, and the weakening list reports it.
- On a remote-hands Theater a `desk` Run, a review and a Run held to reading read and list files with `fs_read` and `fs_list` only under the Mission's working directory; a path outside it, or one that climbs out with `..`, is refused.
- An API key no longer reads its own person's Moneypenny conversations whatever its scope: the list, `/log`, `/context` and `/transcript` (also from memory) answer `403` naming `run.context@config:assistant` unless the key carries that scope and its person still holds it. A sign-in reads as before.
- Remote Mission briefs use the filed Mission prompt for the board and Moneypenny's text filter.
- A live change to `[unex.gateway] attach_tries` takes effect on the next attach attempt.
- Run registration and attach requests return HTTP 503 when the gateway relay key is missing or differs from the Registry's.
- Cancelling a writer attach while the Registry is processing its lease take releases the lease after the take completes.
- A Run viewer recovers missed frames even when its socket interrupts lag recovery to handle another event.
- An attachment whose WebSocket upgrade never completes releases its viewer slot, feeder and write lease.
- A temporary gap in gateway presence leaves live Run documents in the Registry. When a gateway sees its ingest announcement missing, its next ingest restores the Run's identity, schemas and lifecycle from its local copy.
- A `git` safe house opened on a detached `HEAD` is reported: `SafeHouseInfo::detached`, a `safe-house.detached` event on the Mission's timeline, `RunStart::workspace` on the Run's start record, and a `WORKSPACE` line under the start in `ai6ctl mission`. With no branch to compare against, the shared-history check could not run and nothing said so.
- A standing Mission that rolls over to a fresh safe house because its kept one cannot be re-attached says so: a `safe-house.rolled-over` event on the timeline and `RunStart::workspace` (`WorkspaceRollover`) on the start record, which `ai6ctl mission` and the gateway show. It names why (the directory is gone, or it is there and the provider refused it, with the provider's words), where the abandoned safe house was, how many changes it had reported and whether it is still on disk; nothing of it is removed. It had left only a log line.
- The `git` safe house refuses to publish work on a rewritten base. Besides sharing no history with its target branch, work is now refused when the base branch was force-pushed since the Mission began (the branch no longer holds the commit the work started from, which was on the remote) or the work's own history no longer descends from that commit, naming the commits; a base that was never pushed is not a rewrite. The Operation's `workspace.settings.allow_rewritten_base = true` (`SafeHouseSpec::allow_rewritten_base`, default `false`) publishes such work anyway, and the Station reports it as a weakening.
- One wedged Source poll no longer stalls every Source until the Station restarts. Each poll runs under `[sources] poll_deadline` (default 120 seconds, read live; `none` waits without end and is reported as a weakening): past it the poll is marked failed at `fetch` on the poll board and in the check-in, the desk goes on to the other Sources, the charge is told the poll froze, and what the abandoned fetch returns later is dropped, never written. A Source whose abandoned fetch still runs is not polled again until it returns.
- A Source's poll health in the check-in (`source_polls`) tells when a poll last began (`last_started`) and when one last succeeded (`last_ok`) beside `last_completed`, which is set when a poll returns even if it failed, so a Source that fails every time no longer looks as if it just succeeded. A failed poll's error text is cut at 1024 bytes, on a character boundary.
- A tracker's 429 with a `Retry-After` is honoured. The GitHub, GitLab and Jira providers answer a rate-limited poll with an empty `SourceBatch` that carries `retry_after_secs` (and keeps the cursor), the poll fails at `fetch` as before, and the Station does not poll that Source again until the wait is over, cut to `[sources] retry_after_max` (default 3600 seconds; 0 ignores the ask and is reported as a weakening). A wait no longer than the Source's interval changes nothing. The check-in's `source_polls` shows `deferred_until` while a deferral holds. A provider that returned the rate limit as an error before still does for any other answer; a `SourceBatch` built by hand needs `retry_after_secs: None`.
- A Run on an ssh Theater has its tools again. The ssh provider blocks on a runtime of its own, which panics on a thread of the Station's runtime (`Cannot start a runtime from within a runtime`), so a Run's environment described nothing: Claude's take-over answered that the Theater had no `exec`, and the tools endpoint listed none. Every call into a Theater's transport and environment now runs on a thread of its own, and the tools endpoint lists its tools under `spawn_blocking`.
- A Theater probed while its host was down no longer stays that way. A probe that failed, or found a source the transport declares unavailable (a VM that was off), is repeated after `[transports] reprobe_after`, doubling for each miss up to the new `reprobe_max` (600 seconds), and a whole answer replaces the earlier one; before, the first answer was kept until the Theater record changed.
- A field's unit declared on an arm of its union (`anyOf`) is read again by the settings reference, the multi-choice question an agent asks no longer panics when its form is built, and an optional choice is one plain choice in Moneypenny's MCP schema: Guatiao reads a union's arms with `any_of` and answers `None` to `extra("anyOf")`.
- Secret prompts' relay, after review: a prompt is shown and answered only when it comes from the Station that holds the Run (its name and a certificate for it); an answer carries the claim's generation (in its record and in the signed message, which now has the generation in it) and the Station delivers it only while the claim is the same one, on the same device, before and after taking it; a gateway or Station that cannot check a certificate (no root, unreadable revocations) answers `503` and ends no claim, and `sealed_revisions` skips and logs a record it cannot parse instead of failing the scan; a newer certificate of a device seen on another Run no longer ends a Station's claim; a claimant's reads are written at most every `[unex.secret_prompts] seen_every` (default 15 s, a pace); every end of a claim is audited (`secret.lapse`, `secret.rights_lost`, `secret.release`) and the person who held it is told why at their next read; pending prompts count only live ones of the claim, and two posts racing for the last place leave one; an answer whose signature does not hold is replaced by the real one; a person with no rights is told the same of a Run that exists or not.
- A Station certificate signed by a pinned root that also carried an issuer certificate raised the serial floor of whatever subject that issuer named, though nobody had verified it: such a certificate is refused, and a host remembers only an issuer its check verified.
- Secret prompts' device trust: a device certificate may not outlive the gateway certificate it names, nor exceed `device_lifetime_max` (new in `sealing.trust`, `ai6 secret-trust pin --device-lifetime-max`; default 28800 s plus the clock skew, a larger value is reported as a weakening, 0 is refused); a device key is revoked for every serial with `ai6 secret-trust revoke --subject device:sha256:HEX --serial 0`, and the gateway certifies a revoked key no more; the device's proof now binds the gateway key and the device key; the floor remembers a certificate's prompt key; `ai6 secret-trust certify` refuses `secret-frontends` for `m` and beside M's purposes; the device routes answer no API key of any kind; a wait too long to add to the clock is refused in `[unex.secret_prompts]` and `[unex.gateway] browser_proof_wait`.
- Device-enrolment nonces (`GET`/`POST /v1/user/secret-prompts/device`) are kept in the Registry as sealed records, so a nonce one gateway gave is taken by another sharing it (HA gateways), several may be outstanding for a person (`[unex.secret_prompts] nonces_per_person`, new, default 8, more is looser, 0 is refused), each is used exactly once across all gateways, and the ones that ended are removed. `POST` now names its nonce (`DeviceRequest::nonce`).
- Device-enrolment nonces: a person is counted by their own nonces only (an ID with a `/` no longer counts against the person before it), the Registry lists them by prefix (new `SealedStore::sealed_names_with_prefix`) instead of reading every sealed value, and a nonce record that cannot be read is removed rather than turning every `GET` into a 503. `ai6 secret-trust revoke --subject device:sha256:HEX` refuses an uppercase identity, and `certify-station` refuses to drop a prompt key the Registry's current certificate names unless `--drop-prompt-key` is passed.

### Removed

- Outer Office: the web pop-out that started the app a second time at `?oo_window=chat` over a `BroadcastChannel`
  (`chat_popout*.dart`) and the second app entry it needed.

- `AccountKindForm` and the closed list of account kinds in the pool form: `kind` is a choice among the harness's own kinds and the kinds the reported account providers offer.
- The readers that took one format only: `Roster::load`, `Theaters::load`, `Covers::load` and `Covers::parse_toml`, `ai6::load_policy`, `ai6::load_access` and `AccessPolicy::from_toml` (a configuration provider reads those records in any format, and tests read a directory through `FileProvider`), and `access_from_toml` (now `access_from_text`, which takes the format). `PinSet::from_toml` is `PinSet::read`, which takes the file's path and reads the format its extension names.
- The comment-keeping edit of a TOML family file when a record is removed on the host (`FileProvider::remove_on_host`): the file is written again in its own format, as every other format already was, so its comments are not kept. The text scanner it rested on was the one place AI6 parsed TOML by hand.
- The schema steps and the code that ran them (`steps.rs`, `ai6_schema_steps` for new databases). The schema files make every column and table; a table that lacks a column its schema file gives it, such as one from before the Session-to-Run rename, is refused naming the table and column, and nothing is moved or altered. A database that has an `ai6_schema_steps` table keeps it, unread.
- `LoadoutCatalog`'s `FromStr`, `CableConfig::parse_toml` and the TOML-only form of `provider_settings::settings_from_text`: `LoadoutCatalog::{parse,from_text}`, `CableConfig::from_text` and `settings_from_text` take the `Format` the text is written in, and `LoadoutCatalog::load` reads the format the file's extension names.
- `ai6 config migrate`, the read-time migration of an Operation's `workspace.base`, `branch`, `isolate`, `checkpoint_remote` and `checkpoint_secs` into `workspace.settings`, and `ConfigSnapshot::migrated` are removed: nothing stored is read in an earlier shape before version 1. A pool that spells Codex's key kind `openai-api-key` is refused as an unknown kind, not as a step to run.

- The read-time rename of a stored Run record's `session_id`, `attempt` and `provider_session_id` keys (`migrate_renamed_fields`): a Run record in the old shape is refused like any other unknown key.

### Added

- `ai6ctl agent dial URL --peer ID` and `ai6ctl agent pair URL`: a person's own agent reached over a proven peer link, as ACP lines on standard input and output, and the PIN pairing that pins its key, on `coqui-acp-bridge`'s relay and pairing. The agent must prove the pinned key (or one of `--trust-store`) before any line reaches standard output; the PIN is read from standard input or a file and is neither written nor printed. It is what the desktop Outer Office starts as a child.
- Outer Office offers the agents a browser provider offers and the hand-added agents whose key is pinned beside Pool and the relays when a conversation starts, and runs the conversation on one: the page opens it (`initialize`, `session/new` with AI6's MCP as an `http` entry under a token for that conversation when the agent takes one), puts her context and the page at the head of the first prompt, draws its answers, shows its tool requests as the relay's permission cards (decided by the mode, with the time left), and sets its model and thought level. The strip, the mode chooser and the lost-link bar are the relay's, and say the connection ends with the tab; the conversation token is withdrawn when the conversation ends or the page closes. The desktop app dials hand-added agents through a child `ai6ctl agent dial` (found in `AI6CTL`, beside the app, or on `PATH`) with its identity and paired keys in `outer-office/agent-links` under the local application data; the web page still cannot dial.
- `ai6 --pins PATH` and the default `plugins` file of the configuration directory take any format (`cfg`, `toml`, `json`, `yaml`, `yml`) by the extension, `ai6 plugins pin -o toml|json|yaml` prints the entries in the format asked, and a Station that starts a runner on its own host hands it `plugins.json`.
- `ai6ctl access rules export` writes the rule list in the format `-o` names, else the one the file's extension names, and `access rules import` reads any of `cfg`, `toml`, `json`, `yaml` and `yml`; `ai6ctl` no longer depends on the `toml` crate.
- Live reports: `publish_page` with `kind: "live"` takes `surface`, an A2UI v1.0 surface of the `show` catalog whose `@path` bindings (and template paths and `formatString` expressions) read the page's declared `feeds` at `/feeds/NAME`. Outer Office opens one natively with the shared A2UI renderer and writes each feed's answer into the surface's data model every `[assistant.pages] live_refresh` seconds (new, 30), with no script and no model turn. Each feed is read by the same code as a dashboard's, as the viewer, so a viewer who may not read what a feed reads gets that read's refusal and none of its data. New routes: `GET /v1/user/pages/{id}/surface`, `GET /v1/user/pages/{id}/feeds/{name}` and `POST /v1/user/pages/{id}/feeds/allow`. A browser is told a live report opens in Outer Office and is served none of it, and it has no public link. `ai6::wire::assistant_events::PageKind` gains `Live`.
- A Report's text, a charge's turn and a Mission's final report may carry an A2UI v1.0 view as a fenced `a2ui` block in AI6's catalog (`dev.coqui.ai6/views/1.0`), which Outer Office draws where the block is written, beside the words around it, in the Report page, the attached chat of a charge's Run and the Mission's outcome and verification panel. The text stays the record and no field is added, so a record without a block is stored and served as before. `POST /v1/reports` refuses a block `show` would refuse with `400` and the reason; the app checks again before drawing, and a block that is not JSON, is outside the catalog or calls a function is dropped with a notice and the words stay (`docs/reports.md`, `docs/charges.md`).
- Outer Office finds the agents a browser provider offers through `document.acp` (**Ask for my agents** on a click; no product is named), speaks ACP to one itself (`initialize`, `session/new` with AI6's MCP as one `http` entry only when the agent says `mcpCapabilities.http`, otherwise offered with that reason), and lets a person add an agent by hand over a peer link whose key must be pinned or paired before it connects. `[oo.agents] origins` (default none) lists the origins the web page may dial, `unverified` (default off) allows an agent that cannot prove who it is, and both are reported as loosened. The page says a provider's connection ends with the tab and names WebMCP when the browser has it. Finding agents on a network (DNS-SD) is not in this build.
- `POST /v1/user/assistant/mcp-tokens` gives an agent the person's page speaks to a token for one of the person's conversations (`{id, token, expires_at, url}`; another's conversation is `404`), never the sign-in bearer; it lasts `[assistant.own_agent] page_token_ttl` (300 s), a conversation holds `page_tokens` (4), `DELETE /v1/user/assistant/mcp-tokens/{id}` withdraws one, and both are audited. Under it the agent is an own agent: tools limited to the person's rights, changes only proposals.
- Outer Office: a new Moneypenny conversation can be started on Pool or on a connected own agent, whose conversation shows a permission-mode chooser (Manual, Plan, Auto, Full access), the agent's model and effort pickers, a non-dismissible warning strip above the composer, Allow once and Refuse cards with the time left, a "Proposed by your agent, outside AI6" line on its proposals, and, when the link is lost, a disabled composer with Reconnect instructions, Download and New conversation from this one.
- The gateway says what Outer Office used to infer for a conversation on a person's own agent: a permission request's card carries `expires_at` (Unix seconds, the deadline the gateway enforces, `[assistant.own_agent] permission_timeout` after the request), and `ready` carries `link` (`connected` or `lost`, `ai6::wire::assistant_events::LinkStatus`), which a `link` frame updates when the link drops or returns. Outer Office counts the card down from `expires_at` (a card with none shows no time left) and disables the composer from `link`, not from the last entry. A Pool conversation's frames carry neither.
- Moneypenny's Claude Code harness starts with `CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC=1` (unless the Agent's environment names it), so on a loopback-only network it dials nothing but the model and her MCP endpoint; `docs/assistant.md` lists what still leaves each harness, measured on Linux with Claude Code 2.1.335 and Codex 0.173.0.

- A pin record (`[[library]]` of `plugins.toml`) takes `reach`, the provider kinds a script library's code may see and call through its host. It is empty by default, so a JavaScript library reaches no other provider (a secret provider least of all); only the owner's pin widens it, never the library's manifest. JavaScript libraries of different reach are served by one copy of the source file each. Python is not a boundary: guatiao's Python source runs one interpreter per process, so every Python library is served at the union of the Python libraries' reaches, and a Station that serves libraries of different reach reports each library the union widens and the kinds it adds as a weakening. Reach covers only what a library looks up through its host: objects AI6 passes it as arguments, and calls into a provider it can see that has a wider reach, are outside it. `ai6 plugins pin --import` and the gateway's approval of a library show a record's reach, so narrowing it is a change, and a pin that reaches any other provider is reported as a weakening.
- A Station lists `account_provider` libraries among its providers (`Plugins::account_providers`, `account_provider`) and, when it loads `api_key_accounts`, reads an Anthropic key's or bearer token's rate limits through it instead of in the process.
- A Claude Code or Codex Run that continues an earlier one starts from the Mission's Run ledger through its handler: the handler writes the harness's own transcript from it and resumes it, with a note of what did not carry, instead of the quoted replay. `AgentStart` carries the ledger (`StartLedger`); the `acp` handler replays it, Antigravity refuses it. With `[ledger] compact_first` (on) a Run seeded with only part of the history is asked to compact as its first turn before it takes its brief. An Operation's charge's standing Run is recorded in a ledger of its own (its secrets replaced) and a fresh one is given it; a Station's or M's charge keeps none. Only a Run beside its harness in a home that may take a transcript is seeded that way: a Codex Run in remote-hands mode, one in a `config-dir` account its Mission's earlier Runs did not use, and one on a remote Theater get the quoted replay, and a Codex Run in remote-hands mode is not resumed either. The ledger records a tool call by its title, not its input or output. `[ledger] bytes_per_token` (4) sizes the history for a compaction, which `[harness] compaction = "fresh"` turns off; one that fails leaves the Run told to compact itself.
- Moneypenny conversations can run over a person's confirmed own-agent link (`runner: {"kind": "own_agent", "link_id"}`), speaking ACP with her MCP tools, model and effort options, manual/plan/auto/full-access permission modes, cancellation, resume/load reconnect recovery, mandatory `moneypenny.own_agent.mcp` tool auditing, and `GET /v1/user/assistant/conversations/{id}/transcript` Markdown downloads.
  A link carries one conversation at a time; the agent's "allow once" option is the only one a click or a mode sends (its "allow always" only when nothing else allows, said so on the card), and plan mode allows `read`, `search` and `think` only; its tool token lasts `[assistant.own_agent] token_ttl` and is new for each connection; what it files or publishes through that token waits as a proposal; and `[assistant.own_agent]` gains `pending_permissions`, `log_rows_per_minute`, `token_ttl` and `card_input_bytes`.
- A conversation on an agent link lets go of it when its last socket closes and after `[assistant.own_agent] idle_release` (600 s) with no turn, and its next message opens the session again. A stricter mode falls back only to an agent mode at least as strict (the app shows the agent's own mode otherwise), the per-minute log cap counts only what the agent caused, the cap on waiting permission cards holds under a burst, the draft of a page whose proposal is cancelled, expires or is dropped is discarded, and a transcript reads no more of the Registry's log than the conversation keeps.
- Moneypenny's MCP endpoint offers `cable_discover`, `cable_read` and `propose_cable` on a conversation running over a person's own agent, which no Station serves Cables to; a pool conversation does not list them. They use the Registry's relay as `moneypenny for <person>`, ask the person's `cable.send` or `cable.read` grants at every call, and a send is a proposal sent only when the person confirms and still holds `cable.send`.

- A Station replaces its `identity.pem` before it ends without becoming a new Station: within `[peers] rotate_margin` (30 days) of the end it makes a successor, announces it to the Stations that accepted it over `ai6-station/1` (either side of a connection may announce), has each promote it by a handshake that proves its key, and switches once they all have it; a peer's old certificate is refused after `[peers] retire_after` (7 days; longer is a weakening). `[peers] rotate_check` and `require_approval` complete the settings, and the trust store's rotation events and the Station's own are audited as `station.peer.successor.announced`, `station.peer.successor.promoted`, `station.identity.successor.made` and `station.identity.switched`. `ai6 peer join` and `ai6 peer ping` remember where a peer answers (`peers/addresses.json`) so the Station can dial it; `ai6::station::pairing::visit` and `PeerService::rotate_once` are the new calls. `PeerService::store` returns the store by value. A switch keeps secret sealing working: before it, the old identity signs a link to the new one (`identity.succession.json`) and the sealing key is re-published signed by the new identity with those links (`StationSealingKey::succession`), and a pin on an earlier fingerprint accepts a key signed by an identity reached through unbroken links and refuses any other. `[peers] switch_without_peers` (off, a weakening) lets a switch go ahead while a peer with no known address has not been handed the successor.

### Changed


- An API key is its vendor's account: `anthropic-api-key` is kept by `coqui-acp-anthropic`'s `anthropic_accounts` and `openai-api-key` by `coqui-acp-openai`'s `openai_accounts`, both linked into the Station, and Claude Code and Codex take them as accounts of `anthropic-api` and `openai-api`. The Station reads an `anthropic-api-key` account's rate limits through its vendor's provider, which also lists the key's models from `GET /v1/models` with no Claude Code process. `ai6-account-api-key` (`api_key_accounts`) keeps only `anthropic-auth-token`, a gateway's bearer token; its `codex` settings and `command_timeout_ms` are gone, and an instance that sets them is refused. coqui-acp is at 07f9e09.
- The OpenAI API key kind is `openai-api-key` again, the id its provider gives it (`AccountKind::OpenAiApiKey`, no longer `CodexApiKey`). A pool that spells it `codex-api-key` is refused, and the message names `openai-api-key`; no alias is read.
- Outer Office reads `ai6.cfg` through one reader, `lib/settings/config_format.dart`, held to what the Rust reader makes of a list of documents (`test/fixtures/config_format_vectors.json`, written by a test of `ai6::bootstrap::format` that fails when the file is stale). It now refuses what the Rust one does, an empty JSON document, a repeated key in JSON and a number that is not finite, and reads a YAML plain scalar as that one does: `yes`, `n` and `off` are booleans, `1_000` and `0b11` are integers, and `<<` merges a table.
- Outer Office shows a record as `cfg` (TOML unless its first line names another format), TOML, JSON or YAML, in the **As configuration** view of a record and in the review of a change. Compartments, the roster settings and Moneypenny's settings are filed under their own tables there.
- The messages and docs that named `agents.toml`, `operations.toml`, `theaters.toml`, `plugins.toml` or `cables.toml` where any format works name the family's file instead (an Operation's own `.ai6/agents` file refused for roles, fragments or `[assistant]`; a review refused for an Operation's own `agents` file; the help of `ai6 theater` and `ai6 assistant`).
- The Station's Cable tools (`discover_agents`, `send_cable`, `reply_to_cable`, `propose_mission`, the Report tools and `kb_*`), the outbox payloads it writes and reads, the Registry's Cable quota file and Mission tombstones, an overlay manifest's `requires`, `routing`, `env_files`, harness hints and runtime pins, and the comparison of settings against their defaults read and write typed values; what they answer, write and send is unchanged (fixed-text tests record it). `OutboxEntry.payload` stays the request as its writer shaped it, because Universal Exports writes it too.
- `ai6ctl` sends and reads the Mission, Agent, green ink, held brief, issue, Sleeper, quarantine, charge, page and trial commands through the types in `ai6::wire`, which Universal Exports serves too. The Sleeper verbs `authorize`, `revoke`, `disable` and `enable` and `held-briefs release` send no body (they sent `{}`), `trials register` sends the suite's `seconds` ceiling as the gateway defaults it, `issues link --relation` is checked before anything is sent, and a trial file with a field the suite does not have is refused by the command. `ai6ctl reports source` prints the counted, confirmed and rated numbers it printed empty, `reports file` sends the filing as `ai6::wire::reports::FileReport`, and `POST /v1/reports` refuses a body with an unknown field or no scope with 422 as the other typed bodies do (it answered 400).
- The access policy's `[limits] ancestors` is read as a whole number that fits a `u32` or `"none"` when the policy is read: a value of any other kind (a word, a negative or fractional number, a list, a boolean, a number past `u32`) is refused then, not when the policy is compiled. A `null` still means the field is absent. `AncestorLimit` is the field's type.
- `RecordForm.schema` is a guatiao `SchemaDoc` and `RecordForm.form` a `SerdeValue`; the JSON the gateway serves and `record_forms.json` are unchanged.
- Moneypenny builds the page routes a write tool opens, and the links of its charges, sleepers and unassessed-report lists, from typed route fields; `ai6ctl`'s settle, withdraw, rework, say and quarantine-lift requests send `ai6::wire::notes` bodies, the types the gateway reads. The routes and the requests are unchanged.
- The Codex handler reads the app-server members it uses into a typed message, asks the app server for its models and threads and for a compaction with typed requests, and starts a thread from a typed policy; what it reads and sends is unchanged. A terminal's echo of a written line is recognised by its text, not by the JSON it parses to.
- The Claude Code handler reads the stream-json members it uses into a typed line, and writes its `--settings`, `--mcp-config` and `initialize` request from typed documents with the keys, values and order it always wrote. A settings document that already has a `--settings` and is not one it can carry whole (a key it writes in another shape) is refused instead of added to. A terminal's echo of a written line is recognised by its text, not by the JSON it parses to.
- The configuration provider's records are `StoredRecord`, guatiao's value with its keys in the order they were written, not `serde_json::Value`: `ConfigProvider::put`, `put_if`, `put_all` and `check_all` take them, `ConfigDefinitions::records` holds them, `parse_document`, `document_records`, `document_tables` and `record_weakenings` take and give them, and `AccessPolicy::from_record`/`to_record`, `OperationAccess::from_record`/`to_record` and `CompartmentSettings::from_record` replace the JSON forms. A provider's configuration (`ProviderConfig`) is guatiao's object (`ChosenSettings`), and the credential masking of a `unex` record walks it as that value. What is stored, the text a family's digest hashes and the gateway's wire are the same.
- Moneypenny's remaining proposal tools derive their input schemas from typed arguments and name malformed members. Open request bodies keep their fields for the gateway to validate.
- Moneypenny's `show` and `ui_catalog` tools derive their input schemas from typed arguments. A malformed `show` argument names the affected member.
- Moneypenny's `navigate` tool derives its input schema from typed arguments and names malformed route or label arguments.

- The `[providers.<id>]` tables of the `station` record and of a runner's settings, an Agent's and a route's `handler_settings`, an Operation's `workspace.settings` and the Theater a Theater provider made (`MadeTheater.settings`) are guatiao's value (`ChosenSettings`), not a JSON map, with the same files and API bodies as before. A `[providers.<id>]` that is not a table is refused when the `station` record is read, not at its validation, and a number a value cannot hold in one is refused there too, not at start. `Plugins::with_provider_configs` takes `ChosenSettings`, `Plugins::handler_with` takes an Agent's `ChosenSettings`, and `plugins::provider_configs` and `provider_settings::{settings_value, settings_of}` are gone; `check_agent_settings` takes the keys.
- A provider's settings in a Theater's transport or template, a Source instance and the Theater, Source and secret provider forms are guatiao's value (`ChosenSettings`), not a JSON map, with the same files and API bodies as before. A Theater whose `ssh` transport settings do not read into the transport's own settings type is refused when its record is read, naming the member, instead of when a Run needs the Theater; a provider's settings that are not a table are refused with "a table of settings".
- Green ink forms and answers use `ApprovalForm` and `ApprovalAnswers` across the Station, Registry, Universal Exports and `ai6ctl`. Stored records and API responses keep their existing JSON. A stored approval with a form that is a number, string or array is now refused when read.
- Moneypenny's page tools derive their MCP schemas from typed arguments. Dashboard feeds validate their fixed arguments with the selected read tool.

- Moneypenny's Report tools use the same typed arguments for the MCP listing and dispatch, including Report revisions, search topics and compartments.

- Moneypenny's first group of read tools derives its MCP input schemas and checks calls against the same argument types. Invalid arguments name the member that failed.
- Moneypenny's remaining read tools and her `propose_*` tools for access, accounts, charges, class authorisations, held briefs, issues, Missions, the roster, Station settings and shared files derive their MCP input schemas from typed arguments and read calls with them. Invalid arguments name the member that failed; the listing is unchanged.

- The shared crates move to new revisions: Guatiao `8f0941ad`, `coqui-acp` `6f5ae541`, `agentic-host` `0ee4a448`, Bohío `f3a5ab31`, `coqui-access` `e22320f2` and `coqui-aos` `e922bbc4`. A Claude account's models are the account's own list from Anthropic, and Codex refuses to resume a thread with a host-given environment it does not report, which a Run's start reports as a refusal. The remote-hands MCP server lists and answers its tools through `coqui-acp-api`'s typed MCP structs.
- The shared crates move on: Guatiao `b672601a`, `coqui-acp` `4ff8e293`, `agentic-host` `6127d737`, Bohío `af1684c1`, `coqui-access` `eaf88e4f` and `coqui-aos` `7d0eff90`. AI6 leaves `resume_unconfirmed_environment` off, so Codex still refuses to resume a thread into a host-given environment it does not report.
- The shared crates move onto one `coqui-transport` and `cabuya` chain: `coqui-transport` `d56563aa`, `cabuya` `cda14761`, `coqui-transport-web` `efe8eb2d`, `coqui-acp` `678bc8fa`, `agentic-peer` and `coqui-acp-bridge` `cbbb4fa9`, `coqui-a2a` `fcbc9bf1`, `agentic-host` `c4353a41` and Bohío `b9046f47`. The link transports wake their reader and keep their heartbeat.
- MCP and JSON-RPC are typed on the wire AI6 writes and reads: Moneypenny's MCP endpoint, the Station's listing of a configured MCP server's tools, the green-ink gate's client and the runner's authentication use `coqui-acp-api`'s envelope and tool types, with the same messages as before. A Moneypenny tool that takes no arguments (`ui_catalog`, `pages`) now refuses one it was given, naming it, and any tool refuses arguments that are not an object; a request's parameters of the wrong type are refused naming the member; a response from the client is taken without an answer. A server's tool listing now has to be what MCP defines (a tool without `inputSchema` is an error naming it), and `mcp_tools_bytes` counts each tool as it is listed back.
- `StartLedger` (a Run's ledger seed on `AgentStart`) carries a `coqui-acp-history` `Document`, not the history's header and lines as text; `StartLedger::from_text` reads one from the history file format.
- Reports, memories and guides are typed end to end: the Report view, the knowledge view, a guide's front matter, a Report's Markdown document front matter, the gateway's documents and the report import replies are structs with the same JSON as before. A Report or guide document whose front matter holds a field of the wrong type, or a field a Report does not take, is now refused with a message instead of read as it stood.
- Station check-ins use typed fields across the Registry and gateway. Existing check-ins
  retain unknown peer fields, and an unreadable field leaves the other fields visible.

- Browser links have a budget of their own before they prove a paired key (`browser_unproven_links`, `browser_unproven_per_address`), one deadline for the whole proof (`browser_proof_wait`) and a limit per sign-in (`browser_links_per_sign_in`); proven links count against `browser_links` alone. The app uses the plain routes whenever the link cannot be opened. Pairing a key moved to `POST /v1/auth/link-keys`, needs the session cookie of a cookie sign-in, and is audited; a sign-in past `browser_keys_per_sign_in` drops its oldest key, audited, rather than refusing. The link's message size is the largest any protocol needs (`browser_message_bytes` is gone). A Station keeps at most `replay_events_per_run` and `replay_bytes_per_run` of one Run's events for replay. `docs/configuration.md` states the WebTransport risk.
- Browsers with X25519 share one Noise link to Universal Exports for Run terminals,
  Run attachments, and Moneypenny. The link normally runs over WebSocket, with
  WebTransport available by deployment opt-in. The browser's paired key ends with
  its sign-in, and browsers without X25519 continue to use the plain routes.
  Stations replay recent acknowledged output after a gateway restart, and the
  terminal resumes from its last displayed sequence.

- Moneypenny's `show` views use A2UI v1.0 (`messages` against catalog `dev.coqui.ai6/views/1.0`, `unevaluatedProperties: false`, `@`-prefixed wire keys, and no `createSurface.theme`), replacing the custom version 1 block schema with no shim. Universal Exports validates views with Draft 2020-12 JSON Schema (`jsonschema`) and an in-memory retriever that refuses external URIs, serves the full catalog through the read-only `ui_catalog` MCP tool, and enforces `ViewLimits`, SVG allow-listing, app-only routes, `propose_*` tool checks, and `guatiao_intake` schema checks for `Ai6Form`. Outer Office renders views natively through `a2ui_flutter`'s `A2uiSurface` and AI6's custom `CatalogImplementation` under `material_ui` (never `basic_catalog.dart`), with pure `rendererOnly` helper functions and `OoFormView` for `Ai6Form`.

- What a Station sends Universal Exports is declared once, in `ai6_diptel::station`, and the Station and the gateway use the same type: the plain-data keys of the check-in (`CheckIn`, with `PublishedSource`), a Run's registration answer (`RunRegistered`), lifecycle reports (`LifecycleReport`) and control reports (`ControlReport`); a Run's registration (`RunRegistration`, with the Mission's `LaunchManifest`) is `ai6::wire`'s. Each derives guatiao's value and schema, and the JSON is what older peers already read. The gateway's board, Mission and Station shapes moved to `ai6::wire` and carry their schema; `LaunchManifest.mode` is an `ExecutionMode` and its `station_id` is always present.
- Outer Office's models of the board, Mission and Station routes are generated from those schemas (`clients/outer-office/lib/wire/*.g.dart`) by `cargo run -p ai6 --features cli --example settings_reference`, and its `--check` fails when one differs; `--models` takes only them.
- Outer Office reads nested Mission and Station board data through the generated models, and `ai6ctl` reads the same Rust response types that Universal Exports serves. The Station and gateway also share the typed check-in fields for catalogs, queue entries, model reports (`ai6::wire::ModelFound`) and status reports, with the existing JSON keys and values.
- How a Mission's brief ended (`MissionOutcome`, a tagged enum by `state`), what a brief carries (`BriefData`: its Source, follow-up, Sleeper, review policy, exposure, deliverables, retakes and trial marker), and whom a claim is for (`LeaseMeta`) are typed in the Registry, the Station and the gateway, not maps of JSON values. The stored rows, the Mission product another Operation reads and the file and SQL formats keep their keys and values, byte for byte; keys of a brief dropped in by hand that AI6 does not read are kept in `BriefData::extras`. A stored outcome whose `state` is unknown, or whose keys have the wrong shape, and a stored brief whose data names a key with the wrong shape are now refused as invalid data, where they were read as having no outcome or no data. A brief's `session_ids` outcome key (before `run_ids`) is no longer read when backfilling Reports. `Reentry::Queued` and `Reentry::Unchanged` carry their brief boxed, `BriefStore::finish` and `refile_lost` take a `&MissionOutcome`, `claim_with_lease` and `hand_over` take a `LeaseMeta`, and `mission_status` and `mission_product` return `MissionStatus` and `MissionProduct`. The `Brief.data` key constants `BRIEF_REVIEW_KEY`, `BRIEF_DELIVERABLES_KEY`, `BRIEF_EXPOSURE_KEY`, `PANEL_DATA_KEY` and `REVIEW_DATA_KEY` are removed: the keys are the fields of `BriefData`.
- Outer Office draws Agent role, access role, rule and account dialogs from the gateway's record
  schemas.

- Station snapshots read Cable settings, library pins, access policies, loadouts, and TLS policies from the same record values across JSON, YAML, and TOML. Access and loadout byte limits count the compact JSON representation of the assembled records.

- An Operation's `sources` are typed records (`SourceInstance`): a document in TOML, YAML, JSON or `.cfg` gives the same Sources, a Source with a wrong Station key (`interval_secs = 0`, an unknown `reopen`) is refused with the Operation instead of when it is first polled, and Operations are layered over their ancestors as Guatiao values, not JSON. A YAML source may leave a setting null.
- A Source provider reports, through `Source::facts` (`SourceFacts`), its web page, intake labels, hosts and credential variables, so the Station names no tracker: `source_pages` and `is_ready_label` take what the providers say. A GitLab instance now counts its intake label (`ai6:ready`) as one an Agent never sets. The variables withheld from a Run and masked are those of the Source instances configured in the roster, as their providers report them, no longer a fixed list of GitHub, GitLab and Jira names.
- A Station publishes each served Operation's Source instances' web page, project and intake labels in its check-in (`source_facts`, `PublishedSource`), read from the Source providers it loads and never carrying a credential name or value. The gateway, which loads no Source provider, reads them back (`published_source_facts`, wired through `Gateway::with_source_facts` in `universal-exports`), so `green-ink/sources`, document links and intake labels name each instance again: from the newest check-in of a Station that serves the Operation, or, for an instance no check-in names, from its own `labels` setting. `SourceFactsFn` now takes the Operation ID, the instance name, the provider ID and the settings, and answers `None` when it knows nothing.
- A Station's check-in is one declaration (`StationInfo`) for the publisher and for placement. Theaters are read from one value reader whatever the file's format. A settings file's hook and MCP commands are read from YAML and from a skill's front matter with the same reader as JSON and TOML; the body of a skill is no longer scanned.

- Outer Office web users can edit their app settings under Account → Preferences and apply them by reloading. The settings follow their account, and quick theme and wallpaper choices on a shared browser are scoped to the signed-in person.
- Stations and Universal Exports log configured choices at information level and warn when a setting cannot be applied or a Theater probe finds an ambient credential. A plugin loaded despite a mismatched pin still produces a warning.
- A Mission's timeline now explains why automatic placement chose remote hands or why a detached Run started without Cables under the Theater's optional policy.
- Outer Office shows configured values beside their defaults, risk status as badges, and fallbacks as warnings in Station settings and Theaters. Moneypenny's conversation shows its effective exposure, and her roster view keeps the current differences visible across edits.

- Outer Office's Ctrl+K command palette finds available pages, settings and loaded records. Type `>` for actions such as starting a Mission, previewing placement or switching themes.

- Outer Office groups its rail into Work, Operations and people, Quartermaster, Machines and Administration. Configuration records live with their entities or under System settings. Existing Roster links open the corresponding destination.

- Moneypenny previews library approvals as the person and shows the proposed changes and any weakenings. One Confirm applies the approval if the reported library and the Station's plugin record still match the preview.

- Station pairing options (`invitation`, `device`, `pin`, `pin_ttl`, `device_ttl`, `pin_attempts`, `max_connections` and `handshake_timeout`) moved from bootstrap `[station.peers]` in `ai6.cfg` into the `station` record's `[peers]` table, edited live through Universal Exports with weakening confirmation (`station` in `TRUST_ROOT`) and reported at start, on change and at check-in (`peers_weakened`); `pin_ttl` and `device_ttl` take seconds or `"none"`/`null` instead of `0`. Only `[station.peers] listen` stays a bootstrap key. `handshake_timeout` takes effect on the next connection; changing pairing modes, lifetimes, `pin_attempts` or `max_connections` restarts the Station's peer listener loop itself without restarting `ai6 serve`.

### Fixed

- The own-agent link key and the page key of Universal Exports are written readable by their owner alone on Windows too, through `ai6::private_file`, which gains `open_link_key` (the `link-key` feature).
- The Station's `api-token` (and a field runner's `token`) is written, and rotated, with no access but its owner's on Windows too, and `ai6 serve` tightens an existing one at start with the other private files.
- `ai6 config public` keeps `[oo.agents] origins`, a list of origins, so a web page needs no hand-written copy of it; an entry that could carry a credential keeps the whole list out.
- The Station's private keys and tokens are readable by their owner alone on Windows as they already were on Unix. `identity.pem` (the certificate and private key), `identity.next.pem`, the Station-gateway link key (`gateway-link-identity`), the gateway's own link keys, the publisher signing key, the token files `ai6ctl keys create --output` and `ai6ctl login --output` write, and the harness login files (and the `.login.json` beside a login home) were made with the access list of their directory, which on a Windows host can name a group such as the one Codex's sandbox runs as. They are now made with an access list of their own that allows the current user only, and with mode `0600` given at creation on Unix; a rename keeps it, since the file renamed is made private first. At start a Station takes every access but its owner's off a private file in its state and identity directories that has more (an earlier release's file, a restored backup), says once which files, and reports a file it could not tighten as a weakening at check-in under `secrets_weakened`. New: `ai6::private_file` (`create_new`, `replace`, `open_or_create`, `restrict`, `is_owner_only`, `tighten`), `ai6::station::private_files` and `StationConfig::with_key_file_weakenings`. The own-agent link key of Moneypenny is not yet among them.
- Editing a pool record that sets what Moneypenny's runs on its accounts reach (`assistant_network`, `assistant_allowed_hosts`) answers the weakening it adds in `weakened`, and the `roster.update` audit row names it beside the person who made the edit.
- A key that proves itself on the own-agent link and presents no code now has `[assistant.own_agent] code_timeout` (5 s, counted from its proof) instead of the whole `hello_timeout`, and is counted as a refusal from its address like a refused code, so a client can no longer hold the places for keys without a link for free. IPv6 addresses are counted by their /48 for the per-address limits of the link, and the default of `unlinked` (connections not yet linked, in all) is 64 instead of 8, well above the 2 allowed from one address.
- A page token stops working when its person loses `assistant.own_agent`: each call made with one asks the action again and is refused with `401` without it, as a link's connection is closed.
- A pending agent link that waited past `[registry.limits.agent_links] pending_ttl` can no longer be confirmed: `POST /v1/user/assistant/agent-links/{id}/confirm` answers `409` for it, and both Registries leave it pending (the next bind removes it).
- A page token no longer lets an agent publish or delete a page by itself: `publish_page` waits as a draft for the person's Confirm and `unpublish_page` proposes the deletion, as for a link token (the gate was `link:` only and now covers `page:` through `serves_own_agent`).
- `[oo.agents] ai6ctl_from_path` (default false): the Outer Office desktop app finds `ai6ctl` only in the file `AI6CTL` names or beside the app, and looks on `PATH` only when this is on, which Outer Office lists among "Loosened by your deployment". The folder holding the app's agent keys is made private with `/bin/chmod`, and a failure to do so is reported instead of ignored.

- Outer Office on the web finds `document.acp` only by the `acp:ready` event the registry announces, as its comment says, and no longer takes whatever sits on the `document.acp` property, which a page's markup can shadow.

- Outer Office keeps a remembered ACP session by signed-in person and conversation, and the agents added by hand by signed-in person, and clears both when the person signs out: a second person on the same profile no longer resumes the first one's session or sees their agents. The tables older builds kept for everyone are never read, and are dropped at sign-out.

- Outer Office carries the gateway's permission rules to a conversation on a provider's or a hand-added agent: an agent that offers no "allow once" gets a card that says "Allow permanently" with the note that it is permanent in the agent, and Auto and Full access say so in the conversation when they take it; only the open session's requests are answered, and only while a prompt is in flight; the mode chosen goes to the agent with `session/set_mode`, never as a laxer one; and the strip says the modes rely on the agent asking.

- A Run that replaces another on the same Station (a route at its limit moved to another handler or account kind, a retry the Station started itself) starts from the Mission's Run ledger like one that replaces a Run another Station kept: it was given only the short note that it continues an earlier Run. The Station also writes the Mission's pending ledger lines before it reads the ledger, which the next Run could otherwise read without the earlier Run's prompt when the scheduler started it before the replaced Run's event pump had closed.
- A Station on Linux or macOS opens its PostgreSQL connection whatever its `headquarters_lease`: the TCP keepalive time and probe interval, a fraction of the lease, were cut to whole seconds and a lease under 60 s made one of them 0, which the operating system refuses (`Invalid argument (os error 22)`), so the Station never reached its Registry. Both are now whole seconds of one at least.
- The field runner reports invalid handler settings when a launch supplies a non-object
  configuration. A null or omitted configuration still selects the provider defaults.
- The ACP facade and field runner return invalid-parameters errors for malformed prompt
  bodies, such as a string in place of the list of content blocks.

- A gateway token (`anthropic-auth-token`) account's rate limits are read from the address its Runs send requests to (`ANTHROPIC_BASE_URL`, or the account's `base_url`), never from Anthropic's own; a token that names no address is not read and says `no endpoint`. A Codex key is read from its `openai_base_url` the same way.
- A script library may not declare `account_provider` (the kind is handed an account's credential): it is refused under every profile that checks, with the reason; only a native library serves it.
- A source that cannot be scoped to its libraries' reach fails the whole script serve instead of opening them with every provider in reach, and a copy of a source file made for another reach is written read-only into the verified directory, named by its digest and the reach, so two source files of one name no longer share it.
- The layout components of a Moneypenny view are bounded by `[assistant.views] layouts` (48), which Outer Office checks too, in place of a count of three times the blocks; the retriever serving the A2UI schemas reads their URIs from their `$id`s, and the `ui_catalog` description lists the components of the catalog it serves.
- A refusal of `show` repeats at most `[assistant.gateway] result_chars` characters of what Moneypenny sent (a schema error, an identifier, a text), and says so when it cuts.
- `show` no longer says "Shown" for views Outer Office refuses: a data-model update inside a list, one that makes the root something other than an object, an update path with a bad `~` escape, JSON nested deeper than 50, a schedule or graph `link` that is a function call, and an identifier with a C1 control character or past `identifier_bytes` (new `[assistant.views]` limit, 256, sent to the app, which used 256 and C0 controls only) are refused with the reason. The renderer's `regex` pattern analysis is not repeated in the gateway.
- Moneypenny's views are held as types after the JSON Schema check, not as JSON the checks look into: components, dynamic values (a literal, a `@path` or a `@call`), messages and data-model updates. The wire format is unchanged. A value read from the data model that is not what its field takes is refused, as the app refuses it.
- A Moneypenny view's form can no longer be one the person was not shown: a component no path from the root reaches is refused (as Outer Office refuses it), a component with two parents is refused, a definition that a later message replaces is dropped from the view that is kept, and submitting a form takes the one form of that view.
- A deep chain of components in a Moneypenny `show` view can no longer overflow the gateway's stack: the view's size, messages and components (`[assistant.views]` `view_bytes`, `messages`, `components`) are checked before anything walks it, the component graph is walked without recursion, and a chain more than `depth` (16) levels below the root is refused with its reason, in the gateway and in Outer Office (`ValidationConfig(maxDepth:)`).
- `ai6` declares the `time` feature (`formatting`) it formats the ledger's timestamps with, so it builds without `universal-exports` in the same build.
- On Windows, Stations restore access to existing verified plugin files when securing their directory and recreate an inaccessible lock so old copies can be cleared.

- On Unix, discarding a Git safe-house clone changes directory permissions through handles that reject symbolic links, keeping files outside the clone untouched.

- A page hand-off is tied to the browser that asked for it (a short-lived `ai6_pages_hand` cookie, on the API's own origin), so an address sent to another person no longer signs their browser in as the sender; and a request for a page's frame that another site makes with `<img>`, `<script>` or `fetch` no longer writes an "opened" audit record or mints a view token.



- A browser that sends no `Sec-Fetch-Dest` or `Sec-Fetch-Site` (Safari before 16.4, Firefox before 90) can open a page again: the plain page its request is given has a button, a same-origin form post checked by `Origin`, instead of a link that came back to the same page. A cross-site request still opens nothing.
- The prompt shown when a link is for another person than the one signed in to pages names each person's ID beside the name (`Alice (person:alice)`), since display names are not unique.


- The Confirm card for Moneypenny's replacement of a shared or public page links a preview of the draft (`/p/{id}/draft/`, with no network), which only the page's person can open, and whose files sit under a view token as a published page's do.
- A request for a private page's frame that names no `Sec-Fetch-Dest` no longer opens it, writes an "opened" audit record or mints a view token: it gets a plain page with a link. A frame (`iframe`) opens it only from the pages' own origin (`Sec-Fetch-Site: same-origin`), not from another site.
- A page hand-off minted with no browser (a request with no `Origin`) no longer signs a browser in as its maker over a person already signed in to pages: a browser holding another person's page cookie is asked "You are signed in to pages as X; this link is for Y. Continue as Y?" and the hand-off is used only by the button (a same-origin form post, no script). A browser with no page cookie takes it as before.

- Moneypenny's SVG check refuses a backslash in an attribute value, which CSS reads as an escape (`fill="\75 rl(https://…)"`) that the textual `url(` check did not see.

- Outer Office's Ctrl+K palette no longer takes the shortcut from a focused terminal or text field.

- A link Outer Office does not know shows a fixed banner, "Outer Office does not know this link", and no longer repeats the link's own words.

- What Moneypenny read from an exposed Run's writing now marks what she makes from it beyond her Reports: a page she publishes (`marks` on its card and a line in its bar) and a page she offers with `navigate` (`marks` on its card), and Outer Office's "Open Moneypenny's links at once" waits for a click on a card that carries marks.

- The views Moneypenny builds with `show` carry the conversation's exposure marks (`marks` on the entry), like her pages and links, and the view card says it was built after she read what an exposed Run wrote.

- Pages under `network = "own"` and `"none"` keep more in: their sandbox has no `allow-popups`, their CSP adds `form-action 'self'`, and `none` also fetches nothing (`connect-src 'none'`), where it was identical to `own`. The docs now say what a CSP cannot block (WebRTC, a page navigating its own frame).

- Moneypenny's `publish_page` with `replace` no longer changes a page that is shared or has a public link on her own: the replacement is held as a draft and proposed (`POST /v1/user/pages/{id}/replacement` when confirmed), and the shares and the public link keep showing the old version until the person confirms it.

- A page's file names can no longer leave the page's directory on a Windows gateway: the gateway and the Station refuse a name with `:` (such as `D:Users/Public/evil.html` or `C:../x`), a Windows device name (`CON`, `NUL`, `COM1` and the rest, with or without an extension) or a trailing dot or space, and a stored page's files are joined by path components that must stay under it.

- A shared dashboard's feed no longer reads as its viewer for a page its author could not have read: a publish or a replace is refused when the page's person may not run a feed's read with its input, and a viewer other than the page's person must allow the page's feeds once (an **Allow** on the page's frame, audited as `moneypenny.page.feeds_allowed`, asked again after a replace) before any feed answers. Pages' default `[assistant.pages] network` is now `own` (its own files and feeds, no outside request) instead of `open`; `open` is an operator's choice and is reported as a weakening.

- A dashboard feed must name where it reads (an `operation_id`) and its author must hold the tool's read action there, so a read that filters by its caller (`missions`, `audit`, `board`, `reports` with no scope) can no longer pass the publish check by answering an empty list to a person who holds nothing. The Allow prompt names each feed's tool and input, and a viewer can withdraw an allowance (**Stop reading my data**, audited as `moneypenny.page.feeds_withdrawn`).

- A dashboard feed's author is checked again at every feed read, not only at publish and replace: an author who has lost the feed's read action answers `403` to every viewer.

- An `access` dashboard feed is refused when its input carries `subject`, `action` or `resource`: the tool then reads the access of someone else on another resource, which the author check on `operation_id` did not cover.

- On Unix, sealing file writes and `ai6 secret-trust` outputs use unique temporary files and set ownership on open files. Sealing writes replace destination symlinks atomically or refuse them, and the marks lock refuses symlinks.
- Hardened remote Station pairing and Station certificate renewal: Universal Exports caps pending pairing relays per Station and per person (`[unex.pairing]`) and refuses unknown or stale Stations; `approve` binds the inspected `peer_id` across gateway, Station, `ai6ctl` (`--peer-id`) and Outer Office; Station pairing audits record non-secret outcomes and throttle per remote approver; `[peers]` bounds `invitation_uses` (default `1`) and `invitation_ttl` (default `86400`); `ai6ctl stations pair submit` reads the PIN from stdin/hidden prompt instead of argv; Outer Office clears invitations and shown PINs on Refresh and expiry; `GET /v1/station/credential` deduplicates repeated verification audits per Station and serial; `ai6 secret-trust rotate-station` supports renewing already expired certificates, refuses earlier `not_after` without `--force`, preserves the previous certificate in `sealing.cert.prev` / `cert.prev`, updates the Registry with compare-and-swap, writes `.intent` audits before mutations; and `ai6 secret-trust revoke --publish` refuses a Station's currently active serial without `--force`.

- `ai6 secret-trust` and Station sealing helpers now match the sealing directory's owner (`uid`/`gid`) when run as `root` on Unix (and refuse a different non-root user), so `sealing.marks`, `sealing.marks.lock` and other sealing files are not left root-owned; Station errors reading or writing files in its sealing directory now name the file and the `chown` fix instead of blaming the Registry.

### Added

- Outer Office adds the **Your agents** page (`own-agent`), opened from Moneypenny's menu (no rail entry), explaining in plain words what AI6 still enforces and cannot enforce for a person's own relay (`ai6 theater dial`). Holders of `assistant.own_agent` can generate a one-time pairing code with a live expiry countdown, copy the piped `printf '%s' ... | ai6 theater dial --url ... --peer ... --code - -- ...` command (without putting the secret on a command line), and confirm pending links after verifying the peer ID; anyone signed in can list and disconnect their own links behind confirmation, polled at `[refresh] slow` (hidden on a 403 for the list). The gateway's `Page::ALL` and `assistant_routes.json` include `own-agent`.
- `ai6-account-api-key`, an account provider (`api_key_accounts`, Guatiao kind `account_provider`) for the API-key kinds Claude Code's and Codex's account providers stop offering past coqui-acp `c13a92a`: `anthropic-api-key`, `anthropic-auth-token` and `codex-api-key`. It lists them with the same ids, settings schemas and standards, so accounts made earlier read the same; reads a key's rate limits and lists its models; refuses `renew`, `watch`, `login` and `signed_in` as unsupported; and takes the key sealed, never in an answer, error, log line or argument. The built-in providers refuse these kinds from coqui-acp `c13a92a`, which AI6 now pins, so it is the only one that serves them.

- An Operation can keep its settled Missions for a time (`[operation.ID.retention] settled_missions = "30d"`, unset by default: nothing is purged unless asked). The Headquarters Station purges the done and failed Missions older than that through the Registry delete (spend kept, tombstone written), at most `max_per_pass` (default 100, `"none"` lifts it) per Operation and pass, oldest first, with one `retention.purge` audit record per pass naming each Operation's count and a `retention.done` timeline event per Operation. `ai6ctl missions purge --operation OP [--dry-run]` and `POST .../missions/purge` list what a pass would remove; running it by hand needs `mission.delete` and `--yes`.

- The Registry deletes a settled Mission or Run with everything kept by it, except its spend and the handles and entries that named it (a tombstone keeps source intake, Sleepers and reviews from filing it again) (`PurgeStore::delete_mission` and `delete_run`): one transaction in SQL, the Registry lock for files. Only a done or failed Mission with no live Run goes, and a caller that names the revision it read is refused when the record has moved on. The Operation's Mission counter, the audit log and the timeline stay, so a handle is never given again. A Station drops a deleted Mission from its book and check-in at its next check-in, with no restart.

- Missions and Runs can be deleted through AI6, authorized and audited. `DELETE /v1/user/operations/{operation_id}/missions/{mission_id}`, `POST .../missions/delete` (several) and `DELETE /v1/user/runs/{run_id}` need the new actions `mission.delete` and `run.delete`, which are seeded only on the `controller` role and withheld from an Operation's own roles by the default cap. Only a done or failed Mission with no live Run, or an ended Run, goes; the audit is written before the Registry is touched and the audit log is never deleted. `ai6ctl missions delete` (one Mission, or `--operation OP --state failed [--no-runs]` listing what it would delete until `--yes`) and `ai6ctl runs delete`, a Delete action with a confirmation on Outer Office's Mission and Run pages, and Moneypenny's `propose_mission_delete` and `propose_run_delete` (nothing happens before Confirm) use them. A Mission's route names its `revision`, which a delete may name to be refused when it moved on, and `ai6ctl missions search` reports each Mission's `runs`.

- A Station loads providers written in Python, JavaScript, Lua, Rhai and WebAssembly through guatiao sources, from the same plugin paths as native libraries. A library whose `module`, entry file or paths name code outside what the pin covers, that holds a link or bytecode, or that is over a size, file or depth limit (raising a limit is reported as a weakening) is refused; a manifest that names `child` is refused. A source file and a script library (its `NAME.guatiao` manifest and the files under its `paths`) are pinned by a digest or a publisher signature, copied under `strict`, refused when unpinned with the library message, and approved from the Station's list of found libraries as a library is; `ai6 plugins pin`, `sign` and `check` take them. `crates/ai6/kinds.json` describes every AI6 kind for providers in other languages, and the new `ai6-api` crate declares the Source, Tracker and safe-house kinds so a Rust provider need not link `ai6`.

- Universal Exports serves the link to a person's own agent. A person who holds the new action `assistant.own_agent` on `config:assistant` (every seeded role does) asks for a one-time code at `POST /v1/user/assistant/agent-links`, lists their links at `GET` and revokes one at `DELETE /v1/user/assistant/agent-links/{id}`. The relay the code is given to (`ai6 theater dial`) dials the WebSocket `GET /v1/assistant/agent-link`, a link whose peers prove their keys in-band, so it works through a reverse proxy that ends TLS; the first stream of an unknown key carries the code, which binds the key to the person once. The Registry keeps only the key's public ID, label and person (SQL step `017.agent_links`, `[registry.limits.agent_links]`); the code is held as a digest in memory and used once. Each connect asks again whether the person still holds the action, a revoke closes the link and withdraws its tool tokens at once, and every step is audited as `moneypenny.own_agent.*` without the code. `[assistant.own_agent]` sets `code_ttl` (300 s), `links_per_person` (4), `frame_bytes` (1 MiB), `hello_timeout`, `permission_timeout`, `idle_ping` and `unlinked`; a raised bound is reported as a weakening. Moneypenny has no conversation on the link yet.

- The agent link is hardened for a gateway on the internet. A code lives in the Registry as a digest and is spent in the write that stores the link, so every gateway on one Registry serves it; a new link is pending, and given no tools, until the person confirms it (`POST /v1/user/assistant/agent-links/{id}/confirm`, or Moneypenny's `propose_agent_link_accept`), and the relay prints its peer ID to check; `ai6 theater dial` reads the code from standard input (`--code -`) or `--code-file` and refuses it in the argument list. A socket costs no thread until it sends, an address is limited in sockets and in connections of keys without a link, wrong codes are counted against the address and audited once per window, a link holds one connection and a person a bounded number, and a revoke is audited after it takes effect. A person lists and revokes their own links after losing `assistant.own_agent`, and an account manager lists and revokes anyone's. Moneypenny reads links with `agent_links` and proposes revoking one. `[unex] agent_link_identity` names a key several gateways share, and `[registry.limits.agent_links] revoked_keep` removes revoked links after 90 days. An address held off for wrong codes no longer holds off a linked relay (the hold and its count apply to a key without a link, after its proof), a wrong code is refused on a read, the sockets proving a key have a ceiling in all (`[assistant.own_agent] sockets`), a link its person never confirms lapses after `pending_ttl` (a day), the accept card shows the link's label and peer ID to compare with the relay's, a pending link's connection holds no tools, and the gateway says at start when its per-address limits cannot tell clients apart behind a proxy.

- The gateway end of the agent link is tested against the real relay (`ai6 theater dial` around the scripted ACP agent): the code binds a pending link, the person confirms it, the agent answers `initialize`, `session/new` and `session/prompt` through the gateway's attachment, and after the socket is cut the relay dials again with its key and no code. A conversation attaches to a confirmed link's live `acp/1` stream; a pending link's stays unread.

- Operators can register trial suites and queue suite cases or past Mission replays on a named model route. Trials have turn and token budgets, use throwaway container workspaces, and record grades and costs separately on the scorecard. M can propose a role preference from graded cases in the same suite.

- Operators can register trial suites and queue suite cases or past Mission replays on a named model route. Trials have turn and token budgets, use throwaway container workspaces, and record grades and costs separately on the scorecard. M can propose a role preference from graded cases in the same suite. A trial denies web tools whatever its Agent allows, stops on wall time and on tool turns when no usage is reported, is given up (never resumed) by a restarting Station, and is refused on a template whose `run_args` mount or pass variables unless the Operation names a `trial_theater`.

- Universal Exports stores each person's Outer Office preferences in the Registry. Signed-in people can read and save their own settings at `/v1/user/oo-preferences`. Account administrators can name another person explicitly, and saves are audited.  Moneypenny reads a person's own with `oo_preferences` and proposes replacing them with `propose_oo_preferences`: the card shows each changed field before and after, and the person's Confirm saves them as that person.

- `ai6 secret-trust rotate-station` verifies a higher-serial Station certificate with Universal Exports before publishing or installing it. Stations adopt the replacement live and the Registry audits verification, activation and signed revocation. The Station guide includes the serial-1 renewal procedure.

- Operators can enroll and pair peer Stations from Universal Exports (`/v1/user/stations/pairing/*` under the new `station.enroll` action on `station:<id>`, audited without logging credentials and relayed over `/v1/station/pairing/{next,{id}/result}` to `--station` or the active Headquarters Station), `ai6ctl stations pair` (`invite`, `pin`, `pending`, `submit`, `approve`, `deny`), Outer Office's Station **Pairing** tab (`#/stations?station_id=ID&tab=pairing`), and Moneypenny (`station_pairing` and `propose_station_pairing`; `invite`, `pin`, `submit` and device-code routes stay exempt as credentials). `/v1/stations` and Outer Office also surface `peers_weakened`.
- Green ink coalesces open decisions across Runs of the same Mission and pauses that Mission's route until the person rules or the request expires. A standing sleeper shows the request ID when its window waits. An Operation can opt into step coalescing or turn off the route pause in `green_ink`. The Station reports either change as a weakening.
- Outer Office can search the Registry by Mission handle, ticket, Operation, Agent, state and words in briefs or outcomes. Mission and Run links can open historical records outside the board's window.
- `ai6ctl missions backfill --operation ID` recovers historical Mission Reports and links from the Registry. It requires `mission.control` on that Operation, audits each invocation and reports what it filled and what it could not recover.
- Moneypenny can propose listing a configured MCP server's tools. The proposal names the server and Station and explains that Confirm starts the server's configured command there to list its tools.
- `ai6 secret-trust check NAME [--scope SCOPE]` (`Vault::check_value`) opens a named sealed value on the Station's host with the Station's own sealing key and trust, records a `secret.check` audit entry, and prints only the value's scope, revision, key ID and SHA-256 (never the value), refusing values the Station is not a recipient of.

- Outer Office opens a Mission as a page of its own, at `#/missions?operation_id=ID&mission_id=ID`, headed by its handle with the UID as a copy chip and its state, with a banner that decides green ink in place while the Mission waits on it. Its tabs are Brief, Live Run, Runs, Verification, Review, Linked issues and Timeline, at `tab=brief`, `live`, `runs`, `verification`, `review`, `issues` or `timeline`. The Runs tab has one card per Run, newest first and every earlier Run kept after a retry: its route, Station and Theater, starts, checkpoint branch, verdict, deliverables and probe evidence, how it ended (a `done` reads "done (verified)" only after a confirming verdict, else "done (not verified)", never "succeeded"), what it produced ("no changes made", "N files changed", or "no result recorded" when its safe house reported nothing) and its Agent's last message as a document. The Run record's result gains `changes`, the number of changes its safe house reported at the end, and the Mission read lists it with `state` for each Run; `GET /v1/user/operations/{op}/missions/{mission}/runs/{run}/document` serves a Run's report as a document (`mission.read`). The gateway's route table takes the Missions `tab` words.

- Outer Office has a page for a person at `#/profile` (the signed-in person's own) and `#/profile?person_id=SUBJECT` (another's, opened by a name in Access, Accounts). Its tabs are Overview (groups, when access ends), Permissions (what the person may do in each Operation and Station, and a tester that asks the access policy, which takes `access.read`), API keys (with the second factor on one's own; another person's keys with `account.manage`), Compartments and covers, Moneypenny memory and pages, Preferences (appearance, connection and the `[oo]` settings) and Audit trail, at `tab=overview`, `permissions`, `keys`, `compartments`, `memory`, `preferences` or `audit`; another person's page shows only the tabs the viewer's own access reads. The 440 by 440 operator dialog is gone: the account chip opens a small panel with the name, groups, appearance, **Open my account** and **Sign out**. The gateway's route table takes the `profile` page and its tab words.

- Outer Office opens an Agent as a page of its own, at `#/agents?agent=CODENAME`, beside a list of the Agents on a wide window and in place of it on a narrow one; a row of the Agents table has an **Open** button for it. Its tabs are Standing (clearance, grant, retirement, record and holds per Operation, with lower, restore and lift hold), Routes and quota (each route its record gives with the hold on it and the limit and quota windows of its pool's accounts), Scorecard, Loadout and MCP, Missions and reviews, and Configuration, at `tab=standing`, `routes`, `scorecard`, `loadout`, `missions` or `configuration`; a tab shows only to a person who may read what it holds. Moneypenny is pinned first on the Agents page and her page shows her routes from the roster with the limits of the pool accounts no Operation draws from (`GET /v1/user/assistant/pools`, which needs `config.read` on her own configuration; a refusal is told on the tab). The gateway's route table takes the same tab words, and a link to an Agent now opens its page rather than the Agents table filtered to it.

- Two Stations pair without anyone copying a fingerprint. With `[station.peers] listen` (or `ai6 serve --peer-listen`) a Station listens for other Stations on one TLS port: `ai6-station/1` stays strict (only a certificate it accepted completes the handshake; the rest wait in `ai6 peer waiting`) and the pairing ALPN admits a certificate nobody trusts yet and ends with both sides pinning each other. `ai6 peer invite` makes a link (`ai6-join:sha256:ID/SECRET@HOST:PORT`, `--uses`, `--valid-for`, `--label`) and `ai6 peer join LINK` joins with it, pinning the inviter before it sends the secret; a link without a secret joins by the device flow, which prints a code that `ai6 peer pending CODE`, `approve CODE` or `deny CODE` decide at the listening Station; `ai6 peer pin` and `join --pin` pair by a PIN, off unless `[station.peers] pin = true`. `ai6 peer ping ID ADDRESS` checks that both accepted. Invitation and device flow are on by default, each mode can be turned off, and a PIN, a PIN that lasts or may be tried more than once, and a code that never expires are reported at start. The Station API gains `/internal/pairing`.

- A Station proves itself to Universal Exports with its Station certificate, and the gateway tells Stations apart: every request under `/v1/station/` is authenticated in one place, which reads the `ai6-station-proof` header (the certificate `ai6 secret-trust certify-station` made, and a signature of the request's method, target and time with a nonce), checks it against `AI6_EXPORTS_SECRET_TRUST` (pinned roots, revocations, clock skew) and keeps each nonce so a proof is used once. A route then knows its Station: a `station` in a request's query or body that is not the certificate's is refused with `403` on controls, the assistant desk, attach and page routes. A revoked Station certificate stops working within `revocation_refresh`. A Station whose sealing trust pins a root and whose certificate holds sends the proof in place of the shared token; with no certificate that holds it sends the token after all and says so once.



- A loadout's `mcp` servers and `sandbox` profile are applied to the Mission Runs of its Agent, in each harness's own terms. Claude Code gets the servers as `--mcp-config` entries (allowed as `mcp__<name>`, a server's `deny` as `--disallowedTools`) and the profile as its sandbox settings and Edit rules; Codex gets `mcp_servers.<name>` overrides (`disabled_tools` for `deny`) and a permission profile with only `read_write` writable and no network; an ACP agent gets the servers in `session/new`. A handler answers the new `AgentHandler::loadout_support` per part, with `None` or a reason: ACP cannot deny a tool or ask for a sandbox, Codex keeps no host list, Antigravity CLI's stdio servers and `--sandbox` are not measured, and none of it applies to a Run working through a Theater's tools from the Station. A Run whose loadout needs a part its handler declares unsupported is refused with the reason (the Mission waits), by the Station and again by the handler at its own start; `[loadout.<agent>] accept` (`mcp_deny_unenforced`, `sandbox_write_unenforced`, `sandbox_network_unenforced`) lets a part go unenforced as a weakening, logged and recorded on the timeline as `loadout_weakened`. Only Runs that run commands (`field`, `00`) get them. Enforcement of the sandbox profile and of `deny` is the harness's own, and AI6 has checked what it hands over only against stand-in harnesses; the real Claude Code, Codex and Antigravity CLI sandboxes and MCP handling are not yet measured.
- An MCP server's tools can be listed on request: `POST /v1/user/mcp/{name}/tools` (`config.read` on `config:mcp`, audited as `mcp.tools`), `ai6ctl mcp tools NAME [--station ID]`. A Station starts the `[mcp.<name>]` command with a private environment and the issuing loadouts' secrets leased for the listing alone, calls MCP `tools/list`, stops it, and answers with names, descriptions and input schemas, or the server's own reason; leased values are masked in the answer. `[harness] mcp_tools_timeout` (20 seconds, `none` unbounded) and `mcp_tools_bytes` (4 MiB) bound it. The Station takes requests by `GET /v1/station/mcp-tools/next` and answers at `POST /v1/station/mcp-tools/{id}/result`.

- A Station reports its overlay store at check-in (`overlays`: name, digest, skills, `bin/`, Python), `GET /v1/user/overlays` lists it by Station (`config.read` on `config:overlay`), and `ai6ctl overlays list|show NAME` and `ai6ctl mcp list|show NAME` read the records beside it.
- Outer Office has a **Quartermaster** group in its rail (one `OoRailGroup` entry) holding **Loadouts**, **Overlays**, **MCP Servers** and the Account Pools page, which moved out of People and policy. Each page lists its records with Add, Edit and Remove through the roster's record editor (a form from `record_forms.json`, no second one), at `#/loadouts`, `#/overlays` and `#/mcp_servers`, each taking `key`. A loadout shows its sandbox, MCP servers, overlays and secret names; an overlay its source or path, pin, the loadouts and Operations that issue it and, from each Station's check-in (`GET /v1/user/overlays`), the digest, skills and what it holds; an MCP server its command, the loadouts that issue it and a **List tools** button (`POST /v1/user/mcp/{name}/tools`) that draws the tools a Station lists, as plain text, or the reason it could not. The pages read through a small interface (`lib/quartermaster/quartermaster_api.dart`) and the web build does all of it. Moneypenny's `navigate` takes the three new pages.
- An overlay's hooks run through Claude Code. An overlay that declares hooks was refused; it is now issued to a Run through Claude Code on the Station's host, and its `session-start`, `session-end`, `prompt`, `turn-end`, `pre-tool` and `post-tool` hooks run through a new `ai6 overlay-hook` command in the Run's `--settings`, in the Run's directory and environment (not `CLAUDE_CONFIG_DIR` or `CODEX_HOME`). They are off until the overlay's record names the digest they may run at (`hooks` in `[overlay.<name>]`). A `pre-tool` deny or ask and a `prompt` block apply, beside the green ink gate whose refusal always stands; an overlay's `allow`, rewritten `input` and `env` output are never applied and are reported as `hook-not-applied`. An event Claude Code lacks (`cd`, `pre-compact`, `pre-env`) is reported per overlay as `hook-unsupported`, and a guard (`on_failure = "refuse"`) on one, or on a `session-start`, refuses the Run. A Run through any other handler is still refused when an overlay declares hooks.

- Outer Office opens an Operation as a page of its own, at `#/operations?operation_id=ID`, named by its name with the ID as a copy chip. Its tabs are Overview (work, waiting briefs, links to its Sleepers and green ink), Missions, Reports, Agents and roles, Charge, Access, Memory, Timeline and audit, and Configuration (each key it resolves with, a parent's marked "from" that parent), at `tab=overview`, `missions`, `reports`, `agents`, `charge`, `access`, `memory`, `timeline` or `configuration`; a tab shows only to a person who may read what it holds. The gateway's route table takes the same tab words.

- Outer Office opens a Station as a page of its own, at `#/stations?station_id=ID`, beside the Stations on a wide window and in place of them on a narrow one. Its header shows online, degraded or dark, Headquarters, and configuration status; its tabs are Overview, Theaters (with each Theater's posture), Charge, Runtime settings, Overrides (which records are global, which this Station overrides, what an override changes, edit and revert for this Station), Runs and placement, and Audit, each at `tab=overview`, `theaters`, `charge`, `settings`, `overrides`, `placement` or `audit`. A refusal a Station no longer reports is listed from the audit log as historical. The gateway's route table (Moneypenny's `navigate`) takes the same tab words.

- Outer Office has a frame for an entity's hub page: a header (breadcrumb, name, an ID chip that copies it, status chips, actions), tabs addressed by `tab=` in the route, and a list beside the hub on a wide page. A pick of a tab, or of another Station or Operation, on a page that is a hub is a new history entry, so Back returns to the tab or entity before; a filter of any other page still replaces the entry. The tab words of each hub are listed in `test/fixtures/assistant_routes.json` (`hub_tabs`), which the app's and the gateway's route tests both read.
- Moneypenny's MCP endpoint serves her guides as prompts (`prompts/list`, `prompts/get`) and Markdown resources (`resources/list`, `resources/read` at `ai6-guide://TOPIC`), read only and on every conversation; a name that is not listed is refused.

- Moneypenny proposes a change for every change a person may make through the gateway, with the person's Confirm as the consent: `propose_green_ink` (approve, answer, reject, rework, say, rearm, revoke; the Confirm is the signature, made as the person), `propose_mission_decision`, `propose_sleeper`, `propose_agent_change`, `propose_pool_change`, `propose_charge_change`, `propose_report_change`, `propose_compartment_change`, `propose_key_revoke`, `propose_library_approval`, `propose_resources_apply` and `propose_class_authorization_revoke`, and `propose_access_change` sets the chief list. A proposal that names no action (`propose_key_revoke`) leaves the check to the route when it is confirmed. What carries a secret or a credential stays outside the chat, each with its reason in the coverage table. Each shows what confirming does, read as the person when it is proposed: a green ink decision names the Agent, step, target, Mission and lifetime and is not signed once the request changed, an apply is a dry run capped by `[assistant.gateway] apply_records`, and a marking says when it declassifies; a route that answers and applies nothing settles as held.

- Moneypenny has a read tool for every readable function of the gateway: `mission_search`, `mission_products`, `mission_reports`, `mission_reviews`, `mission_ledger`, `mission_control_status`, `document`, `agents`, `issue_proposal`, `report_clearances`, `report_source`, `report_versions`, `accounts`, `overlays`, `account_pins`, `keys`, `sign_in_policy`, `providers`, `libraries`, `models`, `resources`, `roster_effective`, `record_form`, `principals` and `run_context`; `pools`, `charges`, `compartments` and `green_ink` take an optional Operation, `scope`, `id` and `view`. A test reads the router's source and fails, naming the route, when one has neither a tool, a proposal nor a reasoned exclusion.

- A message sent to a charge's Agent before the charge has taken a turn is stored as a queued Cable and delivered at its first wake: it was refused when the Agent was not posted to the Operation its Cables go in. A charge's listing shows `pending_messages` (with `pending_messages_more` past the Cable page) and the Charges page says how many wait.

- A prompt attached to a charge is answered. Each is numbered by its order on the socket, the Station answers `accepted` (`ai6ctl charge attach` prints `delivered prompt N`) or an error with the number, a detach waits for the answers up to `[attach] detach_wait` (default 30 seconds, `none` until answered), and `ai6ctl` exits non-zero for a prompt refused or never answered. The prompt is kept on the charge's record until its turn ends, so a Station that stops first leaves it for the charge's next wake.

- A charge's record carries `next_wake`, when its next timer wake is due, written at each turn end and look and shown by `GET /v1/user/charges` (`next_wake`). A charge holding its lease whose wake is more than `wake_missed_after` (default 600 seconds, `none` never) overdue degrades the Station (`charge-wake`) and tells M's charge as a `stuck` event of condition `charge-wake-missed`.

- A turn that ends on a limit or a block carries the provider's words (status and message, bucket, reset time, wait) into the logbook after the word `limit` or `blocked`, as a failed turn already did.

- Notices to a charge that could not be delivered are queued: the Report of a Source item records when and why its charge was not told (`untold`, `untold_reason`), and the Headquarters poll tick tells it again every `[sources] retry_untold_every` (default 60 seconds; `none` retells only when the item changes), once.

- `POST /v1/user/charges/{scope}/restart`, `ai6ctl charges restart SCOPE` and a **Restart** button on the Charges page end a charge's standing Run and start its next turn in a fresh one given the logbook, after any turn under way.

- A charge takes operator `orders`, standing text it reads at every wake after its events (bounded by `orders_chars`, 8,000 characters by default), applied at the next wake after an edit.

- A charge follows its Agent's route at every wake: it reads the live roster, and when its Agent's model, effort, handler or route list no longer names the route its Run is on, or that route has no room (or its last turn ended on a rate limit), the turn starts a fresh Run with the logbook on the next route listed. With no route open the turn is not taken and its `turn-refused` entry names each route's state. A person's prompt to a charge also reads the live roster.

- cargo builds offline from the `deps` mirror by default. The bootstrap's `app` group now runs `crates.py offline`, which writes the source replacement into the `config.toml` of the `CARGO_HOME` that `env.sh` and `env.ps1` export, so every cargo of a shell that sourced them needs no network and no flags. `AI6_OFFLINE` (environment or `.env`) is `auto` (default: offline when the mirror covers `Cargo.lock`, otherwise one line saying what is missing and to rerun the bootstrap, and cargo uses the network), `on` (that miss is an error) or `off` (build online, and a replacement written earlier is removed); a `config.toml` the tool did not write is never replaced. `bootstrap --groups offline` redoes the step alone, and `--check` reports it. The app's guide now starts with `flutter pub get --offline --enforce-lockfile`, after which `flutter build` and `flutter test` skip their own `pub get`.

- A gitignored `.env` at the repository root holds a machine's SDK paths and switches (`AI6_SDK_HOME`, `AI6_SDK_DEPS`, `AI6_SDK_DEPS_URL`, `AI6_SDK_FLUTTER_URL`, `AI6_SDK_CRATES_URL`, `AI6_OFFLINE`), and `tools/sdk/bootstrap.sh`, `bootstrap.ps1`, `crates.py` and `check_lock.py` read it by the same rules: `KEY=VALUE` lines, `${NAME}` taken from the environment, nothing evaluated, the environment winning over the file, and an unknown key ignored with a warning that names it and never prints its value. `.env.example` is the committed template, and `crates.py` takes its `DEPS_DIR` from `AI6_SDK_DEPS` when none is given.

- A pool sets Moneypenny's network for runs on its accounts: `assistant_network` (`denied`, `limited` or `open`) and `assistant_allowed_hosts` on a pool record, edited under `pool.manage`. Unset, the `[assistant]` record's network applies; set, it is the base the group and person tables narrow. `limited` with hosts and `open` are reported as weakenings, `pool.<id>.assistant_network`, when the Station declares the pool and each time her harness starts.

- `AgentHandler::assistant_network` says whether a harness can be kept to an assistant's MCP servers and no other network. Claude Code, Codex and the Antigravity CLI handler answer yes; the default, which an `acp` agent keeps, answers no with a reason, and the Station does not start Moneypenny on such a handler unless her network is `open`, naming the handler and the reason. The new method moves the handler kind's floor hash, so every handler library is rebuilt.

- A Run that continues an earlier one (a lost Run's next run, a move to another route, a person's move) starts from the Mission's ledger as well as the hand-off note: its initial context holds the ledger's current context, replayed with every line quoted, then a note of what did not carry and, when the window left turns out, a request to compact first. The Registry holds the ledger, so another Station seeds it the same way. `[ledger] seed_new_runs` off leaves the note alone; the timeline records what was done.

- A ledger can start a Run in another handler: `ai6::directorates::section_00::ledger_seed` turns a Mission's ledger into what a handler starts from, fitted to the window (`[ledger] seed_bytes`). The `claude` and `codex` handlers get the harness's own transcript or rollout, written by `coqui-acp-claude` and `coqui-acp-codex` (now built with their `history` feature), with the earlier tool calls in it where the target has an equivalent and as notes where it has none; the `acp` handler gets the history replayed as quoted context; Antigravity refuses, naming why. Each says what did not carry.

- The Station keeps each Mission's Run ledger in the Registry while its Runs run: every prompt it sent and every event it read, in the standard history format, one ledger across the Mission's Runs with each line naming its Run. It is written in batches (`[ledger] batch_lines`, `batch_wait`), so a Station killed mid-turn leaves the ledger up to its last batch, and a Station that takes the Mission up again continues it. The values of the secrets issued to the Run are replaced and counted in the header (`[ledger] redact_issued_secrets`, on; off is reported as a weakening at start). `[registry.limits.ledgers]` bounds it (`ledger_bytes` drops the oldest whole turns, `ledgers`, `line_bytes`), on the file Registry, SQLite and PostgreSQL. `GET /v1/user/operations/{operation_id}/missions/{mission_id}/ledger` (with `run.context`, audited `run.ledger.read`) and `ai6ctl ledger context` / `export` read it.
- A Run gets only its own Operation's credentials. `[secret.<name>]` takes `operations`, the Operations whose Runs may be leased it (each covers its descendants); a secret that lists none stays every Operation's and the startup log names it as a weakening. The lease itself is scoped to the Run's Operation and refuses another's secret without its value (`SecretError::OutsideOperation`), and `[loadout.<agent>.operation.<id>] env` adds variables to that Operation's Runs alone, so a Run's environment is never the union of every Operation's.

- What the Station keeps of a Run's words has the credentials the Run was given masked: a charge's logbook entries, a Mission's reason in its Run record and brief outcome, and its final report show `[redacted]` for each leased value, pool account variable and token-named Agent `env` entry, and for anything shaped like a credential. `[secrets] redact_retained = false` keeps them as said and the startup log names it.

- A Station running as root refuses to start a harness: the `pipe` terminal takes `run_as`, a non-root Unix user the program runs as (an unknown name or uid 0 refuses the provider), the `pty` terminal cannot drop privileges, and `allow_root = true` on either is the operator's weakening, named in the startup log.

- A quarantine can be understood and lifted from a workstation: `POST /v1/user/quarantine/{agent}/release` lifts the record of every Operation (`agent.configure` on `config:agent`), both release routes now require a `reason` (1 to 512 characters) that is audited with the lifter as `agent.quarantine.release` and answer `{"missions": N}`, `GET /v1/user/quarantine` lists every record with the Missions it holds, `ai6ctl quarantine list|lift` drive them, `ai6 quarantine release` takes `--reason`, and an Operation's Agents view shows `quarantined` (reason, by, at).

- A quarantine reroutes by default: a Mission of a quarantined Agent that has a role moves to the next qualified Agent (`rerouted` on the timeline, with the reason), a brief pinned to a quarantined Agent with a role is placed on the next one as at mint, and one with no role to choose by fails naming the quarantine and its reason. The Operation's `quarantine` policy takes `reroute` (default true); with `false`, or with nobody to move to, the Mission stays quarantined with `Agent A quarantined: <reason>` on it, the Station is degraded (`quarantine-held`), and the `health` event of M's and the Operation's charge lists the lanes held (`lanes`).

- A standing sleeper whose pin is edited retargets: its queued, unclaimed run takes the new Agent or role, a claimed run keeps its own and the timeline says the pin takes effect at the next run (`revised`), and a standing Mission that failed or was cancelled is minted again at the next window (`re-minted`). A sleeper's own standing title is never a duplicate of itself.

- `ai6 sleeper authorize` refuses a sleeper pinned to an Agent that cannot take it (`sleeper nightly pins Agent 007, which does not hold role intake (it holds: review)`), `ai6 sleeper list` shows the problem, and a window for an unplaceable pin is skipped with that reason instead of queued. A brief that failed placement is readable through the Mission API by its handle, with its reason and `placement: true`.

- A Mission whose pinned Agent no longer holds its role is re-posted to the next qualified Agent as at mint, or blocked re-postable with the reason (`no Agent holds role R (was A): re-post when one does`) when none qualifies, and picked up again when one does; it is no longer failed. `Agent::has_role` is the one role test, `Roster::pin_problems` names the sleepers whose pinned Agent cannot take them, a roster apply answers `warnings` for each pin it newly leaves unplaceable (the records are still stored), and a Station that applies such a revision logs the same lines.

- A handler says what a Run on an account can start with as three different answers per part: known, unknown with a reason, or not supported. `AgentHandler::start_options` replaces `models` and answers models, efforts, modes, other options and the harness's own sessions, each an `Answer` (`known`, `unknown` or `not_supported`); a model lists the efforts it takes. `acp` passes on what the agent said (`NotSupported` when it does not advertise the question), Claude Code gives its models with their efforts, the five `--effort` values and the harness-neutral modes, Codex its models, efforts and `thread/list` threads (or unknown, naming its version), and Antigravity stays unknown with the reason that its describe is not measured. The Station reports them at check-in under `models[].options` (where `listing` was), `GET /v1/user/models` serves them, and `ai6ctl models` prints a block per account or route with a line per part. The handler kind changed, so every handler library must be rebuilt.

- A Windows Station reports a load average. Windows keeps none (sysinfo answered zeros, so the Stations view showed `load unknown`), so the Station now estimates one as psutil does: it samples the processor queue, adds the busy CPUs so the figure compares with a Linux host's load, and folds each sample into an average with a one-minute window. It is unknown until a full sample exists. One sampler thread serves the process, paced by `load_sample_every` in the `station` record (default 5 seconds, `0` leaves the load unknown, applied without a restart).

- An Agent's `issue_comment` is refused when its words (whitespace collapsed, footer excluded) equal a comment this Mission or another already queued or posted on the same issue within `[issues] duplicate_window_secs` (default 30 days; `0` allows repeats). A retry with the same key still returns its first answer.

- A tracker item whose Mission failed is taken again while it is still labeled for work: each Source instance has `retakes` (default 1, `0` turns it off, no hard cap), counted on the Mission's brief, and the retake is audited as a reopen with the reason "its Mission failed". Before, the item stayed labeled and owned while nothing ran.

- The check-in carries ages: each `source_polls` entry has `cursor_updated` and `cursor_age_secs` (the Registry now keeps when a Source's cursor was stored), and `charges` lists each charge a Station runs with `last_turn_ended` and `age_secs`. They are data; no limit flags them.

- A Station that does not hold the Headquarters lease no longer reports its Sources as silent: it clears its poll board each round, and a Station that takes the lease again starts from a fresh one, so a `source-poll` degradation does not outlive the role.

- A Source's health says where its poll failed: each `source_polls` entry of a Station's check-in carries a `state` (`never_ran`, `running`, `ok`, `failed`) and, for a failed poll, the `step` (`build`, `cursor`, `fetch`, `deliver`, `cursor-store`) and its `error`, and the `source-poll` degradation names the step. A poll that cannot take an item now fails at `deliver` and keeps its cursor instead of moving past the item.

- Sleepers are listed, authorized, revoked and run now from the gateway, `ai6ctl`, Outer Office and Moneypenny. `GET /v1/user/operations/{operation_id}/sleepers` lists each with its trigger (schedule or event), whether it is stopped or authorized, its next window and its last window with the Mission and outcome; `POST .../sleepers/{name}/authorize`, `/revoke` and `/fire` (`mission.control`, audited) approve it as the roster defines it now, withdraw the approval and run it now outside its schedule (`ai6 sleeper fire`, `ai6ctl sleeper fire [--supersede]`). A one-shot Sleeper makes a Mission for a `manual-` window and its next scheduled window still fires; a standing Sleeper with a Run in flight is refused naming it unless `supersede` has the holding Station end that Run first. Outer Office has a Sleepers page, a Mission's Sleeper origin links to it, and Moneypenny has a `sleepers` tool and the `sleepers` page route. `ai6ctl sleeper` now takes its verb first (`ai6ctl sleeper disable G nightly-deps`), as the guide always said.

- An `acp` agent may work on a remote Theater (remote hands): the Station answers its `fs/*` and `terminal/*` requests from the Theater through `coqui-acp-env`'s link, each call put to green ink, and gives it no Theater tools. The Run starts only for an Agent whose `handler_settings` set `client_tools = true` (default `false`, reported as a weakening), since an agent that does its own file and shell work would act on the Station's machine, and an agent naming itself as one of AI6's own harnesses is refused whatever the record says. Before, such a Run was always refused.

- A pull request's review comments reach the Mission's Run. The Headquarters Station looks for the open pull request whose head is a live Mission's branch, links it to the Mission as `related` (by `m`), and the `github` Source's replies now include the review comments on it, which go the way an issue's replies go: only from someone allowed to answer, fenced as untrusted, delivered to a running Run (a resume for one that ended its turn) and marking the Run exposed as `review`. Comments of the Operation's `cover_identity` and, by default, of the token's own login are skipped; `review_comments = false` turns review comments and the branch lookup off, `ignore_own_review_comments = false` lets the token's own count. A Mission that has ended hears no more.
- A Sleeper may wait for an event instead of a schedule: `on = "source:PROVIDER:EVENT"` (`source:github:check_failed`). A Source item whose provider reports that event (`SourceItem.event`) fires the Sleeper, once per revision of the item, and is not a Report of its own; the brief names the item and the event and quotes none of the item's words. The trigger is part of the fingerprint, so editing it withdraws the authorization; an event that comes while the Sleeper is unauthorized, stopped or in flight is on the timeline as skipped and is not kept. No bundled provider reports an event yet.

- A charge may name a `triage` Agent, a cheap one that takes every wake first in a Run of its own, with read-only tools over the charge's area (`board`, `mission_detail`, `charge_detail`, and for a Station's charge `station_report`) and one decision per wake: `settle_wake` ends it with a logbook line, `escalate` wakes the charge's own Agent with the same events and triage's reason. Any tool that acts is refused, a wake that carries more than a timer reaches the charge's own Agent unless `triage_settles_events` allows otherwise, and a triage that cannot run or does not decide escalates. The two Agents' hours are separate settings (`max_turns_per_hour`, `triage_turns_per_hour`), and each logbook entry of a turn names the Agent that took it. Without `triage` a charge works as before.

- Two secret providers load beside the Station: `system` (`ai6-secret-system`: Windows Credential Manager, or the Secret Service on Linux through `secret-tool`; it reads and stores) and `bitwarden` (`ai6-secret-bitwarden`: one field of an item of a Bitwarden or Vaultwarden vault, through the `bw` CLI). Each has typed settings; a credential is a secret reference read when the instance is built and reaches the store in its environment or on standard input, never in an argument. `bitwarden` is `https` only unless `allow_http` is set.
- M certifies Stations: a Station's sealing key is trusted for secrets only through a certificate the root signs, or M's key certified for `station-sealing` (`ai6 secret-trust station-keys` on the Station, then `ai6 secret-trust certify-station`, with `--headquarters` for a Station M's key may be sealed to). A scope key is wrapped, a gateway request sealed and M's key sealed (`seal-key`) only to the key a valid certificate names; a grant to a Station with none is refused, saying so, and a pin is an extra check rather than the only one. A Station picks its certificate up from its sealing directory (`sealing.cert`) or the Registry and publishes it. `uncertified_stations` in `sealing.trust` is the reported weakening that takes published keys as before.
- The gateway pins a root too (`AI6_EXPORTS_SECRET_TRUST`, a `sealing.trust` file): it plans a request only from a scope-key record whose signature by M verifies, never asks the Station a revoke is about, and reports a request done only for an answer a certified Station signed (and, for a grant or a revoke, that M's record shows); any other answer leaves it `pending` with `unverified` saying why. A listing shows no Stations for a record M did not sign, and says why (`refused`).
- A secret request names the Registry state it was asked against (the value's revision or the scope key's ID), and a Station keeps the requests it acted on in `sealing.marks` until their window ends, so a request put back after it was served is not served again by any Station. A Station refuses a request valid longer than `request_lifetime_max` (default 600 seconds; the gateway's default lifetime is now 300), allows `clock_skew` (default 120 seconds) on request and certificate times, and leaves a request dated ahead of its clock for later instead of failing it.
- M signs in its own epoch, kept signed beside its key (sealed in the Registry with it, or `sealing.epoch` beside a signer file) and raised each time a Station takes the key up; the Headquarters lease's term, which any Station can write, is no longer used.
- What a Station's sealing trust gives up (unsigned, no root, uncertified Stations, M's key in the Registry, no certificate of its own) is named at each check-in (`secrets_weakened`) and journaled once at start (`secret.trust.weakened`), as well as on standard error. The trust and marks files are each written whole through a temporary file of their own, and a write to the marks takes a lock and merges what another process on the host wrote.
- On Windows, `ai6 secret-trust keygen` and a Station's `sealing.key` and `sealing.sign` are made with an access list of their own that grants full control to the current user alone and does not inherit the directory's (a key file made before is restricted when the Station opens it); before, they took the directory's list. Unix keeps mode `0600`.
- Outer Office's Secret values panel shows a scope whose key record M did not sign as refused, with the reason (its Stations are not listed and no request goes to it), and a request whose answer no certified Station signed as unverified and still waiting, instead of ignoring both.
- A root can revoke a certificate before it expires: `ai6 secret-trust revoke --root KEY --subject m|gateway|station:ID --serial N [--publish|--out FILE]` signs a revocation that is kept in the Registry (`secret-revoked/SUBJECT/N`). Stations and the gateway read them (every `revocation_refresh` seconds, default 5), take only those a pinned root signed, and refuse the certificate: M's records and requests, a Station's answers, and wrapping, sealing or granting to it. What they read is kept in `sealing.revoked`, so deleting the record does not unrevoke it. `ignore_revocations` in `sealing.trust` (`pin --ignore-revocations`) is the reported weakening. Nothing changes for a Registry with no revocation records; a Station or gateway not upgraded ignores them.

- An Agent may list `models = [...]` beside its `handler`: each is a route of that handler, so a Run takes the model whose account has the most quota left (`balance`), and a quota window that names models counts only for the routes of those. Agents of equal priority are placed by the quota left on the account of their next Run, then in turn (the one used longest ago first); `[placement] spread = false` in the `station` record keeps codename order. `[ops] base` in a Station's `station` record roots its Operations' relative `path`, `config` and `workspace.source`, so one Operation record serves Stations with different file systems. `ai6ctl class-authorizations grant OPERATION CLASS... --target PATTERN --expires-in SECONDS` grants a class authorisation, signed and audited.

- `[providers.claude] initialize_wait_ms` bounds how long the Station waits for Claude Code's answer to `initialize` (default 30000). Claude Code answers only after the user's `SessionStart` hooks have run, so a Station on a busy machine may need more.

- A Run opens a value kept in the Registry only in `global`, its own Operation's scope or a compartment it is read into now (audited before the value opens); a new secret that names an Operation and no scope is that Operation's (`ai6ctl secret put --operation`); removing a value needs the scope's key.

- M signs scope-key records, and secret requests are signed: a Station pins a root (`sealing.trust`, `ai6 secret-trust`), refuses a record that is unsigned, expired, below its newest (term, revision), signed for another revision or signed by a key no root certified, and a revoked or outside Station can no longer forge or roll back a scope key. A request is signed by a certified key (the gateway's, `AI6_EXPORTS_SECRET_REQUESTER`) and a Station checks it before it opens it.

- Secrets are written through the gateway: `ai6ctl secret put|rotate|rotate-key|grant|revoke|remove|list|status` (`POST /v1/user/secrets/requests`, `GET /v1/user/secrets`, `GET /v1/user/secrets/requests/{id}`, `config.manage` or `config.read` on `config:secrets`). The gateway holds no key: it seals each request to the Stations holding the scope's key, and one of them makes the change and answers; a value is read from standard input and appears in no answer, listing or audit record. A secret of the `registry` provider reads from the scope it names (`global` by default, `any` to weaken it), and a Station moves values sealed separately to each Station under the `global` scope key at start.
- Secrets are written through the gateway, from `ai6ctl` and from Outer Office's Roster page (Secrets, "Secret values"; the value goes in a masked box that is emptied when sent): `ai6ctl secret put|rotate|rotate-key|grant|revoke|remove|list|status` (`POST /v1/user/secrets/requests`, `GET /v1/user/secrets`, `GET /v1/user/secrets/requests/{id}`, `config.manage` or `config.read` on `config:secrets`). The gateway holds no key: it seals each request to the Stations holding the scope's key, and one of them makes the change and answers; a value is read from standard input and appears in no answer, listing or audit record. A secret of the `registry` provider reads from the scope it names (`global` by default, `any` to weaken it), and a Station moves values sealed separately to each Station under the `global` scope key at start.

- A `mission` assessment of a Source item may name the Agent `role` its first run takes (`ai6ctl reports assess --role`, `role` on `PUT /v1/reports/{id}/assessment` and on the charge's `assess_report`), checked against the roster's roles, and an Operation's `intake_role` is the role an intake brief takes when nothing names one: the assessment's role, then the queued brief's, then `intake_role`, then none.

- A Station keeps `sealing.marks` beside its sealing key: the newest revision it accepted of each scope key record and value, and the key IDs a scope retired. An older record, or a replaced key put back, is refused as a rollback, so a Station dropped from a scope cannot restore the key it holds. A removed secret leaves a tombstone, so revisions never restart. A rotation wraps to each Station's published key only after it verifies against the pin its grant recorded (the new `pins` field of the `registry` provider), a write that overlaps a rotation is encrypted again under the new key, and a rotation over one that cannot be finished is refused.

- A credential in a `unex` provider configuration (the directory's `bind_password`, an authorizer's or authenticator's token) takes a secret reference, `{ provider = "file", key = "..." }` or `{ secret = "name" }`, read when the provider is built and held in memory only. The fields are the ones a provider's schema marks sensitive and the new `secret_fields` of the `unex` record; no name is assumed. The record shows a literal there as `<redacted>` (a reference as it is), a record written back as shown keeps the stored literal, and the inline-credential weakening names the reference as the fix and no longer counts a reference's own `key`.

- A value of a Run's `env` (a loadout's, an Agent's, a route's or a start request's) may write `${overlay.<name>}`, which becomes the directory that overlay is issued in on the Run's site, so a loadout names a tool of a pinned overlay with no hand-staged path. Naming an overlay the Run is not issued, or leaving it open, refuses the Run, naming the variable and the overlay. `examples/config/loadouts.toml` shows a pinned overlay with one program.

- The exposure preset `strict-except-secrets` applies every restriction but `secrets`: an Operation whose exposed Runs still need tracker writes through leased secrets names it, with no hand-built `restrict` list. `strict` stays the default.

- Fleet secrets use envelope encryption: the `registry` secret provider encrypts a value under a scope key (`global`, `operation:<id>` or `compartment:<id>`, field `scope`), and the key is wrapped once for each Station that may use it, so one write reaches every Station holding a wrap. The `Vault` gains `put_scope_key`, `grant_station`, `revoke_station` (drops the wrap, replaces the key and encrypts the scope's values again), `rotate_scope_key`, `write_value` and `read_value`. Values sealed separately to each Station before are still read.

- `ai6 api-token rotate` replaces the token of the Station's `/internal` API: a new 256-bit value is renamed over the `api-token` file, the old token is refused from the next request, and a running Station follows the file with no restart. It prints the file's path, never the token.

- `ai6ctl audit list [--operation ID | --station ID] [--action PREFIX] [--limit N]` reads the audit log through the gateway, and `GET /v1/user/audit` takes `?action=PREFIX`, applied before the page is cut. A read of a Mission's data through the Station's `/internal` API (the Mission, its Cable inbox and held list) writes an `internal.read` record, actor `station-api`, before it answers; `[api] audit_reads = false` turns that off and is logged as a weakening.

- `ai6ctl issue-proposals show ID --operation G` prints one issue proposal whole (each spec's tracker, title, labels and body, the exposure, findings and outcome) from the new `GET /v1/user/operations/{operation_id}/issue-proposals/{id}` (`mission.read`; another Operation's proposal answers 404), so an approver reads what they approve.

- A handler compacts and clears a live session: `AgentHandler::session_commands` (a new method of the handler kind: every handler plugin is rebuilt, its floor hash moved) says which, and a
  `SessionCommand` message (`compact` with an optional focus, `clear`) sent to a Run's session is a turn that reports
  `compacted` (tokens before and after), `compact_failed` or `cleared` before it completes. Claude Code runs `/compact` and
  `/clear` as user turns in the same process; Codex compacts a thread with `thread/compact/start`; Codex's clear and ACP
  agents' commands are not offered (refused, never sent as words).

- A long conversation is shortened in its running session before a fresh Run replaces it: compact in the warm
  session, then (handler cannot, compaction failed or left it over the size) clear the process and carry on from the
  summary, then a fresh Run. It applies to charges, standing orders' windows, Missions and Moneypenny at a full
  context window, which retries the turn once after the step that worked; the logbook, timeline or notice names the
  step with the tokens before and after. `[harness] compaction` is `in_session` (default), `clear` or `fresh`, a live
  setting; a Run record keeps `compacted_to`, the size a later window counts from.

- A Mission whose Run was taken up again after a Station restart fails instead of finishing done when a core tool
  (`[denials] core_tools`) was refused, and a tracker credential that cannot write (a GitHub classic token without
  `repo`, a GitLab token without `api`, a Jira account without Add Comments) now fails the Station's write check
  and degrades it naming the Source.

- A person asks a charge to run its next turn now: `POST /v1/user/charges/{scope}/wake`, `ai6ctl charges wake SCOPE`, a
  **Run now** button on Outer Office's Charges page and Moneypenny's `propose_charge_wake`. It needs the scope's control (the one
  that acknowledges), is audited as `charge.wake`, and a turn already running is reported rather than doubled; the timer
  is left where it was unless the charge's `wake_restarts_timer` says otherwise.

- A route can be marked `trains_on_input = true` (its source may train on what it is sent), and an Operation or an
  overlay `private = true`. A Run of a private Operation, or carrying a private overlay (or one fetched with secrets), is
  never placed on a marked route, and the route's reason says so. `[harness] os_env` names the platform variables
  (`SystemRoot`, `windir`, `ComSpec`, `PATHEXT` by default) every harness is given from the Station's environment
  unless its `env` sets them, so a Windows harness under strict exposure starts.

- `ai6 config migrate` runs the one-time steps a release's stored records need, with every Station and gateway stopped,
  on the configuration `ai6.cfg` names: a SQL database record by record, a directory of family files in place (comments
  and order kept). Each rewrite is printed with its step's name and a second run changes nothing. The first step,
  `codex-api-key-kind`, renames the account kind `openai-api-key` to `codex-api-key`. Until it has run, a pool that
  still spells the old kind is refused, and the refusal names the step and the command.

- Moneypenny can have a spend bound per turn and per conversation: `[assistant.limits] turn_cost_micro_usd` and
  `conversation_cost_micro_usd`, in millionths of a dollar. By default there is none. A turn past its bound is
  interrupted and she says what it spent; a conversation past its bound refuses its next message with the reason. The
  cost counts retries, and Outer Office shows a conversation's total.

- A Report can hold what AI6 knows: a `memory`, `tradecraft`, `rule` or `contact`, in the new scopes
  `person:ID` and `global` as well as an Operation's, with a one-line `summary`, `topics`, a `revision` a write
  names (refused once the Report has moved on), `updated_by`, the exposure mark a Run that reads it takes, a
  `proposes` change for an Agent's write, the filer Moneypenny writes as, and the state `standing`. The verdict
  `accepted` makes an Agent's proposal stand, or applies it as its target's next revision. Prior revisions are kept up
  to `[registry.limits.reports] versions` (8), a memory forgotten goes with them, and tradecraft, a rule or a contact
  is retired (closed, kept). `reports` searches words, kind, topics, title and scope over title, summary, topics and
  text (FTS5 on SQLite, `tsvector` on PostgreSQL, a scan in the file Registry), filtering what the asker may not read
  before it ranks or counts. The Report tools, the `/v1/reports` routes (`PUT`, `DELETE` and `/versions` too) and
  `ai6ctl reports` take the new fields and filters.

- Outer Office's Reports page is the one place for what AI6 knows: memories, tradecraft, rules and contacts (a person's
  own, everyone's, each Operation's and the guides shipped with the build) are listed beside the Reports with kind and
  topic filters, opened with edit, forget, accept or decline a proposal, and **Override for this deployment** on a built-in
  guide, and every Report downloads as Markdown. The Memory page and its `memory` route are gone; Moneypenny's `open_page`
  takes `reports` with `report_kind` and `topic`.
- Memories are Reports of kind `memory`: Moneypenny's memory of a person, an Operation's and everyone's are read and written
  by `reports`, `read_report`, `file_report` and `forget_report` (hers and an Agent's) and by `/v1/reports`, and Outer
  Office's Memory page reads and writes through those routes. Her starting context lists a person's memory summaries
  from Reports within `[assistant.gateway] memory_context_bytes`.

- The `unex` record's `sign_in_policy` (a `coqui_sign_in_policy` provider, default `coqui_signin_rules`,
  and its configuration) decides which methods a sign-in may use, from where it is made and what it still
  needs, and is checked at start as the authenticators are. With none, each configured method alone is
  enough, from anywhere, as before. `GET /v1/auth/methods` answers the offer for its own request;
  `POST /v1/auth/login` decides the method it was given before any provider is asked or any try is
  counted, so a refused one is `403` and costs its address and name nothing, and asks only the providers
  the offer lists (`AccessProviders::named`); a sign-in keeps the steps it passed
  (`AccessTokenRecord::factors`), and `resume` and `renew` decide again with them, `401` when the policy no
  longer completes them; a page's viewer is decided as `certificate` or `proxy`. Bearer API keys stay
  outside the policy. `GET`, `PUT` and `DELETE /v1/user/access/sign-in` read and change it under
  `access.read` and `access.manage` at `config:access`, audited, and a change is in force at once on the
  gateway that took it and on the others at their next poll, each reading the stored record again under the
  lock a change holds; a policy that cannot be built, or lists a provider that is not configured, offers nothing
  rather than leaving an older one in force. The policy sees the address a reverse proxy gave in the last line of
  `client_address_header` (none when it is missing, never the peer's), and a sign-in record with no steps, other
  than a Station's, signs in once more. A policy that offers no sign-in is accepted:
  the gateway starts, says so, and only API keys work; `ai6ctl access sign-in show|set|clear` with a key holding
  `access.manage` changes it.
- Every Report is a Markdown document: `GET /v1/reports/{id}/document` writes each field but the text as front matter in a fixed
  order (`kind` is the Report's own), and `POST /v1/reports/import` reads it back, filing a new Report or giving a stored one
  its next revision, with the gateway's own keys checked, never trusted. `ai6ctl reports show -o md`, `reports export`,
  `reports import` and `apply -f *.md`; `ai6::directorates::m::report_document::read`.
- The gateway serves a brief, a green ink request, a held brief, a Mission's reviews, a charge's report and a
  Report as documents (`.../missions/{mission}/brief`, `.../green-ink/{id}/document`,
  `.../held-briefs/{key}/document`, `.../reviews/document`, `/v1/user/charges/{scope}/document`,
  `/v1/reports/{id}/document`): `{markdown, references, trackers}`, the Markdown opening with frontmatter the
  gateway writes (never a secret or an environment value) and an author's own frontmatter kept as text under
  `author`. Issue keys and `owner/repo#n` resolve to the Source's address; Mission, Operation and Run IDs become
  `app:` routes only where the reader holds `mission.read`, another Operation through the compartments (audited
  first), and a Mission or Operation reference lists its linked issues and its Sources' boards. `Accept:
  text/markdown` returns the Markdown alone. `[text] document_bytes`, `document_references` and `document_board_wait` of the `unex`
  record bound it.
- A Source provider answers `board_url`, the page where its instance's issues are read as a board (the
  `github`, `gitlab` and `jira` providers derive it from their settings, which also take a `board_url`); the
  Headquarters Station relays it (`SourceRead` `boards`).
- Charges keep their area working. A charge is told of Missions it should look at (`stuck`: a Mission with no
  Run holding it, `verifying`, queued, blocked or held for long, and for M a charge whose lease lapsed or
  whose turn did not run), each once, with thresholds on the charge record (`stuck_run_lost_after`,
  `stuck_verifying_after`, `stuck_queued_after`, `stuck_blocked_after`, `stuck_charge_after`; `none` turns one off).
  The timer carries a health summary of the area, and `wake_every_idle` (default `none`) replaces `wake_every`
  while the area has no open work. Every charge owns its area and fixes what it finds with `board`,
  `settle_mission`, `retry_mission`, `resume_mission`, `cancel_mission`, `wake_charge` and `notify_person`
  (M on all of AI6, a Station's charge on its Station, an Operation's on its Operation); M also decides
  any Operation's verifying Mission. Each act is audited with the charge as the actor before it is taken.

- A Mission can be created with the handle you want: `handle` in the create body, refused `400` when
  malformed and `409` when any Mission ever had it, with no number taken from the Operation's counter.
- `GET /v1/missions/search` finds Missions in the Registry by Operation, Agent, state, handle, ticket and
  words in the brief or outcome, with or without anything published, limited to what the person may read
  (a compartment's crossing audited). `[search]` in the `unex` record sets its page, ceiling, the briefs
  it reads and the longest text.
- An Operation's charge has read-only tools over its own Operation: `search_missions`,
  `mission_record`, `mission_attempts`, `held_briefs`, `mission_timeline` and `operation_approvals`,
  bounded by `[oversight]` in the `station` record.
- A Source can let listed accounts decide green ink with a `/approve` or `/reject REASON` comment on a
  Mission's linked item (`decisions = { approvers = [...] }`, off by default). The decision is audited with
  the comment's ID before it is made, a comment from anyone else is audited as refused, and listing
  approvers is reported as a weakening.
- The `acp` handler has an `abort_wait_ms` setting (5000): how long a Run ended without a close waits for the agent to take its `session/cancel` before the process is ended.
- Outer Office has a Charges page: M's, each Operation's and each Station's charge with its Run's state, Agent and route,
  Station, last wake and what that turn recorded, and for a person with `charge.converse` a live view of the
  Run (history, then streaming; type to it, answer its permission requests, interrupt it where `mission.control`
  or `station.configure` is held, reconnect from the last frame), its decisions and its logbook. A Mission's detail
  has the same live view under `mission.control`. `GET /v1/user/charges` and `/v1/user/charges/{scope}` serve
  it, and Moneypenny can open it (`charges`, with `charge`, `operation_id`, `station_id` and `tab`).
- A person can attach to a charge's live Run, or a Mission's, as to a harness in tmux: with `charge.converse`
  on the charge's scope (`operation:<codename>`, `station:<id>`, or `config:charge` for M's), or
  `mission.control` on the Mission's Operation, `GET /v1/socket/attach` replays the Run's history and then
  streams what it shows (messages, tool calls, plans, permission requests). They type into it as its
  user (a prompt is one turn of the Run's own provider session, queued behind a wake, stamped with who
  sent it, and never a Mission), answer what it asks (several people may be attached and the first
  answer decides), and interrupt it (`mission.control`, or `station.configure` for a Station's or M's
  charge); detaching leaves the Run running. Every attach, detach, prompt, answer and interrupt is
  audited. The Station serves it through the `RunHub` trait. `ai6ctl charge attach SCOPE` and `ai6ctl
  mission attach ID` are line-based clients. Settings: `[attach]` in the `station` and `unex` records.
- The Station's charge is the Chief of Station: one standing Run per Station (`station:<id>`) that keeps
  the Station fit and provides what the Operations ask of it, replacing the Head of Station rounds that an
  `each_station` Sleeper queued as Missions. Its tools are `station_report` (now with each Run's quiet
  time, whether it counts as stalled, and the queue), `file_report`, `tidy_safe_house`,
  `provision_theater`, and two new ones: `surrender_claim` stops a stalled Run and gives its brief back to
  the Registry, and `answer_request` answers an Operation's 00. A Run that makes no progress for the
  charge's `stall_after` (default 1800 seconds; `none` leaves it to the Run's watchdog) is told to the
  charge once.
- An Operation's 00 asks a Station for an Agent, a Theater, an account or capacity with
  `request_resources`; the Station's charge provides it or says why not (busy, not fitted, outside the
  Operation's allowance) and the answer wakes the 00. The Station checks every provision itself, so a
  promise it cannot back is sent as a refusal with its reason; both are audited.
- M's charge watches Source polls: a poll in flight, or none finished past the Source's interval, for
  longer than `poll_frozen_after` (default 600 seconds; `none` never) wakes it, and its `raise_flag` tool
  puts what it finds on M's board as a Report of M's scope.
- Outer Office has a Reports page under Work: one row per Report across the Operations and Stations the
  person reads, filtered by Operation, state, who filed it, classification, kind and priority, with the
  selected Report beside the list (its filer, source reliability, markings, assessment and resolution). A
  person with `mission.control` assesses an open Report (Mission, duplicate, related, no action, awaiting,
  later or decision, with a note, credibility, priority and a judgement) or reopens one, sees the gateway's
  refusal in its own words, and opens a source's standing. A Mission's page lists the Reports it resolves
  and those filed while it ran. `GET /v1/reports` also answers the deployment's `priorities` and
  `classifications`, and Moneypenny's `reports` route links to the page.
- Reports are assessed (`ai6::directorates::registry::assessments`): the Operation's charge
  (`assess_report`, `reopen_report`, and `reports` and `read_report` for it) or a person
  (`PUT /v1/reports/{id}/assessment`, `POST /v1/reports/{id}/reopen`, `ai6ctl reports assess|reopen`)
  assesses an open Report as `mission`, `duplicate`, `related`, `no_action`, `awaiting`, `later` or
  `decision`, sets its credibility and priority, and states a judgement in the probability yardstick's
  words with a confidence. Each assessment is audited first. A Report closes, keeping its resolution, when
  its Mission settles or its `decision` green ink request is signed, and opens again at an `awaiting`
  deadline or `later` time, each audited; a duplicate links both Reports; a handling mark is checked at
  each crossing. A closed Report's outcome counts toward its source's reliability by the `roster`
  record's `reports.rating_*` settings, shown with the Reports behind it
  (`GET /v1/reports/sources/{key}`, `ai6ctl reports source`).
- A Mission can be drafted in Moneypenny's conversation: the card shows the brief to edit and where the
  Mission would run, the same Confirm as any proposal follows, and once queued it shows the Mission's
  state and result and a link that reopens it. A confirmed `propose_mission` settles with a `receipt`
  (`{page, operation_id, mission_id}`, from AI6's answer) and its `opens` then reopens that Mission. The
  empty Missions queue offers New Mission and Draft with Moneypenny for an Operation picked by name.
- Outer Office shows an Operation by its name, its ID when it has none: Stations check in `operation_names`,
  and `GET /v1/user/profile` and `GET /v1/stations` operations carry `name`.
- A Station card opens Settings on that Station, and a Station without the execution role says so there
  instead of a disabled capacity field.

- Outer Office lists the Missions no Session has been recorded for: queued, waiting for a place (with
  placement's reason), retrying a start (its failures and next try, with the reason), a brief no Station
  has taken, and a Mission that failed before it started (with its failure), on Missions and in
  Overview's Upcoming. `GET /v1/missions` and the Mission detail carry them with `pending`; a Station's
  check-in lists the Missions that failed before starting under `failed_starts` and gives a queue entry
  the reason of its last failed start in `waiting`.
- A Mission waiting for a verification decision can be decided from Outer Office's board and table (the
  Mission menu: Verify done, Redispatch, Verify failed, each with a required reason), and its page
  takes the verdict beside the decision and says what deciding needs when the person lacks
  `mission.verify`.

- People are shown by name. The gateway keeps what the directory said of each person who signs in (the
  Registry's `principals`, within `[registry.limits.principals]`) and names them: the audit carries
  `actor_name`, `POST /v1/user/principals` resolves IDs, `GET /v1/user/principals?q=` finds people and
  groups by name, and a page's classification bar says "for you" to its owner. Outer Office shows a
  person's name with their ID on hover (an ID never seen stays as it is, muted), lists the people who
  signed in under Access > Accounts, and finds a person or group by name when a rule's subject is typed.
- Outer Office's collection pages are tables with sortable columns, filter chips that hold several
  values, a quick search on `/`, compact or comfortable rows, cards on a narrow window, keyboard
  navigation and selection with bulk actions; the view is in the link (`sort`, `order`, `text` and each
  facet). Audit, Timeline, Agents, Account Pools, Sessions, Missions and the Access rules and accounts
  are on it; with All Operations an Agent or a pool account read in several Operations is one row
  naming them. Missions hide the reviewers' turns unless the link says `reviews=show`, and cancel,
  retry or resume the selected ones. Every action the access kinds define has words in "Your access".

- Providers are reported with the schema and form of their configuration. Every Station publishes, at
  check-in, each provider it has loaded of any kind (`providers`, bounded by `[scheduler]
  provider_catalog_bytes`, 512 KiB by default; past it the schemas and forms are left out and each
  entry keeps its digest), and Universal Exports reports its own. `GET /v1/user/stations/{id}/providers`
  and `GET /v1/user/providers` (with `?kind=`) answer them. A field that picks a provider is a choice of
  the providers the hosts report for its kind, with the chosen provider's settings drawn from its own
  schema and form beside it, in Outer Office's Agent and Theater forms; a write whose settings are not
  the chosen provider's is refused, naming the provider and the key.
- A provider library a Station found and did not load can be approved from Outer Office. Under
  `strict` a Station lists, at check-in, each library no `plugin` record accepts (`found_libraries`:
  file, digest, declared kinds, signer; at most `[scheduler] found_libraries`, 64 by default), read
  without running it. `GET /v1/user/stations/{id}/libraries` answers them and `POST
  /v1/user/stations/{id}/libraries/approve` writes that Station's own `plugin` record, a pin of the
  reported bytes or a trust of the publisher that signed them, held until sent with `confirm` and
  audited `plugin.approve`. The new action `plugin.manage` on `config:plugin` is in no built-in role
  but `chief`, and every other write to the `plugin` family through the gateway needs it too. A
  publisher trust is offered only for a key a `plugin` record names, and a confirmation has to carry
  the key and the record revision its preview returned. The gateway takes no library bytes.
- Outer Office edits Theaters, loadouts, sandbox profiles, MCP servers, overlays, secrets, secret
  providers and account pools in the schema-drawn record form, on the Roster page, under
  `config.read` and `config.manage` on each family.
- Outer Office edits every other family in the same form: the Station's runtime settings (`station`,
  route `station`, under `config.read` and `config.manage` on `config:station`), provider library pins
  (`plugins`), the TLS policy (`tls`) and the Cable relay (`cables`); the trust-root ones keep their own
  action and a confirmation of what a change loosens. An Operation's `sources` are drawn as one form
  per Source instance, with the chosen provider's own settings beside the instance's keys. The Station
  Settings tab links to the Station's own and the global `station` record.
- Outer Office shows which records a Station has of its own: a station-scoped family on the Roster page
  has a scope (global defaults, or one Station with how many records it holds of its own), a record
  is added, edited and removed in that scope, and a banner says how many Stations run the revision, which
  wait for a restart and which refused it, with the reason. A Station's card shows the same as a chip,
  and an amber chip when one of its Theaters reports a setting looser than its default.
- The record editor narrows a large form: a search over the names and help of settings, "modified
  only" with a count and a way back to the default for each setting, a chip for each section that
  folds it away and counts what it holds modified, a key-by-key review of what a save changes (and the
  record as configuration), and searchable pickers for fields that name other records.

- API keys beside people's sign-in. The `unex` record's `authenticators` is an ordered list of
  `{provider, config}` in place of `authenticator` and `authenticator_config`; each credential goes to
  the provider that claims it (a bearer key to the key provider, a name and a password to the others in
  order), and adding a provider is stored without a confirmation. People make, list and revoke their own
  keys (`POST`, `GET` and `DELETE /v1/user/keys`, `ai6ctl keys create|list|revoke`, the Keys section of
  Outer Office's profile). A key acts as its person, narrowed to the `ACTION@SCOPE` pairs named at
  creation, and is judged again at every use; it has an optional expiry (`[unex] key_ttl`, 90 days by
  default) and a recorded last use, is shown once, and is in no log or audit record. Service accounts
  stay available under `account.manage`.

- Run tool instructions direct Agents to post linked-issue comments through `issue_comment` or an
  AI6 skill that calls it. The Station sends them using the Source's tracker identity.

- An Operation can enable a publisher Agent for issue comments and questions through
  `[operation.ID.issues.publisher]`. An answer-only Run receives the draft, cover identity, tone
  and formatting instructions. The Station posts the replacement or records the refusal reason,
  keeps both versions in the outbox and audits their digests on the Mission timeline. Unavailable
  publishers leave drafts waiting. Omitting the setting sends posts directly.

- Pool accounts' usage is read when something asks, never on a timer. Handlers report their usage (`AgentHandler::usage_support` and `usage`,
  with the buckets of `coqui-acp`'s usage model): Codex through `account/rateLimits/read`, Antigravity through
  agy's loopback quota (a running Session's, else a private `agy acp` with an empty session), Claude Code and
  the `acp` handler from turns only, and a Claude Code or Codex account also through its harness's account provider
  (`account_usage::read_limits`: one request with the account's own credential to the provider's own endpoint, no
  program started), which gives a Claude account its plan windows with no turn. A person asks with `ai6ctl pools usage`,
  Outer Office's **Read usage now** or
  `POST /v1/user/operations/{id}/pools/{pool}/{account}/usage` (`pool.read`; the ask waits in the Registry as
  `AccountState::usage_request` for a Station holding the account, and the board's `usage_read` shows how it went);
  an Agent asks with `check_quota`, which answers its own account's windows; and a Run about to be given an account,
  a Mission about to choose a route, a Run that ends at a limit and a renewed login each read the account. A reading
  is kept for `[roster.usage] keep` seconds (60), and one is made at a time per account, so a burst of asks reaches
  the provider once; what is read goes to the account's quota like a Run's report. For a limited account, room in the
  buckets covering a parked Mission's models frees the account and resumes it, and a reset moved later re-parks it.
  A refusal's stated `retry-after` parks a Mission ahead of the Operation's fallback. The Account Pools page and
  `ai6ctl pools` show the models a window covers and when it was read.

### Fixed

- Moneypenny's `compartments` tool answered nothing: its one route's answer was filed under a name the tool did not read.
- The Station keeps tracker credentials out of Run environments and loadout leases, including credentials configured for other Operations. Linked-issue tools mask tracker credentials in their replies.

- An open Moneypenny conversation survives a gateway roll. A message sent as the socket dies is sent once more when the conversation is ready again and does not show it, and a conversation the restarted gateway takes back from its log shows a turn that was in flight as ended with the notice "The gateway restarted during this turn." instead of leaving it waiting; the next message mints fresh tools.

- A person is shown as `Given M. Surname`, not the directory's raw display string. When the directory supplies `givenName` and `sn` (and `initials`), the gateway composes the name for the profile, the principals the Registry keeps, the picker and Moneypenny, and sends `initials` (first letter of each) for the avatar; without them it shows the display name as before, and Outer Office derives the letters from it. A directory that gives `Surname, Given M` no longer shows the wrong initials.

- The Outer Office web build serves at any mount path: `index.html` no longer carries a `<base href>` fixed by `flutter build web --base-href`, and `oo_base.js` sets the base to the directory the page was loaded from, so one build works at `/` and under a prefix without a rebuild. A mount path must end in a slash (a proxy redirects one without).

- A `done` a person disputed (or failed in verification) no longer counts towards a promotion: M counts each such Run as failed, for the Missions count, the failure rate and the brief it files, until a `confirmed` verdict restores it. Moneypenny's routes and Outer Office accept the `held` Mission state, a Green Ink route takes `tab=expired`, and the Overview's Missions tile links to held Missions too.

- A Run whose Theater is remote and whose harness is Claude Code no longer sends its first message before the hook that turns its shell to the Theater is in force. The message is held until the plugin's start hook reports; if it does not within `[theater_tools] take_over_wait` (30 seconds; `none` waits as long as it takes) the Run does not start, and a Run never goes on without the take-over. A tool the harness calls before the hook is in force ends the start, a Claude Code older than the hook's minimum (2.1.295) is refused, and a resumed Run holds its message the same way.

- Vetting no longer holds every issue made from a template: a hidden HTML comment that the Source's own issue templates carry (GitHub `.github/ISSUE_TEMPLATE/*.md` and `ISSUE_TEMPLATE.md`, GitLab `.gitlab/issue_templates/*.md`, read through the new `Source::issue_templates` and remembered for `[vetting] template_age`) or that matches the instance's `allowed_hidden` regular expressions passes; any other comment still holds the brief. A refused Q Branch loadout names its reason in every case (the table or list at fault, never a value), and a toml shape error says so.

- Claude Code is started with a Run's standing context in a file, not on the command line: a charge's logbook can hold 200 KB, and on Windows a command line over 32,767 characters is refused, so the Station's own charge failed every turn with "The filename or extension is too long (os error 206)". The file, `--append-system-prompt-file`, is in a directory of the Run's own that only its owner may read and that goes with the Run.

- The attention summary and `GET /v1/user/reports/unassessed` list only the open Reports the person may assess (reads the scope, holds `mission.control` on the Operation or `station.configure` on a Station or M, and reads the content), so no item says "You are not read in to its content" and sits there for good.

- The Report an approval that lapsed unspent raises names when it was approved and when it was valid until.

- A Report an Agent files above its Operation charge Agent's clearance, or in a compartment that charge is not read in to, is refused at filing, naming the highest classification the charge may read, instead of being stored where no one could assess it.

- A green ink request is refused when it is filed if its target names no decidable object: a `merge` that is not `PR N`, `PR OWNER/REPO#N` or a pull or merge request URL, a `release`, `push` or `delete` with no ref or tag name (or one with whitespace), an `issue-close`, `issue-assign` or `issue-comment` that is not `TRACKER:ITEM`. `[approvals] validate_targets = false` lifts it and is logged as a weakening.

- A Mission whose Agent declares a loadout that this Station has not loaded waits, naming the Agent and the missing
  part (catalog, loadout, secret or overlay), instead of starting a Run with no credential and no tool environment.

- A denial the green-ink hook forms itself (a command it cannot name, a Station it cannot reach, no Station to ask)
  says that no request was filed, and a gate check the Station cannot answer is journaled.

- A deliverable probe that fails is kept on the Run as failed evidence and clears the probe request, and the probe
  route answers a Registry failure as unavailable, not a bare 500.

- A brief still claimed by a Mission that ended on this Station is filed by the intake pass, and a verdict on a closed
  Run whose claiming Station is dark files the claim.

- A green ink note or reason that is too long (or holds a control character) is refused with the bound it broke ("the note must be 1 to 1024 characters ...", or the store's byte bound) instead of a bare 400, and `ai6ctl` prints a 400's reason where it said "a value is out of bounds"; `--note` help and `docs/operations.md` state both bounds.

- `ai6ctl held-briefs` says in its help, and a refused list says in its error, that listing needs `mission.create` on the Operation and `mission.read` is not enough.

- A request made with an API key to a route that needs the person's own sign-in (`/v1/user/keys`, Moneypenny) is refused with 403 and the reason, "an API key cannot do this; sign in with a password or a sign-in token", where it was a bare "request is not authorized"; the account, key, sign-in and second-factor routes answer every refusal as `{"error": TEXT}`, so `ai6ctl` shows the reason of a 401, 403 or 404 as it does a 400.

- A Claude Code Run held to reading until its plan passes reads only under its working directory (`Read(/**)`); an
  answer-only Claude Run loads no `CLAUDE.md`, the user's own included, and an answer-only Codex thread reads no
  `AGENTS.md` of the checkout; a Codex thread held to `desk` is told it has no tool that reads a file. A login a Run
  writes back that names another account than the sealed one is refused and the Registry's copy put back. A verified
  plugin copy that changed between the check and the load is not loaded, and the verified directory is the Station
  user's alone on Unix.

### Removed

- `claude_mcp_config`: a loadout's servers reach every handler through `LoadoutCatalog::run_loadout` and `AgentStart::loadout` instead.

- Moneypenny's own skill catalog: the `[assistant.skills.<name>]` tables (`path`, `pin`), `skills_unpinned`, `SkillEntry` and `ai6 assistant pin-skill`. A skill is issued as an overlay's is: her `skills` list (`[assistant] skills`, and a group's or person's narrowing) names `overlay/skill`, the Station fetches the overlay against its pin and installs only `skills/<skill>/`, and none of the overlay's `bin/`, `lib/`, rules or environment reaches her. A deployed `[assistant.skills]` entry is moved by hand into an `[overlay.<name>]` record with its pin (`ai6 overlay pin DIR`), and the list names `overlay/skill`. The app's `/` menu names each skill with its overlay, since the gateway holds no overlay to read a description from.
- The memory store: the `memories` record family (`ai6_memories`, `ai6_memories_search`, `ai6_memory_versions`,
  `ai6_memory_proposals`), `[registry.limits.memories]` (the Report limits in `[registry.limits.reports]` replace it),
  the `memory_search`, `memory_read`, `memory_write` and `memory_forget` tools, `/v1/user/memories`,
  `/v1/user/assistant/memory`, `ai6ctl memories` and `docs/memories.md` (its content is in `docs/reports.md`). The
  `memory.write` and `assistant.memory.admin` actions stay. A deployed PostgreSQL database moves its rows once with
  a script, backup first.

### Changed


- Moneypenny's network is `denied` unless set: the default of `[assistant] network`, of `NetworkPolicy` and of `AssistantNetwork` was `limited`, which with no host already reached nothing, so a default deployment behaves as before, and a deployment that lists `allowed_hosts` must now also choose `limited`, reported as a weakening with `open`. A group or person table asking for `limited` under the default is refused naming the key.
- A harness login kept in the Registry is sealed only to the key a Station's certificate names, as a scope key is (`pools add`, `add-station`, a renewal); a Station with no certificate is refused, saying so, unless `uncertified_stations` in `sealing.trust` takes published keys, which is reported as a weakening.
- A Theater's commands, files and terminals come from the shared `agentic-host` crates and its tools from `coqui-acp-env`, and AI6 holds no exec or file code of its own. The `local`, `ssh`, `adb`, `container` and `qemu` transport crates, the transport kit (`ai6::directorates::q::transport::kit`), the `ai6_transport` kind and `ai6-process-tree` are deleted: the providers are `native` (the Station's own machine, which replaces `local`), `ssh`, `adb`, `container`, `qemu` and, on Windows, `wsl`, linked into `ai6` (feature `host-providers`, part of `daemon`), and a process tree is ended by `agentic-host-process`. `Transport` is a plain Rust trait over them; the host kinds (`host_exec`, `host_files`, `host_terminal`) are what a library may offer. A Theater's paths are absolute, a file is replaced atomically where its source can, a command's whole process tree is ended at its timeout, and the ssh host key is checked against `known_hosts` when none is pinned. The reverse forward and the host's system come from the ssh connection (`bohio-provider-ssh`); `adb` and the other providers no longer forward. The `reader_grace_ms` setting of the `ephemeral-container` provider is gone, and its container is reached through the built-in `container` provider.
- Remote-hands mode serves the Theater's environment in the way each harness takes best. The tools are `coqui-acp-env`'s and replace `theater_run`, `theater_read`, `theater_write` and `theater_list`: `exec`, `fs_read`, `fs_write`, `edit`, `apply_patch` and `fs_list`, each put to green ink as the environment's call policy (the whole command, program and arguments, for `exec`). Codex works through its own exec-server environment (`AI6_THEATER_EXEC_*`), and Claude Code keeps its shell, which a plugin's hook (`ai6 hook-forward`, `AI6_THEATER_PLUGIN_DIR`) runs on the Theater; both keep the tools for what they do not carry, and a Run at `desk` or `read` clearance, a review and a plan stage get the tools only.
- coqui-acp and coqui-acp-env are pinned at `40102daa`, agentic-host at `d7d79d70` and coqui-a2a at `6d1d7e54`; a Theater's environment is agentic-host's `Composed` over its sources.

- `coqui-acp-bridge` comes from `agentic-peer` (the relay of `ai6 theater dial`), and the other `coqui-acp` crates are at the revision that no longer carries it. The home of the peer identity and trust store the relay and `ai6 theater dial` use is `AGENTIC_PEER_HOME` (was `COQUI_AGENTIC_PEER_HOME`) and its default directory `agentic-peer` (was `coqui-agentic-peer`), with no fallback: move an existing directory and rename the variable by hand.

- Which account of a pool, or which route of an Agent, takes a Run is decided by `coqui-acp-pool`: AI6 keeps the pool
  records, the claims and limits in the Registry, the scoping to Operations and the reads of each window, and hands the
  crate the state of one choice. `headroom`, `round_robin` (the least recently used, from state the Stations share) and
  `priority` pick the same member for the same state as before, and ties go to the member listed first.

- A limit says its kind (a usage quota, a rate limit, credit, a context window) and whether the work can go on with another
  account, as coqui-acp reports it; one that cannot ends the turn as a failure, and a conversation that fills its model's
  context window starts over in a fresh session. The Claude Code and Codex handlers read a limit through the drivers'
  `limit_of_line` and `limit_of_message`, and the `acp` handler takes the limit an agent states in its refusal's `_meta`
  before it reads the words. The gateway tells the sign-in policy which browsers it found itself (its own pages, the public
  origin, a same-origin fetch), since coqui-access now treats any other claim of a client kind as one that can only add steps.

- Outer Office builds with the Flutter commit Canoa uses (`3.51.0-1.0.pre-291`, Dart `3.15.0-173.0.dev`), taken from
  Boriken Dev's scanner-clean mirror of Flutter rather than `flutter/flutter`; `sdk.lock` gains `flutter-upstream`, the
  `flutter/flutter` commit whose engine the web build names.

- Account kinds are the ids Claude Code's and Codex's account providers give them, and what applying one does is
  those providers' (`coqui_acp_claude::accounts::apply`, `coqui_acp_codex::accounts::apply_with`). `AccountKind::OpenaiApiKey`
  (`openai-api-key`) is `CodexApiKey` (`codex-api-key`); `ai6 config migrate` renames every stored one, once (the
  step `codex-api-key-kind`; see "Added"), and a `pool` record that still spells the old kind is refused, the
  refusal naming the step. The
  environment kinds, a `config-dir` of handler `claude` or `codex` (the harness runs on the directory as it is, nothing
  is written there) and the Codex key or token login (`CommandLogin`, now `accounts::apply_with` run on the home) go through
  `apply`; an account with its own `env`, a `config-dir` of another handler and a `harness-login` are set by AI6 alone.
  `CREDENTIAL_VARIABLES` is derived from the providers' catalogs: their secret variables (now also `CODEX_API_KEY`,
  the Bedrock, Foundry and AWS keys and tokens, and the client key of Claude Code) and the directories their logins are
  kept in. An endpoint, a cloud-provider switch, a region or a profile is not among them: a loadout's `env` may still
  set one and a pooled Run keeps the one its Agent's environment sets. `AccountKind::env`, `login_flag` and the
  `CREDENTIAL_VARIABLES` slice are gone; `CREDENTIAL_VARIABLES` is a `LazyLock<Vec<String>>`. `ai6` depends on
  `coqui-acp-claude`, `coqui-acp-codex` and `coqui-acp-harness` with no feature on.

- A sealed Claude Code or Codex login (`files` naming `.claude/.credentials.json` or `.codex/auth.json`) is renewed by
  that harness's account provider (`coqui-acp-claude`, `coqui-acp-codex`, at coqui-acp `b81c78a`) instead of a
  `renew_command`, which those two logins no longer take (the load refuses one, naming the provider). The provider
  renews only inside the harness's own window, answers a lost login as a refusal the round marks failed, and the round
  reads the files back as before. `LoginRenewer` gains `can_renew`, and `assign_renewals` takes the renewer, so a login
  the Station can renew without a command is not reported as one that may lapse. Other harnesses keep `renew_command`.

- The Claude Code handler starts and runs Claude Code through `coqui-acp-claude` (its stream-json
  session, control requests, interrupt and exit) on the Station's terminal, instead of its own stream
  code. A Run now asks Claude Code to `initialize` before its first message, which Claude Code answers
  with no model turn; a Claude Code that ends before it answers still starts a Run, which ends with the
  `failed` event naming how it ended.

- The Codex handler starts and runs the app server through `coqui-acp-codex` (its session, requests,
  approvals, interrupt, steer and exit) on the Station's terminal, instead of its own JSON-RPC code. A turn
  now waits for the app server to accept it, so a refused turn fails `send_message`; `interrupt` names the
  running turn; a question that is not a command or file approval is reported to the app server as
  unanswered rather than left open, and a request the driver does not take is answered `-32601`.

- Outer Office: Moneypenny's chat, its web pop-out and the view of a Run a person talks to are drawn with
  the shared chat widgets of `coqui_acp_chat_ui` (the transcript, the composer with its `/` list, the cards),
  with the colours of each of the six themes as a `ChatLook`. Her views, proposals, page and navigation
  cards, "Sources checked" row and avatar are renderers passed to the package. Her `/` list is keyboard
  driven as before and lists names that start with the word before those that hold it; the composer offers
  Stop and no Send while she answers; a Run's permission request is the shared card, which says who
  answered once someone did. A document's Markdown is drawn by the shared chat's Markdown, with the
  references Universal Exports resolved as one of its syntaxes, and its frontmatter is split and read by the
  Agent Overlay Specification's rule, which refuses YAML tags, anchors, aliases and merge keys, so a document
  of aliases cannot grow in memory; the app's own Markdown parser is gone.
- A Sleeper has no `each_station` (one brief per Station per window); the Chief of Station's charge is
  woken instead. Removing it changes every Sleeper's fingerprint, so each stored authorization must be
  given again, and an Operation record that still sets `each_station` is refused. Gone with it:
  `ai6::HEAD_OF_STATION_ROLE`, `ai6::is_head_of_station_role` (a brief or a proposal may name any role),
  `sleeper_brief`'s and `SleeperStore::fire_sleeper`'s per-Station parameter, the Station argument of
  `MissionEntry::sleeper` and `MissionEntry::standing`, and the `station:logbook` exposure source.
- Missions' state filters that no Mission is in are left out until one is.
- A Session is a Run, a watch is a charge, and a Mission's attempt is its next Run. The word Session stays only
  where another protocol or product owns it: ACP's `sessionId`, the Claude Code and Codex CLIs' own session ids,
  a person's sign-in session and its cookie, MCP's `Mcp-Session-Id`. A Run has one UUID AI6 makes (`id`) and
  keeps the harness's own id apart as `provider_id`; a Mission's runs are `<handle>.<n>`, the run's counter is
  its `number`, and a Mission's history lists them. The names change in the Rust API, the Registry's tables and
  files, DipTel's frames, the gateway's routes (`/v1/station/runs`, `/v1/user/operations/{id}/runs`,
  `/v1/user/roster/charges`), the access actions (`run.read`, `run.input`, ...), `[charge.<scope>]`, the
  `charge` record family, `ai6ctl`, Outer Office and the docs. `ai6ctl exec <MISSION|RUN>` starts a Mission's
  next Run or resumes a Run that ran. A deployed database is moved once by a script that refuses a second run.
- The coqui crates are on one revision set built on coqui-builder (guatiao, the peer family, coqui-access,
  coqui-acp, coqui-agentic-peer and coqui-a2a). The Station TLS policy and the access providers' settings
  read a no-bound as `none` (`null` is a key that is not given) and a duration as `30`, `30s` or `250ms`
  (never `[secs, nanos]`); a `tls_weakened` entry prints its values as `Type(text)`, for example
  `tls_versions = [TlsVersion(1.3)] (default [TlsVersion(1.2), TlsVersion(1.3)])`.
- Overlays are read by the shared `coqui-aos` crate (reading, validating, composing, the environment and the
  tree digest); AI6 keeps fetching, the store, Theaters and the refusal of hooks. An overlay whose manifest is
  `OVERLAY.md` is read, its body being its context; a manifest or `SKILL.md` front matter is read as AOS reads
  any (no YAML tag, anchor, alias or merge key); a refusal reads `class: subject at line N column M`; and
  `[overlays] files` counts directories with files. Every vector of the specification's eight files passes.

- A sign-in lasts while it is used: `[gateway] session_idle` (thirty minutes) ends one that is not renewed, each
  `POST /v1/auth/renew` moves the idle deadline on and answers `idle_ends_at`, and `session_max` is unset by
  default, so there is no fixed twelve-hour cut. The session cookie follows the same rules.
- Records of the configuration provider are managed by `ai6ctl`, through Universal Exports, as `kubectl`
  does: `ai6ctl get KIND [KEY] [FIELD] [-o cfg|toml|json|yaml]`, `apply -f FILE|DIR|-` (any
  documents, each with any kinds' tables, read by extension or first line; all or none; `--dry-run`),
  `edit`, `set FIELD=VALUE` (read by the field's schema type), `unset`, `delete` (refused while another
  record names it) and `api-resources`, with `--station ID` for a Station's own records and
  `--if-revision`. The gateway gains `POST /v1/user/resources/apply` and `GET /v1/user/resources`;
  `/v1/user/roster/{kind}` takes a family's name as well as its plural, refuses a delete another
  record names (`?force=true` goes anyway) and refuses a person naming the family. The `theater`,
  `loadout`, `sandbox`, `mcp`, `overlay`, `secret`, `secret_provider` and `pool` families, and the trust-root `plugin`, `tls`, `cables` and `unex`, are served
  under `config.read` and `config.manage` on `config:<family>`; a trust-root record that loosens what is in
  force is held back with its weakenings until sent again with `confirm` (`ai6ctl -y`).
- `ai6 config import`, `show`, `rm` and `export` are gone, with `config::export` and
  `config::family_document`; `ai6 config` keeps `schema`, `path` and `public`. A first install starts
  on an empty database, the bootstrap's `chief` holds every action and loads the rest with `ai6ctl
  apply`.
- `[scheduler] retry_delay` is now `retry_backoff` (5 seconds): each further failed start of a
  Mission doubles the wait, up to the new `retry_backoff_max` (600 seconds). Neither has a floor.

### Fixed

- A Run lost with its Station reported `working` for ever, a Run a redispatch replaced kept reporting `verifying`,
  and a settled Mission left its earlier Runs reporting `verifying`. A lost Run now reports its Mission queued
  until `on_lost` files it failed, and the results of every closed Run of a settled Mission end.

- A remote-hands command could not run longer than a minute: the harness's MCP client gave up on
  `theater_run` first (Claude Code and Codex wait 60 s, Antigravity 180 s). The Station now tells the
  handler the longest call, `[theater_tools] max_timeout` plus 30 s, and each sets its harness to wait
  that long.

- Verify, verdict, probe and the Mission controls answered 404 for an Operation bound to a remote
  Theater or with no local checkout: the gateway only knew Operations a Station holds a checkout of.
  A Station's check-in now also lists the Operations it may place a Mission of (`runnable_operations`),
  and the gateway accepts those.
- A Mission waiting for a decision (verifying, held, or blocked with its harness closed) no longer takes
  up a place in its Station's capacity: with `max_concurrent_missions = 1` the Station starts the next
  Mission instead of waiting for someone to decide the first.
- That held only when the Station holding the waiting Mission placed the next one: another Station
  placing work there still counted it. A Station's check-in now names its waiting Missions
  (`waiting_missions`), and every Station leaves them out of its load.
- Outer Office shows the held briefs, green ink requests and Mission proposals the Operations that answered
  returned, and names the Operations that could not be read and why (not found, refused or unreachable),
  instead of "could not be read" for the whole section; an Operation the account may not read is left out
  quietly. The Agents page keeps its table as the main content, with the scorecards under one collapsed
  "Scorecards" heading.

- The Mission board no longer forgets ended and verifying Sessions when the gateway restarts. It reads
  the Registry's Session records (state, reason, Station, exposure) and lays the lifecycle frames
  received since over them; `[gateway] board_sessions` bounds how many recorded Sessions it lists, the
  most recently updated first.
- An overlay with an `OVERLAY.md` body and a root `CONTEXT.md` delivers the body only: a Session's
  delivery reports `context-ignored` naming `CONTEXT.md`, and a `[harness.<id>] context` hint naming it
  is dropped too instead of delivering it beside the body.
- `ai6 serve` no longer exits when its Registry or configuration provider cannot be reached at start
  (a host name that does not resolve, a refused or dropped connection, a server still starting): it says
  why, waits and tries again, with the waits and the time to give up set by `[provider] retry_first`,
  `retry_factor`, `retry_longest` and `retry_for` (default: keep trying until it opens). A malformed
  location, a certificate that does not verify and a wrong password still exit at once.
- A Station checks a queued Mission against the Registry when it starts and before each retry: a brief
  filed, put back in the queue, held or claimed by another Station drops the entry (once, on the
  timeline). A working Mission found at restart is settled instead of resumed when its brief ended or
  its Session record is gone ("Session lost at restart"). A start that cannot succeed (no checkout
  path, a safe house provider that is missing, a safe house that cannot be opened) fails the brief
  once with its reason instead of looping.

- `GET /v1/user/profile` reads its Operation and Station actions from `ai6::OPERATION_ACTIONS` and the new
  `ai6::STATION_ACTIONS` instead of a list of its own, which left out `mission.review` (so Outer Office
  never offered the overrule), `session.context` and the `issue.*` actions. The lists are in catalog order.

### Added
- Outer Office has a **Quartermaster** group in its rail (one `OoRailGroup` entry) holding **Loadouts**, **Overlays**, **MCP Servers** and the Account Pools page, which moved out of People and policy. Each page lists its records with Add, Edit and Remove through the roster's record editor (a form from `record_forms.json`, no second one), at `#/loadouts`, `#/overlays` and `#/mcp_servers`, each taking `key`. A loadout shows its sandbox, MCP servers, overlays and secret names; an overlay its source or path, pin, the loadouts and Operations that issue it and, from each Station's check-in (`GET /v1/user/overlays`), the digest, skills and what it holds; an MCP server its command, the loadouts that issue it and a **List tools** button (`POST /v1/user/mcp/{name}/tools`) that draws the tools a Station lists, as plain text, or the reason it could not. The pages read through a small interface (`lib/quartermaster/quartermaster_api.dart`) and the web build does all of it. Moneypenny's `navigate` takes the three new pages.


- Outer Office on the web: Moneypenny's Pop out opens her chat in a browser window of its own, a second copy
  of the app on the same conversation, draft and theme (a `BroadcastChannel` between the two pages). A
  blocked pop-up says so; closing or reloading either page brings the chat back. `docs/assistant.md`.
- Moneypenny's `/` commands: the composer's menu lists her skills and what her harness announced
  (`GET /v1/user/moneypenny/commands`, `AssistantEventKind::Commands`, `ai6::AssistantCommand`,
  `skill_summary`); `/name args` runs a skill of hers, and an unknown name goes as text with a notice.
- `ai6ctl mission settle HANDLE --reason`, `ai6ctl station queue list|drop|reload STATION [ENTRY]` and
  `ai6ctl sleeper disable|enable OPERATION NAME`. A Sleeper that is disabled mints nothing, keeps its
  definition and authorization, and keeps being disabled when authorized again. A standing Sleeper
  authorized again after an edit briefs its next window anew and says so on the timeline
  (`sleeper`, `revised`). A Station asking for its controls after a restart is handed again the ones
  it took and never reported on.
- Watches: a standing Session per scope (`m`, `operation:<codename>`, `station:<id>`), configured
  as `[watch.<scope>]` (the `watch` family: `agent`, `operation`, `wake_every`,
  `max_turns_per_hour`, `max_events_per_turn`, `max_waiting_events`, `turn_timeout`, `lease`). The
  scope's Station claims it like a Session's lease (M's on the Headquarters Station, an Operation's
  on a Station it allows, a Station's on itself), takes it over when the holder goes dark, keeps
  one provider Session and resumes it, and starts a fresh one with the watch's logbook when the
  resume fails. It wakes for a Mission entering `verifying`, a Cable to its Agent, a quarantine or
  a dark Station, a control (`WatchStore::request_watch_wake`) and a timer, one turn per wake, with
  hourly turn and waiting-event quotas. A Station's watch has `station_report` and `file_report`.
  A watch is no Mission, brief or placement. Its record is the `WatchStore` family (SQL table
  `ai6_watches`, bounded by `[registry.limits.watches]`). `docs/watches.md`.
- Reports: one Registry record for what is observed (`ai6::directorates::registry::reports`, both
  backends), scoped to an Operation, a Station or M, with its filer and sub-source, links to Missions,
  Reports, decisions and evidence, a state, credibility `1` to `6` (`1` only with a corroborating
  link), a source reliability `A` to `F` (`F` when new), a priority and deadline, and markings: a
  classification and handling mark from the `roster` record's `[roster.reports]` lists, compartments
  and a tearline.
  Reading the content needs the scope's read, being read in to each compartment and a clearance at
  or above the classification (clearance records in the Registry, granted and revoked live through
  `/v1/reports/clearances` and `ai6ctl reports clearance`, each audited), for people and Agents
  alike; a link shows only the ID
  and markings. Every Agent's Session has `file_report`, `reports` and `read_report`, rate limited per
  Session and per scope; the Head of Station's round report is also a Station Report. People file,
  list, show and remark them through `/v1/reports` and `GET /v1/missions/{id}/reports`, and with
  `ai6ctl reports file|list|show`. Filing creates no Mission or brief.
- Outer Office: the Missions board counts `verifying` Missions as waiting for a decision, and such a
  Mission's page shows its deliverables with their probe evidence and the final report, and lets a person
  with `mission.verify` probe again and decide done, redispatch (with an amendment) or failed.
- Liaison: A2A 1.0 as the wire format of Cables, in Universal Exports. A configured peer
  (`[unex.liaison.peer.<name>]`: its link key `id`, the `principal` it acts as, its `addressees`)
  reaches AI6 on a proven coqui-agentic-peer link (`[unex.liaison] listen`, the `a2a/1` binding of
  coqui-a2a) or on the gateway's A2A JSON-RPC binding (`POST /v1/a2a`, signed in as its principal).
  Its message is a Cable from `a2a:<peer>` to one Agent or an Operation's role, through the relay
  with its grants, quotas, lifetime and audit, under the principal's `cable.send`; the reply Cable
  is the A2A answer. Nothing becomes a Mission or brief, and nothing is kept but Cables: a Task is
  the peer's Cable and its context the conversation. A context stays with the Session that took its
  first message, then the Agent's next Session (`CableSendRequest::with_affinity`,
  `CableRecipient::taken_by`). A Cable to `a2a:<peer>` or `a2a:<peer>/<addressee>` is sent to the
  peer over A2A, on its link or by dialing its `url`, and its answer comes back as a reply.
  `CableRelay::withdraw` and `CableState::Withdrawn` back `CancelTask`;
  `CableStore::cables_from` lists one sender's Cables, and `update_cable_delivery` takes the
  Session that took a delivery. Every call is audited (`liaison.*`).
- A Session that ends done no longer settles its Mission: a Mission of an Operation is `verifying` until a
  decision, never by itself, whether or not it declares anything to check. What it is to deliver is declared
  by its role (`deliverables = [...]`) and its brief (`ai6ctl missions create --deliverable`), each `kind`
  or `kind:target` (`branch`, `commit_on`, `comment`, `artifact`, `approval`, `file`). The Station gives
  read-only probes of them, each with a timeout in `[probes]` (`git_timeout`, `http_timeout`,
  `tracker_timeout`, `file_timeout`, `comments`), and keeps what each found on the attempt as evidence
  without judging it. A person with `mission.verify` asks (`ai6ctl missions probe`, `POST .../probe`) and
  decides (`ai6ctl missions verify done|redispatch|failed --reason`, `POST .../verify`): `redispatch` is the
  Mission's next attempt, told the reason and an amendment, and counts against the Agent that ran the
  verified one. `[registry.limits.sessions]` gains `amendment_bytes`, `deliverables`, `evidence_entries` and
  `evidence_detail_chars`. Review and panel Missions, Head of Station rounds and Missions with no Operation
  still settle done.
- Harness logins kept sealed in the Registry. A `harness-login` account with `files` has its login
  sealed separately to each Station named, opened only by those Stations' own sealing keys
  (`sealing.key` beside `identity.pem`, its public half published and signed by the identity), and
  written under a home of the Session's own. What a harness renews comes back under a revision
  check, an older or emptied copy never replacing a newer one, and a revision that moved reaches
  other Stations' Sessions at their next poll. A renewal round at the Headquarters Station leases one
  Station at a time to run an account's `renew_command` before the login ends, with
  `[accounts] renew_every` (600 s), `renew_within` (1 h), `renew_after` (6 days), `renew_timeout`
  (120 s), `renew_lease` (300 s), `renew_backoff` (300 s), `renew_backoff_max` (6 h) and
  `renew_attempts` (5). An account that will not renew is marked as needing a person and its Sessions
  go on to the next route. The `registry` secret provider serves any sealed value. The pool board
  shows a login's Stations, end, last renewal, lease holder and state. `[registry.limits.accounts]
  sealed_bytes` (4 MiB). The commands to add a login come later.
- A standing order keeps behaving: a failed attempt's reason is in its outcome
  (`reason_from_harness` when the words are its harness's) and on the timeline (`sleeper`,
  `attempt-failed`) and board (`order-attempt-failed`), and the next window fires as the next attempt;
  `resume = true` starts a new Session when the provider refuses the resume or the last attempt
  failed; a window that finds its attempt stalled, with no live Session, or not starting supersedes it
  (audited `sleeper.superseded`, timeline `sleeper`, `superseded`). Every window that passes unfired
  is on the timeline (`sleeper`, `skipped`, naming why), `[registry.limits.sleepers] skipped_events`
  (64) of them one by one, and the approval keeps what is reckoned (`SleeperMark`,
  `SleeperStore::mark_sleeper`).
- Overlays reach a Session: a Station fetches each one a loadout or an Operation issues to a store keyed
  by its digest (a directory or a Git source, the source's blobs with no checkout filter), verifies it at
  every start and gives the Session a read-only copy outside its working directory, on its own host or,
  through the transport, under `.ai6/overlays/` on a Theater. `<NAME>_OVERLAY_ROOT` and
  `<NAME>_OVERLAY_STATE`, `bin/` on `PATH`, `lib/python/` and `lib/node/`, `env` and `env_files`, and rules,
  routing and context in the initial context. `AgentStart` and `AgentResume` gain `overlays`; Claude Code
  and the Antigravity CLI load skills natively, Codex and ACP agents get a routing line. A `desk` Session
  gets the text and nothing to run. A changed copy refuses the start; a resumed Session with other digests
  says so on the timeline (`overlay`, `changed`). A helper in an overlay's `bin/` reaches a Mission's `PATH`
  with nothing staged on the host.
- Overlays with code: where a Session may run commands, the interpreters and commands an overlay needs
  are looked for once per check-in, and a Theater lacking one leaves the Mission waiting with the reason.
  Dependencies go into an environment of the overlay's digest, setup runs in AOS's phases with a record per
  Theater, env scripts run at each start, `AGENTS_PYTHON` names the interpreter, and `cmds/` runs under a
  pinned `dotagents` with an empty `AGENTS_HOME`. Weakenings are on the timeline (`overlay`, `weakened`).
  `[overlays]` gains `context_bytes`, `fetch_timeout`, `deps_timeout`, `output_bytes`, `dotagents_pyz` and
  `dotagents_pin`.
- An overlay that a later edition of the format would read differently is refused, naming why: one with
  `OVERLAY.md` and no `overlay.cfg`, and one asking for hooks (`[hooks]`, or a root `hook.<ext>`), which
  this AI6 does not run.
- A settled Source item reopens as its Mission's next attempt (same UID and handle): an
  instance's `reopen` is `label` (the default: a label added since AI6 last read the item, its own
  status and Agent labels aside), `comment` (also a comment, not AI6's, by someone the tracker lets
  answer for the item; reported as a weakening) or `never`. The attempt is briefed from the item as
  it reads then and the comments that reopened it; nothing reopens while an attempt is in flight.
  Each reopen is audited (`mission.reopened`) and on the timeline (`source`, `reopened`). `[sources]
  reopen_watch` (20) and `reopen_watch_every` (300 s) bound how the Headquarters Station reads
  settled items again to see a label taken off. `BriefStore::reenter_brief` queues a finished
  brief as its Mission's next attempt.
- A standing Sleeper: `standing = true` makes a Sleeper one Mission (one per Station with
  `each_station`), each window a new attempt whose run records the window (`SessionRecord::window`);
  a window that comes while an attempt is in flight is skipped (`Fire::InFlight`) and logged once.
  `resume = true` (needs `standing`) resumes the last attempt's provider Session when its handler
  can, else starts a new one, and says which on the timeline. A Sleeper that sets neither keeps
  its fingerprint and its approval.
- Missions numbered by their ticket: Mission create takes `issue = { tracker, item }` to follow up
  an item that has a Mission (`G-gh-31-2`, then `-3`, linked to the item), or `create_issue = {
  tracker, title?, body? }` (needs `issue.create`) to create the ticket first: the Headquarters
  Station enters the Mission once the issue exists, numbered by it (`G-gh-104`) and linked to it
  as its source. `ai6ctl missions create` takes `--issue TRACKER:ITEM` or `--create-issue
  TRACKER`. `TrackerIssue` carries the issue's `code` and `code_tag`, so a tracker library built
  before them gives none and its created issues are numbered by item ID.
- A Mission's outcome can be checked. The Agent's final message is kept for each Session (a new
  `ai6_final_reports` table; `[registry.limits.sessions] final_report_bytes`, 64 KiB, a cut marked),
  is in the filed outcome as `final_report` and in a Mission's detail. `POST
  /v1/user/operations/{op}/missions/{id}/verdict` and `ai6ctl missions verdict`, under the new action
  `mission.verify` (seeded on `controller` and `auditor`; a deployed policy must add it), record
  `confirmed`, `disputed` or `failed-verification` on the latest attempt: audited as `mission.verdict`, on
  the timeline, shown on the board. A disputed or failed one counts as `disputed` on the scorecard, a
  failure of that Agent.
- A role's `require_approval_before_done` (default false) holds a Session that ends done with no green ink
  request decided in that attempt: the Mission is `held` (a new Mission and DipTel state) with the reason
  `no approval was decided`, until a verdict makes it `done` or `failed`.
- Green ink requests that expire undecided stay listed: `GET .../green-ink/expired`, `ai6ctl green-ink
  list --expired` and an Expired tab, within `[text] green_ink_expired_window` (30 days) and
  `[registry.limits.approvals] expired_listed` (200). `POST .../green-ink/{id}/rearm` and `ai6ctl
  green-ink rearm` open one again under `approval.decide`, audited as `green_ink.rearmed`; its Mission
  waits for it again.
- A revoke of an approval keeps its reason: `revoked.note`, from the route's optional `{"reason"}` and
  `ai6ctl green-ink revoke --reason`.
- A green ink request can carry `links`, `{label, url}` over `https` (`[registry.limits.approvals]
  links`, `link_label_bytes`, `link_url_bytes`). The page renders reasons as Markdown and links Jira keys,
  issue numbers, commit SHAs and branch names to the Operation's Sources, from `GET
  .../green-ink/sources`.
- A brief no Station has taken, queued or held, can be withdrawn: `POST
  /v1/user/operations/{op}/missions/{id}/withdraw` with an optional `note`, under
  `mission.control`, files it as failed with who withdrew it and the note, audited as
  `mission.withdraw` and put on the timeline (`intake`, `withdrawn`). `ai6ctl mission withdraw`
  does the same, and a `cancel` of such a Mission withdraws it in place of asking a Station.
- A cancel a Station never confirms settles: Universal Exports records when a cancel of a claimed
  brief was first asked for (a new `ai6_briefs.cancel_requested_at` column, added to an existing
  database by the schema step `briefs.cancel_requested_at`), and once that is older than
  `[registry.limits.briefs] cancel_settle_after` (300 s) the Headquarters Station files the brief
  as failed, "cancelled; the Station did not confirm", and releases its lease. The Station holding
  the Mission, finding the brief settled while it is still on the attempt the settlement names,
  stops it.
- `AgentHandler::program` names the program a harness is started as; the Claude, Codex,
  Antigravity CLI and `acp` handlers answer it. The new slot changes the handler kind's floor
  hash: a handler library built before it is refused until it is built again.
- `[accounts] model_probes` (4) and `model_probe_timeout` (20 s): how many accounts and routes a
  look at the models asks at once, and how long each is waited for.
- Moneypenny reads an Operation's tracker items as they are now (`source_item`, `source_items`):
  the gateway relays the read to the Headquarters Station, which holds the tracker's token, and
  answers with the item, its comments and which of them are AI6's, bounded by `[assistant.gateway]
  source_comments`, `source_items`, `source_wait`, `source_reads` and `source_answer_bytes` and
  the Station's `[sources] read_wait` and `read_bytes`.
- Images in Moneypenny's chat: the web app takes a pasted or picked PNG, JPEG, GIF or WebP
  (at most `[assistant.limits] images` of `image_bytes` each), the gateway keeps it beside her
  pages for as long as the conversation log keeps the message, the job names it by digest and
  the Station reads its bytes for a handler that takes images (Claude Code); one that does not
  is told so. A click on an image, or on an SVG she drew, enlarges it.
- A page's address, the key of its view tokens and its cookie outlive a gateway restart; pages
  are kept in the gateway's state directory by default, which it names at start, and a refusal a
  person could not see the reason for is logged once.

- Moneypenny's conversation log: with a Registry, Universal Exports keeps every entry of every
  conversation as it arrives, with her tool calls and their arguments, each answer's size and
  status, and for what her harness did the Station, provider Session, Agent, route, pool account,
  model and tokens that ran it. Secrets never reach it: tool tokens are no part of an entry, and
  the person's access token and her tool token are redacted wherever they appear. It keeps 90 days
  and 1 GiB (`[assistant.gateway] log_age`, `log_bytes`, `log_prune_every`, and
  `log_flush_timeout`, how long a stopping gateway waits for what is queued;
  `[registry.limits.assistant_log] entry_bytes`). A conversation outlives a gateway restart: it is
  rebuilt from the log and resumes its provider Session. `GET /v1/user/assistant/conversations`,
  `.../{id}/log` and `.../{id}/context` read them; another person's needs `audit.read` and
  `session.context` on `config:assistant` and is audited.
- Session context: at a Mission Session's end, and after each of Moneypenny's turns, the Station
  files the harness's own record of the Session (Claude Code's transcript, Codex's rollout, the
  Antigravity CLI's transcript) through the handler's new `session_record` answer, or the events
  it saw for a harness with none, said so in the record; 8 MiB each, the newest part kept
  (`[registry.limits.contexts]`). `GET /v1/user/operations/{op}/sessions/{id}/context` serves it
  with the new action `session.context`, seeded on `controller` and `auditor`, and audited.
- Outer Office: a Context tab on a Session's page; her menu's Conversation log and Logged
  conversations.

- The `acp` handler lists an agent's models before any Session, from what the agent offers through
  `coqui-acp`'s `describe`, bounded by the new `describe_*` settings (64 options, 1024 values, 64
  modes, 500 sessions, 10 pages, 4096 bytes of text; any value). `text_flush_bytes` (64 KiB) and
  `max_tool_kinds` (4096) are settings too. An agent that does not say is listed as unknown, with the
  reason.
- The `gitlab` Source and Tracker (`ai6-source-gitlab`): open issues of a gitlab.com or
  self-managed project that carry the intake labels become Missions `<operation>-gl-<iid>`, and
  the outcome comes back as a marked comment. As a Tracker it reads, comments on and edits,
  labels, assigns, closes and creates issues, attaches a child as a task under its parent,
  makes `relates_to` links, and lists replies from the issue's author, a project member at
  `reply_min_access` (Developer) or above, or `reply_authors`. Its token is `PRIVATE-TOKEN` from
  `token_env` (`GITLAB_TOKEN`); every page, page count and timeout is a setting. `settling_secs`
  defaults to 120: gitlab.com leaves an issue's `updated_at` alone for a change within about a
  minute of its last one. Tested against recorded gitlab.com answers and, on request, live.
- The `antigravity` handler (`ai6-agent-antigravity`) runs the Antigravity CLI, `agy`, through its
  stream-json mode, measured on agy 1.4.12 on x86-64 Linux. A Session's ID is read from its stream,
  and a resume sends nothing until the stream names the conversation asked for. A tool refused by the
  permission check or a hook is a `denied` event, though agy's turn says `SUCCESS` and exits 0. Each
  launch has its own directory beside the working directory for a custom agent that fixes its tools
  and carries its system prompt, its MCP config and the green ink hook. `desk` has no command tool and
  denies commands by rule, which also holds a conversation agy keeps the tools of. Moneypenny gets
  `read_file` and her own MCP tools, and a mode asking for more is refused by name. A checkout carrying
  agy's own hooks or MCP servers is refused unless the Operation allows its project settings, and they
  join the manifest a pin covers. agy's updater is off during a Session unless `auto_update` is set.
  The words for a limit are the `limit_phrases` setting; what a signed-in account's quota says has
  not been seen in a run.
- A scorecard for each Agent, route and model: `GET /v1/user/operations/ID/agents/scorecard`,
  `ai6ctl agents scorecard` and a Scorecard section on the Agents page. It is computed from the
  Session records and usage ledger on each request. Each attempt is judged by whose doing it was:
  done, failed, blown and stalled are the Agent's own, while a provider limit, a lost Station, a
  hand-off, a person's stop or wait and a spending limit are listed and not held against it. Every
  number lists its attempts, and a row under `small_sample` judged attempts says so. The Session
  record gains `opened_at`, `closed_at`, `result` and `launch.agent`, and `[operation.ID.scorecard]`
  sets `window_days` (30) and `small_sample` (5).
- Models are discovered per account and route. `AgentHandler::models(environment)` is a new optional
  handler call that lists what the account behind an environment may use with no model turn; the
  default, and any handler that cannot, answers `unknown` with why. Claude Code lists through its
  `initialize` control request and Codex through the app server's `model/list`; the `acp` handler
  does not list yet. Each Station asks for every pool account (with its credential leased as a
  Session's is, no account claimed) and every route no pool serves, every `[accounts] models_every`
  seconds (3600; 0 never), and reports the answers at check-in; `GET /v1/user/models`,
  `ai6ctl models` and the Pools page show them. No credential is in an answer.
- M proposes from the scorecard and may hold. Each round at Headquarters it files green ink requests
  of kind `hold` (an Agent, or one route of it, whose failure rate is above `hold_above`) and
  `prefer` (an Agent across `reorder_gap` of another that shares a role), with the numbers and the
  Missions in the reason; every rule is off until its threshold is set, no row with a small sample
  counts, and an Agent with no roles or a model in `never_prefer` is never put ahead. A hold a
  person signs keeps the Agent or route out of selection until it is lifted (`ai6ctl agents lift`,
  the Agents page, `DELETE .../agents/{agent}/hold`); a Session already running finishes. With
  `auto_hold = true` M holds by itself, audited, unless that leaves a role with no Agent, which it
  proposes instead. Holds are a new Registry family (`[registry.limits.holds]`, table
  `ai6_roster_holds`).

- An Agent can list routes in place of one handler, `[[agent.<id>.route]]`: a handler, what that
  source calls the model, and an account source, with `effort`, `handler_settings`, `pool`, `env`,
  `secrets` and `priority`; what one leaves out comes from the Agent. `balance` chooses among them:
  `headroom` (the default), `round_robin` or `priority`. A route counts when its handler runs on the
  Station, it can hold the Session's clearance (`AgentHandler::clearance_refusal`), what it names is
  configured and its source has room; with none the Mission waits, naming each route and why. The
  plain form is one route, and both forms together are refused. A Session keeps its route: a resume
  stays, moves only to a route of the same handler whose accounts carry its history, or is a new
  attempt, and a limit moves work by the same rule. A route's `env` passes exposure and a review; its
  `secrets` are issued whatever the Session read. The Session record's `launch` gains `pool`; the
  board's attempts gain `route` and `account`, and `ai6ctl mission`, `ai6ctl agents`, the Agents page
  and the timeline (`route` / `chosen`, `moved`) show them.
- Moneypenny's Sessions use routes and account pools. A harness's limit marks its route for every
  Station and, if the turn had shown no text and started no tool call, the same message goes to her
  next route within the turn, each route once, and the person is told which took over; after text or
  a tool call, or with no route left, the turn ends with a notice and her next message takes another
  route. Her conversation resumes on the same route while it has room and otherwise starts afresh
  with its recap. A Station with none of
  her routes' handlers refuses the message, so another can take it. `AssistantJob` and
  `AssistantReport` gain `route`; `[assistant.desk] limit_fallback` says how long a limit with no
  reset time lasts, 30 minutes by default.
- The account kind `harness-login`, which hands over nothing and counts use and limits of the login
  a harness already has, and `named_only` on a pool, which keeps it from an Agent or route that does
  not name it. A `loadouts.toml` may hold only `[secret.<name>]` tables.
- The `acp` handler's `limit_phrases`: the words that mark a failed turn as a provider's limit, by
  default those the Grok CLI and others use, so `Rate limited` from Grok parks a Session rather than
  failing it.
- `ai6 config rm FAMILY KEY [--scope station:ID] [--force]` removes one record, from a directory of
  files, SQLite or PostgreSQL. It reads every family at every scope first, so a read error removes
  nothing; while another record names it, it refuses and lists them. `--force` goes ahead, says what
  still names it, and the audit record does too, though the provider's own checks still apply. Each
  removal or refusal is audited as a roster edit is, in the Registry; a removal the Registry cannot
  record does not happen. A TOML file keeps its comments in its common shape; any other form is written
  again and loses them. Universal Exports still takes no edit of a directory of files.
- `env` on a loadout: non-secret values a Session is given, which exposure does not take away, so a
  Mission from a Source under `strict` finds its `PATH`. A name that is a provider credential's, a
  secret's or a pool account's variable, or AI6's own, is refused at load, and a value is shown to
  anyone who reads the record. `SessionEnv` is the table's type, for any record that holds one, and
  `LoadoutCatalog::check_session_env` its check.
- `ca_file` on a GitHub or Jira Source or tracker instance: a PEM file of certificate authorities
  added to the public roots, by absolute path, for a site under a company's own authority. A bad file
  is refused naming its path, and a set one is reported as a weakening at start and at check-in.
- `ai6 config schema [SECTION]` prints the JSON Schema of a section of `ai6.cfg` or of a record kind,
  or lists every section with its title. The settings tables in the docs are generated from the same
  declarations, and `cargo run -p ai6 --features cli --example settings_reference -- --check` fails
  when one differs.
- `[oo]` has one declaration, `OoSettings` in the `ai6` crate: Outer Office takes its schema with the
  build, reads every default and bound from it, and draws it as a form in the operator menu, which on
  desktop writes `ai6.cfg` back and on the web shows the deployment's file. `ai6 config schema oo`
  prints it.
- What was written in the code is now a setting, at the same value: `[assistant.desk] held_cables`,
  `held_cable_ttl` and `page_upload_timeout`; `[registry.limits.cables] page`;
  `[registry.limits.sessions] exposure_sources`; the `station` record's `[approvals] checked_steps`,
  `[sources] replies_read`, `[vetting] answer_tail_bytes`, `[recovery] probe_timeout`,
  `[secrets] min_matched_bytes` and `[head_of_station] reason_bytes` and `audit_target_bytes`; the
  `unex` record's `[gateway] socket_buffer_bytes`, `[timeline] audit_page` and `max_audit_page`, and
  `[text] mission_title_chars` and `mission_prompt_bytes`; an Operation's `[issues]`
  `max_split_children`, `duplicate_window_secs` and `creation_approval_secs`; `[provider]
  replace_retry`.

- `ai6 config public [--output PATH]` writes the public `ai6.cfg` a web page reads beside
  `index.html`: `[unex] url` and what the page needs of `[oo]`, from an allow list, so a new key is
  private until someone says otherwise. Text under `[oo]` other than `[oo.appearance] theme` and
  `[oo.assets] cdn` is left out and named on standard error, and a `url` holding a credential, a query
  or a fragment is refused.
- The `deps` branch holds every Rust crate `Cargo.lock` names, for every target: each `.crate` from
  crates.io and a source archive of each pinned git commit, 72.6 MiB, which a plain clone of the
  repository also downloads. `tools/sdk/crates.py use DEPS_DIR` sets up a build from them with no
  network, `sync` and `refresh` keep them equal to the lock, and `tools/sdk/check_lock.py` fails when
  the commit `sdk.lock` names does not cover it.
- Outer Office: any text can be selected and copied, across a whole page or dialog. Moneypenny's
  answers have a **Copy** that copies her Markdown, and her menu's **Export conversation** saves the
  conversation as Markdown with frontmatter.
- Outer Office renders a document as Markdown (`OoMarkdown`): its frontmatter as a panel of fields,
  then headings, paragraphs, nested and numbered lists, task boxes, quotes, code, tables and rules.
  Nothing is fetched and no HTML is rendered. An app link and a reference Universal Exports resolved
  open in the app; a Mission reference also offers its linked issues and its Sources' boards. A web
  link opens at once on a known tracker and after showing its full address anywhere else. Moneypenny's
  text uses the same renderer with web links off.
- `ai6 plugins pin --import [--scope station:ID]` stores the entries as `plugin` records of a
  provider that takes changes, each replacing the record of its file name and leaving the others,
  and prints which libraries were added, changed (old and new) or already so. A rebuild is one
  command, where it was a print, an edit and an `ai6 config import`.
- Outer Office's `tool/cdn_files.json` lists files for several Flutter engines
  (`engine_revisions`, which replaces `engine_revision`), and `tool/cdn_files.dart add` lists
  another SDK's engine beside those already there. `fill` checks a build against its own engine's
  files and warns only for an engine the list does not name, so a vendored SDK on another engine
  no longer gets a warning on every build. `tools/sdk/check_lock.py` wants the lock's engine among
  them.

### Changed


- `[registry.limits.sleepers] catch_up` replaces `window_age`: a missed window fires once, late, within
  its own period by default, not within a day, or within the seconds set, and `none` keeps no limit. An
  approval given again for an edited order may fire the window it missed.
- A cancel accepts a Mission that ended: it stays as it is and the control is `applied` with its
  state. A control's route knows a Mission by its brief in any state, and `mission withdraw`'s `409`
  names `mission cancel`.
- Every Session has its Cables wherever its harness runs. A runner's relay no longer reaches the
  Station through a reverse forward: it carries each of the harness's MCP requests over the ACP
  connection the Station reaches the runner by (`_ai6/cable_request`, `_ai6/cable_answer`,
  `_ai6/cable_cancel`), and the Station answers from the Session's own Cable endpoint with that
  endpoint's bearer, which is no longer in the launch environment a runner is handed. A runner
  needs no `forward`, and `_ai6/cable` is gone. The detached wrapper keeps its reverse forward;
  a Theater where the wrapped harness would have no way to its endpoint (no runner, a transport
  without `forward`) is ruled out for field mode at placement, with the reason, unless it says
  `cables = "optional"` (new Theater key, `ai6::CableReach`), which starts such a Session
  without Cables and is reported as `weakened`. `[runner] cable_streams` (64) bounds the relayed
  requests a Station answers at once for one Session, and `cable_connect_timeout` is now how long
  the Station may take to reach its own endpoint for one. `AcpOptions::extensions`
  (`ExtensionHandler`, `Notifier`) hands a Session's extension notifications to the caller. The
  `acp` handler's fake agent takes `FAKE_CABLES`, a script of Cable tool calls.
- `mission retry` without an Agent chooses one again from the roster as it is now: the best Agent
  qualified for the Mission's role and its brief's tags, not quarantined, held or retired, whose
  handler the Station can run; the Agent it had keeps it while it ranks as high. A named Agent is
  still taken as named, and a retry no Agent can take is rejected with the reason.
- A Mission created through Universal Exports with `stations` naming a Station that never checked
  in, or one its Operation's `stations` leaves out, is refused `400`, naming it; an unknown pin is
  told the Station IDs it equals ignoring case and those of Stations on a host of that name.
- A look at the models runs beside the check-in beat, never on it, so slow handlers no longer make
  a live Station look dark.
- Secrets come from secret providers, a Guatiao kind (`ai6_secret`): a provider reads a secret by its
  `key` and the further fields it declares, and may lease, revoke and store. `file`, `env` and
  `inline` are built in; others load through `[station.plugins]`. `[secret_provider.<name>]` is a new
  record family, global or per Station: a loaded provider and its settings, named by many secrets, a
  credential among its settings itself a secret reference. Every secret reference takes one shape,
  `{ provider = "NAME", key = "KEY", ..fields }` or `{ secret = "NAME" }`, in `ai6.cfg` as well:
  `{ file = .. }`, `{ env = .. }` and a bare value are refused. `[secret.<name>]` is flat:
  `provider` (default `file`), `key` (default its name) and the provider's fields beside AI6's keys;
  `from` is gone. A provider declaring a field AI6 keeps (`provider`, `key`, `secret`, `env`,
  `green_ink`, `kinds`, `targets`) is refused. `SecretBackend`, `StationSecrets`, `SecretRequest`,
  `SecretBackendFailure` and `StationConfig::with_secret_backend` are gone: `SecretBroker::new`
  takes the catalog and a lookup of built providers.
- A Mission and each of its runs are keyed by a UID, a UUIDv7 in lower-case text minted where the
  brief enters; the readable `<operation>-<n>` is the Mission's **handle**, unique without case and
  never given twice, and a run's is `<handle>.<attempt>`. Every relation (Session records, Cables,
  reviews, linked issues, green ink, memories, audit, timeline, controls) and every Registry file
  and row is kept by the UID. A handle can be renamed by whoever holds `mission.control`: `POST
  /v1/user/operations/{op}/missions/{id}/rename`, `ai6ctl missions rename` and the Rename action on
  Outer Office's Mission detail; the old handle stays reserved and still names the Mission, and the
  rename is audited (`mission.rename`) and on the timeline. Routes, `ai6ctl` and Moneypenny's tools
  take a UID or any handle a Mission had, and answers carry `mission_id` and `handle`;
  `GET /v1/missions?mission=` finds one. A branch, a tracker comment and a report take the handle
  the Mission has when written. `[registry.limits.briefs] mission_id_bytes` is now `handle_bytes`.
  The Registry's stored layout changed (the `mission-ids/` records, `ai6_mission_ids.handle`, the
  `handle` of a brief and of a Session record), and a Registry from before needs its Missions given
  UIDs; a Mission has one Session record per attempt.
- AI6 builds on Guatiao 266baf9c, coqui-acp ee19118 and coqui-access add863cf, one Guatiao revision for
  every kind and plugin; no kind's floor hash moved, so plugins built against it load as before once
  rebuilt together. coqui-acp's bridge proves a new identity by Noise.
- **Breaking for handler plugins**: the Session a handler returns is the shared agent session kind of
  `coqui-acp-provider` (object kind `agent_session`, pinned with `coqui-acp` at `3c2b30e`), in place
  of AI6's own `ai6_agent_session`. `AgentSession`, `AgentMessage`, `AgentEvent`, `UsageLimit`,
  `TokenUsage`, `QuotaReport`, `LIMIT_EVENT` and `DENIED_EVENT` move there and stay re-exported at
  `ai6::`; their JSON is unchanged. `AgentSession::session_id` answers a string, which the Station
  and the field runner check as a `SessionId` where they record it: one that is not fails the
  Session. Every handler plugin is rebuilt against the new kind.
- A turn an ACP agent gives up by itself is a `cancelled` event, the shared contract's own kind, in
  place of `blocked` with `TURN_CANCELLED`. The Station, the field runner and Moneypenny count it as
  ending the turn: a Mission is blocked by it as before, and AI6's ACP facade and the runner answer the
  prompt `cancelled`.
- `ai6::directorates::section_00::acp` re-exports `coqui_acp`'s `Exchange` builder in place of the
  `exchange` function, and `AcpOptions::disconnect_detail` is asked at most once (`FnOnce`).
- Outer Office's Agents, Account pools, Green ink and class authorisation pages open on **All
  Operations** instead of the first one; the picker narrows to one, and an Operation that could not
  be read is named with its reason beside the others' rows.
- Those pages have **Add filter**, offering the Agents, Missions and pools their rows hold. The
  routes `agents`, `green_ink` and `pools` take `mission_id`, and `green_ink` takes `agent`, for the
  app and for Moneypenny's links alike.
- The Roster page opens on **All records**, every kind's keys under its name; its picker narrows to one
  kind, where records are added and edited.
- Outer Office's map, skyline and paper hero pictures have 2560 and 3840 pixel files, so a 4K window no
  longer stretches them to more than three times their size.
- The ACP client is the `coqui-acp` library, pinned by revision, with AI6's launch extension, the
  event stream of its own facade and runner, runner sequence numbers and acknowledgements, restricted
  Sessions and the words of `limit`, `blocked` and `failed` kept on top. What changes for a caller:
  an agent that answers `initialize` with a protocol version other than 1 is refused; `exchange` takes
  `Option<Duration>` (none waits without limit) in place of milliseconds; `lines_over_io`, `IoLines` and
  `Diagnostics` are `coqui_acp::lines::over_io` and its types, taking a longest line (`UNBOUNDED_LINE_BYTES`
  sets none); a restricted Session's agent that runs an edit, delete, move or execute tool is ended with
  `the agent ran a … tool without leave; the session was ended`; an unreadable permission request is
  refused in the words of the library. A façade whose start does not come before its connection ends is
  a start failure at once, not after the start timeout.
- The `station` and `unex` records and their tables read through the type's one declaration instead
  of serde's derives. A stored record keeps loading as it was written; a refusal names the key and
  never the value. `UnexRecord`'s `*_config` fields are `ai6::ProviderConfig`.
- **A Cable no longer crosses an Operation on a Station grant alone.** A recipient in another Operation
  needs a compartment giving the sender `cable.send` there, as well as the grants; `cross_operation =
  "station_grants"` in the `cables` record keeps the grants alone, logged and reported at check-in as
  `cables_weakened`. `discover_agents` follows the same line, and `CableRelay` keeps no such log by
  default: `with_person_audit` is now `with_durable_audit`, and without one nothing crosses.
- `send_cable` takes scope `operation`, as its description said it did.
- An audit record's `resource` may also name `operation:`, `mission:` or `compartment:`.

- The Agents page and `ai6ctl agents` show the model an Agent's roster record sets, which said
  `default` for an Agent with no finished Mission and the old model after a change. The handler's
  default is said only when the record sets none, a date only from a tenure of that model, and what ran
  stays below as history. `AgentView.routes` carries it, for a person who also holds `roster.read`;
  without it, only what ran, as `agent.read` gives. `AgentFacts` gains `model`.
- A SQL Registry or roster gets a table or index it lacks when it is opened, so a new one needs no
  script: every statement of the schema can run again, and only what is missing runs, under the lock
  two Stations opening together already wait on. The version stays 1. A role with no `CREATE` right
  now starts on an up-to-date database (`CREATE TABLE IF NOT EXISTS ai6_schema` stopped it at every
  open), and when something is missing it stops at start, naming the role, the schema and what is
  missing, rather than at first use. Two Stations opening a new SQLite file together no longer fail on
  changing the journal mode.
- Schema steps: a SQL Registry or roster also gains a column its table lacks when it is opened.
  Each step is named and runs once, recorded in the new table `ai6_schema_steps`; one whose column
  is already there is recorded without running. The first, `mission_ids.handle`, adds the handle
  book's `handle` column to a database from before Mission handles, which needed a hand
  `ALTER TABLE`. Every open then compares each table with the columns this build makes it with and
  stops, naming table and column, at one that lacks a column; a column it does not know is allowed.
  The version stays 1.
- `tools/sdk/check_lock.py` fails when `pubspec.lock` names a package the `deps` commit's `pub/` lacks,
  which only an offline build found out before.
- Moneypenny's chat comes back by itself after a socket fails, and says `Reconnecting…` meanwhile:
  after `[oo.chat] retry_delay` (default 1 second), doubling up to `retry_max_delay` (default 16). It
  stays down after a refused sign-in, a person's `Stop trying`, a socket lost while stopping an answer,
  and once the gateway's profile says she is off; `Try again` still works in each.
- A socket of a web build no longer carries the page's query or `#/route`: Moneypenny's kept them,
  and a Session's left a bare `#` that a browser's `WebSocket` may refuse.
- A person's avatar shows the initials of their first and last names, not their first two.
- The green ink gate reads redirections as a shell does, so `git push origin main 2>&1` and `git push
  origin main > log` are the push of `main` rather than a refusal over a ref named `2>`, and `git push
  2>&1 origin main` goes to `origin`, not a remote named `2>`. It holds more of what it could not read
  and used to pass: a word only the shell can fill in, in any shell's spelling (`git push origin
  HEAD:$BRANCH` was read as a push to a branch literally called `$BRANCH`, so no protected ref was
  asked about), a command in a double-quoted `$(...)`, one after a comment or here-document holding an
  apostrophe, `git.cmd`, an unquoted `C:\Git\cmd\git.exe`, `iex`, shortened `pwsh -Command` flags,
  `pwsh -EncodedCommand`, `cmd /c"..."`, a `^` inside a word for cmd, and a shell nested deeper than
  `[approvals] classify_nesting`, which was skipped. A commit message in a here-document that has a
  line reading like a governed command is held, as one without an apostrophe was.
- Provider libraries can be signed with no tooling but `ai6`, so a rebuild needs no record change:
  `ai6 plugins keygen --out PATH` once on the build host, `ai6 plugins sign --key PATH FILE...` in
  every build (`FILE.sig` beside each library, valid for that file name alone), and `ai6 plugins pin
  --publisher KEY FILE...` once for each name. `ai6 plugins check [--config PATH] [PATH...]` says what
  a `strict` scan would, with nothing loaded and no copy written, and exits 1 on any refusal.
  **A publisher entry is weaker than a digest pin, and a stolen key matters more.** Anything that key
  signed for that name loads, an older vulnerable build included, since nothing binds a version; a
  stolen key signs anything until the record changes, with no revocation list; and the key sits on
  whatever signs, where a digest pin needs no secret. So `PinSet::weakenings` adds a line per key whose
  signature alone is enough, `publisher ed25519:... alone admits N libraries`, which reaches the log,
  `GET /internal/plugins` and `plugins_weakened`, and a Station with such an entry now reports it.
  `require = "both"` gives up none of this and gets no line. New: `PublisherSigner`,
  `publisher_entry`, `check_libraries`.
- A `strict` scan removes old verified copies of provider libraries, which were never removed: it
  keeps what it loaded and the newest `keep_verified` files of `[station.plugins]` or `[unex.plugins]` (default 8; `0` keeps none of
  them; `"none"` means no limit). A copy another process loaded or is about to load is left, and a copy
  that cannot be removed is listed and never fails the scan. This covers the Station, Universal
  Exports and the field runner (`ai6 runner serve --keep-verified`). New: `KeepVerified`,
  `PluginPolicy::with_keep_verified`, `ServeConfig::with_keep_verified`,
  `PluginScanSummary::verified_removed` and `verified_held`.

- **Outer Office reads `ai6.cfg`.** `OO.cfg` and `OO_CONFIG` are gone: on the desktop it reads the one
  file the other programs read (`AI6_CONFIG`, else the same directories, with an extension or first
  line choosing the format as they do) and takes `[unex] url`, `[unex] ca_file`, now trusted as well
  as the system's roots, and `[oo]`, which holds the tables `OO.cfg` had: `[oo.appearance]`,
  `[oo.chat]`, `[oo.refresh]` and the rest. On the web it reads the public `ai6.cfg` beside the page.
  Saving an address edits only the `url` line, keeping comments and every other section. A message
  names a key or a position and never quotes the file. `#!cfg` is no longer a format line.
- **One bootstrap file.** `ai6.cfg` serves every program on a host or for a user, and `unex.cfg`,
  `UNEX_CONFIG`, `UnexBootstrap` and `UNEX_FILE_NAME` are gone. Shared: `[provider]` and `[registry]`.
  `[station]` holds `id` (the old `station`), `state_dir`, `listen`, and `[station.plugins]`,
  `.identity` and `.secrets`. `[unex]` holds the clients' `url` and `ca_file`, the gateway's `listen`,
  `public_origin`, `proxy_secret`, `proxy_secret_min_bytes` and `state_dir`, and `[unex.plugins]`,
  `.access` and `.pages`. The Station's `[unex] token` and the gateway's `station_token` are one key,
  `[unex] station_token`. A key nobody knows is refused by every program, and each says when a key it
  needs is missing. A file of the old layout is refused, naming the key: a deployment moves its
  file with the binaries. Settings and `[registry.limits]` read through `FromValue` and declare a
  title and a default in their schema (`Bootstrap::schema()`). A `unex.cfg` beside a directory
  provider's family files is now the `unex` family's file.
- Configuration documents are read through `anycfg` over guatiao's value, in one reader for
  bootstrap files and family files. A `.cfg` file now names its format on its first line (`#!json`,
  `#!yaml`, `#!toml`, or a document starting `%YAML`), else it is TOML. A refusal names the key or
  the position and never quotes the document, and a repeated key is refused in JSON as in TOML and
  YAML. A YAML plain scalar has its type before a setting is asked, so `n`, `yes` or `123` in a
  text setting needs quotes. New: `ai6::bootstrap::format::{parse, read}`.
- A Mission ID names its Operation and a number or the tracker's code, not a random one: `ai6-42`,
  `ai6-gh-63`, `ai6-AI6-64`, `ai6-backend-63`, `ai6-nightly-43`. It is chosen once, where the brief
  enters, and stays through a retry, a return to the queue, a resume and a restart. Numbers
  count per Operation across every Station and gateway on the Registry and are never reused. IDs
  already stored stay as they are. New: `MissionEntry`, `BriefStore::allot_mission_id`,
  `entered_mission_id` and `enter_brief`, `Brief::mission_id`, `SourceItem::code` and `code_tag`,
  `[registry.limits.briefs] mission_id_bytes`. Removed: `ReviewTarget::review_key`. A PostgreSQL
  Registry already in use needs two new tables.
- A run's Session record is `<mission>.<attempt>` (`ai6-42.1`), not a random ID; the provider's
  Session ID stays apart. A Mission shows a name beside its ID, an issue's title as data or a
  person's title, with a link to the issue, in Outer Office and `ai6ctl`, whose `missions` table
  gains a `NAME` column. Search matches the ID, the run and the name. New: `Brief::name`,
  `Mission::name`, `LaunchManifest::name`, `[registry.limits.sources] name_bytes`.
- **Security.** Moneypenny refuses to run on a Station that also runs Missions on its own host. They
  run as the same OS user as her harness, whose environment holds her tokens, and a throwaway process
  under one user read a planted value from another's environment on both Linux and Windows. Any job
  there is refused with that reason, and the Station says so when it starts. Run her on a Station
  without the `execution` role or a local Theater, or set `[assistant]
  allow_beside_local_missions = true`, which accepts it and is reported as a weakening. **A Station that
  runs both today stops serving her until you do one of those.**
- Moneypenny's conversations carry no exposure: it is for an Agent doing work, and a Mission's
  Session keeps it unchanged. **This weakens what protected you.** Nothing she reads marks her
  conversation, so text she reads can steer her with nothing to show it happened. Her memory
  commits at once with its diff in the chat, whatever she has read, so such text can persist into
  later conversations; the commit is still refused when a file changed on `main` since she read
  it. Her views, proposals, link cards and pages no longer say "Made after reading text from
  outside AI6", a page's bar no longer warns or names what she read, `frame = false` now applies
  to every page, and **Open Moneypenny's links at once** applies to every link. Your confirmation
  is the one control on what she does. It is tighter in one way: every Cable she sends or replies
  with now waits for your confirmation, whatever she has read, because a Cable reaches other
  people and Agents. Her tool results stay framed in `<ai6-data>`, green ink stays a person's, and
  a Cable from her exposes no Session
  ([what this gives up](https://jose-pr.github.io/ai6/assistant/#what-she-reads-and-what-that-gives-up)).
- Removed with it: `[assistant.gateway] exposed_sources` and `source_bytes`, `[assistant.limits]
  memory_import_depth`, `AssistantJob::exposed`, `AssistantPageFile::outside_text`,
  `CheckpointSpec::record`, `outside_tool`, `AssistantReach::scripts_reach_hosts`, the EXPOSED
  column of `ai6ctl pages list`, and `POST /v1/station/assistant/exposure`; a Station asks `GET
  /v1/station/assistant/cables` for the person's Cable permissions. A roster or database record
  that sets one of those settings is refused until it goes. Files already under
  `.moneypenny/outside-text/` in a person's repository are left there, unread.
- A Mission's handler holds its Session to the Agent's clearance. At `desk`, or a clearance the
  handler does not know: the `claude` handler offers reading, searching, editing inside the working
  directory and AI6's MCP servers, and no `Bash` or `PowerShell`; on a remote Theater, no
  `theater_run` or `theater_write`. The `codex` handler starts the thread with no command tool and
  file changes inside the working directory, after its tool check, which refuses a release that
  offers a command; Codex reads through commands, so that Session can read no file. The `acp` handler
  refuses to start it, because AI6 does not choose an external agent's tools, unless
  `unconfined_desk = true`, reported as a weakening. `field` and `00` keep what they had. Answer-only
  and assistant Sessions do not change. On `claude`, `allowed_tools` can still add a command at
  `desk`, reported as a weakening. See "Agents and clearance" in the guide.
- A resume carries the clearance the Agent works at then (`AgentResume::clearance`), so a lowered
  clearance reaches a harness at its next start or resume, and a resumed Session is offered what
  the new clearance allows. A harness that is already running keeps its tools until then.
- `ai6ctl mission` prints each Session's lifecycle reason, such as `permission-denied`.
- A Mission on the `claude` handler can edit files and run commands. It runs under `--permission-mode
  dontAsk` with an explicit list: reading and searching, editing inside the working directory,
  `Bash` and `PowerShell`, a checklist and AI6's MCP servers; `WebFetch`, `WebSearch`, sub-agents and
  other MCP servers stay out. Before this it could only read and call AI6's tools, unless the
  operator allowed more in the harness's user settings, and it still reported `done`. Green ink
  still decides each command. An Agent's `handler_settings` (`allowed_tools`, `denied_tools`) change
  the list, and a rule that adds to it is reported as a weakening (`agents_weakened`). A harness
  with `Bash` runs as the Theater's OS user and can read its own environment: isolate with a
  container Theater where that matters.
- An Agent's `handler_settings` go beside the `station` record's `[providers.<id>]` table for its
  handler, which they used to replace.
- A turn whose calls the Claude Code harness refused is reported on the Mission, also when it ends
  `done`: a `denied` event, `denied_tools` on the Mission, the lifecycle reason `permission-denied`,
  and a line in the report on its source issue unless the cover hides it.
- After a refused resume the gateway shows the Mission's own state. It used to show its Session
  `working`, while the Mission was blocked.
- CI's app jobs and the documentation build use the SDKs `tools/sdk/sdk.lock` names instead of
  floating ones: Flutter at a commit rather than `channel: main`, Python and the docs tooling
  hash-locked, PostgreSQL's image by digest. One Rust leg stays on floating stable.
- In Outer Office a name opens what it names, on every page: Operations, Missions, Sessions,
  Stations, Theaters, Agents, roles and pools, and Overview's counts open their page filtered to
  what they counted. Each page has one heading and a line on what it is for; an empty page says
  what to do first, with a link, and Missions offers **New Mission in …**. Timeline and Audit say
  actions in words, with the action's name on hover; demo words are the same everywhere; Station
  cards take a phone's width.
- A Missions route's `state`, in Outer Office and Moneypenny's `missions` tool, goes by a Mission's
  state, that of the Session updated last, so the Missions under a count on Overview or an
  Operation are the ones it counted; it used to keep a Mission with any Session in that state. The
  page's state chips count Missions too. The Sessions page still filters each Session by its own
  state. Outer Office used to pick that Session by event number, which is counted per Session, so a
  long failed attempt hid the newer retry after it.
- Outer Office's wallpapers are one drawing in each theme's colours, exact at any size and under
  a fifth of the bytes, and the hero picks its file by the box's physical size, decoding only what
  the box needs (`[art] max_width` in `OO.cfg`). Light and Classic gain a sharper paper hero. The
  wallpaper's label no longer clips: it is drawn whole beside the sign-in panel, or not at all.
- Outer Office's rail is organised by what a person is asking: Work, People and policy, Machines
  and Record, each group shown only when the person may see something in it. Narrow windows get
  icons with labels on hover, a phone a bottom bar with **More**. A search result opens what it
  names, not just its page, and `[pages] search` says how many it lists.
- Outer Office asks less of a slow link. The board reads what the page shown displays every three
  seconds, what only the bell and search need every `[refresh] slow`, and the person's profile
  every `[refresh] profile` (60 s), instead of everything every three seconds; while the tab cannot
  be seen it reads once every `[refresh] hidden` (60 s; 0 reads nothing), and the pages' own timers
  wait too.
- Outer Office says what a person may do in plain words by group (Missions, Sessions, Green ink,
  Agents, Pools, Cables, Audit, Access), with the action names on hover, on Operations, an
  Operation's summary and the operator menu.

### Fixed

- A Mission waiting to start whose brief was filed meanwhile looped in "did not start and will be
  tried again" for good, across restarts, with nothing able to stop it: it now reads the brief first
  and is dropped (`mission`, `dropped`); an operator's retry still runs. An Agent not posted to the
  Operation fails the Mission and its brief at once, naming it.
- A Sleeper's windows are no longer held as duplicates of each other for sharing its title; a
  person's brief with the same title is still a duplicate of an open window.
- `ai6 config rm secret NAME` counts only real references to a secret: a `secrets` list entry, a
  `secret` value and a pool account of its name that reads one. A secret named like a setting, such
  as `path`, is no longer refused because every Operation has a `path`.
- `ai6 config public` writes `[unex] public_origin`, where browsers reach the gateway, as the
  page's `[unex] url` when the host's file has one, and its `[unex] url` only otherwise: that is
  often a loopback address, which broke the page for every browser.
- A brief placement finds no place for now says why: the Station logs it and puts it on the
  Operation's timeline (`account`, `waiting`, with the brief and the reason) once per brief and
  reason, naming each Station, Theater and Agent ruled out. A brief pinned to Stations hears only
  about those, and about each pin that never checked in; a pinned brief was passed over in
  silence before.
- A harness its Agent's environment cannot find (no `PATH`, as with no `[loadout.<agent>] env`, or
  not on it) fails the Mission at its first start with that reason, which its brief's outcome
  carries, instead of retrying forever behind `cannot start "claude"`. The `Mission` record gains
  `failure`, the reason AI6 failed it without its Agent.
- `universal-exports` stops gracefully at SIGTERM on unix, as a service manager stops it, not
  only at Ctrl-C.
- The `acp` handler's default `limit_phrases` name the Grok CLI's out-of-credits words (`spending-limit`,
  `run out of credits`, `402 Payment Required`), and the ACP client now keeps the reason Grok puts in an
  object `data`, so such a turn stops as limited and its route is passed over.
- An ACP agent whose connection is lost is never taken for one at a usage limit, whatever it last
  wrote: its Session fails with how it ended.
- Output a bridge dropped while no Station was connected fails the turn, naming the lines and bytes
  lost, rather than leaving a silent gap.
- A Session whose agent said it started and left at once is no longer refused as never started: what
  it said is read before the lost connection is.
- The outbound screen refuses GitLab tokens (`glpat-`, `gldt-`, `glrt-` and the other `gl…-` families) in
  what an Agent posts or sends, as it already did GitHub's.

- A page Moneypenny publishes loads on the API's own origin. Its `frame-ancestors` carried the `/pages`
  path, which never matches a parent's origin, so a browser refused to show it. The guide now lists
  `/pages/` among the paths a reverse proxy passes to the gateway.
- A gateway's 429 through Claude Code (`API Error: Request rejected (429)`, `api_error_status`) is a
  limit, not a failed turn.
- A program the `pipe` terminal starts outlives the thread that asked for it. The Grok CLI asks to
  be signalled when the thread that started it ends, which ended Moneypenny's harness on Linux with
  "the agent closed its connection" as soon as her first prompt was sent.
- Moneypenny's resume gets her Agent's `handler_settings`: on the `acp` handler it failed for want
  of a `command`, and every message started afresh from the recap.
- A message or a Stop reaches her harness while the Station waits on its output, rather than when
  the harness next writes something or closes for being idle.
- An `acp` Session lost to its agent's death says how the process ended and what it last wrote.
- An interrupted turn on the `acp` handler ends as an interrupted turn. A turn the agent cancels
  by itself, as Grok does when a tool is refused, no longer leaves Moneypenny's answer waiting: the
  conversation says why and takes the next message.
- A restricted `acp` Session refuses every permission request but reading and the tools of its own
  MCP servers. It used to grant the kind `other`, which is how Grok reports `monitor`, a tool that
  runs any command.

- **Security.** An ACP permission request AI6 cannot decide is refused, not answered with an error: one
  that does not parse, a decision that cannot start or an answer that cannot be written now answers
  outcome `cancelled` with a `blocked` event saying why. The Claude ACP adapter 0.99.1 has been seen to
  go ahead with the tool on an error answer, in Manual mode (not checked by AI6 against that adapter).
- A person's confirmation of a Cable works after Moneypenny's harness has gone. A held Cable waits an
  hour and an idle harness closes after ten minutes, and its closing dropped what it held, so the
  confirmation failed; every Cable she sends is held now. The desk keeps what is held past the harness,
  a harness that starts again carries it on, and a confirmation that sends nothing says why. A Station
  restart still drops what is held.
- A lowered clearance reaches a running harness. A person lowering it, a quarantine taking back a
  raise, desk duty beginning or a retirement left the harness its tools until it next ended. It is now
  stopped at the Station's next check-in, the Mission `blocked` with reason `clearance-lowered` and an
  `agent.clearance.stop` audit record, and a resume goes on at the clearance the Agent has then. A
  harness a field runner kept is stopped as soon as a Station re-attaches to it: its Session record
  (`SessionLaunch::clearance`) now says what it was launched at. A failed Registry read stops nothing.
- A Codex thread in remote-hands mode no longer keeps a command tool on the Station. Its read-only
  sandbox left `exec_command` reading any file the Station's user can read on Linux (measured with
  Codex 0.164.0; on Windows such commands were refused by policy). `features.shell_tool=false` now
  takes it out, and what the handler's documentation said, that it could not be switched off, was wrong.
- The Stations guide said Stations speak `ai6-station/1` to each other. Nothing dials or listens on
  it: they coordinate through the Registry. `ai6 identity` and `ai6 peer` stay as they are.
- A terminal that reconnects replays from what it received. It started from, and followed, the board's
  sequence, so it could skip output the board had seen and it had not. A viewer whose position was
  trimmed from the gateway's history, or whose Session's sequence skips a number, is now told: DipTel
  gains `TerminalGap`, on a new channel 5 with `gap_frames` and `IncomingFrame::Gap`, which Universal
  Exports sends on attach and live, and Outer Office shows `[AI6: output is missing here]` there.
- Terminal output longer than the gateway takes in one frame arrives whole. `[publisher]
  terminal_bytes` defaulted to 1 MiB against the gateway's `frame_bytes` of 256 KiB, and the gateway's
  refusal ended publishing. It now defaults to 192 KiB, which with room for a frame's header is that
  256 KiB; registering a Session (`POST /v1/station/sessions`) answers `terminal_bytes`, what its
  frames may carry; the Station splits output to fit, and halves a frame the gateway still refuses.
- A Station keeps publishing through a gateway outage. One failed publication or one full queue used
  to end its publish thread until the Station restarted; a single `desk` Codex start could do it, its
  tool check's output filling the queue. Now it tries again with growing pauses (`[publisher]
  publish_retry_delay`, `retry_max_delay`), registers each live Session again when the gateway
  answers, and every `refresh_every` seconds for one that restarted during a quiet spell, with its
  brief and latest state, and goes on with its sequence. Output past `[publisher] queue` is dropped,
  oldest first; the Session's sequence skips a number there, a Session's latest state is never what
  goes, and `/internal/publisher` gains `lost_terminal_bytes`. Consecutive reads of a Session travel
  as one frame. Output past `pre_bind_terminal_bytes`, a Session changing its ID and a lock failure
  no longer stop publishing either. Failed input and control polls now back off too.
- **Security.** Codex's tool check no longer reaches a Session's viewers. `codex mcp list --json`
  prints each MCP server's environment values and `codex debug prompt-input` the thread's
  instructions, and both went through the terminal a Station publishes, so anyone with
  `session.read` on a `desk` Mission or an answer-only review on Codex could read them. Those
  commands now run through `AgentTerminal::spawn_private`, a new slot every implementer of the kind
  adds: only the handler reads its output. Treat a value an MCP server's environment held as read
  by those people if such Missions ran with a publisher.
- Resuming a Mission whose harness is still running no longer ends it. The old harness answers
  being stopped with the end of its turn, and that could fail the Mission with the new harness
  running, or refuse the resume. The old harness is now stopped once the new one has taken its
  place, and nothing it says after that counts. A Session that truly ends while its resume is
  under way refuses the resume (`409`), and the harness the resume started is stopped.
- A person stays signed in past the access token's hour. `POST /v1/auth/renew` moves the token's
  expiry on, up to `[gateway] session_max` (twelve hours) from signing in, with the same value, so
  her chat, her tools and a waiting proposal carry on. Outer Office renews `[refresh] renew_before`
  (ten minutes) ahead on its own timer, says once when the sign-in is about to end, and goes back
  to its last conversation after signing in again. `session_max = 0` turns renewal off
  ([Access and sign-in](https://jose-pr.github.io/ai6/access/#staying-signed-in)).
  (the Access and sign-in guide, "Staying signed in").
- Outer Office on the web stays signed in across a page reload. A browser's sign-in also gets an
  HttpOnly, `Secure`, `SameSite=Strict` cookie scoped to `/v1/auth`, which script on the page cannot
  read, and at startup the app asks the new `POST /v1/auth/resume` for a fresh token. The sign-in
  still ends `[gateway] session_max` after signing in, a resume cannot move that, and signing out ends
  the cookie and every token of that sign-in. This gives something up: someone with the browser open
  on that machine stays signed in until then, without a password. `[gateway] session_cookie = false`
  turns it off, and a reload signs in again. The desktop app, `ai6ctl` and API clients are unchanged.
  (the Access and sign-in guide, "Staying signed in").
- A long answer no longer loses Moneypenny's tools when her tool token's time passes: past it, the
  token of a running turn stays accepted while its Station is heard from within `answer_deadline`,
  and until the person stops it. Her Cable token follows the same rule.
- The access token's default and the ceiling of `ttl_seconds` are settings, `[gateway]
  access_token_ttl` and `access_token_max_ttl`, and a request may name a lifetime under a minute.
- A resume with no message of its own (a restarted Station's, or an operator's) tells the harness
  to carry on: Claude Code and Codex do nothing until they read a message, so the Mission sat
  `working` until it stalled. An interrupted turn that ends before the harness reported any
  Session is not left waiting for a resume that could never run.
- `ai6 runner connect` no longer waits for ever on a runner that accepts and stays silent: the
  `[runner]` setting `answer_wait` (10 s by default) bounds the read of its answer.
- A gated Codex thread's `apply_patch` no longer waits for a stall:
  `item/fileChange/requestApproval` is answered by the rule the Claude handler's gate keeps. An
  edit inside the working directory is accepted; a path outside it or a wider `grantRoot` is
  declined and the Agent told, since Codex applies an accepted patch wherever it points.
- A mirror is no duplicate of its own original, so a class authorisation `issue-create` can
  approve one; a second copy of the same issue still is.
- `own` means a comment AI6 wrote, decided by AI6's mark and never by its author, so one person's
  token works: that person's reply on a tracker is delivered like anyone's when `reply_authors` or
  the tracker's rules permit it. GitHub marks with its hidden comment; Jira with the comment
  entity property `dev.coqui.ai6`, set on every comment AI6 writes and read with
  `expand=properties`.
- A Source issue's labels no longer become a brief's required Agent tags, so anyone able to label
  an issue cannot fail its Mission, and AI6's own status labels cannot either. They stay readable
  to the Agent inside the fenced brief. A brief that never became a Mission reports that, not an
  empty Mission ID.
- A harness that reached no model no longer ends its Mission `done`: a Claude Code `result` with
  `is_error` or an `error_*` subtype is a failed turn, whatever its subtype says. Under strict
  exposure a Session keeps the credential its harness reaches its model with (its pool account, or
  a loadout secret in a provider credential variable), so a Source Mission can run; every other
  secret stays withheld.
- A stalled Mission can be resumed: the stall closes its harness and keeps its safe house, which
  is finished when the Mission reaches a final state, also when that is a cancel with no live
  Session. A refused resume says why: the Station logs the cause, and the operator's answer
  carries the provider's first line unless it holds something shaped like a secret.
- Interrupting a Mission leaves it `blocked` however the harness reports the end of the turn:
  Claude Code answers an interrupt with a result, which ended the Mission `done`. The Mission is
  blocked before the harness is told, with reason `interrupted`; the end of that turn closes the
  harness, and its Watchdog waits for the operator. Ctrl-C in a Session view does the same.
- A Claude Mission can be resumed: a resume no longer demands the provider Session ID before the
  harness's stream reports it, which Claude Code does only after reading a message. The ID is
  checked when it appears; a harness that resumed another Session is stopped and its Mission stays
  blocked, with reason `resume-refused`, nothing recorded.
- A Claude Mission can call its AI6 tools: the handler allows exactly the `ai6-cables` and
  `ai6-theater` servers with `--allowedTools`. Under `-p` Claude Code denied them, and the Mission
  went on to end `done` having done nothing.
- A Claude Mission's AI6 tools work from its first Session: the Cable endpoint is bound when the
  Session ID first appears in the harness's stream, and the ACP facade passes that ID on with the
  event that reported it. Until then every issue, Cable and green ink tool answered "Cable
  identity is unavailable".
- With `assistant = false` Outer Office no longer offers Moneypenny. `GET /v1/user/profile` says
  whether the gateway serves her (`moneypenny`); off, the app shows no card, button or chat, and
  Settings says so. On, she greets only once her socket is ready, and a socket that fails, closes
  or stays silent past `[chat] connect_timeout` shows **Try again** instead of an endless
  "Connecting…" and an uncaught exception.

### Added
- Outer Office has a **Quartermaster** group in its rail (one `OoRailGroup` entry) holding **Loadouts**, **Overlays**, **MCP Servers** and the Account Pools page, which moved out of People and policy. Each page lists its records with Add, Edit and Remove through the roster's record editor (a form from `record_forms.json`, no second one), at `#/loadouts`, `#/overlays` and `#/mcp_servers`, each taking `key`. A loadout shows its sandbox, MCP servers, overlays and secret names; an overlay its source or path, pin, the loadouts and Operations that issue it and, from each Station's check-in (`GET /v1/user/overlays`), the digest, skills and what it holds; an MCP server its command, the loadouts that issue it and a **List tools** button (`POST /v1/user/mcp/{name}/tools`) that draws the tools a Station lists, as plain text, or the reason it could not. The pages read through a small interface (`lib/quartermaster/quartermaster_api.dart`) and the web build does all of it. Moneypenny's `navigate` takes the three new pages.


- **Compartments: need-to-know access across Operations.** Clearance stays how far an Agent may act
  in its own work; a compartment says what one may know of, and say to, other Operations' work. It
  names what it grants (`mission.status`, `mission.read`, `product.read`, `cable.send`, `cable.read`,
  `mission.propose`; anything else is refused), what it covers (Operations, with what is under them
  unless `propagate = false`, or single Missions) and who is read in (`person:`, `group:`, `account:`,
  `operation:`, `mission:`, `agent:`). The record is the new `compartment` family, global, with a
  `min_clearance` and limits that each take `none`; looser than the default is a weakening. Every read
  and every Cable asks the provider what is granted at that moment, so a removed grant holds from the
  next call; a record that cannot be read grants nothing, and a provider that cannot be read refuses.
  Every crossing is written to the audit log before it returns, and a failed write refuses it.
- An Agent holding a compartment has `compartments`, `missions_in`, `mission_brief` and
  `mission_products` on its Session's MCP server. A brief or a product marks the Session
  `product:<operation>`. `propose_mission` takes `operation`, needing `mission.propose` there and
  clearance `00`; the proposal is untrusted intake in the target, exposed `brief:compartment`.
- Cable scope `compartment`, with its own fan-out and buckets across Stations, and replies that stay on
  the grant that opened the conversation. `discover_agents` shows Agents reached through a compartment
  by codename, Operation and Mission only.
- People: a compartment adds to the access policy for `mission.status`, `mission.read`, `product.read`,
  `cable.send` and `cable.read`, and nothing else. New actions `compartment.read`, `compartment.manage`,
  `compartment.cover` (an Operation's consent to be covered, not delegable by default), `mission.status`
  and `product.read`; routes `/v1/user/compartments`, `/v1/missions/{id}/products` and
  `/v1/missions?compartment=K`; `[gateway] compartment_audit`; `ai6ctl compartments` and `ai6ctl
  missions products`; a Compartments page in Outer Office, a chip on an Operation and a Missions filter;
  Moneypenny's `compartments` tool.
- A PostgreSQL configuration provider needs the new table `ai6_config_compartment` before the new
  binaries start: `CREATE TABLE ai6_config_compartment (scope TEXT NOT NULL DEFAULT '', key TEXT NOT
  NULL, definition TEXT NOT NULL, revision BIGINT NOT NULL, PRIMARY KEY (scope, key))`, as role `ai6`.

- `tools/sdk/`: `sdk.lock` names every SDK a build needs at exact versions, `bootstrap.sh` and
  `bootstrap.ps1` install them under one directory, verified, without touching the system or the
  shell profile, and `check_lock.py` holds the lock to the repository.
- Outer Office has a Linux runner. Linux, Windows and the web are its supported targets.
- Forms in Outer Office for adding, editing and removing Operations, Agents, Agent roles, cover
  policies and Moneypenny's settings, in place of the JSON box. Each form comes from the record's
  own type: `#[derive(ToValue, FromValue, Schema, Form)]` declares every field's title, words,
  default, choices and section once, and `GET /v1/user/roster/{kind}/schema` serves the schema and
  form to anyone with `roster.read`. Fields that name another record offer it, handlers and
  Stations come from what Stations report, what is rarely changed is folded, a refusal shows on the
  field it names, and a removal first says what names the record. **Add** and edit controls are on
  the Operations and Agents pages too. Rows show a summary in the fields' titles; a read-only "As
  configuration" view stays for copying ([Operations](https://jose-pr.github.io/ai6/operations/)).
- `If-Match` on `PUT` and `DELETE /v1/user/roster/{kind}/{key}`: the `revision` each record now
  carries, or `0` for one that must be new. A record changed since it was read answers `409` with
  `changed` and changes nothing; the app offers to reload. A write without it replaces what is
  there, as before.
- `handlers` on each Station of `GET /v1/stations`: the Agent handlers it reported at check-in.
- Records are read through Guatiao's value: a stored definition or a file becomes a value at the
  format boundary and the type comes from that (`FromValue`), so a refusal names the key in
  Guatiao's words, never the value. What is stored does not change. `RosterSettings` and
  `RosterBuilder::max_operation_depth` take a `Limit` and `WatchdogOverrides` holds `Seconds`.

- Outer Office signs in with a name and password on the web as on desktop, on a page of its own
  with the wordmark over the theme's wallpaper. A wrong password, the login limit's `429` (its
  `Retry-After` counts down and holds **Continue**), a refused origin and an unreachable gateway
  each say what happened. An organization proxy that vouches for the person keeps its button. The
  token still lives only in memory. The new `GET /v1/auth/methods`, which needs no token, says
  what `POST /v1/auth/login` accepts ([Access and
  sign-in](https://jose-pr.github.io/ai6/access/#signing-in-from-a-browser), with what a reverse
  proxy must pass).
- `[unex] ca_file` in `ai6.cfg` and `ai6ctl --ca-file` (`UNEX_CA_FILE`): a PEM file of certificate
  authorities trusted for Universal Exports besides the public roots, on every Station and
  `ai6ctl` request to it. A file that cannot be read or holds no certificate is refused at start,
  naming the path; a set `ca_file` is reported as a weakening
  ([Configuration](https://jose-pr.github.io/ai6/configuration/)).
- Moneypenny publishes pages: `publish_page` (a dashboard that reads live data through
  feeds, a report, or one file; from `personal/` or `scratch/` through the Station, or inline
  text), `unpublish_page` and `pages`. Universal Exports keeps them (`unex.cfg` `[pages]`,
  quotas and options in the roster's `[assistant.pages]`), expires them after a day unless
  the person remembers one, and serves each through a capability link under a CSP `sandbox`
  (an opaque origin: no cookie, storage or `/v1` of its host), optionally on an origin of its
  own, in a frame under a classification bar naming what she read. Only the person, and whom
  they share it with, opens a page; feeds run with the viewer's own permissions. Her conversation now lists what exposed
  it, and the Station names the web tool and host instead of `tool:outside-text`. Outer
  Office shows each page as a card (kind, size, expiry or Remembered, what she read, its
  feeds) whose Open launches it outside the app, with a menu to open it with the network
  off, remember, forget, share or delete it, and **Her pages** in her chat's menu lists the
  person's pages and those shared with them; `ai6ctl pages list | open | remember | forget |
  share | rm` does the same. A person shares their page (`PUT /v1/user/pages/{id}/shares`)
  with `person:`, `group:` and `account:` subjects, a compartment they are read into or an
  Operation where they hold `mission.read`, audited as `moneypenny.page.shared`; each viewer's
  feeds run with that viewer's permissions, a viewer no share names any longer loses the link
  at once, and `[assistant.pages] sharing = false` turns sharing off and shares grant nothing.
  A page is private: its address, `{pages base}/p/{id}/`, opens by itself (a bookmark, a
  reload, a new tab, another device), and every request under it names its viewer and checks
  the page for them: by the page authenticator (the `unex` record's `page_authenticator`, such
  as `coqui_access_mtls` on the gateway's own TLS, `[unex.tls]`, or `coqui_access_proxy`
  behind a front door), else by the page cookie a sign-in in a browser sets (`ai6_pages`,
  `HttpOnly`, `Secure`, `SameSite=None`, `Path=/pages/`, checked against the sign-in each
  request, ended by signing out). Neither counts under `/v1`. Anyone else gets what an unknown
  page gets (404), an ended sign-in is told it is signed out (403), and the page's files and
  feeds also need the view token the frame names for its viewer. A browser with no page cookie
  gets one by a hand-off: the desktop app, `ai6ctl` and the web app where pages have their own
  origin open an address with a single-use token (`POST /v1/user/pages/{id}/open`,
  `[assistant.pages] handoff_ttl`, `handoffs`), which sets the cookie and redirects to the clean
  address; both are audited. The link to
  send someone is the app's, `#/pages?page_id=ID`, which opens Her pages at that page after
  sign-in. A person may give a page a public link (`PUT /v1/user/pages/{id}/public`, the card's
  menu, `ai6ctl pages public`), which needs no sign-in, serves no feeds, lasts until turned off
  and is audited as `moneypenny.page.public`; `[assistant.pages] public = false` stops them, and
  a gateway serving pages on the API's own origin reports allowed public links as a weakening.
  A script in a file at the top of a dashboard reads a feed as `data/NAME`, and a bundle with a
  top-level `data/` directory is refused.
  `frame = false` drops only the bar: the page stays in the gateway's frame
  ([Moneypenny](https://jose-pr.github.io/ai6/assistant/)).
- Moneypenny's proposals show what they rest on and what they touch. A proposal records the
  read tools she called since the person's last message (each with its identifier arguments
  only), the conversation's exposure and what exposed it (`exposed_by`, `tool:NAME` or the
  Station's source as given), and the link of the page it changes (`opens`). The card reads
  "Proposal · needs ACTION on SCOPE", lists "Based on" her reads, offers an "Affects" chip
  that only opens the page, says how it stands in words with icons, answers Confirm once,
  and reads "Outcome unknown, check the page" after thirty seconds of applying. Every kind of
  chat entry has an icon and a semantics label from one table
  ([Moneypenny](https://jose-pr.github.io/ai6/assistant/)).
- Outer Office says how current and how complete what it shows is. Each source of the board
  (Stations, Sessions, Missions, held briefs, green ink, Mission proposals, timeline) settles
  on its own: a failed read keeps the last data and says "Last updated", a 403 hides it, a
  401 signs out and clears everything, and a strip appears only while the gateway is
  unreachable. Overview and the bell say nothing needs the person only when every attention
  source was read, and now include green ink requests and Mission proposals waiting, each
  opening its own request. A control the person asked for is sending, accepted, applied,
  refused or an outcome unknown, disables its Mission's menu while open, and lists under
  **Your requests** with **Check again**, which never posts twice. Times are relative with
  the exact local time on hover; search says it covers what loaded and opens with Ctrl+K.
- Outer Office's Missions page is a queue and its Mission, Station and Operation routes open
  detail views over what the board already holds. Rows say state, place and age (relative
  times with the exact local time on hover), sorted newest update first by default with ties
  in Operation and Mission order; the `queued` filter counts held briefs and Mission proposals
  with links to Briefings; **Mission details** shows every attempt with Station and Theater
  links and, for a queued Mission, where its Operation's placement stands; a Station shows
  Online or Dark, its last check-in, resources as sampled (or **Not reported**) and the
  Sessions running there; an Operation shows its access, Missions by state and recent
  activity ([Outer Office](https://github.com/jose-pr/ai6/blob/main/clients/outer-office/README.md)).
- A field runner speaks the Agent Client Protocol instead of its HTTP API: a Station connects
  over the loopback port, or through `ai6 runner connect` on a terminal its transport opens,
  attaches to a Session with `session/load` (the runner replays what the Station missed), and a
  newer connection takes a Session over from an older one. `ai6 runner call` and the HTTP
  routes are gone; the runner's `url` in `runner.json` is now `address`. The Theater `runner`
  settings gain `connect_timeout_ms`, `initialize_timeout_ms` and `request_timeout_ms`; the
  `station` record's `[runner]` table gains `pump_poll`, `feed_poll` and `replay_batch` (which
  replaces `page`), renames `call_margin` to `start_margin`, and loses `max_wait` and
  `call_output_bytes`, which only the HTTP API had a use for.
- The `acp` handler (`ai6-agent-acp`): any Agent Client Protocol agent (the Claude and Codex
  adapters, `gemini --acp`) is an Agent's handler, started with the Session's full
  environment and judged by the green-ink gate. Configured by the Agent's `handler_settings`
  (`command`, `args`, `env`, `meta`, option ids and timeouts).
- An Agent's `handler_settings` table configures its handler provider (the provider validates
  it). Operator terminal input to a Claude or Codex Session, which speak JSON on plain pipes,
  is no longer written to the harness's input: typed lines become messages and Ctrl-C
  interrupts.
- The Agent Client Protocol (ACP) wire in `ai6` (feature `acp`, part of `daemon`):
  `AcpSession` drives any ACP agent as an `AgentSession`, and `AcpFacade` serves any
  `AgentHandler` as an ACP agent, with AI6's environment, model, effort, policy and events
  carried in `_meta["dev.coqui.ai6/launch"]` and `_ai6/event`.
- Built-in access roles. The gateway's people roles are now `chief`, `controller`, `operator` and
  `auditor`: `chief` holds every action, is computed and never stored, and is named only in the
  top-level `chief` list (and `unex.cfg`), which no stored rule shadows; the other three are
  ordinary roles a first start seeds. New actions `access.read`, `access.manage` and
  `account.manage`; a role bound at an Operation grants only the actions that mean something
  there (`OPERATION_ACTIONS`). A change is guarded: an editor adds only what they hold, only a
  chief changes the chief list, and the last chief cannot be removed. `ai6::access_from_toml`
  returns an `EffectiveAccess` (the tiers evaluated together, with `explain`), replacing the
  bare `RoleAuthorizer`.
- Operation roles. An Operation has its own access policy, the `operation_access` record: roles
  and rules that only add to the global policy, hold only Operation actions within the global
  `delegable` cap (every Operation action but `access.manage` and `approval.class` by
  default), and bind only at the Operation or one under it. Whoever
  holds `access.manage` there manages them and can hand out only what they hold, down the
  Operations a grant reaches. A rule the tree or the cap leaves without effect is listed as
  orphaned and the rest of the record stays in force.
- Access administration through Universal Exports. A first start with user access seeds the
  `controller`, `operator` and `auditor` roles (audited `access.seeded`); `unex.cfg [access] chief`
  names subjects that are always chief. `GET/PUT /v1/user/access` (roles, rules, the delegation
  cap, the chief list, `check`) and `/v1/user/operations/{id}/access` change the policy under an
  `If-Match` revision and the no-escalation guard, audited; `/v1/user/accounts` makes, disables and
  resets accounts (a password is shown once, never audited), with the `unex` record's `accounts`
  provider. Moneypenny reads with `access` and proposes with `propose_access_change` and
  `propose_account_change`; a reset password reaches only the app. `ConfigProvider::put_if` stores
  a record only when it is the one the writer read. `[text] access_name_bytes` in the `unex`
  record (128 by default) bounds a role name, an Operation ID or an account name in these routes.
- `ai6ctl access` (show, role set and remove, rules export and import, delegable, chief, check)
  and `ai6ctl accounts` (list, create, disable, enable, groups, reset-password), and an Access
  page in Outer Office: roles with a switch per action greyed where you could not give it, the
  ordered rules, the cap, accounts and a Check, for the global policy and for one Operation.
- The issue policy and a tracker instance's settings are declared once, on their structs, with a
  title and a description on each key; the tables in the Operations guide are generated from them
  and a test fails when they differ. The GitHub provider asks for REST API `2026-03-10`, whose
  issue creation carries no deprecation; `2022-11-28` sunsets on 2028-03-10.
- Trackers: a second Guatiao kind (`ai6_tracker`) the `github` and `jira` providers serve
  beside `ai6_source`, built from the same `sources.<name>` table and token. A Tracker reads
  an issue, lists the replies that may answer a question, posts and edits a comment, changes
  labels, assignees, state or a workflow transition, creates an issue (a child under a
  parent) and links issues; what an instance can do is discovered, and a call it cannot make
  fails naming what it can. An instance is named by its key under `sources`, `provider`
  picks the provider (default: the key), and `intake = false` keeps it out of polling. A
  Mission's outcome is a comment plus the instance's `status_labels` and `status_transitions`
  entry for it, replacing `done_label`, `failed_label`, `done_transition` and
  `failed_transition`; `Source::report` and `CxReport` are removed. Jira Cloud text takes
  headings, lists, code blocks and links.
- Linked issues and the outbox. A Mission that starts from an issue is linked to it (a
  Registry record on the file and SQL Registries; a link names a tracker instance and an item
  and how the issue relates to the Mission), and AI6 keeps the issue current: by default one
  status comment edited in place as the Mission works, waits or pauses, the instance's status
  labels and transitions, and the report as a new comment. Every write to a tracker is an
  outbox entry that only the Headquarters Station sends, fenced by the election term, audited,
  rate limited, retried with a doubling delay, and settled once across a Headquarters change.
  `[operation.ID.issues]` sets how much is written and its bounds; looser values are reported
  at start and at check-in. `CableStore::take_cable_quotas` is renamed `take_quotas`.
- Agents split work across trackers: `issue_create`, `issue_split` and `issue_mirror` ask for
  issues a person approves, or a class authorisation `issue-create` for an unexposed Session with
  no findings, or none under `create = "direct"`, a reported weakening. Children go under their
  parent where the tracker can; a mirror lists what it cannot carry and leads the original to the
  copy. A created issue never starts work: intake labels are stripped, and only an approval with
  `mark_ready`, which also needs `mission.create`, adds them. Caps per Mission and per day and the
  depth of a split are refused at the call
  ([Linked issues](https://jose-pr.github.io/ai6/missions/#linked-issues)).
- People work a Mission's issues: `issue.link`, `issue.comment`, `issue.update` and `issue.create`,
  seeded on controller and operator and delegable, with routes under
  `/v1/user/operations/{op}/missions/{mission}/issues`, `/v1/user/operations/{op}/issues` and
  `/v1/user/operations/{op}/issue-proposals`, `ai6ctl mission issues`, `ai6ctl issues` and
  `ai6ctl issue-proposals`, Moneypenny's `issue_proposals` and `propose_issue_*`, and Outer Office's
  Linked issues on Mission detail. A person's comment carries their name in a footer, and on an
  issue with an open question it answers it as an operator's text. A PostgreSQL Registry needs the
  new `ai6_issue_*` tables and `ai6_mission_issues` from `schema/postgres.sql`, created as role `ai6`
  with every Station and gateway stopped.
- Agents work their issues. A Mission linked to issues gives its Agent `issues`, `issue_read`,
  `issue_comment`, `issue_request_info`, `issue_update` and `issue_link` on its Session endpoint:
  comment on the source, a related issue a person accepted and the children it created, ask a
  question (the Mission blocks with reason `issue` until a permitted reply, an expiry that resumes,
  fails or keeps waiting, or a withdrawal), and change labels within the instance's `agent_labels`.
  Closing, reopening, assigning and an unlisted transition wait for green ink (`issue-close`,
  `issue-assign`); an exposed Session's post outside its own issue waits too (`issue-comment`,
  exposure restriction `issues`). Everything an Agent writes is checked first for secret values,
  credential shapes, invisible characters and links to other hosts. The Headquarters Station reads
  comments; replies from the issue's author or reporter, a maintainer or a listed login reach the
  Session as fenced untrusted text and mark it exposed (`issue:TRACKER`).
- Operations nest ([Subordinate Operations](https://jose-pr.github.io/ai6/operations/#subordinate-operations)).
  An Operation's `parent` names another Operation; a child layers its keys over its
  ancestors' (tables merge, scalars replace, the nearest wins; `inherit = false` opts out), a
  rule, pool glob or Cable grant on a parent reaches the Operations under it
  (`propagate = false` on a rule stops that), and a missing parent or a cycle refuses the
  roster. `max_operation_depth` bounds the depth (default 64). Universal Exports lists
  Missions by subtree and serves an Operation's effective policy and where each key comes
  from; `ai6ctl operations` and Outer Office show the tree.
- Every limit, pace and size the code fixed is a setting, its default the value it had, and
  a bound can be taken away where a bound makes sense (`null`, or `"none"` in TOML) with the
  loosened ones reported as weakenings. Bootstrap files hold what starting needs: the
  Registry's and the configuration provider's limits (`[registry.limits.*]`, `[provider]`) and
  `unex.cfg`'s `proxy_secret_min_bytes`. The `station` record gains `[scheduler]`, `[publisher]`,
  `[sources]`, `[transports]`, `[recovery]`, `[vetting]`, `[accounts]`, `[approvals]`,
  `[harness]`, `[provision]`, `[secrets]`, `[terminal_output]`, `[green_ink]`, `[detached]`,
  `[runner]`, `[audit]`, `[theaters]`, `[theater_tools]` and `[head_of_station]`, and
  `[providers.<id>]` tables that configure the handlers, terminals, safe houses and `local`
  transport it builds; the `assistant` record gains `[limits]`, `[desk]` and `[gateway]`; the
  `cables` record its body size and lifetimes; the `unex` record `[gateway]`, `[controls]`,
  `[timeline]`, `[login]`, `[text]` and `provider_config_depth`. Providers take their own
  bounds as config keys (`claude`, `codex`, `pipe`, `pty`, `git`, `copy`, the transports, the
  GitHub and Jira Sources and the ephemeral container provider), `OO.cfg` gains `[refresh]`,
  `[controls]`, `[pages]`, `[terminal]` and `[limits]`, and `ai6ctl` takes `--timeout` and
  `--poll-interval`. The ceilings and floors that refused a value as too loose or too tight are
  gone (a minimum clone timeout and secret lease, the secret broker's one-hour ceiling, the
  Source poll minimum, the gateway's 1 MiB frame and 300 second TTL ceilings, and the like);
  only nonsense, such as a zero where nothing could pass, is refused. The public constants that
  became settings are removed (`STDERR_TAIL_BYTES`, `MIN_PROXY_SECRET_LEN`,
  `DEFAULT_TIMELINE_PAGE`, `MAX_TIMELINE_PAGE` and others), `run_process` takes the reader grace
  and `with_proxy_secret` the least size. The wire contract's frame sizes (`ai6-diptel`) stay
  fixed, since the Dart client shares them. See
  [Configuration](https://jose-pr.github.io/ai6/configuration/).
- Configuration moved to bootstrap files and a configuration provider
  ([Configuration](https://jose-pr.github.io/ai6/configuration/)). A Station and the `ai6`
  command read `ai6.cfg`, Universal Exports `unex.cfg`, and Outer Office `OO.cfg`, each found
  by `--config`, a variable (`AI6_CONFIG`, `UNEX_CONFIG`, `OO_CONFIG`) or the user's then the
  system's configuration directory, holding only what starting needs: locations, listeners,
  directories, and secrets as references to a file, a variable or an inline value (the last
  two reported as weakenings). Everything else is a record in one provider every Station reads:
  a directory of family files in TOML, JSON or YAML (`FileProvider`) or SQLite and PostgreSQL
  tables (`SqlProvider`), each record global or one Station's own: Operations, Agents, roles,
  covers, Moneypenny's settings, Theaters, loadouts and pools, Cables, provider pins, the
  Station's runtime settings, its TLS policy (`tls`, reported at check-in as `tls_weakened`),
  and Universal Exports' sign-in and role policy (`unex`, `access`). `ai6 config
  path|show|import|export` read and write them. `ConfigSource`, `TomlConfigDir`,
  `SqlConfigSource` and `MemoryConfigSource` became `ConfigProvider`, `FileProvider`,
  `SqlProvider` and `MemoryProvider`; a singleton record is keyed `settings`.
  Removed: the flags `--config-dir`, `--config-poll`, `--headquarters-lease`,
  `--max-concurrent-missions`, the watchdog flags, `--role`, `--label`, `--terminal`,
  `--resources-every`, `--safe-house-cache`, `--safe-house-cache-age` and `--plugin-pins` of
  `ai6 serve` (the roster's `--config` is now `--provider`); `--port`, `--roster`,
  `--plugin-pins`, the sign-in, login-limit, access-cache and assistant flags of
  `universal-exports`; the runner's `--plugin-pins` (now `--pins`); the variables `AI6_HOME`,
  `AI6_STATE`, `AI6_REGISTRY`, `AI6_CONFIG_DIR`, `AI6_STATION_ID`, `AI6_CONFIG_PASSWORD`,
  `AI6_REGISTRY_PASSWORD`, `AI6_ACCESS_TOKEN` (now `UNEX_ACCESS_TOKEN`) and every
  `AI6_EXPORTS_*` (`ai6ctl` reads `UNEX_URL`, else `ai6.cfg`'s `[unex] url`); `password_file=`
  in SQL locations; a pin set's `profile`, which is each host's own `[plugins] profile`.
- The Station API asks every `/internal` request for `Authorization: Bearer TOKEN`, the token
  in `api-token` under the Station's state directory, made on first start; `/healthz` stays
  open. Universal Exports accepts an identity its reverse proxy asserts only with
  `X-AI6-Proxy-Secret` equal to `AI6_EXPORTS_PROXY_SECRET` (required with
  `AI6_EXPORTS_PROXY_USER_HEADER`, at least 32 characters).
- `assistant.denied_networks` (and in group and person tables, which only add to it): the
  categories `loopback`, `private`, `link-local` and `metadata`, networks, addresses and host
  names Moneypenny's web tools and scripts may not reach. Empty by default: `open` reaches
  everything the Station reaches, the Station itself included. Her WebFetch gate checks a name
  by every address it resolves to.
- Her scripts read only what an interpreter needs (not `/etc`, `/opt` or `/dev` whole), each
  interpreter's install directory, and never AI6's state directory or the Station's own program,
  under Claude Code and Codex alike.
- The `pipe` terminal keeps a program's standard error on its own pipe by default
  (`stderr = "tail"`) and adds only its last lines after the output ends; it starts the program
  alone (its own session, no inherited descriptor or handle) and kills processes that left its
  process group.

- Universal Exports keeps its Directory's lookups and a plugin Authorizer's decisions for a
  few seconds (coqui-access-kit's `Cached`; `AI6_EXPORTS_ACCESS_CACHE_TTL` 5 s,
  `AI6_EXPORTS_ACCESS_CACHE_NEGATIVE_TTL` 1 s, `AI6_EXPORTS_ACCESS_CACHE_ENTRIES` 10 000, `0`
  turning one off), and reports a longer lifetime at start. `Plugins::cached_directory` and
  `cached_authorizer` load a provider that way.
- Outer Office (short name OO) is the Flutter desktop and web operator app, in
  `clients/outer-office` (Dart package `outer_office`); Moneypenny is the AI assistant
  inside it. Its build defines are `OO_API` and `OO_DEMO`.
- Outer Office takes the design kit's look: six themes (Night Ops, the default, Black Ops,
  Dusk, Classic, Light, Red File) or the system setting, chosen by sight (a miniature of
  each theme with its name, character and a check mark) from the top bar's gear or the
  operator menu and stored as `oo.theme`, with every text colour at WCAG AA where it is
  drawn (panels over art included), a chart palette per theme that stays apart for
  colour-blind readers, the system's reduced motion honoured and its high contrast
  dropping every glow, gradient and picture; pale cartographic hero art for Light and
  Classic; accent edges and glow only on the selection and the primary action; the
  **Wallpaper** switch (`oo.backdrop`) for the art behind sign-in, the Overview hero and
  empty pages; the kit's icons; and a rail of twelve pages
  (new Overview, Operations and Sessions pages; Agents, Green Ink, Briefings and Roster take
  Administration's tabs; Theaters, settings and placement are tabs of Stations) that has
  labels from 1200 px, is compact from 900 px and sits behind a menu button below that.
  It opens on Overview, whose attention list includes the briefs vetting holds, read with
  the board from each Operation where the person has `mission.create`.
- Outer Office pages are routes: a closed set of pages, each with typed optional filters
  (`app:/missions?operation_id=G&state=failed`), the same in Moneypenny's links, the page
  context sent with each message and web URLs (`#/missions?operation_id=G&state=failed`).
  Every filter shows as a removable chip with **Clear filters**; a page change is a browser
  history entry and a filter change replaces it; **Copy link** copies the page's web link;
  a URL that is not a route opens Overview and says so. Universal Exports and the app parse
  routes alike, tested on one fixture. The old `app:/missions/OP/ID`, `app:/stations/ID` and
  `app:/theaters/ID` links are refused, and a Moneypenny message carries `route` (the
  route's JSON form) instead of `page`. Every column of the Sessions table sorts through
  the route. Board Sessions (`/v1/board`) carry `station_id`, from their Registry record, and
  `agent`, from their Mission's brief, which the Station and Agent filters read. A route's
  `text` filter is at most 128 bytes by default: the `unex` record's `route_text_bytes` and
  `OO.cfg`'s `[routes] text_bytes` set it.
- Outer Office makes no request outside its own origin by default: it bundles Roboto and
  its icons, and the web build loads CanvasKit from `canvaskit/` and fallback fonts from
  `assets/fonts/fallback/`. `[assets] cdn = "fonts"` or `"all"` in the `OO.cfg` beside
  `index.html` opts in to Google Fonts, or to it and Flutter's CDN for the engine.
- Moneypenny's chat in Outer Office moves like an editor's chat view: hidden behind the
  top-bar button (with a dot when she answered or proposed something meanwhile); docked
  beside the page from 1200 px, resizable from 320 to 720 px by its drag handle or the arrow
  keys, a modal sheet from 900 px and full screen below; expanded into the centre, the rail
  kept and the page left as it was; or, on desktop, in her own window. Ctrl+Alt+I (⌃⌘I on
  macOS) opens, focuses or hides it, Ctrl+Alt+Shift+I expands it, Ctrl+Alt+O pops it out or
  brings it back, Esc steps back; Enter sends and Shift+Enter starts a new line. Each
  person's layout and width are kept on each device as `oo.chat.<person>`. `OO.cfg`'s
  `[chat]` sets its sizes (the docked width and its limits, the arrow-key step, the page's
  minimum beside it, the expanded text column, her window's size) and transition time.
  Overview, Sessions and Missions lay out by the width the page has, so a docked chat never
  squeezes them. In the demo (`OO_DEMO=true`) she answers from a scripted sample
  conversation, labelled as such, with no network and no effect.
- The Outer Office web build serves the Noto fallback fonts itself (727 files, 34.4 MiB,
  OFL-1.1), so text in other scripts and emoji render with no outside request;
  `tool/cdn_files.dart fill` puts them in after `flutter build web`, from the `deps`
  branch's `cdn/` or downloaded, each checked against `tool/cdn_files.json`. The bootstrap
  passes its configuration to `initializeEngine`, without which the engine fetched
  fallback fonts from Google Fonts even under the default.
- Moneypenny's views gain stacked bar and pie charts, a `schedule` of bars over time, a
  `graph` of nodes and edges (layered or a tree) and `svg` drawings. Universal Exports admits
  only an allow-list of SVG drawing elements and presentation attributes, refuses anything
  else with the reason (script, style, event attributes, `href`, images, `use`, animation,
  filters, DOCTYPEs and entities) and keeps the drawing written out again; the app draws it
  with `flutter_svg` and loads nothing. Charts are drawn with `fl_chart`, graphs with the
  app's own layered layout. Every chart, schedule and graph has **Show as table**. A view
  built in a conversation that read outside text carries `exposed: true`, and the app frames
  it with a warning. Her `missions` tool takes the Missions page's filters (state, Station,
  Agent, text) and filters as the page does; the gateway's route code and the app's
  `routeMissions` are held to one shared fixture. The bounds of her views are settings,
  `[assistant.views]` (`AssistantViewLimits`, `AssistantSettings::views`, `ViewLimits`,
  `AssistantConfig::with_view_limits`), sent to the app with each conversation.
- Moneypenny points to pages: her `navigate` tool (`{"to": ROUTE, "label": TEXT}`) offers an
  app route, checked as every route is, with a label of at most `[assistant.views]
  navigate_label_bytes` (120 by default), as a `navigation` entry the app shows as a card with
  the page and its filters as chips and **Open**. Opening only reads and is not audited; it
  is a browser history entry, docks an expanded chat and marks the page **Opened by
  Moneypenny**, as her links do. A per-person choice in her menu, **Open Moneypenny's links
  at once** (`oo.chat.<person>.follow`, off by default), opens a card as it arrives, never
  one offered after she read outside text or while a dialog covers the page. Her
  instructions say to offer the route of the records she summarises and to say when a tool
  cut what she read; her `audit` tool takes an Operation or a Station as the Audit page does.
- Moneypenny runs on Codex with scripts and her workspace. With interpreters, the Codex
  handler admits Codex's code-mode tools (`functions.exec`, `functions.wait`) inside Codex's
  own sandbox, a permission profile (`ai6_assistant`) that denies the filesystem but the
  platform's paths, her working directory (read) and `personal/` and `scratch/` (write), with
  only the script environment kept (`ai6::SCRIPT_ENVIRONMENT`, shared with Claude Code) and,
  on Windows, `windows.sandbox = "mxc"`; each such start is reported as a weakening, since any
  command runs inside the sandbox. Scripts on Codex get no network under any policy. Her
  context file reaches Codex as developer instructions; her server's tools are approved
  without asking (`default_tools_approval_mode = "approve"`); commands are reported as the
  tool `exec_command`, which counts as `Bash` does for exposure; a `propose_shared_change`
  call is read from Codex's `mcpToolCall` item for its shared-change base.
  `AgentHandler::assistant_scripts` for Codex asks `codex sandbox -P` whether the sandbox
  runs. New `AgentHandler::assistant_skills`: a Station installs no skill for a handler that
  cannot keep to the catalog (Codex) and tells her so.
- A change to a shared repository records what the file held when Moneypenny made it. As a
  Station sees her `propose_shared_change` call, it reports the file's SHA-256 in her
  `shared/<group>/` checkout, or that there was none (`AssistantEvent::shared`,
  `AssistantSharedBase`); Universal Exports attaches it to the change as
  `AssistantChange::base`, waiting up to five seconds for the report and refusing the call
  without one. The commit is refused, nothing written, when the repository's `main` has
  changed that file since.
- Moneypenny runs scripts and reaches the web on Claude Code, inside its sandbox and within
  the roster's `[assistant]` keys `interpreters` (`["python3"]`), `network` (`limited`,
  `denied` or `open`), `allowed_hosts` (none) and `unsandboxed_scripts` (false), which
  `[assistant.group.<group>]` and `[assistant.person.<id>]` tables may narrow and never widen
  (a widening table fails the roster load naming the key; `AssistantSettings::reach_for`,
  `AssistantNarrowing`, `NetworkPolicy`). Universal Exports sends each message's reach
  (`AssistantJob::reach`, `AssistantReach`), with the person's directory groups
  (`AssistantJob::groups`) so the Station re-caps by the same tables and refuses rather than
  skip a per-group narrowing it cannot apply; a job with no person takes the strictest reach.
  The Station recomputes the cap on every message and restarts the harness when it changed.
  Claude Code gets `Bash` allowed only as `Bash(<interpreter> *)` under `dontAsk`, a sandbox
  that exits rather than run unsandboxed and denies reads everywhere (`denyRead: ["/"]`) but
  the working directory and the system directories an interpreter needs, so the Station user's
  home, AI6's files, `/proc` and other conversations stay unreadable; writes only in her
  working directory, never a `.git` under it; the model credentials and every non-essential
  environment variable hidden (`credentials.envVars`); and each conversation its own temporary
  and Claude Code configuration directory (`credentials.files`), so transcripts and any stored
  login are isolated. `WebFetch` is held to the allowed hosts by a `PreToolUse` hook (`ai6
  assistant web-gate`), which also refuses this deployment's own hosts, loopback and the
  metadata address even under `open`; `WebSearch` only under `open`. A Station whose harness
  has no sandbox (native Windows, or Linux without `bwrap` and `socat`:
  `AgentHandler::assistant_scripts`) starts her without scripts and tells her so, unless
  `unsandboxed_scripts` allows them, logged as a loud weakening; `network = "open"` and a shell
  interpreter are weakenings too. A `WebFetch` or `WebSearch` call, or a script that can reach
  a host, exposes the conversation at once, with or without a workspace, and the hold on her
  Cables sees it the same turn.
- Moneypenny's skills come from an allow-listed catalog in the global `agents.toml`:
  `[assistant.skills.<name>]` with `path` (absolute, or relative to the configuration
  directory) and `pin`, the digest `ai6 assistant pin-skill DIR` prints
  (`ProjectManifest::read_tree`, `SkillEntry`). The roster load reads each skill's `SKILL.md`
  and refuses a skill without a pin, one whose front matter does not name it or has no
  description, and one whose front matter has any key beyond the inert ones
  (`SKILL_INERT_KEYS`; `allowed-tools`, `hooks`, `shell`, `model` among those refused) or that
  injects a command (`` !`…` ``, `` ```! ``), naming it; `skills_unpinned` and
  `skills_allow_tools` let them load and are reported as weakenings. Every catalog skill is
  given to everyone unless an `[assistant.group.<group>]` or `[assistant.person.<id>]` table
  narrows `skills` (`AssistantNarrowing`, `AssistantSettings::skills_for`); Universal Exports
  sends the person's in `AssistantJob::skills`, and a Station refuses a name its own roster
  does not give the person (its catalog less its own tables for the job's directory groups)
  and restarts the harness when the skills changed. These are the tables that narrow her
  scripts and network. At each harness start the Station copies each into the working directory's
  `.claude/skills/<name>/`, never through a link, and checks the copy against its pin and its
  `SKILL.md` again; a skill that fails is left out with `ai6: assistant skill <name> does not
  match its pin` (or why it was not installed), a `provider` finding in the Station's logbook
  and a notice in the conversation. `.claude/` is a plugin named `ai6`
  (`AssistantMode::skills_dir`), and her standing text lists the skills. The Claude handler
  offers `Skill` with `Skill(ai6:<name>)` allowed, passes the directory with `--plugin-dir`
  (under `--restricted`, Claude Code 2.1.311 loads no other skill: not the working
  directory's, the user's or an installed plugin's), and sets `disableSkillShellExecution`
  unless `AssistantMode::skill_commands`. The Codex handler still refuses skills.
- Moneypenny keeps each person's work and memory in their own repository. The global
  `agents.toml` takes an `[assistant]` table (`ai6::AssistantSettings`, also
  `RosterBuilder::assistant`): `personal_repo` (`{person}` or `{person_digest}`; a local or
  `file://` repository is created bare on first use, private to the Station user on Unix), `[assistant.shared.<group>]` and
  `[assistant.org]` repositories (`write = false`), and `allow_elevated` (false). Universal
  Exports sends each message with the person's workspace (`AssistantJob::workspace`); the
  Station clones `personal/` and `shared/<name>/` into the conversation's directory, writes
  `CLAUDE.md` (importing `memory/MEMORY.md`), `AGENTS.md` and a context file beside it, and
  after each answer commits `personal/` to `main` as the person with a `Via: Moneypenny
  (conversation <id>)` trailer, replaying once and falling back to
  `moneypenny/<conversation digest>`. Changes to `memory/` are set aside and reported
  (`memory_changes`): committed at once in a conversation that has read nothing others wrote,
  a `memory_commit` proposal once it has, and a confirmed one commits exactly the confirmed
  files. A memory change records what each file held when it was made
  (`AssistantChange::base`, checked through `CheckpointFile::base`), and its commit is
  refused when one has changed on `main` since. `propose_shared_change` proposes a change to a group's shared repository for its
  members, or commits it at once (audited `moneypenny.shared.write`) when the group's
  repository has `write = true`. `{person}` takes lowercase identifiers only;
  `{person_digest}` works for all. A Station takes only the repositories its own roster gives
  the job's `person_id`. Her repositories' git directories live beside her workspace, every
  Git command the Station runs on them has hooks, filesystem monitors, filters (Git LFS
  among them) and links off (a committed link is checked out as a plain file), the Station never reads, writes or removes
  anything in her workspace through a link, junction or other reparse point, and paths with
  a name starting with `.` are neither written by her nor committed. A starting desk removes
  what desks that are gone left in the temporary directory.
- A SQL roster keeps the `[assistant]` settings as one record of the new kind
  `ConfigRecord::Assistant` (`assistant`, `ConfigRecord::ASSISTANT_KEY`), the row
  `assistant` of `ai6_config_assistant` in SQLite and PostgreSQL, checked with
  `AssistantSettings::validate` like any other change; without it the roster has the
  defaults. `TomlConfigDir::definitions` lists the global `[assistant]` table under the same
  kind. The roster routes take `assistant` (`/v1/user/roster/assistant/assistant`, under
  `roster.read` and `roster.manage`) and an accepted edit answers with the settings it loosens
  (`RosterChange::weakened`); Moneypenny's `roster` and `propose_roster_edit` tools take it
  too, a proposal naming each weakening in its summary.
- The person reads and changes Moneypenny's memory of them from the app: Universal Exports
  serves `GET /v1/user/assistant/memory` (the files of `memory/`, their sizes and the commit
  `main` is at) and `GET`, `PUT` (`{"content", "message"?, "base"?}`) and `DELETE`
  `/v1/user/assistant/memory/{path}`, each a memory job (`AssistantJob::memory`,
  `ai6::MemoryOp` with `MemoryAction::{List, Read, Write, Forget}`, answered with
  `AssistantEvent::memory`, `ai6::MemoryAnswer`) for the Headquarters Station, else the first
  healthy one, within 30 seconds (`504` otherwise). The Station works in a clone of the
  person's repository of its own and commits a write or a "forget" to `main` exactly, authored
  by the person with `Via: Universal Exports` in the message, never to a fallback branch; a
  write whose `base` the file no longer holds is refused (`409`). A person's memory is theirs
  alone: the new action `assistant.memory.admin` on `config:assistant` reads another
  person's (`?person=<id>`), audited `assistant.memory.read`, and nobody changes another's;
  the person's own changes are audited `assistant.memory.write` and
  `assistant.memory.forget`. The app's **Ask Moneypenny** menu opens **Her memory of you**:
  list, open, edit and save, add, and forget after a confirmation, with Universal Exports'
  own words when it refuses.
- Outer Office's Roster page lists Moneypenny's settings (the `assistant` record),
  edited under its fixed key `assistant` and added only while there is none, and after an
  accepted edit shows each setting the stored record leaves looser than its default.
- One record of a Moneypenny conversation's exposure, `Conversation.exposed` in Universal
  Exports, carried to the Station as `AssistantJob::exposed`: every read tool sets it but
  `field_guide`, `profile` and `station_settings`, and the Station sets it (`POST
  /v1/station/assistant/exposure`, read with `GET`) when she reads a file her repository
  records as written while exposed (`.moneypenny/outside-text/`, one entry per file, which
  conversations add to at once without replacing each other's): a `Read` or `Edit` of it, a
  `Grep` or `Glob` whose search covers it, a call whose input cannot be read, or a
  `MEMORY.md` that imports it. Reading other files does not. Group and organisation
  repositories are trusted text and expose nothing.
- An assistant mode names the directories she may write (`AssistantMode::files`) and a
  context file (`AssistantMode::context_file`): Claude Code gets its file tools under
  `--permission-mode dontAsk` with `Edit(/<dir>/**)` rules and the file through
  `--append-system-prompt-file`; every assistant Session runs with
  `CLAUDE_CODE_DISABLE_AUTO_MEMORY=1`. The Codex handler refuses both.
- A Station running elevated (root, or an administrator's elevated token on Windows;
  `ai6::station::elevation::is_elevated`) refuses every assistant job unless
  `assistant.allow_elevated` is set, which is logged as a weakening at each harness start and
  published at check-in (`assistant_weakened`) with the other `[assistant]` weakenings.
- The `git` safe house clones a repository (`SafeHouseSpec::clone`, a URL or local
  repository, created bare on request) and saves to a branch it shares
  (`CheckpointSpec::branch`): it commits in place, pushes as a fast-forward, replays once on
  a refusal, then pushes to `CheckpointSpec::fallback`; with `CheckpointSpec::record` the
  commit also records each file it adds or changes in a directory, from what it commits, and
  `CheckpointSpec::exclude` leaves paths out. The `copy` safe house refuses a clone.
- Moneypenny sends and reads Cables for the person she talks to. New access actions
  `cable.send` and `cable.read` on `operation:<id>` (in `ai6::ACTIONS` and the profile's
  Operation grants) bound what she may do; each `AssistantJob` carries the person
  (`person_id`) and the Operations where they hold either (`cables`, at most 64,
  `AssistantCableGrant`). With any, the Station serves her conversation a second MCP server,
  `cables` (`AssistantMode::with_cables`, environment `AI6_ASSISTANT_CABLE_MCP_URL`/`_TOKEN`),
  whose `discover_agents`, `send_cable`, `read_cables`, `acknowledge_cable` and
  `reply_to_cable` name an Operation and act as her Agent for the person, under the Station's
  `cables.toml`, quotas (the sender quota per person) and fan-out. A Cable sent for a person
  carries `on_behalf_of` (`CablePrincipal::with_on_behalf_of`, `Cable::on_behalf_of`,
  `CableDelivery::sent_as` `"<agent> for <person>"`), reaches only Agents of its Operation,
  and its reply only the conversation that sent it; her conversations
  (`CableEndpoint::with_conversation_only`) are in no other audience. The relay writes its
  audit record (`cable.send`, the person as actor) before storing it and refuses the send when
  it cannot (`CableRelay::with_person_audit`); Universal Exports audits it too
  (`moneypenny.cable.sent`). Before every Cable call the Station asks Universal Exports
  (`GET /v1/station/assistant/exposure` with `operation`, which then also answers `send` and
  `read`) whether the person may still send or read in that Operation, and refuses without an
  answer; the endpoint's token expires with her MCP token. `CableRelay::inbox_from` reads one
  Operation's Cables and leaves the rest undelivered.
- A Cable body exposes her conversation too: the Station shows one only after Universal
  Exports has recorded the exposure (`POST /v1/station/assistant/exposure`). In an exposed
  conversation a Cable she sends or replies with is held by the Station and shown as a
  proposal (`AssistantEventKind::CableProposal`) with its recipient, lifetime and
  text, whose digest (`AssistantCable::request_digest`) Universal Exports checks against what
  it shows; the person confirms it (checked again, audited `moneypenny.confirmed`, then sent
  through a `cable_confirm` job within the answer timeout) or cancels it (`cable_discard`).
  Held Cables live in the Station's memory for at most an hour and never survive the harness;
  at 32 held Cables or 32 waiting proposals a new one is refused rather than one dropped. A
  control job's answer is taken only from the Station it was given to.
- Outer Office uses the Outer Office icon for its web favicon, web app icons (with maskable
  versions) and Windows application icon. Moneypenny's chat shows her own icon as an avatar
  beside her messages (labelled "Moneypenny" for screen readers).
- Moneypenny's answer can be stopped: the app's **Stop** button, in place of Send while she
  answers, sends `{"type":"interrupt"}` on the chat socket, which acts only on the socket's
  own conversation and is a no-op (`stopping: false`) when nothing is being answered. A
  message no Station has accepted is withdrawn; otherwise Universal Exports queues an
  interrupt job (`AssistantJob::interrupt`) for the Station running her harness, whose
  desk calls the handler's interrupt (stream-json for Claude Code, `turn/interrupt` for
  Codex) and reports the turn as `interrupted` (`AssistantEventKind::Interrupted`). The conversation
  shows a `notice` entry, the harness stays up for the next message, and she is told the
  person stopped her. The Station reports a message `accepted` before anything her harness
  says about it, and nothing of a turn whose `accepted` Universal Exports refused.
- `POST /v1/user/operations/{operation}/missions/{mission}/actions` answers `404` for a
  Mission nothing knows (no Session record, brief lease, queued brief of the Operation or
  board entry) before anything is audited or queued; the Headquarters Station takes only
  known Missions no other Station holds.
- On Unix, killing a `pipe` or `pty` Session also kills the processes that left its process
  group (`setsid`, `setpgid`): every process whose parent is in the tree is found and stopped
  before all are killed.
- The `pipe` terminal starts its program alone. On Unix the program leads a session of its
  own and inherits no descriptor but its standard streams; on Windows it inherits only its
  three standard handles (`PROC_THREAD_ATTRIBUTE_HANDLE_LIST`) and is inside its Job Object
  from its first instruction (`PROC_THREAD_ATTRIBUTE_JOB_LIST`), and a bare program name
  found on no `PATH` directory is refused.
- Windows exit codes are reported as signed 32-bit values by the `pipe` and `pty` terminals
  (`0xFFFFFFFF` is `-1`), and the Claude Code and Codex handlers show a negative one with its
  NTSTATUS hex (`exited with code -1073741510 (0xC000013A)`, through
  `ai6::directorates::q::terminal::exit_code_text`).
- The Station logs the handler and terminal provider of each harness it starts or resumes,
  for Missions and Moneypenny alike (`ai6: Mission "<id>": started the claude harness in the
  pipe terminal`).
- The Codex tool check sees what an app-server thread is sent: it keeps `incremental_tools`
  on (`ai6_agent_codex::KEPT_FEATURES`), without which `codex debug prompt-input` renders no
  tool while the thread is still sent `functions.exec` and `functions.wait`. Codex 0.164 sends
  those two to every model in its catalog and no setting removes them, so in `strict` Codex
  answer-only (Chief of Staff) and assistant threads are refused on that release. Restricted
  threads also get `tools.experimental_request_user_input={enabled=false}`, and every MCP
  server of the user's own Codex configuration that is not the thread's is switched off
  (`mcp_servers.<name>.enabled=false`, names from `codex mcp list --json`, read and cached
  with the feature list): a `-c mcp_servers` table adds to the user's servers rather than
  replacing them. A server list that cannot be read, or a name that cannot be addressed,
  fails the check. `tools.view_image`, which Codex reports as unrecognized, is not passed.
- The `pipe` terminal provider (`ai6-terminal-pipe`): the program gets plain pipes for its
  standard input and output and no terminal, so its output arrives byte for byte and a
  harness that checks for a terminal reads its input. Standard error goes through a pipe of
  its own and only its last 8 KiB of whole lines follow the output once it has ended
  (`stderr = "tail"`, the default, `stderr_tail_bytes`), so a JSON stream
  is never broken up by it; it can be merged into the output (`"merge"`) or dropped
  (`"drop"`). Kill takes the whole tree:
  a process group on Unix, a Job Object on Windows.
- A handler declares how its harness talks (`AgentHandler::stdio`: `terminal` by default,
  `json` for the Claude Code and Codex handlers) and a terminal provider whether it gives a
  terminal (`Terminal::tty`). A Station, its assistant desk and the field runner give a JSON
  harness a provider without a terminal, preferring `pipe`, and refuse the Mission at start
  with the reason when none is available or `--terminal` pins one that gives a terminal;
  other harnesses prefer `pty`. `ai6::choose_terminal` and
  `Plugins::choose_terminal` apply the rule, and `ai6::DEFAULT_TERMINAL` is in
  `ai6::directorates::q::terminal` beside `DEFAULT_PIPE`. Claude Code 2.1.310 with `-p` exits
  at once when its standard input is a terminal, so it runs under `pipe`.
- The `pty` terminal reports the end of a program's output (`read` returns `0`) once the
  program has exited and its output has been quiet for 200 ms, on every platform, so a
  harness that exits is noticed although ConPTY keeps the output open after its program has
  exited. `kill` returns once the program, and on Windows its whole Job Object, has exited
  (at most 2 s).
- The Claude Code handler interrupts a turn with stream-json's `interrupt` control request
  (`{"type":"control_request","request_id":…,"request":{"subtype":"interrupt"}}`), which
  stops Claude on `pipe`, where a written `^C` is only input. Claude's `control_response` is
  read and dropped, never an event, and an `error` response is logged; Claude Code 2.1.310
  answers `success` even when no turn is running. Each message is written in one write, so
  an interrupt cannot land inside it.
- The Claude Code and Codex handlers notice a harness that exits while its terminal keeps the
  output open (a timed-out read asks the terminal's exit status) and end the Session with one
  `failed` event naming the exit code or signal and quoting the last eight lines the harness
  wrote outside its JSON stream, so a dead harness no longer holds a Mission until the stall
  watchdog or an assistant slot for good. `close` waits up to 2 s for the harness to exit.
- The Claude Code handler's resume sends its message right after starting Claude Code and
  returns without waiting for output, since with stream-json input Claude writes nothing
  until it has read a message; the resumed Session's ID is checked as events are read.
- A restricted (answer-only or assistant) Claude Code Session runs with
  `CLAUDE_CODE_DISABLE_ADVISOR_TOOL=1`, so Claude Code attaches no server-side advisor tool,
  and its tool tripwire also ends the Session on any tool the model's API runs itself (a
  `server_tool_use` or `mcp_tool_use` block, reported as `TYPE:NAME` in
  `AgentEvent::tools`). The handler's deny lists name only tools Claude Code 2.1.310 knows,
  without `MultiEdit` and `LS`.
- A Station's assistant desk closes a harness that fails or exits at once, reporting the
  handler's reason to the conversation and freeing its slot; one that writes nothing for ten
  minutes while answering is closed the same way. A resume that fails, when asked or before
  the resumed harness confirms its Session, is logged on the Station and the conversation
  starts afresh with its recap. A closed harness's directory is removed with retries for up to
  2 s while Windows still holds it.
- The `pty` terminal on Linux and macOS starts its program in non-canonical mode with no
  echo, so a handler's input line of any length (a large stream-json message or JSON-RPC
  request) reaches the harness whole and what is written does not come back as output.
  Signals (a written `^C`), CR-to-LF on input and output processing stay on.
- Theater setup on a round: a Head of Station round may call `provision_theater {theater,
  apply}` on a Theater its Station reaches. `apply = false` checks (as `ai6 theater provision
  --check`); `apply = true` runs exactly the steps the Theater's `requires`, `provision` and
  `runner` declare, refreshes the probe report placement reads, and audits
  `head_of_station.provisioned` when a step changed; it is refused while a Mission of the
  Station works on the Theater, and a failed step's output is withheld from the round. An
  ephemeral template and a Theater made for one Mission are refused.
- Safe-house hygiene within fixed limits: a Head of Station round may call
  `tidy_safe_house {mission, action, reason?}` on the kept safe house of a Mission of its
  Station that is over, holding the Mission's start reservation throughout so a retry or
  resume cannot reopen it meanwhile. `caches` removes the hygiene's cache directories once the
  safe house has been left alone for the cache age (in a Git safe house only directories Git
  ignores whole); `remove` discards it at once when its provider shows everything exists
  elsewhere (ignored files only inside cache directories), and otherwise files a green ink
  request of the new built-in kind `safe-house-delete` (`SAFE_HOUSE_DELETE`, compared as exact
  text; target `safe house MISSION on Station ID`) under the Operation that owns the safe
  house, on its Mission, that a person must decide even when that Operation's policy would let
  the Agent delete unattended (`green_ink::Desk::request_always`); no class authorisation
  approves it. Any later call spends the live approval on that one removal. A Mission that is
  not over or is being started, one the Station does not keep, and any other action are
  refused. Removals are audited
  (`head_of_station.caches_removed`, `head_of_station.removed`, resource `station:ID`) and
  record `kept = false`. `ai6 serve --safe-house-cache NAME` (repeatable) and
  `--safe-house-cache-age SECS` set the hygiene.
- Head of Station tools: a round (a Mission of role `head-of-station` whose leased brief is its
  Station's round of an authorized `each_station` Sleeper, by the provenance the Registry kept)
  gets `station_report` and `file_report` on its Cable endpoint, started or resumed; no other
  Session lists them, and each call checks again that the round is live and its Sleeper still
  authorized. Universal Exports refuses a brief for the `head-of-station` role and an Agent
  may not propose one. A round that reads `station_report` or a non-empty logbook is marked
  exposed (`STATION_REPORT`, `STATION_LOGBOOK`), since both quote other Missions' text; logbook
  entries reach later rounds quoted. `station_report`
  reads the Station's capacity, Missions not over, free space under the state directory,
  resources, Theaters with why placement would not use them, every kept safe house (Mission
  state, age, size, cache directories, whether its work exists elsewhere), provider libraries
  loaded without a pin and the enforced limits; nothing secret. `file_report` files a
  `StationReport` with typed findings in the logbook, records a timeline event and sends it to
  the `heads-of-station` Cable channel when configured. Each check-in carries the latest
  report (`head_of_station`); Universal Exports adds it to `BoardStation` for people with
  `station.read` on the Station, and Outer Office shows it on the Station card. `StationConfig::with_safe_house_hygiene(SafeHouseHygiene)` names the
  cache directories (default `target`, `node_modules`, `.dart_tool`) and their age (7 days).
- Safe-house providers may say what of a safe house's work exists only there and remove one
  whatever it holds: two optional `SafeHouseSession` slots, `exports` (`SafeHouseExports`:
  `unexported` change summaries, `dirty` and `ignored` paths; unsupported reads as all of it)
  and `discard`, wrapped by `SafeHouse::exports` and `SafeHouse::discard`. The `git` provider
  fetches each remote with `--prune` and lists commits since the base none of them holds,
  counts untracked files whatever the status configuration says, lists ignored paths, and
  reports submodules and Git LFS as unchecked work; it removes the worktree and its branch;
  the `copy` provider removes its copy and cannot tell what is exported. Neither ever removes
  work in place.
- Head of Station rounds: a Sleeper may set `stations` (narrowing its briefs, like a brief's
  `stations`) and `each_station = true`, which queues one brief per window for each Station
  whose last check-in placement accepts for the Operation and the sleeper's Agent or role,
  narrowed to that Station and keyed `sleeper--<operation>.<name>.<window>.<station>`, so a
  Headquarters failover never doubles a round; load, resources and quarantines do not exclude
  a Station. Both fields are part of the fingerprint when set (an unchanged definition keeps
  its approval). `SleeperStore::fire_sleeper` takes `(window, station)`. Each Station keeps a
  logbook of the newest 20 Head of Station reports (`LogbookStore`: `file_station_report`,
  `logbook`, on the file and SQL Registries; `StationReport`, `StationFinding`, `StationFindingKind`,
  `Severity`), and a round (`HEAD_OF_STATION_ROLE`) starts with that logbook as fenced,
  quoted context. The example
  roster defines the role and a commented `housekeeping` Operation.
- Moneypenny, the operator's assistant: the app chats with her over `GET /v1/user/moneypenny`
  and her model runs on a Station through the Agent's own handler (Claude Code or Codex,
  subscription or API key), as the roster Agent `moneypenny` (`--assistant-agent`,
  `--no-assistant`). Universal Exports relays each message to a Station
  (`/v1/station/assistant/next`, `/v1/station/assistant/reports`; `ai6::AssistantJob`,
  `AssistantReport`), which keeps one harness per conversation, warm for ten idle minutes
  and resumed afterwards. Handlers start her in `AgentStart::assistant` mode
  (`AssistantMode`: no built-in tool, only the named MCP servers; interpreters, skills and
  network beyond them are refused for now). Her tools are served on `/v1/moneypenny/mcp` to a
  token bound to the person and the conversation, and each runs through the gateway's own
  routes as that person, so a refusal there is a refusal for her; results are wrapped as
  data. `Gateway::with_assistant` and `AssistantConfig` are the library form. Her
  `propose_*` tools (Missions, Mission controls, proposals, held briefs, roster edits, Station
  settings, class authorisations) only record a proposal the person confirms or cancels in
  the app, and only when the person holds the permission; a confirm from the session it was
  proposed in is audited (`moneypenny.confirmed`) and then sent through the usual route.
  Her `show` tool displays views in a strict version 1 schema (text with in-app links only,
  tables, key-value lists, bar and line charts, Mission, Station and Theater cards, timelines,
  diffs, and forms that draft a proposal); an invalid view is refused with the reason.
  Outer Office has an **Ask Moneypenny** chat panel on every page that renders them
  natively.
- Vetting: before M places a brief, the Headquarters holder runs deterministic checks under
  the Operation's `[operation.ID.vetting]` settings (`vetting = "off"` turns them off, a
  reported weakening). A malformed brief (no visible title, text past `max_brief_bytes`,
  default 64 KiB) is refused with outcome state `refused`; a duplicate of queued, held or
  running work (same URL or title), untrusted briefs past `max_per_hour` (20) or
  `max_per_source_per_hour` (10), the day's spend at `operation_cost_usd_per_day`, or
  untrusted text carrying Unicode tag characters outside an emoji flag, bidirectional
  overrides or unbalanced embeddings, runs of zero-width characters, variation selectors or
  fillers, invisible operators, HTML comments (`html_comments`), forged fence lines or a
  manipulation phrase (`phrases` extends the list; text is normalized first) is held.
  Untrusted means a Source item, a Mission proposal, or a brief without valid provenance (a
  registry drop). Held briefs leave the queue (`VettingStore`: `hold_brief`, `held_briefs`,
  `release_held`, `refuse_held`, `requeue_held`, `clearance`, `clear_brief`,
  `promote_cleared`, on the file and SQL Registries; at most 1,000 per Operation). A release
  clears the kinds it was held for, for the brief's content as released
  (`ai6::content_digest`): an edited brief is vetted again. Releasing or refusing again is a
  no-op, and a claimed or finished brief can be neither. A brief held only for a rate limit
  returns to the queue after `rate_hold_hours` (24). The timeline records `intake` events.
  `ai6::vet` and `VettingPolicy` are the library form.
- The Chief of Staff: when an Operation configures the `chief-of-staff` role, each untrusted
  brief that passes the vetting rules is reviewed by a short review Mission first
  (`vetting.review = "untrusted" | "all" | "off"`); with no qualified Agent available it is
  held (`review-unavailable`), never placed unreviewed. The review runs answer-only
  (`AgentStart::answer_only` and `AgentResume::answer_only`: Claude Code with `--restricted`,
  no tools and no MCP servers; Codex in its read-only sandbox, never asking, web search off)
  at `desk` clearance, on its Station's own host, in a new private directory removed when
  it ends, with no Cable tools, loadout secrets, pool account or project settings, and only
  the model credential of its Agent's environment. It is exposed from the start, carries
  `review` provenance (`Origin::Review`), quotes the brief and the Operation's other work as
  data, and answers with a JSON verdict (`ai6::read_review`): a single clear verdict lets M
  place the brief as reviewed (`ReviewTarget` binds the review to the brief's content), any
  hold holds it, and an unreadable or ambiguous answer, a failed review or one that ends
  without an answer holds it with `review-error`. The reviewer can only add holds. The
  example roster gives `Tanner` the role.
- Vetted Mission proposals: Headquarters vets each pending proposal (the rules but the hourly
  rate, then the Chief of Staff's review, at most `max_proposal_reviews_per_hour` (20) per
  Operation and `max_proposal_reviews_per_session_per_hour` (5) per proposing Session) and
  stores the result on it (`MissionProposal::vetting`, `BriefStore::set_proposal_vetting`);
  the inbox, the API and Outer Office show it. A clean proposal from an unexposed Session that
  a live class authorisation of kind `proposal` covers (proposer Agent, or the parent
  Mission's recorded role, `MissionProposal::parent_role`; a requested role must be that
  role or one in `ClassAuthorization::proposed_roles`; title pattern; `max_uses`) is
  promoted by M once it is 30 seconds old and audited as `mission.proposal.approved` by
  `class:ID`; every other proposal waits for an operator. A promotion clears the promoted
  brief in the same Registry step; an operator's approval clears every finding but
  `malformed`.
- Held briefs for operators: Universal Exports lists, releases and refuses them
  (`/v1/user/operations/{id}/held-briefs`, `mission.create`; audited as
  `mission.brief.released` and `mission.brief.refused`), `ai6ctl held-briefs
  list|release|refuse`, and Outer Office's Administration has a Held briefs tab that shows the
  findings and the brief's text only on request; both show invisible characters by code
  (`<U+200B>`, `<tags: ...>`). Administration appears for an account whose only
  administrative permission is `mission.create`.
- Live configuration: a Station checks its roster source and `loadouts.toml` every 5 seconds
  (`ai6 serve --config-poll`, `StationConfig::with_config_poll`, 0 off) and applies a change
  without a restart; running Sessions keep what they started with. A revision that fails
  the configuration checks is refused once, logged, audited as `config.refused` and
  reported at check-in while the last good one keeps running; a changed `loadouts.toml`
  declares the pool accounts again and withdraws the ones gone
  (`AccountStore::withdraw_account`). Changes to `theaters.toml` and `cables.toml` are
  reported as needing a restart. Each Station publishes a `ConfigStatus` (`config`) the
  board shows. `ConfigSource` has `revision`, `definitions`, `put` and `remove`;
  `RosterError::kind` tells an invalid configuration from an unavailable or read-only
  source; a configuration directory resolves every Agent when it loads
  (`Roster::check_agents`). Universal Exports serves roster administration from
  `--roster` / `AI6_EXPORTS_ROSTER` (`/v1/user/roster/...`, `roster.read` and
  `roster.manage` on the new scope `config:roster`; edits audited as `roster.update`,
  `roster.remove` or `roster.refused`), and Outer Office's Administration has a Roster tab.
- Outer Office's Station settings set the minimum free memory and maximum CPU percent past
  which a Station takes no new Missions.
- Brief provenance (bona fides): every brief carries where it came from (`Provenance`:
  `origin` `operator`, `source`, `sleeper`, `proposal` or `registry_drop`, the
  authenticated `principal` and `reference`, `received_by`, `received_at` and a
  `sha256:` digest of the whole record, `record_digest`), set where it enters and kept by
  the Registry apart from the record, so a brief file or row cannot claim one, a brief
  edited afterwards loses it, and a finished brief's provenance is spent so the same record
  queued again has none. A brief found in the queue with none is a `registry_drop`:
  accepted, its Sessions exposed (`brief:registry_drop`), and never reported to a Source; a
  Source is reported to only for its own item in its own Operation. The Mission record, the
  gateway's Mission detail and Outer Office show the origin. `submit_brief` stores it,
  `ingest_source_item`, `fire_sleeper` and `promote_mission_proposal` take the receiving
  Station or gateway.
- Provider library pins and publishers (bona fides): a `plugins.toml` pin set
  (`PinSet`, `ai6 serve --plugin-pins`) accepts each provider library by its `sha256:` digest
  (`ai6 plugins pin PATH` prints the entry), by an Ed25519 publisher key whose signature of
  `ai6-provider-library-v1`, the file name and the library's SHA-256 ships beside it as
  `FILE.sig` (`publisher_message`), or by both. Under the `strict`
  profile, the default with a pin set, only accepted libraries load, each from a verified
  copy under the state directory, and a refusal names the expected and found digests or
  the publisher; `report`, the default without one, loads everything and lists each
  unaccepted library as a weakening; `off` checks nothing (`--plugin-profile`). Weakenings
  are printed at start, served by `/internal/plugins` and published in the check-in. A
  pin set named with `--plugin-pins` must exist. The field runner, `ai6 theater provision`
  and Universal Exports (`AI6_EXPORTS_PLUGIN_PINS`, `AI6_EXPORTS_PLUGIN_PROFILE`) check
  their provider libraries the same way.
- Harness project settings: a harness loads the configuration its working directory carries
  (settings, hooks, skills, subagents, commands, project `CLAUDE.md`, MCP servers, Codex's
  `.codex/` layer) only when the Operation allows it
  (`[operation.ID.harness] project_settings = "ignore" | "pinned" | "load"`, default
  `ignore`). Claude Code runs with `--setting-sources user --strict-mcp-config` and Codex
  with the working directory marked an untrusted project; AI6's own green ink hook and MCP
  servers apply either way. `pinned` loads it only while its manifest (every file under
  `.claude/` and `.codex/`, `.mcp.json`, and the scripts their hooks and MCP servers name,
  read without following links) has the Operation's `pin` (`ai6 harness pin DIR`), and
  otherwise starts as `ignore`; the manifest digest is recorded on the timeline either
  way. `load` and a SHA-1 pin are reported weakenings. `AgentStart` and `AgentResume`
  carry the decision (`project_settings`, `project_mcp`).

- Account pools: provider accounts shared by every Station and balanced by the quota they
  have left. `loadouts.toml` declares `[pool.<id>]` (handler, `operations` globs, strategy
  `headroom`, `round_robin` or `priority`) and its accounts (kind `claude-oauth-token`,
  `anthropic-api-key`, `anthropic-auth-token`, `openai-api-key`, `codex-access-token` or
  `config-dir`; the loadout secret or directory; `priority`, `max_concurrent`); an
  Operation's `pools` and an Agent's `pool` narrow which may be used. Each Session gets one
  account's credential and no other, claimed in one Registry write (`AccountStore`, on the
  file and SQL Registries); Codex accounts are logged in to a per-Mission `CODEX_HOME`.
  Claude Code `rate_limit_event`s and Codex `account/rateLimits/updated` notifications are
  kept per account (`AgentEvent::quota`), as are the tokens used each day. `on_limit`
  takes `rotate`, the default: a limited account is skipped until its reset, and the
  Session moves to another account (the same Claude Session, or a new Codex attempt with
  a hand-off). Intake keeps a brief queued while no account of its pools has headroom.
  Universal Exports serves the pool board (`GET /v1/user/operations/{id}/pools`,
  `pool.read`; other Operations' Sessions only as a count), shown by `ai6ctl pools` and
  Outer Office's Account pools view; `pool.manage` lifts a limit (`ai6ctl pools clear-limit`,
  audited). Limits last at most eight days (`StationConfig::with_account_limit_horizon`). A
  green ink secret cannot back a pool account, and a pooled Agent's loadout cannot set a
  provider credential variable.

- A SQL Registry and roster, so the Stations of an HA deployment need no shared
  filesystem. `SqlRegistry` (features `sqlite` and `postgres`) keeps every Registry record
  family in SQLite or PostgreSQL, one table each, with the file Registry's guarantees:
  every write takes the Registry's clock row first, so claims, leases, the Headquarters
  term and Session fencing behave the same. `SqlConfigSource` keeps the roster as one row
  per Operation, Agent, role and cover (the keys of its TOML table as JSON), built with
  `Roster::from_parts`; `put` and `remove` refuse a change that leaves the roster
  invalid, and its revision says what changed. Tables are created on first use and
  versioned. `ai6 serve --registry LOCATION` and `--config LOCATION` take a directory,
  `sqlite:PATH` or a `postgres://` URL, as does `AI6_REGISTRY` for the `ai6` command and
  Universal Exports (`registry::backend::{open, open_with, from_environment}`,
  `config::{open, open_with}`). PostgreSQL connections use TLS and verify the server by
  default (`sslrootcert=` for a private CA; `sslmode=require` or `disable` are accepted
  and printed as weakenings), take the password from `password_file=`,
  `AI6_REGISTRY_PASSWORD` or `AI6_CONFIG_PASSWORD`, and get statement, lock, idle and
  connection timeouts derived from the Headquarters lease (`SqlOptions`), so a Station
  that stalls inside a write cannot hold off a takeover. Leases use the database's clock;
  writes run `READ COMMITTED` and reads `REPEATABLE READ READ ONLY`; a Station that a newer
  `ai6` migrated past stops writing.
- `ai6 serve --headquarters-lease SECS` (`StationConfig::with_headquarters_lease`) sets how
  long the Headquarters lease lasts between renewals, and so how long a standby control
  Station waits before taking over (default 60 seconds).

- Load balancing. Stations publish their host's CPUs, CPU percent, load and memory at every
  check-in (`resources`, sysinfo), and each Theater reports its own from the probe: `nproc`,
  the load average and `/proc/meminfo`, narrowed by a cgroup v2 container's `cpu.max` and
  `memory.max`, or `sysctl` on macOS, sampled every 60 seconds between full probes
  (`ai6 serve --resources-every`). Placement rules out a Station or Theater with less free
  memory than `min_free_memory_mb` (default 512) or a CPU busier than `max_cpu_percent`
  (default 95), both Station settings in the Registry
  (`PUT /v1/user/stations/{id}/settings`), and scores the rest on Missions held against
  capacity, CPU, memory and Sessions on the Theater; an Operation's `placement = "spread"`
  (default) or `"pack"` orders them. The board, placement previews, Outer Office and
  `ai6ctl stations` show the figures, their sample time and each choice's score
  (`ai6::Resources`, `ResourceLimits`, `PlacementStrategy`, `probe_resources`).
- Recovery when a runner dies while its Station lives. A Station that cannot reach a
  Session's runner, or the harness the detached wrapper runs, for the Operation's
  `lost_after_secs` (default 45, `directorates::m::recovery::DEFAULT_LOST_AFTER_SECS`)
  probes it once more through the Theater's transport; if the runner is gone, no longer has
  the Session, or the Theater cannot be reached, the Session is marked `lost` with the
  reason and the brief is handed back, to be tried again or filed under `on_lost` like a
  Session lost with its Station. A runner that restarts ends the Sessions it lost with a
  `lost` event, which the Station handles the same way. A Station re-attaching after a
  restart or an adoption backs off between tries (`reattach_delay`: 5 s doubling to a
  minute), and gives the Session up once its
  tries have failed for `lost_after_secs` and a probe fails. A retry on the same Theater
  ends the lost runner Session first, and a retry working where the lost attempt did is
  told so in its hand-off.
- Recovery when a Station goes dark. Once its brief lease and its Session's lease lapse, the
  Headquarters Station hands the brief to a live Station that reaches the same Theater's
  field runner, which takes the Session lease (fenced) and re-attaches, replaying the events
  the dark Station never took: nothing is launched twice. A Session that ran on the dark
  Station's own host, or without a runner, is marked `lost` (`ai6::SessionStatus::Lost`,
  `FileRegistry::lose_session`) and its brief is queued again: the next attempt, on another
  eligible Station, links to it as its predecessor and is briefed on why it was lost and
  what it was last seen doing. `on_lost = "fail"` files the brief instead. Session records
  carry the harness's launch (`SessionLaunch`), its recent events and its last checkpoint;
  `FileRegistry::hand_over` gives a lapsed brief lease to another Station, and
  `directorates::m::recovery::adopter` chooses it.
- Safe-house checkpoints. With `workspace.checkpoint_remote` set, a Station saves each
  running Mission's safe house every `checkpoint_secs` (default 300) as a commit holding
  its uncommitted work, under the Operation's cover, pushed to the Mission's branch without
  touching the Agent's worktree; a later attempt's safe house starts from it. The safe-house
  kind has the optional `checkpoint` slot and `SafeHouseSpec.checkpoint`
  (`CheckpointSpec`, `SafeHouseCheckpoint`), which the `git` provider implements.
- Attempt history: `GET /v1/missions` and the Mission detail list each attempt
  (`universal_exports::MissionAttempt`: Station, Theater, status, why it was lost and its
  checkpoint branch), and Outer Office shows them on the Mission card.

- Theater provisioning. A Theater declares what Sessions need there
  (`[theater.ID.requires]`: `os`, `harnesses` such as `"claude>=2.1"`, `tools`, `disk_mb`)
  and how to install what is missing (`[theater.ID.provision]`: an ai6 build for its
  runner, provider libraries, an install command per program). The Station probes each
  POSIX Theater over its transport every five minutes and publishes the report at check-in
  (`TheaterSummary::requires`, `report`; `BoardTheater` likewise): placement rules out a
  Theater whose requirements are unchecked or unmet, and in field mode an Agent whose
  harness is missing there, each with the reason; Outer Office marks such a Theater and says
  what is missing. Credentials already on a Theater outside AI6's leases (a git credential
  store or helper, an SSH agent or key, a CLI login, a provider key in the login
  environment) are reported as weakenings, by location only. `ai6 theater provision
  THEATER [--check]` fits a Theater out over its transport, checking before each step:
  `ok`, `changed` or `failed` per step, so a second run changes nothing, and `--check`
  writes nothing (`ai6::directorates::q::provision`).
- Credentials as Q leases. A Station reads `loadouts.toml` and, at every Session start and
  resume, leases the Agent's loadout secrets from its secret backend and hands each value to
  the harness in its environment only (`[secret.NAME]`: `env`, `from = { file | env }` on
  the Station, `green_ink`, `kinds`). The Station's own backend (`StationSecrets`) reads a
  file (`secrets/NAME` in the configuration directory by default) or, logged as a weakening,
  the Station's environment; `StationConfig::with_secret_backend` replaces it. A
  `green_ink` secret is leased only while the Mission holds a live green ink approval of a
  kind it names, once per approval and no longer than it lasts. Leases are revoked when the
  Mission ends or its Session stops; each issue is a `credential` timeline event naming the
  secrets, never a value. `SecretBroker::lease_names` leases part of a loadout.
- Ephemeral Theaters. `access = { ephemeral = { provider, config, keep_failed,
  keep_failed_hours } }` makes a Theater a template: each Mission bound to it gets a fresh
  Theater from a Theater provider (the new kind `ai6_theater_provider`,
  `ai6::directorates::q::ephemeral`), fitted out as the template's `requires` and
  `provision` say, and destroyed once the Mission is done or abandoned; a failed Mission's
  Theater is kept for inspection within the template's bounds, and a restarted Station
  adopts what is left. The new `ai6-theater-container` crate is the `ephemeral-container`
  provider: one Docker or Podman container per Mission, reached by the `container`
  transport. Check-ins publish a Theater's `made_for` Mission, and placement never chooses
  it for another.
- Green ink: a person's recorded approval of one irreversible step. An Agent calls the
  `request_approval` tool on its Session's AI6 endpoint with the step's kind (`push`,
  `merge`, `release`, `delete`, `clearance` or one its Operation adds) and target. The
  Operation's `[operation.ID.green_ink]` policy (preset `strict` by default, or `licensed`,
  where `00` pushes and merges unattended; every key overridable) answers `not_required`,
  a live class authorisation answers `approved`, and otherwise the request is `pending`:
  the Mission is `blocked` with reason `green-ink`, its Watchdog paused, until an operator
  with the new `approval.decide` permission approves it for a chosen time or rejects it
  (`GET /v1/user/operations/{id}/green-ink`, `POST .../{request}/approve|reject`). The
  Station tells the Agent the decision and the Mission works again; a request nobody
  decides expires as refused after 24 hours. Class authorisations (`approval.class`,
  `/v1/user/operations/{id}/class-authorizations`) approve a kind of step on a target glob
  for named Agents or roles, up to a use limit, and are revoked there. Records live in the
  Registry (`ai6::ApprovalRequest`, `Approval`, `ClassAuthorization`); decisions are audited
  and requests appear on the timeline. Outer Office has Green ink and Class authorisations
  tabs under Administration.
- The green ink harness gate. The Claude handler passes Claude Code a `PreToolUse` hook on
  `Bash|PowerShell` through `--settings` (`onFailure = "block"`, Claude Code 2.1.295 or
  later) that runs `ai6 green-ink gate`; the Codex handler answers
  `item/commandExecution/requestApproval` with the same gate (`accept`, or `decline` plus a
  `turn/steer` naming what to ask for). The gate names the governed steps of a shell command
  (`ai6::classify`: `git push` refs, `git push --delete`, `gh pr merge`, `gh release
  create`, also inside `sh -c` and friends) and asks the Station through the Session's
  Cable endpoint (new MCP tool `check_approval`) whether a live approval covers each one;
  otherwise the command is refused with the `kind` and `target` to pass to
  `request_approval`. `ai6::directorates::section_00::gate` (feature `gate`) holds the
  client. `ActionScope::covers` matches an approval to a step however its ref was written,
  and `ApprovalStore::live_approval` uses it. A push of every branch, tag or ref
  (`refs/heads/*`) counts as protected when it can reach a protected ref.
- `ai6ctl green-ink list|approve|reject|revoke` and `ai6ctl class-authorizations
  list|revoke`, and `POST /v1/user/operations/{id}/green-ink/{request}/revoke`, which
  withdraws an approval (`approval.decide`). Green ink is audited end to end:
  `green_ink.requested` and `green_ink.expired` by the Station, `green_ink.revoked` by the
  gateway, beside the existing decisions and class authorisation records; every target
  names the request and its step (`REQUEST_ID KIND TARGET`), never the Agent's reason.
- The green ink gate reads more of the shell and holds what it cannot read: shell keywords
  (`if`, `do`, `{`, `!`), wrappers with their options (`timeout`, `nice`, `ionice`, `stdbuf`,
  `env -C`/`-S`, `sudo -u`/`-D`, `setsid`, `xargs`), `cd` and `git -C`/`--git-dir`/`GIT_DIR`
  (refs are resolved in the repository the command acts on), git aliases, `heads/`/`tags/`
  destinations, the repository's push configuration (`remote.NAME.push`, `push.default`,
  `push.followTags`, the branch's push remote, `-c` overrides), `--tags` beside refspecs,
  `--no-dry-run`, and `gh api` merges (`ai6::classify` takes an
  `ai6::directorates::m::approvals::Repository`). Pushes always name their remote, merges
  name `-R OWNER/REPO`, and any destination with a pattern character is protected. A `git`
  or `gh` it cannot place, an unknown ref, `xargs` arguments and `gh api` calls that move refs
  or releases are held. The Station gates every remote-hands `theater_run` command itself; a
  gated Codex thread runs with `approvalPolicy = "untrusted"` and input to a running command
  is declined; the Claude hook carries the Cable URL in its own arguments; `ai6 green-ink
  gate` denies input it cannot read; a start or resume request cannot set
  `AI6_GREEN_INK_GATE`, and a roster value is logged as a weakening.
- Green ink secrets take `targets` (globs on the approval's target), and an approval unlocks
  one lease on any Station, ever (`Approval::spent_at`, `ApprovalStore::spend_approval`). A
  green ink secret without `targets`, or served from the Station's own files or environment,
  is logged as a weakening. Revoking an approval is audited before it is applied.
- A `green_ink` credential's lease is revoked at the secret backend as soon as its approval
  expires or is revoked, and any lease past its lifetime is revoked at the next scheduler
  pass (`credential` / `revoked` timeline event).
- The DipTel lifecycle frame carries an optional `reason` (`green-ink`, `budget`), shown on
  the board beside the Session's state.

- Operator controls. With the new `mission.control` permission an operator cancels,
  retries, resumes or interrupts a Mission through
  `POST /v1/user/operations/{operation_id}/missions/{mission_id}/actions` (idempotent by
  key, audited as `mission.cancel`, `mission.retry`, `mission.resume`,
  `session.interrupt`). Universal Exports queues a typed DipTel control
  (`ai6_diptel::MissionControl`) for the Station holding the Mission, which takes it from
  `/v1/station/controls/next`, checks the Mission, its Operation and its fenced Session
  lease, applies it and reports the outcome, read back from the control's status route.
  A retry queues the Mission as a new attempt, optionally for another qualified Agent
  (`MissionStore::retry`). `ai6ctl mission cancel|retry|resume` and `ai6ctl session
  interrupt` wait for the outcome; Outer Office offers the controls in each Mission card's
  menu with the reason any is unavailable. DipTel has the `queued` and `abandoned`
  states, and board Sessions carry `updated_at`, so a client finds a Mission's current
  Session.
- An Operation activity timeline. `GET /v1/user/operations/{operation_id}/timeline`
  (`audit.read`) pages newest first through lifecycle transitions, control outcomes,
  Cables sent and Sleeper authorizations from a new Registry activity log
  (`ai6::TimelineEvent`, the newest 10,000 kept) merged with the Operation's audit records,
  correlated by Station, Mission and Session, filterable by Mission and continued by an
  opaque cursor. Items are metadata only. Outer Office shows it in a Timeline view.

- A Station's identity defaults to `<host>-<random>`, created on first start and kept in
  `station-id` in the AI6 state directory, so a restarted daemon stays the same Station;
  `--station` or `AI6_STATION_ID` override it.
- Theaters: a Station reads `theaters.toml` (`[theater.<id>]` with `access = "local"` or an
  `ssh` host, plus labels), always reaches its own host as the implicit `local` Theater and
  publishes its Theaters at check-in. A Session's launch record carries `station_id` and
  `theater_id` separately. `GET /v1/stations` lists each
  Station's Theaters, and Outer Office shows them and the Station and Theater of each Session.
- Transports. A Station reaches a Theater through a transport, a new provider kind
  (`ai6_transport`, `ai6::directorates::q::transport`) with optional, capability-gated
  operations: open a terminal, run a command, read, write and list files, and forward a port
  from the host back to the Station. Each transport declares its `Capabilities`
  (`terminal`, `run`, `files`, `forward`, `os`, `arch`); a contract suite beside the kind
  checks any transport against what it declares. Theaters declare `agents` (`auto`, `local` or
  `remote-hands`), `egress` (`direct`, a proxy, `station` or `none`), `harnesses`, `workdir`
  and `access = { transport = { provider, config } }` for any other transport provider.
  Stations publish each Theater's capabilities and declared facts, and `GET /v1/stations`
  and Outer Office's Theater tooltips show them; a Theater that cannot be reached is shown
  with the reason and ruled out of placement.
- Five transport providers. `ai6-transport-local` runs commands and reads and writes
  files on the Station's own host. `ai6-transport-adb` reaches an Android device through
  `adb` (commands, files built from shell commands, `adb reverse` forwards),
  `ai6-transport-container` a running Docker or Podman container through `exec`, and
  `ai6-transport-qemu` a QEMU guest through its guest agent; the shell-based file operations
  they share are in `ai6::directorates::q::transport::kit`. `ai6-transport-ssh` reaches a host over SSH with a
  built-in pure-Rust client (`russh`, `ring`), so it needs no installed `ssh` and behaves the
  same on every OS: commands, pty terminals, SFTP files and reverse forwards, reconnecting
  on its own. The host key is pinned (`host_key = "sha256:HEX"`); first contact without a pin
  is refused, naming the key to pin, unless `trust_on_first_use = true`, which the Station
  logs and `GET /v1/stations` reports as a weakening. Keys stay in files: only a key path is
  configured, and a passphrase-protected key is refused.
- Remote-hands mode. Placement chooses field mode (the harness runs on the Theater) or
  remote-hands mode (the harness runs on the Station and acts on the Theater through its
  transport) from the Theater's capabilities and its `agents` and `egress` settings, and
  every rejection names the missing capability. In remote-hands mode the harness's own shell
  and file tools are switched off (Claude Code `--disallowedTools`; Codex runs in a read-only
  sandbox that asks nothing) and four Theater tools (`theater_run`, `theater_read`,
  `theater_write`, `theater_list`) on a per-Session authenticated MCP endpoint act on the
  Theater instead. Placement choices, launch records, the published Mission brief and
  Outer Office carry the mode.
- The field runner, `ai6 runner serve`: the AI6 binary's Theater mode, which supervises
  harnesses on the Theater so a Session outlives its Station. A Theater declares it with
  `runner = {}` (or `command`, `state_dir`, `plugin_paths`, `terminal`), and the Station
  starts it when none answers. Every event a harness emits is spooled to disk with a sequence
  number before a Station reads it; a Station that is shut down, killed or fenced out leaves
  the harness running and its Mission Working, and the Station that comes back re-attaches
  and replays every event it missed from the last one it acknowledged. Each Session gets a
  Cable relay with its own URL and token that the attached Station repoints. The runner
  listens on loopback behind a token in its state directory; a Station on another host
  reaches it with `ai6 runner call` over the Theater's transport. Placement offers field
  mode on a Theater with a runner, on the Station's own host or another one.
- The detached wrapper: on a POSIX Theater with a declared harness and no runner (an SSH
  host where nothing is installed), the Station starts the harness over the transport under
  `setsid`, with its output spooled to a file, so a dropped link costs only time and the
  Station reads on from the last byte it took once the transport reconnects. Its Cable
  endpoint reaches the harness through a reverse forward.
- Placement is M's decision (`ai6::directorates::m::placement`). It filters by Station role, health, capacity, labels, checkout, Theater
  and available handler, orders by load then Agent priority, and gives a reason for every
  rejection. An Operation may list the Stations allowed to run it (`stations = [..]`); a
  Mission's brief may narrow the list but never widen it. Stations also publish their
  handlers, Theaters and each Operation's placement policy at check-in.
- Universal Exports `GET /v1/user/operations/{id}/placement-preview` (needs `mission.read`)
  returns the eligible Station, Theater and Agent choices and the reason for each rejection,
  and Outer Office's Stations view has a placement preview panel.
- Recovery. Every Session has a record in the shared Registry (`sessions/`): AI6 Session
  ID, provider Session ID, Station, Theater, attempt and predecessor, status. A Station acts
  on a Session only while it holds the record's lease and presents its fencing token, which
  is drawn from the Headquarters election term (`HeadquartersLease::term`) and always
  grows; a stale token is refused and the Station closes its harness and abandons the
  Mission. Moving a Session to another Station or Theater is not implemented.
- Provider usage limits. The Claude and Codex handlers report a usage or rate limit, with
  its reset time when given, as an `AgentEvent` of kind `limit` (`AgentEvent::limit`,
  `UsageLimit`, `LIMIT_EVENT`). The Mission becomes `parked` with `parked_until` and the same
  provider Session resumes when the quota resets (also across a daemon restart). An
  Operation sets `on_limit = "rotate"` (default), `"wait"` or `"backup"` (post the next qualified Agent
  on another handler as a new attempt in the same safe house) and `limit_fallback_secs`
  (default 1800, used when no reset time is reported). `parked` is a Session state in
  `ai6-diptel`, the gateway and Outer Office.

- Medical: usage and budgets. The Claude and Codex handlers report tokens and cost from the
  provider's own events (`AgentEvent::usage`, `TokenUsage`); the Station keeps a per-Mission
  ledger in the shared Registry (`usage/`), returned as `usage` by the Mission detail of
  Universal Exports. `[operation.ID.budget]` and `[agent.ID.budget]` set `session_tokens`,
  `mission_tokens`, `mission_cost_usd`, `operation_cost_usd_per_day` and `warn_at`; nothing is
  limited unless set or `preset = "strict"` is chosen. Crossing `warn_at` emits a `budget`
  event and an audit record; reaching a limit blocks the Mission with `blocked_reason`
  `budget` (resumable once the limit is raised). A Mission cost limit also becomes Claude
  Code's `--max-budget-usd`.
- Medical: exposure. A Session is marked when its Mission came from a Source item, it calls a
  tool the Operation lists (`WebFetch` and `WebSearch` by default), or it reads a Cable from
  another Operation or an exposed Session. The mark is kept in the Session record, inherited
  by later attempts, shown on the board (`exposure`) and as an `EXPOSED` chip in Outer Office.
  `[operation.ID.exposure]` picks `strict` (default: an exposed Session sends Cables only as
  replies, and its Mission proposals carry its exposure) or `observe`, and can choose
  restrictions and tools individually.
- Medical: quarantine. An Agent that stalls or loops three times, hits a budget stop twice, or
  blows its cover (`[operation.ID.quarantine]`, 24 hours, each trigger can be set to 0) is
  quarantined in the Registry: its Sessions stop on every Station, its Missions become
  `quarantined` (safe houses kept), its Cables are held and the roster skips it. An operator
  quarantines or releases with `ai6 quarantine list|add|release` or the Universal Exports
  `quarantine` routes (`agent.configure`); a released Mission returns to the queue with the
  next qualified Agent. `quarantined` is a Session state in `ai6-diptel`, the gateway,
  `ai6ctl` and Outer Office, and `ai6ctl` lists a Session's exposure.

- `ai6`: the Station daemon and AI6's public contracts in one Rust crate. Directorates
  under `ai6::directorates` (M, the Registry, Q Branch, 00 Section, Medical) and the Station
  runtime under `ai6::station` (server, provider host, safe houses, publisher, identity).
  The `ai6` command provides `serve`, `identity` and `peer waiting|accept`.
- Station daemon: a private loopback API for providers and the Mission lifecycle;
  Registry-leased intake with lease renewal and recovery; Mission records persisted in
  `missions.json` and reattached to provider Sessions after a restart; Station check-ins
  with roles (`control`, `execution`), labels and capacity; Headquarters Station election.
- Agents and roles: an Agent (`[agent.<codename>]`) owns its handler, model and effort and
  lists the roles it is qualified for; a role (`[role.<id>]`) is a purpose and a policy.
  M posts the highest-priority qualified Agent whose handler is available, so the next
  qualified Agent is the backup. Operators can override roles per Operation.
- The Station picks the terminal provider automatically, preferring `pty` when several
  are available; `ai6 serve --terminal ID` pins one. Agents do not choose a terminal.
- Safe houses: an isolated workspace per Mission, removed when untouched and kept with
  a report when it holds work. A safe house is made by a provider of the new
  `ai6_safehouse` Guatiao kind (`ai6::directorates::q::safehouse`); `ai6-safehouse-git`
  is the `git` provider (a worktree on its own branch). An Operation chooses one with
  `workspace = { provider, source, base, branch, isolate }`; the provider defaults to `git`
  for a Git checkout. The daemon runs no Git commands itself. `ai6-safehouse-copy` is the
  `copy` provider: a plain directory copy with no history.
- Cover checks read the safe house's changes through the provider. A provider that keeps
  no history makes the cover report say `checkable = false` instead of passing.
- Cover policies (`covert`, `partial`, `overt`, or `covers.toml`) with an Operation
  author identity; Mission commits are audited and a violation marks the Mission `blown`
  when the Operation sets `on_blown = "fail"`.
- Session watchdog: stall, repeated-output loop and blocked-prompt detection, with daemon
  options and per-Agent `[agent.<id>.limits]` overrides.
- Cables: a permission-scoped agent-to-agent relay (Agent unicast; Station, Theater,
  Global and named-channel broadcasts) with deliver/hold/refuse receiver policies, quotas,
  metadata-only audit, and per-Session MCP tools (`cables-mcp` feature).
- 00 coordination: a `00`-clearance Session can propose child Missions, which wait until
  an operator approves them.
- Q Branch: bounded loadout catalogs, Mission-scoped secret leases, Claude MCP
  configuration and bubblewrap argument translation.
- Station identities (`station-tls` feature): persistent certificates, SHA-256
  fingerprints, pinned-peer or CA mutual TLS and a waiting/accepted peer store, on the shared
  `coqui-peer-tls` and `coqui-peer` crates. Stations pass the modern policy (TLS 1.3, SHA-2
  pins); the waiting list is bounded per source address, in total and by re-record time, a peer
  is listed only after it proved its key, and `ai6 peer waiting` shows each source address.
- Access kinds: Authenticator, Directory, Authorizer and Accounts as Guatiao kinds from the shared
  `coqui-access` crate, the first-match `RoleAuthorizer` from `coqui-roles`, and the providers
  `coqui_access_password`, `_key`, `_ldap`, `_proxy`, `_mtls` and `coqui_roles`, loaded as plugin
  libraries from `--plugin-path`.
- Universal Exports limits login tries: 5 a minute per client address and 10 in ten minutes per
  account name by default, refused with `429` and `Retry-After` before any Authenticator is
  asked. `--login-tries-per-address`, `--login-tries-per-name` and `--client-address-header`
  (or `AI6_EXPORTS_LOGIN_TRIES_PER_ADDRESS`, `_PER_NAME`, `AI6_EXPORTS_CLIENT_ADDRESS_HEADER`)
  change them; `LoginLimits` and `GatewayConfig::with_login_limits` do the same in code.
- Agent handlers `ai6-agent-claude` (Claude Code stream-json) and `ai6-agent-codex` (Codex
  app-server), and the `ai6-terminal-pty` terminal provider (openpty on Unix, ConPTY with
  Job Objects on Windows).
- `universal-exports`: the authenticated public API gateway: login through an
  Authenticator or a trusted reverse-proxy identity, revocable user tokens shared through
  the Registry, per-Operation authorization, Station, Mission and Session views, Mission
  creation and proposal review, role administration, Station capacity settings,
  metadata-only audit, attach grants with read-first WebSocket terminals and expiring
  write leases. Configured with `AI6_EXPORTS_*` variables.
- Sources: the `Source` Guatiao kind (`ai6_source`) polls a tracker or CI system for work
  and posts each Mission's outcome (the CX report) back. The Station holding the
  Headquarters lease polls each `sources.<provider>` of every Operation on an interval,
  keeps a cursor per Operation and provider in the Registry, and queues items as briefs
  keyed `source_<provider>--<item>`: a changed item updates its queued brief, and a claimed
  or finished one is never queued again. Tracker text is fenced in the brief as untrusted
  data. Reports are worded by the Operation's cover policy.
- Sleepers: standing orders under `operation.<id>.sleepers.<name>` (a five-field UTC cron
  `schedule`, a `title` and a `prompt`) that queue a brief per scheduled window. A sleeper
  fires only after `ai6 sleeper authorize <operation> <name>` approves its exact definition
  (editing it withdraws the approval), and the brief's key is derived from the window, so
  a Headquarters failover cannot queue it twice. `ai6 sleeper list|authorize|revoke`.
- Source providers `ai6-source-github` (labeled issues and pull requests, comment and
  label back) and `ai6-source-jira` (JQL on Cloud or Server/Data Center, comment and
  workflow transition back).
- `ai6-diptel`: the native and WebAssembly wire contract for Session lifecycle, terminal
  bytes and resize frames, with test vectors.
- `ai6ctl`: a read-only operator command for health, Stations, Agent roles, Missions and
  Sessions.
- Outer Office: the Flutter desktop and web operator app, with Stations and the
  Headquarters Station, the Operation → Mission → Session board, Mission briefs, live
  terminals, administration, audit and an operator menu.
- `examples/config`, the documentation site with the Rust API reference, public API
  snapshots, and test, docs and release workflows.

- The Station's scheduler makes its Registry calls (check-in, lease renewals, election,
  intake) on Tokio's blocking pool, so a slow Registry does not stall the async workers.
- The Registry's operations are traits, one per record family (`BriefStore`,
  `StationStore`, `AccessTokenStore`, `CableStore`, `AuditStore`, `AgentRoleStore`,
  `ApprovalStore`, `QuarantineStore`, `SessionStore`, `SleeperStore`, `SourceStore`,
  `TimelineStore`, `UsageStore`), together `RegistryBackend`; `FileRegistry` implements
  them, and calling them on it needs `use ai6::directorates::registry::backend::*`. The
  Station, its Cable relay and `universal_exports::Gateway::{with_registry, with_access}`
  take `Arc<dyn RegistryBackend>`; `ServeConfig::with_registry` sets the Station's.
  `submit_brief`, `submit_mission_proposal` and `record_audit` return `()`, and `finish`
  returns whether it filed the outcome.
- A Station's roster comes from a `ConfigSource` (`load`, `changes_since` with a
  `ConfigRevision`): `TomlConfigDir` (the configuration directory, the default) or
  `MemoryConfigSource`, chosen with `ServeConfig::with_config_source`.
  `Roster::from_parts` and `Roster::builder` build a roster from typed records, with
  `Operation::new`, `Operation::validate`, `Agent::new`, `AgentRole::new`, `Cover::new`
  and its `with_*` settings, and `Covers::insert`. Projects are configured as Operations in
  `operations.toml`, Agents and roles in `agents.toml`.
- The detached wrapper passes a harness's environment through a FIFO, so nothing it
  carries is written on the Theater.
- The `daemon` feature brings `ureq`, `subtle` and `futures-util` (the runner's client,
  token checks and Cable relay); `publisher` adds only `url` and `ai6-diptel` on top of it.
- `AgentStart`, `AgentResume`, `AgentMessage`, `AgentEvent`, `UsageLimit` and `TokenUsage`
  are serde `Serialize` and `Deserialize`.
- A provider whose settings all have defaults is built with them when no configuration is
  given, so the `claude` and `codex` handlers load without one.
- The `ssh` transport has the host listen again for its open reverse forwards, on the same
  ports, when it reconnects.
- Access details: `Attempt::headers` is an ordered `Vec<(String, String)>`;
  `ai6::role_authorizer_from_toml` and `load_role_authorizer` read `access.toml`; the
  `coqui_roles` provider takes `scope_kinds`, `roles` and `rules`. `coqui_access_password`,
  `coqui_access_key` and `coqui_access_mtls` are configured with
  `{"source": {"file": {"path": P, "format": "toml"}}}` (or `json`) over an `accounts`, `keys` or
  `peers` table;
  a key's `hash` is labelled (`sha256:<hex>`), the key `prefix` is configurable, and a peer's
  `certificate` may be in any fingerprint spelling.
- Station TLS details: `ai6::station::identity` re-exports `coqui-peer-tls`'s `Identity`,
  `PeerId`, `TrustStore` and `Trust` (none at the crate root); `client_config` and
  `server_config` take a `Policy` and return `Built<..>`. Handshakes are TLS 1.3 only unless
  the policy allows 1.2. Peer ids print as `sha256:<hex>` and are read in any spelling.
- Harnesses start on a Windows Station: the `pty` provider answers ConPTY's cursor position
  query (`ESC[6n`) and removes it from the output, on Windows only, from a thread of its own.
  The Claude Code and Codex handlers open their terminal 32767 columns wide and read it with
  `ai6::directorates::q::terminal::JsonLines`, which removes ConPTY's mode and title
  sequences, bounds OSC and CSI parsing, and rejoins a line ConPTY broke at the terminal's
  width.
- Codex answer-only and assistant threads start only after a tool check. Every enabled Codex
  feature but `ai6_agent_codex::KEPT_FEATURES` is switched off, as are agents
  (`agents.enabled`) and the skills catalog. `codex debug prompt-input` is rendered on every
  start and must show exactly the thread's MCP tools, else the thread is refused, as is output
  it cannot read exactly. The feature list is reused, keyed by the executable, its version,
  the settings, the mode, `CODEX_HOME`, the home directories and `PATH`.
  `AI6_CODEX_TOOL_CHECK=warn` in the Agent's environment starts the thread with a `weakened`
  event. Codex 0.164 offers MCP tools only inside `functions.exec`, so Moneypenny is refused
  on it.
- A restricted Session (answer-only, assistant) that uses a tool outside its MCP servers is
  ended with a `failed` event naming the tool, in both handlers.
- The Codex handler declines a green ink approval read from a line the terminal rebuilt
  (`StreamLine::Json::rebuilt`) or with no earlier `item/started` for the same item and
  command, and records why as a `declined` event.
- A review refuses to start when the Operation's own `.ai6/agents.toml` sets `PATH`,
  `CODEX_HOME`, a `*_BASE_URL` or `AI6_CODEX_TOOL_CHECK` differently from the global roster.
- `AgentResume` carries `initial_context` (the Agent's context, its role's purpose and policy,
  Moneypenny's instructions), passed to Claude Code again as `--append-system-prompt` for a
  Session whose recorded prompt was compacted away. `AssistantJob` carries the conversation
  recap apart (`recap`), and a resume does not get it. Moneypenny's harness works in the same
  directory each time her conversation resumes on a Station, since Claude Code finds a Session
  only from the directory that recorded it.
- Codex answer-only (Chief of Staff) and assistant threads run with command execution,
  local image attachment, web search, sub-agents and app connectors switched off
  (`features.shell_tool`, `features.unified_exec`, `tools.view_image`, `web_search`,
  `features.multi_agent`, `features.apps`) as well as in the read-only sandbox, which alone
  would let Codex's shell read anything the Station's user can.
- Moneypenny's tool token is bound to the Station that runs her harness and reused for later
  messages to it, and a harness left on a Station the conversation moved away from loses its
  tools at once (its Station closes it when its accept is refused). A person holds at most
  two conversations with a harness or an answer pending
  (`with_live_conversations_per_person`); views are at most 64 KiB, conversations and people
  have byte budgets (`with_memory_limits`) and `ready` sends the newest 100 entries; an
  accepted answer silent for 10 minutes is given up (`with_answer_deadline`). Proposals
  refuse hidden characters, and the app shows any in a request as `<U+XXXX>`.
- The Headquarters Station places a brief on the facts of the Station that would run it: a
  brief naming no Agent gets one chosen per Station from that Station's handlers, and a
  Station's published capacity and running Sessions count, not the Headquarters Station's
  own.

### Fixed

- The `jira` Source reports a refused credential or a project it cannot see. Jira Cloud answers
  such a search with status 200 and no issues, so a revoked token used to look like no work, for
  as long as it stayed revoked. A poll that finds nothing now makes one more request to tell them
  apart. Flattened descriptions keep emoji, status lozenges and dates, a rejected comment or
  transition no longer blames the JQL, and a blank report is refused before any request, on
  `github` too. Found by running both providers against real services; their test fixtures are now
  recorded from that traffic ([Sources](https://jose-pr.github.io/ai6/missions/#sources)).
- A restricted Session over ACP now ends when an agent runs a tool it was refused, not only one
  it never asked about, and an agent cannot make a restricted tool pass by claiming another kind
  when it asks.
- A PostgreSQL connection now sets a keepalive interval, a tenth of its idle, unless its location
  gives one. Without it Windows sent probes 0 ms apart and reset any connection idle for 10
  seconds on a link slow enough that the answer had not arrived.
- The Stations view shows a Station to anyone holding `station.read` on it, even with no
  Operation's checkout. A control Station holds none, so the board said no Station had checked in.
- A Station's input poll no longer aborts every two seconds: the gateway holds it for `wait_ms`
  (`[publisher] input_wait`, 20 seconds by default, bounded by `max_poll_wait`) and answers `204`
  when nothing came.
- Idle Stations no longer poll Universal Exports in a loop while Moneypenny is off. The gateway
  holds the job poll for its wait (`[assistant.gateway] max_wait` bounds it), and a Station
  leaves at least `[assistant.desk] job_retry` between polls when the gateway answers early.

[Unreleased]: https://github.com/jose-pr/ai6/commits/main
